use std::collections::VecDeque;

use crate::backend::{BackendCommand, BackendEvent, MessagingBackend};
use crate::models::{ConnectionState, Presence, Rgb, ServerConfig, User, UserId};

/// Skeleton backend for connecting to your custom messaging server once it is ready.
///
/// # How to wire up your server
///
/// 1. Add your preferred transport crate to `Cargo.toml` (for example `tokio` + `tokio-tungstenite`,
///    `reqwest`, `tonic`, or raw `std::net::TcpStream`).
/// 2. Spawn a background worker thread / Tokio runtime in [`RemoteBackend::new`] that holds:
///    - an outbound command channel (`mpsc::Sender<BackendCommand>`)
///    - an inbound event channel (`mpsc::Receiver<BackendEvent>`)
/// 3. In [`RemoteBackend::send_command`], forward commands over the outbound channel so the UI
///    thread never blocks.
/// 4. In [`RemoteBackend::poll_events`], drain `try_recv()` from the inbound channel and return
///    the resulting [`BackendEvent`] values.
///
/// Because the UI only talks to [`MessagingBackend`], no changes to `src/ui/` are required!
pub struct RemoteBackend {
    config: ServerConfig,
    pending_events: VecDeque<BackendEvent>,
}

impl RemoteBackend {
    pub fn new(config: ServerConfig) -> Self {
        let mut pending_events = VecDeque::new();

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
                config.handle.trim_start_matches('@').to_string()
            },
            presence: Presence::Offline,
            status_text: Some("Waiting for server".to_string()),
            about_me: "Configured for remote server connection.".to_string(),
            member_since: "Dec 2026".to_string(),
            avatar_color: Rgb(88, 101, 242),
            banner_color: Rgb(64, 78, 237),
        };

        pending_events.push_back(BackendEvent::SyncSnapshot {
            current_user,
            conversations: Vec::new(),
        });

        pending_events.push_back(BackendEvent::ConnectionChanged(
            ConnectionState::Disconnected {
                reason: format!(
                    "Remote transport stub active ({}). Wire your protocol in src/backend/remote.rs or switch back to Demo Mode.",
                    config.server_url
                ),
            },
        ));

        Self {
            config,
            pending_events,
        }
    }
}

impl MessagingBackend for RemoteBackend {
    fn send_command(&mut self, cmd: BackendCommand) {
        match cmd {
            BackendCommand::SendMessage {
                conversation_id,
                local_id,
                ..
            } => {
                // TODO: Forward to your server socket / HTTP endpoint.
                self.pending_events.push_back(BackendEvent::MessageFailed {
                    conversation_id,
                    local_id,
                    error: format!(
                        "Not connected to {} — wire src/backend/remote.rs when server is ready.",
                        self.config.server_url
                    ),
                });
            }
            BackendCommand::StartConversation { .. } => {
                // TODO: Resolve user handle via your server API and emit ConversationCreated.
                self.pending_events.push_back(BackendEvent::ErrorBanner(
                    "Cannot start a remote DM yet: wire src/backend/remote.rs to your server."
                        .to_string(),
                ));
            }
            BackendCommand::Reconnect { config } => {
                self.config = config;
                // TODO: Tear down existing socket and establish a new connection to `self.config.server_url`.
                self.pending_events.push_back(BackendEvent::ConnectionChanged(
                    ConnectionState::Disconnected {
                        reason: format!(
                            "Ready to connect to {} once transport is implemented in src/backend/remote.rs.",
                            self.config.server_url
                        ),
                    },
                ));
            }
            BackendCommand::EditMessage { .. }
            | BackendCommand::DeleteMessage { .. }
            | BackendCommand::MarkRead { .. }
            | BackendCommand::SetPresence { .. }
            | BackendCommand::SendTyping { .. } => {
                // TODO: Serialize and send over your server connection.
            }
        }
    }

    fn poll_events(&mut self) -> Vec<BackendEvent> {
        self.pending_events.drain(..).collect()
    }
}
