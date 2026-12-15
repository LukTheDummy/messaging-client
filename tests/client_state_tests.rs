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
