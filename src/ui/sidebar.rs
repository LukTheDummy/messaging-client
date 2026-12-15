use egui::{Align, CornerRadius, Frame, Layout, Margin, Pos2, Rect, RichText, ScrollArea, Sense, Stroke, TextEdit, Ui, Vec2};

use crate::models::{ConnectionState, ConversationId, Presence};
use crate::state::{truncate_preview, ActiveModal, AppState};
use crate::ui::{theme, widgets};

/// Left 240px Discord Direct Messages sidebar (`#2B2D31`) with a pinned bottom User Bar (`#232428`).
pub fn render_sidebar(ui: &mut Ui, state: &mut AppState) {
    // Top 48px search header (aligned horizontally with the chat header bar).
    Frame::new()
        .fill(theme::BG_SIDEBAR)
        .inner_margin(Margin::symmetric(10, 9))
        .show(ui, |ui| {
            ui.set_min_height(30.0);
            Frame::new()
                .fill(theme::BG_RAIL)
                .corner_radius(CornerRadius::same(4))
                .inner_margin(Margin::symmetric(8, 5))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.add(
                            TextEdit::singleline(&mut state.dm_search)
                                .hint_text(
                                    RichText::new("Find or start a conversation")
                                        .color(theme::TEXT_MUTED)
                                        .size(12.5),
                                )
                                .frame(false)
                                .desired_width(f32::INFINITY),
                        );
                        if !state.dm_search.is_empty()
                            && ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("×").color(theme::TEXT_MUTED).size(14.0),
                                    )
                                    .frame(false),
                                )
                                .clicked()
                        {
                            state.dm_search.clear();
                        }
                    });
                });
        });

    // Crisp 1px header bottom separator.
    let (sep_rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
    ui.painter()
        .rect_filled(sep_rect, CornerRadius::ZERO, theme::DIVIDER_DARK);

    // Reserve 58px at bottom for the pinned User Profile Bar.
    let list_height = (ui.available_height() - 58.0).max(80.0);

    ui.allocate_ui_with_layout(
        Vec2::new(ui.available_width(), list_height),
        Layout::top_down(Align::LEFT),
        |ui| {
            ui.add_space(10.0);

            // "DIRECT MESSAGES" header + "+" button.
            ui.horizontal(|ui| {
                ui.add_space(14.0);
                ui.label(
                    RichText::new("DIRECT MESSAGES")
                        .color(theme::TEXT_MUTED)
                        .strong()
                        .size(11.0),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.add_space(12.0);
                    let plus_btn = ui
                        .add(
                            egui::Button::new(
                                RichText::new("+")
                                    .color(theme::TEXT_SECONDARY)
                                    .strong()
                                    .size(16.0),
                            )
                            .frame(false),
                        )
                        .on_hover_text("Create DM");
                    if plus_btn.clicked() {
                        state.modal = ActiveModal::NewDm;
                    }
                });
            });

            ui.add_space(4.0);

            let query = state.dm_search.trim().to_lowercase();
            let active_id = state.active_conversation_id.clone();

            let mut selected_to_open: Option<ConversationId> = None;
            let mut to_close: Option<ConversationId> = None;

            ScrollArea::vertical()
                .id_salt("dm_sidebar_scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let mut visible_count = 0usize;

                    for conv in &state.conversations {
                        if !query.is_empty() {
                            let matches_name = conv.peer.display_name.to_lowercase().contains(&query);
                            let matches_handle = conv.peer.handle.to_lowercase().contains(&query);
                            if !matches_name && !matches_handle {
                                continue;
                            }
                        }
                        visible_count += 1;

                        let is_selected = active_id.as_ref() == Some(&conv.id);
                        let row_width = (ui.available_width() - 16.0).max(40.0);

                        ui.horizontal(|ui| {
                            ui.add_space(8.0);
                            let (row_rect, row_resp) =
                                ui.allocate_exact_size(Vec2::new(row_width, 44.0), Sense::click());
                            let hovered = row_resp.hovered();

                            let row_bg = if is_selected {
                                theme::BG_SELECTED
                            } else if hovered {
                                theme::BG_HOVER
                            } else {
                                theme::BG_SIDEBAR
                            };

                            let ctx = ui.ctx().clone();
                            let painter = ui.painter();
                            if is_selected || hovered {
                                painter.rect_filled(row_rect, CornerRadius::same(4), row_bg);
                            }

                            // Avatar + presence badge.
                            let avatar_center = Pos2::new(row_rect.left() + 24.0, row_rect.center().y);
                            let avatar_rect = Rect::from_center_size(avatar_center, Vec2::splat(32.0));
                            widgets::paint_avatar_in_rect(
                                &ctx,
                                painter,
                                avatar_rect,
                                &conv.peer.initials(),
                                conv.peer.avatar_color.to_color32(),
                                conv.peer.avatar_image.as_deref(),
                                Some(conv.peer.presence),
                                row_bg,
                            );

                            // Name + subtitle (typing / status / last message).
                            let text_left = row_rect.left() + 50.0;
                            let text_right = row_rect.right() - 28.0;
                            let name_color = if is_selected || conv.unread_count > 0 {
                                theme::TEXT_PRIMARY
                            } else if hovered {
                                theme::TEXT_NORMAL
                            } else {
                                theme::TEXT_MUTED
                            };

                            let name_text = truncate_preview(&conv.peer.display_name, 18);
                            let subtitle = if conv.peer_typing {
                                Some(("typing...".to_string(), theme::STATUS_ONLINE))
                            } else if let Some(ref st) = conv.peer.status_text {
                                Some((truncate_preview(st, 22), theme::TEXT_MUTED))
                            } else if let Some(last) = conv.last_message() {
                                Some((truncate_preview(&last.content, 22), theme::TEXT_MUTED))
                            } else {
                                None
                            };

                            let clip = Rect::from_min_max(
                                Pos2::new(text_left, row_rect.top()),
                                Pos2::new(text_right, row_rect.bottom()),
                            );
                            let text_painter = painter.with_clip_rect(clip);

                            if let Some((sub_str, sub_color)) = subtitle {
                                text_painter.text(
                                    Pos2::new(text_left, row_rect.top() + 14.0),
                                    egui::Align2::LEFT_CENTER,
                                    name_text,
                                    egui::FontId::proportional(14.0),
                                    name_color,
                                );
                                text_painter.text(
                                    Pos2::new(text_left, row_rect.top() + 31.0),
                                    egui::Align2::LEFT_CENTER,
                                    sub_str,
                                    egui::FontId::proportional(11.5),
                                    sub_color,
                                );
                            } else {
                                text_painter.text(
                                    Pos2::new(text_left, row_rect.center().y),
                                    egui::Align2::LEFT_CENTER,
                                    name_text,
                                    egui::FontId::proportional(14.0),
                                    name_color,
                                );
                            }

                            // Right side: unread badge or hover "×" close button.
                            let close_rect = Rect::from_center_size(
                                Pos2::new(row_rect.right() - 14.0, row_rect.center().y),
                                Vec2::splat(20.0),
                            );
                            let close_resp = ui.interact(
                                close_rect,
                                ui.id().with(("close_dm", &conv.id.0)),
                                Sense::click(),
                            );

                            let mut close_clicked = false;
                            if conv.unread_count > 0 && !hovered && !close_resp.hovered() {
                                widgets::paint_unread_badge(
                                    painter,
                                    close_rect.center(),
                                    conv.unread_count,
                                    None,
                                );
                            } else if hovered || close_resp.hovered() {
                                let x_color = if close_resp.hovered() {
                                    theme::TEXT_PRIMARY
                                } else {
                                    theme::TEXT_MUTED
                                };
                                painter.text(
                                    close_rect.center(),
                                    egui::Align2::CENTER_CENTER,
                                    "×",
                                    egui::FontId::proportional(16.0),
                                    x_color,
                                );
                                if close_resp.on_hover_text("Close DM").clicked() {
                                    close_clicked = true;
                                    to_close = Some(conv.id.clone());
                                }
                            }

                            if row_resp.clicked() && !close_clicked {
                                selected_to_open = Some(conv.id.clone());
                            }
                        });
                    }

                    if visible_count == 0 {
                        ui.add_space(24.0);
                        ui.vertical_centered(|ui| {
                            ui.label(
                                RichText::new(if query.is_empty() {
                                    "No direct messages yet."
                                } else {
                                    "No matching conversations."
                                })
                                .color(theme::TEXT_MUTED)
                                .size(12.5),
                            );
                            ui.add_space(6.0);
                            if widgets::secondary_button(ui, "+ Start a DM").clicked() {
                                state.modal = ActiveModal::NewDm;
                            }
                        });
                    }
                });

            if let Some(id) = selected_to_open {
                state.select_conversation(id);
            }
            if let Some(id) = to_close {
                state.close_conversation(&id);
            }
        },
    );

    // Bottom pinned User Bar (#232428).
    let (user_sep, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
    ui.painter()
        .rect_filled(user_sep, CornerRadius::ZERO, theme::DIVIDER_DARK);

    Frame::new()
        .fill(theme::BG_USER_PANEL)
        .inner_margin(Margin::symmetric(8, 8))
        .show(ui, |ui| {
            ui.set_min_height(38.0);
            ui.horizontal(|ui| {
                // Local user avatar + presence switcher popup.
                let avatar_resp = widgets::draw_avatar(
                    ui,
                    32.0,
                    &state.current_user.initials(),
                    state.current_user.avatar_color.to_color32(),
                    state.current_user.avatar_image.as_deref(),
                    Some(state.current_user.presence),
                    theme::BG_USER_PANEL,
                )
                .on_hover_text("Click to change status");

                let popup_id = ui.make_persistent_id("self_presence_popup");
                if avatar_resp.clicked() {
                    ui.memory_mut(|mem| mem.toggle_popup(popup_id));
                }

                let mut open_edit_profile = false;
                egui::popup_above_or_below_widget(
                    ui,
                    popup_id,
                    &avatar_resp,
                    egui::AboveOrBelow::Above,
                    egui::PopupCloseBehavior::CloseOnClick,
                    |ui| {
                        ui.set_min_width(168.0);
                        ui.label(
                            RichText::new("SET STATUS")
                                .color(theme::TEXT_MUTED)
                                .strong()
                                .size(10.5),
                        );
                        ui.add_space(4.0);
                        for presence in Presence::all() {
                            let is_curr = state.current_user.presence == presence;
                            ui.horizontal(|ui| {
                                let (dot_rect, _) =
                                    ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
                                widgets::paint_presence_dot(
                                    ui.painter(),
                                    dot_rect.center(),
                                    4.5,
                                    presence,
                                    theme::BG_SIDEBAR,
                                );
                                let resp = ui.selectable_label(is_curr, presence.label());
                                if resp.clicked() {
                                    state.set_presence(presence);
                                }
                            });
                        }
                        ui.separator();
                        if ui.button("Edit Profile").clicked() {
                            open_edit_profile = true;
                        }
                    },
                );

                // Clickable display name + status/handle -> opens Edit Profile modal.
                let name_w = (ui.available_width() - 36.0).max(60.0);
                let (name_rect, name_resp) =
                    ui.allocate_exact_size(Vec2::new(name_w, 36.0), Sense::click());
                if ui.is_rect_visible(name_rect) {
                    let p = ui.painter();
                    if name_resp.hovered() {
                        p.rect_filled(name_rect, CornerRadius::same(4), theme::BG_HOVER);
                    }
                    let sub = if let Some(st) = state
                        .current_user
                        .status_text
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        st.to_string()
                    } else {
                        match &state.connection {
                            ConnectionState::MockLocal => {
                                format!("@{} · Demo", state.current_user.handle)
                            }
                            ConnectionState::Connected { .. } => {
                                format!("@{}", state.current_user.handle)
                            }
                            ConnectionState::Connecting => "Connecting...".to_string(),
                            ConnectionState::Disconnected { .. } => "Server offline".to_string(),
                        }
                    };

                    let clip = Rect::from_min_max(
                        Pos2::new(name_rect.left() + 4.0, name_rect.top()),
                        Pos2::new((name_rect.right() - 4.0).max(name_rect.left() + 10.0), name_rect.bottom()),
                    );
                    let tp = p.with_clip_rect(clip);
                    tp.text(
                        Pos2::new(name_rect.left() + 4.0, name_rect.top() + 11.0),
                        egui::Align2::LEFT_CENTER,
                        truncate_preview(&state.current_user.display_name, 16),
                        egui::FontId::proportional(13.0),
                        theme::TEXT_PRIMARY,
                    );
                    tp.text(
                        Pos2::new(name_rect.left() + 4.0, name_rect.top() + 26.0),
                        egui::Align2::LEFT_CENTER,
                        truncate_preview(&sub, 20),
                        egui::FontId::proportional(11.0),
                        theme::TEXT_MUTED,
                    );
                }
                if name_resp
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text("Click to customize profile")
                    .clicked()
                    || open_edit_profile
                {
                    state.open_edit_profile_modal();
                }

                // Right-aligned settings gear button.
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let (gear_rect, gear_resp) =
                        ui.allocate_exact_size(Vec2::splat(30.0), Sense::click());
                    if gear_resp.hovered() {
                        ui.painter()
                            .rect_filled(gear_rect, CornerRadius::same(4), theme::BG_HOVER);
                    }
                    let icon_col = if gear_resp.hovered() {
                        theme::TEXT_PRIMARY
                    } else {
                        theme::TEXT_SECONDARY
                    };
                    // Crisp painted gear/sliders mark so it never depends on platform emoji fonts.
                    let c = gear_rect.center();
                    let p = ui.painter();
                    p.circle_stroke(c, 5.5, Stroke::new(2.0_f32, icon_col));
                    p.circle_filled(c, 2.0, theme::BG_USER_PANEL);
                    for i in 0..8 {
                        let angle = (i as f32) * std::f32::consts::FRAC_PI_4;
                        let p1 = Pos2::new(c.x + angle.cos() * 6.0, c.y + angle.sin() * 6.0);
                        let p2 = Pos2::new(c.x + angle.cos() * 8.5, c.y + angle.sin() * 8.5);
                        p.line_segment([p1, p2], Stroke::new(2.0_f32, icon_col));
                    }

                    if gear_resp
                        .on_hover_text("Server & Client Settings")
                        .clicked()
                    {
                        state.open_settings_modal();
                    }
                });
            });
        });
}
