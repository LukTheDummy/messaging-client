use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use messaging_protocol::{AdminConfigUpdateRequest, AdminRuntimeConfig, BannedIpEntry};
use tokio::sync::watch;

use crate::config::{detect_lan_ipv4, ServerSettings};

#[derive(Debug, Clone)]
pub enum RejectError {
    Banned(String),
    Maintenance(String),
    ShuttingDown(String),
    RateLimited(String),
    CapacityReached(String),
}

impl RejectError {
    pub fn message(&self) -> &str {
        match self {
            RejectError::Banned(m)
            | RejectError::Maintenance(m)
            | RejectError::ShuttingDown(m)
            | RejectError::RateLimited(m)
            | RejectError::CapacityReached(m) => m,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct AdmissionSnapshot {
    pub active_connections: usize,
    pub pending_connections: usize,
    pub peak_connections: usize,
    pub total_accepted: u64,
    pub total_rejected: u64,
}

#[derive(Default)]
struct AdmissionState {
    active_connections: usize,
    pending_connections: usize,
    peak_connections: usize,
    per_ip: HashMap<IpAddr, usize>,
    per_user: HashMap<String, usize>,
}

struct IpWindowLimiter {
    window: Duration,
    entries: Mutex<HashMap<IpAddr, (Instant, usize)>>,
}

impl IpWindowLimiter {
    fn new(window: Duration) -> Self {
        Self {
            window,
            entries: Mutex::new(HashMap::new()),
        }
    }

    fn check(&self, ip: IpAddr, max_requests: usize) -> bool {
        let now = Instant::now();
        let mut map = self.entries.lock().expect("rate limiter mutex poisoned");
        if map.len() > 1024 {
            map.retain(|_, (started, _)| now.duration_since(*started) < self.window);
        }
        let entry = map.entry(ip).or_insert((now, 0));
        if now.duration_since(entry.0) >= self.window {
            *entry = (now, 1);
            true
        } else if entry.1 < max_requests.max(1) {
            entry.1 += 1;
            true
        } else {
            false
        }
    }
}

/// Lightweight per-connection fixed-window rate limiter owned by a single WebSocket task.
pub struct ConnRateLimiter {
    window: Duration,
    max_requests: usize,
    window_start: Instant,
    count: usize,
}

impl ConnRateLimiter {
    pub fn new(window: Duration, max_requests: usize) -> Self {
        Self {
            window,
            max_requests: max_requests.max(1),
            window_start: Instant::now(),
            count: 0,
        }
    }

    pub fn check(&mut self) -> bool {
        let now = Instant::now();
        if now.duration_since(self.window_start) >= self.window {
            self.window_start = now;
            self.count = 1;
            true
        } else if self.count < self.max_requests {
            self.count += 1;
            true
        } else {
            false
        }
    }
}

/// RAII connection slot permit ensuring global, per-IP, and per-user counts never leak.
pub struct ConnectionPermit {
    manager: Arc<ServerManager>,
    ip: IpAddr,
    user_id: Option<String>,
}

impl ConnectionPermit {
    pub fn ip(&self) -> IpAddr {
        self.ip
    }

    pub fn promote_to_user(&mut self, user_id: &str) -> Result<(), String> {
        if self.user_id.as_deref() == Some(user_id) {
            return Ok(());
        }
        let max_per_user = self
            .manager
            .runtime_config
            .read()
            .expect("runtime config lock poisoned")
            .max_connections_per_user;

        let mut admission = self
            .manager
            .admission
            .lock()
            .expect("admission mutex poisoned");
        let cur = admission.per_user.get(user_id).copied().unwrap_or(0);
        if cur >= max_per_user {
            self.manager.total_rejected.fetch_add(1, Ordering::Relaxed);
            return Err(format!(
                "Maximum concurrent connections per user reached ({max_per_user})"
            ));
        }

        if let Some(prev_uid) = self.user_id.take() {
            decrement_count(&mut admission.per_user, &prev_uid);
        } else {
            admission.pending_connections = admission.pending_connections.saturating_sub(1);
        }
        *admission.per_user.entry(user_id.to_string()).or_insert(0) += 1;
        self.user_id = Some(user_id.to_string());
        Ok(())
    }
}

impl Drop for ConnectionPermit {
    fn drop(&mut self) {
        let mut admission = self
            .manager
            .admission
            .lock()
            .expect("admission mutex poisoned");
        admission.active_connections = admission.active_connections.saturating_sub(1);
        decrement_count(&mut admission.per_ip, &self.ip);
        if let Some(uid) = self.user_id.take() {
            decrement_count(&mut admission.per_user, &uid);
        } else {
            admission.pending_connections = admission.pending_connections.saturating_sub(1);
        }
    }
}

fn decrement_count<K: Eq + std::hash::Hash>(map: &mut HashMap<K, usize>, key: &K) {
    if let Some(count) = map.get_mut(key) {
        if *count <= 1 {
            map.remove(key);
        } else {
            *count -= 1;
        }
    }
}

/// Central server coordinator for connection admission, IP bans, rate limits, live config, and shutdown.
pub struct ServerManager {
    started_at: DateTime<Utc>,
    started_instant: Instant,
    lan_ip: Option<String>,
    runtime_config: RwLock<AdminRuntimeConfig>,
    banned_ips: RwLock<HashMap<IpAddr, Option<String>>>,
    admission: Mutex<AdmissionState>,
    auth_limiter: IpWindowLimiter,
    ws_upgrade_limiter: IpWindowLimiter,
    auth_rate_limit_per_min: usize,
    total_accepted: AtomicU64,
    total_rejected: AtomicU64,
    shutdown_tx: watch::Sender<bool>,
}

impl ServerManager {
    pub fn new(settings: &ServerSettings, initial_banned_ips: Vec<BannedIpEntry>) -> Arc<Self> {
        let mut ban_map = HashMap::new();
        for entry in initial_banned_ips {
            if let Ok(ip) = entry.ip.parse::<IpAddr>() {
                ban_map.insert(ip, entry.reason);
            }
        }

        let runtime_config = AdminRuntimeConfig {
            server_name: settings.server_name.clone(),
            public_url: settings.public_url.clone(),
            max_connections: settings.max_connections,
            max_connections_per_ip: settings.max_connections_per_ip,
            max_connections_per_user: settings.max_connections_per_user,
            registration_open: settings.registration_open,
            maintenance_mode: false,
            maintenance_reason: None,
        };

        let (shutdown_tx, _) = watch::channel(false);

        Arc::new(Self {
            started_at: Utc::now(),
            started_instant: Instant::now(),
            lan_ip: detect_lan_ipv4().map(|ip| ip.to_string()),
            runtime_config: RwLock::new(runtime_config),
            banned_ips: RwLock::new(ban_map),
            admission: Mutex::new(AdmissionState::default()),
            auth_limiter: IpWindowLimiter::new(Duration::from_secs(60)),
            ws_upgrade_limiter: IpWindowLimiter::new(Duration::from_secs(60)),
            auth_rate_limit_per_min: settings.auth_rate_limit_per_min.max(1),
            total_accepted: AtomicU64::new(0),
            total_rejected: AtomicU64::new(0),
            shutdown_tx,
        })
    }

    pub fn started_at(&self) -> DateTime<Utc> {
        self.started_at
    }

    pub fn uptime_secs(&self) -> u64 {
        self.started_instant.elapsed().as_secs()
    }

    pub fn lan_ip(&self) -> Option<String> {
        self.lan_ip.clone()
    }

    pub fn runtime_config(&self) -> AdminRuntimeConfig {
        self.runtime_config
            .read()
            .expect("runtime config lock poisoned")
            .clone()
    }

    pub fn update_config(
        &self,
        req: AdminConfigUpdateRequest,
    ) -> Result<AdminRuntimeConfig, String> {
        let mut cfg = self
            .runtime_config
            .write()
            .expect("runtime config lock poisoned");

        if let Some(name) = req.server_name {
            let trimmed = name.trim();
            if trimmed.is_empty() {
                return Err("server_name cannot be empty".to_string());
            }
            cfg.server_name = trimmed.to_string();
        }
        if let Some(public_url_opt) = req.public_url {
            cfg.public_url = public_url_opt
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
        }
        if let Some(max_conn) = req.max_connections {
            if max_conn == 0 {
                return Err("max_connections must be at least 1".to_string());
            }
            cfg.max_connections = max_conn;
        }
        if let Some(max_ip) = req.max_connections_per_ip {
            if max_ip == 0 {
                return Err("max_connections_per_ip must be at least 1".to_string());
            }
            cfg.max_connections_per_ip = max_ip;
        }
        if let Some(max_user) = req.max_connections_per_user {
            if max_user == 0 {
                return Err("max_connections_per_user must be at least 1".to_string());
            }
            cfg.max_connections_per_user = max_user;
        }
        if let Some(reg_open) = req.registration_open {
            cfg.registration_open = reg_open;
        }
        if let Some(maint) = req.maintenance_mode {
            cfg.maintenance_mode = maint;
        }
        if let Some(reason_opt) = req.maintenance_reason {
            cfg.maintenance_reason = reason_opt
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
        }

        Ok(cfg.clone())
    }

    pub fn is_ip_banned(&self, ip: IpAddr) -> Option<String> {
        let bans = self.banned_ips.read().expect("banned IPs lock poisoned");
        bans.get(&ip).map(|reason| match reason {
            Some(r) if !r.trim().is_empty() => format!("IP address is banned: {r}"),
            _ => "IP address is banned from this server".to_string(),
        })
    }

    pub fn set_ip_banned(&self, ip: IpAddr, reason: Option<String>) {
        let mut bans = self.banned_ips.write().expect("banned IPs lock poisoned");
        bans.insert(ip, reason);
    }

    pub fn remove_ip_ban(&self, ip: IpAddr) {
        let mut bans = self.banned_ips.write().expect("banned IPs lock poisoned");
        bans.remove(&ip);
    }

    pub fn check_auth_rate_limit(&self, ip: IpAddr) -> bool {
        self.auth_limiter.check(ip, self.auth_rate_limit_per_min)
    }

    pub fn is_accepting_connections(&self) -> bool {
        if self.is_shutting_down() {
            return false;
        }
        let cfg = self
            .runtime_config
            .read()
            .expect("runtime config lock poisoned");
        if cfg.maintenance_mode {
            return false;
        }
        let admission = self.admission.lock().expect("admission mutex poisoned");
        admission.active_connections < cfg.max_connections
    }

    pub fn try_acquire_connection(
        self: &Arc<Self>,
        ip: IpAddr,
    ) -> Result<ConnectionPermit, RejectError> {
        if self.is_shutting_down() {
            self.total_rejected.fetch_add(1, Ordering::Relaxed);
            return Err(RejectError::ShuttingDown(
                "Server is shutting down".to_string(),
            ));
        }

        let cfg = self.runtime_config();
        if cfg.maintenance_mode {
            self.total_rejected.fetch_add(1, Ordering::Relaxed);
            let msg = match cfg.maintenance_reason {
                Some(r) => format!("Server is in maintenance mode: {r}"),
                None => "Server is currently in maintenance mode".to_string(),
            };
            return Err(RejectError::Maintenance(msg));
        }

        if let Some(ban_msg) = self.is_ip_banned(ip) {
            self.total_rejected.fetch_add(1, Ordering::Relaxed);
            return Err(RejectError::Banned(ban_msg));
        }

        let ws_upgrade_cap = cfg.max_connections_per_ip.saturating_mul(10).max(120);
        if !self.ws_upgrade_limiter.check(ip, ws_upgrade_cap) {
            self.total_rejected.fetch_add(1, Ordering::Relaxed);
            return Err(RejectError::RateLimited(
                "Too many WebSocket connection attempts from your IP; please wait".to_string(),
            ));
        }

        let mut admission = self.admission.lock().expect("admission mutex poisoned");
        if admission.active_connections >= cfg.max_connections {
            self.total_rejected.fetch_add(1, Ordering::Relaxed);
            return Err(RejectError::CapacityReached(format!(
                "Server connection capacity reached ({} max connections)",
                cfg.max_connections
            )));
        }
        let ip_count = admission.per_ip.get(&ip).copied().unwrap_or(0);
        if ip_count >= cfg.max_connections_per_ip {
            self.total_rejected.fetch_add(1, Ordering::Relaxed);
            return Err(RejectError::CapacityReached(format!(
                "Too many concurrent connections from your IP ({} max)",
                cfg.max_connections_per_ip
            )));
        }

        admission.active_connections += 1;
        admission.pending_connections += 1;
        if admission.active_connections > admission.peak_connections {
            admission.peak_connections = admission.active_connections;
        }
        *admission.per_ip.entry(ip).or_insert(0) += 1;
        self.total_accepted.fetch_add(1, Ordering::Relaxed);

        Ok(ConnectionPermit {
            manager: Arc::clone(self),
            ip,
            user_id: None,
        })
    }

    pub fn admission_snapshot(&self) -> AdmissionSnapshot {
        let admission = self.admission.lock().expect("admission mutex poisoned");
        AdmissionSnapshot {
            active_connections: admission.active_connections,
            pending_connections: admission.pending_connections,
            peak_connections: admission.peak_connections,
            total_accepted: self.total_accepted.load(Ordering::Relaxed),
            total_rejected: self.total_rejected.load(Ordering::Relaxed),
        }
    }

    pub fn subscribe_shutdown(&self) -> watch::Receiver<bool> {
        self.shutdown_tx.subscribe()
    }

    pub fn trigger_shutdown(&self) {
        let _ = self.shutdown_tx.send(true);
    }

    pub fn is_shutting_down(&self) -> bool {
        *self.shutdown_tx.borrow()
    }
}
