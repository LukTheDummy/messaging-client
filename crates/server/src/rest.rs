use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use messaging_protocol::{
    normalize_handle, AuthResponse, ErrorResponse, HealthResponse, LoginRequest,
    MessagesPageResponse, RegisterRequest, WireConversation, WireUser,
};
use serde::Deserialize;

use crate::auth;
use crate::db::DbError;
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

async fn require_bearer_user(ctx: &AppContext, headers: &HeaderMap) -> Result<WireUser, ApiError> {
    let token = extract_bearer_token(headers)
        .ok_or_else(|| DbError::Unauthorized("Missing Authorization: Bearer <token> header".to_string()))?;
    let token_hash = auth::hash_token(&token);
    let db = ctx.db.clone();
    let user = tokio::task::spawn_blocking(move || db.find_user_by_session_token(&token_hash))
        .await
        .map_err(|e| DbError::Internal(format!("Task join error: {e}")))??;

    user.ok_or_else(|| ApiError(DbError::Unauthorized("Invalid or expired auth token".to_string())))
}

pub async fn health(State(ctx): State<AppContext>) -> Json<HealthResponse> {
    Json(HealthResponse {
        status: "ok".to_string(),
        version: env!("CARGO_PKG_VERSION").to_string(),
        online_users: ctx.hub.online_user_count(),
    })
}

pub async fn register(
    State(ctx): State<AppContext>,
    Json(req): Json<RegisterRequest>,
) -> Result<(StatusCode, Json<AuthResponse>), ApiError> {
    let handle = normalize_handle(&req.handle).map_err(DbError::BadRequest)?;
    let password = req.password;
    let display_name = req.display_name;
    let db = ctx.db.clone();

    let (mut user, token) = tokio::task::spawn_blocking(move || -> Result<(WireUser, String), DbError> {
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
    Json(req): Json<LoginRequest>,
) -> Result<Json<AuthResponse>, ApiError> {
    let handle = normalize_handle(&req.handle).map_err(DbError::BadRequest)?;
    let password = req.password;
    let db = ctx.db.clone();

    let (mut user, token) = tokio::task::spawn_blocking(move || -> Result<(WireUser, String), DbError> {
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

    let mut user = user.ok_or_else(|| ApiError(DbError::NotFound("User not found".to_string())))?;
    user.presence = ctx.hub.effective_presence(&user.id);
    Ok(Json(user))
}

pub async fn list_conversations(
    State(ctx): State<AppContext>,
    headers: HeaderMap,
) -> Result<Json<Vec<WireConversation>>, ApiError> {
    let user = require_bearer_user(&ctx, &headers).await?;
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
    headers: HeaderMap,
    Path(conversation_id): Path<String>,
    Query(query): Query<MessagesQuery>,
) -> Result<Json<MessagesPageResponse>, ApiError> {
    let user = require_bearer_user(&ctx, &headers).await?;
    let db = ctx.db.clone();
    let cid = conversation_id.clone();
    let limit = query.limit.unwrap_or(50);
    let before = query.before;

    let messages = tokio::task::spawn_blocking(move || {
        db.list_messages_paginated(&cid, &user.id, limit, before.as_deref())
    })
    .await
    .map_err(|e| DbError::Internal(format!("Task join error: {e}")))??;

    Ok(Json(MessagesPageResponse {
        conversation_id,
        messages,
    }))
}
