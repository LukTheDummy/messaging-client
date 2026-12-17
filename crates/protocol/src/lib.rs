use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

pub const MAX_HANDLE_LEN: usize = 32;
pub const MAX_MESSAGE_LEN: usize = 4000;
pub const MAX_BIO_LEN: usize = 190;
pub const MAX_PROFILE_IMAGE_LEN: usize = 512 * 1024;

fn default_true() -> bool {
    true
}

mod double_option {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<T, S>(value: &Option<Option<T>>, serializer: S) -> Result<S::Ok, S::Error>
    where
        T: Serialize,
        S: Serializer,
    {
        match value {
            Some(inner) => inner.serialize(serializer),
            None => serializer.serialize_none(),
        }
    }

    pub fn deserialize<'de, T, D>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
    where
        T: Deserialize<'de>,
        D: Deserializer<'de>,
    {
        Ok(Some(Option::deserialize(deserializer)?))
    }
}

/// Wire representation of user presence status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum WirePresence {
    #[default]
    Online,
    Idle,
    DoNotDisturb,
    Offline,
}

/// Wire RGB color triplet for user avatars and profile banners.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireRgb(pub u8, pub u8, pub u8);

/// Wire representation of message delivery state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum WireMessageDelivery {
    Sending,
    #[default]
    Sent,
    Failed,
}

/// Public profile information for a user transmitted over REST and WebSocket.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireUser {
    pub id: String,
    pub display_name: String,
    pub handle: String,
    pub presence: WirePresence,
    pub status_text: Option<String>,
    pub about_me: String,
    pub member_since: String,
    pub avatar_color: WireRgb,
    pub banner_color: WireRgb,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avatar_image: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub banner_image: Option<String>,
}

/// Type of media or file attached to a wire message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WireAttachmentKind {
    Image {
        width: u32,
        height: u32,
        accent_color: WireRgb,
    },
    File {
        size_bytes: u64,
    },
}

/// Media or file attachment embedded in a wire message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireAttachment {
    pub id: String,
    pub filename: String,
    pub kind: WireAttachmentKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

/// Single chat message inside a 1:1 conversation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireMessage {
    pub id: String,
    pub conversation_id: String,
    pub sender_id: String,
    pub content: String,
    pub created_at: DateTime<Utc>,
    pub edited_at: Option<DateTime<Utc>>,
    pub reply_to: Option<String>,
    #[serde(default)]
    pub attachments: Vec<WireAttachment>,
    pub delivery: WireMessageDelivery,
}

/// 1:1 direct message conversation snapshot for a given viewer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WireConversation {
    pub id: String,
    pub peer: WireUser,
    pub messages: Vec<WireMessage>,
    pub unread_count: u32,
    pub peer_typing: bool,
    pub pinned: bool,
    pub note: String,
    #[serde(default)]
    pub has_more_history: bool,
}

/// Frames sent from the client to the WebSocket server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientFrame {
    Authenticate {
        handle: String,
        #[serde(default)]
        display_name: Option<String>,
        #[serde(default)]
        auth_token: Option<String>,
        #[serde(default)]
        presence: WirePresence,
    },
    SendMessage {
        conversation_id: String,
        local_id: String,
        content: String,
        #[serde(default)]
        reply_to: Option<String>,
        #[serde(default)]
        attachments: Vec<WireAttachment>,
    },
    EditMessage {
        conversation_id: String,
        message_id: String,
        new_content: String,
    },
    DeleteMessage {
        conversation_id: String,
        message_id: String,
    },
    MarkRead {
        conversation_id: String,
    },
    StartConversation {
        handle: String,
        #[serde(default)]
        display_name: Option<String>,
    },
    SetPresence {
        presence: WirePresence,
    },
    SendTyping {
        conversation_id: String,
    },
    UpdateProfile {
        #[serde(default)]
        display_name: Option<String>,
        #[serde(
            default,
            with = "double_option",
            skip_serializing_if = "Option::is_none"
        )]
        status_text: Option<Option<String>>,
        #[serde(default)]
        about_me: Option<String>,
        #[serde(default)]
        avatar_color: Option<WireRgb>,
        #[serde(default)]
        banner_color: Option<WireRgb>,
        #[serde(
            default,
            with = "double_option",
            skip_serializing_if = "Option::is_none"
        )]
        avatar_image: Option<Option<String>>,
        #[serde(
            default,
            with = "double_option",
            skip_serializing_if = "Option::is_none"
        )]
        banner_image: Option<Option<String>>,
    },
    UpdateConversationMeta {
        conversation_id: String,
        #[serde(default)]
        pinned: Option<bool>,
        #[serde(default)]
        note: Option<String>,
    },
    LoadMessages {
        conversation_id: String,
        #[serde(default)]
        before_message_id: Option<String>,
        #[serde(default)]
        limit: Option<usize>,
    },
    Ping,
}

/// Frames pushed from the WebSocket server to connected clients.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServerFrame {
    SyncSnapshot {
        current_user: WireUser,
        conversations: Vec<WireConversation>,
    },
    MessageSent {
        conversation_id: String,
        local_id: String,
        message: WireMessage,
    },
    MessageReceived {
        conversation_id: String,
        message: WireMessage,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        conversation: Option<WireConversation>,
    },
    MessageEdited {
        conversation_id: String,
        message_id: String,
        new_content: String,
        edited_at: DateTime<Utc>,
    },
    MessageDeleted {
        conversation_id: String,
        message_id: String,
    },
    MessageFailed {
        conversation_id: String,
        local_id: String,
        error: String,
    },
    ConversationCreated {
        conversation: WireConversation,
        #[serde(default = "default_true")]
        focus: bool,
    },
    PeerTyping {
        conversation_id: String,
        is_typing: bool,
    },
    PeerPresenceChanged {
        user_id: String,
        presence: WirePresence,
    },
    Error {
        message: String,
    },
    MessagesPage {
        conversation_id: String,
        messages: Vec<WireMessage>,
        #[serde(default)]
        has_more: bool,
    },
    Pong,
}

/// Response from `GET /health`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HealthResponse {
    pub status: String,
    pub version: String,
    pub online_users: usize,
    #[serde(default)]
    pub active_connections: usize,
    #[serde(default)]
    pub max_connections: usize,
    #[serde(default)]
    pub uptime_secs: u64,
    #[serde(default = "default_true")]
    pub accepting_connections: bool,
}

/// Public server capabilities and capacity info returned by `GET /api/server/info`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerInfoResponse {
    pub server_name: String,
    pub version: String,
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub public_url: Option<String>,
    pub ws_path: String,
    pub online_users: usize,
    pub active_connections: usize,
    pub max_connections: usize,
    pub accepting_connections: bool,
    pub maintenance_mode: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maintenance_reason: Option<String>,
    pub registration_open: bool,
    pub require_auth: bool,
    pub heartbeat_interval_secs: u64,
    pub uptime_secs: u64,
}

/// Live WebSocket connection info returned by `GET /api/admin/connections`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdminConnectionInfo {
    pub connection_id: String,
    pub user_id: String,
    pub handle: String,
    pub display_name: String,
    pub presence: WirePresence,
    pub remote_ip: String,
    pub connected_at: DateTime<Utc>,
    pub last_activity_at: DateTime<Utc>,
    pub frames_received: u64,
}

/// User summary returned by `GET /api/admin/users`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdminUserInfo {
    pub user: WireUser,
    pub registered: bool,
    pub active_connections: usize,
    pub banned: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ban_reason: Option<String>,
}

/// Persistent user ban entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BannedUserEntry {
    pub user_id: String,
    pub handle: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    pub banned_at: DateTime<Utc>,
}

/// Persistent IP ban entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BannedIpEntry {
    pub ip: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    pub banned_at: DateTime<Utc>,
}

/// Combined ban list returned by `GET /api/admin/bans`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdminBansResponse {
    pub users: Vec<BannedUserEntry>,
    pub ips: Vec<BannedIpEntry>,
}

/// Live-mutable runtime server configuration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdminRuntimeConfig {
    pub server_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub public_url: Option<String>,
    pub max_connections: usize,
    pub max_connections_per_ip: usize,
    pub max_connections_per_user: usize,
    pub registration_open: bool,
    pub maintenance_mode: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub maintenance_reason: Option<String>,
}

/// Request payload for `PATCH /api/admin/config`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct AdminConfigUpdateRequest {
    #[serde(default)]
    pub server_name: Option<String>,
    #[serde(
        default,
        with = "double_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub public_url: Option<Option<String>>,
    #[serde(default)]
    pub max_connections: Option<usize>,
    #[serde(default)]
    pub max_connections_per_ip: Option<usize>,
    #[serde(default)]
    pub max_connections_per_user: Option<usize>,
    #[serde(default)]
    pub registration_open: Option<bool>,
    #[serde(default)]
    pub maintenance_mode: Option<bool>,
    #[serde(
        default,
        with = "double_option",
        skip_serializing_if = "Option::is_none"
    )]
    pub maintenance_reason: Option<Option<String>>,
}

/// Full server diagnostics and telemetry returned by `GET /api/admin/status`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdminServerStatusResponse {
    pub version: String,
    pub bind_addr: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lan_ip: Option<String>,
    pub started_at: DateTime<Utc>,
    pub uptime_secs: u64,
    pub online_users: usize,
    pub active_connections: usize,
    pub pending_connections: usize,
    pub peak_online_users: usize,
    pub peak_connections: usize,
    pub total_connections_accepted: u64,
    pub total_connections_rejected: u64,
    pub total_messages_routed: u64,
    pub total_users: usize,
    pub registered_users: usize,
    pub total_conversations: usize,
    pub total_messages: usize,
    pub banned_users: usize,
    pub banned_ips: usize,
    pub require_auth: bool,
    pub has_server_secret: bool,
    pub trust_proxy: bool,
    pub heartbeat_interval_secs: u64,
    pub heartbeat_timeout_secs: u64,
    pub max_ws_frame_bytes: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub db_path: Option<String>,
    pub config: AdminRuntimeConfig,
}

/// Request payload for kick endpoints.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct KickRequest {
    #[serde(default)]
    pub reason: Option<String>,
}

/// Response payload for kick endpoints.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KickResponse {
    pub disconnected: usize,
}

/// Request payload for `POST /api/admin/users/{handle}/ban`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct BanRequest {
    #[serde(default)]
    pub reason: Option<String>,
}

/// Request payload for `POST /api/admin/bans/ip`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BanIpRequest {
    pub ip: String,
    #[serde(default)]
    pub reason: Option<String>,
}

/// Request payload for `POST /api/admin/broadcast`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BroadcastRequest {
    pub message: String,
}

/// Response payload for `POST /api/admin/broadcast`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BroadcastResponse {
    pub delivered_connections: usize,
}

/// Response payload for `POST /api/admin/db/checkpoint`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DbCheckpointResponse {
    pub busy: i64,
    pub log_frames: i64,
    pub checkpointed_frames: i64,
}

/// Request payload for `POST /api/auth/register`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegisterRequest {
    pub handle: String,
    #[serde(default)]
    pub display_name: Option<String>,
    pub password: String,
}

/// Request payload for `POST /api/auth/login`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoginRequest {
    pub handle: String,
    pub password: String,
}

/// Response payload for `POST /api/auth/register` and `POST /api/auth/login`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthResponse {
    pub user: WireUser,
    pub token: String,
}

/// Standard JSON error payload returned by REST endpoints.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorResponse {
    pub error: String,
}

/// Response payload for `GET /api/conversations/{id}/messages`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessagesPageResponse {
    pub conversation_id: String,
    pub messages: Vec<WireMessage>,
    #[serde(default)]
    pub has_more: bool,
}

/// Response payload for `GET /api/messages/search`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchMessagesResponse {
    pub query: String,
    pub messages: Vec<WireMessage>,
}

/// Normalizes and validates a user handle.
///
/// Trims whitespace, strips leading `@` prefixes, lowercases ASCII characters,
/// and enforces length 1..=32 with characters in `[a-z0-9_.-]`.
pub fn normalize_handle(raw: &str) -> Result<String, String> {
    let cleaned = raw.trim().trim_start_matches('@').to_ascii_lowercase();
    if cleaned.is_empty() {
        return Err("Handle cannot be empty".to_string());
    }
    if cleaned.len() > MAX_HANDLE_LEN {
        return Err(format!(
            "Handle cannot exceed {} characters",
            MAX_HANDLE_LEN
        ));
    }
    if !cleaned
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '.' | '-'))
    {
        return Err(
            "Handle may only contain letters, digits, underscores, hyphens, and periods"
                .to_string(),
        );
    }
    Ok(cleaned)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn sample_user(id: &str, handle: &str) -> WireUser {
        WireUser {
            id: id.to_string(),
            display_name: handle.to_uppercase(),
            handle: handle.to_string(),
            presence: WirePresence::Online,
            status_text: Some("Online in test".to_string()),
            about_me: "Test user".to_string(),
            member_since: "Dec 2026".to_string(),
            avatar_color: WireRgb(88, 101, 242),
            banner_color: WireRgb(64, 78, 237),
            avatar_image: None,
            banner_image: None,
        }
    }

    fn sample_message(id: &str, conv_id: &str, sender_id: &str) -> WireMessage {
        WireMessage {
            id: id.to_string(),
            conversation_id: conv_id.to_string(),
            sender_id: sender_id.to_string(),
            content: "Hello protocol!".to_string(),
            created_at: Utc.with_ymd_and_hms(2026, 12, 15, 7, 0, 0).unwrap(),
            edited_at: None,
            reply_to: None,
            attachments: vec![
                WireAttachment {
                    id: "att_img".to_string(),
                    filename: "mockup.png".to_string(),
                    kind: WireAttachmentKind::Image {
                        width: 1280,
                        height: 800,
                        accent_color: WireRgb(88, 101, 242),
                    },
                    url: None,
                },
                WireAttachment {
                    id: "att_file".to_string(),
                    filename: "spec.json".to_string(),
                    kind: WireAttachmentKind::File { size_bytes: 2048 },
                    url: Some("https://example.com/spec.json".to_string()),
                },
            ],
            delivery: WireMessageDelivery::Sent,
        }
    }

    fn sample_conversation() -> WireConversation {
        WireConversation {
            id: "conv_1".to_string(),
            peer: sample_user("u_bob", "bob"),
            messages: vec![sample_message("m_1", "conv_1", "u_bob")],
            unread_count: 1,
            peer_typing: false,
            pinned: true,
            note: "Friend".to_string(),
            has_more_history: false,
        }
    }

    #[test]
    fn normalize_handle_accepts_valid_inputs() {
        assert_eq!(normalize_handle("  @Alice_01 ").unwrap(), "alice_01");
        assert_eq!(normalize_handle("bob.dev-2").unwrap(), "bob.dev-2");
        assert_eq!(normalize_handle("@@Charlie").unwrap(), "charlie");
    }

    #[test]
    fn normalize_handle_rejects_invalid_inputs() {
        assert!(normalize_handle("").is_err());
        assert!(normalize_handle("   @  ").is_err());
        assert!(normalize_handle("bad handle").is_err());
        assert!(normalize_handle("alice!").is_err());
        let too_long = "a".repeat(MAX_HANDLE_LEN + 1);
        assert!(normalize_handle(&too_long).is_err());
    }

    #[test]
    fn client_frame_json_round_trips() {
        let frames = vec![
            ClientFrame::Authenticate {
                handle: "alice".to_string(),
                display_name: Some("Alice".to_string()),
                auth_token: Some("tok_123".to_string()),
                presence: WirePresence::DoNotDisturb,
            },
            ClientFrame::SendMessage {
                conversation_id: "conv_1".to_string(),
                local_id: "loc_1".to_string(),
                content: "hi".to_string(),
                reply_to: Some("m_0".to_string()),
                attachments: vec![WireAttachment {
                    id: "att_1".to_string(),
                    filename: "preview.png".to_string(),
                    kind: WireAttachmentKind::Image {
                        width: 800,
                        height: 600,
                        accent_color: WireRgb(59, 165, 93),
                    },
                    url: None,
                }],
            },
            ClientFrame::EditMessage {
                conversation_id: "conv_1".to_string(),
                message_id: "m_1".to_string(),
                new_content: "edited".to_string(),
            },
            ClientFrame::DeleteMessage {
                conversation_id: "conv_1".to_string(),
                message_id: "m_1".to_string(),
            },
            ClientFrame::MarkRead {
                conversation_id: "conv_1".to_string(),
            },
            ClientFrame::StartConversation {
                handle: "bob".to_string(),
                display_name: None,
            },
            ClientFrame::SetPresence {
                presence: WirePresence::Idle,
            },
            ClientFrame::SendTyping {
                conversation_id: "conv_1".to_string(),
            },
            ClientFrame::UpdateProfile {
                display_name: Some("Alice W.".to_string()),
                status_text: Some(None),
                about_me: Some("Rustacean".to_string()),
                avatar_color: Some(WireRgb(10, 20, 30)),
                banner_color: Some(WireRgb(40, 50, 60)),
                avatar_image: Some(Some("data:image/png;base64,AAAA".to_string())),
                banner_image: Some(None),
            },
            ClientFrame::UpdateProfile {
                display_name: None,
                status_text: None,
                about_me: None,
                avatar_color: None,
                banner_color: None,
                avatar_image: None,
                banner_image: None,
            },
            ClientFrame::UpdateConversationMeta {
                conversation_id: "conv_1".to_string(),
                pinned: Some(true),
                note: Some("note".to_string()),
            },
            ClientFrame::LoadMessages {
                conversation_id: "conv_1".to_string(),
                before_message_id: Some("m_1".to_string()),
                limit: Some(50),
            },
            ClientFrame::Ping,
        ];

        for frame in frames {
            let json = serde_json::to_string(&frame).expect("serialize client frame");
            let parsed: ClientFrame = serde_json::from_str(&json).expect("deserialize client frame");
            assert_eq!(parsed, frame);
        }
    }

    #[test]
    fn server_frame_json_round_trips() {
        let ts = Utc.with_ymd_and_hms(2026, 12, 15, 7, 30, 0).unwrap();
        let conv = sample_conversation();
        let msg = sample_message("m_2", "conv_1", "u_alice");

        let frames = vec![
            ServerFrame::SyncSnapshot {
                current_user: sample_user("u_alice", "alice"),
                conversations: vec![conv.clone()],
            },
            ServerFrame::MessageSent {
                conversation_id: "conv_1".to_string(),
                local_id: "loc_1".to_string(),
                message: msg.clone(),
            },
            ServerFrame::MessageReceived {
                conversation_id: "conv_1".to_string(),
                message: msg.clone(),
                conversation: None,
            },
            ServerFrame::MessageReceived {
                conversation_id: "conv_1".to_string(),
                message: msg.clone(),
                conversation: Some(conv.clone()),
            },
            ServerFrame::MessageEdited {
                conversation_id: "conv_1".to_string(),
                message_id: "m_1".to_string(),
                new_content: "new".to_string(),
                edited_at: ts,
            },
            ServerFrame::MessageDeleted {
                conversation_id: "conv_1".to_string(),
                message_id: "m_1".to_string(),
            },
            ServerFrame::MessageFailed {
                conversation_id: "conv_1".to_string(),
                local_id: "loc_1".to_string(),
                error: "failed".to_string(),
            },
            ServerFrame::ConversationCreated {
                conversation: conv,
                focus: false,
            },
            ServerFrame::PeerTyping {
                conversation_id: "conv_1".to_string(),
                is_typing: true,
            },
            ServerFrame::PeerPresenceChanged {
                user_id: "u_bob".to_string(),
                presence: WirePresence::Offline,
            },
            ServerFrame::Error {
                message: "bad request".to_string(),
            },
            ServerFrame::MessagesPage {
                conversation_id: "conv_1".to_string(),
                messages: vec![msg],
                has_more: true,
            },
            ServerFrame::Pong,
        ];

        for frame in frames {
            let json = serde_json::to_string(&frame).expect("serialize server frame");
            let parsed: ServerFrame = serde_json::from_str(&json).expect("deserialize server frame");
            assert_eq!(parsed, frame);
        }

        // Verify `focus` defaults to true if omitted in older frames.
        let raw_created = r#"{"type":"conversation_created","conversation":{"id":"c","peer":{"id":"u","display_name":"U","handle":"u","presence":"online","status_text":null,"about_me":"","member_since":"Dec 2026","avatar_color":[1,2,3],"banner_color":[4,5,6]},"messages":[],"unread_count":0,"peer_typing":false,"pinned":false,"note":""}}"#;
        let parsed: ServerFrame = serde_json::from_str(raw_created).unwrap();
        assert!(matches!(
            parsed,
            ServerFrame::ConversationCreated { focus: true, .. }
        ));
    }

    #[test]
    fn health_response_backwards_compatible_and_admin_dtos_round_trip() {
        let minimal_health = r#"{"status":"ok","version":"0.1.0","online_users":3}"#;
        let parsed_health: HealthResponse = serde_json::from_str(minimal_health).unwrap();
        assert_eq!(parsed_health.online_users, 3);
        assert_eq!(parsed_health.active_connections, 0);
        assert_eq!(parsed_health.max_connections, 0);
        assert_eq!(parsed_health.uptime_secs, 0);
        assert!(parsed_health.accepting_connections);

        let ts = Utc.with_ymd_and_hms(2026, 12, 15, 8, 0, 0).unwrap();
        let status = AdminServerStatusResponse {
            version: "0.1.0".to_string(),
            bind_addr: "0.0.0.0:8080".to_string(),
            lan_ip: Some("192.168.1.50".to_string()),
            started_at: ts,
            uptime_secs: 42,
            online_users: 5,
            active_connections: 7,
            pending_connections: 1,
            peak_online_users: 6,
            peak_connections: 8,
            total_connections_accepted: 100,
            total_connections_rejected: 2,
            total_messages_routed: 250,
            total_users: 10,
            registered_users: 4,
            total_conversations: 12,
            total_messages: 300,
            banned_users: 1,
            banned_ips: 1,
            require_auth: false,
            has_server_secret: true,
            trust_proxy: false,
            heartbeat_interval_secs: 20,
            heartbeat_timeout_secs: 60,
            max_ws_frame_bytes: 2 * 1024 * 1024,
            db_path: Some("relay.db".to_string()),
            config: AdminRuntimeConfig {
                server_name: "Relay".to_string(),
                public_url: Some("wss://chat.example.com/ws".to_string()),
                max_connections: 1000,
                max_connections_per_ip: 20,
                max_connections_per_user: 10,
                registration_open: true,
                maintenance_mode: false,
                maintenance_reason: None,
            },
        };
        let status_json = serde_json::to_string(&status).unwrap();
        let status_back: AdminServerStatusResponse = serde_json::from_str(&status_json).unwrap();
        assert_eq!(status_back, status);

        let patch_json = r#"{"public_url":null,"maintenance_mode":true,"maintenance_reason":"Upgrading"}"#;
        let patch: AdminConfigUpdateRequest = serde_json::from_str(patch_json).unwrap();
        assert_eq!(patch.public_url, Some(None));
        assert_eq!(patch.maintenance_mode, Some(true));
        assert_eq!(patch.maintenance_reason, Some(Some("Upgrading".to_string())));
        assert_eq!(patch.max_connections, None);

        let server_info = ServerInfoResponse {
            server_name: "Relay".to_string(),
            version: "0.1.0".to_string(),
            status: "ok".to_string(),
            public_url: None,
            ws_path: "/ws".to_string(),
            online_users: 5,
            active_connections: 7,
            max_connections: 1000,
            accepting_connections: true,
            maintenance_mode: false,
            maintenance_reason: None,
            registration_open: true,
            require_auth: false,
            heartbeat_interval_secs: 20,
            uptime_secs: 42,
        };
        let info_json = serde_json::to_string(&server_info).unwrap();
        let info_back: ServerInfoResponse = serde_json::from_str(&info_json).unwrap();
        assert_eq!(info_back, server_info);

        let msg = sample_message("m_10", "conv_1", "u_alice");
        let page = MessagesPageResponse {
            conversation_id: "conv_1".to_string(),
            messages: vec![msg.clone()],
            has_more: true,
        };
        let page_json = serde_json::to_string(&page).unwrap();
        let page_back: MessagesPageResponse = serde_json::from_str(&page_json).unwrap();
        assert_eq!(page_back, page);

        let legacy_page: MessagesPageResponse =
            serde_json::from_str(r#"{"conversation_id":"conv_1","messages":[]}"#).unwrap();
        assert!(!legacy_page.has_more);

        let search_resp = SearchMessagesResponse {
            query: "protocol".to_string(),
            messages: vec![msg],
        };
        let search_json = serde_json::to_string(&search_resp).unwrap();
        let search_back: SearchMessagesResponse = serde_json::from_str(&search_json).unwrap();
        assert_eq!(search_back, search_resp);

        let legacy_status_json = status_json.replace(r#","db_path":"relay.db""#, "");
        let legacy_status: AdminServerStatusResponse =
            serde_json::from_str(&legacy_status_json).unwrap();
        assert_eq!(legacy_status.db_path, None);
    }
}
