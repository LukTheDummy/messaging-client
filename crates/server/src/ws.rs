use std::time::Duration;

use axum::extract::ws::{Message, WebSocket};
use axum::extract::{State, WebSocketUpgrade};
use axum::http::HeaderMap;
use axum::response::IntoResponse;
use futures_util::{SinkExt, StreamExt};
use messaging_protocol::{ClientFrame, ServerFrame};
use tokio::sync::mpsc;
use tracing::{debug, warn};
use uuid::Uuid;

use crate::auth;
use crate::db::DbError;
use crate::rest::extract_bearer_token;
use crate::AppContext;

pub async fn ws_handler(
    ws: WebSocketUpgrade,
    State(ctx): State<AppContext>,
    headers: HeaderMap,
) -> impl IntoResponse {
    let header_token = extract_bearer_token(&headers);
    ws.on_upgrade(move |socket| handle_socket(socket, ctx, header_token))
}

async fn send_direct(ws_sink: &mut futures_util::stream::SplitSink<WebSocket, Message>, frame: &ServerFrame) {
    if let Ok(json) = serde_json::to_string(frame) {
        let _ = ws_sink.send(Message::Text(json.into())).await;
    }
}

async fn handle_socket(socket: WebSocket, ctx: AppContext, header_token: Option<String>) {
    let (mut ws_sink, mut ws_stream) = socket.split();

    // Expect ClientFrame::Authenticate within 15 seconds.
    let auth_frame = match tokio::time::timeout(Duration::from_secs(15), async {
        while let Some(msg_res) = ws_stream.next().await {
            match msg_res {
                Ok(Message::Text(text)) => {
                    return match serde_json::from_str::<ClientFrame>(text.as_str()) {
                        Ok(frame) => Ok(frame),
                        Err(e) => Err(format!("Malformed JSON frame: {e}")),
                    };
                }
                Ok(Message::Close(_)) | Err(_) => {
                    return Err("WebSocket closed before authentication".to_string());
                }
                Ok(Message::Ping(_)) | Ok(Message::Pong(_)) | Ok(Message::Binary(_)) => continue,
            }
        }
        Err("WebSocket closed before authentication".to_string())
    })
    .await
    {
        Ok(Ok(frame)) => frame,
        Ok(Err(msg)) => {
            send_direct(&mut ws_sink, &ServerFrame::Error { message: msg }).await;
            let _ = ws_sink.close().await;
            return;
        }
        Err(_) => {
            send_direct(
                &mut ws_sink,
                &ServerFrame::Error {
                    message: "Authentication timeout".to_string(),
                },
            )
            .await;
            let _ = ws_sink.close().await;
            return;
        }
    };

    let (handle, display_name, auth_token, initial_presence) = match auth_frame {
        ClientFrame::Authenticate {
            handle,
            display_name,
            auth_token,
            presence,
        } => (handle, display_name, auth_token.or(header_token), presence),
        _ => {
            send_direct(
                &mut ws_sink,
                &ServerFrame::Error {
                    message: "First frame must be Authenticate".to_string(),
                },
            )
            .await;
            let _ = ws_sink.close().await;
            return;
        }
    };

    let db = ctx.db.clone();
    let server_secret = ctx.settings.server_secret.clone();
    let require_auth = ctx.settings.require_auth;
    let auth_result = tokio::task::spawn_blocking(move || {
        db.authenticate_or_provision_ws_user(
            &handle,
            display_name.as_deref(),
            auth_token.as_deref(),
            initial_presence,
            server_secret.as_deref(),
            require_auth,
            auth::constant_time_eq,
            auth::hash_token,
        )
    })
    .await;

    let mut current_user = match auth_result {
        Ok(Ok(user)) => user,
        Ok(Err(err)) => {
            send_direct(
                &mut ws_sink,
                &ServerFrame::Error {
                    message: err.to_string(),
                },
            )
            .await;
            let _ = ws_sink.close().await;
            return;
        }
        Err(join_err) => {
            send_direct(
                &mut ws_sink,
                &ServerFrame::Error {
                    message: format!("Authentication task failed: {join_err}"),
                },
            )
            .await;
            let _ = ws_sink.close().await;
            return;
        }
    };

    let user_id = current_user.id.clone();
    let (tx, mut rx) = mpsc::unbounded_channel::<ServerFrame>();
    let (conn_id, presence_changed) = ctx.hub.register(&user_id, initial_presence, tx);
    current_user.presence = ctx.hub.effective_presence(&user_id);

    // Load initial snapshot and overlay live peer presence.
    let db_snap = ctx.db.clone();
    let uid_snap = user_id.clone();
    let max_history = ctx.settings.max_history;
    let snapshot_res =
        tokio::task::spawn_blocking(move || db_snap.load_user_conversations(&uid_snap, max_history))
            .await;

    match snapshot_res {
        Ok(Ok(mut conversations)) => {
            for conv in &mut conversations {
                conv.peer.presence = ctx.hub.effective_presence(&conv.peer.id);
            }
            ctx.hub.send_to_connection(
                &user_id,
                conn_id,
                ServerFrame::SyncSnapshot {
                    current_user: current_user.clone(),
                    conversations,
                },
            );
        }
        Ok(Err(e)) => {
            ctx.hub.send_to_connection(
                &user_id,
                conn_id,
                ServerFrame::Error {
                    message: format!("Failed to load conversations: {e}"),
                },
            );
        }
        Err(e) => {
            ctx.hub.send_to_connection(
                &user_id,
                conn_id,
                ServerFrame::Error {
                    message: format!("Failed to load conversations: {e}"),
                },
            );
        }
    }

    if let Some(new_presence) = presence_changed {
        broadcast_presence(&ctx, &user_id, new_presence).await;
    }

    debug!(user_id = %user_id, handle = %current_user.handle, %conn_id, "WebSocket client authenticated");

    let writer_task = tokio::spawn(async move {
        while let Some(frame) = rx.recv().await {
            let Ok(json) = serde_json::to_string(&frame) else {
                continue;
            };
            if ws_sink.send(Message::Text(json.into())).await.is_err() {
                break;
            }
        }
        let _ = ws_sink.close().await;
    });

    while let Some(msg_res) = ws_stream.next().await {
        match msg_res {
            Ok(Message::Text(text)) => {
                match serde_json::from_str::<ClientFrame>(text.as_str()) {
                    Ok(frame) => handle_client_frame(&ctx, &user_id, conn_id, frame).await,
                    Err(e) => {
                        ctx.hub.send_to_connection(
                            &user_id,
                            conn_id,
                            ServerFrame::Error {
                                message: format!("Invalid protocol frame: {e}"),
                            },
                        );
                    }
                }
            }
            Ok(Message::Close(_)) => break,
            Ok(Message::Ping(_)) | Ok(Message::Pong(_)) | Ok(Message::Binary(_)) => {}
            Err(e) => {
                debug!(user_id = %user_id, %conn_id, error = %e, "WebSocket read error");
                break;
            }
        }
    }

    let (no_conns_left, pres_changed) = ctx.hub.unregister(&user_id, conn_id);
    drop(writer_task);

    if no_conns_left {
        let typing_convs = ctx.hub.clear_all_typing_for_user(&user_id);
        for conv_id in typing_convs {
            let db = ctx.db.clone();
            let uid = user_id.clone();
            let cid = conv_id.clone();
            if let Ok(Ok(peer_id)) =
                tokio::task::spawn_blocking(move || db.get_conversation_peer_id(&cid, &uid)).await
            {
                ctx.hub.send_to_user(
                    &peer_id,
                    &ServerFrame::PeerTyping {
                        conversation_id: conv_id,
                        is_typing: false,
                    },
                );
            }
        }
    }

    if let Some(new_presence) = pres_changed {
        broadcast_presence(&ctx, &user_id, new_presence).await;
    }

    debug!(user_id = %user_id, %conn_id, "WebSocket client disconnected");
}

async fn broadcast_presence(
    ctx: &AppContext,
    user_id: &str,
    presence: messaging_protocol::WirePresence,
) {
    let db = ctx.db.clone();
    let uid = user_id.to_string();
    if let Ok(Ok(peers)) = tokio::task::spawn_blocking(move || db.list_peer_user_ids(&uid)).await {
        let frame = ServerFrame::PeerPresenceChanged {
            user_id: user_id.to_string(),
            presence,
        };
        for peer_id in peers {
            ctx.hub.send_to_user(&peer_id, &frame);
        }
    }
}

async fn handle_client_frame(
    ctx: &AppContext,
    user_id: &str,
    conn_id: Uuid,
    frame: ClientFrame,
) {
    match frame {
        ClientFrame::Authenticate { .. } => {
            ctx.hub.send_to_connection(
                user_id,
                conn_id,
                ServerFrame::Error {
                    message: "Already authenticated".to_string(),
                },
            );
        }
        ClientFrame::Ping => {
            ctx.hub
                .send_to_connection(user_id, conn_id, ServerFrame::Pong);
        }
        ClientFrame::SendMessage {
            conversation_id,
            local_id,
            content,
            reply_to,
            attachments,
        } => {
            let db = ctx.db.clone();
            let cid = conversation_id.clone();
            let uid = user_id.to_string();
            let lid = local_id.clone();
            let res = tokio::task::spawn_blocking(move || {
                db.insert_message(&cid, &uid, &lid, &content, reply_to.as_deref(), &attachments)
            })
            .await;

            match res {
                Ok(Ok((msg, peer_id, was_duplicate))) => {
                    ctx.hub.send_to_connection(
                        user_id,
                        conn_id,
                        ServerFrame::MessageSent {
                            conversation_id: conversation_id.clone(),
                            local_id,
                            message: msg.clone(),
                        },
                    );

                    if !was_duplicate {
                        if ctx.hub.clear_typing(&conversation_id, user_id) {
                            ctx.hub.send_to_user(
                                &peer_id,
                                &ServerFrame::PeerTyping {
                                    conversation_id: conversation_id.clone(),
                                    is_typing: false,
                                },
                            );
                        }

                        ctx.hub.send_to_user_except(
                            user_id,
                            conn_id,
                            &ServerFrame::MessageReceived {
                                conversation_id: conversation_id.clone(),
                                message: msg.clone(),
                                conversation: None,
                            },
                        );

                        let db_conv = ctx.db.clone();
                        let cid_peer = conversation_id.clone();
                        let pid = peer_id.clone();
                        let max_history = ctx.settings.max_history;
                        let peer_conv_opt = tokio::task::spawn_blocking(move || {
                            db_conv.load_conversation_for_user(&cid_peer, &pid, max_history)
                        })
                        .await
                        .ok()
                        .and_then(|r| r.ok())
                        .flatten()
                        .map(|mut conv| {
                            // Exclude the newly delivered message and its unread increment so the client
                            // applies IncomingConversation + MessageReceived without duplicating either.
                            conv.messages.retain(|m| m.id != msg.id);
                            conv.unread_count = conv.unread_count.saturating_sub(1);
                            conv.peer.presence = ctx.hub.effective_presence(user_id);
                            conv.peer_typing = false;
                            conv
                        });

                        ctx.hub.send_to_user(
                            &peer_id,
                            &ServerFrame::MessageReceived {
                                conversation_id,
                                message: msg,
                                conversation: peer_conv_opt,
                            },
                        );
                    }
                }
                Ok(Err(err)) => {
                    ctx.hub.send_to_connection(
                        user_id,
                        conn_id,
                        ServerFrame::MessageFailed {
                            conversation_id,
                            local_id,
                            error: err.to_string(),
                        },
                    );
                }
                Err(join_err) => {
                    warn!(error = %join_err, "SendMessage join error");
                    ctx.hub.send_to_connection(
                        user_id,
                        conn_id,
                        ServerFrame::MessageFailed {
                            conversation_id,
                            local_id,
                            error: "Internal server error".to_string(),
                        },
                    );
                }
            }
        }
        ClientFrame::EditMessage {
            conversation_id,
            message_id,
            new_content,
        } => {
            let db = ctx.db.clone();
            let cid = conversation_id.clone();
            let mid = message_id.clone();
            let uid = user_id.to_string();
            let res = tokio::task::spawn_blocking(move || {
                db.edit_message(&cid, &mid, &uid, &new_content)
            })
            .await;

            match res {
                Ok(Ok((updated_content, edited_at, peer_id))) => {
                    let frame = ServerFrame::MessageEdited {
                        conversation_id,
                        message_id,
                        new_content: updated_content,
                        edited_at,
                    };
                    ctx.hub.send_to_user(user_id, &frame);
                    ctx.hub.send_to_user(&peer_id, &frame);
                }
                Ok(Err(err)) => {
                    ctx.hub.send_to_connection(
                        user_id,
                        conn_id,
                        ServerFrame::Error {
                            message: err.to_string(),
                        },
                    );
                }
                Err(e) => {
                    warn!(error = %e, "EditMessage join error");
                }
            }
        }
        ClientFrame::DeleteMessage {
            conversation_id,
            message_id,
        } => {
            let db = ctx.db.clone();
            let cid = conversation_id.clone();
            let mid = message_id.clone();
            let uid = user_id.to_string();
            let res = tokio::task::spawn_blocking(move || db.delete_message(&cid, &mid, &uid)).await;

            match res {
                Ok(Ok(peer_id)) => {
                    let frame = ServerFrame::MessageDeleted {
                        conversation_id,
                        message_id,
                    };
                    ctx.hub.send_to_user(user_id, &frame);
                    ctx.hub.send_to_user(&peer_id, &frame);
                }
                Ok(Err(err)) => {
                    ctx.hub.send_to_connection(
                        user_id,
                        conn_id,
                        ServerFrame::Error {
                            message: err.to_string(),
                        },
                    );
                }
                Err(e) => {
                    warn!(error = %e, "DeleteMessage join error");
                }
            }
        }
        ClientFrame::MarkRead { conversation_id } => {
            let db = ctx.db.clone();
            let uid = user_id.to_string();
            let res = tokio::task::spawn_blocking(move || db.mark_read(&conversation_id, &uid)).await;
            if let Ok(Err(err)) = res {
                ctx.hub.send_to_connection(
                    user_id,
                    conn_id,
                    ServerFrame::Error {
                        message: err.to_string(),
                    },
                );
            }
        }
        ClientFrame::StartConversation {
            handle,
            display_name,
        } => {
            let db = ctx.db.clone();
            let uid = user_id.to_string();
            let max_history = ctx.settings.max_history;
            let res = tokio::task::spawn_blocking(move || {
                db.get_or_create_dm(&uid, &handle, display_name.as_deref(), max_history)
            })
            .await;

            match res {
                Ok(Ok((mut conv, peer_id, _newly_created))) => {
                    conv.peer.presence = ctx.hub.effective_presence(&peer_id);
                    ctx.hub.send_to_connection(
                        user_id,
                        conn_id,
                        ServerFrame::ConversationCreated {
                            conversation: conv.clone(),
                            focus: true,
                        },
                    );
                    ctx.hub.send_to_user_except(
                        user_id,
                        conn_id,
                        &ServerFrame::ConversationCreated {
                            conversation: conv,
                            focus: false,
                        },
                    );
                }
                Ok(Err(err)) => {
                    ctx.hub.send_to_connection(
                        user_id,
                        conn_id,
                        ServerFrame::Error {
                            message: err.to_string(),
                        },
                    );
                }
                Err(e) => {
                    warn!(error = %e, "StartConversation join error");
                }
            }
        }
        ClientFrame::SetPresence { presence } => {
            let db = ctx.db.clone();
            let uid = user_id.to_string();
            let _ = tokio::task::spawn_blocking(move || db.set_preferred_presence(&uid, presence))
                .await;
            if let Some(new_eff) = ctx.hub.set_presence(user_id, presence) {
                broadcast_presence(ctx, user_id, new_eff).await;
            }
        }
        ClientFrame::SendTyping { conversation_id } => {
            let db = ctx.db.clone();
            let uid = user_id.to_string();
            let cid = conversation_id.clone();
            let res =
                tokio::task::spawn_blocking(move || db.get_conversation_peer_id(&cid, &uid)).await;

            match res {
                Ok(Ok(peer_id)) => {
                    let gen = ctx.hub.bump_typing(&conversation_id, user_id);
                    ctx.hub.send_to_user(
                        &peer_id,
                        &ServerFrame::PeerTyping {
                            conversation_id: conversation_id.clone(),
                            is_typing: true,
                        },
                    );

                    let hub = ctx.hub.clone();
                    let sender_id = user_id.to_string();
                    let ttl = Duration::from_secs(ctx.settings.typing_ttl_secs);
                    tokio::spawn(async move {
                        tokio::time::sleep(ttl).await;
                        if hub.clear_typing_if_gen(&conversation_id, &sender_id, gen) {
                            hub.send_to_user(
                                &peer_id,
                                &ServerFrame::PeerTyping {
                                    conversation_id,
                                    is_typing: false,
                                },
                            );
                        }
                    });
                }
                Ok(Err(DbError::NotFound(_))) | Ok(Err(DbError::Forbidden(_))) => {}
                Ok(Err(e)) => {
                    warn!(error = %e, "SendTyping error");
                }
                Err(e) => {
                    warn!(error = %e, "SendTyping join error");
                }
            }
        }
        ClientFrame::UpdateProfile {
            display_name,
            status_text,
            about_me,
            avatar_color,
            banner_color,
            avatar_image,
            banner_image,
        } => {
            let db = ctx.db.clone();
            let uid = user_id.to_string();
            let max_history = ctx.settings.max_history;
            let res = tokio::task::spawn_blocking(move || {
                let status_ref = status_text.as_ref().map(|opt| opt.as_deref());
                let avatar_img_ref = avatar_image.as_ref().map(|opt| opt.as_deref());
                let banner_img_ref = banner_image.as_ref().map(|opt| opt.as_deref());
                let updated = db.update_profile(
                    &uid,
                    display_name.as_deref(),
                    status_ref,
                    about_me.as_deref(),
                    avatar_color,
                    banner_color,
                    avatar_img_ref,
                    banner_img_ref,
                )?;
                let convs = db.load_user_conversations(&uid, max_history)?;
                Ok::<_, DbError>((updated, convs))
            })
            .await;

            match res {
                Ok(Ok((mut updated_user, mut convs))) => {
                    updated_user.presence = ctx.hub.effective_presence(user_id);
                    for c in &mut convs {
                        c.peer.presence = ctx.hub.effective_presence(&c.peer.id);
                    }
                    ctx.hub.send_to_user(
                        user_id,
                        &ServerFrame::SyncSnapshot {
                            current_user: updated_user,
                            conversations: convs,
                        },
                    );
                }
                Ok(Err(err)) => {
                    ctx.hub.send_to_connection(
                        user_id,
                        conn_id,
                        ServerFrame::Error {
                            message: err.to_string(),
                        },
                    );
                }
                Err(e) => {
                    warn!(error = %e, "UpdateProfile join error");
                }
            }
        }
        ClientFrame::UpdateConversationMeta {
            conversation_id,
            pinned,
            note,
        } => {
            let db = ctx.db.clone();
            let uid = user_id.to_string();
            let res = tokio::task::spawn_blocking(move || {
                db.update_conversation_meta(&conversation_id, &uid, pinned, note.as_deref())
            })
            .await;

            if let Ok(Err(err)) = res {
                ctx.hub.send_to_connection(
                    user_id,
                    conn_id,
                    ServerFrame::Error {
                        message: err.to_string(),
                    },
                );
            }
        }
    }
}
