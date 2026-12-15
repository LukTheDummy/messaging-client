use egui::{
    Align, Align2, Area, Context, CornerRadius, Frame, Id, Key, Layout, Margin, Order, RichText,
    Stroke, TextEdit, Vec2,
};

use crate::models::BackendMode;
use crate::state::{ActiveModal, AppState};
use crate::ui::{theme, widgets};

/// Render any active modal dialog centered over a dimmed backdrop.
pub fn render_modals(ctx: &Context, state: &mut AppState) {
    if state.modal == ActiveModal::None {
        return;
    }

    if ctx.input(|i| i.key_pressed(Key::Escape)) {
        state.modal = ActiveModal::None;
        return;
    }

    // Dimmed full-screen backdrop.
    let screen = ctx.screen_rect();
    Area::new(Id::new("modal_backdrop"))
        .order(Order::Middle)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            let resp = ui.allocate_response(screen.size(), egui::Sense::click());
            ui.painter()
                .rect_filled(screen, CornerRadius::ZERO, theme::BG_MODAL_BACKDROP);
            if resp.clicked() {
                state.modal = ActiveModal::None;
            }
        });

    match state.modal {
        ActiveModal::None => {}
        ActiveModal::NewDm => render_new_dm_modal(ctx, state),
        ActiveModal::ServerSettings => render_server_settings_modal(ctx, state),
    }
}

fn render_new_dm_modal(ctx: &Context, state: &mut AppState) {
    Area::new(Id::new("new_dm_modal"))
        .order(Order::Foreground)
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .show(ctx, |ui| {
            Frame::new()
                .fill(theme::BG_CHAT)
                .stroke(Stroke::new(1.0_f32, theme::DIVIDER_DARK))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::same(22))
                .show(ui, |ui| {
                    ui.set_width(390.0);

                    ui.label(
                        RichText::new("Start a New 1:1 Direct Message")
                            .color(theme::TEXT_PRIMARY)
                            .strong()
                            .size(18.0),
                    );
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new("Enter a username handle to open a private conversation.")
                            .color(theme::TEXT_MUTED)
                            .size(13.0),
                    );

                    ui.add_space(16.0);

                    ui.label(
                        RichText::new("USERNAME HANDLE *")
                            .color(theme::TEXT_SECONDARY)
                            .strong()
                            .size(11.0),
                    );
                    ui.add_space(4.0);
                    let handle_resp = Frame::new()
                        .fill(theme::BG_RAIL)
                        .corner_radius(CornerRadius::same(4))
                        .inner_margin(Margin::symmetric(10, 8))
                        .show(ui, |ui| {
                            ui.add(
                                TextEdit::singleline(&mut state.new_dm_handle)
                                    .hint_text("@username")
                                    .frame(false)
                                    .desired_width(f32::INFINITY),
                            )
                        })
                        .inner;

                    ui.add_space(12.0);

                    ui.label(
                        RichText::new("DISPLAY NAME (OPTIONAL)")
                            .color(theme::TEXT_SECONDARY)
                            .strong()
                            .size(11.0),
                    );
                    ui.add_space(4.0);
                    Frame::new()
                        .fill(theme::BG_RAIL)
                        .corner_radius(CornerRadius::same(4))
                        .inner_margin(Margin::symmetric(10, 8))
                        .show(ui, |ui| {
                            ui.add(
                                TextEdit::singleline(&mut state.new_dm_display_name)
                                    .hint_text("e.g. Jordan Kim")
                                    .frame(false)
                                    .desired_width(f32::INFINITY),
                            );
                        });

                    ui.add_space(20.0);

                    let submit_enter =
                        handle_resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    let mut submit = submit_enter;

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if widgets::blurple_button(ui, "Start DM").clicked() {
                            submit = true;
                        }
                        if widgets::secondary_button(ui, "Cancel").clicked() {
                            state.modal = ActiveModal::None;
                        }
                    });

                    if submit {
                        let handle = state.new_dm_handle.clone();
                        let display = if state.new_dm_display_name.trim().is_empty() {
                            None
                        } else {
                            Some(state.new_dm_display_name.clone())
                        };
                        state.start_new_dm(handle, display);
                    }
                });
        });
}

fn render_server_settings_modal(ctx: &Context, state: &mut AppState) {
    Area::new(Id::new("server_settings_modal"))
        .order(Order::Foreground)
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .show(ctx, |ui| {
            Frame::new()
                .fill(theme::BG_CHAT)
                .stroke(Stroke::new(1.0_f32, theme::DIVIDER_DARK))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::same(22))
                .show(ui, |ui| {
                    ui.set_width(450.0);

                    ui.label(
                        RichText::new("Server & Client Settings")
                            .color(theme::TEXT_PRIMARY)
                            .strong()
                            .size(18.0),
                    );
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(
                            "Test the UI in Local Demo Mode now, then switch to Remote Server once your backend is ready.",
                        )
                        .color(theme::TEXT_MUTED)
                        .size(12.5),
                    );

                    ui.add_space(16.0);

                    // Transport Mode Selector.
                    ui.label(
                        RichText::new("BACKEND MODE")
                            .color(theme::TEXT_SECONDARY)
                            .strong()
                            .size(11.0),
                    );
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.selectable_value(
                            &mut state.settings_draft.mode,
                            BackendMode::Mock,
                            "Local Demo Mode (Mock)",
                        );
                        ui.selectable_value(
                            &mut state.settings_draft.mode,
                            BackendMode::Remote,
                            "Remote Server (Custom)",
                        );
                    });

                    ui.add_space(14.0);

                    // Local Profile fields.
                    ui.label(
                        RichText::new("YOUR DISPLAY NAME")
                            .color(theme::TEXT_SECONDARY)
                            .strong()
                            .size(11.0),
                    );
                    ui.add_space(4.0);
                    Frame::new()
                        .fill(theme::BG_RAIL)
                        .corner_radius(CornerRadius::same(4))
                        .inner_margin(Margin::symmetric(10, 7))
                        .show(ui, |ui| {
                            ui.add(
                                TextEdit::singleline(&mut state.settings_draft.display_name)
                                    .frame(false)
                                    .desired_width(f32::INFINITY),
                            );
                        });

                    ui.add_space(10.0);

                    ui.label(
                        RichText::new("YOUR HANDLE")
                            .color(theme::TEXT_SECONDARY)
                            .strong()
                            .size(11.0),
                    );
                    ui.add_space(4.0);
                    Frame::new()
                        .fill(theme::BG_RAIL)
                        .corner_radius(CornerRadius::same(4))
                        .inner_margin(Margin::symmetric(10, 7))
                        .show(ui, |ui| {
                            ui.add(
                                TextEdit::singleline(&mut state.settings_draft.handle)
                                    .frame(false)
                                    .desired_width(f32::INFINITY),
                            );
                        });

                    ui.add_space(14.0);

                    // Remote server connection details.
                    ui.label(
                        RichText::new("SERVER URL")
                            .color(theme::TEXT_SECONDARY)
                            .strong()
                            .size(11.0),
                    );
                    ui.add_space(4.0);
                    Frame::new()
                        .fill(theme::BG_RAIL)
                        .corner_radius(CornerRadius::same(4))
                        .inner_margin(Margin::symmetric(10, 7))
                        .show(ui, |ui| {
                            ui.add(
                                TextEdit::singleline(&mut state.settings_draft.server_url)
                                    .hint_text("ws://127.0.0.1:8080/ws")
                                    .frame(false)
                                    .desired_width(f32::INFINITY),
                            );
                        });

                    ui.add_space(10.0);

                    ui.label(
                        RichText::new("AUTH TOKEN (OPTIONAL)")
                            .color(theme::TEXT_SECONDARY)
                            .strong()
                            .size(11.0),
                    );
                    ui.add_space(4.0);
                    Frame::new()
                        .fill(theme::BG_RAIL)
                        .corner_radius(CornerRadius::same(4))
                        .inner_margin(Margin::symmetric(10, 7))
                        .show(ui, |ui| {
                            ui.add(
                                TextEdit::singleline(&mut state.settings_draft.auth_token)
                                    .password(true)
                                    .hint_text("Bearer token or session secret")
                                    .frame(false)
                                    .desired_width(f32::INFINITY),
                            );
                        });

                    if state.settings_draft.mode == BackendMode::Remote {
                        ui.add_space(10.0);
                        Frame::new()
                            .fill(theme::BG_SIDEBAR)
                            .corner_radius(CornerRadius::same(6))
                            .inner_margin(Margin::same(10))
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new(
                                        "Ready to integrate: implement your server protocol inside src/backend/remote.rs (MessagingBackend trait) without modifying any UI code.",
                                    )
                                    .color(theme::TEXT_SECONDARY)
                                    .size(12.0),
                                );
                            });
                    }

                    ui.add_space(20.0);

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if widgets::blurple_button(ui, "Save & Apply").clicked() {
                            state.apply_server_settings();
                        }
                        if widgets::secondary_button(ui, "Cancel").clicked() {
                            state.modal = ActiveModal::None;
                        }
                    });
                });
        });
}
