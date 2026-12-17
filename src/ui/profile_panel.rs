use egui::{CornerRadius, Frame, Margin, Pos2, RichText, ScrollArea, Sense, TextEdit, Ui, Vec2};

use crate::state::AppState;
use crate::ui::{theme, widgets};

/// Collapsible right-hand 280px Discord User Profile panel (`#232428`).
pub fn render_profile_panel(ui: &mut Ui, state: &mut AppState) {
    let Some(conv_snapshot) = state.active_conversation().cloned() else {
        return;
    };
    let peer = &conv_snapshot.peer;
    let msg_count = conv_snapshot.messages.len();
    let conn_label = state.connection.label().to_string();

    let mut note_to_save: Option<(crate::models::ConversationId, String)> = None;
    ScrollArea::vertical()
        .id_salt("profile_panel_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            // 1. Colored/photo profile banner (96px tall) + overlapping circular avatar with dark cutout ring.
            let banner_width = ui.available_width();
            let (banner_rect, _) =
                ui.allocate_exact_size(Vec2::new(banner_width, 96.0), Sense::hover());
            let ctx = ui.ctx().clone();
            let painter = ui.painter();
            widgets::paint_banner(
                &ctx,
                painter,
                banner_rect,
                CornerRadius::ZERO,
                peer.banner_color.to_color32(),
                peer.banner_image.as_deref(),
            );

            let avatar_radius = 38.0;
            let avatar_center = Pos2::new(banner_rect.left() + 56.0, banner_rect.bottom());
            let avatar_rect = egui::Rect::from_center_size(
                avatar_center,
                Vec2::splat(avatar_radius * 2.0),
            );

            // Thick cutout border around avatar matching #232428 background.
            painter.circle_filled(avatar_center, avatar_radius + 6.0, theme::BG_USER_PANEL);
            widgets::paint_avatar_in_rect(
                &ctx,
                painter,
                avatar_rect,
                &peer.initials(),
                peer.avatar_color.to_color32(),
                peer.avatar_image.as_deref(),
                Some(peer.presence),
                theme::BG_USER_PANEL,
            );

            // Space below the overlapping half of the avatar.
            ui.add_space(avatar_radius + 14.0);

            // 2. Main dark inner profile card (#111214).
            Frame::new()
                .inner_margin(Margin::symmetric(14, 0))
                .show(ui, |ui| {
                    Frame::new()
                        .fill(theme::BG_PROFILE_CARD)
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::same(14))
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());

                            ui.label(
                                RichText::new(&peer.display_name)
                                    .color(theme::TEXT_PRIMARY)
                                    .strong()
                                    .size(18.0),
                            );
                            ui.label(
                                RichText::new(format!("@{}", peer.handle))
                                    .color(theme::TEXT_SECONDARY)
                                    .size(13.0),
                            );

                            if let Some(ref status) = peer.status_text {
                                ui.add_space(6.0);
                                ui.label(
                                    RichText::new(status)
                                        .color(theme::TEXT_NORMAL)
                                        .size(12.5),
                                );
                            }

                            ui.add_space(10.0);
                            draw_card_divider(ui);
                            ui.add_space(10.0);

                            // ABOUT ME
                            ui.label(
                                RichText::new("ABOUT ME")
                                    .color(theme::TEXT_PRIMARY)
                                    .strong()
                                    .size(11.0),
                            );
                            ui.add_space(3.0);
                            ui.label(
                                RichText::new(if peer.about_me.is_empty() {
                                    "No bio set yet."
                                } else {
                                    &peer.about_me
                                })
                                .color(theme::TEXT_NORMAL)
                                .size(12.5),
                            );

                            ui.add_space(12.0);

                            // MEMBER SINCE
                            ui.label(
                                RichText::new("MEMBER SINCE")
                                    .color(theme::TEXT_PRIMARY)
                                    .strong()
                                    .size(11.0),
                            );
                            ui.add_space(3.0);
                            ui.label(
                                RichText::new(&peer.member_since)
                                    .color(theme::TEXT_NORMAL)
                                    .size(12.5),
                            );

                            ui.add_space(12.0);
                            draw_card_divider(ui);
                            ui.add_space(10.0);

                            // NOTE (editable per 1:1 DM, just like Discord!)
                            ui.label(
                                RichText::new("NOTE")
                                    .color(theme::TEXT_PRIMARY)
                                    .strong()
                                    .size(11.0),
                            );
                            ui.add_space(4.0);
                            if let Some(active) = state.active_conversation_mut() {
                                let note_resp = ui.add(
                                    TextEdit::multiline(&mut active.note)
                                        .hint_text(
                                            RichText::new("Click to add a note")
                                                .color(theme::TEXT_MUTED)
                                                .size(12.0),
                                        )
                                        .frame(false)
                                        .desired_rows(2)
                                        .desired_width(f32::INFINITY),
                                );
                                if note_resp.lost_focus() {
                                    note_to_save = Some((active.id.clone(), active.note.clone()));
                                }
                            }
                        });

                    ui.add_space(12.0);

                    // 3. Compact DM details & transport card.
                    Frame::new()
                        .fill(theme::BG_PROFILE_CARD)
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(Margin::same(14))
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.label(
                                RichText::new("1:1 DIRECT MESSAGE")
                                    .color(theme::TEXT_PRIMARY)
                                    .strong()
                                    .size(11.0),
                            );
                            ui.add_space(6.0);
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new("Messages:")
                                        .color(theme::TEXT_MUTED)
                                        .size(12.0),
                                );
                                ui.label(
                                    RichText::new(msg_count.to_string())
                                        .color(theme::TEXT_NORMAL)
                                        .strong()
                                        .size(12.0),
                                );
                            });
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new("Transport:")
                                        .color(theme::TEXT_MUTED)
                                        .size(12.0),
                                );
                                ui.label(
                                    RichText::new(&conn_label)
                                        .color(theme::TEXT_NORMAL)
                                        .size(12.0),
                                );
                            });
                        });

                    ui.add_space(16.0);
                });
        });

    if let Some((cid, note)) = note_to_save {
        state.save_conversation_note(cid, note);
    }
}

fn draw_card_divider(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
    ui.painter()
        .rect_filled(rect, CornerRadius::ZERO, theme::BG_SIDEBAR);
}
