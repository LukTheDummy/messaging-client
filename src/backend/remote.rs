use std::collections::{HashMap, VecDeque};
use std::sync::mpsc as std_mpsc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use messaging_protocol::{
    ClientFrame, ServerFrame, WireAttachment, WireAttachmentKind, WireConversation, WireMessage,
    WireMessageDelivery, WirePresence, WireRgb, WireUser,
};
use tokio::sync::mpsc as tokio_mpsc;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::Message as WsMessage;

use crate::backend::{BackendCommand, BackendEvent, MessagingBackend};
use crate::models::{
    Attachment, AttachmentKind, ConnectionState, ConversationId, DirectConversation, Message,
    MessageDelivery, MessageId, Presence, Rgb, ServerConfig, User, UserId,
};

enum WorkerControl {
    Command(BackendCommand),
    Shutdown,
}

/// WebSocket transport backend connecting the Relay client to `messaging-server`.
pub struct RemoteBackend {
    config: ServerConfig,
    initial_events: VecDeque<BackendEvent>,
    cmd_tx: tokio_mpsc::UnboundedSender<WorkerControl>,
    event_rx: std_mpsc::Receiver<BackendEvent>,
    worker_handle: Option<JoinHandle<()>>,
}

impl RemoteBackend {
    pub fn new(config: ServerConfig) -> Self {
        let mut initial_events = VecDeque::new();

        let current_user = User {
            id: UserId::new("remote_local_user"),
            display_name: if config.display_name.trim().is_empty() {
                "You".to_string()
            } else {
                config.display_name.clone()
            },
            handle: if config.handle.trim().is_empty() {
                "you".to_string()
            } else {
                config.handle.trim().trim_start_matches('@').to_string()
            },
            presence: Presence::Offline,
            status_text: Some("Connecting...".to_string()),
            about_me: "Configured for remote server connection.".to_string(),
            member_since: "Dec 2026".to_string(),
            avatar_color: Rgb(88, 101, 242),
            banner_color: Rgb(64, 78, 237),
            avatar_image: None,
            banner_image: None,
        };

        initial_events.push_back(BackendEvent::SyncSnapshot {
            current_user,
            conversations: Vec::new(),
        });
        initial_events.push_back(BackendEvent::ConnectionChanged(
            ConnectionState::Disconnected {
                reason: format!("Connecting to {}...", config.server_url),
            },
        ));

        let (cmd_tx, cmd_rx) = tokio_mpsc::unbounded_channel();
        let (event_tx, event_rx) = std_mpsc::channel();
        let worker_cfg = config.clone();

        let worker_handle = thread::Builder::new()
            .name("relay-remote-ws".to_string())
            .spawn(move || {
                let rt = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .expect("failed to build Tokio runtime for RemoteBackend");
                rt.block_on(run_worker(worker_cfg, cmd_rx, event_tx));
            })
            .ok();

        Self {
            config,
            initial_events,
            cmd_tx,
            event_rx,
            worker_handle,
        }
    }
}

impl Drop for RemoteBackend {
    fn drop(&mut self) {
        let _ = self.cmd_tx.send(WorkerControl::Shutdown);
        if let Some(handle) = self.worker_handle.take() {
            let _ = handle.join();
        }
    }
}

impl MessagingBackend for RemoteBackend {
    fn send_command(&mut self, cmd: BackendCommand) {
        if let BackendCommand::Reconnect { ref config } = cmd {
            self.config = config.clone();
        }
        let _ = self.cmd_tx.send(WorkerControl::Command(cmd));
    }

    fn poll_events(&mut self) -> Vec<BackendEvent> {
        let mut out = Vec::new();
        if !self.initial_events.is_empty() {
            out.extend(self.initial_events.drain(..));
            return out;
        }
        while let Ok(ev) = self.event_rx.try_recv() {
            out.push(ev);
        }
        out
    }

    fn has_pending_activity(&self) -> bool {
        true
    }
}

async fn run_worker(
    mut config: ServerConfig,
    mut cmd_rx: tokio_mpsc::UnboundedReceiver<WorkerControl>,
    event_tx: std_mpsc::Sender<BackendEvent>,
) {
    let mut current_presence = WirePresence::Online;
    let mut last_typing_sent: HashMap<String, Instant> = HashMap::new();
    let mut backoff_secs = 1u64;

    loop {
        let _ = event_tx.send(BackendEvent::ConnectionChanged(ConnectionState::Connecting));

        let req_res = build_ws_request(&config);
        let req = match req_res {
            Ok(r) => r,
            Err(err) => {
                let _ = event_tx.send(BackendEvent::ConnectionChanged(
                    ConnectionState::Disconnected {
                        reason: err.clone(),
                    },
                ));
                let _ = event_tx.send(BackendEvent::ErrorBanner(err));
                if !wait_or_control(&mut cmd_rx, &mut config, &mut current_presence, &event_tx, Duration::from_secs(backoff_secs)).await {
                    return;
                }
                backoff_secs = (backoff_secs * 2).min(10);
                continue;
            }
        };

        enum DialOutcome {
            Connected(
                Box<
                    tokio_tungstenite::WebSocketStream<
                        tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
                    >,
                >,
            ),
            Failed(String),
            ReconnectRequested,
            Shutdown,
        }

        let dial_fut = tokio::time::timeout(
            Duration::from_secs(15),
            tokio_tungstenite::connect_async(req),
        );
        tokio::pin!(dial_fut);

        let dial_outcome = loop {
            tokio::select! {
                res = &mut dial_fut => {
                    break match res {
                        Ok(Ok((ws, _))) => DialOutcome::Connected(Box::new(ws)),
                        Ok(Err(err)) => DialOutcome::Failed(format!("Connection failed ({}): {err}", config.server_url)),
                        Err(_) => DialOutcome::Failed(format!("Connection timed out ({})", config.server_url)),
                    };
                }
                ctrl = cmd_rx.recv() => {
                    match ctrl {
                        None | Some(WorkerControl::Shutdown) => break DialOutcome::Shutdown,
                        Some(WorkerControl::Command(BackendCommand::Reconnect { config: next })) => {
                            config = next;
                            break DialOutcome::ReconnectRequested;
                        }
                        Some(WorkerControl::Command(cmd)) => {
                            handle_disconnected_command(cmd, &mut current_presence, &event_tx);
                        }
                    }
                }
            }
        };

        let ws_stream = match dial_outcome {
            DialOutcome::Shutdown => return,
            DialOutcome::ReconnectRequested => {
                backoff_secs = 1;
                continue;
            }
            DialOutcome::Failed(reason) => {
                let _ = event_tx.send(BackendEvent::ConnectionChanged(
                    ConnectionState::Disconnected { reason },
                ));
                if !wait_or_control(
                    &mut cmd_rx,
                    &mut config,
                    &mut current_presence,
                    &event_tx,
                    Duration::from_secs(backoff_secs),
                )
                .await
                {
                    return;
                }
                backoff_secs = (backoff_secs * 2).min(10);
                continue;
            }
            DialOutcome::Connected(ws) => *ws,
        };

        let (mut ws_sink, mut ws_read) = ws_stream.split();

        let handle_clean = config.handle.trim().trim_start_matches('@').to_string();
        let handle_to_send = if handle_clean.is_empty() {
            "you".to_string()
        } else {
            handle_clean
        };
        let dn_clean = config.display_name.trim();
        let display_name = if dn_clean.is_empty()
            || (dn_clean == "You" && !handle_to_send.eq_ignore_ascii_case("you"))
        {
            None
        } else {
            Some(dn_clean.to_string())
        };
        let auth_token = {
            let t = config.auth_token.trim();
            (!t.is_empty()).then(|| t.to_string())
        };

        let auth_frame = ClientFrame::Authenticate {
            handle: handle_to_send,
            display_name,
            auth_token,
            presence: current_presence,
        };
        if send_ws_frame(&mut ws_sink, &auth_frame).await.is_err() {
            let _ = event_tx.send(BackendEvent::ConnectionChanged(
                ConnectionState::Disconnected {
                    reason: "Connection closed during authentication".to_string(),
                },
            ));
            if !wait_or_control(
                &mut cmd_rx,
                &mut config,
                &mut current_presence,
                &event_tx,
                Duration::from_secs(backoff_secs),
            )
            .await
            {
                return;
            }
            backoff_secs = (backoff_secs * 2).min(10);
            continue;
        }

        let start = tokio::time::Instant::now() + Duration::from_secs(25);
        let mut ping_interval = tokio::time::interval_at(start, Duration::from_secs(25));
        let mut last_inbound = tokio::time::Instant::now();
        let mut authenticated = false;
        let mut last_error: Option<String> = None;
        let mut reconnect_now = false;

        loop {
            tokio::select! {
                _ = ping_interval.tick() => {
                    if last_inbound.elapsed() >= Duration::from_secs(70) {
                        last_error = Some(format!("Connection timed out waiting for server ({})", config.server_url));
                        break;
                    }
                    if send_ws_frame(&mut ws_sink, &ClientFrame::Ping).await.is_err() {
                        break;
                    }
                }
                ctrl = cmd_rx.recv() => {
                    match ctrl {
                        None | Some(WorkerControl::Shutdown) => {
                            let _ = ws_sink.send(WsMessage::Close(None)).await;
                            return;
                        }
                        Some(WorkerControl::Command(BackendCommand::Reconnect { config: next })) => {
                            config = next;
                            reconnect_now = true;
                            let _ = ws_sink.send(WsMessage::Close(None)).await;
                            break;
                        }
                        Some(WorkerControl::Command(cmd)) => {
                            if !authenticated {
                                handle_disconnected_command(cmd, &mut current_presence, &event_tx);
                                continue;
                            }
                            if let Some(frame) = command_to_frame(cmd, &mut current_presence, &mut last_typing_sent) {
                                if send_ws_frame(&mut ws_sink, &frame).await.is_err() {
                                    break;
                                }
                            }
                        }
                    }
                }
                incoming = ws_read.next() => {
                    match incoming {
                        Some(Ok(WsMessage::Text(text))) => {
                            last_inbound = tokio::time::Instant::now();
                            match serde_json::from_str::<ServerFrame>(text.as_str()) {
                                Ok(frame) => {
                                    if matches!(frame, ServerFrame::SyncSnapshot { .. }) {
                                        authenticated = true;
                                        backoff_secs = 1;
                                        last_error = None;
                                        last_typing_sent.clear();
                                    } else if let ServerFrame::Error { ref message } = frame {
                                        last_error = Some(message.clone());
                                    }
                                    emit_server_frame(frame, &config.server_url, &event_tx);
                                }
                                Err(err) => {
                                    let _ = event_tx.send(BackendEvent::ErrorBanner(
                                        format!("Malformed server frame: {err}"),
                                    ));
                                }
                            }
                        }
                        Some(Ok(WsMessage::Ping(payload))) => {
                            last_inbound = tokio::time::Instant::now();
                            if ws_sink.send(WsMessage::Pong(payload)).await.is_err() {
                                break;
                            }
                        }
                        Some(Ok(WsMessage::Pong(_))) | Some(Ok(WsMessage::Binary(_))) => {
                            last_inbound = tokio::time::Instant::now();
                        }
                        Some(Ok(WsMessage::Close(_))) | None => break,
                        Some(Ok(_)) => {}
                        Some(Err(err)) => {
                            last_error = Some(format!("WebSocket error: {err}"));
                            break;
                        }
                    }
                }
            }
        }

        if reconnect_now {
            backoff_secs = 1;
            continue;
        }

        let reason = last_error.unwrap_or_else(|| format!("Disconnected from {}", config.server_url));
        let _ = event_tx.send(BackendEvent::ConnectionChanged(
            ConnectionState::Disconnected { reason },
        ));

        if !wait_or_control(
            &mut cmd_rx,
            &mut config,
            &mut current_presence,
            &event_tx,
            Duration::from_secs(backoff_secs),
        )
        .await
        {
            return;
        }
        backoff_secs = (backoff_secs * 2).min(10);
    }
}

async fn wait_or_control(
    cmd_rx: &mut tokio_mpsc::UnboundedReceiver<WorkerControl>,
    config: &mut ServerConfig,
    current_presence: &mut WirePresence,
    event_tx: &std_mpsc::Sender<BackendEvent>,
    delay: Duration,
) -> bool {
    let sleep = tokio::time::sleep(delay);
    tokio::pin!(sleep);
    loop {
        tokio::select! {
            _ = &mut sleep => return true,
            ctrl = cmd_rx.recv() => {
                match ctrl {
                    None | Some(WorkerControl::Shutdown) => return false,
                    Some(WorkerControl::Command(BackendCommand::Reconnect { config: next })) => {
                        *config = next;
                        return true;
                    }
                    Some(WorkerControl::Command(cmd)) => {
                        handle_disconnected_command(cmd, current_presence, event_tx);
                    }
                }
            }
        }
    }
}

/// Normalizes user-entered server addresses (e.g. `203.0.113.5:8080`, `http://host:8080`,
/// `https://chat.example.com`, or `ws://host:8080/ws`) into a WebSocket URL.
pub fn normalize_ws_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Server URL cannot be empty".to_string());
    }

    let lower = trimmed.to_ascii_lowercase();
    let with_scheme = if let Some(rest) = trimmed.strip_prefix("http://").or_else(|| {
        lower
            .starts_with("http://")
            .then(|| &trimmed["http://".len()..])
    }) {
        format!("ws://{rest}")
    } else if let Some(rest) = trimmed.strip_prefix("https://").or_else(|| {
        lower
            .starts_with("https://")
            .then(|| &trimmed["https://".len()..])
    }) {
        format!("wss://{rest}")
    } else if lower.starts_with("ws://") || lower.starts_with("wss://") {
        trimmed.to_string()
    } else if trimmed.contains("://") {
        return Err(format!("Unsupported URL scheme in '{trimmed}' (expected ws:// or wss://)"));
    } else {
        format!("ws://{trimmed}")
    };

    let uri: http::Uri = with_scheme
        .parse()
        .map_err(|e| format!("Invalid server URL '{trimmed}': {e}"))?;
    let scheme = uri
        .scheme_str()
        .map(str::to_ascii_lowercase)
        .filter(|s| s == "ws" || s == "wss")
        .ok_or_else(|| format!("Invalid WebSocket scheme in '{trimmed}'"))?;
    let authority = uri
        .authority()
        .ok_or_else(|| format!("Invalid server URL '{trimmed}': missing host"))?;
    let path_and_query = match uri.path_and_query() {
        Some(pq) if !pq.path().is_empty() && pq.path() != "/" => pq.as_str().to_string(),
        Some(pq) if pq.query().is_some() => format!("/ws?{}", pq.query().unwrap_or("")),
        _ => "/ws".to_string(),
    };

    Ok(format!("{scheme}://{authority}{path_and_query}"))
}

fn build_ws_request(
    config: &ServerConfig,
) -> Result<tokio_tungstenite::tungstenite::handshake::client::Request, String> {
    let url = normalize_ws_url(&config.server_url)?;
    let mut req = url
        .as_str()
        .into_client_request()
        .map_err(|e| format!("Invalid server URL '{url}': {e}"))?;
    let token = config.auth_token.trim();
    if !token.is_empty() {
        let header_val = http::HeaderValue::from_str(&format!("Bearer {token}"))
            .map_err(|e| format!("Invalid auth token header: {e}"))?;
        req.headers_mut().insert(http::header::AUTHORIZATION, header_val);
    }
    Ok(req)
}

async fn send_ws_frame(
    ws_sink: &mut futures_util::stream::SplitSink<
        tokio_tungstenite::WebSocketStream<
            tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
        >,
        WsMessage,
    >,
    frame: &ClientFrame,
) -> Result<(), ()> {
    let json = serde_json::to_string(frame).map_err(|_| ())?;
    ws_sink.send(WsMessage::Text(json.into())).await.map_err(|_| ())
}

fn handle_disconnected_command(
    cmd: BackendCommand,
    current_presence: &mut WirePresence,
    event_tx: &std_mpsc::Sender<BackendEvent>,
) {
    match cmd {
        BackendCommand::SendMessage {
            conversation_id,
            local_id,
            ..
        } => {
            let _ = event_tx.send(BackendEvent::MessageFailed {
                conversation_id,
                local_id,
                error: "Not connected to server yet.".to_string(),
            });
        }
        BackendCommand::StartConversation { .. } => {
            let _ = event_tx.send(BackendEvent::ErrorBanner(
                "Cannot start a DM while disconnected from server.".to_string(),
            ));
        }
        BackendCommand::SetPresence { presence } => {
            *current_presence = to_wire_presence(presence);
        }
        BackendCommand::LoadOlderMessages { .. } => {
            let _ = event_tx.send(BackendEvent::ErrorBanner(
                "Cannot load older messages while disconnected.".to_string(),
            ));
        }
        BackendCommand::EditMessage { .. }
        | BackendCommand::DeleteMessage { .. }
        | BackendCommand::MarkRead { .. }
        | BackendCommand::SendTyping { .. }
        | BackendCommand::UpdateProfile { .. }
        | BackendCommand::UpdateConversationMeta { .. }
        | BackendCommand::Reconnect { .. } => {}
    }
}

fn command_to_frame(
    cmd: BackendCommand,
    current_presence: &mut WirePresence,
    last_typing_sent: &mut HashMap<String, Instant>,
) -> Option<ClientFrame> {
    match cmd {
        BackendCommand::SendMessage {
            conversation_id,
            local_id,
            content,
            reply_to,
        } => {
            last_typing_sent.remove(&conversation_id.0);
            Some(ClientFrame::SendMessage {
                conversation_id: conversation_id.0,
                local_id: local_id.0,
                content,
                reply_to: reply_to.map(|id| id.0),
                attachments: Vec::new(),
            })
        }
        BackendCommand::EditMessage {
            conversation_id,
            message_id,
            new_content,
        } => Some(ClientFrame::EditMessage {
            conversation_id: conversation_id.0,
            message_id: message_id.0,
            new_content,
        }),
        BackendCommand::DeleteMessage {
            conversation_id,
            message_id,
        } => Some(ClientFrame::DeleteMessage {
            conversation_id: conversation_id.0,
            message_id: message_id.0,
        }),
        BackendCommand::MarkRead { conversation_id } => Some(ClientFrame::MarkRead {
            conversation_id: conversation_id.0,
        }),
        BackendCommand::StartConversation {
            handle,
            display_name,
        } => Some(ClientFrame::StartConversation {
            handle,
            display_name,
        }),
        BackendCommand::SetPresence { presence } => {
            let wp = to_wire_presence(presence);
            *current_presence = wp;
            Some(ClientFrame::SetPresence { presence: wp })
        }
        BackendCommand::SendTyping { conversation_id } => {
            let now = Instant::now();
            let should_send = last_typing_sent
                .get(&conversation_id.0)
                .is_none_or(|prev| now.duration_since(*prev) >= Duration::from_secs(2));
            if should_send {
                last_typing_sent.insert(conversation_id.0.clone(), now);
                Some(ClientFrame::SendTyping {
                    conversation_id: conversation_id.0,
                })
            } else {
                None
            }
        }
        BackendCommand::UpdateProfile {
            display_name,
            status_text,
            about_me,
            avatar_color,
            banner_color,
            avatar_image,
            banner_image,
        } => Some(ClientFrame::UpdateProfile {
            display_name: Some(display_name),
            status_text: Some(status_text),
            about_me: Some(about_me),
            avatar_color: Some(to_wire_rgb(avatar_color)),
            banner_color: Some(to_wire_rgb(banner_color)),
            avatar_image: Some(avatar_image),
            banner_image: Some(banner_image),
        }),
        BackendCommand::LoadOlderMessages {
            conversation_id,
            before_message_id,
            limit,
        } => Some(ClientFrame::LoadMessages {
            conversation_id: conversation_id.0,
            before_message_id: before_message_id.map(|id| id.0),
            limit: Some(limit),
        }),
        BackendCommand::UpdateConversationMeta {
            conversation_id,
            pinned,
            note,
        } => Some(ClientFrame::UpdateConversationMeta {
            conversation_id: conversation_id.0,
            pinned,
            note,
        }),
        BackendCommand::Reconnect { .. } => None,
    }
}

fn emit_server_frame(
    frame: ServerFrame,
    server_url: &str,
    event_tx: &std_mpsc::Sender<BackendEvent>,
) {
    match frame {
        ServerFrame::SyncSnapshot {
            current_user,
            conversations,
        } => {
            let _ = event_tx.send(BackendEvent::SyncSnapshot {
                current_user: from_wire_user(current_user),
                conversations: conversations
                    .into_iter()
                    .map(from_wire_conversation)
                    .collect(),
            });
            let _ = event_tx.send(BackendEvent::ConnectionChanged(ConnectionState::Connected {
                server_url: server_url.to_string(),
            }));
        }
        ServerFrame::MessageSent {
            conversation_id,
            local_id,
            message,
        } => {
            let _ = event_tx.send(BackendEvent::MessageSent {
                conversation_id: ConversationId::new(conversation_id),
                local_id: MessageId::new(local_id),
                message: from_wire_message(message),
            });
        }
        ServerFrame::MessageReceived {
            conversation_id,
            message,
            conversation,
        } => {
            if let Some(conv) = conversation {
                let _ = event_tx.send(BackendEvent::IncomingConversation(from_wire_conversation(
                    conv,
                )));
            }
            let _ = event_tx.send(BackendEvent::MessageReceived {
                conversation_id: ConversationId::new(conversation_id),
                message: from_wire_message(message),
            });
        }
        ServerFrame::MessageEdited {
            conversation_id,
            message_id,
            new_content,
            edited_at,
        } => {
            let _ = event_tx.send(BackendEvent::MessageEdited {
                conversation_id: ConversationId::new(conversation_id),
                message_id: MessageId::new(message_id),
                new_content,
                edited_at,
            });
        }
        ServerFrame::MessageDeleted {
            conversation_id,
            message_id,
        } => {
            let _ = event_tx.send(BackendEvent::MessageDeleted {
                conversation_id: ConversationId::new(conversation_id),
                message_id: MessageId::new(message_id),
            });
        }
        ServerFrame::MessageFailed {
            conversation_id,
            local_id,
            error,
        } => {
            let _ = event_tx.send(BackendEvent::MessageFailed {
                conversation_id: ConversationId::new(conversation_id),
                local_id: MessageId::new(local_id),
                error,
            });
        }
        ServerFrame::ConversationCreated {
            conversation,
            focus,
        } => {
            let conv = from_wire_conversation(conversation);
            if focus {
                let _ = event_tx.send(BackendEvent::ConversationCreated(conv));
            } else {
                let _ = event_tx.send(BackendEvent::IncomingConversation(conv));
            }
        }
        ServerFrame::PeerTyping {
            conversation_id,
            is_typing,
        } => {
            let _ = event_tx.send(BackendEvent::PeerTyping {
                conversation_id: ConversationId::new(conversation_id),
                is_typing,
            });
        }
        ServerFrame::PeerPresenceChanged { user_id, presence } => {
            let _ = event_tx.send(BackendEvent::PeerPresenceChanged {
                user_id: UserId::new(user_id),
                presence: from_wire_presence(presence),
            });
        }
        ServerFrame::Error { message } => {
            let _ = event_tx.send(BackendEvent::ErrorBanner(message));
        }
        ServerFrame::MessagesPage {
            conversation_id,
            messages,
            has_more,
        } => {
            let _ = event_tx.send(BackendEvent::OlderMessagesLoaded {
                conversation_id: ConversationId::new(conversation_id),
                messages: messages.into_iter().map(from_wire_message).collect(),
                has_more,
            });
        }
        ServerFrame::Pong => {}
    }
}

fn to_wire_presence(p: Presence) -> WirePresence {
    match p {
        Presence::Online => WirePresence::Online,
        Presence::Idle => WirePresence::Idle,
        Presence::DoNotDisturb => WirePresence::DoNotDisturb,
        Presence::Offline => WirePresence::Offline,
    }
}

fn from_wire_presence(p: WirePresence) -> Presence {
    match p {
        WirePresence::Online => Presence::Online,
        WirePresence::Idle => Presence::Idle,
        WirePresence::DoNotDisturb => Presence::DoNotDisturb,
        WirePresence::Offline => Presence::Offline,
    }
}

fn from_wire_rgb(c: WireRgb) -> Rgb {
    Rgb(c.0, c.1, c.2)
}

fn to_wire_rgb(c: Rgb) -> WireRgb {
    WireRgb(c.0, c.1, c.2)
}

fn from_wire_delivery(d: WireMessageDelivery) -> MessageDelivery {
    match d {
        WireMessageDelivery::Sending => MessageDelivery::Sending,
        WireMessageDelivery::Sent => MessageDelivery::Sent,
        WireMessageDelivery::Failed => MessageDelivery::Failed,
    }
}

fn from_wire_user(u: WireUser) -> User {
    User {
        id: UserId::new(u.id),
        display_name: u.display_name,
        handle: u.handle,
        presence: from_wire_presence(u.presence),
        status_text: u.status_text,
        about_me: u.about_me,
        member_since: u.member_since,
        avatar_color: from_wire_rgb(u.avatar_color),
        banner_color: from_wire_rgb(u.banner_color),
        avatar_image: u.avatar_image,
        banner_image: u.banner_image,
    }
}

fn from_wire_attachment(a: WireAttachment) -> Attachment {
    let kind = match a.kind {
        WireAttachmentKind::Image {
            width,
            height,
            accent_color,
        } => AttachmentKind::Image {
            width,
            height,
            accent_color: from_wire_rgb(accent_color),
        },
        WireAttachmentKind::File { size_bytes } => AttachmentKind::File { size_bytes },
    };
    Attachment {
        id: a.id,
        filename: a.filename,
        kind,
        url: a.url,
    }
}

fn from_wire_message(m: WireMessage) -> Message {
    Message {
        id: MessageId::new(m.id),
        conversation_id: ConversationId::new(m.conversation_id),
        sender_id: UserId::new(m.sender_id),
        content: m.content,
        created_at: m.created_at,
        edited_at: m.edited_at,
        reply_to: m.reply_to.map(MessageId::new),
        attachments: m.attachments.into_iter().map(from_wire_attachment).collect(),
        delivery: from_wire_delivery(m.delivery),
    }
}

fn from_wire_conversation(c: WireConversation) -> DirectConversation {
    DirectConversation {
        id: ConversationId::new(c.id),
        peer: from_wire_user(c.peer),
        messages: c.messages.into_iter().map(from_wire_message).collect(),
        unread_count: c.unread_count,
        peer_typing: c.peer_typing,
        pinned: c.pinned,
        note: c.note,
        has_more_history: c.has_more_history,
        loading_older_messages: false,
    }
}

#[cfg(test)]
mod tests {
    use super::normalize_ws_url;

    #[test]
    fn normalize_ws_url_handles_port_forwarded_and_http_inputs() {
        assert_eq!(
            normalize_ws_url("203.0.113.10:8080").unwrap(),
            "ws://203.0.113.10:8080/ws"
        );
        assert_eq!(
            normalize_ws_url("http://192.168.1.25:8080").unwrap(),
            "ws://192.168.1.25:8080/ws"
        );
        assert_eq!(
            normalize_ws_url("https://chat.example.com/").unwrap(),
            "wss://chat.example.com/ws"
        );
        assert_eq!(
            normalize_ws_url("wss://chat.example.com/custom/ws").unwrap(),
            "wss://chat.example.com/custom/ws"
        );
        assert_eq!(
            normalize_ws_url("  [::1]:8080  ").unwrap(),
            "ws://[::1]:8080/ws"
        );
        assert!(normalize_ws_url("   ").is_err());
        assert!(normalize_ws_url("ftp://example.com").is_err());
    }
}
