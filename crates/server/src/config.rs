use std::env;
use std::net::{IpAddr, SocketAddr, UdpSocket};

fn env_string(key: &str) -> Option<String> {
    env::var(key)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

fn env_bool(key: &str, default: bool) -> bool {
    env::var(key)
        .ok()
        .map(|v| match v.trim().to_ascii_lowercase().as_str() {
            "1" | "true" | "yes" | "on" => true,
            "0" | "false" | "no" | "off" => false,
            _ => default,
        })
        .unwrap_or(default)
}

fn env_usize(key: &str, default: usize, min: usize) -> usize {
    env::var(key)
        .ok()
        .and_then(|v| v.trim().parse::<usize>().ok())
        .map(|n| n.max(min))
        .unwrap_or(default)
}

fn env_u64(key: &str, default: u64, min: u64) -> u64 {
    env::var(key)
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .map(|n| n.max(min))
        .unwrap_or(default)
}

/// Runtime configuration for the Relay messaging server.
#[derive(Debug, Clone)]
pub struct ServerSettings {
    pub bind_addr: String,
    pub db_path: String,
    pub server_name: String,
    pub public_url: Option<String>,
    pub server_secret: Option<String>,
    pub admin_token: Option<String>,
    pub require_auth: bool,
    pub registration_open: bool,
    pub trust_proxy: bool,
    pub max_history: usize,
    pub typing_ttl_secs: u64,
    pub max_connections: usize,
    pub max_connections_per_ip: usize,
    pub max_connections_per_user: usize,
    pub max_ws_frame_bytes: usize,
    pub ws_outbound_queue: usize,
    pub auth_timeout_secs: u64,
    pub heartbeat_interval_secs: u64,
    pub heartbeat_timeout_secs: u64,
    pub tcp_keepalive_secs: u64,
    pub auth_rate_limit_per_min: usize,
    pub ws_frame_rate_limit_per_10s: usize,
    pub seed_demo: bool,
}

impl ServerSettings {
    pub fn from_env() -> Self {
        let bind_addr = env_string("RELAY_BIND_ADDR").unwrap_or_else(|| "0.0.0.0:8080".to_string());
        let db_path = env_string("RELAY_DB_PATH").unwrap_or_else(|| "relay.db".to_string());
        let server_name =
            env_string("RELAY_SERVER_NAME").unwrap_or_else(|| "Relay Server".to_string());
        let public_url = env_string("RELAY_PUBLIC_URL");
        let server_secret = env_string("RELAY_SERVER_SECRET");
        let admin_token = env_string("RELAY_ADMIN_TOKEN");
        let require_auth = env_bool("RELAY_REQUIRE_AUTH", false);
        let registration_open = env_bool("RELAY_REGISTRATION_OPEN", true);
        let trust_proxy = env_bool("RELAY_TRUST_PROXY", false);
        let max_history = env_usize("RELAY_MAX_HISTORY", 200, 1);
        let typing_ttl_secs = env_u64("RELAY_TYPING_TTL_SECS", 4, 1);
        let max_connections = env_usize("RELAY_MAX_CONNECTIONS", 1000, 1);
        let max_connections_per_ip = env_usize("RELAY_MAX_CONNECTIONS_PER_IP", 20, 1);
        let max_connections_per_user = env_usize("RELAY_MAX_CONNECTIONS_PER_USER", 10, 1);
        let max_ws_frame_bytes = env_usize("RELAY_MAX_WS_FRAME_BYTES", 2 * 1024 * 1024, 16 * 1024);
        let ws_outbound_queue = env_usize("RELAY_WS_OUTBOUND_QUEUE", 256, 16);
        let auth_timeout_secs = env_u64("RELAY_AUTH_TIMEOUT_SECS", 15, 1);
        let heartbeat_interval_secs = env_u64("RELAY_HEARTBEAT_INTERVAL_SECS", 20, 1);
        let heartbeat_timeout_secs =
            env_u64("RELAY_HEARTBEAT_TIMEOUT_SECS", 60, heartbeat_interval_secs + 1)
                .max(heartbeat_interval_secs + 1);
        let tcp_keepalive_secs = env_u64("RELAY_TCP_KEEPALIVE_SECS", 30, 5);
        let auth_rate_limit_per_min = env_usize("RELAY_AUTH_RATE_LIMIT_PER_MIN", 30, 1);
        let ws_frame_rate_limit_per_10s = env_usize("RELAY_WS_RATE_LIMIT_PER_10S", 120, 1);
        let seed_demo = env_bool("RELAY_SEED_DEMO", false);

        Self {
            bind_addr,
            db_path,
            server_name,
            public_url,
            server_secret,
            admin_token,
            require_auth,
            registration_open,
            trust_proxy,
            max_history,
            typing_ttl_secs,
            max_connections,
            max_connections_per_ip,
            max_connections_per_user,
            max_ws_frame_bytes,
            ws_outbound_queue,
            auth_timeout_secs,
            heartbeat_interval_secs,
            heartbeat_timeout_secs,
            tcp_keepalive_secs,
            auth_rate_limit_per_min,
            ws_frame_rate_limit_per_10s,
            seed_demo,
        }
    }

    pub fn in_memory_for_tests() -> Self {
        Self {
            bind_addr: "127.0.0.1:0".to_string(),
            db_path: ":memory:".to_string(),
            server_name: "Relay Test Server".to_string(),
            public_url: None,
            server_secret: None,
            admin_token: None,
            require_auth: false,
            registration_open: true,
            trust_proxy: false,
            max_history: 200,
            typing_ttl_secs: 4,
            max_connections: 1000,
            max_connections_per_ip: 100,
            max_connections_per_user: 50,
            max_ws_frame_bytes: 2 * 1024 * 1024,
            ws_outbound_queue: 256,
            auth_timeout_secs: 15,
            heartbeat_interval_secs: 20,
            heartbeat_timeout_secs: 60,
            tcp_keepalive_secs: 30,
            auth_rate_limit_per_min: 1000,
            ws_frame_rate_limit_per_10s: 1000,
            seed_demo: false,
        }
    }

    /// Applies CLI flag overrides (e.g. `--port 9000 --bind 0.0.0.0:9000`).
    /// Returns `Ok(true)` if `--help` was requested and normal startup should exit cleanly.
    pub fn apply_cli_args(&mut self, args: &[String]) -> Result<bool, String> {
        let mut i = 0;
        while i < args.len() {
            let arg = args[i].as_str();
            match arg {
                "-h" | "--help" => return Ok(true),
                "--require-auth" => self.require_auth = true,
                "--seed-demo" => self.seed_demo = true,
                "--trust-proxy" => self.trust_proxy = true,
                "--bind" => {
                    let val = next_arg_value(args, &mut i, arg)?;
                    self.bind_addr = val;
                }
                "--port" => {
                    let val = next_arg_value(args, &mut i, arg)?;
                    let port: u16 = val
                        .parse()
                        .map_err(|_| format!("Invalid port '{val}' for --port"))?;
                    let host = if let Ok(sock) = self.bind_addr.parse::<SocketAddr>() {
                        sock.ip().to_string()
                    } else if let Some((h, _)) = self.bind_addr.rsplit_once(':') {
                        h.to_string()
                    } else {
                        "0.0.0.0".to_string()
                    };
                    if host.contains(':') && !host.starts_with('[') {
                        self.bind_addr = format!("[{host}]:{port}");
                    } else {
                        self.bind_addr = format!("{host}:{port}");
                    }
                }
                "--db" => {
                    self.db_path = next_arg_value(args, &mut i, arg)?;
                }
                "--name" => {
                    self.server_name = next_arg_value(args, &mut i, arg)?;
                }
                "--public-url" => {
                    let val = next_arg_value(args, &mut i, arg)?;
                    self.public_url = (!val.trim().is_empty()).then(|| val.trim().to_string());
                }
                "--admin-token" => {
                    let val = next_arg_value(args, &mut i, arg)?;
                    self.admin_token = (!val.trim().is_empty()).then(|| val.trim().to_string());
                }
                "--server-secret" => {
                    let val = next_arg_value(args, &mut i, arg)?;
                    self.server_secret = (!val.trim().is_empty()).then(|| val.trim().to_string());
                }
                "--max-connections" => {
                    let val = next_arg_value(args, &mut i, arg)?;
                    let parsed: usize = val
                        .parse()
                        .map_err(|_| format!("Invalid integer '{val}' for {arg}"))?;
                    self.max_connections = parsed.max(1);
                }
                "--max-per-ip" => {
                    let val = next_arg_value(args, &mut i, arg)?;
                    let parsed: usize = val
                        .parse()
                        .map_err(|_| format!("Invalid integer '{val}' for {arg}"))?;
                    self.max_connections_per_ip = parsed.max(1);
                }
                "--max-per-user" => {
                    let val = next_arg_value(args, &mut i, arg)?;
                    let parsed: usize = val
                        .parse()
                        .map_err(|_| format!("Invalid integer '{val}' for {arg}"))?;
                    self.max_connections_per_user = parsed.max(1);
                }
                other => return Err(format!("Unknown CLI argument: {other}")),
            }
            i += 1;
        }
        Ok(false)
    }

    pub fn cli_help_text() -> &'static str {
        "Relay Messaging Server\n\
         \n\
         USAGE:\n\
         \x20 messaging-server [OPTIONS]\n\
         \n\
         OPTIONS:\n\
         \x20 --bind <ADDR>              TCP bind address (default: 0.0.0.0:8080)\n\
         \x20 --port <PORT>              Override bind port while keeping host\n\
         \x20 --db <PATH>                SQLite database path or :memory: (default: relay.db)\n\
         \x20 --name <NAME>              Public server name (default: Relay Server)\n\
         \x20 --public-url <URL>         Advertised public/port-forwarded URL\n\
         \x20 --admin-token <TOKEN>      Admin API & /admin dashboard token\n\
         \x20 --server-secret <SECRET>   Optional shared secret for unregistered WS clients\n\
         \x20 --require-auth             Require registered Bearer tokens for WebSocket\n\
         \x20 --seed-demo                Seed demo users & conversations when DB is empty\n\
         \x20 --trust-proxy              Trust X-Forwarded-For / X-Real-IP headers\n\
         \x20 --max-connections <N>      Maximum total concurrent WebSocket connections\n\
         \x20 --max-per-ip <N>           Maximum concurrent WebSocket connections per IP\n\
         \x20 --max-per-user <N>         Maximum concurrent WebSocket connections per user\n\
         \x20 -h, --help                 Show this help text\n"
    }
}

fn next_arg_value(args: &[String], idx: &mut usize, flag: &str) -> Result<String, String> {
    *idx += 1;
    args.get(*idx)
        .cloned()
        .ok_or_else(|| format!("Missing value for {flag}"))
}

/// Detects the machine's primary outbound LAN IPv4 address without sending network traffic.
pub fn detect_lan_ipv4() -> Option<IpAddr> {
    let sock = UdpSocket::bind("0.0.0.0:0").ok()?;
    sock.connect("8.8.8.8:80").ok()?;
    let ip = sock.local_addr().ok()?.ip();
    if ip.is_loopback() || ip.is_unspecified() {
        None
    } else {
        Some(ip)
    }
}
