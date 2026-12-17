#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use messaging_client::models::ServerConfig;
use messaging_client::ui::DiscordClientApp;

fn main() -> eframe::Result<()> {
    // Allow pre-configuring server URL, auth token, and identity via environment variables.
    let mut config = ServerConfig::default();
    if let Ok(url) = std::env::var("MESSAGING_SERVER_URL") {
        if !url.trim().is_empty() {
            config.server_url = url;
        }
    }
    if let Ok(token) = std::env::var("MESSAGING_AUTH_TOKEN") {
        config.auth_token = token;
    }
    if let Ok(handle) = std::env::var("MESSAGING_HANDLE") {
        if !handle.trim().is_empty() {
            config.handle = handle;
        }
    }
    if let Ok(display_name) = std::env::var("MESSAGING_DISPLAY_NAME") {
        if !display_name.trim().is_empty() {
            config.display_name = display_name;
        }
    }

    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Relay — Direct Messages")
            .with_inner_size([1240.0, 780.0])
            .with_min_inner_size([860.0, 560.0]),
        ..Default::default()
    };

    eframe::run_native(
        "Relay — Direct Messages",
        native_options,
        Box::new(move |cc| Ok(Box::new(DiscordClientApp::new(cc, config)))),
    )
}
