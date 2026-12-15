use egui::{Align2, Color32, CornerRadius, FontId, Pos2, Rect, Sense, Stroke, Ui, Vec2};

use crate::models::ConnectionState;
use crate::state::{ActiveModal, AppState};
use crate::ui::{media, theme, widgets};

/// Far-left 72px Discord navigation rail (`#1E1F22`).
///
/// Houses the Direct Messages home icon, quick-access shortcuts for recent/unread 1:1 DMs,
/// a "+" button to start a new DM, and the Server Connection Settings button pinned at the bottom.
pub fn render_rail(ui: &mut Ui, state: &mut AppState) {
    let total_unread = state.total_unread();
    let active_id = state.active_conversation_id.clone();

    ui.vertical_centered(|ui| {
        ui.add_space(12.0);

        // 1. Direct Messages Home Icon (Blurple rounded square).
        let (home_rect, home_resp) = ui.allocate_exact_size(Vec2::splat(48.0), Sense::click());
        let home_active = active_id.is_none() || state.modal == ActiveModal::None;
        {
            let painter = ui.painter();
            widgets::paint_rail_pill(
                painter,
                home_rect,
                home_active && active_id.is_none(),
                home_resp.hovered(),
                total_unread > 0,
            );
            let bg = if home_resp.hovered() {
                theme::BLURPLE_HOVER
            } else {
                theme::BLURPLE
            };
            painter.rect_filled(home_rect, CornerRadius::same(16), bg);
            widgets::paint_dm_bubble_icon(painter, home_rect.center(), Color32::WHITE);

            if total_unread > 0 {
                widgets::paint_unread_badge(
                    painter,
                    Pos2::new(home_rect.right() - 4.0, home_rect.bottom() - 4.0),
                    total_unread,
                    Some(theme::BG_RAIL),
                );
            }
        }
        home_resp.on_hover_text("Direct Messages (1:1)");

        ui.add_space(8.0);

        // 2. Subtle centered rail divider.
        let (div_rect, _) = ui.allocate_exact_size(Vec2::new(32.0, 2.0), Sense::hover());
        ui.painter()
            .rect_filled(div_rect, CornerRadius::same(1), theme::DIVIDER_SUBTLE);

        ui.add_space(8.0);

        // 3. Quick-jump 1:1 DM avatars (pinned, unread, or recent).
        let mut clicked_conv = None;
        for conv in state.conversations.iter().take(6) {
            let is_selected = active_id.as_ref() == Some(&conv.id);
            let (rect, resp) = ui.allocate_exact_size(Vec2::splat(48.0), Sense::click());
            let hovered = resp.hovered();

            let ctx = ui.ctx().clone();
            {
                let painter = ui.painter();
                widgets::paint_rail_pill(
                    painter,
                    rect,
                    is_selected,
                    hovered,
                    conv.unread_count > 0,
                );

                // Discord's signature circle -> rounded-square morph on hover/selection.
                let radius = if is_selected || hovered { 16 } else { 24 };
                painter.rect_filled(
                    rect,
                    CornerRadius::same(radius),
                    conv.peer.avatar_color.to_color32(),
                );
                if let Some(tex) = conv
                    .peer
                    .avatar_image
                    .as_deref()
                    .and_then(|uri| media::get_raw_image_texture(&ctx, uri))
                {
                    let uv = media::cover_uv(tex.size_vec2(), rect.size());
                    let shape = egui::epaint::RectShape::filled(
                        rect,
                        CornerRadius::same(radius),
                        Color32::WHITE,
                    )
                    .with_texture(tex.id(), uv);
                    painter.add(shape);
                } else {
                    painter.text(
                        rect.center(),
                        Align2::CENTER_CENTER,
                        conv.peer.initials(),
                        FontId::proportional(16.0),
                        Color32::WHITE,
                    );
                }

                if conv.unread_count > 0 {
                    widgets::paint_unread_badge(
                        painter,
                        Pos2::new(rect.right() - 4.0, rect.bottom() - 4.0),
                        conv.unread_count,
                        Some(theme::BG_RAIL),
                    );
                } else {
                    widgets::paint_presence_dot(
                        painter,
                        Pos2::new(rect.right() - 6.0, rect.bottom() - 6.0),
                        5.5,
                        conv.peer.presence,
                        theme::BG_RAIL,
                    );
                }
            }

            if resp
                .on_hover_text(format!("{} (@{})", conv.peer.display_name, conv.peer.handle))
                .clicked()
            {
                clicked_conv = Some(conv.id.clone());
            }

            ui.add_space(8.0);
        }

        if let Some(id) = clicked_conv {
            state.select_conversation(id);
        }

        // 4. "+" Start New DM button (green on hover, like Discord's "Add Server" button).
        let (add_rect, add_resp) = ui.allocate_exact_size(Vec2::splat(48.0), Sense::click());
        {
            let painter = ui.painter();
            let hovered = add_resp.hovered();
            let bg = if hovered {
                theme::STATUS_ONLINE
            } else {
                theme::BG_CHAT
            };
            let fg = if hovered {
                Color32::WHITE
            } else {
                theme::STATUS_ONLINE
            };
            let radius = if hovered { 16 } else { 24 };
            painter.rect_filled(add_rect, CornerRadius::same(radius), bg);

            // Crisp "+" cross.
            let c = add_rect.center();
            painter.line_segment(
                [Pos2::new(c.x - 8.0, c.y), Pos2::new(c.x + 8.0, c.y)],
                Stroke::new(2.4_f32, fg),
            );
            painter.line_segment(
                [Pos2::new(c.x, c.y - 8.0), Pos2::new(c.x, c.y + 8.0)],
                Stroke::new(2.4_f32, fg),
            );
        }
        if add_resp.on_hover_text("Start a New 1:1 DM").clicked() {
            state.modal = ActiveModal::NewDm;
        }

        // Push the Server Settings button to the bottom of the rail.
        let remaining = ui.available_height() - 64.0;
        if remaining > 0.0 {
            ui.add_space(remaining);
        }

        // 5. Bottom Server / Connection button with live status dot.
        let (srv_rect, srv_resp) = ui.allocate_exact_size(Vec2::splat(48.0), Sense::click());
        {
            let painter = ui.painter();
            let hovered = srv_resp.hovered();
            let active = state.modal == ActiveModal::ServerSettings;
            widgets::paint_rail_pill(painter, srv_rect, active, hovered, false);

            let bg = if active || hovered {
                theme::BLURPLE
            } else {
                theme::BG_CHAT
            };
            let radius = if active || hovered { 16 } else { 24 };
            painter.rect_filled(srv_rect, CornerRadius::same(radius), bg);

            // Draw minimalist server stack icon (3 horizontal bars).
            let c = srv_rect.center();
            let icon_color = if active || hovered {
                Color32::WHITE
            } else {
                theme::TEXT_SECONDARY
            };
            for dy in [-6.0, 0.0, 6.0] {
                let bar = Rect::from_center_size(Pos2::new(c.x, c.y + dy), Vec2::new(18.0, 3.5));
                painter.rect_filled(bar, CornerRadius::same(1), icon_color);
            }

            // Connection state indicator dot.
            let dot_color = match &state.connection {
                ConnectionState::Connected { .. } => theme::STATUS_ONLINE,
                ConnectionState::MockLocal => theme::BLURPLE,
                ConnectionState::Connecting => theme::STATUS_IDLE,
                ConnectionState::Disconnected { .. } => theme::STATUS_DND,
            };
            let dot_pos = Pos2::new(srv_rect.right() - 6.0, srv_rect.bottom() - 6.0);
            painter.circle_filled(dot_pos, 7.0, theme::BG_RAIL);
            painter.circle_filled(dot_pos, 4.5, dot_color);
        }

        if srv_resp
            .on_hover_text(format!("Server Settings — {}", state.connection.label()))
            .clicked()
        {
            state.open_settings_modal();
        }
    });
}
