use std::env;

/// Runtime configuration for the Relay messaging server.
#[derive(Debug, Clone)]
pub struct ServerSettings {
    pub bind_addr: String,
    pub db_path: String,
    pub server_secret: Option<String>,
    pub require_auth: bool,
    pub max_history: usize,
    pub typing_ttl_secs: u64,
    pub seed_demo: bool,
}

impl ServerSettings {
    pub fn from_env() -> Self {
        let bind_addr = env::var("RELAY_BIND_ADDR")
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| "127.0.0.1:8080".to_string());

        let db_path = env::var("RELAY_DB_PATH")
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| "relay.db".to_string());

        let server_secret = env::var("RELAY_SERVER_SECRET")
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty());

        let require_auth = env::var("RELAY_REQUIRE_AUTH")
            .ok()
            .map(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
            .unwrap_or(false);

        let max_history = env::var("RELAY_MAX_HISTORY")
            .ok()
            .and_then(|v| v.trim().parse::<usize>().ok())
            .map(|n| n.max(1))
            .unwrap_or(200);

        let typing_ttl_secs = env::var("RELAY_TYPING_TTL_SECS")
            .ok()
            .and_then(|v| v.trim().parse::<u64>().ok())
            .map(|n| n.max(1))
            .unwrap_or(4);

        let seed_demo = env::var("RELAY_SEED_DEMO")
            .ok()
            .map(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
            .unwrap_or(false);

        Self {
            bind_addr,
            db_path,
            server_secret,
            require_auth,
            max_history,
            typing_ttl_secs,
            seed_demo,
        }
    }

    pub fn in_memory_for_tests() -> Self {
        Self {
            bind_addr: "127.0.0.1:0".to_string(),
            db_path: ":memory:".to_string(),
            server_secret: None,
            require_auth: false,
            max_history: 200,
            typing_ttl_secs: 4,
            seed_demo: false,
        }
    }
}
