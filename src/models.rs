use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Unique identifier for a user.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct UserId(pub String);

impl UserId {
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    pub fn random() -> Self {
        Self(Uuid::new_v4().to_string())
    }
}

/// Unique identifier for a 1:1 direct-message conversation.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ConversationId(pub String);

impl ConversationId {
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    pub fn random() -> Self {
        Self(Uuid::new_v4().to_string())
    }
}

/// Unique identifier for a chat message.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct MessageId(pub String);

impl MessageId {
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    pub fn random() -> Self {
        Self(Uuid::new_v4().to_string())
    }
}

/// Discord-style user availability status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Presence {
    #[default]
    Online,
    Idle,
    DoNotDisturb,
    Offline,
}

impl Presence {
    pub fn label(self) -> &'static str {
        match self {
            Presence::Online => "Online",
            Presence::Idle => "Idle",
            Presence::DoNotDisturb => "Do Not Disturb",
            Presence::Offline => "Invisible",
        }
    }

    pub fn all() -> [Presence; 4] {
        [
            Presence::Online,
            Presence::Idle,
            Presence::DoNotDisturb,
            Presence::Offline,
        ]
    }
}

/// RGB color triplet (0..=255) for user avatars and profile banners.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Default for Rgb {
    fn default() -> Self {
        Self(88, 101, 242)
    }
}

impl Rgb {
    pub fn to_color32(self) -> egui::Color32 {
        egui::Color32::from_rgb(self.0, self.1, self.2)
    }
}

/// Target slot when picking or encoding a custom profile image.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProfileImageTarget {
    Avatar,
    Banner,
}

/// Profile information for a user (either the local user or a 1:1 DM peer).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct User {
    pub id: UserId,
    pub display_name: String,
    pub handle: String,
    pub presence: Presence,
    pub status_text: Option<String>,
    pub about_me: String,
    pub member_since: String,
    pub avatar_color: Rgb,
    pub banner_color: Rgb,
    #[serde(default)]
    pub avatar_image: Option<String>,
    #[serde(default)]
    pub banner_image: Option<String>,
}

impl User {
    /// Returns 1–2 uppercase initials derived from the user's display name.
    pub fn initials(&self) -> String {
        let parts: Vec<&str> = self.display_name.split_whitespace().collect();
        match parts.as_slice() {
            [] => "?".to_string(),
            [single] => single
                .chars()
                .take(2)
                .collect::<String>()
                .to_uppercase(),
            [first, second, ..] => {
                let mut out = String::new();
                if let Some(c) = first.chars().next() {
                    out.push(c);
                }
                if let Some(c) = second.chars().next() {
                    out.push(c);
                }
                out.to_uppercase()
            }
        }
    }
}

/// Delivery lifecycle state of an outgoing message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum MessageDelivery {
    Sending,
    #[default]
    Sent,
    Failed,
}

/// Type of media or file attached to a message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum AttachmentKind {
    Image {
        width: u32,
        height: u32,
        accent_color: Rgb,
    },
    File {
        size_bytes: u64,
    },
}

/// Media or file attachment embedded in a message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attachment {
    pub id: String,
    pub filename: String,
    pub kind: AttachmentKind,
    pub url: Option<String>,
}

impl Attachment {
    pub fn is_image(&self) -> bool {
        matches!(self.kind, AttachmentKind::Image { .. })
    }

    pub fn is_file(&self) -> bool {
        matches!(self.kind, AttachmentKind::File { .. })
    }

    pub fn size_label(&self) -> String {
        match self.kind {
            AttachmentKind::Image { width, height, .. } => format!("{}×{}", width, height),
            AttachmentKind::File { size_bytes } => {
                if size_bytes >= 1_048_576 {
                    format!("{:.1} MB", size_bytes as f64 / 1_048_576.0)
                } else if size_bytes >= 1024 {
                    format!("{:.1} KB", size_bytes as f64 / 1024.0)
                } else {
                    format!("{} B", size_bytes)
                }
            }
        }
    }
}

/// A single message inside a 1:1 conversation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Message {
    pub id: MessageId,
    pub conversation_id: ConversationId,
    pub sender_id: UserId,
    pub content: String,
    pub created_at: DateTime<Utc>,
    pub edited_at: Option<DateTime<Utc>>,
    pub reply_to: Option<MessageId>,
    #[serde(default)]
    pub attachments: Vec<Attachment>,
    pub delivery: MessageDelivery,
}

impl Message {
    pub fn has_images(&self) -> bool {
        self.attachments.iter().any(Attachment::is_image)
    }

    pub fn has_files(&self) -> bool {
        self.attachments.iter().any(Attachment::is_file)
    }

    pub fn has_links(&self) -> bool {
        self.content.contains("http://") || self.content.contains("https://")
    }

    pub fn extracted_links(&self) -> Vec<String> {
        self.content
            .split_whitespace()
            .filter(|tok| tok.starts_with("http://") || tok.starts_with("https://"))
            .map(|tok| {
                tok.trim_end_matches(|c: char| matches!(c, '.' | ',' | ')' | ']' | '!' | '?'))
                    .to_string()
            })
            .collect()
    }
}

/// A 1:1 direct message conversation between the local user and one peer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DirectConversation {
    pub id: ConversationId,
    pub peer: User,
    pub messages: Vec<Message>,
    pub unread_count: u32,
    pub peer_typing: bool,
    pub pinned: bool,
    pub note: String,
}

impl DirectConversation {
    pub fn last_message(&self) -> Option<&Message> {
        self.messages.last()
    }

    pub fn last_activity(&self) -> Option<DateTime<Utc>> {
        self.messages.last().map(|m| m.created_at)
    }

    pub fn find_message(&self, id: &MessageId) -> Option<&Message> {
        self.messages.iter().find(|m| &m.id == id)
    }
}

/// Backend mode selected in the client.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum BackendMode {
    /// Local simulated backend so the client can be used and tested before the server is ready.
    #[default]
    Mock,
    /// Connects to the user's real backend server (wired in `src/backend/remote.rs`).
    Remote,
}

/// Connection configuration for attaching to the user's server once it is ready.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerConfig {
    pub mode: BackendMode,
    pub server_url: String,
    pub auth_token: String,
    pub display_name: String,
    pub handle: String,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            mode: BackendMode::Mock,
            server_url: "ws://127.0.0.1:8080/ws".to_string(),
            auth_token: String::new(),
            display_name: "You".to_string(),
            handle: "you".to_string(),
        }
    }
}

/// Current network connection state displayed in the UI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectionState {
    MockLocal,
    Disconnected { reason: String },
    Connecting,
    Connected { server_url: String },
}

impl ConnectionState {
    pub fn label(&self) -> &'static str {
        match self {
            ConnectionState::MockLocal => "Demo Mode (Local)",
            ConnectionState::Disconnected { .. } => "Waiting for Server",
            ConnectionState::Connecting => "Connecting...",
            ConnectionState::Connected { .. } => "Connected",
        }
    }
}
