use std::time::{Duration, Instant};

use messaging_client::models::{ConnectionState, MessageDelivery, Presence, ServerConfig};
use messaging_client::state::AppState;
use messaging_server::config::ServerSettings;
use messaging_server::{serve_listener, AppContext};
use tempfile::{NamedTempFile, TempDir};
use tokio::net::TcpListener;

fn spawn_server_on_thread(settings: ServerSettings) -> String {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async move {
            let ctx = AppContext::from_settings(settings).unwrap();
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let _ = tx.send(format!("ws://{addr}/ws"));
            let _ = serve_listener(listener, ctx).await;
        });
    });
    rx.recv_timeout(Duration::from_secs(5))
        .expect("server did not start in time")
}

fn remote_config(ws_url: &str, handle: &str, display_name: &str) -> ServerConfig {
    ServerConfig {
        server_url: ws_url.to_string(),
        auth_token: String::new(),
        display_name: display_name.to_string(),
        handle: handle.to_string(),
    }
}

fn wait_until<F>(label: &str, states: &mut [&mut AppState], mut pred: F)
where
    F: FnMut(&[&AppState]) -> bool,
{
    let deadline = Instant::now() + Duration::from_secs(6);
    loop {
        for s in states.iter_mut() {
            s.poll_backend();
        }
        {
            let readonly: Vec<&AppState> = states.iter().map(|s| &**s).collect();
            if pred(&readonly) {
                return;
            }
        }
        if Instant::now() >= deadline {
            panic!("timed out waiting for condition: {label}");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn end_to_end_two_clients_dm_reply_edit_delete_typing_presence_and_unread_persistence() {
    let db_file = NamedTempFile::new().unwrap();
    let mut settings = ServerSettings::in_memory_for_tests();
    settings.db_path = db_file.path().to_str().unwrap().to_string();
    settings.typing_ttl_secs = 2;

    let ws_url = spawn_server_on_thread(settings);

    let mut alice = AppState::new(remote_config(&ws_url, "alice", "Alice"));
    let mut bob = AppState::new(remote_config(&ws_url, "bob", "Bob"));

    wait_until("both clients connected", &mut [&mut alice, &mut bob], |s| {
        matches!(s[0].connection, ConnectionState::Connected { .. })
            && matches!(s[1].connection, ConnectionState::Connected { .. })
    });

    // Alice starts a DM with @bob and sends the first message.
    alice.start_new_dm("@bob".to_string(), Some("Bob".to_string()));
    wait_until("alice conversation created", &mut [&mut alice, &mut bob], |s| {
        s[0].conversations.len() == 1
    });

    alice.set_current_draft("Hey Bob from Rust backend!".to_string());
    alice.submit_composer();

    wait_until(
        "bob receives new DM and message with unread_count == 1",
        &mut [&mut alice, &mut bob],
        |s| {
            s[0].conversations[0]
                .messages
                .last()
                .is_some_and(|m| m.delivery == MessageDelivery::Sent)
                && s[1].conversations.len() == 1
                && s[1].conversations[0].messages.len() == 1
                && s[1].conversations[0].unread_count == 1
        },
    );

    let conv_id = alice.conversations[0].id.clone();
    let alice_msg = alice.conversations[0].messages[0].clone();
    assert_eq!(bob.conversations[0].messages[0].content, "Hey Bob from Rust backend!");
    assert_eq!(bob.conversations[0].messages[0].id, alice_msg.id);

    // Bob opens the DM -> unread count clears to 0 and persists on reconnect.
    bob.select_conversation(conv_id.clone());
    assert_eq!(bob.conversation(&conv_id).unwrap().unread_count, 0);
    // Allow MarkRead frame to flush to server before dropping bob.
    for _ in 0..5 {
        bob.poll_backend();
        std::thread::sleep(Duration::from_millis(15));
    }
    drop(bob);

    let mut bob2 = AppState::new(remote_config(&ws_url, "bob", "Bob"));
    wait_until("bob2 reconnects and keeps unread_count == 0", &mut [&mut alice, &mut bob2], |s| {
        matches!(s[1].connection, ConnectionState::Connected { .. })
            && s[1].conversations.len() == 1
            && s[1].conversations[0].messages.len() == 1
            && s[1].conversations[0].unread_count == 0
    });

    // Bob replies to Alice's message.
    bob2.start_reply(conv_id.clone(), &alice_msg);
    bob2.set_current_draft("Got it, loud and clear!".to_string());
    bob2.submit_composer();

    wait_until("alice receives bob's reply", &mut [&mut alice, &mut bob2], |s| {
        s[0].conversations[0].messages.len() == 2
            && s[1].conversations[0].messages.len() == 2
    });
    let reply_on_alice = &alice.conversations[0].messages[1];
    assert_eq!(reply_on_alice.content, "Got it, loud and clear!");
    assert_eq!(reply_on_alice.reply_to, Some(alice_msg.id.clone()));

    // Alice edits her message.
    alice.start_edit(conv_id.clone(), &alice_msg);
    alice.set_current_draft("Hey Bob (edited)!".to_string());
    alice.submit_composer();

    wait_until("bob2 sees edited message", &mut [&mut alice, &mut bob2], |s| {
        s[1].conversations[0]
            .find_message(&alice_msg.id)
            .is_some_and(|m| m.content == "Hey Bob (edited)!" && m.edited_at.is_some())
    });

    // Typing indicator when Alice types a new draft.
    alice.set_current_draft("Typing a follow-up...".to_string());
    wait_until("bob2 sees alice typing", &mut [&mut alice, &mut bob2], |s| {
        s[1].conversations[0].peer_typing
    });

    // Alice deletes her original message.
    alice.delete_message(conv_id.clone(), alice_msg.id.clone());
    wait_until("message deleted on both clients", &mut [&mut alice, &mut bob2], |s| {
        s[0].conversations[0].find_message(&alice_msg.id).is_none()
            && s[1].conversations[0].find_message(&alice_msg.id).is_none()
    });

    // Bob updates presence to DoNotDisturb.
    bob2.set_presence(Presence::DoNotDisturb);
    wait_until("alice sees bob DoNotDisturb", &mut [&mut alice, &mut bob2], |s| {
        s[0].conversations[0].peer.presence == Presence::DoNotDisturb
    });

    // Bob disconnects -> Alice sees Bob Offline.
    drop(bob2);
    wait_until("alice sees bob offline after disconnect", &mut [&mut alice], |s| {
        s[0].conversations[0].peer.presence == Presence::Offline
    });
}

#[test]
fn offline_peer_receives_messages_on_connect() {
    let settings = ServerSettings::in_memory_for_tests();
    let ws_url = spawn_server_on_thread(settings);

    let mut alice = AppState::new(remote_config(&ws_url, "alice", "Alice"));
    wait_until("alice connected", &mut [&mut alice], |s| {
        matches!(s[0].connection, ConnectionState::Connected { .. })
    });

    // Carol is not connected yet.
    alice.start_new_dm("@carol".to_string(), Some("Carol".to_string()));
    wait_until("alice created DM with carol", &mut [&mut alice], |s| {
        s[0].conversations.len() == 1
    });

    alice.set_current_draft("Welcome when you join!".to_string());
    alice.submit_composer();
    wait_until("alice message confirmed sent", &mut [&mut alice], |s| {
        s[0].conversations[0]
            .messages
            .last()
            .is_some_and(|m| m.delivery == MessageDelivery::Sent)
    });

    // Now Carol connects and receives the conversation + unread message in SyncSnapshot.
    let mut carol = AppState::new(remote_config(&ws_url, "carol", "Carol"));
    wait_until("carol receives queued DM on connect", &mut [&mut alice, &mut carol], |s| {
        matches!(s[1].connection, ConnectionState::Connected { .. })
            && s[1].conversations.len() == 1
            && s[1].conversations[0].messages.len() == 1
    });

    assert_eq!(carol.conversations[0].peer.handle, "alice");
    assert_eq!(carol.conversations[0].unread_count, 1);
    assert_eq!(
        carol.conversations[0].messages[0].content,
        "Welcome when you join!"
    );
}

fn synthetic_png_bytes(w: u32, h: u32) -> Vec<u8> {
    use image::codecs::png::PngEncoder;
    use image::{ExtendedColorType, ImageEncoder, Rgba, RgbaImage};

    let mut img = RgbaImage::new(w, h);
    for (x, y, px) in img.enumerate_pixels_mut() {
        *px = Rgba([((x * 5) % 255) as u8, ((y * 9) % 255) as u8, 240, 255]);
    }
    let mut bytes = Vec::new();
    PngEncoder::new(&mut bytes)
        .write_image(img.as_raw(), w, h, ExtendedColorType::Rgba8)
        .unwrap();
    bytes
}

#[test]
fn profile_customization_persists_across_remote_sync_and_reconnect() {
    use messaging_client::models::{ProfileImageTarget, Rgb};

    let db_file = NamedTempFile::new().unwrap();
    let mut settings = ServerSettings::in_memory_for_tests();
    settings.db_path = db_file.path().to_str().unwrap().to_string();

    let ws_url = spawn_server_on_thread(settings);

    let mut alice = AppState::new(remote_config(&ws_url, "alice", "Alice"));
    let mut bob = AppState::new(remote_config(&ws_url, "bob", "Bob"));

    wait_until("both clients connected", &mut [&mut alice, &mut bob], |s| {
        matches!(s[0].connection, ConnectionState::Connected { .. })
            && matches!(s[1].connection, ConnectionState::Connected { .. })
    });

    alice.open_edit_profile_modal();
    alice.profile_draft.display_name = "Alice Nova".to_string();
    alice.profile_draft.status_text = "Customizing profile".to_string();
    alice.profile_draft.about_me = "Rust & Discord UI builder".to_string();
    alice.profile_draft.avatar_color = Rgb(235, 69, 158);
    alice.profile_draft.banner_color = Rgb(35, 118, 69);
    alice.apply_profile_image_bytes(ProfileImageTarget::Avatar, &synthetic_png_bytes(200, 200));
    alice.apply_profile_image_bytes(ProfileImageTarget::Banner, &synthetic_png_bytes(600, 240));
    let expected_avatar = alice.profile_draft.avatar_image.clone().unwrap();
    let expected_banner = alice.profile_draft.banner_image.clone().unwrap();

    alice.save_profile_draft();

    // Start a DM with Bob and send a message so Bob also loads Alice's peer profile.
    alice.start_new_dm("@bob".to_string(), Some("Bob".to_string()));
    wait_until("alice DM created", &mut [&mut alice, &mut bob], |s| {
        s[0].conversations.len() == 1
    });
    alice.set_current_draft("Check out my updated profile!".to_string());
    alice.submit_composer();

    wait_until(
        "bob receives message with alice's customized peer profile",
        &mut [&mut alice, &mut bob],
        |s| {
            s[1].conversations.len() == 1
                && s[1].conversations[0].messages.len() == 1
                && s[1].conversations[0].peer.display_name == "Alice Nova"
        },
    );

    let bob_view_of_alice = &bob.conversations[0].peer;
    assert_eq!(bob_view_of_alice.about_me, "Rust & Discord UI builder");
    assert_eq!(
        bob_view_of_alice.status_text.as_deref(),
        Some("Customizing profile")
    );
    assert_eq!(bob_view_of_alice.avatar_color, Rgb(235, 69, 158));
    assert_eq!(bob_view_of_alice.banner_color, Rgb(35, 118, 69));
    assert_eq!(
        bob_view_of_alice.avatar_image.as_deref(),
        Some(expected_avatar.as_str())
    );
    assert_eq!(
        bob_view_of_alice.banner_image.as_deref(),
        Some(expected_banner.as_str())
    );

    // Reconnect Alice (without overriding display_name) and verify SQLite persisted every customized field.
    drop(alice);
    let mut alice2 = AppState::new(remote_config(&ws_url, "alice", ""));
    wait_until("alice2 reconnects with persisted profile", &mut [&mut alice2], |s| {
        matches!(s[0].connection, ConnectionState::Connected { .. })
            && s[0].current_user.display_name == "Alice Nova"
    });
    assert_eq!(alice2.current_user.about_me, "Rust & Discord UI builder");
    assert_eq!(
        alice2.current_user.status_text.as_deref(),
        Some("Customizing profile")
    );
    assert_eq!(alice2.current_user.avatar_color, Rgb(235, 69, 158));
    assert_eq!(alice2.current_user.banner_color, Rgb(35, 118, 69));
    assert_eq!(
        alice2.current_user.avatar_image.as_deref(),
        Some(expected_avatar.as_str())
    );
    assert_eq!(
        alice2.current_user.banner_image.as_deref(),
        Some(expected_banner.as_str())
    );
}

#[test]
fn server_persists_full_message_history_notes_and_paginates_across_restart() {
    let dir = TempDir::new().unwrap();
    let db_path = dir.path().join("nested").join("messages.db");
    let db_path_str = db_path.to_str().unwrap().to_string();

    let mut settings1 = ServerSettings::in_memory_for_tests();
    settings1.db_path = db_path_str.clone();
    settings1.max_history = 2;

    let ws_url1 = spawn_server_on_thread(settings1);

    let mut alice = AppState::new(remote_config(&ws_url1, "alice", "Alice"));
    let mut bob = AppState::new(remote_config(&ws_url1, "bob", "Bob"));

    wait_until("both clients connected", &mut [&mut alice, &mut bob], |s| {
        matches!(s[0].connection, ConnectionState::Connected { .. })
            && matches!(s[1].connection, ConnectionState::Connected { .. })
    });

    alice.start_new_dm("@bob".to_string(), Some("Bob".to_string()));
    wait_until("alice conversation created", &mut [&mut alice, &mut bob], |s| {
        s[0].conversations.len() == 1
    });
    let conv_id = alice.conversations[0].id.clone();

    for idx in 1..=5 {
        alice.set_current_draft(format!("Saved msg #{idx}"));
        alice.submit_composer();
        wait_until(
            "message saved and delivered",
            &mut [&mut alice, &mut bob],
            |s| {
                s[0].conversations[0].messages.len() == idx
                    && s[0].conversations[0]
                        .messages
                        .last()
                        .is_some_and(|m| m.delivery == MessageDelivery::Sent)
                    && s[1].conversations.len() == 1
                    && s[1].conversations[0].messages.len() == idx
            },
        );
    }

    alice.save_conversation_note(conv_id.clone(), "Persisted contact note".to_string());
    for _ in 0..5 {
        alice.poll_backend();
        std::thread::sleep(Duration::from_millis(15));
    }

    drop(alice);
    drop(bob);

    // Start a brand-new server instance pointing at the same SQLite DB with max_history = 2.
    let mut settings2 = ServerSettings::in_memory_for_tests();
    settings2.db_path = db_path_str;
    settings2.max_history = 2;
    let ws_url2 = spawn_server_on_thread(settings2);

    let mut alice2 = AppState::new(remote_config(&ws_url2, "alice", "Alice"));
    wait_until("alice2 loads persisted recent snapshot", &mut [&mut alice2], |s| {
        matches!(s[0].connection, ConnectionState::Connected { .. })
            && s[0].conversations.len() == 1
            && s[0].conversations[0].messages.len() == 2
    });

    assert!(alice2.conversations[0].has_more_history);
    assert_eq!(alice2.conversations[0].note, "Persisted contact note");
    assert_eq!(alice2.conversations[0].messages[0].content, "Saved msg #4");
    assert_eq!(alice2.conversations[0].messages[1].content, "Saved msg #5");

    // Page backwards twice (page size 50 fetches all remaining 3 messages cleanly).
    alice2.load_older_messages(conv_id.clone());
    wait_until("alice2 loads older history page", &mut [&mut alice2], |s| {
        !s[0].conversations[0].loading_older_messages && s[0].conversations[0].messages.len() == 5
    });

    assert!(!alice2.conversations[0].has_more_history);
    let contents: Vec<&str> = alice2.conversations[0]
        .messages
        .iter()
        .map(|m| m.content.as_str())
        .collect();
    assert_eq!(
        contents,
        vec![
            "Saved msg #1",
            "Saved msg #2",
            "Saved msg #3",
            "Saved msg #4",
            "Saved msg #5",
        ]
    );
}

