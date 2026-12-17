# Relay — Discord-Inspired 1:1 Messaging Client & Server (Rust)

A pure-Rust desktop 1:1 direct-messaging client styled after Discord's dark UI, built with [`eframe`](https://crates.io/crates/eframe) / [`egui`](https://crates.io/crates/egui), paired with an Axum HTTP/WebSocket + SQLite backend server in a unified Cargo workspace.

## Workspace Layout

- `.` (`messaging-client`): Desktop GUI client (`src/ui/`, `src/state.rs`, `src/models.rs`) connected directly to `messaging-server` via `RemoteBackend` (`src/backend/remote.rs`, WebSocket client).
- `crates/protocol` (`messaging-protocol`): Shared JSON WebSocket frames (`ClientFrame`, `ServerFrame`), REST DTOs, and handle normalization/validation.
- `crates/server` (`messaging-server`): Axum HTTP + WebSocket server with durable SQLite message storage (WAL mode + `synchronous=FULL` + periodic/shutdown checkpointing), Argon2 password hashing, SHA-256 session tokens, real-time message delivery, paginated history loading, typing indicators, and live peer presence broadcasts.

## Features

- **Discord-inspired dark 4-pane layout**:
  - **Navigation Rail (`#1E1F22`)**: Direct Messages home icon with unread pill, quick-jump 1:1 DM avatars with circle-to-rounded-square hover morph, `+` new DM shortcut, and bottom server status button.
  - **Direct Messages Sidebar (`#2B2D31`)**: Conversation search, unread red badges, hover close (`×`), live typing preview, and pinned bottom user panel (`#232428`) with status switcher (`Online`, `Idle`, `Do Not Disturb`, `Invisible`) and Settings gear.
  - **1:1 Chat Feed (`#313338`)**: DM intro banner, centered date dividers, Discord-style message grouping, reply quote spines, hover actions (`Reply`, `Edit`, `Delete`), in-chat search, typing indicator, and `#383A40` rounded composer (`Enter` sends, `Shift+Enter` newline, `Esc` cancels edit/reply).
  - **Collapsible User Profile Panel (`#232428`)**: Banner color, overlapping circular avatar with cutout presence indicator, About Me, Member Since, and editable per-contact Notes.
- **Rust Backend (`crates/server`)**:
  - Real-time 1:1 DMs over WebSockets (`/ws`) backed by durable server-side SQLite message storage (`PRAGMA journal_mode = WAL`, `PRAGMA synchronous = FULL`, automatic parent directory creation, periodic passive WAL checkpoints, and shutdown `TRUNCATE` checkpoint).
  - Full-history persistence with idempotent `local_id` deduplication, replies, edits, deletions, image/file attachment persistence, per-contact notes, read receipts, paginated history loading (`LoadMessages` / `MessagesPage` and `GET /api/conversations/{id}/messages`), server-side message search (`GET /api/messages/search`), auto-expiring typing indicators, and online/idle/DND/offline presence propagation.
  - Offline-capable message delivery: messages sent to an offline or not-yet-connected handle are stored in SQLite and delivered in `SyncSnapshot` as soon as they connect.
  - Optional account registration/login (`POST /api/auth/register`, `POST /api/auth/login`) with Argon2 password hashes, or zero-config handle-based connection in local dev mode.
  - Built-in live WebSocket browser test UI served at `GET /` (with a 2-user Split View, Discord-style search drawer across Messages/Images/Links/Files, and attachment composer).

## Running the Backend Server

Start the Rust messaging server (optionally seeding demo DMs/attachments when the database is empty):

```bash
RELAY_SEED_DEMO=true cargo run -p messaging-server
```

By default it binds to `0.0.0.0:8080` so both LAN peers and router port-forwarding work immediately (`http://127.0.0.1:8080/` for the built-in browser client, `http://127.0.0.1:8080/admin` for the server management dashboard, and `ws://<host>:8080/ws` for WebSockets) and stores data in `relay.db` (SQLite WAL mode with concurrent reader pool).

### Port Forwarding & Multi-User Hosting

1. Start the server (optionally specifying a port, admin token, and public URL):
   ```bash
   cargo run -p messaging-server -- --port 8080 --name "My Relay" --admin-token "change_me_secret"
   ```
   If `--admin-token` / `RELAY_ADMIN_TOKEN` is omitted, the server generates an ephemeral admin token and prints it in the startup logs.
2. In your router's port-forwarding settings, forward external **TCP port `8080`** to the **LAN IP** printed in the server startup banner (e.g. `192.168.x.x:8080`).
3. Allow TCP port `8080` through your OS firewall (`ufw allow 8080/tcp` on Linux or Windows Defender Firewall).
4. Remote users can connect from the desktop client (`Settings` → `Remote Server`, entering `ws://<your-public-ip>:8080/ws` or simply `<your-public-ip>:8080`) or open `http://<your-public-ip>:8080/` in a browser.
5. Keepalive heartbeats (`RELAY_HEARTBEAT_INTERVAL_SECS` / `RELAY_HEARTBEAT_TIMEOUT_SECS` and OS TCP keepalives) automatically keep router NAT mappings alive and clean up silent/half-open connections.

### Server CLI Flags

`messaging-server` supports `--bind <ADDR>`, `--port <PORT>`, `--db <PATH>`, `--name <NAME>`, `--public-url <URL>`, `--admin-token <TOKEN>`, `--server-secret <SECRET>`, `--require-auth`, `--seed-demo`, `--trust-proxy`, `--max-connections <N>`, `--max-per-ip <N>`, `--max-per-user <N>`, and `--help`.

### Server Environment Variables

| Variable | Default | Description |
|---|---|---|
| `RELAY_BIND_ADDR` | `0.0.0.0:8080` | TCP bind address for HTTP and WebSocket traffic |
| `RELAY_DB_PATH` | `relay.db` | SQLite database file path (or `:memory:`) |
| `RELAY_SERVER_NAME` | `Relay Server` | Display name reported by `/api/server/info` and `/admin` |
| `RELAY_PUBLIC_URL` | *(unset)* | Optional advertised public/port-forwarded WebSocket URL |
| `RELAY_ADMIN_TOKEN` | *(auto-generated in CLI)* | Bearer token required for `/api/admin/*` and `/admin` dashboard |
| `RELAY_SERVER_SECRET` | *(unset)* | Optional shared bearer secret required for unregistered WebSocket clients |
| `RELAY_REQUIRE_AUTH` | `false` | Set `true` to require registered Bearer session tokens (or `RELAY_SERVER_SECRET`) for `/ws` |
| `RELAY_REGISTRATION_OPEN` | `true` | Allow or pause `POST /api/auth/register` |
| `RELAY_TRUST_PROXY` | `false` | Trust `X-Forwarded-For` / `X-Real-IP` headers behind a reverse proxy |
| `RELAY_MAX_CONNECTIONS` | `1000` | Maximum total concurrent WebSocket connections |
| `RELAY_MAX_CONNECTIONS_PER_IP` | `20` | Maximum concurrent WebSocket connections per client IP |
| `RELAY_MAX_CONNECTIONS_PER_USER` | `10` | Maximum concurrent WebSocket connections per user |
| `RELAY_MAX_WS_FRAME_BYTES` | `2097152` | Maximum HTTP body / WebSocket message size (bytes) |
| `RELAY_WS_OUTBOUND_QUEUE` | `256` | Per-connection bounded outbound frame queue size |
| `RELAY_AUTH_TIMEOUT_SECS` | `15` | Seconds allowed for initial WebSocket `Authenticate` handshake |
| `RELAY_HEARTBEAT_INTERVAL_SECS` | `20` | Interval for server-initiated WebSocket `Ping` heartbeats |
| `RELAY_HEARTBEAT_TIMEOUT_SECS` | `60` | Disconnect silent/half-open connections after this many seconds |
| `RELAY_TCP_KEEPALIVE_SECS` | `30` | OS TCP keepalive idle time for NAT/port-forwarded sockets |
| `RELAY_AUTH_RATE_LIMIT_PER_MIN` | `30` | Max `/api/auth/register` + `/api/auth/login` attempts per IP per minute |
| `RELAY_WS_RATE_LIMIT_PER_10S` | `120` | Max inbound WebSocket frames per connection every 10 seconds |
| `RELAY_MAX_HISTORY` | `200` | Maximum recent messages loaded per conversation in `SyncSnapshot` |
| `RELAY_TYPING_TTL_SECS` | `4` | Seconds before an active typing indicator automatically expires |
| `RELAY_SEED_DEMO` | `false` | Set `true` to seed initial demo users, DMs, links, and attachments when the DB is empty |

## Running the Desktop Client

Start the server first (see above), then launch the desktop client:

```bash
cargo run
```

By default it connects to `ws://127.0.0.1:8080/ws`. You can pre-configure the connection via environment variables (`MESSAGING_SERVER_URL`, `MESSAGING_AUTH_TOKEN`, `MESSAGING_HANDLE`, `MESSAGING_DISPLAY_NAME`) or update them at runtime via the in-app **Settings (`⚙`)** modal:

```bash
MESSAGING_SERVER_URL=ws://127.0.0.1:8080/ws MESSAGING_HANDLE=alice cargo run
```

## Backend API Summary

### Public & User REST Endpoints

- `GET /` — Embedded live Relay browser client (single-user or 2-user Split View testing).
- `GET /admin` — Embedded Relay Admin Management Dashboard.
- `GET /health` — Server health, active connections, capacity, uptime, and `online_users` count.
- `GET /api/server/info` — Public server metadata, capacity, maintenance state, registration status, and heartbeat interval.
- `POST /api/auth/register` — Register a handle with Argon2 password hashing (`{ handle, display_name?, password }`) and receive `{ user, token }`.
- `POST /api/auth/login` — Authenticate a registered account (`{ handle, password }`) and receive `{ user, token }`.
- `GET /api/users?q=&limit=` — Search/list users with live presence overlaid.
- `GET /api/users/{handle}` — Fetch a user profile with live presence overlaid.
- `GET /api/conversations` — *(Bearer token required)* List the authenticated user's 1:1 conversations.
- `GET /api/conversations/{id}/messages?limit=&before=` — *(Bearer token required)* Cursor-paginated message history for a conversation (includes `has_more`).
- `GET /api/messages/search?q=&conversation_id=&limit=` — *(Bearer token required)* Search full saved message history on the server.

### Admin Management Endpoints *(Admin Bearer token required)*

- `GET /api/admin/status` — Detailed runtime telemetry, LAN IP, capacity, message counts, and DB totals.
- `GET /api/admin/connections` — List active WebSocket sessions with remote IP, activity timestamp, and frame counts.
- `POST /api/admin/connections/{conn_id}/kick` — Disconnect a specific WebSocket connection (`{ reason? }`).
- `GET /api/admin/users` — List users with registration state, active connection count, and ban status.
- `POST /api/admin/users/{handle}/kick` — Disconnect all active sessions for a user (`{ reason? }`).
- `POST /api/admin/users/{handle}/ban` / `DELETE /api/admin/users/{handle}/ban` — Persist or lift a user ban (revokes active sessions and kicks live sockets).
- `GET /api/admin/bans` — List all active user and IP bans.
- `POST /api/admin/bans/ip` / `DELETE /api/admin/bans/ip/{ip}` — Persist or lift an IP ban (blocks HTTP/WS admission immediately).
- `PATCH /api/admin/config` — Update `server_name`, `public_url`, connection limits, `registration_open`, `maintenance_mode`, and `maintenance_reason` live without restarting.
- `POST /api/admin/broadcast` — Push a server notice banner to all connected WebSocket clients (`{ message }`).
- `POST /api/admin/db/checkpoint` — Run SQLite `PRAGMA wal_checkpoint(TRUNCATE)`.

### WebSocket Protocol (`/ws`)

1. Connect to `ws://<host>/ws` (optionally passing `Authorization: Bearer <token>`).
2. Send `{"type":"authenticate","handle":"alice","display_name":"Alice","auth_token":null,"presence":"online"}`.
3. Receive `SyncSnapshot` containing `current_user` and all persisted `conversations`.
4. Exchange `ClientFrame` / `ServerFrame` JSON messages (`start_conversation`, `send_message`, `edit_message`, `delete_message`, `load_messages`, `mark_read`, `set_presence`, `send_typing`, `update_profile`, `update_conversation_meta`, `ping`).

## Running Tests

Run the full workspace test suite (protocol unit tests, server REST/WS/SQLite integration tests, client unit tests, and two-client end-to-end tests):

```bash
cargo test --workspace
```

Run Clippy on the protocol and server crates:

```bash
cargo clippy -p messaging-protocol -p messaging-server --all-targets -- -D warnings
```
