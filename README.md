# Relay — Discord-Inspired 1:1 Messaging Client & Server (Rust)

A pure-Rust desktop 1:1 direct-messaging client styled after Discord's dark UI, built with [`eframe`](https://crates.io/crates/eframe) / [`egui`](https://crates.io/crates/egui), paired with an Axum HTTP/WebSocket + SQLite backend server in a unified Cargo workspace.

## Workspace Layout

- `.` (`messaging-client`): Desktop GUI client (`src/ui/`, `src/state.rs`, `src/models.rs`) with pluggable `MockBackend` (Local Demo Mode) and `RemoteBackend` (`src/backend/remote.rs`, WebSocket client).
- `crates/protocol` (`messaging-protocol`): Shared JSON WebSocket frames (`ClientFrame`, `ServerFrame`), REST DTOs, and handle normalization/validation.
- `crates/server` (`messaging-server`): Axum HTTP + WebSocket server with SQLite persistence (WAL mode), Argon2 password hashing, SHA-256 session tokens, real-time message delivery, typing indicators, and live peer presence broadcasts.

## Features

- **Discord-inspired dark 4-pane layout**:
  - **Navigation Rail (`#1E1F22`)**: Direct Messages home icon with unread pill, quick-jump 1:1 DM avatars with circle-to-rounded-square hover morph, `+` new DM shortcut, and bottom server status button.
  - **Direct Messages Sidebar (`#2B2D31`)**: Conversation search, unread red badges, hover close (`×`), live typing preview, and pinned bottom user panel (`#232428`) with status switcher (`Online`, `Idle`, `Do Not Disturb`, `Invisible`) and Settings gear.
  - **1:1 Chat Feed (`#313338`)**: DM intro banner, centered date dividers, Discord-style message grouping, reply quote spines, hover actions (`Reply`, `Edit`, `Delete`), in-chat search, typing indicator, and `#383A40` rounded composer (`Enter` sends, `Shift+Enter` newline, `Esc` cancels edit/reply).
  - **Collapsible User Profile Panel (`#232428`)**: Banner color, overlapping circular avatar with cutout presence indicator, About Me, Member Since, and editable per-contact Notes.
- **Rust Backend (`crates/server`)**:
  - Real-time 1:1 DMs over WebSockets (`/ws`) with idempotent `local_id` deduplication, replies, edits, deletions, image/file attachment persistence, read receipts, auto-expiring typing indicators, and online/idle/DND/offline presence propagation.
  - Offline-capable message delivery: messages sent to an offline or not-yet-connected handle are stored in SQLite and delivered in `SyncSnapshot` as soon as they connect.
  - Optional account registration/login (`POST /api/auth/register`, `POST /api/auth/login`) with Argon2 password hashes, or zero-config handle-based connection in local dev mode.
  - Built-in live WebSocket browser test UI served at `GET /` (with a 2-user Split View, Discord-style search drawer across Messages/Images/Links/Files, and attachment composer).

## Running the Backend Server

Start the Rust messaging server (optionally seeding demo DMs/attachments when the database is empty):

```bash
RELAY_SEED_DEMO=true cargo run -p messaging-server
```

By default it listens on `127.0.0.1:8080` (`http://127.0.0.1:8080/` for the built-in browser test client and `ws://127.0.0.1:8080/ws` for WebSockets) and stores data in `relay.db`.

### Server Environment Variables

| Variable | Default | Description |
|---|---|---|
| `RELAY_BIND_ADDR` | `127.0.0.1:8080` | TCP bind address for HTTP and WebSocket traffic |
| `RELAY_DB_PATH` | `relay.db` | SQLite database file path (or `:memory:`) |
| `RELAY_SERVER_SECRET` | *(unset)* | Optional shared bearer secret required for unregistered WebSocket clients |
| `RELAY_REQUIRE_AUTH` | `false` | Set `true` to require registered Bearer session tokens (or `RELAY_SERVER_SECRET`) for `/ws` |
| `RELAY_MAX_HISTORY` | `200` | Maximum recent messages loaded per conversation in `SyncSnapshot` |
| `RELAY_TYPING_TTL_SECS` | `4` | Seconds before an active typing indicator automatically expires |
| `RELAY_SEED_DEMO` | `false` | Set `true` to seed initial demo users, DMs, links, and attachments when the DB is empty |

## Running the Desktop Client

Run in **Local Demo Mode** (`MockBackend`):

```bash
cargo run
```

Connect directly to the Rust backend server in **Remote Server Mode**:

```bash
MESSAGING_MODE=remote MESSAGING_SERVER_URL=ws://127.0.0.1:8080/ws cargo run
```

You can also pass `MESSAGING_AUTH_TOKEN=<token>` or switch between Demo Mode and Remote Mode at runtime via the in-app **Settings (`⚙`)** modal (setting your handle, display name, server URL, and optional auth token).

## Backend API Summary

### REST Endpoints

- `GET /` — Embedded live Relay browser client (single-user or 2-user Split View testing).
- `GET /health` — Server status, crate version, and connected `online_users` count.
- `POST /api/auth/register` — Register a handle with Argon2 password hashing (`{ handle, display_name?, password }`) and receive `{ user, token }`.
- `POST /api/auth/login` — Authenticate a registered account (`{ handle, password }`) and receive `{ user, token }`.
- `GET /api/users?q=&limit=` — Search/list users with live presence overlaid.
- `GET /api/users/{handle}` — Fetch a user profile with live presence overlaid.
- `GET /api/conversations` — *(Bearer token required)* List the authenticated user's 1:1 conversations.
- `GET /api/conversations/{id}/messages?limit=&before=` — *(Bearer token required)* Cursor-paginated message history for a conversation.

### WebSocket Protocol (`/ws`)

1. Connect to `ws://<host>/ws` (optionally passing `Authorization: Bearer <token>`).
2. Send `{"type":"authenticate","handle":"alice","display_name":"Alice","auth_token":null,"presence":"online"}`.
3. Receive `SyncSnapshot` containing `current_user` and all persisted `conversations`.
4. Exchange `ClientFrame` / `ServerFrame` JSON messages (`start_conversation`, `send_message`, `edit_message`, `delete_message`, `mark_read`, `set_presence`, `send_typing`, `update_profile`, `update_conversation_meta`, `ping`).

## Running Tests

Run the full workspace test suite (protocol unit tests, server REST/WS/SQLite integration tests, client unit tests, and two-client end-to-end tests):

```bash
cargo test --workspace
```

Run Clippy on the protocol and server crates:

```bash
cargo clippy -p messaging-protocol -p messaging-server --all-targets -- -D warnings
```
