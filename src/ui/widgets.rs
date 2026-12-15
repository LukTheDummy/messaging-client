use egui::{Align2, Color32, CornerRadius, FontId, Painter, Pos2, Rect, Response, Sense, Stroke, Ui, Vec2};

use crate::models::Presence;
use crate::ui::{media, theme};

/// Map a user [`Presence`] to its Discord status color.
pub fn presence_color(presence: Presence) -> Color32 {
    match presence {
        Presence::Online => theme::STATUS_ONLINE,
        Presence::Idle => theme::STATUS_IDLE,
        Presence::DoNotDisturb => theme::STATUS_DND,
        Presence::Offline => theme::STATUS_OFFLINE,
    }
}

/// Paint a Discord-accurate status badge (green dot, yellow crescent, red minus, gray hollow ring)
/// with a cutout ring in `cutout_bg`.
pub fn paint_presence_dot(
    painter: &Painter,
    center: Pos2,
    radius: f32,
    presence: Presence,
    cutout_bg: Color32,
) {
    let cutout_radius = radius + (radius * 0.38).max(2.0);
    painter.circle_filled(center, cutout_radius, cutout_bg);

    let color = presence_color(presence);
    painter.circle_filled(center, radius, color);

    match presence {
        Presence::Online => {}
        Presence::Idle => {
            // Cut a small offset circle to form Discord's crescent moon.
            let moon_cut = Pos2::new(center.x - radius * 0.36, center.y - radius * 0.36);
            painter.circle_filled(moon_cut, radius * 0.62, cutout_bg);
        }
        Presence::DoNotDisturb => {
            // Horizontal dark bar inside the red dot.
            let bar_half_w = radius * 0.56;
            let bar_half_h = (radius * 0.22).max(1.1);
            let bar = Rect::from_center_size(center, Vec2::new(bar_half_w * 2.0, bar_half_h * 2.0));
            painter.rect_filled(bar, CornerRadius::same(1), cutout_bg);
        }
        Presence::Offline => {
            // Hollow center ring.
            painter.circle_filled(center, radius * 0.48, cutout_bg);
        }
    }
}

/// Paint a circular avatar (custom photo or uppercase initials fallback) with an optional presence dot.
#[allow(clippy::too_many_arguments)]
pub fn paint_avatar_in_rect(
    ctx: &egui::Context,
    painter: &Painter,
    rect: Rect,
    initials: &str,
    bg_color: Color32,
    avatar_image: Option<&str>,
    presence: Option<Presence>,
    cutout_bg: Color32,
) {
    let center = rect.center();
    let size = rect.width().min(rect.height());
    let radius = size * 0.5;

    painter.circle_filled(center, radius, bg_color);

    if let Some(tex) = avatar_image.and_then(|uri| media::get_avatar_texture(ctx, uri)) {
        let uv = media::cover_uv(tex.size_vec2(), rect.size());
        painter.image(tex.id(), rect, uv, Color32::WHITE);
    } else {
        painter.text(
            center,
            Align2::CENTER_CENTER,
            initials,
            FontId::proportional((size * 0.40).max(11.0)),
            Color32::WHITE,
        );
    }

    if let Some(p) = presence {
        let dot_r = (size * 0.165).clamp(4.0, 9.5);
        let dot_center = Pos2::new(rect.right() - dot_r * 0.85, rect.bottom() - dot_r * 0.85);
        paint_presence_dot(painter, dot_center, dot_r, p, cutout_bg);
    }
}

/// Draw a circular avatar widget with custom photo or uppercase initials and an optional Discord presence dot.
pub fn draw_avatar(
    ui: &mut Ui,
    size: f32,
    initials: &str,
    bg_color: Color32,
    avatar_image: Option<&str>,
    presence: Option<Presence>,
    cutout_bg: Color32,
) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    if ui.is_rect_visible(rect) {
        paint_avatar_in_rect(
            ui.ctx(),
            ui.painter(),
            rect,
            initials,
            bg_color,
            avatar_image,
            presence,
            cutout_bg,
        );
    }
    response
}

/// Paint a Discord profile banner (cover-fit custom banner image or solid banner color).
pub fn paint_banner(
    ctx: &egui::Context,
    painter: &Painter,
    rect: Rect,
    corner_radius: CornerRadius,
    banner_color: Color32,
    banner_image: Option<&str>,
) {
    painter.rect_filled(rect, corner_radius, banner_color);
    if let Some(tex) = banner_image.and_then(|uri| media::get_raw_image_texture(ctx, uri)) {
        let uv = media::cover_uv(tex.size_vec2(), rect.size());
        let shape = egui::epaint::RectShape::filled(rect, corner_radius, Color32::WHITE)
            .with_texture(tex.id(), uv);
        painter.add(shape);
    }
}

/// Paint a Discord red unread count pill badge at the given center point.
pub fn paint_unread_badge(painter: &Painter, center: Pos2, count: u32, cutout_bg: Option<Color32>) {
    if count == 0 {
        return;
    }
    let text = if count > 99 {
        "99+".to_string()
    } else {
        count.to_string()
    };
    let height = 16.0;
    let width = (text.len() as f32 * 6.5 + 10.0).max(16.0);
    let rect = Rect::from_center_size(center, Vec2::new(width, height));

    if let Some(bg) = cutout_bg {
        let outer = rect.expand(2.5);
        painter.rect_filled(outer, CornerRadius::same(10), bg);
    }

    painter.rect_filled(rect, CornerRadius::same(8), theme::STATUS_DND);
    painter.text(
        center,
        Align2::CENTER_CENTER,
        text,
        FontId::proportional(10.5),
        Color32::WHITE,
    );
}

/// Paint the signature white pill indicator along the left edge of the Discord navigation rail.
pub fn paint_rail_pill(painter: &Painter, icon_rect: Rect, active: bool, hovered: bool, unread: bool) {
    let height = if active {
        40.0
    } else if hovered {
        20.0
    } else if unread {
        8.0
    } else {
        return;
    };

    let pill_rect = Rect::from_center_size(
        Pos2::new(icon_rect.left() - 10.0, icon_rect.center().y),
        Vec2::new(8.0, height),
    );
    painter.rect_filled(pill_rect, CornerRadius::same(4), Color32::WHITE);
}

/// Draw a simple custom chat-bubble icon inside a rectangle (used for the DM Home rail button).
pub fn paint_dm_bubble_icon(painter: &Painter, center: Pos2, color: Color32) {
    let body = Rect::from_center_size(Pos2::new(center.x, center.y - 1.5), Vec2::new(22.0, 15.0));
    painter.rect_filled(body, CornerRadius::same(6), color);

    // Speech bubble tail triangle.
    let tail = vec![
        Pos2::new(center.x - 6.0, body.bottom() - 1.0),
        Pos2::new(center.x - 10.0, body.bottom() + 5.0),
        Pos2::new(center.x - 0.5, body.bottom() - 1.0),
    ];
    painter.add(egui::Shape::convex_polygon(tail, color, Stroke::NONE));

    // Three subtle dots inside the bubble.
    for dx in [-5.0, 0.0, 5.0] {
        painter.circle_filled(
            Pos2::new(center.x + dx, body.center().y),
            1.6,
            theme::BLURPLE,
        );
    }
}

/// Draw a Discord-styled primary Blurple button.
pub fn blurple_button(ui: &mut Ui, label: &str) -> Response {
    let btn = egui::Button::new(
        egui::RichText::new(label)
            .color(Color32::WHITE)
            .strong()
            .size(13.5),
    )
    .fill(theme::BLURPLE)
    .corner_radius(CornerRadius::same(4))
    .min_size(Vec2::new(0.0, 32.0));
    ui.add(btn)
}

/// Draw a subtle secondary dark button.
pub fn secondary_button(ui: &mut Ui, label: &str) -> Response {
    let btn = egui::Button::new(
        egui::RichText::new(label)
            .color(theme::TEXT_NORMAL)
            .size(13.5),
    )
    .fill(theme::BG_SELECTED)
    .corner_radius(CornerRadius::same(4))
    .min_size(Vec2::new(0.0, 32.0));
    ui.add(btn)
}

/// Paint a crisp magnifying glass search icon.
pub fn paint_search_icon(painter: &Painter, center: Pos2, color: Color32) {
    let lens = Pos2::new(center.x - 1.5, center.y - 1.5);
    painter.circle_stroke(lens, 4.5, Stroke::new(1.5_f32, color));
    painter.line_segment(
        [
            Pos2::new(lens.x + 3.2, lens.y + 3.2),
            Pos2::new(center.x + 5.5, center.y + 5.5),
        ],
        Stroke::new(1.7_f32, color),
    );
}

/// Render a Discord-style image attachment card (used in both chat feed and Images search tab).
pub fn draw_image_card(
    ui: &mut Ui,
    filename: &str,
    width_px: u32,
    height_px: u32,
    accent: Color32,
    card_size: Vec2,
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(card_size, Sense::click());
    if ui.is_rect_visible(rect) {
        let p = ui.painter();

        // Dark card container with subtle border.
        p.rect_filled(rect, CornerRadius::same(8), theme::BG_SIDEBAR);
        p.rect_stroke(
            rect,
            CornerRadius::same(8),
            Stroke::new(
                1.0_f32,
                if resp.hovered() {
                    theme::BLURPLE
                } else {
                    theme::DIVIDER_SUBTLE
                },
            ),
            egui::StrokeKind::Inside,
        );

        // Styled preview canvas area (top 72%).
        let preview_h = (rect.height() - 32.0).max(40.0);
        let preview_rect = Rect::from_min_size(
            Pos2::new(rect.left() + 6.0, rect.top() + 6.0),
            Vec2::new((rect.width() - 12.0).max(20.0), preview_h),
        );

        let bg_tint = Color32::from_rgb(
            (accent.r() as u16 / 4 + 26) as u8,
            (accent.g() as u16 / 4 + 28) as u8,
            (accent.b() as u16 / 4 + 34) as u8,
        );
        p.rect_filled(preview_rect, CornerRadius::same(5), bg_tint);

        // Minimalist geometric landscape/frame graphic inside preview.
        let cx = preview_rect.center().x;
        let cy = preview_rect.center().y;
        let sun = Pos2::new(preview_rect.right() - 24.0, preview_rect.top() + 20.0);
        p.circle_filled(sun, 8.0, accent);

        let mtn1 = vec![
            Pos2::new(preview_rect.left() + 10.0, preview_rect.bottom() - 8.0),
            Pos2::new(cx - 16.0, cy - 6.0),
            Pos2::new(cx + 22.0, preview_rect.bottom() - 8.0),
        ];
        p.add(egui::Shape::convex_polygon(
            mtn1,
            Color32::from_rgba_premultiplied(accent.r(), accent.g(), accent.b(), 150),
            Stroke::NONE,
        ));

        let mtn2 = vec![
            Pos2::new(cx - 4.0, preview_rect.bottom() - 8.0),
            Pos2::new(cx + 28.0, cy + 4.0),
            Pos2::new(preview_rect.right() - 10.0, preview_rect.bottom() - 8.0),
        ];
        p.add(egui::Shape::convex_polygon(
            mtn2,
            Color32::from_rgba_premultiplied(accent.r(), accent.g(), accent.b(), 95),
            Stroke::NONE,
        ));

        // Dimension pill in top-left of image preview.
        let dim_rect = Rect::from_min_size(
            Pos2::new(preview_rect.left() + 6.0, preview_rect.top() + 6.0),
            Vec2::new(66.0, 18.0),
        );
        p.rect_filled(
            dim_rect,
            CornerRadius::same(4),
            Color32::from_black_alpha(135),
        );
        p.text(
            dim_rect.center(),
            Align2::CENTER_CENTER,
            format!("{}×{}", width_px, height_px),
            FontId::proportional(10.0),
            theme::TEXT_PRIMARY,
        );

        // Footer with filename.
        let footer_y = preview_rect.bottom() + 13.0;
        let clip = Rect::from_min_max(
            Pos2::new(rect.left() + 8.0, preview_rect.bottom()),
            Pos2::new(rect.right() - 8.0, rect.bottom()),
        );
        p.with_clip_rect(clip).text(
            Pos2::new(rect.left() + 10.0, footer_y),
            Align2::LEFT_CENTER,
            filename,
            FontId::proportional(11.5),
            theme::TEXT_NORMAL,
        );
    }
    resp
}

/// Render a Discord-style file attachment card (`#2B2D31` rounded box with document icon, name, and size).
pub fn draw_file_card(ui: &mut Ui, filename: &str, size_label: &str, max_width: f32) -> Response {
    let width = max_width.clamp(160.0, 340.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 52.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        p.rect_filled(rect, CornerRadius::same(6), theme::BG_SIDEBAR);
        p.rect_stroke(
            rect,
            CornerRadius::same(6),
            Stroke::new(
                1.0_f32,
                if resp.hovered() {
                    theme::BLURPLE
                } else {
                    theme::DIVIDER_SUBTLE
                },
            ),
            egui::StrokeKind::Inside,
        );

        // Document icon box on the left.
        let doc_rect = Rect::from_center_size(
            Pos2::new(rect.left() + 24.0, rect.center().y),
            Vec2::new(22.0, 28.0),
        );
        p.rect_filled(doc_rect, CornerRadius::same(3), theme::BLURPLE);
        for dy in [-5.0, 0.0, 5.0] {
            p.line_segment(
                [
                    Pos2::new(doc_rect.left() + 5.0, doc_rect.center().y + dy),
                    Pos2::new(doc_rect.right() - 5.0, doc_rect.center().y + dy),
                ],
                Stroke::new(1.5_f32, Color32::WHITE),
            );
        }

        let text_left = rect.left() + 44.0;
        let clip = Rect::from_min_max(
            Pos2::new(text_left, rect.top()),
            Pos2::new(rect.right() - 10.0, rect.bottom()),
        );
        let tp = p.with_clip_rect(clip);
        tp.text(
            Pos2::new(text_left, rect.top() + 18.0),
            Align2::LEFT_CENTER,
            filename,
            FontId::proportional(13.0),
            Color32::from_rgb(0x00, 0xA8, 0xFC),
        );
        tp.text(
            Pos2::new(text_left, rect.top() + 35.0),
            Align2::LEFT_CENTER,
            size_label,
            FontId::proportional(11.0),
            theme::TEXT_MUTED,
        );
    }
    resp
}

