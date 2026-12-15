use egui::{Align2, Color32, CornerRadius, FontId, Painter, Pos2, Rect, Response, Sense, Stroke, Ui, Vec2};

use crate::models::Presence;
use crate::ui::theme;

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

/// Draw a circular avatar with uppercase initials and an optional Discord presence dot.
pub fn draw_avatar(
    ui: &mut Ui,
    size: f32,
    initials: &str,
    bg_color: Color32,
    presence: Option<Presence>,
    cutout_bg: Color32,
) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        let center = rect.center();
        let radius = size * 0.5;

        painter.circle_filled(center, radius, bg_color);
        painter.text(
            center,
            Align2::CENTER_CENTER,
            initials,
            FontId::proportional((size * 0.40).max(11.0)),
            Color32::WHITE,
        );

        if let Some(p) = presence {
            let dot_r = (size * 0.165).clamp(4.0, 9.5);
            let dot_center = Pos2::new(rect.right() - dot_r * 0.85, rect.bottom() - dot_r * 0.85);
            paint_presence_dot(painter, dot_center, dot_r, p, cutout_bg);
        }
    }
    response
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
