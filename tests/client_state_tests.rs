use std::collections::VecDeque;

use chrono::{Duration as ChronoDuration, Utc};
use messaging_client::backend::{BackendCommand, BackendEvent, MessagingBackend};
use messaging_client::models::{
    Attachment, AttachmentKind, ConnectionState, ConversationId, DirectConversation, Message,
    MessageDelivery, MessageId, Presence, ProfileImageTarget, Rgb, ServerConfig, User, UserId,
};
use messaging_client::state::{ActiveModal, AppState, SearchScope, SearchSection};

struct InMemoryTestBackend {
    current_user: User,
    conversations: Vec<DirectConversation>,
    archived_older_pages: Vec<(ConversationId, Vec<Message>)>,
    events: VecDeque<BackendEvent>,
    recorded_commands: Vec<BackendCommand>,
}

impl InMemoryTestBackend {
    fn new_seeded() -> Self {
        let now = Utc::now();
        let me = User {
            id: UserId::new("user_me"),
            display_name: "You".to_string(),
            handle: "you".to_string(),
            presence: Presence::Online,
            status_text: Some("Testing Relay in Rust".to_string()),
            about_me: "1:1 direct messaging client.".to_string(),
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
            about_me: "Systems engineer.".to_string(),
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
            about_me: "Backend engineer.".to_string(),
            member_since: "Jul 2024".to_string(),
            avatar_color: Rgb(235, 69, 158),
            banner_color: Rgb(168, 41, 110),
            avatar_image: None,
            banner_image: None,
        };

        let dm_maya = ConversationId::new("dm_maya");
        let dm_devon = ConversationId::new("dm_devon");

        let maya_older = vec![
            Message {
                id: MessageId::new("msg_old_1"),
                conversation_id: dm_maya.clone(),
                sender_id: maya.id.clone(),
                content: "First archived message from yesterday".to_string(),
                created_at: now - ChronoDuration::hours(30),
                edited_at: None,
                reply_to: None,
                attachments: Vec::new(),
                delivery: MessageDelivery::Sent,
            },
            Message {
                id: MessageId::new("msg_old_2"),
                conversation_id: dm_maya.clone(),
                sender_id: me.id.clone(),
                content: "Second archived message".to_string(),
                created_at: now - ChronoDuration::hours(29),
                edited_at: None,
                reply_to: None,
                attachments: Vec::new(),
                delivery: MessageDelivery::Sent,
            },
        ];

        let maya_recent = vec![
            Message {
                id: MessageId::new("msg_101"),
                conversation_id: dm_maya.clone(),
                sender_id: maya.id.clone(),
                content: "Hey! How is the new Rust messaging client coming along?".to_string(),
                created_at: now - ChronoDuration::hours(26),
                edited_at: None,
                reply_to: None,
                attachments: Vec::new(),
                delivery: MessageDelivery::Sent,
            },
            Message {
                id: MessageId::new("msg_102"),
                conversation_id: dm_maya.clone(),
                sender_id: me.id.clone(),
                content: "Wiring up the 1:1 Discord-style UI to the Rust server!".to_string(),
                created_at: now - ChronoDuration::minutes(48),
                edited_at: None,
                reply_to: Some(MessageId::new("msg_101")),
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
                conversation_id: dm_maya.clone(),
                sender_id: maya.id.clone(),
                content: "Here is the docs link: https://docs.rs/eframe/latest/eframe/".to_string(),
                created_at: now - ChronoDuration::minutes(46),
                edited_at: None,
                reply_to: None,
                attachments: Vec::new(),
                delivery: MessageDelivery::Sent,
            },
            Message {
                id: MessageId::new("msg_104"),
                conversation_id: dm_maya.clone(),
                sender_id: maya.id.clone(),
                content: "Attached the palette preview and packet schema.".to_string(),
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
        ];

        let devon_recent = vec![
            Message {
                id: MessageId::new("msg_201"),
                conversation_id: dm_devon.clone(),
                sender_id: devon.id.clone(),
                content: "Repo link: https://github.com/LukTheDummy/messaging-client".to_string(),
                created_at: now - ChronoDuration::minutes(14),
                edited_at: None,
                reply_to: None,
                attachments: vec![
                    Attachment {
                        id: "att_trace_img".to_string(),
                        filename: "latency_graph.png".to_string(),
                        kind: AttachmentKind::Image {
                            width: 800,
                            height: 450,
                            accent_color: Rgb(235, 69, 158),
                        },
                        url: None,
                    },
                    Attachment {
                        id: "att_bench".to_string(),
                        filename: "latency_trace.log".to_string(),
                        kind: AttachmentKind::File {
                            size_bytes: 245_760,
                        },
                        url: None,
                    },
                ],
                delivery: MessageDelivery::Sent,
            },
        ];

        let conversations = vec![
            DirectConversation {
                id: dm_maya.clone(),
                peer: maya,
                messages: maya_recent,
                unread_count: 0,
                peer_typing: false,
                pinned: true,
                note: String::new(),
                has_more_history: true,
                loading_older_messages: false,
            },
            DirectConversation {
                id: dm_devon,
                peer: devon,
                messages: devon_recent,
                unread_count: 1,
                peer_typing: false,
                pinned: false,
                note: String::new(),
                has_more_history: false,
                loading_older_messages: false,
            },
        ];

        let mut events = VecDeque::new();
        events.push_back(BackendEvent::SyncSnapshot {
            current_user: me.clone(),
            conversations: conversations.clone(),
        });
        events.push_back(BackendEvent::ConnectionChanged(
            ConnectionState::Connected {
                server_url: "ws://127.0.0.1:8080/ws".to_string(),
            },
        ));

        Self {
            current_user: me,
            conversations,
            archived_older_pages: vec![(dm_maya, maya_older)],
            events,
            recorded_commands: Vec::new(),
        }
    }
}

impl MessagingBackend for InMemoryTestBackend {
    fn send_command(&mut self, cmd: BackendCommand) {
        self.recorded_commands.push(cmd.clone());
        match cmd {
            BackendCommand::SendMessage {
                conversation_id,
                local_id,
                content,
                reply_to,
            } => {
                let msg = Message {
                    id: MessageId::random(),
                    conversation_id: conversation_id.clone(),
                    sender_id: self.current_user.id.clone(),
                    content,
                    created_at: Utc::now(),
                    edited_at: None,
                    reply_to,
                    attachments: Vec::new(),
                    delivery: MessageDelivery::Sent,
                };
                self.events.push_back(BackendEvent::MessageSent {
                    conversation_id,
                    local_id,
                    message: msg,
                });
            }
            BackendCommand::EditMessage {
                conversation_id,
                message_id,
                new_content,
            } => {
                self.events.push_back(BackendEvent::MessageEdited {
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
                self.events.push_back(BackendEvent::MessageDeleted {
                    conversation_id,
                    message_id,
                });
            }
            BackendCommand::StartConversation {
                handle,
                display_name,
            } => {
                let conv = DirectConversation {
                    id: ConversationId::random(),
                    peer: User {
                        id: UserId::random(),
                        display_name: display_name.unwrap_or_else(|| handle.clone()),
                        handle,
                        presence: Presence::Offline,
                        status_text: None,
                        about_me: String::new(),
                        member_since: "Dec 2026".to_string(),
                        avatar_color: Rgb(88, 101, 242),
                        banner_color: Rgb(64, 78, 237),
                        avatar_image: None,
                        banner_image: None,
                    },
                    messages: Vec::new(),
                    unread_count: 0,
                    peer_typing: false,
                    pinned: false,
                    note: String::new(),
                    has_more_history: false,
                    loading_older_messages: false,
                };
                self.conversations.push(conv.clone());
                self.events.push_back(BackendEvent::ConversationCreated(conv));
            }
            BackendCommand::LoadOlderMessages { conversation_id, .. } => {
                let older = self
                    .archived_older_pages
                    .iter()
                    .find(|(cid, _)| cid == &conversation_id)
                    .map(|(_, msgs)| msgs.clone())
                    .unwrap_or_default();
                self.events.push_back(BackendEvent::OlderMessagesLoaded {
                    conversation_id,
                    messages: older,
                    has_more: false,
                });
            }
            BackendCommand::MarkRead { .. }
            | BackendCommand::SetPresence { .. }
            | BackendCommand::SendTyping { .. }
            | BackendCommand::UpdateProfile { .. }
            | BackendCommand::UpdateConversationMeta { .. }
            | BackendCommand::Reconnect { .. } => {}
        }
    }

    fn poll_events(&mut self) -> Vec<BackendEvent> {
        self.events.drain(..).collect()
    }
}

fn test_state() -> AppState {
    AppState::with_backend(
        ServerConfig::default(),
        Box::new(InMemoryTestBackend::new_seeded()),
    )
}

#[test]
fn default_client_starts_directly_in_remote_mode_without_demo_conversations() {
    let mut state = AppState::new(ServerConfig {
        server_url: "ws://127.0.0.1:9/ws".to_string(),
        ..ServerConfig::default()
    });
    assert!(matches!(
        state.connection,
        ConnectionState::Disconnected { .. } | ConnectionState::Connecting
    ));
    assert!(state.conversations.is_empty());

    state.set_presence(Presence::DoNotDisturb);
    assert_eq!(state.current_user.presence, Presence::DoNotDisturb);
}

#[test]
fn send_reply_edit_and_delete_message_flow() {
    let mut state = test_state();
    let conv_id = state.active_conversation_id.clone().expect("active DM");
    let initial_len = state.conversation(&conv_id).unwrap().messages.len();

    // Send a new message.
    state.set_current_draft("Hello from Rust test!".to_string());
    state.submit_composer();
    state.poll_backend();

    let conv = state.conversation(&conv_id).unwrap();
    assert_eq!(conv.messages.len(), initial_len + 1);
    let sent = conv.messages.last().unwrap().clone();
    assert_eq!(sent.content, "Hello from Rust test!");
    assert_eq!(sent.delivery, MessageDelivery::Sent);
    assert!(state.current_draft().is_empty());

    // Reply to the sent message.
    state.start_reply(conv_id.clone(), &sent);
    assert!(state.replying_to.is_some());
    state.set_current_draft("Replying to myself".to_string());
    state.submit_composer();
    state.poll_backend();

    let conv = state.conversation(&conv_id).unwrap();
    let reply = conv.messages.last().unwrap().clone();
    assert_eq!(reply.reply_to, Some(sent.id.clone()));

    // Edit the sent message.
    state.start_edit(conv_id.clone(), &sent);
    assert!(state.editing.is_some());
    state.set_current_draft("Edited Rust message".to_string());
    state.submit_composer();
    state.poll_backend();

    let edited = state
        .conversation(&conv_id)
        .unwrap()
        .find_message(&sent.id)
        .unwrap();
    assert_eq!(edited.content, "Edited Rust message");
    assert!(edited.edited_at.is_some());

    // Delete the edited message.
    state.delete_message(conv_id.clone(), sent.id.clone());
    state.poll_backend();
    assert!(state
        .conversation(&conv_id)
        .unwrap()
        .find_message(&sent.id)
        .is_none());
}

#[test]
fn start_new_dm_and_deduplicate_existing_handle() {
    let mut state = test_state();
    let before = state.conversations.len();

    state.start_new_dm("@jordan_k".to_string(), Some("Jordan Kim".to_string()));
    state.poll_backend();

    assert_eq!(state.conversations.len(), before + 1);
    let active = state.active_conversation().unwrap();
    assert_eq!(active.peer.handle, "jordan_k");
    assert_eq!(active.peer.display_name, "Jordan Kim");

    // Starting a DM with the same handle reuses the existing conversation instead of duplicating.
    let existing_id = active.id.clone();
    state.start_new_dm("jordan_k".to_string(), None);
    state.poll_backend();
    assert_eq!(state.conversations.len(), before + 1);
    assert_eq!(state.active_conversation_id, Some(existing_id));
}

#[test]
fn selecting_unread_dm_clears_unread_count() {
    let mut state = test_state();
    let unread_id = state
        .conversations
        .iter()
        .find(|c| c.unread_count > 0)
        .map(|c| c.id.clone())
        .expect("at least one unread DM in seeded state");

    state.select_conversation(unread_id.clone());
    assert_eq!(state.conversation(&unread_id).unwrap().unread_count, 0);
}

#[test]
fn load_older_messages_prepends_history_without_duplicating_and_note_persists() {
    let mut state = test_state();
    let conv_id = state.active_conversation_id.clone().expect("active DM");
    assert!(state.conversation(&conv_id).unwrap().has_more_history);
    let before_count = state.conversation(&conv_id).unwrap().messages.len();

    state.load_older_messages(conv_id.clone());
    assert!(state.conversation(&conv_id).unwrap().loading_older_messages);
    state.poll_backend();

    let conv = state.conversation(&conv_id).unwrap();
    assert!(!conv.loading_older_messages);
    assert!(!conv.has_more_history);
    assert_eq!(conv.messages.len(), before_count + 2);
    assert_eq!(conv.messages[0].id, MessageId::new("msg_old_1"));
    assert_eq!(conv.messages[1].id, MessageId::new("msg_old_2"));
    assert_eq!(conv.messages[2].id, MessageId::new("msg_101"));

    // Updating conversation note stores it on state and dispatches UpdateConversationMeta.
    state.save_conversation_note(conv_id.clone(), "Team lead".to_string());
    assert_eq!(state.conversation(&conv_id).unwrap().note, "Team lead");
}

#[test]
fn sectioned_search_filters_messages_images_links_and_files() {
    let mut state = test_state();
    state.open_search(None);
    assert!(state.search_panel_open);

    // Current DM (Maya) has 4 messages, 2 with images, 1 with a link, 1 with a file.
    let counts = state.search_counts();
    assert_eq!(counts.messages, 4);
    assert_eq!(counts.images, 2);
    assert_eq!(counts.links, 1);
    assert_eq!(counts.files, 1);

    // Switching to Images section returns only messages with image attachments.
    state.search_section = SearchSection::Images;
    let img_hits = state.search_results();
    assert_eq!(img_hits.len(), 2);
    assert!(img_hits.iter().all(|h| h.message.has_images()));

    // Querying by attachment filename finds the exact file message.
    state.search_section = SearchSection::Files;
    state.chat_search = "ws_protocol_spec".to_string();
    let file_hits = state.search_results();
    assert_eq!(file_hits.len(), 1);
    assert!(file_hits[0].message.has_files());

    // Switching scope to AllDms with empty query aggregates across all conversations.
    state.chat_search.clear();
    state.search_scope = SearchScope::AllDms;
    let all_counts = state.search_counts();
    assert!(all_counts.images >= 3);
    assert!(all_counts.links >= 2);
    assert!(all_counts.files >= 2);

    // Jumping to a hit in another DM switches active conversation and sets highlight.
    state.search_section = SearchSection::Links;
    let link_hits = state.search_results();
    let other_hit = link_hits
        .iter()
        .find(|h| Some(&h.conversation_id) != state.active_conversation_id.as_ref())
        .expect("a link hit in another DM");
    state.jump_to_message(other_hit.conversation_id.clone(), other_hit.message.id.clone());
    assert_eq!(state.active_conversation_id.as_ref(), Some(&other_hit.conversation_id));
    assert_eq!(state.highlighted_message.as_ref(), Some(&other_hit.message.id));
}

fn synthetic_png_bytes(w: u32, h: u32) -> Vec<u8> {
    use image::codecs::png::PngEncoder;
    use image::{ExtendedColorType, ImageEncoder, Rgba, RgbaImage};

    let mut img = RgbaImage::new(w, h);
    for (x, y, px) in img.enumerate_pixels_mut() {
        *px = Rgba([((x * 7) % 255) as u8, ((y * 11) % 255) as u8, 220, 255]);
    }
    let mut bytes = Vec::new();
    PngEncoder::new(&mut bytes)
        .write_image(img.as_raw(), w, h, ExtendedColorType::Rgba8)
        .unwrap();
    bytes
}

#[test]
fn edit_profile_updates_name_bio_colors_and_images() {
    let mut state = test_state();
    state.open_edit_profile_modal();
    assert_eq!(state.modal, ActiveModal::EditProfile);
    assert!(!state.is_profile_draft_dirty());

    state.profile_draft.display_name = "Lucas Dev".to_string();
    state.profile_draft.status_text = "Testing profile customization".to_string();
    state.profile_draft.about_me = "Building a 1:1 Discord clone in Rust.".to_string();
    state.profile_draft.avatar_color = Rgb(235, 69, 158);
    state.profile_draft.banner_color = Rgb(35, 118, 69);
    state.apply_profile_image_bytes(ProfileImageTarget::Avatar, &synthetic_png_bytes(240, 180));
    state.apply_profile_image_bytes(ProfileImageTarget::Banner, &synthetic_png_bytes(700, 300));
    assert!(state.profile_draft.error.is_none());
    assert!(state.is_profile_draft_dirty());

    // Reset restores draft back to current_user.
    state.reset_profile_draft();
    assert!(!state.is_profile_draft_dirty());
    assert!(state.current_user.avatar_image.is_none());

    // Re-apply and save.
    state.profile_draft.display_name = "  Lucas Dev  ".to_string();
    state.profile_draft.status_text = "  Online & coding  ".to_string();
    state.profile_draft.about_me = "  Building a 1:1 Discord clone in Rust.  ".to_string();
    state.profile_draft.avatar_color = Rgb(235, 69, 158);
    state.profile_draft.banner_color = Rgb(35, 118, 69);
    state.apply_profile_image_bytes(ProfileImageTarget::Avatar, &synthetic_png_bytes(240, 180));
    state.apply_profile_image_bytes(ProfileImageTarget::Banner, &synthetic_png_bytes(700, 300));
    state.save_profile_draft();

    assert_eq!(state.modal, ActiveModal::None);
    assert_eq!(state.current_user.display_name, "Lucas Dev");
    assert_eq!(state.config.display_name, "Lucas Dev");
    assert_eq!(
        state.current_user.status_text.as_deref(),
        Some("Online & coding")
    );
    assert_eq!(
        state.current_user.about_me,
        "Building a 1:1 Discord clone in Rust."
    );
    assert_eq!(state.current_user.avatar_color, Rgb(235, 69, 158));
    assert_eq!(state.current_user.banner_color, Rgb(35, 118, 69));
    assert!(state
        .current_user
        .avatar_image
        .as_deref()
        .is_some_and(|u| u.starts_with("data:image/png;base64,")));
    assert!(state
        .current_user
        .banner_image
        .as_deref()
        .is_some_and(|u| u.starts_with("data:image/jpeg;base64,")));
}

#[test]
fn edit_profile_modal_renders_cleanly_in_headless_egui() {
    use messaging_client::ui::modals;

    let ctx = egui::Context::default();
    let mut state = test_state();
    state.open_edit_profile_modal();

    for step in 0..3 {
        if step == 1 {
            state.apply_profile_image_bytes(
                ProfileImageTarget::Avatar,
                &synthetic_png_bytes(160, 160),
            );
            state.apply_profile_image_bytes(
                ProfileImageTarget::Banner,
                &synthetic_png_bytes(560, 224),
            );
        }
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::Vec2::new(1280.0, 800.0),
            )),
            time: Some(step as f64 * 0.016),
            ..Default::default()
        };
        let _ = ctx.run(raw, |ctx| {
            modals::render_modals(ctx, &mut state);
        });
    }
}
