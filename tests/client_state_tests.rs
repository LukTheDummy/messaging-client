use messaging_client::models::{BackendMode, ConnectionState, MessageDelivery, Presence, ServerConfig};
use messaging_client::state::AppState;

#[test]
fn mock_backend_loads_initial_1on1_conversations() {
    let state = AppState::new(ServerConfig::default());
    assert_eq!(state.connection, ConnectionState::MockLocal);
    assert!(state.conversations.len() >= 4);
    assert!(state.active_conversation().is_some());
    assert!(state.total_unread() >= 1);
}

#[test]
fn send_reply_edit_and_delete_message_flow() {
    let mut state = AppState::new(ServerConfig::default());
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
    let mut state = AppState::new(ServerConfig::default());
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
    let mut state = AppState::new(ServerConfig::default());
    let unread_id = state
        .conversations
        .iter()
        .find(|c| c.unread_count > 0)
        .map(|c| c.id.clone())
        .expect("at least one unread DM in mock data");

    state.select_conversation(unread_id.clone());
    assert_eq!(state.conversation(&unread_id).unwrap().unread_count, 0);
}

#[test]
fn switching_to_remote_mode_reports_waiting_for_server() {
    let mut state = AppState::new(ServerConfig::default());
    state.open_settings_modal();
    state.settings_draft.mode = BackendMode::Remote;
    state.settings_draft.server_url = "ws://127.0.0.1:9000/ws".to_string();
    state.apply_server_settings();

    assert!(matches!(
        state.connection,
        ConnectionState::Disconnected { .. }
    ));
    assert!(state.conversations.is_empty());

    // Updating presence works cleanly without panicking.
    state.set_presence(Presence::DoNotDisturb);
    assert_eq!(state.current_user.presence, Presence::DoNotDisturb);
}

#[test]
fn sectioned_search_filters_messages_images_links_and_files() {
    use messaging_client::state::{SearchScope, SearchSection};

    let mut state = AppState::new(ServerConfig::default());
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
fn edit_profile_updates_name_bio_colors_and_images_in_mock_mode() {
    use messaging_client::models::{ProfileImageTarget, Rgb};
    use messaging_client::state::ActiveModal;

    let mut state = AppState::new(ServerConfig::default());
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
    use messaging_client::models::ProfileImageTarget;
    use messaging_client::ui::modals;

    let ctx = egui::Context::default();
    let mut state = AppState::new(ServerConfig::default());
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


