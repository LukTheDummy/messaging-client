pub mod remote;

use chrono::{DateTime, Utc};

use crate::models::{
    ConnectionState, ConversationId, DirectConversation, Message, MessageId, Presence,
    ServerConfig, User, UserId,
};

/// Commands sent from the UI/state layer to the active messaging backend.
#[derive(Debug, Clone)]
pub enum BackendCommand {
    SendMessage {
        conversation_id: ConversationId,
        local_id: MessageId,
        content: String,
        reply_to: Option<MessageId>,
    },
    EditMessage {
        conversation_id: ConversationId,
        message_id: MessageId,
        new_content: String,
    },
    DeleteMessage {
        conversation_id: ConversationId,
        message_id: MessageId,
    },
    MarkRead {
        conversation_id: ConversationId,
    },
    StartConversation {
        handle: String,
        display_name: Option<String>,
    },
    SetPresence {
        presence: Presence,
    },
    SendTyping {
        conversation_id: ConversationId,
    },
    UpdateProfile {
        display_name: String,
        status_text: Option<String>,
        about_me: String,
        avatar_color: crate::models::Rgb,
        banner_color: crate::models::Rgb,
        avatar_image: Option<String>,
        banner_image: Option<String>,
    },
    LoadOlderMessages {
        conversation_id: ConversationId,
        before_message_id: Option<MessageId>,
        limit: usize,
    },
    UpdateConversationMeta {
        conversation_id: ConversationId,
        pinned: Option<bool>,
        note: Option<String>,
    },
    Reconnect {
        config: ServerConfig,
    },
}

/// Asynchronous events pushed from the messaging backend back into the client state.
#[derive(Debug, Clone)]
pub enum BackendEvent {
    ConnectionChanged(ConnectionState),
    SyncSnapshot {
        current_user: User,
        conversations: Vec<DirectConversation>,
    },
    MessageSent {
        conversation_id: ConversationId,
        local_id: MessageId,
        message: Message,
    },
    MessageReceived {
        conversation_id: ConversationId,
        message: Message,
    },
    MessageEdited {
        conversation_id: ConversationId,
        message_id: MessageId,
        new_content: String,
        edited_at: DateTime<Utc>,
    },
    MessageDeleted {
        conversation_id: ConversationId,
        message_id: MessageId,
    },
    MessageFailed {
        conversation_id: ConversationId,
        local_id: MessageId,
        error: String,
    },
    ConversationCreated(DirectConversation),
    IncomingConversation(DirectConversation),
    PeerTyping {
        conversation_id: ConversationId,
        is_typing: bool,
    },
    PeerPresenceChanged {
        user_id: UserId,
        presence: Presence,
    },
    OlderMessagesLoaded {
        conversation_id: ConversationId,
        messages: Vec<Message>,
        has_more: bool,
    },
    ErrorBanner(String),
}

/// Pluggable messaging transport trait.
///
/// The UI only interacts with this non-blocking command/event interface.
/// When your server is ready, implement your transport inside [`remote::RemoteBackend`]
/// without touching any UI code.
pub trait MessagingBackend {
    /// Submit a client command to the backend (must not block the UI thread).
    fn send_command(&mut self, cmd: BackendCommand);

    /// Drain any pending events emitted since the last frame.
    fn poll_events(&mut self) -> Vec<BackendEvent>;

    /// Returns true if the backend expects time-based updates soon (e.g. typing timers).
    fn has_pending_activity(&self) -> bool {
        false
    }
}

/// Factory helper to instantiate the remote server backend.
pub fn create_backend(config: &ServerConfig) -> Box<dyn MessagingBackend> {
    Box::new(remote::RemoteBackend::new(config.clone()))
}
