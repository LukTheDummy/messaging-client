pub mod chat;
pub mod media;
pub mod modals;
pub mod profile_panel;
pub mod rail;
pub mod search_panel;
pub mod sidebar;
pub mod theme;
pub mod widgets;

use std::time::Duration;

use egui::{CentralPanel, Context, Frame, Key, Margin, SidePanel, Stroke};

use crate::models::ServerConfig;
use crate::state::{ActiveModal, AppState};

/// Top-level `eframe::App` implementing the 4-pane Discord desktop layout for 1:1 DMs.
pub struct DiscordClientApp {
    pub state: AppState,
    theme_applied: bool,
}

impl DiscordClientApp {
    pub fn new(cc: &eframe::CreationContext<'_>, config: ServerConfig) -> Self {
        theme::apply_discord_theme(&cc.egui_ctx);
        Self {
            state: AppState::new(config),
            theme_applied: true,
        }
    }
}

impl eframe::App for DiscordClientApp {
    fn update(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        if !self.theme_applied {
            theme::apply_discord_theme(ctx);
            self.theme_applied = true;
        }

        // Global Ctrl+F shortcut opens/focuses the Discord search bar.
        if self.state.modal == ActiveModal::None {
            if ctx.input(|i| i.key_pressed(Key::F) && (i.modifiers.ctrl || i.modifiers.command)) {
                self.state.open_search(None);
            } else if self.state.search_panel_open
                && self.state.editing.is_none()
                && self.state.replying_to.is_none()
                && ctx.input(|i| i.key_pressed(Key::Escape))
            {
                self.state.close_search();
            }
        }

        // Poll asynchronous events from the active MessagingBackend and file picker.
        self.state.poll_backend();
        let picking_file = self.state.poll_profile_file_picker();

        // Keep animating smoothly while backend activity, typing indicators, or file dialogs are active.
        let active_typing = self
            .state
            .active_conversation()
            .is_some_and(|c| c.peer_typing);
        if self.state.has_pending_backend_activity() || active_typing || picking_file {
            ctx.request_repaint_after(Duration::from_millis(50));
        }

        // 1. Far-left 72px Navigation Rail (#1E1F22).
        SidePanel::left("discord_rail")
            .exact_width(72.0)
            .resizable(false)
            .frame(Frame::new().fill(theme::BG_RAIL).inner_margin(Margin::ZERO))
            .show(ctx, |ui| {
                rail::render_rail(ui, &mut self.state);
            });

        // 2. Left 240px Direct Messages Sidebar (#2B2D31).
        SidePanel::left("discord_dm_sidebar")
            .exact_width(240.0)
            .resizable(false)
            .frame(
                Frame::new()
                    .fill(theme::BG_SIDEBAR)
                    .inner_margin(Margin::ZERO),
            )
            .show(ctx, |ui| {
                sidebar::render_sidebar(ui, &mut self.state);
            });

        // 3. Right-hand Panel: Discord Search Results Drawer (330px) OR User Profile Panel (280px).
        if self.state.search_panel_open {
            SidePanel::right("discord_search_panel")
                .exact_width(330.0)
                .resizable(false)
                .frame(
                    Frame::new()
                        .fill(theme::BG_SIDEBAR)
                        .stroke(Stroke::new(1.0_f32, theme::DIVIDER_DARK))
                        .inner_margin(Margin::ZERO),
                )
                .show(ctx, |ui| {
                    search_panel::render_search_panel(ui, &mut self.state);
                });
        } else if self.state.show_profile_panel && self.state.active_conversation().is_some() {
            SidePanel::right("discord_profile_panel")
                .exact_width(280.0)
                .resizable(false)
                .frame(
                    Frame::new()
                        .fill(theme::BG_USER_PANEL)
                        .stroke(Stroke::new(1.0_f32, theme::DIVIDER_DARK))
                        .inner_margin(Margin::ZERO),
                )
                .show(ctx, |ui| {
                    profile_panel::render_profile_panel(ui, &mut self.state);
                });
        }

        // 4. Center Chat Feed + Composer (#313338).
        CentralPanel::default()
            .frame(Frame::new().fill(theme::BG_CHAT).inner_margin(Margin::ZERO))
            .show(ctx, |ui| {
                chat::render_chat(ui, &mut self.state);
            });

        // 5. Modals (New DM / Server Settings).
        modals::render_modals(ctx, &mut self.state);
    }
}
