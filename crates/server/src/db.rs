use std::net::IpAddr;
use std::ops::Deref;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};

use chrono::{DateTime, Duration as ChronoDuration, SecondsFormat, Utc};
use messaging_protocol::{
    normalize_handle, BannedIpEntry, BannedUserEntry, WireAttachment, WireAttachmentKind,
    WireConversation, WireMessage, WireMessageDelivery, WirePresence, WireRgb, WireUser,
    MAX_BIO_LEN, MAX_MESSAGE_LEN, MAX_PROFILE_IMAGE_LEN,
};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use sha2::{Digest, Sha256};
use uuid::Uuid;

#[derive(Debug, Clone)]
pub enum DbError {
    BadRequest(String),
    Unauthorized(String),
    Forbidden(String),
    NotFound(String),
    Conflict(String),
    TooManyRequests(String),
    ServiceUnavailable(String),
    Internal(String),
}

impl std::fmt::Display for DbError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DbError::BadRequest(m)
            | DbError::Unauthorized(m)
            | DbError::Forbidden(m)
            | DbError::NotFound(m)
            | DbError::Conflict(m)
            | DbError::TooManyRequests(m)
            | DbError::ServiceUnavailable(m)
            | DbError::Internal(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for DbError {}

impl From<rusqlite::Error> for DbError {
    fn from(err: rusqlite::Error) -> Self {
        DbError::Internal(format!("Database error: {err}"))
    }
}

const PALETTE: &[(WireRgb, WireRgb)] = &[
    (WireRgb(88, 101, 242), WireRgb(64, 78, 237)),
    (WireRgb(59, 165, 93), WireRgb(35, 118, 69)),
    (WireRgb(235, 69, 158), WireRgb(168, 41, 110)),
    (WireRgb(250, 166, 26), WireRgb(186, 117, 16)),
    (WireRgb(0, 176, 244), WireRgb(16, 110, 158)),
    (WireRgb(237, 66, 69), WireRgb(168, 39, 42)),
    (WireRgb(26, 188, 156), WireRgb(17, 128, 106)),
    (WireRgb(155, 89, 182), WireRgb(108, 52, 131)),
];

pub fn colors_for_handle(handle: &str) -> (WireRgb, WireRgb) {
    let digest = Sha256::digest(handle.as_bytes());
    let idx = (digest[0] as usize) % PALETTE.len();
    PALETTE[idx]
}

fn presence_to_str(p: WirePresence) -> &'static str {
    match p {
        WirePresence::Online => "online",
        WirePresence::Idle => "idle",
        WirePresence::DoNotDisturb => "dnd",
        WirePresence::Offline => "offline",
    }
}

fn str_to_presence(s: &str) -> WirePresence {
    match s {
        "idle" => WirePresence::Idle,
        "dnd" => WirePresence::DoNotDisturb,
        "offline" => WirePresence::Offline,
        _ => WirePresence::Online,
    }
}

fn fmt_ts(ts: DateTime<Utc>) -> String {
    ts.to_rfc3339_opts(SecondsFormat::Nanos, true)
}

fn parse_ts(s: &str) -> Result<DateTime<Utc>, DbError> {
    DateTime::parse_from_rfc3339(s)
        .map(|dt| dt.with_timezone(&Utc))
        .map_err(|e| DbError::Internal(format!("Invalid timestamp in database '{s}': {e}")))
}

fn non_empty_trimmed(opt: Option<&str>) -> Option<String> {
    opt.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
}

fn validate_profile_image_opt(opt: Option<&str>) -> Result<Option<String>, DbError> {
    let Some(trimmed) = opt.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    if !trimmed.starts_with("data:image/") {
        return Err(DbError::BadRequest(
            "Profile image must be a valid data:image/* URI".to_string(),
        ));
    }
    if trimmed.len() > MAX_PROFILE_IMAGE_LEN {
        return Err(DbError::BadRequest(format!(
            "Profile image exceeds maximum encoded size of {} bytes",
            MAX_PROFILE_IMAGE_LEN
        )));
    }
    Ok(Some(trimmed.to_string()))
}

fn ban_message(reason: Option<String>) -> String {
    match reason.map(|r| r.trim().to_string()).filter(|r| !r.is_empty()) {
        Some(r) => format!("Account is banned: {r}"),
        None => "Account is banned from this server".to_string(),
    }
}

#[derive(Debug, Clone)]
pub struct AdminUserRow {
    pub user: WireUser,
    pub registered: bool,
    pub ban_reason: Option<Option<String>>,
}

#[derive(Debug, Clone, Default)]
pub struct ServerDbStats {
    pub total_users: usize,
    pub registered_users: usize,
    pub total_conversations: usize,
    pub total_messages: usize,
    pub banned_users: usize,
    pub banned_ips: usize,
}

const READER_POOL_SIZE: usize = 4;

struct ReaderPool {
    conns: Mutex<Vec<Connection>>,
    avail: Condvar,
}

impl ReaderPool {
    fn open(path: &str, count: usize) -> Result<Self, DbError> {
        let mut conns = Vec::with_capacity(count);
        let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        for _ in 0..count {
            let conn = Connection::open_with_flags(path, flags)?;
            conn.execute_batch(
                "
                PRAGMA query_only = ON;
                PRAGMA busy_timeout = 10000;
                PRAGMA temp_store = MEMORY;
                PRAGMA cache_size = -8000;
                ",
            )?;
            conns.push(conn);
        }
        Ok(Self {
            conns: Mutex::new(conns),
            avail: Condvar::new(),
        })
    }

    fn acquire(&self) -> ReaderGuard<'_> {
        let mut guard = self.conns.lock().expect("reader pool mutex poisoned");
        while guard.is_empty() {
            guard = self.avail.wait(guard).expect("reader pool condvar poisoned");
        }
        let conn = guard.pop().expect("non-empty reader pool");
        ReaderGuard {
            pool: self,
            conn: Some(conn),
        }
    }
}

struct ReaderGuard<'a> {
    pool: &'a ReaderPool,
    conn: Option<Connection>,
}

impl Deref for ReaderGuard<'_> {
    type Target = Connection;

    fn deref(&self) -> &Self::Target {
        self.conn.as_ref().expect("reader guard missing connection")
    }
}

impl Drop for ReaderGuard<'_> {
    fn drop(&mut self) {
        if let Some(conn) = self.conn.take() {
            let mut guard = self.pool.conns.lock().expect("reader pool mutex poisoned");
            guard.push(conn);
            self.pool.avail.notify_one();
        }
    }
}

enum ReadConnGuard<'a> {
    Pooled(ReaderGuard<'a>),
    Writer(MutexGuard<'a, Connection>),
}

impl Deref for ReadConnGuard<'_> {
    type Target = Connection;

    fn deref(&self) -> &Self::Target {
        match self {
            ReadConnGuard::Pooled(g) => g,
            ReadConnGuard::Writer(g) => g,
        }
    }
}

#[derive(Clone)]
pub struct Database {
    conn: Arc<Mutex<Connection>>,
    readers: Option<Arc<ReaderPool>>,
}

impl Database {
    pub fn open(path: &str) -> Result<Self, DbError> {
        let conn = if path == ":memory:" {
            Connection::open_in_memory()?
        } else {
            if let Some(parent) = std::path::Path::new(path).parent() {
                if !parent.as_os_str().is_empty() {
                    std::fs::create_dir_all(parent).map_err(|e| {
                        DbError::Internal(format!(
                            "Failed to create database directory '{}': {e}",
                            parent.display()
                        ))
                    })?;
                }
            }
            Connection::open(path)?
        };
        let mut db = Self {
            conn: Arc::new(Mutex::new(conn)),
            readers: None,
        };
        db.init_schema()?;
        if path != ":memory:" {
            db.readers = Some(Arc::new(ReaderPool::open(path, READER_POOL_SIZE)?));
        }
        Ok(db)
    }

    pub fn open_in_memory() -> Result<Self, DbError> {
        Self::open(":memory:")
    }

    fn read_conn(&self) -> ReadConnGuard<'_> {
        match &self.readers {
            Some(pool) => ReadConnGuard::Pooled(pool.acquire()),
            None => ReadConnGuard::Writer(self.conn.lock().expect("db mutex poisoned")),
        }
    }

    fn init_schema(&self) -> Result<(), DbError> {
        let conn = self.conn.lock().expect("db mutex poisoned");
        conn.execute_batch(
            "
            PRAGMA journal_mode = WAL;
            PRAGMA synchronous = FULL;
            PRAGMA foreign_keys = ON;
            PRAGMA busy_timeout = 10000;
            PRAGMA temp_store = MEMORY;
            PRAGMA cache_size = -16000;

            CREATE TABLE IF NOT EXISTS users (
                id TEXT PRIMARY KEY,
                handle TEXT NOT NULL UNIQUE,
                display_name TEXT NOT NULL,
                password_hash TEXT,
                preferred_presence TEXT NOT NULL DEFAULT 'online',
                status_text TEXT,
                about_me TEXT NOT NULL DEFAULT '',
                member_since TEXT NOT NULL,
                avatar_r INTEGER NOT NULL,
                avatar_g INTEGER NOT NULL,
                avatar_b INTEGER NOT NULL,
                banner_r INTEGER NOT NULL,
                banner_g INTEGER NOT NULL,
                banner_b INTEGER NOT NULL,
                avatar_image TEXT,
                banner_image TEXT,
                created_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS sessions (
                token_hash TEXT PRIMARY KEY,
                user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
                created_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS conversations (
                id TEXT PRIMARY KEY,
                user_a_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
                user_b_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
                created_at TEXT NOT NULL,
                UNIQUE(user_a_id, user_b_id)
            );

            CREATE TABLE IF NOT EXISTS conversation_members (
                conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
                user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
                unread_count INTEGER NOT NULL DEFAULT 0,
                pinned INTEGER NOT NULL DEFAULT 0,
                note TEXT NOT NULL DEFAULT '',
                PRIMARY KEY (conversation_id, user_id)
            );

            CREATE TABLE IF NOT EXISTS messages (
                id TEXT PRIMARY KEY,
                conversation_id TEXT NOT NULL REFERENCES conversations(id) ON DELETE CASCADE,
                sender_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
                client_local_id TEXT,
                content TEXT NOT NULL,
                created_at TEXT NOT NULL,
                edited_at TEXT,
                reply_to TEXT,
                attachments_json TEXT NOT NULL DEFAULT '[]'
            );

            CREATE TABLE IF NOT EXISTS banned_users (
                user_id TEXT PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
                handle TEXT NOT NULL,
                reason TEXT,
                banned_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS banned_ips (
                ip TEXT PRIMARY KEY,
                reason TEXT,
                banned_at TEXT NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_messages_conv_created
                ON messages(conversation_id, created_at);

            CREATE UNIQUE INDEX IF NOT EXISTS idx_messages_local_dedup
                ON messages(conversation_id, sender_id, client_local_id)
                WHERE client_local_id IS NOT NULL;
            ",
        )?;

        let mut stmt = conn.prepare("PRAGMA table_info(messages)")?;
        let mut rows = stmt.query([])?;
        let mut has_attachments_col = false;
        while let Some(row) = rows.next()? {
            let name: String = row.get(1)?;
            if name == "attachments_json" {
                has_attachments_col = true;
                break;
            }
        }
        drop(rows);
        drop(stmt);

        if !has_attachments_col {
            conn.execute(
                "ALTER TABLE messages ADD COLUMN attachments_json TEXT NOT NULL DEFAULT '[]'",
                [],
            )?;
        }

        let mut user_stmt = conn.prepare("PRAGMA table_info(users)")?;
        let mut user_rows = user_stmt.query([])?;
        let mut has_avatar_image = false;
        let mut has_banner_image = false;
        while let Some(row) = user_rows.next()? {
            let name: String = row.get(1)?;
            if name == "avatar_image" {
                has_avatar_image = true;
            } else if name == "banner_image" {
                has_banner_image = true;
            }
        }
        drop(user_rows);
        drop(user_stmt);

        if !has_avatar_image {
            conn.execute("ALTER TABLE users ADD COLUMN avatar_image TEXT", [])?;
        }
        if !has_banner_image {
            conn.execute("ALTER TABLE users ADD COLUMN banner_image TEXT", [])?;
        }

        Ok(())
    }

    fn row_to_user(row: &rusqlite::Row<'_>) -> rusqlite::Result<WireUser> {
        let pres: String = row.get("preferred_presence")?;
        let ar: u8 = row.get("avatar_r")?;
        let ag: u8 = row.get("avatar_g")?;
        let ab: u8 = row.get("avatar_b")?;
        let br: u8 = row.get("banner_r")?;
        let bg: u8 = row.get("banner_g")?;
        let bb: u8 = row.get("banner_b")?;
        Ok(WireUser {
            id: row.get("id")?,
            display_name: row.get("display_name")?,
            handle: row.get("handle")?,
            presence: str_to_presence(&pres),
            status_text: row.get("status_text")?,
            about_me: row.get("about_me")?,
            member_since: row.get("member_since")?,
            avatar_color: WireRgb(ar, ag, ab),
            banner_color: WireRgb(br, bg, bb),
            avatar_image: row.get("avatar_image")?,
            banner_image: row.get("banner_image")?,
        })
    }

    fn row_to_message(row: &rusqlite::Row<'_>) -> Result<WireMessage, DbError> {
        let created_raw: String = row.get("created_at")?;
        let edited_raw: Option<String> = row.get("edited_at")?;
        let attachments_raw: String = row.get("attachments_json")?;
        let created_at = parse_ts(&created_raw)?;
        let edited_at = edited_raw.as_deref().map(parse_ts).transpose()?;
        let attachments: Vec<WireAttachment> = serde_json::from_str(&attachments_raw)
            .map_err(|e| DbError::Internal(format!("Invalid attachments JSON in DB: {e}")))?;
        Ok(WireMessage {
            id: row.get("id")?,
            conversation_id: row.get("conversation_id")?,
            sender_id: row.get("sender_id")?,
            content: row.get("content")?,
            created_at,
            edited_at,
            reply_to: row.get("reply_to")?,
            attachments,
            delivery: WireMessageDelivery::Sent,
        })
    }

    fn fetch_user_by_id_conn(conn: &Connection, user_id: &str) -> Result<Option<WireUser>, DbError> {
        let user = conn
            .query_row(
                "SELECT id, handle, display_name, preferred_presence, status_text, about_me,
                        member_since, avatar_r, avatar_g, avatar_b, banner_r, banner_g, banner_b,
                        avatar_image, banner_image
                 FROM users WHERE id = ?1",
                params![user_id],
                Self::row_to_user,
            )
            .optional()?;
        Ok(user)
    }

    fn fetch_user_by_handle_conn(
        conn: &Connection,
        handle: &str,
    ) -> Result<Option<(WireUser, Option<String>)>, DbError> {
        let row = conn
            .query_row(
                "SELECT id, handle, display_name, password_hash, preferred_presence, status_text,
                        about_me, member_since, avatar_r, avatar_g, avatar_b, banner_r, banner_g, banner_b,
                        avatar_image, banner_image
                 FROM users WHERE handle = ?1",
                params![handle],
                |row| {
                    let user = Self::row_to_user(row)?;
                    let pw_hash: Option<String> = row.get("password_hash")?;
                    Ok((user, pw_hash))
                },
            )
            .optional()?;
        Ok(row)
    }

    fn insert_unclaimed_user_conn(
        conn: &Connection,
        handle: &str,
        display_name: Option<&str>,
        presence: WirePresence,
    ) -> Result<WireUser, DbError> {
        let now = Utc::now();
        let id = Uuid::new_v4().to_string();
        let disp = non_empty_trimmed(display_name).unwrap_or_else(|| handle.to_string());
        let (avatar, banner) = colors_for_handle(handle);
        let member_since = now.format("%b %Y").to_string();
        let created_at = fmt_ts(now);
        let pres_str = presence_to_str(presence);

        conn.execute(
            "INSERT INTO users (
                id, handle, display_name, password_hash, preferred_presence,
                status_text, about_me, member_since,
                avatar_r, avatar_g, avatar_b, banner_r, banner_g, banner_b, created_at
             ) VALUES (?1, ?2, ?3, NULL, ?4, NULL, '', ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                id,
                handle,
                disp,
                pres_str,
                member_since,
                avatar.0,
                avatar.1,
                avatar.2,
                banner.0,
                banner.1,
                banner.2,
                created_at
            ],
        )?;

        Ok(WireUser {
            id,
            display_name: disp,
            handle: handle.to_string(),
            presence,
            status_text: None,
            about_me: String::new(),
            member_since,
            avatar_color: avatar,
            banner_color: banner,
            avatar_image: None,
            banner_image: None,
        })
    }

    pub fn register_user(
        &self,
        raw_handle: &str,
        display_name: Option<&str>,
        password_hash: &str,
    ) -> Result<WireUser, DbError> {
        let handle = normalize_handle(raw_handle).map_err(DbError::BadRequest)?;
        let mut conn = self.conn.lock().expect("db mutex poisoned");
        let tx = conn.transaction()?;

        if let Some((mut existing, existing_pw)) = Self::fetch_user_by_handle_conn(&tx, &handle)? {
            if existing_pw.is_some() {
                return Err(DbError::Conflict(format!(
                    "Handle '@{handle}' is already registered"
                )));
            }
            if let Some(dn) = non_empty_trimmed(display_name) {
                tx.execute(
                    "UPDATE users SET password_hash = ?1, display_name = ?2 WHERE id = ?3",
                    params![password_hash, dn, existing.id],
                )?;
                existing.display_name = dn;
            } else {
                tx.execute(
                    "UPDATE users SET password_hash = ?1 WHERE id = ?2",
                    params![password_hash, existing.id],
                )?;
            }
            tx.commit()?;
            return Ok(existing);
        }

        let now = Utc::now();
        let id = Uuid::new_v4().to_string();
        let disp = non_empty_trimmed(display_name).unwrap_or_else(|| handle.clone());
        let (avatar, banner) = colors_for_handle(&handle);
        let member_since = now.format("%b %Y").to_string();
        let created_at = fmt_ts(now);

        tx.execute(
            "INSERT INTO users (
                id, handle, display_name, password_hash, preferred_presence,
                status_text, about_me, member_since,
                avatar_r, avatar_g, avatar_b, banner_r, banner_g, banner_b, created_at
             ) VALUES (?1, ?2, ?3, ?4, 'online', NULL, '', ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                id,
                handle,
                disp,
                password_hash,
                member_since,
                avatar.0,
                avatar.1,
                avatar.2,
                banner.0,
                banner.1,
                banner.2,
                created_at
            ],
        )?;
        tx.commit()?;

        Ok(WireUser {
            id,
            display_name: disp,
            handle,
            presence: WirePresence::Online,
            status_text: None,
            about_me: String::new(),
            member_since,
            avatar_color: avatar,
            banner_color: banner,
            avatar_image: None,
            banner_image: None,
        })
    }

    fn fetch_ban_reason_conn(
        conn: &Connection,
        user_id: &str,
    ) -> Result<Option<Option<String>>, DbError> {
        let res = conn
            .query_row(
                "SELECT reason FROM banned_users WHERE user_id = ?1",
                params![user_id],
                |row| row.get::<_, Option<String>>(0),
            )
            .optional()?;
        Ok(res)
    }

    pub fn verify_login(
        &self,
        raw_handle: &str,
        password: &str,
        verify_fn: fn(&str, &str) -> bool,
    ) -> Result<WireUser, DbError> {
        let handle = normalize_handle(raw_handle).map_err(DbError::BadRequest)?;
        let (user, pw_hash, ban_reason) = {
            let conn = self.read_conn();
            let row = Self::fetch_user_by_handle_conn(&conn, &handle)?;
            let Some((user, pw_hash)) = row else {
                return Err(DbError::Unauthorized(
                    "Invalid handle or password".to_string(),
                ));
            };
            let ban_reason = Self::fetch_ban_reason_conn(&conn, &user.id)?;
            (user, pw_hash, ban_reason)
        };
        // DB lock/reader guard is released before Argon2 verification.
        if let Some(reason) = ban_reason {
            return Err(DbError::Forbidden(ban_message(reason)));
        }
        let Some(stored_hash) = pw_hash else {
            return Err(DbError::Unauthorized(
                "Account is not password-registered yet; call POST /api/auth/register first"
                    .to_string(),
            ));
        };
        if !verify_fn(password, &stored_hash) {
            return Err(DbError::Unauthorized(
                "Invalid handle or password".to_string(),
            ));
        }
        Ok(user)
    }

    pub fn create_session(&self, user_id: &str, token_hash: &str) -> Result<(), DbError> {
        let conn = self.conn.lock().expect("db mutex poisoned");
        conn.execute(
            "INSERT INTO sessions (token_hash, user_id, created_at) VALUES (?1, ?2, ?3)",
            params![token_hash, user_id, fmt_ts(Utc::now())],
        )?;
        Ok(())
    }

    pub fn find_user_by_session_token(
        &self,
        token_hash: &str,
    ) -> Result<Option<WireUser>, DbError> {
        let conn = self.read_conn();
        Self::find_user_by_session_token_conn(&conn, token_hash)
    }

    fn find_user_by_session_token_conn(
        conn: &Connection,
        token_hash: &str,
    ) -> Result<Option<WireUser>, DbError> {
        let row = conn
            .query_row(
                "SELECT u.id, u.handle, u.display_name, u.preferred_presence, u.status_text,
                        u.about_me, u.member_since, u.avatar_r, u.avatar_g, u.avatar_b,
                        u.banner_r, u.banner_g, u.banner_b, u.avatar_image, u.banner_image,
                        b.user_id AS banned_user_id, b.reason AS ban_reason
                 FROM sessions s
                 JOIN users u ON u.id = s.user_id
                 LEFT JOIN banned_users b ON b.user_id = u.id
                 WHERE s.token_hash = ?1",
                params![token_hash],
                |row| {
                    let user = Self::row_to_user(row)?;
                    let banned_id: Option<String> = row.get("banned_user_id")?;
                    let ban_reason: Option<String> = row.get("ban_reason")?;
                    Ok((user, banned_id.is_some(), ban_reason))
                },
            )
            .optional()?;
        match row {
            None => Ok(None),
            Some((_, true, reason)) => Err(DbError::Forbidden(ban_message(reason))),
            Some((user, false, _)) => Ok(Some(user)),
        }
    }

    pub fn find_user_by_handle(&self, raw_handle: &str) -> Result<Option<WireUser>, DbError> {
        let handle = normalize_handle(raw_handle).map_err(DbError::BadRequest)?;
        let conn = self.read_conn();
        Ok(Self::fetch_user_by_handle_conn(&conn, &handle)?.map(|(u, _)| u))
    }

    pub fn list_users(&self, query: Option<&str>, limit: usize) -> Result<Vec<WireUser>, DbError> {
        let conn = self.read_conn();
        let capped = limit.clamp(1, 200) as i64;
        let q_clean = query.map(str::trim).filter(|s| !s.is_empty());

        let mut stmt = if q_clean.is_some() {
            conn.prepare(
                "SELECT id, handle, display_name, preferred_presence, status_text, about_me,
                        member_since, avatar_r, avatar_g, avatar_b, banner_r, banner_g, banner_b,
                        avatar_image, banner_image
                 FROM users
                 WHERE handle LIKE ?1 OR LOWER(display_name) LIKE ?1
                 ORDER BY handle ASC
                 LIMIT ?2",
            )?
        } else {
            conn.prepare(
                "SELECT id, handle, display_name, preferred_presence, status_text, about_me,
                        member_since, avatar_r, avatar_g, avatar_b, banner_r, banner_g, banner_b,
                        avatar_image, banner_image
                 FROM users
                 ORDER BY handle ASC
                 LIMIT ?1",
            )?
        };

        let mut users = Vec::new();
        if let Some(q) = q_clean {
            let pattern = format!("%{}%", q.to_ascii_lowercase());
            let mut rows = stmt.query(params![pattern, capped])?;
            while let Some(row) = rows.next()? {
                users.push(Self::row_to_user(row)?);
            }
        } else {
            let mut rows = stmt.query(params![capped])?;
            while let Some(row) = rows.next()? {
                users.push(Self::row_to_user(row)?);
            }
        }
        Ok(users)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn authenticate_or_provision_ws_user(
        &self,
        raw_handle: &str,
        display_name: Option<&str>,
        auth_token: Option<&str>,
        presence: WirePresence,
        server_secret: Option<&str>,
        require_auth: bool,
        constant_time_eq: fn(&str, &str) -> bool,
        hash_token: fn(&str) -> String,
    ) -> Result<WireUser, DbError> {
        let tok_opt = auth_token.map(str::trim).filter(|s| !s.is_empty());
        let mut conn = self.conn.lock().expect("db mutex poisoned");
        let tx = conn.transaction()?;

        // 1. Check per-user Bearer session token first.
        if let Some(tok) = tok_opt {
            if let Some(mut session_user) =
                Self::find_user_by_session_token_conn(&tx, &hash_token(tok))?
            {
                let pres_str = presence_to_str(presence);
                tx.execute(
                    "UPDATE users SET preferred_presence = ?1 WHERE id = ?2",
                    params![pres_str, session_user.id],
                )?;
                session_user.presence = presence;
                tx.commit()?;
                return Ok(session_user);
            }
        }

        // 2. Enforce optional shared server secret / strict auth requirement.
        if let Some(secret) = server_secret {
            let authorized = tok_opt.is_some_and(|t| constant_time_eq(t, secret));
            if !authorized {
                return Err(DbError::Unauthorized(
                    "Invalid or missing server auth token".to_string(),
                ));
            }
        } else if require_auth {
            return Err(DbError::Unauthorized(
                "Authentication required: supply a valid token from POST /api/auth/login"
                    .to_string(),
            ));
        }

        // 3. Authenticate or auto-provision by handle (cannot impersonate password-protected users).
        let handle = normalize_handle(raw_handle).map_err(DbError::BadRequest)?;
        let pres_str = presence_to_str(presence);

        let user = if let Some((mut existing, pw_hash)) =
            Self::fetch_user_by_handle_conn(&tx, &handle)?
        {
            if let Some(reason) = Self::fetch_ban_reason_conn(&tx, &existing.id)? {
                return Err(DbError::Forbidden(ban_message(reason)));
            }
            if pw_hash.is_some() {
                return Err(DbError::Unauthorized(format!(
                    "Handle '@{handle}' is password-protected; provide a valid auth token"
                )));
            }
            if let Some(dn) = non_empty_trimmed(display_name) {
                tx.execute(
                    "UPDATE users SET display_name = ?1, preferred_presence = ?2 WHERE id = ?3",
                    params![dn, pres_str, existing.id],
                )?;
                existing.display_name = dn;
            } else {
                tx.execute(
                    "UPDATE users SET preferred_presence = ?1 WHERE id = ?2",
                    params![pres_str, existing.id],
                )?;
            }
            existing.presence = presence;
            existing
        } else {
            Self::insert_unclaimed_user_conn(&tx, &handle, display_name, presence)?
        };

        tx.commit()?;
        Ok(user)
    }

    pub fn set_preferred_presence(
        &self,
        user_id: &str,
        presence: WirePresence,
    ) -> Result<(), DbError> {
        let conn = self.conn.lock().expect("db mutex poisoned");
        conn.execute(
            "UPDATE users SET preferred_presence = ?1 WHERE id = ?2",
            params![presence_to_str(presence), user_id],
        )?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn update_profile(
        &self,
        user_id: &str,
        display_name: Option<&str>,
        status_text: Option<Option<&str>>,
        about_me: Option<&str>,
        avatar_color: Option<WireRgb>,
        banner_color: Option<WireRgb>,
        avatar_image: Option<Option<&str>>,
        banner_image: Option<Option<&str>>,
    ) -> Result<WireUser, DbError> {
        let mut conn = self.conn.lock().expect("db mutex poisoned");
        let tx = conn.transaction()?;

        let mut user = Self::fetch_user_by_id_conn(&tx, user_id)?
            .ok_or_else(|| DbError::NotFound("User not found".to_string()))?;

        if let Some(dn) = non_empty_trimmed(display_name) {
            user.display_name = dn;
        }
        if let Some(st) = status_text {
            user.status_text = st
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string);
        }
        if let Some(about) = about_me {
            let trimmed = about.trim();
            if trimmed.chars().count() > MAX_BIO_LEN {
                return Err(DbError::BadRequest(format!(
                    "Bio exceeds maximum length of {MAX_BIO_LEN} characters"
                )));
            }
            user.about_me = trimmed.to_string();
        }
        if let Some(ac) = avatar_color {
            user.avatar_color = ac;
        }
        if let Some(bc) = banner_color {
            user.banner_color = bc;
        }
        if let Some(img_opt) = avatar_image {
            user.avatar_image = validate_profile_image_opt(img_opt)?;
        }
        if let Some(img_opt) = banner_image {
            user.banner_image = validate_profile_image_opt(img_opt)?;
        }

        tx.execute(
            "UPDATE users
             SET display_name = ?1, status_text = ?2, about_me = ?3,
                 avatar_r = ?4, avatar_g = ?5, avatar_b = ?6,
                 banner_r = ?7, banner_g = ?8, banner_b = ?9,
                 avatar_image = ?10, banner_image = ?11
             WHERE id = ?12",
            params![
                user.display_name,
                user.status_text,
                user.about_me,
                user.avatar_color.0,
                user.avatar_color.1,
                user.avatar_color.2,
                user.banner_color.0,
                user.banner_color.1,
                user.banner_color.2,
                user.avatar_image,
                user.banner_image,
                user.id
            ],
        )?;
        tx.commit()?;
        Ok(user)
    }

    pub fn get_or_create_dm(
        &self,
        requester_id: &str,
        raw_peer_handle: &str,
        peer_display_name: Option<&str>,
        max_history: usize,
    ) -> Result<(WireConversation, String, bool), DbError> {
        let peer_handle = normalize_handle(raw_peer_handle).map_err(DbError::BadRequest)?;
        let mut conn = self.conn.lock().expect("db mutex poisoned");
        let tx = conn.transaction()?;

        let requester = Self::fetch_user_by_id_conn(&tx, requester_id)?
            .ok_or_else(|| DbError::NotFound("Requester not found".to_string()))?;

        if requester.handle == peer_handle {
            return Err(DbError::BadRequest(
                "Cannot start a direct message conversation with yourself".to_string(),
            ));
        }

        let peer = if let Some((existing_peer, _)) =
            Self::fetch_user_by_handle_conn(&tx, &peer_handle)?
        {
            existing_peer
        } else {
            Self::insert_unclaimed_user_conn(
                &tx,
                &peer_handle,
                peer_display_name,
                WirePresence::Offline,
            )?
        };

        let (user_a, user_b) = if requester.id < peer.id {
            (requester.id.as_str(), peer.id.as_str())
        } else {
            (peer.id.as_str(), requester.id.as_str())
        };

        let existing_conv_id: Option<String> = tx
            .query_row(
                "SELECT id FROM conversations WHERE user_a_id = ?1 AND user_b_id = ?2",
                params![user_a, user_b],
                |r| r.get(0),
            )
            .optional()?;

        let (conv_id, newly_created) = match existing_conv_id {
            Some(id) => (id, false),
            None => {
                let id = Uuid::new_v4().to_string();
                tx.execute(
                    "INSERT INTO conversations (id, user_a_id, user_b_id, created_at)
                     VALUES (?1, ?2, ?3, ?4)",
                    params![id, user_a, user_b, fmt_ts(Utc::now())],
                )?;
                (id, true)
            }
        };

        tx.execute(
            "INSERT OR IGNORE INTO conversation_members (conversation_id, user_id, unread_count, pinned, note)
             VALUES (?1, ?2, 0, 0, '')",
            params![conv_id, requester.id],
        )?;
        tx.execute(
            "INSERT OR IGNORE INTO conversation_members (conversation_id, user_id, unread_count, pinned, note)
             VALUES (?1, ?2, 0, 0, '')",
            params![conv_id, peer.id],
        )?;

        tx.commit()?;

        let conv = Self::load_conversation_for_user_conn(&conn, &conv_id, requester_id, max_history)?
            .ok_or_else(|| DbError::Internal("Created conversation missing".to_string()))?;

        Ok((conv, peer.id, newly_created))
    }

    fn load_recent_messages_conn(
        conn: &Connection,
        conversation_id: &str,
        max_history: usize,
    ) -> Result<(Vec<WireMessage>, bool), DbError> {
        let limit = max_history.max(1);
        let mut stmt = conn.prepare(
            "SELECT id, conversation_id, sender_id, content, created_at, edited_at, reply_to, attachments_json
             FROM messages
             WHERE conversation_id = ?1
             ORDER BY created_at DESC, rowid DESC
             LIMIT ?2",
        )?;
        let mut rows = stmt.query(params![conversation_id, (limit + 1) as i64])?;
        let mut messages = Vec::new();
        while let Some(row) = rows.next()? {
            messages.push(Self::row_to_message(row)?);
        }
        let has_more = messages.len() > limit;
        if has_more {
            messages.truncate(limit);
        }
        messages.reverse();
        Ok((messages, has_more))
    }

    fn load_conversation_for_user_conn(
        conn: &Connection,
        conversation_id: &str,
        viewer_id: &str,
        max_history: usize,
    ) -> Result<Option<WireConversation>, DbError> {
        let meta = conn
            .query_row(
                "SELECT c.id,
                        cm.unread_count,
                        cm.pinned,
                        cm.note,
                        p.id AS peer_id,
                        p.handle AS peer_handle,
                        p.display_name AS peer_display_name,
                        p.preferred_presence AS peer_presence,
                        p.status_text AS peer_status_text,
                        p.about_me AS peer_about_me,
                        p.member_since AS peer_member_since,
                        p.avatar_r, p.avatar_g, p.avatar_b,
                        p.banner_r, p.banner_g, p.banner_b,
                        p.avatar_image, p.banner_image
                 FROM conversations c
                 JOIN conversation_members cm
                   ON cm.conversation_id = c.id AND cm.user_id = ?2
                 JOIN users p
                   ON p.id = CASE WHEN c.user_a_id = ?2 THEN c.user_b_id ELSE c.user_a_id END
                 WHERE c.id = ?1 AND (c.user_a_id = ?2 OR c.user_b_id = ?2)",
                params![conversation_id, viewer_id],
                |row| {
                    let pres: String = row.get("peer_presence")?;
                    let peer = WireUser {
                        id: row.get("peer_id")?,
                        display_name: row.get("peer_display_name")?,
                        handle: row.get("peer_handle")?,
                        presence: str_to_presence(&pres),
                        status_text: row.get("peer_status_text")?,
                        about_me: row.get("peer_about_me")?,
                        member_since: row.get("peer_member_since")?,
                        avatar_color: WireRgb(
                            row.get("avatar_r")?,
                            row.get("avatar_g")?,
                            row.get("avatar_b")?,
                        ),
                        banner_color: WireRgb(
                            row.get("banner_r")?,
                            row.get("banner_g")?,
                            row.get("banner_b")?,
                        ),
                        avatar_image: row.get("avatar_image")?,
                        banner_image: row.get("banner_image")?,
                    };
                    let unread_raw: i64 = row.get("unread_count")?;
                    let pinned_raw: i64 = row.get("pinned")?;
                    let note: String = row.get("note")?;
                    Ok((peer, unread_raw.max(0) as u32, pinned_raw != 0, note))
                },
            )
            .optional()?;

        let Some((peer, unread_count, pinned, note)) = meta else {
            return Ok(None);
        };

        let (messages, has_more_history) =
            Self::load_recent_messages_conn(conn, conversation_id, max_history)?;
        Ok(Some(WireConversation {
            id: conversation_id.to_string(),
            peer,
            messages,
            unread_count,
            peer_typing: false,
            pinned,
            note,
            has_more_history,
        }))
    }

    pub fn load_conversation_for_user(
        &self,
        conversation_id: &str,
        viewer_id: &str,
        max_history: usize,
    ) -> Result<Option<WireConversation>, DbError> {
        let conn = self.read_conn();
        Self::load_conversation_for_user_conn(&conn, conversation_id, viewer_id, max_history)
    }

    pub fn load_user_conversations(
        &self,
        viewer_id: &str,
        max_history: usize,
    ) -> Result<Vec<WireConversation>, DbError> {
        let conn = self.read_conn();
        let mut stmt = conn.prepare(
            "SELECT c.id
             FROM conversations c
             WHERE c.user_a_id = ?1 OR c.user_b_id = ?1",
        )?;
        let mut rows = stmt.query(params![viewer_id])?;
        let mut conv_ids = Vec::new();
        while let Some(row) = rows.next()? {
            conv_ids.push(row.get::<_, String>(0)?);
        }
        drop(rows);
        drop(stmt);

        let mut conversations = Vec::with_capacity(conv_ids.len());
        for cid in conv_ids {
            if let Some(conv) =
                Self::load_conversation_for_user_conn(&conn, &cid, viewer_id, max_history)?
            {
                conversations.push(conv);
            }
        }

        conversations.sort_by(|a, b| {
            let a_last = a.messages.last().map(|m| m.created_at);
            let b_last = b.messages.last().map(|m| m.created_at);
            b.pinned
                .cmp(&a.pinned)
                .then_with(|| b_last.cmp(&a_last))
                .then_with(|| a.peer.display_name.cmp(&b.peer.display_name))
        });

        Ok(conversations)
    }

    pub fn list_peer_user_ids(&self, user_id: &str) -> Result<Vec<String>, DbError> {
        let conn = self.read_conn();
        let mut stmt = conn.prepare(
            "SELECT DISTINCT CASE WHEN user_a_id = ?1 THEN user_b_id ELSE user_a_id END AS peer_id
             FROM conversations
             WHERE user_a_id = ?1 OR user_b_id = ?1",
        )?;
        let mut rows = stmt.query(params![user_id])?;
        let mut peers = Vec::new();
        while let Some(row) = rows.next()? {
            peers.push(row.get::<_, String>(0)?);
        }
        Ok(peers)
    }

    pub fn get_conversation_peer_id(
        &self,
        conversation_id: &str,
        requester_id: &str,
    ) -> Result<String, DbError> {
        let conn = self.read_conn();
        let row: Option<(String, String)> = conn
            .query_row(
                "SELECT user_a_id, user_b_id FROM conversations WHERE id = ?1",
                params![conversation_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        match row {
            None => Err(DbError::NotFound("Conversation not found".to_string())),
            Some((a, b)) if a == requester_id => Ok(b),
            Some((a, b)) if b == requester_id => Ok(a),
            Some(_) => Err(DbError::Forbidden(
                "You are not a participant in this conversation".to_string(),
            )),
        }
    }

    pub fn insert_message(
        &self,
        conversation_id: &str,
        sender_id: &str,
        local_id: &str,
        content: &str,
        reply_to: Option<&str>,
        attachments: &[WireAttachment],
    ) -> Result<(WireMessage, String, bool), DbError> {
        let trimmed = content.trim();
        if trimmed.is_empty() && attachments.is_empty() {
            return Err(DbError::BadRequest(
                "Message content cannot be empty".to_string(),
            ));
        }
        if trimmed.chars().count() > MAX_MESSAGE_LEN {
            return Err(DbError::BadRequest(format!(
                "Message exceeds maximum length of {MAX_MESSAGE_LEN} characters"
            )));
        }
        if attachments.len() > 10 {
            return Err(DbError::BadRequest(
                "Message cannot exceed 10 attachments".to_string(),
            ));
        }

        let clean_attachments: Vec<WireAttachment> = attachments
            .iter()
            .map(|a| WireAttachment {
                id: if a.id.trim().is_empty() {
                    Uuid::new_v4().to_string()
                } else {
                    a.id.trim().to_string()
                },
                filename: if a.filename.trim().is_empty() {
                    "attachment".to_string()
                } else {
                    a.filename.trim().to_string()
                },
                kind: a.kind.clone(),
                url: a
                    .url
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string),
            })
            .collect();
        let attachments_json = serde_json::to_string(&clean_attachments)
            .map_err(|e| DbError::Internal(format!("Failed to serialize attachments: {e}")))?;

        let mut conn = self.conn.lock().expect("db mutex poisoned");
        let tx = conn.transaction()?;

        let participants: Option<(String, String)> = tx
            .query_row(
                "SELECT user_a_id, user_b_id FROM conversations WHERE id = ?1",
                params![conversation_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;

        let peer_id = match participants {
            None => return Err(DbError::NotFound("Conversation not found".to_string())),
            Some((a, b)) if a == sender_id => b,
            Some((a, b)) if b == sender_id => a,
            Some(_) => {
                return Err(DbError::Forbidden(
                    "You are not a participant in this conversation".to_string(),
                ))
            }
        };

        let clean_local_id = local_id.trim();
        let local_id_opt = (!clean_local_id.is_empty()).then_some(clean_local_id);

        if let Some(lid) = local_id_opt {
            let existing = tx
                .query_row(
                    "SELECT id, conversation_id, sender_id, content, created_at, edited_at, reply_to, attachments_json
                     FROM messages
                     WHERE conversation_id = ?1 AND sender_id = ?2 AND client_local_id = ?3",
                    params![conversation_id, sender_id, lid],
                    |row| Ok(Self::row_to_message(row)),
                )
                .optional()?;
            if let Some(res) = existing {
                let msg = res?;
                tx.commit()?;
                return Ok((msg, peer_id, true));
            }
        }

        let clean_reply = non_empty_trimmed(reply_to);
        if let Some(ref rid) = clean_reply {
            let exists: Option<i64> = tx
                .query_row(
                    "SELECT 1 FROM messages WHERE id = ?1 AND conversation_id = ?2",
                    params![rid, conversation_id],
                    |r| r.get(0),
                )
                .optional()?;
            if exists.is_none() {
                return Err(DbError::BadRequest(
                    "Referenced reply message does not exist in this conversation".to_string(),
                ));
            }
        }

        let msg_id = Uuid::new_v4().to_string();
        let created_at = Utc::now();
        let created_str = fmt_ts(created_at);

        tx.execute(
            "INSERT INTO messages (id, conversation_id, sender_id, client_local_id, content, created_at, edited_at, reply_to, attachments_json)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL, ?7, ?8)",
            params![
                msg_id,
                conversation_id,
                sender_id,
                local_id_opt,
                trimmed,
                created_str,
                clean_reply,
                attachments_json
            ],
        )?;

        tx.execute(
            "UPDATE conversation_members
             SET unread_count = unread_count + 1
             WHERE conversation_id = ?1 AND user_id = ?2",
            params![conversation_id, peer_id],
        )?;

        tx.commit()?;

        let msg = WireMessage {
            id: msg_id,
            conversation_id: conversation_id.to_string(),
            sender_id: sender_id.to_string(),
            content: trimmed.to_string(),
            created_at,
            edited_at: None,
            reply_to: clean_reply,
            attachments: clean_attachments,
            delivery: WireMessageDelivery::Sent,
        };
        Ok((msg, peer_id, false))
    }

    pub fn edit_message(
        &self,
        conversation_id: &str,
        message_id: &str,
        requester_id: &str,
        new_content: &str,
    ) -> Result<(String, DateTime<Utc>, String), DbError> {
        let trimmed = new_content.trim();
        if trimmed.is_empty() {
            return Err(DbError::BadRequest(
                "Edited message cannot be empty".to_string(),
            ));
        }
        if trimmed.chars().count() > MAX_MESSAGE_LEN {
            return Err(DbError::BadRequest(format!(
                "Message exceeds maximum length of {MAX_MESSAGE_LEN} characters"
            )));
        }

        let mut conn = self.conn.lock().expect("db mutex poisoned");
        let tx = conn.transaction()?;

        let row: Option<(String, String, String)> = tx
            .query_row(
                "SELECT m.sender_id, c.user_a_id, c.user_b_id
                 FROM messages m
                 JOIN conversations c ON c.id = m.conversation_id
                 WHERE m.id = ?1 AND m.conversation_id = ?2",
                params![message_id, conversation_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;

        let Some((sender_id, user_a, user_b)) = row else {
            return Err(DbError::NotFound("Message not found".to_string()));
        };
        if sender_id != requester_id {
            return Err(DbError::Forbidden(
                "You can only edit your own messages".to_string(),
            ));
        }
        let peer_id = if user_a == requester_id {
            user_b
        } else {
            user_a
        };

        let edited_at = Utc::now();
        tx.execute(
            "UPDATE messages SET content = ?1, edited_at = ?2 WHERE id = ?3",
            params![trimmed, fmt_ts(edited_at), message_id],
        )?;
        tx.commit()?;

        Ok((trimmed.to_string(), edited_at, peer_id))
    }

    pub fn delete_message(
        &self,
        conversation_id: &str,
        message_id: &str,
        requester_id: &str,
    ) -> Result<String, DbError> {
        let mut conn = self.conn.lock().expect("db mutex poisoned");
        let tx = conn.transaction()?;

        let row: Option<(String, String, String)> = tx
            .query_row(
                "SELECT m.sender_id, c.user_a_id, c.user_b_id
                 FROM messages m
                 JOIN conversations c ON c.id = m.conversation_id
                 WHERE m.id = ?1 AND m.conversation_id = ?2",
                params![message_id, conversation_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;

        let Some((sender_id, user_a, user_b)) = row else {
            return Err(DbError::NotFound("Message not found".to_string()));
        };
        if sender_id != requester_id {
            return Err(DbError::Forbidden(
                "You can only delete your own messages".to_string(),
            ));
        }
        let peer_id = if user_a == requester_id {
            user_b
        } else {
            user_a
        };

        tx.execute("DELETE FROM messages WHERE id = ?1", params![message_id])?;
        tx.commit()?;

        Ok(peer_id)
    }

    pub fn mark_read(&self, conversation_id: &str, user_id: &str) -> Result<(), DbError> {
        let conn = self.conn.lock().expect("db mutex poisoned");
        let changed = conn.execute(
            "UPDATE conversation_members SET unread_count = 0
             WHERE conversation_id = ?1 AND user_id = ?2",
            params![conversation_id, user_id],
        )?;
        if changed == 0 {
            return Err(DbError::NotFound("Conversation not found".to_string()));
        }
        Ok(())
    }

    pub fn update_conversation_meta(
        &self,
        conversation_id: &str,
        user_id: &str,
        pinned: Option<bool>,
        note: Option<&str>,
    ) -> Result<(), DbError> {
        let mut conn = self.conn.lock().expect("db mutex poisoned");
        let tx = conn.transaction()?;

        let existing: Option<(i64, String)> = tx
            .query_row(
                "SELECT pinned, note FROM conversation_members
                 WHERE conversation_id = ?1 AND user_id = ?2",
                params![conversation_id, user_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;

        let Some((cur_pinned, cur_note)) = existing else {
            return Err(DbError::NotFound("Conversation not found".to_string()));
        };

        let next_pinned = pinned.map(|p| if p { 1 } else { 0 }).unwrap_or(cur_pinned);
        let next_note = note.map(ToString::to_string).unwrap_or(cur_note);

        tx.execute(
            "UPDATE conversation_members SET pinned = ?1, note = ?2
             WHERE conversation_id = ?3 AND user_id = ?4",
            params![next_pinned, next_note, conversation_id, user_id],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn list_messages_paginated(
        &self,
        conversation_id: &str,
        requester_id: &str,
        limit: usize,
        before_message_id: Option<&str>,
    ) -> Result<(Vec<WireMessage>, bool), DbError> {
        let conn = self.read_conn();
        let participants: Option<(String, String)> = conn
            .query_row(
                "SELECT user_a_id, user_b_id FROM conversations WHERE id = ?1",
                params![conversation_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;

        match participants {
            None => return Err(DbError::NotFound("Conversation not found".to_string())),
            Some((a, b)) if a == requester_id || b == requester_id => {}
            Some(_) => {
                return Err(DbError::Forbidden(
                    "You are not a participant in this conversation".to_string(),
                ))
            }
        }

        let capped = limit.clamp(1, 200);
        let fetch_limit = (capped + 1) as i64;
        let mut messages = Vec::new();

        if let Some(before_id) = non_empty_trimmed(before_message_id) {
            let cursor: Option<(String, i64)> = conn
                .query_row(
                    "SELECT created_at, rowid FROM messages
                     WHERE id = ?1 AND conversation_id = ?2",
                    params![before_id, conversation_id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;

            let Some((cursor_ts, cursor_rowid)) = cursor else {
                return Err(DbError::NotFound(
                    "Pagination cursor message not found".to_string(),
                ));
            };

            let mut stmt = conn.prepare(
                "SELECT id, conversation_id, sender_id, content, created_at, edited_at, reply_to, attachments_json
                 FROM messages
                 WHERE conversation_id = ?1
                   AND (created_at < ?2 OR (created_at = ?2 AND rowid < ?3))
                 ORDER BY created_at DESC, rowid DESC
                 LIMIT ?4",
            )?;
            let mut rows = stmt.query(params![
                conversation_id,
                cursor_ts,
                cursor_rowid,
                fetch_limit
            ])?;
            while let Some(row) = rows.next()? {
                messages.push(Self::row_to_message(row)?);
            }
        } else {
            let mut stmt = conn.prepare(
                "SELECT id, conversation_id, sender_id, content, created_at, edited_at, reply_to, attachments_json
                 FROM messages
                 WHERE conversation_id = ?1
                 ORDER BY created_at DESC, rowid DESC
                 LIMIT ?2",
            )?;
            let mut rows = stmt.query(params![conversation_id, fetch_limit])?;
            while let Some(row) = rows.next()? {
                messages.push(Self::row_to_message(row)?);
            }
        }

        let has_more = messages.len() > capped;
        if has_more {
            messages.truncate(capped);
        }
        messages.reverse();
        Ok((messages, has_more))
    }

    pub fn search_messages_for_user(
        &self,
        requester_id: &str,
        conversation_id: Option<&str>,
        query: &str,
        limit: usize,
    ) -> Result<Vec<WireMessage>, DbError> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return Err(DbError::BadRequest(
                "Search query cannot be empty".to_string(),
            ));
        }

        let conn = self.read_conn();
        let pattern = format!("%{}%", trimmed.to_ascii_lowercase());
        let capped = limit.clamp(1, 200) as i64;
        let mut messages = Vec::new();

        if let Some(cid) = non_empty_trimmed(conversation_id) {
            let participants: Option<(String, String)> = conn
                .query_row(
                    "SELECT user_a_id, user_b_id FROM conversations WHERE id = ?1",
                    params![cid],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;

            match participants {
                None => return Err(DbError::NotFound("Conversation not found".to_string())),
                Some((a, b)) if a == requester_id || b == requester_id => {}
                Some(_) => {
                    return Err(DbError::Forbidden(
                        "You are not a participant in this conversation".to_string(),
                    ))
                }
            }

            let mut stmt = conn.prepare(
                "SELECT id, conversation_id, sender_id, content, created_at, edited_at, reply_to, attachments_json
                 FROM messages
                 WHERE conversation_id = ?1
                   AND (LOWER(content) LIKE ?2 OR LOWER(attachments_json) LIKE ?2)
                 ORDER BY created_at DESC, rowid DESC
                 LIMIT ?3",
            )?;
            let mut rows = stmt.query(params![cid, pattern, capped])?;
            while let Some(row) = rows.next()? {
                messages.push(Self::row_to_message(row)?);
            }
        } else {
            let mut stmt = conn.prepare(
                "SELECT m.id, m.conversation_id, m.sender_id, m.content, m.created_at, m.edited_at, m.reply_to, m.attachments_json
                 FROM messages m
                 JOIN conversations c ON c.id = m.conversation_id
                 WHERE (c.user_a_id = ?1 OR c.user_b_id = ?1)
                   AND (LOWER(m.content) LIKE ?2 OR LOWER(m.attachments_json) LIKE ?2)
                 ORDER BY m.created_at DESC, m.rowid DESC
                 LIMIT ?3",
            )?;
            let mut rows = stmt.query(params![requester_id, pattern, capped])?;
            while let Some(row) = rows.next()? {
                messages.push(Self::row_to_message(row)?);
            }
        }

        Ok(messages)
    }

    /// Seeds initial demo users, 1:1 DMs, links, images, and file attachments when the database is empty.
    pub fn seed_demo_data_if_empty(&self) -> Result<bool, DbError> {
        let mut conn = self.conn.lock().expect("db mutex poisoned");
        let existing_users: i64 =
            conn.query_row("SELECT COUNT(*) FROM users", [], |r| r.get(0))?;
        if existing_users > 0 {
            return Ok(false);
        }

        let now = Utc::now();
        let tx = conn.transaction()?;

        struct SeedUser<'a> {
            id: &'a str,
            handle: &'a str,
            display_name: &'a str,
            presence: &'a str,
            status_text: Option<&'a str>,
            about_me: &'a str,
            member_since: &'a str,
            avatar: (u8, u8, u8),
            banner: (u8, u8, u8),
        }

        let users = [
            SeedUser {
                id: "user_me",
                handle: "you",
                display_name: "You",
                presence: "online",
                status_text: Some("Testing Relay in Rust"),
                about_me: "Exploring real-time 1:1 DMs, replies, and search over WebSockets.",
                member_since: "Dec 2026",
                avatar: (88, 101, 242),
                banner: (64, 78, 237),
            },
            SeedUser {
                id: "user_maya",
                handle: "mayalin",
                display_name: "Maya Lin",
                presence: "online",
                status_text: Some("Waiting for server deploy"),
                about_me: "Systems engineer. Rust enthusiast and late-night coffee drinker.",
                member_since: "Mar 2025",
                avatar: (59, 165, 93),
                banner: (35, 118, 69),
            },
            SeedUser {
                id: "user_devon",
                handle: "devonp",
                display_name: "Devon Park",
                presence: "idle",
                status_text: Some("Reviewing protocol framing"),
                about_me: "Backend & networking nerd. Keeps packets tidy.",
                member_since: "Jul 2024",
                avatar: (235, 69, 158),
                banner: (168, 41, 110),
            },
            SeedUser {
                id: "user_sora",
                handle: "sora_t",
                display_name: "Sora Takahashi",
                presence: "dnd",
                status_text: Some("Deep work — ping if urgent"),
                about_me: "Interface designer obsessed with crisp dark mode contrast.",
                member_since: "Jan 2025",
                avatar: (250, 166, 26),
                banner: (186, 117, 16),
            },
            SeedUser {
                id: "user_alex",
                handle: "arivera",
                display_name: "Alex Rivera",
                presence: "offline",
                status_text: None,
                about_me: "Rustacean & retro synth collector.",
                member_since: "Nov 2023",
                avatar: (0, 176, 244),
                banner: (16, 110, 158),
            },
        ];

        for u in users {
            tx.execute(
                "INSERT INTO users (
                    id, handle, display_name, password_hash, preferred_presence,
                    status_text, about_me, member_since,
                    avatar_r, avatar_g, avatar_b, banner_r, banner_g, banner_b, created_at
                 ) VALUES (?1, ?2, ?3, NULL, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
                params![
                    u.id,
                    u.handle,
                    u.display_name,
                    u.presence,
                    u.status_text,
                    u.about_me,
                    u.member_since,
                    u.avatar.0,
                    u.avatar.1,
                    u.avatar.2,
                    u.banner.0,
                    u.banner.1,
                    u.banner.2,
                    fmt_ts(now - ChronoDuration::days(3))
                ],
            )?;
        }

        let convs = [
            ("dm_maya", "user_me", "user_maya", 0_i64, 1_i64, "Ping once WebSocket auth is live."),
            ("dm_devon", "user_devon", "user_me", 1_i64, 0_i64, ""),
            ("dm_sora", "user_me", "user_sora", 0_i64, 0_i64, ""),
            ("dm_alex", "user_alex", "user_me", 0_i64, 0_i64, ""),
        ];

        for (cid, user_a, user_b, unread_for_me, pinned_for_me, note_for_me) in convs {
            let (ua, ub) = if user_a < user_b {
                (user_a, user_b)
            } else {
                (user_b, user_a)
            };
            let peer = if user_a == "user_me" { user_b } else { user_a };
            tx.execute(
                "INSERT INTO conversations (id, user_a_id, user_b_id, created_at)
                 VALUES (?1, ?2, ?3, ?4)",
                params![cid, ua, ub, fmt_ts(now - ChronoDuration::days(3))],
            )?;
            tx.execute(
                "INSERT INTO conversation_members (conversation_id, user_id, unread_count, pinned, note)
                 VALUES (?1, 'user_me', ?2, ?3, ?4)",
                params![cid, unread_for_me, pinned_for_me, note_for_me],
            )?;
            tx.execute(
                "INSERT INTO conversation_members (conversation_id, user_id, unread_count, pinned, note)
                 VALUES (?1, ?2, 0, 0, '')",
                params![cid, peer],
            )?;
        }

        let msg_102_atts = serde_json::to_string(&vec![WireAttachment {
            id: "att_ui_mockup".to_string(),
            filename: "ui_layout_preview.png".to_string(),
            kind: WireAttachmentKind::Image {
                width: 1280,
                height: 800,
                accent_color: WireRgb(88, 101, 242),
            },
            url: None,
        }])
        .map_err(|e| DbError::Internal(e.to_string()))?;

        let msg_104_atts = serde_json::to_string(&vec![
            WireAttachment {
                id: "att_palette".to_string(),
                filename: "discord_dark_palette.png".to_string(),
                kind: WireAttachmentKind::Image {
                    width: 960,
                    height: 540,
                    accent_color: WireRgb(35, 165, 90),
                },
                url: None,
            },
            WireAttachment {
                id: "att_schema".to_string(),
                filename: "ws_protocol_spec.json".to_string(),
                kind: WireAttachmentKind::File { size_bytes: 18_432 },
                url: None,
            },
        ])
        .map_err(|e| DbError::Internal(e.to_string()))?;

        let msg_201_atts = serde_json::to_string(&vec![WireAttachment {
            id: "att_bench".to_string(),
            filename: "latency_trace.log".to_string(),
            kind: WireAttachmentKind::File {
                size_bytes: 245_760,
            },
            url: None,
        }])
        .map_err(|e| DbError::Internal(e.to_string()))?;

        let msg_301_atts = serde_json::to_string(&vec![WireAttachment {
            id: "att_spacing".to_string(),
            filename: "sidebar_spacing_guide.png".to_string(),
            kind: WireAttachmentKind::Image {
                width: 1024,
                height: 640,
                accent_color: WireRgb(235, 69, 158),
            },
            url: None,
        }])
        .map_err(|e| DbError::Internal(e.to_string()))?;

        let msgs = [
            (
                "msg_101",
                "dm_maya",
                "user_maya",
                "Hey! How is the new Rust messaging client coming along?",
                now - ChronoDuration::hours(26),
                None,
                "[]",
            ),
            (
                "msg_102",
                "dm_maya",
                "user_me",
                "Getting the 1:1 Discord-style UI wired up and connected to the new Rust WebSocket backend!",
                now - ChronoDuration::minutes(48),
                Some("msg_101"),
                msg_102_atts.as_str(),
            ),
            (
                "msg_103",
                "dm_maya",
                "user_maya",
                "Nice! That dark palette feels super clean already. Here is the client framework reference: https://docs.rs/eframe/latest/eframe/",
                now - ChronoDuration::minutes(46),
                None,
                "[]",
            ),
            (
                "msg_104",
                "dm_maya",
                "user_maya",
                "Also attached the packet schema and palette preview — try Search (Ctrl+K) to filter Messages, Images, Links, or Files, or click Split View to chat live as two users!",
                now - ChronoDuration::minutes(45),
                None,
                msg_104_atts.as_str(),
            ),
            (
                "msg_201",
                "dm_devon",
                "user_devon",
                "Let me know when the Axum + SQLite server is running — benchmark notes & repo: https://github.com/LukTheDummy/messaging-client",
                now - ChronoDuration::minutes(14),
                None,
                msg_201_atts.as_str(),
            ),
            (
                "msg_301",
                "dm_sora",
                "user_sora",
                "Love the #1E1F22 rail + #2B2D31 sidebar + #313338 chat contrast. Here's a spacing reference!",
                now - ChronoDuration::hours(4),
                None,
                msg_301_atts.as_str(),
            ),
            (
                "msg_401",
                "dm_alex",
                "user_me",
                "Catch up tomorrow once the server is up?",
                now - ChronoDuration::days(2),
                None,
                "[]",
            ),
            (
                "msg_402",
                "dm_alex",
                "user_alex",
                "Sounds good, ping me anytime!",
                now - ChronoDuration::days(2) + ChronoDuration::minutes(3),
                None,
                "[]",
            ),
        ];

        for (id, cid, sender, content, ts, reply_to, atts) in msgs {
            tx.execute(
                "INSERT INTO messages (id, conversation_id, sender_id, client_local_id, content, created_at, edited_at, reply_to, attachments_json)
                 VALUES (?1, ?2, ?3, NULL, ?4, ?5, NULL, ?6, ?7)",
                params![id, cid, sender, content, fmt_ts(ts), reply_to, atts],
            )?;
        }

        tx.commit()?;
        Ok(true)
    }

    pub fn is_user_banned(&self, user_id: &str) -> Result<Option<Option<String>>, DbError> {
        let conn = self.read_conn();
        Self::fetch_ban_reason_conn(&conn, user_id)
    }

    pub fn ban_user_by_handle(
        &self,
        raw_handle: &str,
        reason: Option<&str>,
    ) -> Result<BannedUserEntry, DbError> {
        let handle = normalize_handle(raw_handle).map_err(DbError::BadRequest)?;
        let clean_reason = non_empty_trimmed(reason);
        let now = Utc::now();
        let now_str = fmt_ts(now);

        let mut conn = self.conn.lock().expect("db mutex poisoned");
        let tx = conn.transaction()?;

        let Some((user, _)) = Self::fetch_user_by_handle_conn(&tx, &handle)? else {
            return Err(DbError::NotFound(format!("User '@{handle}' not found")));
        };

        tx.execute(
            "INSERT INTO banned_users (user_id, handle, reason, banned_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(user_id) DO UPDATE SET
                 handle = excluded.handle,
                 reason = excluded.reason,
                 banned_at = excluded.banned_at",
            params![user.id, user.handle, clean_reason, now_str],
        )?;
        tx.execute("DELETE FROM sessions WHERE user_id = ?1", params![user.id])?;
        tx.commit()?;

        Ok(BannedUserEntry {
            user_id: user.id,
            handle: user.handle,
            reason: clean_reason,
            banned_at: now,
        })
    }

    pub fn unban_user_by_handle(&self, raw_handle: &str) -> Result<bool, DbError> {
        let handle = normalize_handle(raw_handle).map_err(DbError::BadRequest)?;
        let conn = self.conn.lock().expect("db mutex poisoned");
        let deleted = conn.execute(
            "DELETE FROM banned_users WHERE handle = ?1",
            params![handle],
        )?;
        Ok(deleted > 0)
    }

    pub fn list_banned_users(&self) -> Result<Vec<BannedUserEntry>, DbError> {
        let conn = self.read_conn();
        let mut stmt = conn.prepare(
            "SELECT user_id, handle, reason, banned_at
             FROM banned_users
             ORDER BY banned_at DESC",
        )?;
        let mut rows = stmt.query([])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            let ts_raw: String = row.get("banned_at")?;
            out.push(BannedUserEntry {
                user_id: row.get("user_id")?,
                handle: row.get("handle")?,
                reason: row.get("reason")?,
                banned_at: parse_ts(&ts_raw)?,
            });
        }
        Ok(out)
    }

    pub fn ban_ip(&self, ip: IpAddr, reason: Option<&str>) -> Result<BannedIpEntry, DbError> {
        let ip_str = ip.to_string();
        let clean_reason = non_empty_trimmed(reason);
        let now = Utc::now();
        let now_str = fmt_ts(now);

        let conn = self.conn.lock().expect("db mutex poisoned");
        conn.execute(
            "INSERT INTO banned_ips (ip, reason, banned_at)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(ip) DO UPDATE SET
                 reason = excluded.reason,
                 banned_at = excluded.banned_at",
            params![ip_str, clean_reason, now_str],
        )?;

        Ok(BannedIpEntry {
            ip: ip_str,
            reason: clean_reason,
            banned_at: now,
        })
    }

    pub fn unban_ip(&self, ip: IpAddr) -> Result<bool, DbError> {
        let ip_str = ip.to_string();
        let conn = self.conn.lock().expect("db mutex poisoned");
        let deleted = conn.execute("DELETE FROM banned_ips WHERE ip = ?1", params![ip_str])?;
        Ok(deleted > 0)
    }

    pub fn list_banned_ips(&self) -> Result<Vec<BannedIpEntry>, DbError> {
        let conn = self.read_conn();
        let mut stmt = conn.prepare(
            "SELECT ip, reason, banned_at
             FROM banned_ips
             ORDER BY banned_at DESC",
        )?;
        let mut rows = stmt.query([])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            let ts_raw: String = row.get("banned_at")?;
            out.push(BannedIpEntry {
                ip: row.get("ip")?,
                reason: row.get("reason")?,
                banned_at: parse_ts(&ts_raw)?,
            });
        }
        Ok(out)
    }

    pub fn server_db_stats(&self) -> Result<ServerDbStats, DbError> {
        let conn = self.read_conn();
        let total_users: i64 = conn.query_row("SELECT COUNT(*) FROM users", [], |r| r.get(0))?;
        let registered_users: i64 = conn.query_row(
            "SELECT COUNT(*) FROM users WHERE password_hash IS NOT NULL",
            [],
            |r| r.get(0),
        )?;
        let total_conversations: i64 =
            conn.query_row("SELECT COUNT(*) FROM conversations", [], |r| r.get(0))?;
        let total_messages: i64 =
            conn.query_row("SELECT COUNT(*) FROM messages", [], |r| r.get(0))?;
        let banned_users: i64 =
            conn.query_row("SELECT COUNT(*) FROM banned_users", [], |r| r.get(0))?;
        let banned_ips: i64 =
            conn.query_row("SELECT COUNT(*) FROM banned_ips", [], |r| r.get(0))?;

        Ok(ServerDbStats {
            total_users: total_users.max(0) as usize,
            registered_users: registered_users.max(0) as usize,
            total_conversations: total_conversations.max(0) as usize,
            total_messages: total_messages.max(0) as usize,
            banned_users: banned_users.max(0) as usize,
            banned_ips: banned_ips.max(0) as usize,
        })
    }

    /// Lists users with registration status and optional ban info.
    pub fn list_admin_users(&self, limit: usize) -> Result<Vec<AdminUserRow>, DbError> {
        let conn = self.read_conn();
        let capped = limit.clamp(1, 500) as i64;
        let mut stmt = conn.prepare(
            "SELECT u.id, u.handle, u.display_name, u.preferred_presence, u.status_text, u.about_me,
                    u.member_since, u.avatar_r, u.avatar_g, u.avatar_b, u.banner_r, u.banner_g, u.banner_b,
                    u.avatar_image, u.banner_image,
                    (u.password_hash IS NOT NULL) AS is_registered,
                    b.user_id AS banned_user_id,
                    b.reason AS ban_reason
             FROM users u
             LEFT JOIN banned_users b ON b.user_id = u.id
             ORDER BY u.handle ASC
             LIMIT ?1",
        )?;
        let mut rows = stmt.query(params![capped])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            let user = Self::row_to_user(row)?;
            let registered: i64 = row.get("is_registered")?;
            let banned_id: Option<String> = row.get("banned_user_id")?;
            let ban_reason_col: Option<String> = row.get("ban_reason")?;
            let ban_reason = banned_id.map(|_| ban_reason_col);
            out.push(AdminUserRow {
                user,
                registered: registered != 0,
                ban_reason,
            });
        }
        Ok(out)
    }

    pub fn checkpoint_wal(&self) -> Result<(i64, i64, i64), DbError> {
        let conn = self.conn.lock().expect("db mutex poisoned");
        let res = conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })?;
        Ok(res)
    }

    pub fn checkpoint_wal_passive(&self) -> Result<(i64, i64, i64), DbError> {
        let conn = self.conn.lock().expect("db mutex poisoned");
        let res = conn.query_row("PRAGMA wal_checkpoint(PASSIVE)", [], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })?;
        Ok(res)
    }
}

