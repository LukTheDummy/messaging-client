use std::time::Duration;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use futures_util::{SinkExt, StreamExt};
use http_body_util::BodyExt;
use messaging_protocol::{
    AuthResponse, ClientFrame, HealthResponse, MessagesPageResponse, ServerFrame, WireAttachment,
    WireAttachmentKind, WirePresence, WireRgb, WireUser,
};
use messaging_server::config::ServerSettings;
use messaging_server::{build_router, AppContext};
use tempfile::NamedTempFile;
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::Message as WsMessage;
use tower::ServiceExt;

async fn spawn_test_server(settings: ServerSettings) -> (String, String, AppContext) {
    let ctx = AppContext::from_settings(settings).expect("create test AppContext");
    let app = build_router(ctx.clone());
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind ephemeral port");
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    (
        format!("http://{addr}"),
        format!("ws://{addr}/ws"),
        ctx,
    )
}

async fn connect_ws(
    ws_url: &str,
    bearer: Option<&str>,
) -> tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>
{
    let mut req = ws_url.into_client_request().unwrap();
    if let Some(tok) = bearer {
        req.headers_mut().insert(
            axum::http::header::AUTHORIZATION,
            axum::http::HeaderValue::from_str(&format!("Bearer {tok}")).unwrap(),
        );
    }
    let (ws, _) = tokio_tungstenite::connect_async(req)
        .await
        .expect("connect websocket");
    ws
}

async fn send_frame<S>(sink: &mut S, frame: &ClientFrame)
where
    S: SinkExt<WsMessage> + Unpin,
    <S as futures_util::Sink<WsMessage>>::Error: std::fmt::Debug,
{
    let text = serde_json::to_string(frame).unwrap();
    sink.send(WsMessage::Text(text.into())).await.unwrap();
}

async fn recv_frame<S>(stream: &mut S) -> ServerFrame
where
    S: StreamExt<Item = Result<WsMessage, tokio_tungstenite::tungstenite::Error>> + Unpin,
{
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match stream.next().await {
                Some(Ok(WsMessage::Text(txt))) => {
                    return serde_json::from_str::<ServerFrame>(txt.as_str()).unwrap();
                }
                Some(Ok(WsMessage::Ping(_))) | Some(Ok(WsMessage::Pong(_))) => continue,
                other => panic!("unexpected ws message while waiting for ServerFrame: {other:?}"),
            }
        }
    })
    .await
    .expect("timed out waiting for ServerFrame")
}

async fn http_json<T: serde::de::DeserializeOwned>(
    app: &axum::Router,
    req: Request<Body>,
) -> (StatusCode, T) {
    let resp = app.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    let parsed = serde_json::from_slice::<T>(&bytes).unwrap_or_else(|e| {
        panic!(
            "failed to parse response JSON ({status}): {e}; body={}",
            String::from_utf8_lossy(&bytes)
        )
    });
    (status, parsed)
}

#[tokio::test]
async fn health_and_online_users_counter() {
    let (_http_url, ws_url, ctx) = spawn_test_server(ServerSettings::in_memory_for_tests()).await;
    let app = build_router(ctx);

    let (status, health): (StatusCode, HealthResponse) = http_json(
        &app,
        Request::builder()
            .uri("/health")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(health.status, "ok");
    assert_eq!(health.online_users, 0);

    let ws = connect_ws(&ws_url, None).await;
    let (mut sink, mut stream) = ws.split();
    send_frame(
        &mut sink,
        &ClientFrame::Authenticate {
            handle: "alice".to_string(),
            display_name: Some("Alice".to_string()),
            auth_token: None,
            presence: WirePresence::Online,
        },
    )
    .await;
    let snap = recv_frame(&mut stream).await;
    assert!(matches!(snap, ServerFrame::SyncSnapshot { .. }));

    let (_, health_after): (StatusCode, HealthResponse) = http_json(
        &app,
        Request::builder()
            .uri("/health")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(health_after.online_users, 1);

    drop(sink);
    drop(stream);
    tokio::time::sleep(Duration::from_millis(80)).await;

    let (_, health_closed): (StatusCode, HealthResponse) = http_json(
        &app,
        Request::builder()
            .uri("/health")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(health_closed.online_users, 0);
}

#[tokio::test]
async fn rest_auth_users_and_conversations_endpoints() {
    let ctx = AppContext::from_settings(ServerSettings::in_memory_for_tests()).unwrap();
    let app = build_router(ctx);

    // 1. Register alice.
    let (status, reg): (StatusCode, AuthResponse) = http_json(
        &app,
        Request::builder()
            .method("POST")
            .uri("/api/auth/register")
            .header("content-type", "application/json")
            .body(Body::from(
                r#"{"handle":"@Alice","display_name":"Alice Dev","password":"password123"}"#,
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(reg.user.handle, "alice");
    assert_eq!(reg.user.display_name, "Alice Dev");
    assert!(reg.token.starts_with("relay_"));

    // 2. Duplicate registration returns 409 Conflict.
    let dup_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/auth/register")
                .header("content-type", "application/json")
                .body(Body::from(
                    r#"{"handle":"alice","password":"password123"}"#,
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(dup_resp.status(), StatusCode::CONFLICT);

    // 3. Invalid password login returns 401.
    let bad_login = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/auth/login")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"handle":"alice","password":"wrong"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(bad_login.status(), StatusCode::UNAUTHORIZED);

    // 4. Valid login returns 200 and new token.
    let (status, login): (StatusCode, AuthResponse) = http_json(
        &app,
        Request::builder()
            .method("POST")
            .uri("/api/auth/login")
            .header("content-type", "application/json")
            .body(Body::from(
                r#"{"handle":"alice","password":"password123"}"#,
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_ne!(login.token, reg.token);

    // 5. User directory lookups.
    let (status, users): (StatusCode, Vec<WireUser>) = http_json(
        &app,
        Request::builder()
            .uri("/api/users?q=ali")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(users.len(), 1);
    assert_eq!(users[0].handle, "alice");

    let (status, user): (StatusCode, WireUser) = http_json(
        &app,
        Request::builder()
            .uri("/api/users/alice")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(user.id, reg.user.id);

    let missing_user = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/users/nobody")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(missing_user.status(), StatusCode::NOT_FOUND);

    // 6. Authenticated conversations endpoint.
    let unauth_convs = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/conversations")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(unauth_convs.status(), StatusCode::UNAUTHORIZED);

    let (status, convs): (StatusCode, Vec<messaging_protocol::WireConversation>) = http_json(
        &app,
        Request::builder()
            .uri("/api/conversations")
            .header("authorization", format!("Bearer {}", login.token))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(convs.is_empty());
}

#[tokio::test]
async fn auth_enforcement_protects_registered_users_and_secret_mode() {
    let mut settings = ServerSettings::in_memory_for_tests();
    settings.server_secret = Some("guild_secret".to_string());
    let (_http, ws_url, ctx) = spawn_test_server(settings).await;
    let app = build_router(ctx);

    // Register password-protected account.
    let (_, reg): (StatusCode, AuthResponse) = http_json(
        &app,
        Request::builder()
            .method("POST")
            .uri("/api/auth/register")
            .header("content-type", "application/json")
            .body(Body::from(
                r#"{"handle":"protected_alice","display_name":"Protected Alice","password":"strongpass"}"#,
            ))
            .unwrap(),
    )
    .await;

    // 1. Impersonating protected_alice with only server secret (no session token) fails.
    let ws1 = connect_ws(&ws_url, None).await;
    let (mut s1, mut r1) = ws1.split();
    send_frame(
        &mut s1,
        &ClientFrame::Authenticate {
            handle: "protected_alice".to_string(),
            display_name: None,
            auth_token: Some("guild_secret".to_string()),
            presence: WirePresence::Online,
        },
    )
    .await;
    assert!(matches!(recv_frame(&mut r1).await, ServerFrame::Error { .. }));

    // 2. Unregistered handle without server_secret fails.
    let ws2 = connect_ws(&ws_url, None).await;
    let (mut s2, mut r2) = ws2.split();
    send_frame(
        &mut s2,
        &ClientFrame::Authenticate {
            handle: "bob".to_string(),
            display_name: None,
            auth_token: Some("wrong_secret".to_string()),
            presence: WirePresence::Online,
        },
    )
    .await;
    assert!(matches!(recv_frame(&mut r2).await, ServerFrame::Error { .. }));

    // 3. Registered user with valid session token succeeds (even when handle defaults to "you").
    let ws3 = connect_ws(&ws_url, Some(&reg.token)).await;
    let (mut s3, mut r3) = ws3.split();
    send_frame(
        &mut s3,
        &ClientFrame::Authenticate {
            handle: "you".to_string(),
            display_name: None,
            auth_token: None,
            presence: WirePresence::Idle,
        },
    )
    .await;
    match recv_frame(&mut r3).await {
        ServerFrame::SyncSnapshot { current_user, .. } => {
            assert_eq!(current_user.handle, "protected_alice");
            assert_eq!(current_user.display_name, "Protected Alice");
            assert_eq!(current_user.presence, WirePresence::Idle);
        }
        other => panic!("expected SyncSnapshot, got {other:?}"),
    }

    // 4. Unregistered user with valid server_secret succeeds.
    let ws4 = connect_ws(&ws_url, None).await;
    let (mut s4, mut r4) = ws4.split();
    send_frame(
        &mut s4,
        &ClientFrame::Authenticate {
            handle: "bob".to_string(),
            display_name: Some("Bob".to_string()),
            auth_token: Some("guild_secret".to_string()),
            presence: WirePresence::Online,
        },
    )
    .await;
    assert!(matches!(recv_frame(&mut r4).await, ServerFrame::SyncSnapshot { .. }));
}

#[tokio::test]
async fn require_auth_rejects_anonymous_ws_and_accepts_session_token() {
    let mut settings = ServerSettings::in_memory_for_tests();
    settings.require_auth = true;
    let (_http, ws_url, ctx) = spawn_test_server(settings).await;
    let app = build_router(ctx);

    let ws_anon = connect_ws(&ws_url, None).await;
    let (mut s_anon, mut r_anon) = ws_anon.split();
    send_frame(
        &mut s_anon,
        &ClientFrame::Authenticate {
            handle: "anon".to_string(),
            display_name: None,
            auth_token: None,
            presence: WirePresence::Online,
        },
    )
    .await;
    assert!(matches!(recv_frame(&mut r_anon).await, ServerFrame::Error { .. }));

    let (_, reg): (StatusCode, AuthResponse) = http_json(
        &app,
        Request::builder()
            .method("POST")
            .uri("/api/auth/register")
            .header("content-type", "application/json")
            .body(Body::from(r#"{"handle":"carol","password":"password123"}"#))
            .unwrap(),
    )
    .await;

    let ws_ok = connect_ws(&ws_url, None).await;
    let (mut s_ok, mut r_ok) = ws_ok.split();
    send_frame(
        &mut s_ok,
        &ClientFrame::Authenticate {
            handle: "carol".to_string(),
            display_name: None,
            auth_token: Some(reg.token),
            presence: WirePresence::Online,
        },
    )
    .await;
    assert!(matches!(recv_frame(&mut r_ok).await, ServerFrame::SyncSnapshot { .. }));
}

#[tokio::test]
async fn ws_dm_dedup_messaging_permissions_typing_and_sqlite_persistence() {
    let db_file = NamedTempFile::new().unwrap();
    let db_path = db_file.path().to_str().unwrap().to_string();

    let mut settings = ServerSettings::in_memory_for_tests();
    settings.db_path = db_path.clone();
    settings.typing_ttl_secs = 1;

    let (_http_url, ws_url, ctx) = spawn_test_server(settings.clone()).await;
    let app = build_router(ctx);

    // Register bob via REST so we can also test paginated message history REST endpoint.
    let (_, bob_auth): (StatusCode, AuthResponse) = http_json(
        &app,
        Request::builder()
            .method("POST")
            .uri("/api/auth/register")
            .header("content-type", "application/json")
            .body(Body::from(
                r#"{"handle":"bob","display_name":"Bob","password":"bobpassword"}"#,
            ))
            .unwrap(),
    )
    .await;

    let ws_alice = connect_ws(&ws_url, None).await;
    let (mut a_sink, mut a_stream) = ws_alice.split();
    send_frame(
        &mut a_sink,
        &ClientFrame::Authenticate {
            handle: "alice".to_string(),
            display_name: Some("Alice".to_string()),
            auth_token: None,
            presence: WirePresence::Online,
        },
    )
    .await;
    assert!(matches!(recv_frame(&mut a_stream).await, ServerFrame::SyncSnapshot { .. }));

    let ws_bob = connect_ws(&ws_url, None).await;
    let (mut b_sink, mut b_stream) = ws_bob.split();
    send_frame(
        &mut b_sink,
        &ClientFrame::Authenticate {
            handle: "bob".to_string(),
            display_name: None,
            auth_token: Some(bob_auth.token.clone()),
            presence: WirePresence::Online,
        },
    )
    .await;
    assert!(matches!(recv_frame(&mut b_stream).await, ServerFrame::SyncSnapshot { .. }));

    // Self-DM rejected.
    send_frame(
        &mut a_sink,
        &ClientFrame::StartConversation {
            handle: "alice".to_string(),
            display_name: None,
        },
    )
    .await;
    assert!(matches!(recv_frame(&mut a_stream).await, ServerFrame::Error { .. }));

    // Canonical DM deduplication when both start DM.
    send_frame(
        &mut a_sink,
        &ClientFrame::StartConversation {
            handle: "@bob".to_string(),
            display_name: None,
        },
    )
    .await;
    let conv_a = match recv_frame(&mut a_stream).await {
        ServerFrame::ConversationCreated { conversation, .. } => conversation,
        other => panic!("expected ConversationCreated, got {other:?}"),
    };

    send_frame(
        &mut b_sink,
        &ClientFrame::StartConversation {
            handle: "alice".to_string(),
            display_name: None,
        },
    )
    .await;
    let conv_b = match recv_frame(&mut b_stream).await {
        ServerFrame::ConversationCreated { conversation, .. } => conversation,
        other => panic!("expected ConversationCreated, got {other:?}"),
    };
    assert_eq!(conv_a.id, conv_b.id);
    let conv_id = conv_a.id;

    // Typing indicator + auto-expiry after 1s.
    send_frame(
        &mut a_sink,
        &ClientFrame::SendTyping {
            conversation_id: conv_id.clone(),
        },
    )
    .await;
    assert_eq!(
        recv_frame(&mut b_stream).await,
        ServerFrame::PeerTyping {
            conversation_id: conv_id.clone(),
            is_typing: true
        }
    );
    tokio::time::sleep(Duration::from_millis(1250)).await;
    assert_eq!(
        recv_frame(&mut b_stream).await,
        ServerFrame::PeerTyping {
            conversation_id: conv_id.clone(),
            is_typing: false
        }
    );

    // Send message + duplicate local_id idempotency.
    send_frame(
        &mut a_sink,
        &ClientFrame::SendMessage {
            conversation_id: conv_id.clone(),
            local_id: "loc_1".to_string(),
            content: "Hello Bob!".to_string(),
            reply_to: None,
            attachments: Vec::new(),
        },
    )
    .await;
    let sent_msg = match recv_frame(&mut a_stream).await {
        ServerFrame::MessageSent {
            local_id, message, ..
        } => {
            assert_eq!(local_id, "loc_1");
            message
        }
        other => panic!("expected MessageSent, got {other:?}"),
    };
    let recvd = recv_frame(&mut b_stream).await;
    assert!(matches!(recvd, ServerFrame::MessageReceived { .. }));

    // Resend same local_id -> idempotent MessageSent, no second MessageReceived.
    send_frame(
        &mut a_sink,
        &ClientFrame::SendMessage {
            conversation_id: conv_id.clone(),
            local_id: "loc_1".to_string(),
            content: "Hello Bob!".to_string(),
            reply_to: None,
            attachments: Vec::new(),
        },
    )
    .await;
    match recv_frame(&mut a_stream).await {
        ServerFrame::MessageSent { message, .. } => assert_eq!(message.id, sent_msg.id),
        other => panic!("expected idempotent MessageSent, got {other:?}"),
    }

    // Bob cannot edit or delete Alice's message.
    send_frame(
        &mut b_sink,
        &ClientFrame::EditMessage {
            conversation_id: conv_id.clone(),
            message_id: sent_msg.id.clone(),
            new_content: "hacked".to_string(),
        },
    )
    .await;
    assert!(matches!(recv_frame(&mut b_stream).await, ServerFrame::Error { .. }));

    send_frame(
        &mut b_sink,
        &ClientFrame::DeleteMessage {
            conversation_id: conv_id.clone(),
            message_id: sent_msg.id.clone(),
        },
    )
    .await;
    assert!(matches!(recv_frame(&mut b_stream).await, ServerFrame::Error { .. }));

    // Alice edits her message.
    send_frame(
        &mut a_sink,
        &ClientFrame::EditMessage {
            conversation_id: conv_id.clone(),
            message_id: sent_msg.id.clone(),
            new_content: "Hello Bob (edited)!".to_string(),
        },
    )
    .await;
    assert!(matches!(
        recv_frame(&mut a_stream).await,
        ServerFrame::MessageEdited { .. }
    ));
    assert!(matches!(
        recv_frame(&mut b_stream).await,
        ServerFrame::MessageEdited { .. }
    ));

    // Bob sends two messages (first is a reply, second has both Image and File attachments).
    send_frame(
        &mut b_sink,
        &ClientFrame::SendMessage {
            conversation_id: conv_id.clone(),
            local_id: "bob_1".to_string(),
            content: "Reply 1".to_string(),
            reply_to: Some(sent_msg.id.clone()),
            attachments: Vec::new(),
        },
    )
    .await;
    let bob_msg1 = match recv_frame(&mut b_stream).await {
        ServerFrame::MessageSent { message, .. } => message,
        other => panic!("expected MessageSent, got {other:?}"),
    };
    assert!(matches!(
        recv_frame(&mut a_stream).await,
        ServerFrame::MessageReceived { .. }
    ));

    let expected_attachments = vec![
        WireAttachment {
            id: "att_img_1".to_string(),
            filename: "preview.png".to_string(),
            kind: WireAttachmentKind::Image {
                width: 1280,
                height: 720,
                accent_color: WireRgb(88, 101, 242),
            },
            url: None,
        },
        WireAttachment {
            id: "att_file_1".to_string(),
            filename: "protocol.json".to_string(),
            kind: WireAttachmentKind::File { size_bytes: 4096 },
            url: None,
        },
    ];
    send_frame(
        &mut b_sink,
        &ClientFrame::SendMessage {
            conversation_id: conv_id.clone(),
            local_id: "bob_2".to_string(),
            content: "Message 2".to_string(),
            reply_to: None,
            attachments: expected_attachments.clone(),
        },
    )
    .await;
    let bob_msg2 = match recv_frame(&mut b_stream).await {
        ServerFrame::MessageSent { message, .. } => {
            assert_eq!(message.attachments, expected_attachments);
            message
        }
        other => panic!("expected MessageSent, got {other:?}"),
    };
    match recv_frame(&mut a_stream).await {
        ServerFrame::MessageReceived { message, .. } => {
            assert_eq!(message.attachments, expected_attachments);
        }
        other => panic!("expected MessageReceived with attachments, got {other:?}"),
    }

    // REST cursor pagination check.
    let (status, page1): (StatusCode, MessagesPageResponse) = http_json(
        &app,
        Request::builder()
            .uri(format!("/api/conversations/{conv_id}/messages?limit=2"))
            .header("authorization", format!("Bearer {}", bob_auth.token))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page1.messages.len(), 2);
    assert_eq!(page1.messages[0].id, bob_msg1.id);
    assert_eq!(page1.messages[1].id, bob_msg2.id);
    assert_eq!(page1.messages[1].attachments, expected_attachments);

    let (status, page2): (StatusCode, MessagesPageResponse) = http_json(
        &app,
        Request::builder()
            .uri(format!(
                "/api/conversations/{conv_id}/messages?limit=2&before={}",
                page1.messages[0].id
            ))
            .header("authorization", format!("Bearer {}", bob_auth.token))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page2.messages.len(), 1);
    assert_eq!(page2.messages[0].id, sent_msg.id);

    // Bob marks read & updates presence.
    send_frame(
        &mut b_sink,
        &ClientFrame::MarkRead {
            conversation_id: conv_id.clone(),
        },
    )
    .await;
    send_frame(
        &mut b_sink,
        &ClientFrame::SetPresence {
            presence: WirePresence::DoNotDisturb,
        },
    )
    .await;
    assert_eq!(
        recv_frame(&mut a_stream).await,
        ServerFrame::PeerPresenceChanged {
            user_id: bob_auth.user.id.clone(),
            presence: WirePresence::DoNotDisturb
        }
    );

    // Alice deletes her message.
    send_frame(
        &mut a_sink,
        &ClientFrame::DeleteMessage {
            conversation_id: conv_id.clone(),
            message_id: sent_msg.id.clone(),
        },
    )
    .await;
    assert!(matches!(
        recv_frame(&mut a_stream).await,
        ServerFrame::MessageDeleted { .. }
    ));
    assert!(matches!(
        recv_frame(&mut b_stream).await,
        ServerFrame::MessageDeleted { .. }
    ));

    // Close Bob's socket -> Alice receives Offline presence.
    drop(b_sink);
    drop(b_stream);
    assert_eq!(
        recv_frame(&mut a_stream).await,
        ServerFrame::PeerPresenceChanged {
            user_id: bob_auth.user.id.clone(),
            presence: WirePresence::Offline
        }
    );

    // Boot a brand-new server instance pointing at the same SQLite file and verify persistence.
    drop(a_sink);
    drop(a_stream);
    let (_http2, ws_url2, _) = spawn_test_server(settings).await;
    let ws_bob2 = connect_ws(&ws_url2, Some(&bob_auth.token)).await;
    let (mut b2_sink, mut b2_stream) = ws_bob2.split();
    send_frame(
        &mut b2_sink,
        &ClientFrame::Authenticate {
            handle: "bob".to_string(),
            display_name: None,
            auth_token: None,
            presence: WirePresence::Online,
        },
    )
    .await;
    match recv_frame(&mut b2_stream).await {
        ServerFrame::SyncSnapshot { conversations, .. } => {
            assert_eq!(conversations.len(), 1);
            assert_eq!(conversations[0].id, conv_id);
            assert_eq!(conversations[0].unread_count, 0);
            assert_eq!(conversations[0].messages.len(), 2);
            assert_eq!(conversations[0].messages[0].content, "Reply 1");
            assert_eq!(conversations[0].messages[1].content, "Message 2");
            assert_eq!(conversations[0].messages[1].attachments, expected_attachments);
        }
        other => panic!("expected persisted SyncSnapshot, got {other:?}"),
    }
}

#[tokio::test]
async fn seed_demo_data_populates_empty_db_only_once_and_serves_web_ui() {
    let mut settings = ServerSettings::in_memory_for_tests();
    settings.seed_demo = true;
    let (_http, ws_url, ctx) = spawn_test_server(settings).await;

    // Second call is a no-op because users already exist.
    assert!(!ctx.db.seed_demo_data_if_empty().unwrap());

    let app = build_router(ctx);
    let html_resp = app
        .clone()
        .oneshot(Request::builder().uri("/").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(html_resp.status(), StatusCode::OK);
    let body = html_resp.into_body().collect().await.unwrap().to_bytes();
    let html_str = String::from_utf8_lossy(&body);
    assert!(html_str.contains("Relay"));

    // Connect as seeded `@you` user and confirm 4 DMs with attachments & links arrive.
    let ws = connect_ws(&ws_url, None).await;
    let (mut sink, mut stream) = ws.split();
    send_frame(
        &mut sink,
        &ClientFrame::Authenticate {
            handle: "you".to_string(),
            display_name: None,
            auth_token: None,
            presence: WirePresence::Online,
        },
    )
    .await;

    match recv_frame(&mut stream).await {
        ServerFrame::SyncSnapshot {
            current_user,
            conversations,
        } => {
            assert_eq!(current_user.handle, "you");
            assert_eq!(conversations.len(), 4);
            let total_atts: usize = conversations
                .iter()
                .flat_map(|c| c.messages.iter())
                .map(|m| m.attachments.len())
                .sum();
            assert_eq!(total_atts, 5);
        }
        other => panic!("expected seeded SyncSnapshot, got {other:?}"),
    }
}

