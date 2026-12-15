pub mod auth;
pub mod config;
pub mod db;
pub mod hub;
pub mod rest;
pub mod web;
pub mod ws;

use std::sync::Arc;

use axum::routing::{get, post};
use axum::Router;
use tower_http::cors::CorsLayer;
use tower_http::trace::TraceLayer;

use crate::config::ServerSettings;
use crate::db::{Database, DbError};
use crate::hub::Hub;

#[derive(Clone)]
pub struct AppContext {
    pub settings: ServerSettings,
    pub db: Database,
    pub hub: Arc<Hub>,
}

impl AppContext {
    pub fn from_settings(settings: ServerSettings) -> Result<Self, DbError> {
        let db = Database::open(&settings.db_path)?;
        if settings.seed_demo {
            db.seed_demo_data_if_empty()?;
        }
        Ok(Self {
            settings,
            db,
            hub: Arc::new(Hub::new()),
        })
    }
}

pub fn build_router(ctx: AppContext) -> Router {
    Router::new()
        .route("/", get(web::index))
        .route("/health", get(rest::health))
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
        .layer(CorsLayer::permissive())
        .layer(TraceLayer::new_for_http())
        .with_state(ctx)
}

pub async fn serve_listener(
    listener: tokio::net::TcpListener,
    ctx: AppContext,
) -> std::io::Result<()> {
    let app = build_router(ctx);
    axum::serve(listener, app).await
}

pub async fn serve(settings: ServerSettings) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let bind_addr = settings.bind_addr.clone();
    let ctx = AppContext::from_settings(settings)?;
    let app = build_router(ctx);
    let listener = tokio::net::TcpListener::bind(&bind_addr).await?;
    let local_addr = listener.local_addr()?;

    tracing::info!(
        "Relay messaging server listening on http://{} (WebSocket: ws://{}/ws)",
        local_addr,
        local_addr
    );

    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await?;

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
