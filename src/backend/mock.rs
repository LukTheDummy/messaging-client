use std::collections::VecDeque;
use std::time::{Duration, Instant};

use chrono::{Duration as ChronoDuration, Utc};

use crate::backend::{BackendCommand, BackendEvent, MessagingBackend};
use crate::models::{
    Attachment, AttachmentKind, ConnectionState, ConversationId, DirectConversation, Message,
    MessageDelivery, MessageId, Presence, Rgb, ServerConfig, User, UserId,
};

struct ScheduledReply {
    conversation_id: ConversationId,
    peer_id: UserId,
    content: String,
    typing_started: bool,
    typing_at: Instant,
    deliver_at: Instant,
}

/// Local in-memory backend that simulates 1:1 Direct Messages while the real server is offline.
pub struct MockBackend {
    current_user: User,
    peers: Vec<(ConversationId, User)>,
    pending_events: VecDeque<BackendEvent>,
    scheduled_replies: Vec<ScheduledReply>,
    reply_counter: usize,
}

impl MockBackend {
    pub fn new(config: ServerConfig) -> Self {
        let now = Utc::now();

        let current_user = User {
            id: UserId::new("user_me"),
            display_name: if config.display_name.trim().is_empty() {
                "You".to_string()
            } else {
                config.display_name.clone()
            },
            handle: if config.handle.trim().is_empty() {
                "you".to_string()
            } else {
                config.handle.trim_start_matches('@').to_string()
            },
            presence: Presence::Online,
            status_text: Some("Building a Rust client".to_string()),
            about_me: "Testing 1:1 direct messages in local demo mode before connecting to the live server."
                .to_string(),
            member_since: "Dec 2026".to_string(),
            avatar_color: Rgb(88, 101, 242),
            banner_color: Rgb(64, 78, 237),
            avatar_image: None,
            banner_image: None,
        };

        let maya = User {
            id: UserId::new("user_maya"),
            display_name: "Maya Lin".to_string(),
            handle: "mayalin".to_string(),
            presence: Presence::Online,
            status_text: Some("Waiting for server deploy".to_string()),
            about_me: "Systems engineer. Rust enthusiast and late-night coffee drinker.".to_string(),
            member_since: "Mar 2025".to_string(),
            avatar_color: Rgb(59, 165, 93),
            banner_color: Rgb(35, 118, 69),
            avatar_image: None,
            banner_image: None,
        };

        let devon = User {
            id: UserId::new("user_devon"),
            display_name: "Devon Park".to_string(),
            handle: "devonp".to_string(),
            presence: Presence::Idle,
            status_text: Some("Reviewing protocol framing".to_string()),
            about_me: "Backend & networking nerd. Keeps packets tidy.".to_string(),
            member_since: "Jul 2024".to_string(),
            avatar_color: Rgb(235, 69, 158),
            banner_color: Rgb(168, 41, 110),
            avatar_image: None,
            banner_image: None,
        };

        let sora = User {
            id: UserId::new("user_sora"),
            display_name: "Sora Takahashi".to_string(),
            handle: "sora_t".to_string(),
            presence: Presence::DoNotDisturb,
            status_text: Some("Deep work — ping if urgent".to_string()),
            about_me: "Interface designer obsessed with crisp dark mode contrast.".to_string(),
            member_since: "Jan 2025".to_string(),
            avatar_color: Rgb(250, 166, 26),
            banner_color: Rgb(186, 117, 16),
            avatar_image: None,
            banner_image: None,
        };

        let alex = User {
            id: UserId::new("user_alex"),
            display_name: "Alex Rivera".to_string(),
            handle: "arivera".to_string(),
            presence: Presence::Offline,
            status_text: None,
            about_me: "Rustacean & retro synth collector.".to_string(),
            member_since: "Nov 2023".to_string(),
            avatar_color: Rgb(0, 176, 244),
            banner_color: Rgb(16, 110, 158),
            avatar_image: None,
            banner_image: None,
        };

        let conv_maya = ConversationId::new("dm_maya");
        let conv_devon = ConversationId::new("dm_devon");
        let conv_sora = ConversationId::new("dm_sora");
        let conv_alex = ConversationId::new("dm_alex");

        let m1_id = MessageId::new("msg_101");

        let conversations = vec![
            DirectConversation {
                id: conv_maya.clone(),
                peer: maya.clone(),
                messages: vec![
                    Message {
                        id: m1_id.clone(),
                        conversation_id: conv_maya.clone(),
                        sender_id: maya.id.clone(),
                        content: "Hey! How is the new Rust messaging client coming along?"
                            .to_string(),
                        created_at: now - ChronoDuration::hours(26),
                        edited_at: None,
                        reply_to: None,
                        attachments: Vec::new(),
                        delivery: MessageDelivery::Sent,
                    },
                    Message {
                        id: MessageId::new("msg_102"),
                        conversation_id: conv_maya.clone(),
                        sender_id: current_user.id.clone(),
                        content: "Getting the 1:1 Discord-style UI wired up first while the server finishes baking."
                            .to_string(),
                        created_at: now - ChronoDuration::minutes(48),
                        edited_at: None,
                        reply_to: Some(m1_id),
                        attachments: vec![Attachment {
                            id: "att_ui_mockup".to_string(),
                            filename: "ui_layout_preview.png".to_string(),
                            kind: AttachmentKind::Image {
                                width: 1280,
                                height: 800,
                                accent_color: Rgb(88, 101, 242),
                            },
                            url: None,
                        }],
                        delivery: MessageDelivery::Sent,
                    },
                    Message {
                        id: MessageId::new("msg_103"),
                        conversation_id: conv_maya.clone(),
                        sender_id: maya.id.clone(),
                        content: "Nice! That dark palette feels super clean already. Here is the protocol reference: https://docs.rs/eframe/latest/eframe/"
                            .to_string(),
                        created_at: now - ChronoDuration::minutes(46),
                        edited_at: None,
                        reply_to: None,
                        attachments: Vec::new(),
                        delivery: MessageDelivery::Sent,
                    },
                    Message {
                        id: MessageId::new("msg_104"),
                        conversation_id: conv_maya.clone(),
                        sender_id: maya.id.clone(),
                        content: "Also attached the packet schema and a color palette screenshot — try the Search bar (top right) to filter by Messages, Images, Links, or Files!"
                            .to_string(),
                        created_at: now - ChronoDuration::minutes(45),
                        edited_at: None,
                        reply_to: None,
                        attachments: vec![
                            Attachment {
                                id: "att_palette".to_string(),
                                filename: "discord_dark_palette.png".to_string(),
                                kind: AttachmentKind::Image {
                                    width: 960,
                                    height: 540,
                                    accent_color: Rgb(35, 165, 90),
                                },
                                url: None,
                            },
                            Attachment {
                                id: "att_schema".to_string(),
                                filename: "ws_protocol_spec.json".to_string(),
                                kind: AttachmentKind::File { size_bytes: 18_432 },
                                url: None,
                            },
                        ],
                        delivery: MessageDelivery::Sent,
                    },
                ],
                unread_count: 0,
                peer_typing: false,
                pinned: true,
                note: "Ping once WebSocket auth is live.".to_string(),
            },
            DirectConversation {
                id: conv_devon.clone(),
                peer: devon.clone(),
                messages: vec![
                    Message {
                        id: MessageId::new("msg_201"),
                        conversation_id: conv_devon.clone(),
                        sender_id: devon.id.clone(),
                        content: "Let me know when your server endpoint is ready — we can plug it straight into src/backend/remote.rs. Benchmark notes: https://github.com/LukTheDummy/messaging-client"
                            .to_string(),
                        created_at: now - ChronoDuration::minutes(14),
                        edited_at: None,
                        reply_to: None,
                        attachments: vec![Attachment {
                            id: "att_bench".to_string(),
                            filename: "latency_trace.log".to_string(),
                            kind: AttachmentKind::File {
                                size_bytes: 245_760,
                            },
                            url: None,
                        }],
                        delivery: MessageDelivery::Sent,
                    },
                ],
                unread_count: 1,
                peer_typing: false,
                pinned: false,
                note: String::new(),
            },
            DirectConversation {
                id: conv_sora.clone(),
                peer: sora.clone(),
                messages: vec![
                    Message {
                        id: MessageId::new("msg_301"),
                        conversation_id: conv_sora.clone(),
                        sender_id: sora.id.clone(),
                        content: "Love the #1E1F22 rail + #2B2D31 sidebar + #313338 chat contrast. Here's a spacing reference!"
                            .to_string(),
                        created_at: now - ChronoDuration::hours(4),
                        edited_at: None,
                        reply_to: None,
                        attachments: vec![Attachment {
                            id: "att_spacing".to_string(),
                            filename: "sidebar_spacing_guide.png".to_string(),
                            kind: AttachmentKind::Image {
                                width: 1024,
                                height: 640,
                                accent_color: Rgb(235, 69, 158),
                            },
                            url: None,
                        }],
                        delivery: MessageDelivery::Sent,
                    },
                ],
                unread_count: 0,
                peer_typing: false,
                pinned: false,
                note: String::new(),
            },
            DirectConversation {
                id: conv_alex.clone(),
                peer: alex.clone(),
                messages: vec![
                    Message {
                        id: MessageId::new("msg_401"),
                        conversation_id: conv_alex.clone(),
                        sender_id: current_user.id.clone(),
                        content: "Catch up tomorrow once the server is up?".to_string(),
                        created_at: now - ChronoDuration::days(2),
                        edited_at: None,
                        reply_to: None,
                        attachments: Vec::new(),
                        delivery: MessageDelivery::Sent,
                    },
                    Message {
                        id: MessageId::new("msg_402"),
                        conversation_id: conv_alex.clone(),
                        sender_id: alex.id.clone(),
                        content: "Sounds good, ping me anytime!".to_string(),
                        created_at: now - ChronoDuration::days(2) + ChronoDuration::minutes(3),
                        edited_at: None,
                        reply_to: None,
                        attachments: Vec::new(),
                        delivery: MessageDelivery::Sent,
                    },
                ],
                unread_count: 0,
                peer_typing: false,
                pinned: false,
                note: String::new(),
            },
        ];

        let peers = vec![
            (conv_maya, maya),
            (conv_devon, devon),
            (conv_sora, sora),
            (conv_alex, alex),
        ];

        let mut pending_events = VecDeque::new();
        pending_events.push_back(BackendEvent::ConnectionChanged(ConnectionState::MockLocal));
        pending_events.push_back(BackendEvent::SyncSnapshot {
            current_user: current_user.clone(),
            conversations,
        });

        Self {
            current_user,
            peers,
            pending_events,
            scheduled_replies: Vec::new(),
            reply_counter: 0,
        }
    }

    fn pick_color(seed: &str) -> (Rgb, Rgb) {
        let palette = [
            (Rgb(88, 101, 242), Rgb(64, 78, 237)),
            (Rgb(59, 165, 93), Rgb(35, 118, 69)),
            (Rgb(235, 69, 158), Rgb(168, 41, 110)),
            (Rgb(250, 166, 26), Rgb(186, 117, 16)),
            (Rgb(0, 176, 244), Rgb(16, 110, 158)),
            (Rgb(237, 66, 69), Rgb(161, 40, 44)),
        ];
        let hash: usize = seed.bytes().map(|b| b as usize).sum();
        palette[hash % palette.len()]
    }

    fn next_mock_reply(&mut self, incoming: &str, peer_name: &str) -> String {
        let lower = incoming.to_lowercase();
        if lower.contains("hello") || lower.contains("hey") || lower.contains("hi") {
            return format!("Hey there! 👋 Ready to test more messages whenever you are.");
        }
        if lower.contains("server") || lower.contains("api") || lower.contains("ws") {
            return "Once your server is up, just open Settings (⚙) and switch from Demo Mode to Remote Server!".to_string();
        }
        if lower.contains("?") {
            return format!(
                "Good question — this is a simulated local reply from {} while your server is offline.",
                peer_name
            );
        }

        let canned = [
            "Got it! Message delivered cleanly in local demo mode.",
            "Looks crisp! Try hovering over any message to reply, edit, or delete it.",
            "Loud and clear. Ready to hook up to your Rust server whenever you are!",
            "Nice — consecutive messages within 5 minutes automatically group together just like Discord.",
        ];
        let reply = canned[self.reply_counter % canned.len()].to_string();
        self.reply_counter += 1;
        reply
    }
}

impl MessagingBackend for MockBackend {
    fn send_command(&mut self, cmd: BackendCommand) {
        match cmd {
            BackendCommand::SendMessage {
                conversation_id,
                local_id,
                content,
                reply_to,
            } => {
                let server_msg = Message {
                    id: MessageId::random(),
                    conversation_id: conversation_id.clone(),
                    sender_id: self.current_user.id.clone(),
                    content: content.clone(),
                    created_at: Utc::now(),
                    edited_at: None,
                    reply_to,
                    attachments: Vec::new(),
                    delivery: MessageDelivery::Sent,
                };
                self.pending_events.push_back(BackendEvent::MessageSent {
                    conversation_id: conversation_id.clone(),
                    local_id,
                    message: server_msg,
                });

                // Schedule a simulated reply if the peer is Online or Idle.
                if let Some((_, peer)) = self
                    .peers
                    .iter()
                    .find(|(cid, _)| cid == &conversation_id)
                    .cloned()
                {
                    if matches!(peer.presence, Presence::Online | Presence::Idle) {
                        let reply_text = self.next_mock_reply(&content, &peer.display_name);
                        let now = Instant::now();
                        self.scheduled_replies.push(ScheduledReply {
                            conversation_id,
                            peer_id: peer.id,
                            content: reply_text,
                            typing_started: false,
                            typing_at: now + Duration::from_millis(350),
                            deliver_at: now + Duration::from_millis(1450),
                        });
                    }
                }
            }
            BackendCommand::EditMessage {
                conversation_id,
                message_id,
                new_content,
            } => {
                self.pending_events.push_back(BackendEvent::MessageEdited {
                    conversation_id,
                    message_id,
                    new_content,
                    edited_at: Utc::now(),
                });
            }
            BackendCommand::DeleteMessage {
                conversation_id,
                message_id,
            } => {
                self.pending_events.push_back(BackendEvent::MessageDeleted {
                    conversation_id,
                    message_id,
                });
            }
            BackendCommand::MarkRead { .. } => {}
            BackendCommand::StartConversation {
                handle,
                display_name,
            } => {
                let clean_handle = handle.trim().trim_start_matches('@').to_lowercase();
                if clean_handle.is_empty() {
                    self.pending_events.push_back(BackendEvent::ErrorBanner(
                        "Please enter a valid username to start a DM.".to_string(),
                    ));
                    return;
                }

                let name = display_name
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| {
                        let mut chars = clean_handle.chars();
                        match chars.next() {
                            None => clean_handle.clone(),
                            Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                        }
                    });

                let (avatar_color, banner_color) = Self::pick_color(&clean_handle);
                let peer = User {
                    id: UserId::random(),
                    display_name: name,
                    handle: clean_handle,
                    presence: Presence::Online,
                    status_text: Some("Available for 1:1 chat".to_string()),
                    about_me: "New direct message contact (Demo Mode).".to_string(),
                    member_since: "Dec 2026".to_string(),
                    avatar_color,
                    banner_color,
                    avatar_image: None,
                    banner_image: None,
                };
                let conv_id = ConversationId::random();
                self.peers.push((conv_id.clone(), peer.clone()));
                self.pending_events
                    .push_back(BackendEvent::ConversationCreated(DirectConversation {
                        id: conv_id,
                        peer,
                        messages: Vec::new(),
                        unread_count: 0,
                        peer_typing: false,
                        pinned: false,
                        note: String::new(),
                    }));
            }
            BackendCommand::SetPresence { presence } => {
                self.current_user.presence = presence;
            }
            BackendCommand::SendTyping { .. } => {}
            BackendCommand::UpdateProfile {
                display_name,
                status_text,
                about_me,
                avatar_color,
                banner_color,
                avatar_image,
                banner_image,
            } => {
                self.current_user.display_name = display_name;
                self.current_user.status_text = status_text;
                self.current_user.about_me = about_me;
                self.current_user.avatar_color = avatar_color;
                self.current_user.banner_color = banner_color;
                self.current_user.avatar_image = avatar_image;
                self.current_user.banner_image = banner_image;
            }
            BackendCommand::Reconnect { config } => {
                if !config.display_name.trim().is_empty() {
                    self.current_user.display_name = config.display_name;
                }
                if !config.handle.trim().is_empty() {
                    self.current_user.handle = config.handle.trim_start_matches('@').to_string();
                }
                self.pending_events
                    .push_back(BackendEvent::ConnectionChanged(ConnectionState::MockLocal));
            }
        }
    }

    fn poll_events(&mut self) -> Vec<BackendEvent> {
        let now = Instant::now();
        let mut remaining = Vec::with_capacity(self.scheduled_replies.len());

        for mut item in self.scheduled_replies.drain(..) {
            if !item.typing_started && now >= item.typing_at {
                item.typing_started = true;
                self.pending_events.push_back(BackendEvent::PeerTyping {
                    conversation_id: item.conversation_id.clone(),
                    is_typing: true,
                });
            }

            if now >= item.deliver_at {
                self.pending_events.push_back(BackendEvent::PeerTyping {
                    conversation_id: item.conversation_id.clone(),
                    is_typing: false,
                });
                self.pending_events.push_back(BackendEvent::MessageReceived {
                    conversation_id: item.conversation_id.clone(),
                    message: Message {
                        id: MessageId::random(),
                        conversation_id: item.conversation_id,
                        sender_id: item.peer_id,
                        content: item.content,
                        created_at: Utc::now(),
                        edited_at: None,
                        reply_to: None,
                        attachments: Vec::new(),
                        delivery: MessageDelivery::Sent,
                    },
                });
            } else {
                remaining.push(item);
            }
        }
        self.scheduled_replies = remaining;

        self.pending_events.drain(..).collect()
    }

    fn has_pending_activity(&self) -> bool {
        !self.scheduled_replies.is_empty() || !self.pending_events.is_empty()
    }
}
