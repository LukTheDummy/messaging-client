use egui::{Color32, Context, CornerRadius, FontFamily, FontId, Stroke, Style, TextStyle, Visuals};

/// Discord Dark Theme color tokens.
pub const BG_RAIL: Color32 = Color32::from_rgb(0x1E, 0x1F, 0x22);
pub const BG_SIDEBAR: Color32 = Color32::from_rgb(0x2B, 0x2D, 0x31);
pub const BG_USER_PANEL: Color32 = Color32::from_rgb(0x23, 0x24, 0x28);
pub const BG_PROFILE_CARD: Color32 = Color32::from_rgb(0x11, 0x12, 0x14);
pub const BG_CHAT: Color32 = Color32::from_rgb(0x31, 0x33, 0x38);
pub const BG_INPUT: Color32 = Color32::from_rgb(0x38, 0x3A, 0x40);
pub const BG_HOVER: Color32 = Color32::from_rgb(0x35, 0x37, 0x3C);
pub const BG_MESSAGE_HOVER: Color32 = Color32::from_rgb(0x2E, 0x30, 0x35);
pub const BG_SELECTED: Color32 = Color32::from_rgb(0x40, 0x42, 0x49);
pub const BG_MODAL_BACKDROP: Color32 = Color32::from_rgba_premultiplied(0, 0, 0, 175);

pub const BLURPLE: Color32 = Color32::from_rgb(0x58, 0x65, 0xF2);
pub const BLURPLE_HOVER: Color32 = Color32::from_rgb(0x47, 0x52, 0xC4);
pub const BLURPLE_TINT: Color32 = Color32::from_rgba_premultiplied(88, 101, 242, 48);

pub const STATUS_ONLINE: Color32 = Color32::from_rgb(0x23, 0xA5, 0x5A);
pub const STATUS_IDLE: Color32 = Color32::from_rgb(0xF0, 0xB2, 0x32);
pub const STATUS_DND: Color32 = Color32::from_rgb(0xF2, 0x3F, 0x43);
pub const STATUS_OFFLINE: Color32 = Color32::from_rgb(0x80, 0x84, 0x8E);

pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(0xF2, 0xF3, 0xF5);
pub const TEXT_NORMAL: Color32 = Color32::from_rgb(0xDB, 0xDE, 0xE1);
pub const TEXT_SECONDARY: Color32 = Color32::from_rgb(0xB5, 0xBA, 0xC1);
pub const TEXT_MUTED: Color32 = Color32::from_rgb(0x94, 0x9B, 0xA4);

pub const DIVIDER_DARK: Color32 = Color32::from_rgb(0x1F, 0x20, 0x23);
pub const DIVIDER_SUBTLE: Color32 = Color32::from_rgb(0x3F, 0x41, 0x47);

pub const DANGER_RED: Color32 = Color32::from_rgb(0xDA, 0x37, 0x3C);
pub const WARN_AMBER: Color32 = Color32::from_rgb(0xF0, 0xB2, 0x32);

/// Apply Discord's dark visual theme and clean typography to the egui context.
pub fn apply_discord_theme(ctx: &Context) {
    let mut style: Style = (*ctx.style()).clone();

    style.text_styles = [
        (TextStyle::Heading, FontId::new(20.0, FontFamily::Proportional)),
        (TextStyle::Body, FontId::new(14.5, FontFamily::Proportional)),
        (TextStyle::Monospace, FontId::new(13.5, FontFamily::Monospace)),
        (TextStyle::Button, FontId::new(13.5, FontFamily::Proportional)),
        (TextStyle::Small, FontId::new(12.0, FontFamily::Proportional)),
    ]
    .into();

    style.spacing.item_spacing = egui::vec2(8.0, 6.0);
    style.spacing.button_padding = egui::vec2(12.0, 6.0);
    style.spacing.scroll.bar_width = 6.0;
    style.spacing.scroll.bar_inner_margin = 2.0;
    style.spacing.scroll.bar_outer_margin = 2.0;

    let mut visuals = Visuals::dark();
    visuals.panel_fill = BG_CHAT;
    visuals.window_fill = BG_SIDEBAR;
    visuals.window_corner_radius = CornerRadius::same(8);
    visuals.window_stroke = Stroke::new(1.0_f32, DIVIDER_DARK);
    visuals.extreme_bg_color = BG_RAIL;
    visuals.faint_bg_color = BG_USER_PANEL;
    visuals.override_text_color = Some(TEXT_NORMAL);

    visuals.selection.bg_fill = Color32::from_rgba_premultiplied(88, 101, 242, 110);
    visuals.selection.stroke = Stroke::new(1.0_f32, BLURPLE);

    visuals.widgets.noninteractive.bg_fill = BG_SIDEBAR;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, DIVIDER_SUBTLE);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT_NORMAL);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(4);

    visuals.widgets.inactive.bg_fill = BG_INPUT;
    visuals.widgets.inactive.weak_bg_fill = BG_INPUT;
    visuals.widgets.inactive.bg_stroke = Stroke::NONE;
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, TEXT_NORMAL);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(4);

    visuals.widgets.hovered.bg_fill = BG_HOVER;
    visuals.widgets.hovered.weak_bg_fill = BG_HOVER;
    visuals.widgets.hovered.bg_stroke = Stroke::NONE;
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(4);

    visuals.widgets.active.bg_fill = BG_SELECTED;
    visuals.widgets.active.weak_bg_fill = BG_SELECTED;
    visuals.widgets.active.bg_stroke = Stroke::NONE;
    visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    visuals.widgets.active.corner_radius = CornerRadius::same(4);

    visuals.popup_shadow.color = Color32::from_black_alpha(120);

    style.visuals = visuals;
    ctx.set_style(style);
}
