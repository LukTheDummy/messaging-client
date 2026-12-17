use std::net::IpAddr;

use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::Json;
use messaging_protocol::{
    AdminBansResponse, AdminConfigUpdateRequest, AdminConnectionInfo, AdminRuntimeConfig,
    AdminServerStatusResponse, AdminUserInfo, BanIpRequest, BanRequest, BannedIpEntry,
    BannedUserEntry, BroadcastRequest, BroadcastResponse, DbCheckpointResponse, KickRequest,
    KickResponse,
};
use serde::Deserialize;
use uuid::Uuid;

use crate::auth;
use crate::db::DbError;
use crate::rest::{extract_bearer_token, ApiError};
use crate::AppContext;

fn extract_admin_token(headers: &HeaderMap) -> Option<String> {
    extract_bearer_token(headers).or_else(|| {
        headers
            .get("x-admin-token")
            .and_then(|v| v.to_str().ok())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
    })
}

fn require_admin(ctx: &AppContext, headers: &HeaderMap) -> Result<(), ApiError> {
    let Some(expected) = ctx.settings.admin_token.as_deref() else {
        return Err(DbError::ServiceUnavailable(
            "Admin API is disabled (set RELAY_ADMIN_TOKEN to enable)".to_string(),
        )
        .into());
    };
    let Some(supplied) = extract_admin_token(headers) else {
        return Err(DbError::Unauthorized("Missing admin authorization token".to_string()).into());
    };
    if !auth::constant_time_eq(&supplied, expected) {
        return Err(DbError::Unauthorized("Invalid admin authorization token".to_string()).into());
    }
    Ok(())
}

pub async fn status(
    State(ctx): State<AppContext>,
    headers: HeaderMap,
) -> Result<Json<AdminServerStatusResponse>, ApiError> {
    require_admin(&ctx, &headers)?;
    let db = ctx.db.clone();
    let db_stats = tokio::task::spawn_blocking(move || db.server_db_stats())
        .await
        .map_err(|e| DbError::Internal(format!("Task join error: {e}")))??;

    let admission = ctx.manager.admission_snapshot();
    let cfg = ctx.manager.runtime_config();

    Ok(Json(AdminServerStatusResponse {
        version: env!("CARGO_PKG_VERSION").to_string(),
        bind_addr: ctx.settings.bind_addr.clone(),
        lan_ip: ctx.manager.lan_ip(),
        started_at: ctx.manager.started_at(),
        uptime_secs: ctx.manager.uptime_secs(),
        online_users: ctx.hub.online_user_count(),
        active_connections: admission.active_connections,
        pending_connections: admission.pending_connections,
        peak_online_users: ctx.hub.peak_online_users(),
        peak_connections: admission.peak_connections,
        total_connections_accepted: admission.total_accepted,
        total_connections_rejected: admission.total_rejected,
        total_messages_routed: ctx.hub.total_messages_routed(),
        total_users: db_stats.total_users,
        registered_users: db_stats.registered_users,
        total_conversations: db_stats.total_conversations,
        total_messages: db_stats.total_messages,
        banned_users: db_stats.banned_users,
        banned_ips: db_stats.banned_ips,
        require_auth: ctx.settings.require_auth,
        has_server_secret: ctx.settings.server_secret.is_some(),
        trust_proxy: ctx.settings.trust_proxy,
        heartbeat_interval_secs: ctx.settings.heartbeat_interval_secs,
        heartbeat_timeout_secs: ctx.settings.heartbeat_timeout_secs,
        max_ws_frame_bytes: ctx.settings.max_ws_frame_bytes,
        db_path: Some(ctx.settings.db_path.clone()),
        config: cfg,
    }))
}

pub async fn list_connections(
    State(ctx): State<AppContext>,
    headers: HeaderMap,
) -> Result<Json<Vec<AdminConnectionInfo>>, ApiError> {
    require_admin(&ctx, &headers)?;
    Ok(Json(ctx.hub.list_connections()))
}

pub async fn kick_connection(
    State(ctx): State<AppContext>,
    headers: HeaderMap,
    Path(conn_id_raw): Path<String>,
    body: Option<Json<KickRequest>>,
) -> Result<Json<KickResponse>, ApiError> {
    require_admin(&ctx, &headers)?;
    let conn_id = Uuid::parse_str(conn_id_raw.trim())
        .map_err(|_| DbError::BadRequest("Invalid connection UUID".to_string()))?;
    let reason = body
        .and_then(|Json(r)| r.reason)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Disconnected by server administrator".to_string());

    if !ctx.hub.kick_connection(conn_id, &reason) {
        return Err(DbError::NotFound("Connection not found".to_string()).into());
    }
    Ok(Json(KickResponse { disconnected: 1 }))
}

#[derive(Debug, Deserialize)]
pub struct AdminUsersQuery {
    pub limit: Option<usize>,
}

pub async fn list_users(
    State(ctx): State<AppContext>,
    headers: HeaderMap,
    Query(query): Query<AdminUsersQuery>,
) -> Result<Json<Vec<AdminUserInfo>>, ApiError> {
    require_admin(&ctx, &headers)?;
    let db = ctx.db.clone();
    let limit = query.limit.unwrap_or(200);
    let rows = tokio::task::spawn_blocking(move || db.list_admin_users(limit))
        .await
        .map_err(|e| DbError::Internal(format!("Task join error: {e}")))??;

    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let mut user = row.user;
        user.presence = ctx.hub.effective_presence(&user.id);
        let active_connections = ctx.hub.user_connection_count(&user.id);
        let (banned, ban_reason) = match row.ban_reason {
            Some(reason) => (true, reason),
            None => (false, None),
        };
        out.push(AdminUserInfo {
            user,
            registered: row.registered,
            active_connections,
            banned,
            ban_reason,
        });
    }
    Ok(Json(out))
}

pub async fn kick_user(
    State(ctx): State<AppContext>,
    headers: HeaderMap,
    Path(handle): Path<String>,
    body: Option<Json<KickRequest>>,
) -> Result<Json<KickResponse>, ApiError> {
    require_admin(&ctx, &headers)?;
    let db = ctx.db.clone();
    let user = tokio::task::spawn_blocking(move || db.find_user_by_handle(&handle))
        .await
        .map_err(|e| DbError::Internal(format!("Task join error: {e}")))??
        .ok_or_else(|| ApiError(DbError::NotFound("User not found".to_string())))?;

    let reason = body
        .and_then(|Json(r)| r.reason)
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Disconnected by server administrator".to_string());

    let disconnected = ctx.hub.kick_user(&user.id, &reason);
    Ok(Json(KickResponse { disconnected }))
}

pub async fn ban_user(
    State(ctx): State<AppContext>,
    headers: HeaderMap,
    Path(handle): Path<String>,
    body: Option<Json<BanRequest>>,
) -> Result<Json<BannedUserEntry>, ApiError> {
    require_admin(&ctx, &headers)?;
    let reason = body.and_then(|Json(r)| r.reason);
    let db = ctx.db.clone();
    let entry = tokio::task::spawn_blocking(move || db.ban_user_by_handle(&handle, reason.as_deref()))
        .await
        .map_err(|e| DbError::Internal(format!("Task join error: {e}")))??;

    let kick_msg = match entry.reason.as_deref() {
        Some(r) => format!("You have been banned from this server: {r}"),
        None => "You have been banned from this server".to_string(),
    };
    ctx.hub.kick_user(&entry.user_id, &kick_msg);

    Ok(Json(entry))
}

pub async fn unban_user(
    State(ctx): State<AppContext>,
    headers: HeaderMap,
    Path(handle): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    require_admin(&ctx, &headers)?;
    let db = ctx.db.clone();
    let removed = tokio::task::spawn_blocking(move || db.unban_user_by_handle(&handle))
        .await
        .map_err(|e| DbError::Internal(format!("Task join error: {e}")))??;
    if !removed {
        return Err(DbError::NotFound("User is not banned".to_string()).into());
    }
    Ok(Json(serde_json::json!({ "unbanned": true })))
}

pub async fn list_bans(
    State(ctx): State<AppContext>,
    headers: HeaderMap,
) -> Result<Json<AdminBansResponse>, ApiError> {
    require_admin(&ctx, &headers)?;
    let db = ctx.db.clone();
    let (users, ips) = tokio::task::spawn_blocking(move || {
        let users = db.list_banned_users()?;
        let ips = db.list_banned_ips()?;
        Ok::<_, DbError>((users, ips))
    })
    .await
    .map_err(|e| DbError::Internal(format!("Task join error: {e}")))??;

    Ok(Json(AdminBansResponse { users, ips }))
}

pub async fn ban_ip(
    State(ctx): State<AppContext>,
    headers: HeaderMap,
    Json(req): Json<BanIpRequest>,
) -> Result<Json<BannedIpEntry>, ApiError> {
    require_admin(&ctx, &headers)?;
    let ip: IpAddr = req
        .ip
        .trim()
        .parse()
        .map_err(|_| DbError::BadRequest(format!("Invalid IP address '{}'", req.ip)))?;
    let reason = req.reason;
    let db = ctx.db.clone();
    let entry = tokio::task::spawn_blocking(move || db.ban_ip(ip, reason.as_deref()))
        .await
        .map_err(|e| DbError::Internal(format!("Task join error: {e}")))??;

    ctx.manager.set_ip_banned(ip, entry.reason.clone());
    let kick_msg = match entry.reason.as_deref() {
        Some(r) => format!("IP address banned from this server: {r}"),
        None => "IP address banned from this server".to_string(),
    };
    ctx.hub.kick_ip(ip, &kick_msg);

    Ok(Json(entry))
}

pub async fn unban_ip(
    State(ctx): State<AppContext>,
    headers: HeaderMap,
    Path(ip_raw): Path<String>,
) -> Result<Json<serde_json::Value>, ApiError> {
    require_admin(&ctx, &headers)?;
    let ip: IpAddr = ip_raw
        .trim()
        .parse()
        .map_err(|_| DbError::BadRequest(format!("Invalid IP address '{ip_raw}'")))?;

    ctx.manager.remove_ip_ban(ip);
    let db = ctx.db.clone();
    let removed = tokio::task::spawn_blocking(move || db.unban_ip(ip))
        .await
        .map_err(|e| DbError::Internal(format!("Task join error: {e}")))??;
    if !removed {
        return Err(DbError::NotFound("IP address is not banned".to_string()).into());
    }
    Ok(Json(serde_json::json!({ "unbanned": true })))
}

pub async fn update_config(
    State(ctx): State<AppContext>,
    headers: HeaderMap,
    Json(req): Json<AdminConfigUpdateRequest>,
) -> Result<Json<AdminRuntimeConfig>, ApiError> {
    require_admin(&ctx, &headers)?;
    let updated = ctx
        .manager
        .update_config(req)
        .map_err(DbError::BadRequest)?;
    Ok(Json(updated))
}

pub async fn broadcast(
    State(ctx): State<AppContext>,
    headers: HeaderMap,
    Json(req): Json<BroadcastRequest>,
) -> Result<Json<BroadcastResponse>, ApiError> {
    require_admin(&ctx, &headers)?;
    let trimmed = req.message.trim();
    if trimmed.is_empty() {
        return Err(DbError::BadRequest("Broadcast message cannot be empty".to_string()).into());
    }
    if trimmed.chars().count() > 1000 {
        return Err(
            DbError::BadRequest("Broadcast message cannot exceed 1000 characters".to_string())
                .into(),
        );
    }
    let delivered_connections = ctx.hub.broadcast_notice(trimmed);
    Ok(Json(BroadcastResponse {
        delivered_connections,
    }))
}

pub async fn checkpoint_db(
    State(ctx): State<AppContext>,
    headers: HeaderMap,
) -> Result<Json<DbCheckpointResponse>, ApiError> {
    require_admin(&ctx, &headers)?;
    let db = ctx.db.clone();
    let (busy, log_frames, checkpointed_frames) =
        tokio::task::spawn_blocking(move || db.checkpoint_wal())
            .await
            .map_err(|e| DbError::Internal(format!("Task join error: {e}")))??;

    Ok(Json(DbCheckpointResponse {
        busy,
        log_frames,
        checkpointed_frames,
    }))
}
