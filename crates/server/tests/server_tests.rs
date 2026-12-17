use std::time::Duration;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use futures_util::{SinkExt, StreamExt};
use http_body_util::BodyExt;
use messaging_protocol::{
    AdminBansResponse, AdminConnectionInfo, AdminRuntimeConfig, AdminServerStatusResponse,
    AuthResponse, BroadcastResponse, ClientFrame, DbCheckpointResponse, HealthResponse,
    KickResponse, MessagesPageResponse, SearchMessagesResponse, ServerFrame, ServerInfoResponse,
    WireAttachment, WireAttachmentKind, WirePresence, WireRgb, WireUser,
};
use messaging_server::config::ServerSettings;
use messaging_server::{build_router, serve_listener, AppContext};
use tempfile::NamedTempFile;
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::Message as WsMessage;
use tower::ServiceExt;

async fn spawn_test_server(settings: ServerSettings) -> (String, String, AppContext) {
    let ctx = AppContext::from_settings(settings).expect("create test AppContext");
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind ephemeral port");
    let addr = listener.local_addr().unwrap();
    let serve_ctx = ctx.clone();
    tokio::spawn(async move {
        serve_listener(listener, serve_ctx).await.unwrap();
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
    connect_ws_with_xff(ws_url, bearer, None).await.unwrap()
}

async fn connect_ws_with_xff(
    ws_url: &str,
    bearer: Option<&str>,
    xff: Option<&str>,
) -> Result<
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>,
    tokio_tungstenite::tungstenite::Error,
> {
    let mut req = ws_url.into_client_request().unwrap();
    if let Some(tok) = bearer {
        req.headers_mut().insert(
            axum::http::header::AUTHORIZATION,
            axum::http::HeaderValue::from_str(&format!("Bearer {tok}")).unwrap(),
        );
    }
    if let Some(ip) = xff {
        req.headers_mut().insert(
            "x-forwarded-for",
            axum::http::HeaderValue::from_str(ip).unwrap(),
        );
    }
    let (ws, _) = tokio_tungstenite::connect_async(req).await?;
    Ok(ws)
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
    assert!(page1.has_more);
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
    assert!(!page2.has_more);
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

#[test]
fn settings_default_to_port_forward_ready_bind_and_parse_cli_flags() {
    let mut settings = ServerSettings::from_env();
    assert_eq!(settings.bind_addr, "0.0.0.0:8080");

    let args: Vec<String> = vec![
        "--port",
        "9090",
        "--name",
        "My Port-Forwarded Relay",
        "--public-url",
        "ws://203.0.113.5:9090/ws",
        "--admin-token",
        "adm_secret",
        "--max-connections",
        "500",
        "--max-per-ip",
        "12",
        "--max-per-user",
        "4",
        "--trust-proxy",
        "--require-auth",
    ]
    .into_iter()
    .map(ToString::to_string)
    .collect();

    let show_help = settings.apply_cli_args(&args).unwrap();
    assert!(!show_help);
    assert_eq!(settings.bind_addr, "0.0.0.0:9090");
    assert_eq!(settings.server_name, "My Port-Forwarded Relay");
    assert_eq!(
        settings.public_url.as_deref(),
        Some("ws://203.0.113.5:9090/ws")
    );
    assert_eq!(settings.admin_token.as_deref(), Some("adm_secret"));
    assert_eq!(settings.max_connections, 500);
    assert_eq!(settings.max_connections_per_ip, 12);
    assert_eq!(settings.max_connections_per_user, 4);
    assert!(settings.trust_proxy);
    assert!(settings.require_auth);

    assert!(settings
        .apply_cli_args(&["--help".to_string()])
        .unwrap());
    assert!(settings
        .apply_cli_args(&["--unknown-flag".to_string()])
        .is_err());
}

#[tokio::test]
async fn connection_limits_global_per_ip_per_user_and_raii_cleanup() {
    let mut settings = ServerSettings::in_memory_for_tests();
    settings.max_connections = 4;
    settings.max_connections_per_ip = 2;
    settings.max_connections_per_user = 1;
    settings.trust_proxy = true;
    let (_http_url, ws_url, ctx) = spawn_test_server(settings).await;

    // 1. Alice connects from IP .10 (1/4 global, 1/2 IP, 1/1 user).
    let ws_a1 = connect_ws_with_xff(&ws_url, None, Some("198.51.100.10"))
        .await
        .unwrap();
    let (mut s_a1, mut r_a1) = ws_a1.split();
    send_frame(
        &mut s_a1,
        &ClientFrame::Authenticate {
            handle: "alice".to_string(),
            display_name: None,
            auth_token: None,
            presence: WirePresence::Online,
        },
    )
    .await;
    assert!(matches!(recv_frame(&mut r_a1).await, ServerFrame::SyncSnapshot { .. }));

    // 2. Second connection for Alice from IP .11 hits max_connections_per_user = 1.
    let ws_a2 = connect_ws_with_xff(&ws_url, None, Some("198.51.100.11"))
        .await
        .unwrap();
    let (mut s_a2, mut r_a2) = ws_a2.split();
    send_frame(
        &mut s_a2,
        &ClientFrame::Authenticate {
            handle: "alice".to_string(),
            display_name: None,
            auth_token: None,
            presence: WirePresence::Online,
        },
    )
    .await;
    assert!(matches!(recv_frame(&mut r_a2).await, ServerFrame::Error { .. }));
    drop(s_a2);
    drop(r_a2);
    tokio::time::sleep(Duration::from_millis(50)).await;

    // 3. Bob connects from IP .10 (2/4 global, 2/2 IP .10).
    let ws_b1 = connect_ws_with_xff(&ws_url, None, Some("198.51.100.10"))
        .await
        .unwrap();
    let (mut s_b1, mut r_b1) = ws_b1.split();
    send_frame(
        &mut s_b1,
        &ClientFrame::Authenticate {
            handle: "bob".to_string(),
            display_name: None,
            auth_token: None,
            presence: WirePresence::Online,
        },
    )
    .await;
    assert!(matches!(recv_frame(&mut r_b1).await, ServerFrame::SyncSnapshot { .. }));

    // 4. Third connection from IP .10 is rejected at HTTP upgrade (503).
    let err_ip = connect_ws_with_xff(&ws_url, None, Some("198.51.100.10"))
        .await
        .unwrap_err();
    match err_ip {
        tokio_tungstenite::tungstenite::Error::Http(resp) => {
            assert_eq!(resp.status(), StatusCode::SERVICE_UNAVAILABLE);
        }
        other => panic!("expected HTTP 503 rejection for per-IP limit, got {other:?}"),
    }

    // 5. Carol (.20) and Dave (.21) fill global max_connections = 4.
    let ws_c = connect_ws_with_xff(&ws_url, None, Some("198.51.100.20"))
        .await
        .unwrap();
    let (mut s_c, mut r_c) = ws_c.split();
    send_frame(
        &mut s_c,
        &ClientFrame::Authenticate {
            handle: "carol".to_string(),
            display_name: None,
            auth_token: None,
            presence: WirePresence::Online,
        },
    )
    .await;
    assert!(matches!(recv_frame(&mut r_c).await, ServerFrame::SyncSnapshot { .. }));

    let ws_d = connect_ws_with_xff(&ws_url, None, Some("198.51.100.21"))
        .await
        .unwrap();
    let (mut s_d, mut r_d) = ws_d.split();
    send_frame(
        &mut s_d,
        &ClientFrame::Authenticate {
            handle: "dave".to_string(),
            display_name: None,
            auth_token: None,
            presence: WirePresence::Online,
        },
    )
    .await;
    assert!(matches!(recv_frame(&mut r_d).await, ServerFrame::SyncSnapshot { .. }));

    // 6. Eve (.22) hits global max_connections = 4.
    let err_global = connect_ws_with_xff(&ws_url, None, Some("198.51.100.22"))
        .await
        .unwrap_err();
    match err_global {
        tokio_tungstenite::tungstenite::Error::Http(resp) => {
            assert_eq!(resp.status(), StatusCode::SERVICE_UNAVAILABLE);
        }
        other => panic!("expected HTTP 503 rejection for global limit, got {other:?}"),
    }

    // 7. Dropping Dave frees a slot via RAII ConnectionPermit, allowing Eve to connect.
    drop(s_d);
    drop(r_d);
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert_eq!(ctx.manager.admission_snapshot().active_connections, 3);

    let ws_e = connect_ws_with_xff(&ws_url, None, Some("198.51.100.22"))
        .await
        .unwrap();
    let (mut s_e, mut r_e) = ws_e.split();
    send_frame(
        &mut s_e,
        &ClientFrame::Authenticate {
            handle: "eve".to_string(),
            display_name: None,
            auth_token: None,
            presence: WirePresence::Online,
        },
    )
    .await;
    assert!(matches!(recv_frame(&mut r_e).await, ServerFrame::SyncSnapshot { .. }));
    assert_eq!(ctx.hub.online_user_count(), 4);
}

#[tokio::test]
async fn concurrent_multi_user_load_with_wal_reader_pool() {
    let db_file = NamedTempFile::new().unwrap();
    let mut settings = ServerSettings::in_memory_for_tests();
    settings.db_path = db_file.path().to_str().unwrap().to_string();
    settings.max_connections = 100;
    settings.max_connections_per_ip = 100;

    let (_http_url, ws_url, ctx) = spawn_test_server(settings).await;
    let app = build_router(ctx.clone());

    let mut handles = Vec::new();
    for i in 0..25usize {
        let url = ws_url.clone();
        let app_clone = app.clone();
        handles.push(tokio::spawn(async move {
            let ws = connect_ws(&url, None).await;
            let (mut sink, mut stream) = ws.split();
            let my_handle = format!("user_{i}");
            send_frame(
                &mut sink,
                &ClientFrame::Authenticate {
                    handle: my_handle.clone(),
                    display_name: Some(format!("User {i}")),
                    auth_token: None,
                    presence: WirePresence::Online,
                },
            )
            .await;
            assert!(matches!(
                recv_frame(&mut stream).await,
                ServerFrame::SyncSnapshot { .. }
            ));

            // Start a DM with a peer and send a message concurrently.
            let peer = format!("user_{}", (i + 1) % 25);
            send_frame(
                &mut sink,
                &ClientFrame::StartConversation {
                    handle: peer,
                    display_name: None,
                },
            )
            .await;
            let conv_id = loop {
                match recv_frame(&mut stream).await {
                    ServerFrame::ConversationCreated { conversation, .. } => break conversation.id,
                    ServerFrame::MessageReceived { .. } | ServerFrame::PeerPresenceChanged { .. } => {
                        continue;
                    }
                    other => panic!("unexpected frame during load test: {other:?}"),
                }
            };

            send_frame(
                &mut sink,
                &ClientFrame::SendMessage {
                    conversation_id: conv_id,
                    local_id: format!("loc_{i}"),
                    content: format!("Concurrent hello from {my_handle}"),
                    reply_to: None,
                    attachments: Vec::new(),
                },
            )
            .await;
            loop {
                match recv_frame(&mut stream).await {
                    ServerFrame::MessageSent { .. } => break,
                    ServerFrame::MessageReceived { .. } | ServerFrame::PeerPresenceChanged { .. } => {
                        continue;
                    }
                    other => panic!("unexpected frame waiting for MessageSent: {other:?}"),
                }
            }

            // Concurrent read via WAL reader pool.
            let (_status, users): (StatusCode, Vec<WireUser>) = http_json(
                &app_clone,
                Request::builder()
                    .uri("/api/users?limit=50")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await;
            assert!(!users.is_empty());
        }));
    }

    for h in handles {
        h.await.unwrap();
    }

    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(ctx.hub.active_connection_count(), 0);
    assert_eq!(ctx.manager.admission_snapshot().active_connections, 0);
    assert_eq!(ctx.hub.total_messages_routed(), 25);
}

#[tokio::test]
async fn server_heartbeat_ping_and_dead_client_timeout() {
    let mut settings = ServerSettings::in_memory_for_tests();
    settings.heartbeat_interval_secs = 1;
    settings.heartbeat_timeout_secs = 2;
    let (_http_url, ws_url, _ctx) = spawn_test_server(settings).await;

    let ws_a = connect_ws(&ws_url, None).await;
    let (mut a_sink, mut a_stream) = ws_a.split();
    send_frame(
        &mut a_sink,
        &ClientFrame::Authenticate {
            handle: "alice".to_string(),
            display_name: None,
            auth_token: None,
            presence: WirePresence::Online,
        },
    )
    .await;
    assert!(matches!(
        recv_frame(&mut a_stream).await,
        ServerFrame::SyncSnapshot { .. }
    ));

    let ws_b = connect_ws(&ws_url, None).await;
    let (mut b_sink, mut b_stream) = ws_b.split();
    send_frame(
        &mut b_sink,
        &ClientFrame::Authenticate {
            handle: "bob".to_string(),
            display_name: None,
            auth_token: None,
            presence: WirePresence::Online,
        },
    )
    .await;
    let bob_id = match recv_frame(&mut b_stream).await {
        ServerFrame::SyncSnapshot { current_user, .. } => current_user.id,
        other => panic!("expected SyncSnapshot for bob, got {other:?}"),
    };

    // Start DM so Alice subscribes to Bob's presence changes.
    send_frame(
        &mut a_sink,
        &ClientFrame::StartConversation {
            handle: "bob".to_string(),
            display_name: None,
        },
    )
    .await;
    assert!(matches!(
        recv_frame(&mut a_stream).await,
        ServerFrame::ConversationCreated { .. }
    ));

    // Keep Alice alive while ignoring Bob's stream so Bob misses heartbeat pings and times out.
    let mut saw_server_ping = false;
    let mut saw_bob_offline = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(6);
    while tokio::time::Instant::now() < deadline && !(saw_server_ping && saw_bob_offline) {
        if let Ok(Some(Ok(msg))) =
            tokio::time::timeout(Duration::from_millis(500), a_stream.next()).await
        {
            match msg {
                WsMessage::Ping(payload) => {
                    saw_server_ping = true;
                    a_sink.send(WsMessage::Pong(payload)).await.unwrap();
                }
                WsMessage::Text(txt) => {
                    if let Ok(ServerFrame::PeerPresenceChanged { user_id, presence }) =
                        serde_json::from_str::<ServerFrame>(txt.as_str())
                    {
                        if user_id == bob_id && presence == WirePresence::Offline {
                            saw_bob_offline = true;
                        }
                    }
                }
                _ => {}
            }
        }
    }

    assert!(saw_server_ping, "server did not send WebSocket heartbeat Ping");
    assert!(
        saw_bob_offline,
        "server did not disconnect silent peer after heartbeat_timeout_secs"
    );
}

#[tokio::test]
async fn rate_limiting_auth_and_ws_frames() {
    let mut settings = ServerSettings::in_memory_for_tests();
    settings.auth_rate_limit_per_min = 3;
    settings.ws_frame_rate_limit_per_10s = 4;
    let (_http_url, ws_url, ctx) = spawn_test_server(settings).await;
    let app = build_router(ctx);

    for i in 0..3 {
        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/auth/login")
                    .header("content-type", "application/json")
                    .body(Body::from(format!(
                        r#"{{"handle":"user{i}","password":"wrongpass"}}"#
                    )))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
    }

    let rate_limited = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/auth/login")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"handle":"user9","password":"wrongpass"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(rate_limited.status(), StatusCode::TOO_MANY_REQUESTS);

    let ws = connect_ws(&ws_url, None).await;
    let (mut sink, mut stream) = ws.split();
    send_frame(
        &mut sink,
        &ClientFrame::Authenticate {
            handle: "spammer".to_string(),
            display_name: None,
            auth_token: None,
            presence: WirePresence::Online,
        },
    )
    .await;
    assert!(matches!(
        recv_frame(&mut stream).await,
        ServerFrame::SyncSnapshot { .. }
    ));

    for i in 0..4 {
        send_frame(
            &mut sink,
            &ClientFrame::StartConversation {
                handle: format!("peer_{i}"),
                display_name: None,
            },
        )
        .await;
        assert!(matches!(
            recv_frame(&mut stream).await,
            ServerFrame::ConversationCreated { .. }
        ));
    }

    // 5th non-Ping frame within 10s triggers WS frame rate limit.
    send_frame(
        &mut sink,
        &ClientFrame::StartConversation {
            handle: "peer_overflow".to_string(),
            display_name: None,
        },
    )
    .await;
    match recv_frame(&mut stream).await {
        ServerFrame::Error { message } => assert!(message.contains("Rate limit")),
        other => panic!("expected Rate limit Error frame, got {other:?}"),
    }
}

#[tokio::test]
async fn admin_api_management_bans_kicks_live_config_broadcast_and_checkpoint() {
    // 1. Disabled admin token returns 503.
    let disabled_ctx = AppContext::from_settings(ServerSettings::in_memory_for_tests()).unwrap();
    let disabled_app = build_router(disabled_ctx);
    let disabled_resp = disabled_app
        .oneshot(
            Request::builder()
                .uri("/api/admin/status")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(disabled_resp.status(), StatusCode::SERVICE_UNAVAILABLE);

    // 2. Boot file-backed server with admin token & trust_proxy enabled.
    let db_file = NamedTempFile::new().unwrap();
    let mut settings = ServerSettings::in_memory_for_tests();
    settings.db_path = db_file.path().to_str().unwrap().to_string();
    settings.server_name = "Managed Relay".to_string();
    settings.admin_token = Some("super_secret_admin".to_string());
    settings.trust_proxy = true;

    let (_http_url, ws_url, ctx) = spawn_test_server(settings).await;
    let app = build_router(ctx.clone());

    // Unauthorized admin call -> 401.
    let unauth_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/admin/status")
                .header("authorization", "Bearer wrong")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(unauth_resp.status(), StatusCode::UNAUTHORIZED);

    // GET /admin serves dashboard HTML.
    let admin_html_resp = app
        .clone()
        .oneshot(Request::builder().uri("/admin").body(Body::empty()).unwrap())
        .await
        .unwrap();
    assert_eq!(admin_html_resp.status(), StatusCode::OK);
    let admin_html = String::from_utf8_lossy(
        &admin_html_resp.into_body().collect().await.unwrap().to_bytes(),
    )
    .to_string();
    assert!(admin_html.contains("Relay Admin Dashboard"));

    // Public /api/server/info works without auth.
    let (status, info): (StatusCode, ServerInfoResponse) = http_json(
        &app,
        Request::builder()
            .uri("/api/server/info")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(info.server_name, "Managed Relay");
    assert!(info.accepting_connections);

    // Register Alice so we can verify session revocation & login rejection on ban.
    let (_, alice_reg): (StatusCode, AuthResponse) = http_json(
        &app,
        Request::builder()
            .method("POST")
            .uri("/api/auth/register")
            .header("content-type", "application/json")
            .body(Body::from(
                r#"{"handle":"alice","display_name":"Alice","password":"password123"}"#,
            ))
            .unwrap(),
    )
    .await;

    // Connect Alice (.50) and Bob (.77).
    let ws_a = connect_ws_with_xff(&ws_url, Some(&alice_reg.token), Some("198.51.100.50"))
        .await
        .unwrap();
    let (mut s_a, mut r_a) = ws_a.split();
    send_frame(
        &mut s_a,
        &ClientFrame::Authenticate {
            handle: "alice".to_string(),
            display_name: None,
            auth_token: None,
            presence: WirePresence::Online,
        },
    )
    .await;
    assert!(matches!(recv_frame(&mut r_a).await, ServerFrame::SyncSnapshot { .. }));

    let ws_b = connect_ws_with_xff(&ws_url, None, Some("198.51.100.77"))
        .await
        .unwrap();
    let (mut s_b, mut r_b) = ws_b.split();
    send_frame(
        &mut s_b,
        &ClientFrame::Authenticate {
            handle: "bob".to_string(),
            display_name: Some("Bob".to_string()),
            auth_token: None,
            presence: WirePresence::Online,
        },
    )
    .await;
    assert!(matches!(recv_frame(&mut r_b).await, ServerFrame::SyncSnapshot { .. }));

    // Admin status & connections check.
    let (status, adm_status): (StatusCode, AdminServerStatusResponse) = http_json(
        &app,
        Request::builder()
            .uri("/api/admin/status")
            .header("authorization", "Bearer super_secret_admin")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(adm_status.online_users, 2);
    assert_eq!(adm_status.active_connections, 2);
    assert_eq!(adm_status.db_path.as_deref(), Some(ctx.settings.db_path.as_str()));

    let (status, conns): (StatusCode, Vec<AdminConnectionInfo>) = http_json(
        &app,
        Request::builder()
            .uri("/api/admin/connections")
            .header("authorization", "Bearer super_secret_admin")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(conns.len(), 2);
    let bob_conn = conns.iter().find(|c| c.handle == "bob").unwrap().clone();
    assert_eq!(bob_conn.remote_ip, "198.51.100.77");

    // Broadcast notice reaches both clients.
    let (status, bcast): (StatusCode, BroadcastResponse) = http_json(
        &app,
        Request::builder()
            .method("POST")
            .uri("/api/admin/broadcast")
            .header("authorization", "Bearer super_secret_admin")
            .header("content-type", "application/json")
            .body(Body::from(r#"{"message":"Planned restart in 5m"}"#))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(bcast.delivered_connections, 2);
    assert_eq!(
        recv_frame(&mut r_a).await,
        ServerFrame::Error {
            message: "Planned restart in 5m".to_string()
        }
    );
    assert_eq!(
        recv_frame(&mut r_b).await,
        ServerFrame::Error {
            message: "Planned restart in 5m".to_string()
        }
    );

    // Kick Bob's connection.
    let (status, kick_res): (StatusCode, KickResponse) = http_json(
        &app,
        Request::builder()
            .method("POST")
            .uri(format!("/api/admin/connections/{}/kick", bob_conn.connection_id))
            .header("authorization", "Bearer super_secret_admin")
            .header("content-type", "application/json")
            .body(Body::from(r#"{"reason":"Test kick"}"#))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(kick_res.disconnected, 1);
    assert_eq!(
        recv_frame(&mut r_b).await,
        ServerFrame::Error {
            message: "Test kick".to_string()
        }
    );
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert_eq!(ctx.hub.online_user_count(), 1);

    // Ban Alice -> immediate kick, session invalidated, login rejected, unban restores login.
    let ban_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/admin/users/alice/ban")
                .header("authorization", "Bearer super_secret_admin")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"reason":"Spamming"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(ban_resp.status(), StatusCode::OK);
    match recv_frame(&mut r_a).await {
        ServerFrame::Error { message } => assert!(message.contains("Spamming")),
        other => panic!("expected ban kick Error frame, got {other:?}"),
    }

    let banned_login = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/auth/login")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"handle":"alice","password":"password123"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(banned_login.status(), StatusCode::FORBIDDEN);

    let (_, bans): (StatusCode, AdminBansResponse) = http_json(
        &app,
        Request::builder()
            .uri("/api/admin/bans")
            .header("authorization", "Bearer super_secret_admin")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(bans.users.len(), 1);
    assert_eq!(bans.users[0].handle, "alice");

    let unban_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri("/api/admin/users/alice/ban")
                .header("authorization", "Bearer super_secret_admin")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(unban_resp.status(), StatusCode::OK);

    let ok_login = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/auth/login")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"handle":"alice","password":"password123"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(ok_login.status(), StatusCode::OK);

    // IP Ban blocks WS upgrade with 403 and unbanning restores it.
    let ban_ip_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/admin/bans/ip")
                .header("authorization", "Bearer super_secret_admin")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"ip":"198.51.100.77","reason":"Abuse"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(ban_ip_resp.status(), StatusCode::OK);

    match connect_ws_with_xff(&ws_url, None, Some("198.51.100.77")).await {
        Err(tokio_tungstenite::tungstenite::Error::Http(resp)) => {
            assert_eq!(resp.status(), StatusCode::FORBIDDEN);
        }
        other => panic!("expected 403 FORBIDDEN for banned IP, got {other:?}"),
    }

    let unban_ip_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri("/api/admin/bans/ip/198.51.100.77")
                .header("authorization", "Bearer super_secret_admin")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(unban_ip_resp.status(), StatusCode::OK);

    // Live PATCH /api/admin/config (maintenance mode & registration closed).
    let (status, updated_cfg): (StatusCode, AdminRuntimeConfig) = http_json(
        &app,
        Request::builder()
            .method("PATCH")
            .uri("/api/admin/config")
            .header("authorization", "Bearer super_secret_admin")
            .header("content-type", "application/json")
            .body(Body::from(
                r#"{"maintenance_mode":true,"maintenance_reason":"DB upgrade","registration_open":false}"#,
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(updated_cfg.maintenance_mode);
    assert!(!updated_cfg.registration_open);

    match connect_ws_with_xff(&ws_url, None, Some("198.51.100.77")).await {
        Err(tokio_tungstenite::tungstenite::Error::Http(resp)) => {
            assert_eq!(resp.status(), StatusCode::SERVICE_UNAVAILABLE);
        }
        other => panic!("expected 503 during maintenance mode, got {other:?}"),
    }

    let reg_closed = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/auth/register")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"handle":"newuser","password":"password123"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(reg_closed.status(), StatusCode::FORBIDDEN);

    let (_, _): (StatusCode, AdminRuntimeConfig) = http_json(
        &app,
        Request::builder()
            .method("PATCH")
            .uri("/api/admin/config")
            .header("authorization", "Bearer super_secret_admin")
            .header("content-type", "application/json")
            .body(Body::from(r#"{"maintenance_mode":false}"#))
            .unwrap(),
    )
    .await;

    let ws_after_maint = connect_ws_with_xff(&ws_url, None, Some("198.51.100.77"))
        .await
        .unwrap();
    drop(ws_after_maint);

    // SQLite WAL checkpoint endpoint.
    let (status, ckpt): (StatusCode, DbCheckpointResponse) = http_json(
        &app,
        Request::builder()
            .method("POST")
            .uri("/api/admin/db/checkpoint")
            .header("authorization", "Bearer super_secret_admin")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(ckpt.busy, 0);
}

#[tokio::test]
async fn server_saves_full_history_in_nested_sqlite_supports_ws_pagination_and_search() {
    let dir = tempfile::TempDir::new().unwrap();
    let db_path = dir.path().join("data").join("nested").join("relay.db");
    let db_path_str = db_path.to_str().unwrap().to_string();

    let mut settings = ServerSettings::in_memory_for_tests();
    settings.db_path = db_path_str.clone();
    settings.max_history = 2;

    let (base_url, ws_url, ctx) = spawn_test_server(settings).await;
    assert!(db_path.exists());
    let app = build_router(ctx.clone());

    let (_, alice_auth): (StatusCode, AuthResponse) = http_json(
        &app,
        Request::builder()
            .method("POST")
            .uri("/api/auth/register")
            .header("content-type", "application/json")
            .body(Body::from(
                r#"{"handle":"alice","display_name":"Alice","password":"password123"}"#,
            ))
            .unwrap(),
    )
    .await;
    let (_, bob_auth): (StatusCode, AuthResponse) = http_json(
        &app,
        Request::builder()
            .method("POST")
            .uri("/api/auth/register")
            .header("content-type", "application/json")
            .body(Body::from(
                r#"{"handle":"bob","display_name":"Bob","password":"password123"}"#,
            ))
            .unwrap(),
    )
    .await;
    let (_, eve_auth): (StatusCode, AuthResponse) = http_json(
        &app,
        Request::builder()
            .method("POST")
            .uri("/api/auth/register")
            .header("content-type", "application/json")
            .body(Body::from(
                r#"{"handle":"eve","display_name":"Eve","password":"password123"}"#,
            ))
            .unwrap(),
    )
    .await;

    let ws_a = connect_ws(&ws_url, Some(&alice_auth.token)).await;
    let (mut a_sink, mut a_stream) = ws_a.split();
    send_frame(
        &mut a_sink,
        &ClientFrame::Authenticate {
            handle: "alice".to_string(),
            display_name: None,
            auth_token: Some(alice_auth.token.clone()),
            presence: WirePresence::Online,
        },
    )
    .await;
    assert!(matches!(recv_frame(&mut a_stream).await, ServerFrame::SyncSnapshot { .. }));

    send_frame(
        &mut a_sink,
        &ClientFrame::StartConversation {
            handle: "bob".to_string(),
            display_name: None,
        },
    )
    .await;
    let conv_id = match recv_frame(&mut a_stream).await {
        ServerFrame::ConversationCreated { conversation, .. } => conversation.id,
        other => panic!("expected ConversationCreated, got {other:?}"),
    };

    for idx in 1..=5 {
        send_frame(
            &mut a_sink,
            &ClientFrame::SendMessage {
                conversation_id: conv_id.clone(),
                local_id: format!("loc_{idx}"),
                content: if idx == 1 {
                    "Early archive keyword: pineapple".to_string()
                } else {
                    format!("Message #{idx}")
                },
                reply_to: None,
                attachments: Vec::new(),
            },
        )
        .await;
        match recv_frame(&mut a_stream).await {
            ServerFrame::MessageSent { .. } => {}
            other => panic!("expected MessageSent, got {other:?}"),
        }
    }

    // Reconnect Bob on a fresh WS session -> SyncSnapshot caps to max_history=2 and sets has_more_history=true.
    let ws_b = connect_ws(&ws_url, Some(&bob_auth.token)).await;
    let (mut b_sink, mut b_stream) = ws_b.split();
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
    let bob_snap_conv = match recv_frame(&mut b_stream).await {
        ServerFrame::SyncSnapshot { conversations, .. } => {
            assert_eq!(conversations.len(), 1);
            conversations.into_iter().next().unwrap()
        }
        other => panic!("expected SyncSnapshot, got {other:?}"),
    };
    assert!(bob_snap_conv.has_more_history);
    assert_eq!(bob_snap_conv.messages.len(), 2);
    assert_eq!(bob_snap_conv.messages[0].content, "Message #4");
    assert_eq!(bob_snap_conv.messages[1].content, "Message #5");

    // Bob requests older messages over WebSocket using LoadMessages.
    send_frame(
        &mut b_sink,
        &ClientFrame::LoadMessages {
            conversation_id: conv_id.clone(),
            before_message_id: Some(bob_snap_conv.messages[0].id.clone()),
            limit: Some(2),
        },
    )
    .await;
    let page1 = match recv_frame(&mut b_stream).await {
        ServerFrame::MessagesPage {
            conversation_id,
            messages,
            has_more,
        } => {
            assert_eq!(conversation_id, conv_id);
            assert!(has_more);
            assert_eq!(messages.len(), 2);
            assert_eq!(messages[0].content, "Message #2");
            assert_eq!(messages[1].content, "Message #3");
            messages
        }
        other => panic!("expected MessagesPage, got {other:?}"),
    };

    send_frame(
        &mut b_sink,
        &ClientFrame::LoadMessages {
            conversation_id: conv_id.clone(),
            before_message_id: Some(page1[0].id.clone()),
            limit: Some(2),
        },
    )
    .await;
    match recv_frame(&mut b_stream).await {
        ServerFrame::MessagesPage {
            messages, has_more, ..
        } => {
            assert!(!has_more);
            assert_eq!(messages.len(), 1);
            assert_eq!(messages[0].content, "Early archive keyword: pineapple");
        }
        other => panic!("expected final MessagesPage, got {other:?}"),
    }

    // Non-participant Eve cannot paginate Alice & Bob's conversation over WS.
    let ws_e = connect_ws(&ws_url, Some(&eve_auth.token)).await;
    let (mut e_sink, mut e_stream) = ws_e.split();
    send_frame(
        &mut e_sink,
        &ClientFrame::Authenticate {
            handle: "eve".to_string(),
            display_name: None,
            auth_token: Some(eve_auth.token.clone()),
            presence: WirePresence::Online,
        },
    )
    .await;
    assert!(matches!(recv_frame(&mut e_stream).await, ServerFrame::SyncSnapshot { .. }));
    send_frame(
        &mut e_sink,
        &ClientFrame::LoadMessages {
            conversation_id: conv_id.clone(),
            before_message_id: None,
            limit: Some(10),
        },
    )
    .await;
    match recv_frame(&mut e_stream).await {
        ServerFrame::Error { message } => assert!(message.contains("participant")),
        other => panic!("expected Forbidden Error for Eve, got {other:?}"),
    }

    // REST full-history search finds the archived message beyond max_history.
    let (status, search_res): (StatusCode, SearchMessagesResponse) = http_json(
        &app,
        Request::builder()
            .uri(format!("/api/messages/search?q=pineapple&conversation_id={conv_id}"))
            .header("authorization", format!("Bearer {}", bob_auth.token))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(search_res.query, "pineapple");
    assert_eq!(search_res.messages.len(), 1);
    assert_eq!(
        search_res.messages[0].content,
        "Early archive keyword: pineapple"
    );

    // Non-participant Eve cannot search Alice & Bob's conversation.
    let eve_search_resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/messages/search?q=pineapple&conversation_id={conv_id}"))
                .header("authorization", format!("Bearer {}", eve_auth.token))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(eve_search_resp.status(), StatusCode::FORBIDDEN);

    // Global search for Eve returns empty.
    let (status, eve_global): (StatusCode, SearchMessagesResponse) = http_json(
        &app,
        Request::builder()
            .uri("/api/messages/search?q=pineapple")
            .header("authorization", format!("Bearer {}", eve_auth.token))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(eve_global.messages.is_empty());

    // Reopen database directly from disk to verify full message saving persisted.
    let _ = base_url;
    let reopened = messaging_server::db::Database::open(&db_path_str).unwrap();
    let stats = reopened.server_db_stats().unwrap();
    assert_eq!(stats.total_messages, 5);
    let (all_saved, has_more) = reopened
        .list_messages_paginated(&conv_id, &alice_auth.user.id, 50, None)
        .unwrap();
    assert!(!has_more);
    assert_eq!(all_saved.len(), 5);
}

