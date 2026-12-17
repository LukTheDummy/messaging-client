pub mod admin;
pub mod auth;
pub mod config;
pub mod db;
pub mod hub;
pub mod manager;
pub mod net;
pub mod rest;
pub mod web;
pub mod ws;

use std::sync::Arc;
use std::time::Duration;

use axum::extract::DefaultBodyLimit;
use axum::routing::{delete, get, patch, post};
use axum::Router;
use tower_http::cors::CorsLayer;
use tower_http::trace::TraceLayer;

use crate::config::ServerSettings;
use crate::db::{Database, DbError};
use crate::hub::Hub;
use crate::manager::ServerManager;
use crate::net::{ManagedTcpListener, PeerAddr};

#[derive(Clone)]
pub struct AppContext {
    pub settings: ServerSettings,
    pub db: Database,
    pub hub: Arc<Hub>,
    pub manager: Arc<ServerManager>,
}

impl AppContext {
    pub fn from_settings(settings: ServerSettings) -> Result<Self, DbError> {
        let db = Database::open(&settings.db_path)?;
        if settings.seed_demo {
            db.seed_demo_data_if_empty()?;
        }
        let initial_banned_ips = db.list_banned_ips()?;
        let manager = ServerManager::new(&settings, initial_banned_ips);
        Ok(Self {
            settings,
            db,
            hub: Arc::new(Hub::new()),
            manager,
        })
    }
}

pub fn build_router(ctx: AppContext) -> Router {
    let body_limit = ctx.settings.max_ws_frame_bytes;
    Router::new()
        .route("/", get(web::index))
        .route("/admin", get(web::admin_dashboard))
        .route("/health", get(rest::health))
        .route("/api/server/info", get(rest::server_info))
        .route("/ws", get(ws::ws_handler))
        .route("/api/auth/register", post(rest::register))
        .route("/api/auth/login", post(rest::login))
        .route("/api/users", get(rest::list_users))
        .route("/api/users/{handle}", get(rest::get_user_by_handle))
        .route("/api/conversations", get(rest::list_conversations))
        .route(
            "/api/conversations/{id}/messages",
            get(rest::list_conversation_messages),
        )
        .route("/api/messages/search", get(rest::search_messages))
        .route("/api/admin/status", get(admin::status))
        .route("/api/admin/connections", get(admin::list_connections))
        .route(
            "/api/admin/connections/{conn_id}/kick",
            post(admin::kick_connection),
        )
        .route("/api/admin/users", get(admin::list_users))
        .route("/api/admin/users/{handle}/kick", post(admin::kick_user))
        .route(
            "/api/admin/users/{handle}/ban",
            post(admin::ban_user).delete(admin::unban_user),
        )
        .route("/api/admin/bans", get(admin::list_bans))
        .route("/api/admin/bans/ip", post(admin::ban_ip))
        .route("/api/admin/bans/ip/{ip}", delete(admin::unban_ip))
        .route("/api/admin/config", patch(admin::update_config))
        .route("/api/admin/broadcast", post(admin::broadcast))
        .route("/api/admin/db/checkpoint", post(admin::checkpoint_db))
        .layer(DefaultBodyLimit::max(body_limit))
        .layer(CorsLayer::permissive())
        .layer(TraceLayer::new_for_http())
        .with_state(ctx)
}

pub async fn serve_listener(
    listener: tokio::net::TcpListener,
    ctx: AppContext,
) -> std::io::Result<()> {
    let tcp_keepalive = ctx.settings.tcp_keepalive_secs;
    let app = build_router(ctx);
    let managed = ManagedTcpListener::from_tokio(listener, tcp_keepalive);
    axum::serve(
        managed,
        app.into_make_service_with_connect_info::<PeerAddr>(),
    )
    .await
}

pub async fn serve(
    settings: ServerSettings,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let bind_addr = settings.bind_addr.clone();
    let tcp_keepalive = settings.tcp_keepalive_secs;
    let ctx = AppContext::from_settings(settings)?;
    let listener = ManagedTcpListener::bind(&bind_addr, tcp_keepalive).await?;
    let local_addr = listener.local_addr()?;

    let port = local_addr.port();
    let display_local_host = if local_addr.ip().is_unspecified() {
        "127.0.0.1".to_string()
    } else {
        local_addr.ip().to_string()
    };
    let lan_ip = ctx.manager.lan_ip();

    tracing::info!(
        "Relay server '{}' listening on {}",
        ctx.settings.server_name,
        local_addr
    );
    tracing::info!(
        "  Local client:   http://{}:{}/  (WebSocket: ws://{}:{}/ws)",
        display_local_host,
        port,
        display_local_host,
        port
    );
    if let Some(ref lan) = lan_ip {
        tracing::info!(
            "  LAN client:     http://{}:{}/  (WebSocket: ws://{}:{}/ws)",
            lan,
            port,
            lan,
            port
        );
        if local_addr.ip().is_unspecified() {
            tracing::info!(
                "  Port forward:   Forward external TCP port {} -> {}:{}",
                port,
                lan,
                port
            );
        }
    }
    if let Some(ref public_url) = ctx.settings.public_url {
        tracing::info!("  Public URL:     {}", public_url);
    }
    tracing::info!(
        "  Admin panel:    http://{}:{}/admin",
        display_local_host,
        port
    );
    tracing::info!(
        "  Limits:         max_conns={}, per_ip={}, per_user={}, heartbeat={}s/{}s",
        ctx.settings.max_connections,
        ctx.settings.max_connections_per_ip,
        ctx.settings.max_connections_per_user,
        ctx.settings.heartbeat_interval_secs,
        ctx.settings.heartbeat_timeout_secs
    );

    let db_stats_handle = ctx.db.clone();
    if let Ok(Ok(stats)) =
        tokio::task::spawn_blocking(move || db_stats_handle.server_db_stats()).await
    {
        tracing::info!(
            "  Storage:        {} ({} users, {} conversations, {} saved messages)",
            ctx.settings.db_path,
            stats.total_users,
            stats.total_conversations,
            stats.total_messages
        );
    }

    if ctx.settings.db_path != ":memory:" {
        let wal_db = ctx.db.clone();
        let mut wal_shutdown_rx = ctx.manager.subscribe_shutdown();
        tokio::spawn(async move {
            let interval_dur = Duration::from_secs(300);
            let mut ticker =
                tokio::time::interval_at(tokio::time::Instant::now() + interval_dur, interval_dur);
            loop {
                tokio::select! {
                    _ = ticker.tick() => {
                        let db_ref = wal_db.clone();
                        let _ = tokio::task::spawn_blocking(move || db_ref.checkpoint_wal_passive()).await;
                    }
                    _ = wal_shutdown_rx.changed() => {
                        if *wal_shutdown_rx.borrow() {
                            break;
                        }
                    }
                }
            }
        });
    }

    let app = build_router(ctx.clone());
    let shutdown_ctx = ctx.clone();

    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<PeerAddr>(),
    )
    .with_graceful_shutdown(async move {
        shutdown_signal().await;
        tracing::info!("Shutdown signal received; disconnecting WebSocket clients...");
        shutdown_ctx.manager.trigger_shutdown();
        let kicked = shutdown_ctx
            .hub
            .disconnect_all("Server is shutting down");
        if kicked > 0 {
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    })
    .await?;

    let db = ctx.db.clone();
    if let Ok(Ok((busy, log_frames, ckpt_frames))) =
        tokio::task::spawn_blocking(move || db.checkpoint_wal()).await
    {
        tracing::info!(
            "SQLite WAL checkpoint complete (busy={}, frames={}/{})",
            busy,
            ckpt_frames,
            log_frames
        );
    }

    Ok(())
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };

    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut sig) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            sig.recv().await;
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
}
