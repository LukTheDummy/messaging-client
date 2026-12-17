use std::net::IpAddr;

use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use messaging_protocol::{
    normalize_handle, AuthResponse, ErrorResponse, HealthResponse, LoginRequest,
    MessagesPageResponse, RegisterRequest, SearchMessagesResponse, ServerInfoResponse,
    WireConversation, WireUser,
};
use serde::Deserialize;

use crate::auth;
use crate::db::DbError;
use crate::net::ClientIp;
use crate::AppContext;

pub struct ApiError(pub DbError);

impl From<DbError> for ApiError {
    fn from(err: DbError) -> Self {
        Self(err)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let status = match &self.0 {
            DbError::BadRequest(_) => StatusCode::BAD_REQUEST,
            DbError::Unauthorized(_) => StatusCode::UNAUTHORIZED,
            DbError::Forbidden(_) => StatusCode::FORBIDDEN,
            DbError::NotFound(_) => StatusCode::NOT_FOUND,
            DbError::Conflict(_) => StatusCode::CONFLICT,
            DbError::TooManyRequests(_) => StatusCode::TOO_MANY_REQUESTS,
            DbError::ServiceUnavailable(_) => StatusCode::SERVICE_UNAVAILABLE,
            DbError::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,
        };
        (
            status,
            Json(ErrorResponse {
                error: self.0.to_string(),
            }),
        )
            .into_response()
    }
}

pub fn extract_bearer_token(headers: &HeaderMap) -> Option<String> {
    let raw = headers.get(header::AUTHORIZATION)?.to_str().ok()?;
    let mut parts = raw.splitn(2, ' ');
    let scheme = parts.next()?.trim();
    let token = parts.next()?.trim();
    if scheme.eq_ignore_ascii_case("bearer") && !token.is_empty() {
        Some(token.to_string())
    } else {
        None
    }
}

async fn require_bearer_user(
    ctx: &AppContext,
    headers: &HeaderMap,
    client_ip: IpAddr,
) -> Result<WireUser, ApiError> {
    if let Some(ban_msg) = ctx.manager.is_ip_banned(client_ip) {
        return Err(DbError::Forbidden(ban_msg).into());
    }
    let token = extract_bearer_token(headers).ok_or_else(|| {
        DbError::Unauthorized("Missing Authorization: Bearer <token> header".to_string())
    })?;
    let token_hash = auth::hash_token(&token);
    let db = ctx.db.clone();
    let user = tokio::task::spawn_blocking(move || db.find_user_by_session_token(&token_hash))
        .await
        .map_err(|e| DbError::Internal(format!("Task join error: {e}")))??;

    user.ok_or_else(|| {
        ApiError(DbError::Unauthorized(
            "Invalid or expired auth token".to_string(),
        ))
    })
}

pub async fn health(State(ctx): State<AppContext>) -> Json<HealthResponse> {
    let cfg = ctx.manager.runtime_config();
    let admission = ctx.manager.admission_snapshot();
    let status = if cfg.maintenance_mode {
        "maintenance"
    } else {
        "ok"
    };
    Json(HealthResponse {
        status: status.to_string(),
        version: env!("CARGO_PKG_VERSION").to_string(),
        online_users: ctx.hub.online_user_count(),
        active_connections: admission.active_connections,
        max_connections: cfg.max_connections,
        uptime_secs: ctx.manager.uptime_secs(),
        accepting_connections: ctx.manager.is_accepting_connections(),
    })
}

pub async fn server_info(State(ctx): State<AppContext>) -> Json<ServerInfoResponse> {
    let cfg = ctx.manager.runtime_config();
    let admission = ctx.manager.admission_snapshot();
    let status = if cfg.maintenance_mode {
        "maintenance"
    } else {
        "ok"
    };
    Json(ServerInfoResponse {
        server_name: cfg.server_name,
        version: env!("CARGO_PKG_VERSION").to_string(),
        status: status.to_string(),
        public_url: cfg.public_url,
        ws_path: "/ws".to_string(),
        online_users: ctx.hub.online_user_count(),
        active_connections: admission.active_connections,
        max_connections: cfg.max_connections,
        accepting_connections: ctx.manager.is_accepting_connections(),
        maintenance_mode: cfg.maintenance_mode,
        maintenance_reason: cfg.maintenance_reason,
        registration_open: cfg.registration_open,
        require_auth: ctx.settings.require_auth,
        heartbeat_interval_secs: ctx.settings.heartbeat_interval_secs,
        uptime_secs: ctx.manager.uptime_secs(),
    })
}

pub async fn register(
    State(ctx): State<AppContext>,
    ClientIp(client_ip): ClientIp,
    Json(req): Json<RegisterRequest>,
) -> Result<(StatusCode, Json<AuthResponse>), ApiError> {
    if let Some(ban_msg) = ctx.manager.is_ip_banned(client_ip) {
        return Err(DbError::Forbidden(ban_msg).into());
    }
    if !ctx.manager.check_auth_rate_limit(client_ip) {
        return Err(DbError::TooManyRequests(
            "Too many authentication attempts; please wait".to_string(),
        )
        .into());
    }
    let cfg = ctx.manager.runtime_config();
    if !cfg.registration_open {
        return Err(DbError::Forbidden(
            "Registration is currently closed by the server administrator".to_string(),
        )
        .into());
    }

    let handle = normalize_handle(&req.handle).map_err(DbError::BadRequest)?;
    let password = req.password;
    let display_name = req.display_name;
    let db = ctx.db.clone();

    let (mut user, token) =
        tokio::task::spawn_blocking(move || -> Result<(WireUser, String), DbError> {
            let pw_hash = auth::hash_password(&password).map_err(DbError::BadRequest)?;
            let user = db.register_user(&handle, display_name.as_deref(), &pw_hash)?;
            let token = auth::generate_session_token();
            let token_hash = auth::hash_token(&token);
            db.create_session(&user.id, &token_hash)?;
            Ok((user, token))
        })
        .await
        .map_err(|e| DbError::Internal(format!("Task join error: {e}")))??;

    user.presence = ctx.hub.effective_presence(&user.id);
    Ok((StatusCode::CREATED, Json(AuthResponse { user, token })))
}

pub async fn login(
    State(ctx): State<AppContext>,
    ClientIp(client_ip): ClientIp,
    Json(req): Json<LoginRequest>,
) -> Result<Json<AuthResponse>, ApiError> {
    if let Some(ban_msg) = ctx.manager.is_ip_banned(client_ip) {
        return Err(DbError::Forbidden(ban_msg).into());
    }
    if !ctx.manager.check_auth_rate_limit(client_ip) {
        return Err(DbError::TooManyRequests(
            "Too many authentication attempts; please wait".to_string(),
        )
        .into());
    }

    let handle = normalize_handle(&req.handle).map_err(DbError::BadRequest)?;
    let password = req.password;
    let db = ctx.db.clone();

    let (mut user, token) =
        tokio::task::spawn_blocking(move || -> Result<(WireUser, String), DbError> {
            let user = db.verify_login(&handle, &password, auth::verify_password)?;
            let token = auth::generate_session_token();
            let token_hash = auth::hash_token(&token);
            db.create_session(&user.id, &token_hash)?;
            Ok((user, token))
        })
        .await
        .map_err(|e| DbError::Internal(format!("Task join error: {e}")))??;

    user.presence = ctx.hub.effective_presence(&user.id);
    Ok(Json(AuthResponse { user, token }))
}

#[derive(Debug, Deserialize)]
pub struct UsersQuery {
    pub q: Option<String>,
    pub limit: Option<usize>,
}

pub async fn list_users(
    State(ctx): State<AppContext>,
    Query(query): Query<UsersQuery>,
) -> Result<Json<Vec<WireUser>>, ApiError> {
    let db = ctx.db.clone();
    let q = query.q;
    let limit = query.limit.unwrap_or(50);

    let mut users = tokio::task::spawn_blocking(move || db.list_users(q.as_deref(), limit))
        .await
        .map_err(|e| DbError::Internal(format!("Task join error: {e}")))??;

    for user in &mut users {
        user.presence = ctx.hub.effective_presence(&user.id);
    }

    Ok(Json(users))
}

pub async fn get_user_by_handle(
    State(ctx): State<AppContext>,
    Path(handle): Path<String>,
) -> Result<Json<WireUser>, ApiError> {
    let db = ctx.db.clone();
    let user = tokio::task::spawn_blocking(move || db.find_user_by_handle(&handle))
        .await
        .map_err(|e| DbError::Internal(format!("Task join error: {e}")))??;

    let mut user =
        user.ok_or_else(|| ApiError(DbError::NotFound("User not found".to_string())))?;
    user.presence = ctx.hub.effective_presence(&user.id);
    Ok(Json(user))
}

pub async fn list_conversations(
    State(ctx): State<AppContext>,
    ClientIp(client_ip): ClientIp,
    headers: HeaderMap,
) -> Result<Json<Vec<WireConversation>>, ApiError> {
    let user = require_bearer_user(&ctx, &headers, client_ip).await?;
    let db = ctx.db.clone();
    let max_history = ctx.settings.max_history;

    let mut conversations =
        tokio::task::spawn_blocking(move || db.load_user_conversations(&user.id, max_history))
            .await
            .map_err(|e| DbError::Internal(format!("Task join error: {e}")))??;

    for conv in &mut conversations {
        conv.peer.presence = ctx.hub.effective_presence(&conv.peer.id);
    }

    Ok(Json(conversations))
}

#[derive(Debug, Deserialize)]
pub struct MessagesQuery {
    pub limit: Option<usize>,
    pub before: Option<String>,
}

pub async fn list_conversation_messages(
    State(ctx): State<AppContext>,
    ClientIp(client_ip): ClientIp,
    headers: HeaderMap,
    Path(conversation_id): Path<String>,
    Query(query): Query<MessagesQuery>,
) -> Result<Json<MessagesPageResponse>, ApiError> {
    let user = require_bearer_user(&ctx, &headers, client_ip).await?;
    let db = ctx.db.clone();
    let cid = conversation_id.clone();
    let limit = query.limit.unwrap_or(50);
    let before = query.before;

    let (messages, has_more) = tokio::task::spawn_blocking(move || {
        db.list_messages_paginated(&cid, &user.id, limit, before.as_deref())
    })
    .await
    .map_err(|e| DbError::Internal(format!("Task join error: {e}")))??;

    Ok(Json(MessagesPageResponse {
        conversation_id,
        messages,
        has_more,
    }))
}

#[derive(Debug, Deserialize)]
pub struct SearchMessagesQuery {
    pub q: String,
    pub conversation_id: Option<String>,
    pub limit: Option<usize>,
}

pub async fn search_messages(
    State(ctx): State<AppContext>,
    ClientIp(client_ip): ClientIp,
    headers: HeaderMap,
    Query(query): Query<SearchMessagesQuery>,
) -> Result<Json<SearchMessagesResponse>, ApiError> {
    let user = require_bearer_user(&ctx, &headers, client_ip).await?;
    let db = ctx.db.clone();
    let q_clean = query.q.trim().to_string();
    let q_for_db = q_clean.clone();
    let conv_id = query.conversation_id;
    let limit = query.limit.unwrap_or(50);

    let messages = tokio::task::spawn_blocking(move || {
        db.search_messages_for_user(&user.id, conv_id.as_deref(), &q_for_db, limit)
    })
    .await
    .map_err(|e| DbError::Internal(format!("Task join error: {e}")))??;

    Ok(Json(SearchMessagesResponse {
        query: q_clean,
        messages,
    }))
}
