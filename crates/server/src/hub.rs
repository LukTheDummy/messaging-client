use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::atomic::{AtomicI64, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use chrono::{DateTime, Utc};
use messaging_protocol::{AdminConnectionInfo, ServerFrame, WirePresence};
use tokio::sync::{mpsc, watch};
use uuid::Uuid;

struct ConnectionEntry {
    conn_id: Uuid,
    user_id: String,
    handle: String,
    display_name: String,
    remote_ip: IpAddr,
    connected_at: DateTime<Utc>,
    last_activity_ms: Arc<AtomicI64>,
    frames_received: Arc<AtomicU64>,
    tx: mpsc::Sender<ServerFrame>,
    disconnect_tx: watch::Sender<Option<String>>,
}

/// Lock-free handle allowing a WebSocket task to update its activity metrics.
#[derive(Clone)]
pub struct ConnectionMetricsHandle {
    last_activity_ms: Arc<AtomicI64>,
    frames_received: Arc<AtomicU64>,
}

impl ConnectionMetricsHandle {
    pub fn touch(&self) {
        self.last_activity_ms
            .store(Utc::now().timestamp_millis(), Ordering::Relaxed);
    }

    pub fn record_inbound_frame(&self) {
        self.touch();
        self.frames_received.fetch_add(1, Ordering::Relaxed);
    }
}

#[derive(Default)]
struct HubState {
    connections: HashMap<String, HashMap<Uuid, ConnectionEntry>>,
    preferred_presence: HashMap<String, WirePresence>,
}

/// Thread-safe registry of live WebSocket connections, presence state, typing timers, and metrics.
#[derive(Default)]
pub struct Hub {
    state: RwLock<HubState>,
    typing_generations: Mutex<HashMap<(String, String), u64>>,
    total_messages_routed: AtomicU64,
    peak_online_users: AtomicUsize,
    peak_connections: AtomicUsize,
}

impl Hub {
    pub fn new() -> Self {
        Self::default()
    }

    fn effective_locked(state: &HubState, user_id: &str) -> WirePresence {
        let is_connected = state
            .connections
            .get(user_id)
            .is_some_and(|conns| !conns.is_empty());
        if is_connected {
            state
                .preferred_presence
                .get(user_id)
                .copied()
                .unwrap_or(WirePresence::Online)
        } else {
            WirePresence::Offline
        }
    }

    fn total_connections_locked(state: &HubState) -> usize {
        state.connections.values().map(HashMap::len).sum()
    }

    fn try_send_entry(entry: &ConnectionEntry, frame: ServerFrame) -> bool {
        match entry.tx.try_send(frame) {
            Ok(()) => true,
            Err(mpsc::error::TrySendError::Full(_)) => {
                let _ = entry.disconnect_tx.send(Some(
                    "Disconnected: connection too slow to keep up".to_string(),
                ));
                false
            }
            Err(mpsc::error::TrySendError::Closed(_)) => false,
        }
    }

    /// Registers a newly authenticated WebSocket connection and returns its ID,
    /// optional presence transition, lock-free metrics handle, and admin disconnect watch receiver.
    pub fn register(
        &self,
        user_id: &str,
        handle: &str,
        display_name: &str,
        remote_ip: IpAddr,
        preferred_presence: WirePresence,
        tx: mpsc::Sender<ServerFrame>,
    ) -> (
        Uuid,
        Option<WirePresence>,
        ConnectionMetricsHandle,
        watch::Receiver<Option<String>>,
    ) {
        let conn_id = Uuid::new_v4();
        let now = Utc::now();
        let last_activity_ms = Arc::new(AtomicI64::new(now.timestamp_millis()));
        let frames_received = Arc::new(AtomicU64::new(1));
        let (disconnect_tx, disconnect_rx) = watch::channel(None);

        let metrics = ConnectionMetricsHandle {
            last_activity_ms: last_activity_ms.clone(),
            frames_received: frames_received.clone(),
        };

        let entry = ConnectionEntry {
            conn_id,
            user_id: user_id.to_string(),
            handle: handle.to_string(),
            display_name: display_name.to_string(),
            remote_ip,
            connected_at: now,
            last_activity_ms,
            frames_received,
            tx,
            disconnect_tx,
        };

        let mut state = self.state.write().expect("hub state lock poisoned");
        let prev = Self::effective_locked(&state, user_id);
        state
            .connections
            .entry(user_id.to_string())
            .or_default()
            .insert(conn_id, entry);
        state
            .preferred_presence
            .insert(user_id.to_string(), preferred_presence);
        let next = Self::effective_locked(&state, user_id);
        let changed = (prev != next).then_some(next);

        let online = state.connections.len();
        let total_conns = Self::total_connections_locked(&state);
        self.peak_online_users.fetch_max(online, Ordering::Relaxed);
        self.peak_connections.fetch_max(total_conns, Ordering::Relaxed);

        (conn_id, changed, metrics, disconnect_rx)
    }

    /// Unregisters a connection. Returns `(no_connections_left, changed_effective_presence)`.
    pub fn unregister(&self, user_id: &str, conn_id: Uuid) -> (bool, Option<WirePresence>) {
        let mut state = self.state.write().expect("hub state lock poisoned");
        let prev = Self::effective_locked(&state, user_id);
        let mut empty_after = false;
        if let Some(conns) = state.connections.get_mut(user_id) {
            conns.remove(&conn_id);
            if conns.is_empty() {
                empty_after = true;
            }
        }
        if empty_after {
            state.connections.remove(user_id);
        }
        let next = Self::effective_locked(&state, user_id);
        let changed = (prev != next).then_some(next);
        (empty_after, changed)
    }

    pub fn update_user_metadata(&self, user_id: &str, handle: &str, display_name: &str) {
        let mut state = self.state.write().expect("hub state lock poisoned");
        if let Some(conns) = state.connections.get_mut(user_id) {
            for entry in conns.values_mut() {
                entry.handle = handle.to_string();
                entry.display_name = display_name.to_string();
            }
        }
    }

    /// Updates a user's preferred presence and returns `Some(new_presence)` if effective presence changed.
    pub fn set_presence(&self, user_id: &str, presence: WirePresence) -> Option<WirePresence> {
        let mut state = self.state.write().expect("hub state lock poisoned");
        let prev = Self::effective_locked(&state, user_id);
        state
            .preferred_presence
            .insert(user_id.to_string(), presence);
        let next = Self::effective_locked(&state, user_id);
        (prev != next).then_some(next)
    }

    pub fn effective_presence(&self, user_id: &str) -> WirePresence {
        let state = self.state.read().expect("hub state lock poisoned");
        Self::effective_locked(&state, user_id)
    }

    pub fn online_user_count(&self) -> usize {
        let state = self.state.read().expect("hub state lock poisoned");
        state.connections.len()
    }

    pub fn active_connection_count(&self) -> usize {
        let state = self.state.read().expect("hub state lock poisoned");
        Self::total_connections_locked(&state)
    }

    pub fn user_connection_count(&self, user_id: &str) -> usize {
        let state = self.state.read().expect("hub state lock poisoned");
        state.connections.get(user_id).map_or(0, HashMap::len)
    }

    pub fn list_connections(&self) -> Vec<AdminConnectionInfo> {
        let state = self.state.read().expect("hub state lock poisoned");
        let mut list = Vec::new();
        for conns in state.connections.values() {
            for entry in conns.values() {
                let presence = Self::effective_locked(&state, &entry.user_id);
                let ms = entry.last_activity_ms.load(Ordering::Relaxed);
                let last_activity_at =
                    DateTime::from_timestamp_millis(ms).unwrap_or(entry.connected_at);
                list.push(AdminConnectionInfo {
                    connection_id: entry.conn_id.to_string(),
                    user_id: entry.user_id.clone(),
                    handle: entry.handle.clone(),
                    display_name: entry.display_name.clone(),
                    presence,
                    remote_ip: entry.remote_ip.to_string(),
                    connected_at: entry.connected_at,
                    last_activity_at,
                    frames_received: entry.frames_received.load(Ordering::Relaxed),
                });
            }
        }
        list.sort_by(|a, b| {
            a.connected_at
                .cmp(&b.connected_at)
                .then_with(|| a.connection_id.cmp(&b.connection_id))
        });
        list
    }

    pub fn send_to_user(&self, user_id: &str, frame: &ServerFrame) {
        let state = self.state.read().expect("hub state lock poisoned");
        if let Some(conns) = state.connections.get(user_id) {
            for entry in conns.values() {
                Self::try_send_entry(entry, frame.clone());
            }
        }
    }

    pub fn send_to_user_except(&self, user_id: &str, exclude_conn_id: Uuid, frame: &ServerFrame) {
        let state = self.state.read().expect("hub state lock poisoned");
        if let Some(conns) = state.connections.get(user_id) {
            for (cid, entry) in conns {
                if *cid != exclude_conn_id {
                    Self::try_send_entry(entry, frame.clone());
                }
            }
        }
    }

    pub fn send_to_connection(&self, user_id: &str, conn_id: Uuid, frame: ServerFrame) {
        let state = self.state.read().expect("hub state lock poisoned");
        if let Some(entry) = state.connections.get(user_id).and_then(|m| m.get(&conn_id)) {
            Self::try_send_entry(entry, frame);
        }
    }

    pub fn kick_connection(&self, conn_id: Uuid, reason: &str) -> bool {
        let state = self.state.read().expect("hub state lock poisoned");
        for conns in state.connections.values() {
            if let Some(entry) = conns.get(&conn_id) {
                let _ = entry.disconnect_tx.send(Some(reason.to_string()));
                return true;
            }
        }
        false
    }

    pub fn kick_user(&self, user_id: &str, reason: &str) -> usize {
        let state = self.state.read().expect("hub state lock poisoned");
        let Some(conns) = state.connections.get(user_id) else {
            return 0;
        };
        let mut count = 0;
        for entry in conns.values() {
            let _ = entry.disconnect_tx.send(Some(reason.to_string()));
            count += 1;
        }
        count
    }

    pub fn kick_ip(&self, ip: IpAddr, reason: &str) -> usize {
        let state = self.state.read().expect("hub state lock poisoned");
        let mut count = 0;
        for conns in state.connections.values() {
            for entry in conns.values() {
                if entry.remote_ip == ip {
                    let _ = entry.disconnect_tx.send(Some(reason.to_string()));
                    count += 1;
                }
            }
        }
        count
    }

    pub fn broadcast_notice(&self, message: &str) -> usize {
        let state = self.state.read().expect("hub state lock poisoned");
        let frame = ServerFrame::Error {
            message: message.to_string(),
        };
        let mut delivered = 0;
        for conns in state.connections.values() {
            for entry in conns.values() {
                if Self::try_send_entry(entry, frame.clone()) {
                    delivered += 1;
                }
            }
        }
        delivered
    }

    pub fn disconnect_all(&self, reason: &str) -> usize {
        let state = self.state.read().expect("hub state lock poisoned");
        let mut count = 0;
        for conns in state.connections.values() {
            for entry in conns.values() {
                let _ = entry.disconnect_tx.send(Some(reason.to_string()));
                count += 1;
            }
        }
        count
    }

    pub fn record_message_routed(&self) {
        self.total_messages_routed.fetch_add(1, Ordering::Relaxed);
    }

    pub fn total_messages_routed(&self) -> u64 {
        self.total_messages_routed.load(Ordering::Relaxed)
    }

    pub fn peak_online_users(&self) -> usize {
        self.peak_online_users.load(Ordering::Relaxed)
    }

    pub fn peak_connections(&self) -> usize {
        self.peak_connections.load(Ordering::Relaxed)
    }

    /// Marks user as typing in `conv_id` and returns the new generation token.
    pub fn bump_typing(&self, conv_id: &str, user_id: &str) -> u64 {
        let mut gens = self.typing_generations.lock().expect("typing lock poisoned");
        let entry = gens
            .entry((conv_id.to_string(), user_id.to_string()))
            .or_insert(0);
        *entry = entry.wrapping_add(1);
        *entry
    }

    /// Clears typing state only if `expected_gen` is still current.
    /// Returns `true` if typing state was active and cleared.
    pub fn clear_typing_if_gen(&self, conv_id: &str, user_id: &str, expected_gen: u64) -> bool {
        let mut gens = self.typing_generations.lock().expect("typing lock poisoned");
        let key = (conv_id.to_string(), user_id.to_string());
        if gens.get(&key).copied() == Some(expected_gen) {
            gens.remove(&key);
            true
        } else {
            false
        }
    }

    /// Immediately clears typing state for `(conv_id, user_id)` if active.
    pub fn clear_typing(&self, conv_id: &str, user_id: &str) -> bool {
        let mut gens = self.typing_generations.lock().expect("typing lock poisoned");
        gens.remove(&(conv_id.to_string(), user_id.to_string()))
            .is_some()
    }

    /// Clears all active typing indicators for `user_id` and returns the affected conversation IDs.
    pub fn clear_all_typing_for_user(&self, user_id: &str) -> Vec<String> {
        let mut gens = self.typing_generations.lock().expect("typing lock poisoned");
        let keys: Vec<(String, String)> = gens
            .keys()
            .filter(|(_, uid)| uid == user_id)
            .cloned()
            .collect();
        let mut conv_ids = Vec::with_capacity(keys.len());
        for key in keys {
            gens.remove(&key);
            conv_ids.push(key.0);
        }
        conv_ids
    }
}
