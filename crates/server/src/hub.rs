use std::collections::HashMap;
use std::sync::{Mutex, RwLock};

use messaging_protocol::{ServerFrame, WirePresence};
use tokio::sync::mpsc;
use uuid::Uuid;

#[derive(Default)]
struct HubState {
    connections: HashMap<String, HashMap<Uuid, mpsc::UnboundedSender<ServerFrame>>>,
    preferred_presence: HashMap<String, WirePresence>,
}

/// Thread-safe registry of live WebSocket connections, presence state, and typing timers.
#[derive(Default)]
pub struct Hub {
    state: RwLock<HubState>,
    typing_generations: Mutex<HashMap<(String, String), u64>>,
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

    /// Registers a newly authenticated WebSocket connection and returns its ID
    /// along with `Some(new_presence)` if the user's effective presence changed.
    pub fn register(
        &self,
        user_id: &str,
        preferred_presence: WirePresence,
        tx: mpsc::UnboundedSender<ServerFrame>,
    ) -> (Uuid, Option<WirePresence>) {
        let conn_id = Uuid::new_v4();
        let mut state = self.state.write().expect("hub state lock poisoned");
        let prev = Self::effective_locked(&state, user_id);
        state
            .connections
            .entry(user_id.to_string())
            .or_default()
            .insert(conn_id, tx);
        state
            .preferred_presence
            .insert(user_id.to_string(), preferred_presence);
        let next = Self::effective_locked(&state, user_id);
        let changed = (prev != next).then_some(next);
        (conn_id, changed)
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

    pub fn send_to_user(&self, user_id: &str, frame: &ServerFrame) {
        let state = self.state.read().expect("hub state lock poisoned");
        if let Some(conns) = state.connections.get(user_id) {
            for tx in conns.values() {
                let _ = tx.send(frame.clone());
            }
        }
    }

    pub fn send_to_user_except(&self, user_id: &str, exclude_conn_id: Uuid, frame: &ServerFrame) {
        let state = self.state.read().expect("hub state lock poisoned");
        if let Some(conns) = state.connections.get(user_id) {
            for (cid, tx) in conns {
                if *cid != exclude_conn_id {
                    let _ = tx.send(frame.clone());
                }
            }
        }
    }

    pub fn send_to_connection(&self, user_id: &str, conn_id: Uuid, frame: ServerFrame) {
        let state = self.state.read().expect("hub state lock poisoned");
        if let Some(tx) = state.connections.get(user_id).and_then(|m| m.get(&conn_id)) {
            let _ = tx.send(frame);
        }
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
