# Relay — Discord-Inspired 1:1 Messaging Client (Rust)

A pure-Rust desktop 1:1 direct-messaging client styled after Discord's dark UI, built with [`eframe`](https://crates.io/crates/eframe) / [`egui`](https://crates.io/crates/egui) and a decoupled, non-blocking backend interface ready to connect to your server once it is live.

## Features

- **Discord-inspired dark 4-pane layout**:
  - **Navigation Rail (`#1E1F22`)**: Direct Messages home icon with unread pill, quick-jump 1:1 DM avatars with circle-to-rounded-square hover morph, `+` new DM shortcut, and bottom server status button.
  - **Direct Messages Sidebar (`#2B2D31`)**: Conversation search, unread red badges, hover close (`×`), live typing preview, and pinned bottom user panel (`#232428`) with status switcher (`Online`, `Idle`, `Do Not Disturb`, `Invisible`) and Settings gear.
  - **1:1 Chat Feed (`#313338`)**: DM intro banner, centered date dividers, Discord-style message grouping (consecutive messages from the same sender within 5 minutes collapse cleanly with hover-only timestamps), reply quote spines, hover actions (`Reply`, `Edit`, `Delete`), in-chat search, typing indicator, and `#383A40` rounded composer (`Enter` sends, `Shift+Enter` newline, `Esc` cancels edit/reply).
  - **Collapsible User Profile Panel (`#232428`)**: Banner color, overlapping circular avatar with cutout presence indicator, About Me, Member Since, and editable per-contact Notes.
- **Ready for your server (`src/backend/`)**:
  - Starts in **Local Demo Mode** (`MockBackend`) with sample 1:1 DMs and simulated replies so you can test the client right away.
  - Switch to **Remote Server Mode** from the Settings modal (`⚙`) or environment variables (`MESSAGING_MODE=remote`, `MESSAGING_SERVER_URL`, `MESSAGING_AUTH_TOKEN`).

## Running

```bash
cargo run
```

Run the test suite:

```bash
cargo test
```

## Wiring Up Your Server Later

All UI components talk exclusively through the non-blocking `MessagingBackend` trait in `src/backend/mod.rs`:

```rust
pub trait MessagingBackend {
    fn send_command(&mut self, cmd: BackendCommand);
    fn poll_events(&mut self) -> Vec<BackendEvent>;
}
```

When your server is ready:
1. Add your transport dependency to `Cargo.toml` (e.g., `tokio` + `tokio-tungstenite` for WebSockets, `reqwest` for HTTP, `tonic` for gRPC, or raw TCP).
2. Implement the background worker inside `src/backend/remote.rs` using `std::sync::mpsc` channels to map `BackendCommand` -> network packets and incoming server frames -> `BackendEvent`.
3. Launch with `MESSAGING_MODE=remote MESSAGING_SERVER_URL=ws://... cargo run` (or switch modes in the in-app Settings modal).

No changes to `src/ui/` are needed.
