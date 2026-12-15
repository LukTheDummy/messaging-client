use egui::{
    Align, Align2, Area, Color32, Context, CornerRadius, Frame, Id, Key, Layout, Margin, Order,
    Pos2, Rect, RichText, ScrollArea, Sense, Stroke, TextEdit, Ui, Vec2,
};
use messaging_protocol::MAX_BIO_LEN;

use crate::models::{BackendMode, ProfileImageTarget, Rgb};
use crate::state::{ActiveModal, AppState};
use crate::ui::{theme, widgets};

const AVATAR_SWATCHES: [Rgb; 8] = [
    Rgb(88, 101, 242),
    Rgb(59, 165, 93),
    Rgb(235, 69, 158),
    Rgb(250, 166, 26),
    Rgb(0, 176, 244),
    Rgb(237, 66, 69),
    Rgb(26, 188, 156),
    Rgb(155, 89, 182),
];

const BANNER_SWATCHES: [Rgb; 8] = [
    Rgb(64, 78, 237),
    Rgb(35, 118, 69),
    Rgb(168, 41, 110),
    Rgb(186, 117, 16),
    Rgb(16, 110, 158),
    Rgb(168, 39, 42),
    Rgb(28, 30, 38),
    Rgb(67, 73, 89),
];

/// Render any active modal dialog centered over a dimmed backdrop.
pub fn render_modals(ctx: &Context, state: &mut AppState) {
    if state.modal == ActiveModal::None {
        return;
    }

    let picking = state.is_picking_profile_image();
    if !picking && ctx.input(|i| i.key_pressed(Key::Escape)) {
        state.modal = ActiveModal::None;
        return;
    }

    // Dimmed full-screen backdrop.
    let screen = ctx.screen_rect();
    Area::new(Id::new("modal_backdrop"))
        .order(Order::Middle)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            let resp = ui.allocate_response(screen.size(), Sense::click());
            ui.painter()
                .rect_filled(screen, CornerRadius::ZERO, theme::BG_MODAL_BACKDROP);
            if resp.clicked() && !picking {
                state.modal = ActiveModal::None;
            }
        });

    match state.modal {
        ActiveModal::None => {}
        ActiveModal::NewDm => render_new_dm_modal(ctx, state),
        ActiveModal::ServerSettings => render_server_settings_modal(ctx, state),
        ActiveModal::EditProfile => render_edit_profile_modal(ctx, state),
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

fn render_edit_profile_modal(ctx: &Context, state: &mut AppState) {
    // Support dragging an image file directly onto the Edit Profile modal.
    let dropped_path = ctx.input(|i| {
        i.raw
            .dropped_files
            .first()
            .and_then(|f| f.path.clone())
    });
    if let Some(path) = dropped_path {
        if let Ok(bytes) = std::fs::read(&path) {
            state.apply_profile_image_bytes(ProfileImageTarget::Avatar, &bytes);
        }
    }

    let modal_w = (ctx.screen_rect().width() - 48.0).clamp(420.0, 668.0);
    let body_max_h = (ctx.screen_rect().height() - 180.0).max(240.0);
    let picking = state.is_picking_profile_image();

    Area::new(Id::new("edit_profile_modal"))
        .order(Order::Foreground)
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .show(ctx, |ui| {
            Frame::new()
                .fill(theme::BG_CHAT)
                .stroke(Stroke::new(1.0_f32, theme::DIVIDER_DARK))
                .corner_radius(CornerRadius::same(8))
                .inner_margin(Margin::same(22))
                .show(ui, |ui| {
                    ui.set_width(modal_w);

                    // Modal Header.
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            ui.label(
                                RichText::new("Edit User Profile")
                                    .color(theme::TEXT_PRIMARY)
                                    .strong()
                                    .size(18.0),
                            );
                            ui.label(
                                RichText::new("Customize how you appear in Direct Messages.")
                                    .color(theme::TEXT_MUTED)
                                    .size(12.5),
                            );
                        });
                        ui.with_layout(Layout::right_to_left(Align::TOP), |ui| {
                            if ui
                                .add_enabled(
                                    !picking,
                                    egui::Button::new(
                                        RichText::new("×")
                                            .color(theme::TEXT_SECONDARY)
                                            .size(20.0),
                                    )
                                    .frame(false),
                                )
                                .on_hover_text("Close (Esc)")
                                .clicked()
                            {
                                state.modal = ActiveModal::None;
                            }
                        });
                    });

                    ui.add_space(14.0);

                    ScrollArea::vertical()
                        .id_salt("edit_profile_body_scroll")
                        .max_height(body_max_h)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            let two_col = modal_w >= 610.0;
                            if two_col {
                                ui.horizontal_top(|ui| {
                                    ui.spacing_mut().item_spacing.x = 20.0;
                                    ui.allocate_ui_with_layout(
                                        Vec2::new(340.0, 0.0),
                                        Layout::top_down(Align::LEFT),
                                        |ui| {
                                            render_profile_form(ui, state, picking);
                                        },
                                    );
                                    ui.allocate_ui_with_layout(
                                        Vec2::new(268.0, 0.0),
                                        Layout::top_down(Align::LEFT),
                                        |ui| {
                                            render_profile_preview_card(ctx, ui, state);
                                        },
                                    );
                                });
                            } else {
                                render_profile_form(ui, state, picking);
                                ui.add_space(16.0);
                                render_profile_preview_card(ctx, ui, state);
                            }
                        });

                    if let Some(ref err) = state.profile_draft.error {
                        ui.add_space(8.0);
                        Frame::new()
                            .fill(Color32::from_rgb(0x47, 0x24, 0x28))
                            .corner_radius(CornerRadius::same(4))
                            .inner_margin(Margin::symmetric(10, 6))
                            .show(ui, |ui| {
                                ui.set_min_width(ui.available_width());
                                ui.label(RichText::new(err).color(theme::TEXT_PRIMARY).size(12.0));
                            });
                    }

                    ui.add_space(16.0);

                    // Footer Actions.
                    let dirty = state.is_profile_draft_dirty();
                    ui.horizontal(|ui| {
                        let reset_btn = egui::Button::new(
                            RichText::new("Reset")
                                .color(if dirty {
                                    theme::TEXT_NORMAL
                                } else {
                                    theme::TEXT_MUTED
                                })
                                .size(13.0),
                        )
                        .fill(Color32::TRANSPARENT)
                        .corner_radius(CornerRadius::same(4))
                        .min_size(Vec2::new(0.0, 32.0));
                        if ui.add_enabled(dirty && !picking, reset_btn).clicked() {
                            state.reset_profile_draft();
                        }

                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if widgets::blurple_button(ui, "Save Changes").clicked() {
                                state.save_profile_draft();
                            }
                            if ui
                                .add_enabled(
                                    !picking,
                                    egui::Button::new(
                                        RichText::new("Cancel")
                                            .color(theme::TEXT_NORMAL)
                                            .size(13.5),
                                    )
                                    .fill(theme::BG_SELECTED)
                                    .corner_radius(CornerRadius::same(4))
                                    .min_size(Vec2::new(0.0, 32.0)),
                                )
                                .clicked()
                            {
                                state.modal = ActiveModal::None;
                            }
                        });
                    });
                });
        });
}

fn render_profile_form(ui: &mut Ui, state: &mut AppState, picking: bool) {
    ui.label(
        RichText::new("DISPLAY NAME")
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
                TextEdit::singleline(&mut state.profile_draft.display_name)
                    .hint_text("Your display name")
                    .frame(false)
                    .desired_width(f32::INFINITY),
            );
        });

    ui.add_space(12.0);

    ui.label(
        RichText::new("CUSTOM STATUS")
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
                TextEdit::singleline(&mut state.profile_draft.status_text)
                    .hint_text("What are you up to?")
                    .frame(false)
                    .desired_width(f32::INFINITY),
            );
        });

    ui.add_space(14.0);

    // Profile Picture section.
    ui.label(
        RichText::new("PROFILE PICTURE")
            .color(theme::TEXT_SECONDARY)
            .strong()
            .size(11.0),
    );
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        let change_label = if picking {
            "Choosing..."
        } else {
            "Change Avatar"
        };
        let change_btn = egui::Button::new(
            RichText::new(change_label)
                .color(Color32::WHITE)
                .strong()
                .size(12.5),
        )
        .fill(theme::BLURPLE)
        .corner_radius(CornerRadius::same(4))
        .min_size(Vec2::new(0.0, 28.0));
        if ui.add_enabled(!picking, change_btn).clicked() {
            state.start_profile_image_pick(ProfileImageTarget::Avatar);
        }

        if state.profile_draft.avatar_image.is_some() {
            let remove_btn = egui::Button::new(
                RichText::new("Remove Avatar")
                    .color(theme::TEXT_NORMAL)
                    .size(12.5),
            )
            .fill(theme::BG_SELECTED)
            .corner_radius(CornerRadius::same(4))
            .min_size(Vec2::new(0.0, 28.0));
            if ui.add(remove_btn).clicked() {
                state.profile_draft.avatar_image = None;
            }
        }
    });
    ui.add_space(6.0);
    render_color_swatches(
        ui,
        "avatar_color",
        &AVATAR_SWATCHES,
        &mut state.profile_draft.avatar_color,
    );

    ui.add_space(14.0);

    // Profile Banner section.
    ui.label(
        RichText::new("PROFILE BANNER")
            .color(theme::TEXT_SECONDARY)
            .strong()
            .size(11.0),
    );
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        let change_label = if picking {
            "Choosing..."
        } else {
            "Change Banner"
        };
        let change_btn = egui::Button::new(
            RichText::new(change_label)
                .color(Color32::WHITE)
                .strong()
                .size(12.5),
        )
        .fill(theme::BLURPLE)
        .corner_radius(CornerRadius::same(4))
        .min_size(Vec2::new(0.0, 28.0));
        if ui.add_enabled(!picking, change_btn).clicked() {
            state.start_profile_image_pick(ProfileImageTarget::Banner);
        }

        if state.profile_draft.banner_image.is_some() {
            let remove_btn = egui::Button::new(
                RichText::new("Remove Banner")
                    .color(theme::TEXT_NORMAL)
                    .size(12.5),
            )
            .fill(theme::BG_SELECTED)
            .corner_radius(CornerRadius::same(4))
            .min_size(Vec2::new(0.0, 28.0));
            if ui.add(remove_btn).clicked() {
                state.profile_draft.banner_image = None;
            }
        }
    });
    ui.add_space(6.0);
    render_color_swatches(
        ui,
        "banner_color",
        &BANNER_SWATCHES,
        &mut state.profile_draft.banner_color,
    );

    ui.add_space(14.0);

    // About Me (Bio).
    let bio_len = state.profile_draft.about_me.chars().count();
    ui.horizontal(|ui| {
        ui.label(
            RichText::new("ABOUT ME")
                .color(theme::TEXT_SECONDARY)
                .strong()
                .size(11.0),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let counter_col = if bio_len >= MAX_BIO_LEN {
                theme::WARN_AMBER
            } else {
                theme::TEXT_MUTED
            };
            ui.label(
                RichText::new(format!("{} / {}", bio_len, MAX_BIO_LEN))
                    .color(counter_col)
                    .size(11.0),
            );
        });
    });
    ui.add_space(4.0);
    Frame::new()
        .fill(theme::BG_RAIL)
        .corner_radius(CornerRadius::same(4))
        .inner_margin(Margin::symmetric(10, 7))
        .show(ui, |ui| {
            ui.add(
                TextEdit::multiline(&mut state.profile_draft.about_me)
                    .hint_text("Tell people a bit about yourself...")
                    .frame(false)
                    .desired_rows(4)
                    .desired_width(f32::INFINITY),
            );
        });
    if state.profile_draft.about_me.chars().count() > MAX_BIO_LEN {
        state.profile_draft.about_me = state
            .profile_draft
            .about_me
            .chars()
            .take(MAX_BIO_LEN)
            .collect();
    }
}

fn render_color_swatches(ui: &mut Ui, id_prefix: &str, swatches: &[Rgb], color: &mut Rgb) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        for (idx, swatch) in swatches.iter().enumerate() {
            let (rect, resp) = ui.allocate_exact_size(Vec2::splat(22.0), Sense::click());
            let selected = *color == *swatch;
            let p = ui.painter();
            p.circle_filled(rect.center(), 9.0, swatch.to_color32());
            if selected {
                p.circle_stroke(rect.center(), 10.5, Stroke::new(2.0_f32, Color32::WHITE));
            } else if resp.hovered() {
                p.circle_stroke(
                    rect.center(),
                    10.0,
                    Stroke::new(1.5_f32, theme::TEXT_SECONDARY),
                );
            }
            if resp
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
            {
                *color = *swatch;
            }
            let _ = (id_prefix, idx);
        }

        let mut srgb = [color.0, color.1, color.2];
        if ui
            .push_id(id_prefix, |ui| ui.color_edit_button_srgb(&mut srgb))
            .inner
            .changed()
        {
            *color = Rgb(srgb[0], srgb[1], srgb[2]);
        }
    });
}

fn render_profile_preview_card(ctx: &Context, ui: &mut Ui, state: &AppState) {
    let draft = &state.profile_draft;
    let user = &state.current_user;

    let preview_name = if draft.display_name.trim().is_empty() {
        "You"
    } else {
        draft.display_name.trim()
    };
    let preview_initials = compute_initials(preview_name);
    let preview_status = draft.status_text.trim();
    let preview_bio = draft.about_me.trim();

    ui.label(
        RichText::new("PREVIEW")
            .color(theme::TEXT_SECONDARY)
            .strong()
            .size(11.0),
    );
    ui.add_space(6.0);

    Frame::new()
        .fill(theme::BG_USER_PANEL)
        .stroke(Stroke::new(1.0_f32, theme::DIVIDER_DARK))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::ZERO)
        .show(ui, |ui| {
            let card_w = ui.available_width().max(200.0);

            // 1. Live Banner + Overlapping Avatar.
            let (banner_rect, _) =
                ui.allocate_exact_size(Vec2::new(card_w, 96.0), Sense::hover());
            let painter = ui.painter();
            widgets::paint_banner(
                ctx,
                painter,
                banner_rect,
                CornerRadius {
                    nw: 8,
                    ne: 8,
                    sw: 0,
                    se: 0,
                },
                draft.banner_color.to_color32(),
                draft.banner_image.as_deref(),
            );

            let avatar_radius = 36.0;
            let avatar_center = Pos2::new(banner_rect.left() + 52.0, banner_rect.bottom());
            let avatar_rect =
                Rect::from_center_size(avatar_center, Vec2::splat(avatar_radius * 2.0));
            painter.circle_filled(avatar_center, avatar_radius + 6.0, theme::BG_USER_PANEL);
            widgets::paint_avatar_in_rect(
                ctx,
                painter,
                avatar_rect,
                &preview_initials,
                draft.avatar_color.to_color32(),
                draft.avatar_image.as_deref(),
                Some(user.presence),
                theme::BG_USER_PANEL,
            );

            ui.add_space(avatar_radius + 12.0);

            // 2. Inner dark profile card (#111214).
            Frame::new()
                .inner_margin(Margin {
                    left: 12,
                    right: 12,
                    top: 0,
                    bottom: 12,
                })
                .show(ui, |ui| {
                    Frame::new()
                        .fill(theme::BG_PROFILE_CARD)
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::same(12))
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());

                            ui.label(
                                RichText::new(preview_name)
                                    .color(theme::TEXT_PRIMARY)
                                    .strong()
                                    .size(16.5),
                            );
                            ui.label(
                                RichText::new(format!("@{}", user.handle))
                                    .color(theme::TEXT_SECONDARY)
                                    .size(12.5),
                            );

                            if !preview_status.is_empty() {
                                ui.add_space(5.0);
                                ui.label(
                                    RichText::new(preview_status)
                                        .color(theme::TEXT_NORMAL)
                                        .size(12.0),
                                );
                            }

                            ui.add_space(8.0);
                            let (div_rect, _) = ui.allocate_exact_size(
                                Vec2::new(ui.available_width(), 1.0),
                                Sense::hover(),
                            );
                            ui.painter().rect_filled(
                                div_rect,
                                CornerRadius::ZERO,
                                theme::BG_SIDEBAR,
                            );
                            ui.add_space(8.0);

                            ui.label(
                                RichText::new("ABOUT ME")
                                    .color(theme::TEXT_PRIMARY)
                                    .strong()
                                    .size(10.5),
                            );
                            ui.add_space(3.0);
                            ui.label(
                                RichText::new(if preview_bio.is_empty() {
                                    "No bio set yet."
                                } else {
                                    preview_bio
                                })
                                .color(if preview_bio.is_empty() {
                                    theme::TEXT_MUTED
                                } else {
                                    theme::TEXT_NORMAL
                                })
                                .size(12.0),
                            );

                            ui.add_space(10.0);

                            ui.label(
                                RichText::new("MEMBER SINCE")
                                    .color(theme::TEXT_PRIMARY)
                                    .strong()
                                    .size(10.5),
                            );
                            ui.add_space(3.0);
                            ui.label(
                                RichText::new(&user.member_since)
                                    .color(theme::TEXT_NORMAL)
                                    .size(12.0),
                            );
                        });
                });
        });
}

fn compute_initials(display_name: &str) -> String {
    let parts: Vec<&str> = display_name.split_whitespace().collect();
    match parts.as_slice() {
        [] => "?".to_string(),
        [single] => single.chars().take(2).collect::<String>().to_uppercase(),
        [first, second, ..] => {
            let mut out = String::new();
            if let Some(c) = first.chars().next() {
                out.push(c);
            }
            if let Some(c) = second.chars().next() {
                out.push(c);
            }
            out.to_uppercase()
        }
    }
}

