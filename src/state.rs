use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc;

use chrono::Utc;
use messaging_protocol::MAX_BIO_LEN;

use crate::backend::{create_backend, BackendCommand, BackendEvent, MessagingBackend};
use crate::models::{
    ConnectionState, ConversationId, DirectConversation, Message, MessageDelivery, MessageId,
    Presence, ProfileImageTarget, Rgb, ServerConfig, User, UserId,
};

/// Active editing target in the message composer.
#[derive(Debug, Clone)]
pub struct EditingMessage {
    pub conversation_id: ConversationId,
    pub message_id: MessageId,
    pub original_content: String,
}

/// Active reply target in the message composer.
#[derive(Debug, Clone)]
pub struct ReplyingTo {
    pub conversation_id: ConversationId,
    pub message_id: MessageId,
    pub author_name: String,
    pub preview: String,
}

/// Editable draft state inside the Discord-style Edit User Profile modal.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProfileDraft {
    pub display_name: String,
    pub status_text: String,
    pub about_me: String,
    pub avatar_color: Rgb,
    pub banner_color: Rgb,
    pub avatar_image: Option<String>,
    pub banner_image: Option<String>,
    pub error: Option<String>,
}

impl ProfileDraft {
    pub fn from_user(user: &User) -> Self {
        Self {
            display_name: user.display_name.clone(),
            status_text: user.status_text.clone().unwrap_or_default(),
            about_me: user.about_me.clone(),
            avatar_color: user.avatar_color,
            banner_color: user.banner_color,
            avatar_image: user.avatar_image.clone(),
            banner_image: user.banner_image.clone(),
            error: None,
        }
    }
}

/// Discord-style sections inside the message search results drawer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SearchSection {
    #[default]
    Messages,
    Images,
    Links,
    Files,
}

impl SearchSection {
    pub fn label(self) -> &'static str {
        match self {
            SearchSection::Messages => "Messages",
            SearchSection::Images => "Images",
            SearchSection::Links => "Links",
            SearchSection::Files => "Files",
        }
    }

    pub fn all() -> [SearchSection; 4] {
        [
            SearchSection::Messages,
            SearchSection::Images,
            SearchSection::Links,
            SearchSection::Files,
        ]
    }
}

/// Whether search scans only the active 1:1 DM or all direct messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SearchScope {
    #[default]
    CurrentDm,
    AllDms,
}

/// Per-section hit counts for the active search query & scope.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SearchCounts {
    pub messages: usize,
    pub images: usize,
    pub links: usize,
    pub files: usize,
}

impl SearchCounts {
    pub fn for_section(self, section: SearchSection) -> usize {
        match section {
            SearchSection::Messages => self.messages,
            SearchSection::Images => self.images,
            SearchSection::Links => self.links,
            SearchSection::Files => self.files,
        }
    }
}

/// A single matched message returned by the search engine.
#[derive(Debug, Clone)]
pub struct SearchHit {
    pub conversation_id: ConversationId,
    pub peer_name: String,
    pub peer_handle: String,
    pub author_name: String,
    pub author_initials: String,
    pub author_color: Rgb,
    pub author_avatar_image: Option<String>,
    pub message: Message,
}

/// Modal dialog currently displayed on top of the client.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActiveModal {
    None,
    NewDm,
    ServerSettings,
    EditProfile,
}

/// Complete client application state (decoupled from egui rendering so it can be unit-tested).
pub struct AppState {
    pub config: ServerConfig,
    pub connection: ConnectionState,
    pub current_user: User,
    pub conversations: Vec<DirectConversation>,
    pub active_conversation_id: Option<ConversationId>,

    /// Per-conversation unsent message drafts.
    pub drafts: HashMap<ConversationId, String>,

    /// Sidebar DM filter query.
    pub dm_search: String,

    /// Discord-style right-side message search bar & sectioned results panel.
    pub search_panel_open: bool,
    pub chat_search: String,
    pub search_section: SearchSection,
    pub search_scope: SearchScope,
    pub focus_search_requested: bool,

    /// Highlighted / scroll-target message when jumping from search results.
    pub highlighted_message: Option<MessageId>,
    pub scroll_to_message: Option<MessageId>,
    pub(crate) scroll_to_message_passes: u8,

    /// Whether the right-hand Discord User Profile panel is visible.
    pub show_profile_panel: bool,

    /// Active composer reply or edit state.
    pub replying_to: Option<ReplyingTo>,
    pub editing: Option<EditingMessage>,

    /// Transient error / info banner.
    pub banner_message: Option<String>,

    /// Requests the chat scroll area to stick/scroll to the bottom on the next frame.
    pub scroll_to_bottom: bool,

    /// Modal state + modal form buffers.
    pub modal: ActiveModal,
    pub new_dm_handle: String,
    pub new_dm_display_name: String,
    pub settings_draft: ServerConfig,
    pub profile_draft: ProfileDraft,
    pending_file_pick: Option<(ProfileImageTarget, mpsc::Receiver<Option<PathBuf>>)>,

    backend: Box<dyn MessagingBackend>,
}

impl AppState {
    pub fn new(config: ServerConfig) -> Self {
        let backend = create_backend(&config);
        Self::with_backend(config, backend)
    }

    /// Construct with an explicit custom backend (useful for tests or custom transports).
    pub fn with_backend(config: ServerConfig, backend: Box<dyn MessagingBackend>) -> Self {
        let fallback_user = User {
            id: UserId::new("local"),
            display_name: config.display_name.clone(),
            handle: config.handle.clone(),
            presence: Presence::Online,
            status_text: None,
            about_me: String::new(),
            member_since: "Dec 2026".to_string(),
            avatar_color: Rgb(88, 101, 242),
            banner_color: Rgb(64, 78, 237),
            avatar_image: None,
            banner_image: None,
        };
        let initial_profile_draft = ProfileDraft::from_user(&fallback_user);

        let mut state = Self {
            settings_draft: config.clone(),
            config,
            connection: ConnectionState::Connecting,
            current_user: fallback_user,
            conversations: Vec::new(),
            active_conversation_id: None,
            drafts: HashMap::new(),
            dm_search: String::new(),
            search_panel_open: false,
            chat_search: String::new(),
            search_section: SearchSection::Messages,
            search_scope: SearchScope::CurrentDm,
            focus_search_requested: false,
            highlighted_message: None,
            scroll_to_message: None,
            scroll_to_message_passes: 0,
            show_profile_panel: true,
            replying_to: None,
            editing: None,
            banner_message: None,
            scroll_to_bottom: true,
            modal: ActiveModal::None,
            new_dm_handle: String::new(),
            new_dm_display_name: String::new(),
            profile_draft: initial_profile_draft,
            pending_file_pick: None,
            backend,
        };
        state.poll_backend();
        state
    }

    pub fn has_pending_backend_activity(&self) -> bool {
        self.backend.has_pending_activity()
    }

    /// Drain all queued backend events and apply them to client state.
    pub fn poll_backend(&mut self) {
        let events = self.backend.poll_events();
        for event in events {
            self.apply_event(event);
        }
    }

    fn apply_event(&mut self, event: BackendEvent) {
        match event {
            BackendEvent::ConnectionChanged(conn) => {
                if !matches!(conn, ConnectionState::Connected { .. }) {
                    for conv in &mut self.conversations {
                        conv.loading_older_messages = false;
                    }
                }
                self.connection = conn;
            }
            BackendEvent::SyncSnapshot {
                current_user,
                conversations,
            } => {
                self.current_user = current_user;
                self.conversations = conversations;
                self.sort_conversations();
                let active_missing = self
                    .active_conversation_id
                    .as_ref()
                    .is_none_or(|id| !self.conversations.iter().any(|c| &c.id == id));
                if active_missing {
                    self.active_conversation_id =
                        self.conversations.first().map(|c| c.id.clone());
                }
                self.scroll_to_bottom = true;
            }
            BackendEvent::MessageSent {
                conversation_id,
                local_id,
                message,
            } => {
                if let Some(conv) = self.conversation_mut(&conversation_id) {
                    if let Some(existing) = conv.messages.iter_mut().find(|m| m.id == local_id) {
                        *existing = message;
                    } else {
                        conv.messages.push(message);
                    }
                }
                self.sort_conversations();
                if self.active_conversation_id.as_ref() == Some(&conversation_id) {
                    self.scroll_to_bottom = true;
                }
            }
            BackendEvent::MessageReceived {
                conversation_id,
                message,
            } => {
                let is_active = self.active_conversation_id.as_ref() == Some(&conversation_id);
                let mut inserted = false;
                if let Some(conv) = self.conversation_mut(&conversation_id) {
                    if !conv.messages.iter().any(|m| m.id == message.id) {
                        conv.messages.push(message);
                        inserted = true;
                        if !is_active {
                            conv.unread_count += 1;
                        }
                    }
                }
                if inserted && is_active {
                    self.backend.send_command(BackendCommand::MarkRead {
                        conversation_id: conversation_id.clone(),
                    });
                }
                self.sort_conversations();
                if is_active {
                    self.scroll_to_bottom = true;
                }
            }
            BackendEvent::MessageEdited {
                conversation_id,
                message_id,
                new_content,
                edited_at,
            } => {
                if let Some(conv) = self.conversation_mut(&conversation_id) {
                    if let Some(msg) = conv.messages.iter_mut().find(|m| m.id == message_id) {
                        msg.content = new_content;
                        msg.edited_at = Some(edited_at);
                    }
                }
            }
            BackendEvent::MessageDeleted {
                conversation_id,
                message_id,
            } => {
                if let Some(conv) = self.conversation_mut(&conversation_id) {
                    conv.messages.retain(|m| m.id != message_id);
                }
            }
            BackendEvent::MessageFailed {
                conversation_id,
                local_id,
                error,
            } => {
                if let Some(conv) = self.conversation_mut(&conversation_id) {
                    if let Some(msg) = conv.messages.iter_mut().find(|m| m.id == local_id) {
                        msg.delivery = MessageDelivery::Failed;
                    }
                }
                self.banner_message = Some(error);
            }
            BackendEvent::ConversationCreated(conv) => {
                let id = conv.id.clone();
                if !self.conversations.iter().any(|c| c.id == id) {
                    self.conversations.insert(0, conv);
                }
                self.select_conversation(id);
            }
            BackendEvent::IncomingConversation(conv) => {
                let id = conv.id.clone();
                if !self.conversations.iter().any(|c| c.id == id) {
                    self.conversations.push(conv);
                    self.sort_conversations();
                }
            }
            BackendEvent::PeerTyping {
                conversation_id,
                is_typing,
            } => {
                if let Some(conv) = self.conversation_mut(&conversation_id) {
                    conv.peer_typing = is_typing;
                }
            }
            BackendEvent::PeerPresenceChanged { user_id, presence } => {
                for conv in &mut self.conversations {
                    if conv.peer.id == user_id {
                        conv.peer.presence = presence;
                    }
                }
            }
            BackendEvent::OlderMessagesLoaded {
                conversation_id,
                messages,
                has_more,
            } => {
                if let Some(conv) = self.conversation_mut(&conversation_id) {
                    conv.loading_older_messages = false;
                    conv.has_more_history = has_more;
                    let older: Vec<Message> = messages
                        .into_iter()
                        .filter(|m| !conv.messages.iter().any(|existing| existing.id == m.id))
                        .collect();
                    if !older.is_empty() {
                        let mut combined = older;
                        combined.append(&mut conv.messages);
                        conv.messages = combined;
                    }
                }
            }
            BackendEvent::ErrorBanner(err) => {
                for conv in &mut self.conversations {
                    conv.loading_older_messages = false;
                }
                self.banner_message = Some(err);
            }
        }
    }

    pub fn active_conversation(&self) -> Option<&DirectConversation> {
        let id = self.active_conversation_id.as_ref()?;
        self.conversations.iter().find(|c| &c.id == id)
    }

    pub fn active_conversation_mut(&mut self) -> Option<&mut DirectConversation> {
        let id = self.active_conversation_id.clone()?;
        self.conversations.iter_mut().find(|c| c.id == id)
    }

    pub fn conversation(&self, id: &ConversationId) -> Option<&DirectConversation> {
        self.conversations.iter().find(|c| &c.id == id)
    }

    pub fn conversation_mut(&mut self, id: &ConversationId) -> Option<&mut DirectConversation> {
        self.conversations.iter_mut().find(|c| &c.id == id)
    }

    pub fn select_conversation(&mut self, id: ConversationId) {
        self.active_conversation_id = Some(id.clone());
        self.replying_to = None;
        self.editing = None;
        self.highlighted_message = None;
        self.scroll_to_message = None;
        self.scroll_to_message_passes = 0;
        self.scroll_to_bottom = true;

        if let Some(conv) = self.conversation_mut(&id) {
            if conv.unread_count > 0 {
                conv.unread_count = 0;
                self.backend
                    .send_command(BackendCommand::MarkRead { conversation_id: id });
            }
        }
    }

    /// Close/hide a DM conversation from the sidebar list (like Discord's "Close DM").
    pub fn close_conversation(&mut self, id: &ConversationId) {
        self.conversations.retain(|c| &c.id != id);
        if self.active_conversation_id.as_ref() == Some(id) {
            self.active_conversation_id = self.conversations.first().map(|c| c.id.clone());
            self.replying_to = None;
            self.editing = None;
        }
    }

    pub fn open_search(&mut self, section: Option<SearchSection>) {
        self.search_panel_open = true;
        if let Some(sec) = section {
            self.search_section = sec;
        }
        self.focus_search_requested = true;
    }

    pub fn close_search(&mut self) {
        self.search_panel_open = false;
        self.chat_search.clear();
        self.highlighted_message = None;
        self.scroll_to_message = None;
        self.scroll_to_message_passes = 0;
    }

    /// Jump directly to a matched message from the search drawer and highlight it in chat.
    pub fn jump_to_message(&mut self, conversation_id: ConversationId, message_id: MessageId) {
        if self.active_conversation_id.as_ref() != Some(&conversation_id) {
            self.select_conversation(conversation_id);
        }
        self.highlighted_message = Some(message_id.clone());
        self.scroll_to_message = Some(message_id);
        self.scroll_to_message_passes = 2;
        self.scroll_to_bottom = false;
    }

    /// Returns whether a message matches the current text query (content, attachment filename, or author).
    fn message_matches_query(&self, conv: &DirectConversation, msg: &Message, query: &str) -> bool {
        if query.is_empty() {
            return true;
        }
        if msg.content.to_lowercase().contains(query) {
            return true;
        }
        if msg
            .attachments
            .iter()
            .any(|a| a.filename.to_lowercase().contains(query))
        {
            return true;
        }
        let author = if msg.sender_id == self.current_user.id {
            &self.current_user
        } else {
            &conv.peer
        };
        author.display_name.to_lowercase().contains(query)
            || author.handle.to_lowercase().contains(query)
    }

    fn scoped_conversations(&self) -> Vec<&DirectConversation> {
        match self.search_scope {
            SearchScope::CurrentDm => self.active_conversation().into_iter().collect(),
            SearchScope::AllDms => self.conversations.iter().collect(),
        }
    }

    /// Compute Discord-style hit counts across Messages, Images, Links, and Files.
    pub fn search_counts(&self) -> SearchCounts {
        let query = self.chat_search.trim().to_lowercase();
        let mut counts = SearchCounts::default();

        for conv in self.scoped_conversations() {
            for msg in &conv.messages {
                if !self.message_matches_query(conv, msg, &query) {
                    continue;
                }
                counts.messages += 1;
                if msg.has_images() {
                    counts.images += 1;
                }
                if msg.has_links() {
                    counts.links += 1;
                }
                if msg.has_files() {
                    counts.files += 1;
                }
            }
        }
        counts
    }

    /// Return matching messages for the active [`SearchSection`] and [`SearchScope`], newest first.
    pub fn search_results(&self) -> Vec<SearchHit> {
        let query = self.chat_search.trim().to_lowercase();
        let mut hits = Vec::new();

        for conv in self.scoped_conversations() {
            for msg in &conv.messages {
                if !self.message_matches_query(conv, msg, &query) {
                    continue;
                }
                let in_section = match self.search_section {
                    SearchSection::Messages => true,
                    SearchSection::Images => msg.has_images(),
                    SearchSection::Links => msg.has_links(),
                    SearchSection::Files => msg.has_files(),
                };
                if !in_section {
                    continue;
                }

                let author = if msg.sender_id == self.current_user.id {
                    &self.current_user
                } else {
                    &conv.peer
                };

                hits.push(SearchHit {
                    conversation_id: conv.id.clone(),
                    peer_name: conv.peer.display_name.clone(),
                    peer_handle: conv.peer.handle.clone(),
                    author_name: author.display_name.clone(),
                    author_initials: author.initials(),
                    author_color: author.avatar_color,
                    author_avatar_image: author.avatar_image.clone(),
                    message: msg.clone(),
                });
            }
        }

        // Most recent messages first, just like Discord's "New" sort order.
        hits.sort_by_key(|a| std::cmp::Reverse(a.message.created_at));
        hits
    }

    pub fn current_draft(&mut self) -> String {
        match &self.active_conversation_id {
            Some(id) => self.drafts.get(id).cloned().unwrap_or_default(),
            None => String::new(),
        }
    }

    pub fn set_current_draft(&mut self, text: String) {
        if let Some(id) = self.active_conversation_id.clone() {
            let changed = self
                .drafts
                .get(&id)
                .map(|prev| prev != &text)
                .unwrap_or(!text.is_empty());
            let should_notify_typing =
                changed && !text.trim().is_empty() && self.editing.is_none();
            self.drafts.insert(id.clone(), text);
            if should_notify_typing {
                self.backend
                    .send_command(BackendCommand::SendTyping { conversation_id: id });
            }
        }
    }

    /// Submit either a new message or an edit to an existing message.
    pub fn submit_composer(&mut self) {
        let Some(conv_id) = self.active_conversation_id.clone() else {
            return;
        };

        let raw = self.drafts.get(&conv_id).cloned().unwrap_or_default();
        let content = raw.trim().to_string();
        if content.is_empty() {
            return;
        }

        if let Some(edit) = self.editing.take() {
            self.drafts.insert(conv_id.clone(), String::new());
            if content != edit.original_content {
                self.backend.send_command(BackendCommand::EditMessage {
                    conversation_id: edit.conversation_id,
                    message_id: edit.message_id,
                    new_content: content,
                });
            }
            return;
        }

        let reply_to = self
            .replying_to
            .take()
            .filter(|r| r.conversation_id == conv_id)
            .map(|r| r.message_id);

        let local_id = MessageId::random();
        let optimistic = Message {
            id: local_id.clone(),
            conversation_id: conv_id.clone(),
            sender_id: self.current_user.id.clone(),
            content: content.clone(),
            created_at: Utc::now(),
            edited_at: None,
            reply_to: reply_to.clone(),
            attachments: Vec::new(),
            delivery: MessageDelivery::Sending,
        };

        if let Some(conv) = self.conversation_mut(&conv_id) {
            conv.messages.push(optimistic);
        }
        self.drafts.insert(conv_id.clone(), String::new());
        self.scroll_to_bottom = true;

        self.backend.send_command(BackendCommand::SendMessage {
            conversation_id: conv_id,
            local_id,
            content,
            reply_to,
        });
    }

    pub fn start_reply(&mut self, conversation_id: ConversationId, message: &Message) {
        let author_name = if message.sender_id == self.current_user.id {
            self.current_user.display_name.clone()
        } else {
            self.conversation(&conversation_id)
                .map(|c| c.peer.display_name.clone())
                .unwrap_or_else(|| "User".to_string())
        };
        let preview = truncate_preview(&message.content, 80);
        self.editing = None;
        self.replying_to = Some(ReplyingTo {
            conversation_id,
            message_id: message.id.clone(),
            author_name,
            preview,
        });
    }

    pub fn start_edit(&mut self, conversation_id: ConversationId, message: &Message) {
        if message.sender_id != self.current_user.id {
            return;
        }
        self.replying_to = None;
        self.editing = Some(EditingMessage {
            conversation_id: conversation_id.clone(),
            message_id: message.id.clone(),
            original_content: message.content.clone(),
        });
        self.drafts.insert(conversation_id, message.content.clone());
    }

    pub fn cancel_composer_mode(&mut self) {
        if let Some(edit) = self.editing.take() {
            self.drafts.insert(edit.conversation_id, String::new());
        }
        self.replying_to = None;
    }

    pub fn delete_message(&mut self, conversation_id: ConversationId, message_id: MessageId) {
        self.backend.send_command(BackendCommand::DeleteMessage {
            conversation_id,
            message_id,
        });
    }

    pub fn load_older_messages(&mut self, conversation_id: ConversationId) {
        let before_message_id = {
            let Some(conv) = self.conversation_mut(&conversation_id) else {
                return;
            };
            if !conv.has_more_history || conv.loading_older_messages {
                return;
            }
            conv.loading_older_messages = true;
            conv.messages.first().map(|m| m.id.clone())
        };

        self.backend.send_command(BackendCommand::LoadOlderMessages {
            conversation_id,
            before_message_id,
            limit: 50,
        });
    }

    pub fn save_conversation_note(&mut self, conversation_id: ConversationId, note: String) {
        if let Some(conv) = self.conversation_mut(&conversation_id) {
            conv.note = note.clone();
        }
        self.backend
            .send_command(BackendCommand::UpdateConversationMeta {
                conversation_id,
                pinned: None,
                note: Some(note),
            });
    }

    pub fn start_new_dm(&mut self, handle: String, display_name: Option<String>) {
        let normalized = handle.trim().trim_start_matches('@').to_lowercase();
        if normalized.is_empty() {
            self.banner_message = Some("Enter a username handle to start a DM.".to_string());
            return;
        }

        // If a DM with this handle already exists, jump right to it.
        if let Some(existing) = self
            .conversations
            .iter()
            .find(|c| c.peer.handle.eq_ignore_ascii_case(&normalized))
            .map(|c| c.id.clone())
        {
            self.select_conversation(existing);
            self.modal = ActiveModal::None;
            self.new_dm_handle.clear();
            self.new_dm_display_name.clear();
            return;
        }

        self.backend.send_command(BackendCommand::StartConversation {
            handle: normalized,
            display_name,
        });
        self.modal = ActiveModal::None;
        self.new_dm_handle.clear();
        self.new_dm_display_name.clear();
    }

    pub fn set_presence(&mut self, presence: Presence) {
        self.current_user.presence = presence;
        self.backend
            .send_command(BackendCommand::SetPresence { presence });
    }

    pub fn open_edit_profile_modal(&mut self) {
        self.profile_draft = ProfileDraft::from_user(&self.current_user);
        self.modal = ActiveModal::EditProfile;
    }

    pub fn reset_profile_draft(&mut self) {
        self.profile_draft = ProfileDraft::from_user(&self.current_user);
    }

    pub fn is_profile_draft_dirty(&self) -> bool {
        let draft = &self.profile_draft;
        let user = &self.current_user;
        let curr_status = user.status_text.as_deref().unwrap_or("");
        draft.display_name != user.display_name
            || draft.status_text != curr_status
            || draft.about_me != user.about_me
            || draft.avatar_color != user.avatar_color
            || draft.banner_color != user.banner_color
            || draft.avatar_image != user.avatar_image
            || draft.banner_image != user.banner_image
    }

    pub fn is_picking_profile_image(&self) -> bool {
        self.pending_file_pick.is_some()
    }

    pub fn start_profile_image_pick(&mut self, target: ProfileImageTarget) {
        if self.pending_file_pick.is_some() {
            return;
        }
        self.profile_draft.error = None;
        let (tx, rx) = mpsc::channel();
        let title = match target {
            ProfileImageTarget::Avatar => "Choose Profile Picture",
            ProfileImageTarget::Banner => "Choose Profile Banner",
        };
        std::thread::spawn(move || {
            let picked = rfd::FileDialog::new()
                .set_title(title)
                .add_filter("Images", &["png", "jpg", "jpeg", "webp", "gif", "bmp"])
                .pick_file();
            let _ = tx.send(picked);
        });
        self.pending_file_pick = Some((target, rx));
    }

    pub fn poll_profile_file_picker(&mut self) -> bool {
        let Some((target, rx)) = self.pending_file_pick.take() else {
            return false;
        };
        match rx.try_recv() {
            Ok(Some(path)) => {
                match crate::ui::media::load_profile_image_from_path(&path, target) {
                    Ok(encoded) => {
                        match target {
                            ProfileImageTarget::Avatar => {
                                self.profile_draft.avatar_image = Some(encoded);
                            }
                            ProfileImageTarget::Banner => {
                                self.profile_draft.banner_image = Some(encoded);
                            }
                        }
                        self.profile_draft.error = None;
                    }
                    Err(err) => {
                        self.profile_draft.error = Some(err);
                    }
                }
                false
            }
            Ok(None) => false,
            Err(mpsc::TryRecvError::Empty) => {
                self.pending_file_pick = Some((target, rx));
                true
            }
            Err(mpsc::TryRecvError::Disconnected) => false,
        }
    }

    pub fn apply_profile_image_bytes(&mut self, target: ProfileImageTarget, bytes: &[u8]) {
        match crate::ui::media::encode_profile_image_from_bytes(bytes, target) {
            Ok(encoded) => {
                match target {
                    ProfileImageTarget::Avatar => {
                        self.profile_draft.avatar_image = Some(encoded);
                    }
                    ProfileImageTarget::Banner => {
                        self.profile_draft.banner_image = Some(encoded);
                    }
                }
                self.profile_draft.error = None;
            }
            Err(err) => {
                self.profile_draft.error = Some(err);
            }
        }
    }

    pub fn save_profile_draft(&mut self) {
        let trimmed_name = self.profile_draft.display_name.trim();
        let display_name = if trimmed_name.is_empty() {
            "You".to_string()
        } else {
            trimmed_name.to_string()
        };

        let trimmed_status = self.profile_draft.status_text.trim();
        let status_text = if trimmed_status.is_empty() {
            None
        } else {
            Some(trimmed_status.to_string())
        };

        let about_me: String = self
            .profile_draft
            .about_me
            .trim()
            .chars()
            .take(MAX_BIO_LEN)
            .collect();

        let avatar_color = self.profile_draft.avatar_color;
        let banner_color = self.profile_draft.banner_color;
        let avatar_image = self.profile_draft.avatar_image.clone();
        let banner_image = self.profile_draft.banner_image.clone();

        self.current_user.display_name = display_name.clone();
        self.current_user.status_text = status_text.clone();
        self.current_user.about_me = about_me.clone();
        self.current_user.avatar_color = avatar_color;
        self.current_user.banner_color = banner_color;
        self.current_user.avatar_image = avatar_image.clone();
        self.current_user.banner_image = banner_image.clone();
        self.config.display_name = display_name.clone();

        self.backend.send_command(BackendCommand::UpdateProfile {
            display_name,
            status_text,
            about_me,
            avatar_color,
            banner_color,
            avatar_image,
            banner_image,
        });
        self.poll_backend();
        self.pending_file_pick = None;
        self.modal = ActiveModal::None;
    }

    pub fn open_settings_modal(&mut self) {
        self.settings_draft = self.config.clone();
        self.modal = ActiveModal::ServerSettings;
    }

    pub fn apply_server_settings(&mut self) {
        let new_config = self.settings_draft.clone();
        let connection_identity_changed = new_config.server_url != self.config.server_url
            || new_config.handle != self.config.handle
            || new_config.auth_token != self.config.auth_token;
        self.config = new_config.clone();
        self.banner_message = None;

        if connection_identity_changed {
            self.conversations.clear();
            self.active_conversation_id = None;
            self.replying_to = None;
            self.editing = None;
            self.highlighted_message = None;
            self.scroll_to_message = None;
            self.scroll_to_message_passes = 0;
        }

        self.current_user.display_name = if new_config.display_name.trim().is_empty() {
            "You".to_string()
        } else {
            new_config.display_name.clone()
        };
        self.current_user.handle = if new_config.handle.trim().is_empty() {
            "you".to_string()
        } else {
            new_config.handle.trim_start_matches('@').to_string()
        };
        self.backend
            .send_command(BackendCommand::Reconnect { config: new_config });
        self.poll_backend();

        self.modal = ActiveModal::None;
    }

    pub fn total_unread(&self) -> u32 {
        self.conversations.iter().map(|c| c.unread_count).sum()
    }

    fn sort_conversations(&mut self) {
        self.conversations.sort_by(|a, b| {
            b.pinned
                .cmp(&a.pinned)
                .then_with(|| b.last_activity().cmp(&a.last_activity()))
                .then_with(|| a.peer.display_name.cmp(&b.peer.display_name))
        });
    }
}

pub fn truncate_preview(text: &str, max_chars: usize) -> String {
    let single_line: String = text
        .chars()
        .map(|c| if c == '\n' || c == '\r' { ' ' } else { c })
        .collect();
    if single_line.chars().count() <= max_chars {
        single_line
    } else {
        let mut cut: String = single_line.chars().take(max_chars.saturating_sub(1)).collect();
        cut.push('…');
        cut
    }
}
