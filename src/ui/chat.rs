use chrono::{DateTime, Local, Utc};
use egui::{
    Align, Color32, CornerRadius, Frame, Key, Layout, Margin, Pos2, RichText, ScrollArea, Sense,
    Stroke, StrokeKind, TextEdit, Ui, Vec2,
};

use crate::models::{
    AttachmentKind, ConnectionState, ConversationId, Message, MessageDelivery, MessageId,
};
use crate::state::{truncate_preview, ActiveModal, AppState};
use crate::ui::{theme, widgets};

enum MessageAction {
    Reply(ConversationId, Message),
    Edit(ConversationId, Message),
    Delete(ConversationId, MessageId),
    EditOwnProfile,
    LoadOlder(ConversationId),
}

/// Center Discord chat view (`#313338`): header bar, message feed, typing indicator, and composer.
pub fn render_chat(ui: &mut Ui, state: &mut AppState) {
    render_chat_header(ui, state);

    // Crisp 1px header divider.
    let (sep_rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
    ui.painter()
        .rect_filled(sep_rect, CornerRadius::ZERO, theme::DIVIDER_DARK);

    // Optional error / status banner.
    if let Some(banner) = state.banner_message.clone() {
        Frame::new()
            .fill(Color32::from_rgb(0x47, 0x24, 0x28))
            .inner_margin(Margin::symmetric(16, 8))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(banner).color(theme::TEXT_PRIMARY).size(12.5));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new("Dismiss")
                                        .color(theme::TEXT_SECONDARY)
                                        .size(12.0),
                                )
                                .frame(false),
                            )
                            .clicked()
                        {
                            state.banner_message = None;
                        }
                    });
                });
            });
    }

    if state.active_conversation().is_none() {
        render_empty_state(ui, state);
        return;
    }

    // Reserve vertical space for typing indicator + composer at the bottom.
    let has_context_bar = state.replying_to.is_some() || state.editing.is_some();
    let composer_reserved = if has_context_bar { 126.0 } else { 94.0 };
    let feed_height = (ui.available_height() - composer_reserved).max(120.0);

    let mut action: Option<MessageAction> = None;

    ui.allocate_ui_with_layout(
        Vec2::new(ui.available_width(), feed_height),
        Layout::top_down(Align::LEFT),
        |ui| {
            action = render_message_feed(ui, state);
        },
    );

    if let Some(act) = action {
        match act {
            MessageAction::Reply(cid, msg) => state.start_reply(cid, &msg),
            MessageAction::Edit(cid, msg) => state.start_edit(cid, &msg),
            MessageAction::Delete(cid, mid) => state.delete_message(cid, mid),
            MessageAction::EditOwnProfile => state.open_edit_profile_modal(),
            MessageAction::LoadOlder(cid) => state.load_older_messages(cid),
        }
    }

    render_typing_strip(ui, state);
    render_composer(ui, state);
}

fn render_chat_header(ui: &mut Ui, state: &mut AppState) {
    Frame::new()
        .fill(theme::BG_CHAT)
        .inner_margin(Margin::symmetric(16, 8))
        .show(ui, |ui| {
            ui.set_min_height(32.0);
            ui.horizontal(|ui| {
                if let Some(conv) = state.active_conversation() {
                    ui.label(
                        RichText::new("@")
                            .color(theme::TEXT_MUTED)
                            .strong()
                            .size(19.0),
                    );
                    widgets::draw_avatar(
                        ui,
                        24.0,
                        &conv.peer.initials(),
                        conv.peer.avatar_color.to_color32(),
                        conv.peer.avatar_image.as_deref(),
                        Some(conv.peer.presence),
                        theme::BG_CHAT,
                    );
                    ui.label(
                        RichText::new(&conv.peer.display_name)
                            .color(theme::TEXT_PRIMARY)
                            .strong()
                            .size(15.5),
                    );

                    if let Some(ref status) = conv.peer.status_text {
                        ui.label(RichText::new("·").color(theme::TEXT_MUTED));
                        ui.label(
                            RichText::new(truncate_preview(status, 34))
                                .color(theme::TEXT_MUTED)
                                .size(12.5),
                        );
                    }
                } else {
                    ui.label(
                        RichText::new("Direct Messages")
                            .color(theme::TEXT_PRIMARY)
                            .strong()
                            .size(15.5),
                    );
                }

                // Right-aligned header tools: Search bar, Profile toggle, Connection badge.
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    // Always-visible Discord-style Search Bar (#1E1F22) with bounded width.
                    let bar_width = if state.search_panel_open || !state.chat_search.is_empty() {
                        184.0
                    } else {
                        148.0
                    };
                    ui.allocate_ui_with_layout(
                        Vec2::new(bar_width, 26.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            Frame::new()
                                .fill(theme::BG_RAIL)
                                .stroke(Stroke::new(
                                    1.0_f32,
                                    if state.search_panel_open {
                                        theme::BLURPLE
                                    } else {
                                        theme::DIVIDER_DARK
                                    },
                                ))
                                .corner_radius(CornerRadius::same(4))
                                .inner_margin(Margin::symmetric(8, 3))
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 4.0;
                                        let resp = ui.add(
                                            TextEdit::singleline(&mut state.chat_search)
                                                .hint_text(
                                                    RichText::new("Search")
                                                        .color(theme::TEXT_MUTED)
                                                        .size(12.5),
                                                )
                                                .frame(false)
                                                .desired_width(bar_width - 36.0),
                                        );

                                        if state.focus_search_requested {
                                            resp.request_focus();
                                            state.focus_search_requested = false;
                                        }

                                        if resp.gained_focus() || resp.changed() {
                                            state.search_panel_open = true;
                                        }

                                        if !state.chat_search.is_empty() {
                                            if ui
                                                .add(
                                                    egui::Button::new(
                                                        RichText::new("×")
                                                            .color(theme::TEXT_MUTED)
                                                            .size(14.0),
                                                    )
                                                    .frame(false),
                                                )
                                                .on_hover_text("Clear search")
                                                .clicked()
                                            {
                                                state.chat_search.clear();
                                            }
                                        } else {
                                            let (icon_rect, icon_resp) = ui.allocate_exact_size(
                                                Vec2::splat(16.0),
                                                Sense::click(),
                                            );
                                            widgets::paint_search_icon(
                                                ui.painter(),
                                                icon_rect.center(),
                                                if state.search_panel_open || icon_resp.hovered() {
                                                    theme::TEXT_PRIMARY
                                                } else {
                                                    theme::TEXT_MUTED
                                                },
                                            );
                                            if icon_resp
                                                .on_hover_text(
                                                    "Search messages, images, links & files (Ctrl+F)",
                                                )
                                                .clicked()
                                            {
                                                if state.search_panel_open {
                                                    state.close_search();
                                                } else {
                                                    state.open_search(None);
                                                }
                                            }
                                        }
                                    });
                                });
                        },
                    );

                    // Toggle right-hand User Profile panel.
                    let profile_active = state.show_profile_panel && !state.search_panel_open;
                    let profile_btn = ui
                        .add(
                            egui::Button::new(
                                RichText::new("Profile")
                                    .color(if profile_active {
                                        theme::TEXT_PRIMARY
                                    } else {
                                        theme::TEXT_MUTED
                                    })
                                    .size(12.5),
                            )
                            .fill(if profile_active {
                                theme::BG_SELECTED
                            } else {
                                Color32::TRANSPARENT
                            })
                            .corner_radius(CornerRadius::same(4)),
                        )
                        .on_hover_text("Toggle User Profile Panel");
                    if profile_btn.clicked() {
                        if state.search_panel_open {
                            state.search_panel_open = false;
                            state.show_profile_panel = true;
                        } else {
                            state.show_profile_panel = !state.show_profile_panel;
                        }
                    }

                    // Clickable connection status pill (compact fixed-width container).
                    let (pill_dot, pill_text, pill_w) = match &state.connection {
                        ConnectionState::Connected { .. } => {
                            (theme::STATUS_ONLINE, "Connected", 92.0)
                        }
                        ConnectionState::Connecting => (theme::STATUS_IDLE, "Connecting", 96.0),
                        ConnectionState::Disconnected { .. } => {
                            (theme::STATUS_DND, "Server Offline", 112.0)
                        }
                    };

                    let mut pill_clicked = false;
                    ui.allocate_ui_with_layout(
                        Vec2::new(pill_w, 24.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            let pill_resp = Frame::new()
                                .fill(theme::BG_SIDEBAR)
                                .stroke(Stroke::new(1.0_f32, theme::DIVIDER_SUBTLE))
                                .corner_radius(CornerRadius::same(10))
                                .inner_margin(Margin::symmetric(9, 3))
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 6.0;
                                        let (dot_r, _) = ui.allocate_exact_size(
                                            Vec2::splat(8.0),
                                            Sense::hover(),
                                        );
                                        ui.painter().circle_filled(dot_r.center(), 3.8, pill_dot);
                                        ui.label(
                                            RichText::new(pill_text)
                                                .color(theme::TEXT_NORMAL)
                                                .size(11.5),
                                        );
                                    });
                                })
                                .response
                                .interact(Sense::click())
                                .on_hover_text("Configure server connection");
                            if pill_resp.clicked() {
                                pill_clicked = true;
                            }
                        },
                    );

                    if pill_clicked {
                        state.open_settings_modal();
                    }
                });
            });
        });
}

fn render_empty_state(ui: &mut Ui, state: &mut AppState) {
    ui.centered_and_justified(|ui| {
        ui.vertical_centered(|ui| {
            ui.add_space(40.0);
            ui.label(
                RichText::new("No Direct Message Selected")
                    .color(theme::TEXT_PRIMARY)
                    .strong()
                    .size(20.0),
            );
            ui.add_space(6.0);
            ui.label(
                RichText::new(
                    "Pick a conversation from the sidebar, start a new 1:1 DM, or configure your server.",
                )
                .color(theme::TEXT_MUTED)
                .size(13.5),
            );
            ui.add_space(16.0);
            ui.horizontal(|ui| {
                if widgets::blurple_button(ui, "+ Start a 1:1 DM").clicked() {
                    state.modal = ActiveModal::NewDm;
                }
                if widgets::secondary_button(ui, "Server Settings").clicked() {
                    state.open_settings_modal();
                }
            });
        });
    });
}

fn render_message_feed(ui: &mut Ui, state: &mut AppState) -> Option<MessageAction> {
    render_message_feed_inner(ui, state).0
}

fn render_message_feed_inner(
    ui: &mut Ui,
    state: &mut AppState,
) -> (Option<MessageAction>, f32, egui::Rect, Option<egui::Rect>) {
    let Some(conv) = state.active_conversation().cloned() else {
        return (None, 0.0, egui::Rect::NOTHING, None);
    };
    let current_user = state.current_user.clone();
    let highlighted_id = state.highlighted_message.clone();
    let scroll_target_id = state.scroll_to_message.clone();
    let jumping_to_message = scroll_target_id.is_some();
    let scroll_to_bottom = state.scroll_to_bottom && !jumping_to_message;
    state.scroll_to_bottom = false;

    let mut pending_action: Option<MessageAction> = None;
    let mut found_scroll_target = false;
    let mut highlighted_rect: Option<egui::Rect> = None;

    let scroll = ScrollArea::vertical()
        .id_salt(("chat_feed", &conv.id.0))
        .auto_shrink([false, false])
        .animated(false)
        .stick_to_bottom(!jumping_to_message);

    let scroll_out = scroll.show(ui, |ui| {
        ui.add_space(20.0);

        if conv.has_more_history {
            ui.vertical_centered(|ui| {
                let label = if conv.loading_older_messages {
                    "Loading older messages..."
                } else {
                    "Load older messages"
                };
                let btn = egui::Button::new(
                    RichText::new(label)
                        .color(if conv.loading_older_messages {
                            theme::TEXT_MUTED
                        } else {
                            theme::TEXT_PRIMARY
                        })
                        .size(12.5),
                )
                .fill(theme::BG_SIDEBAR)
                .stroke(Stroke::new(1.0_f32, theme::DIVIDER_DARK))
                .corner_radius(CornerRadius::same(6))
                .min_size(Vec2::new(170.0, 30.0));
                if ui
                    .add_enabled(!conv.loading_older_messages, btn)
                    .clicked()
                {
                    pending_action = Some(MessageAction::LoadOlder(conv.id.clone()));
                }
            });
        } else {
            // Discord-style "beginning of DM history" hero block.
            Frame::new()
                .inner_margin(Margin::symmetric(16, 4))
                .show(ui, |ui| {
                    widgets::draw_avatar(
                        ui,
                        72.0,
                        &conv.peer.initials(),
                        conv.peer.avatar_color.to_color32(),
                        conv.peer.avatar_image.as_deref(),
                        None,
                        theme::BG_CHAT,
                    );
                    ui.add_space(8.0);
                    ui.label(
                        RichText::new(&conv.peer.display_name)
                            .color(theme::TEXT_PRIMARY)
                            .strong()
                            .size(26.0),
                    );
                    ui.label(
                        RichText::new(format!("@{}", conv.peer.handle))
                            .color(theme::TEXT_SECONDARY)
                            .size(16.0),
                    );
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(format!(
                            "This is the beginning of your direct message history with {}.",
                            conv.peer.display_name
                        ))
                        .color(theme::TEXT_MUTED)
                        .size(13.5),
                    );
                });
        }

        ui.add_space(12.0);

        let mut prev_date: Option<chrono::NaiveDate> = None;
        let mut prev_msg: Option<&Message> = None;

        for msg in &conv.messages {
            let local_dt: DateTime<Local> = msg.created_at.with_timezone(&Local);
            let date = local_dt.date_naive();

            // Render centered date divider whenever the calendar date changes.
            if prev_date != Some(date) {
                render_date_divider(ui, &local_dt.format("%B %-d, %Y").to_string());
                prev_date = Some(date);
                prev_msg = None;
            }

            let is_grouped = prev_msg.is_some_and(|p| {
                p.sender_id == msg.sender_id
                    && msg.reply_to.is_none()
                    && (msg.created_at - p.created_at).num_minutes().abs() <= 5
            });

            let is_mine = msg.sender_id == current_user.id;
            let author = if is_mine { &current_user } else { &conv.peer };
            let is_highlighted = highlighted_id.as_ref() == Some(&msg.id);

            // Top spacing between distinct author blocks (compact inside grouped blocks).
            if !is_grouped {
                ui.add_space(12.0);
            }

            let row_id = ui.id().with(("msg_row", &msg.id.0));
            let row_was_hovered = ui.memory(|m| m.data.get_temp::<bool>(row_id).unwrap_or(false));

            let row_bg = if is_highlighted {
                Color32::from_rgb(0x39, 0x3D, 0x52)
            } else if row_was_hovered {
                theme::BG_MESSAGE_HOVER
            } else {
                theme::BG_CHAT
            };

            let row_resp = Frame::new()
                .fill(row_bg)
                .inner_margin(Margin {
                    left: 16,
                    right: 16,
                    top: if is_grouped { 2 } else { 4 },
                    bottom: 4,
                })
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());

                    // 1. Optional Discord-style reply quote header above the message.
                    if let Some(ref reply_id) = msg.reply_to {
                        let (quoted_author, quoted_text) = match conv.find_message(reply_id) {
                            Some(orig) => {
                                let name = if orig.sender_id == current_user.id {
                                    current_user.display_name.clone()
                                } else {
                                    conv.peer.display_name.clone()
                                };
                                (name, truncate_preview(&orig.content, 68))
                            }
                            None => ("Original message".to_string(), "Message deleted".to_string()),
                        };

                        ui.horizontal(|ui| {
                            // Paint Discord's curved reply spine connecting the left gutter to the quote.
                            let (spine_rect, _) =
                                ui.allocate_exact_size(Vec2::new(46.0, 16.0), Sense::hover());
                            let p = ui.painter();
                            let start_x = spine_rect.left() + 20.0;
                            let mid_y = spine_rect.center().y;
                            let stroke = Stroke::new(1.5_f32, theme::DIVIDER_SUBTLE);
                            p.line_segment(
                                [
                                    Pos2::new(start_x, spine_rect.bottom() + 2.0),
                                    Pos2::new(start_x, mid_y),
                                ],
                                stroke,
                            );
                            p.line_segment(
                                [
                                    Pos2::new(start_x, mid_y),
                                    Pos2::new(spine_rect.right() - 2.0, mid_y),
                                ],
                                stroke,
                            );

                            ui.label(
                                RichText::new(format!("@{}", quoted_author))
                                    .color(theme::TEXT_SECONDARY)
                                    .strong()
                                    .size(12.0),
                            );
                            ui.label(
                                RichText::new(quoted_text)
                                    .color(theme::TEXT_MUTED)
                                    .size(12.0),
                            );
                        });
                    }

                    // 2. Message body row (56px left gutter for avatar or hover timestamp).
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = 12.0;

                        if is_grouped {
                            let (gutter_rect, _) =
                                ui.allocate_exact_size(Vec2::new(40.0, 18.0), Sense::hover());
                            if row_was_hovered {
                                ui.painter().text(
                                    gutter_rect.center(),
                                    egui::Align2::CENTER_CENTER,
                                    local_dt.format("%H:%M").to_string(),
                                    egui::FontId::proportional(10.5),
                                    theme::TEXT_MUTED,
                                );
                            }
                        } else {
                            let avatar_resp = widgets::draw_avatar(
                                ui,
                                40.0,
                                &author.initials(),
                                author.avatar_color.to_color32(),
                                author.avatar_image.as_deref(),
                                None,
                                row_bg,
                            );
                            if is_mine
                                && avatar_resp
                                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                                    .on_hover_text("Click to customize profile")
                                    .clicked()
                            {
                                pending_action = Some(MessageAction::EditOwnProfile);
                            }
                        }

                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 3.0;

                            if !is_grouped {
                                ui.horizontal(|ui| {
                                    let name_color = if is_mine {
                                        Color32::from_rgb(0xA6, 0xB1, 0xFF)
                                    } else {
                                        theme::TEXT_PRIMARY
                                    };
                                    let name_text = RichText::new(&author.display_name)
                                        .color(name_color)
                                        .strong()
                                        .size(15.0);
                                    if is_mine {
                                        let name_resp = ui
                                            .add(egui::Label::new(name_text).sense(Sense::click()))
                                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                                            .on_hover_text("Click to customize profile");
                                        if name_resp.clicked() {
                                            pending_action = Some(MessageAction::EditOwnProfile);
                                        }
                                    } else {
                                        ui.label(name_text);
                                    }
                                    ui.label(
                                        RichText::new(format_discord_timestamp(msg.created_at))
                                            .color(theme::TEXT_MUTED)
                                            .size(11.5),
                                    );

                                    // Floating hover action pill on right of the header line.
                                    if row_was_hovered {
                                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                            if let Some(act) =
                                                render_message_actions(ui, &conv.id, msg, is_mine)
                                            {
                                                pending_action = Some(act);
                                            }
                                        });
                                    }
                                });
                            }

                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                let text_color = match msg.delivery {
                                    MessageDelivery::Sending => theme::TEXT_MUTED,
                                    MessageDelivery::Sent => theme::TEXT_NORMAL,
                                    MessageDelivery::Failed => theme::DANGER_RED,
                                };
                                ui.label(RichText::new(&msg.content).color(text_color).size(14.5));

                                if msg.edited_at.is_some() {
                                    ui.label(
                                        RichText::new("(edited)")
                                            .color(theme::TEXT_MUTED)
                                            .size(10.5),
                                    );
                                }
                                if msg.delivery == MessageDelivery::Sending {
                                    ui.label(
                                        RichText::new("sending...")
                                            .color(theme::TEXT_MUTED)
                                            .italics()
                                            .size(10.5),
                                    );
                                } else if msg.delivery == MessageDelivery::Failed {
                                    ui.label(
                                        RichText::new("(failed to send)")
                                            .color(theme::DANGER_RED)
                                            .size(11.0),
                                    );
                                }

                                // Action buttons on hover for compact grouped rows.
                                if is_grouped && row_was_hovered {
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if let Some(act) =
                                            render_message_actions(ui, &conv.id, msg, is_mine)
                                        {
                                            pending_action = Some(act);
                                        }
                                    });
                                }
                            });

                            // 3. Inline image and file attachments.
                            if !msg.attachments.is_empty() {
                                ui.add_space(4.0);
                                let avail_w = ui.available_width().max(180.0);
                                for att in &msg.attachments {
                                    match att.kind {
                                        AttachmentKind::Image {
                                            width,
                                            height,
                                            accent_color,
                                        } => {
                                            let card_w = avail_w.min(280.0);
                                            widgets::draw_image_card(
                                                ui,
                                                &att.filename,
                                                width,
                                                height,
                                                accent_color.to_color32(),
                                                Vec2::new(card_w, 136.0),
                                            );
                                        }
                                        AttachmentKind::File { .. } => {
                                            widgets::draw_file_card(
                                                ui,
                                                &att.filename,
                                                &att.size_label(),
                                                avail_w.min(310.0),
                                            );
                                        }
                                    }
                                    ui.add_space(4.0);
                                }
                            }
                        });
                    });
                })
                .response;

            if is_highlighted {
                highlighted_rect = Some(row_resp.rect);
                let bar = egui::Rect::from_min_max(
                    row_resp.rect.min,
                    Pos2::new(row_resp.rect.left() + 3.0, row_resp.rect.bottom()),
                );
                ui.painter()
                    .rect_filled(bar, CornerRadius::ZERO, theme::BLURPLE);
            }

            if scroll_target_id.as_ref() == Some(&msg.id) {
                found_scroll_target = true;
                row_resp.scroll_to_me(Some(Align::Center));
            }

            let now_hovered = row_resp.hovered() || ui.rect_contains_pointer(row_resp.rect);
            ui.memory_mut(|m| m.data.insert_temp(row_id, now_hovered));

            prev_msg = Some(msg);
        }

        ui.add_space(16.0);
        if scroll_to_bottom {
            ui.scroll_to_cursor(Some(Align::BOTTOM));
        }
    });

    if jumping_to_message {
        if found_scroll_target && state.scroll_to_message_passes > 1 {
            state.scroll_to_message_passes -= 1;
            ui.ctx().request_repaint();
        } else {
            state.scroll_to_message = None;
            state.scroll_to_message_passes = 0;
        }
    }

    (
        pending_action,
        scroll_out.state.offset.y,
        scroll_out.inner_rect,
        highlighted_rect,
    )
}

fn render_message_actions(
    ui: &mut Ui,
    conv_id: &ConversationId,
    msg: &Message,
    is_mine: bool,
) -> Option<MessageAction> {
    let mut act = None;
    Frame::new()
        .fill(theme::BG_SIDEBAR)
        .stroke(Stroke::new(1.0_f32, theme::DIVIDER_DARK))
        .corner_radius(CornerRadius::same(4))
        .inner_margin(Margin::symmetric(4, 1))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                if is_mine
                    && ui
                        .add(
                            egui::Button::new(
                                RichText::new("Delete")
                                    .color(theme::DANGER_RED)
                                    .size(11.0),
                            )
                            .frame(false),
                        )
                        .clicked()
                {
                    act = Some(MessageAction::Delete(conv_id.clone(), msg.id.clone()));
                }
                if is_mine
                    && ui
                        .add(
                            egui::Button::new(
                                RichText::new("Edit")
                                    .color(theme::TEXT_SECONDARY)
                                    .size(11.0),
                            )
                            .frame(false),
                        )
                        .clicked()
                {
                    act = Some(MessageAction::Edit(conv_id.clone(), msg.clone()));
                }
                if ui
                    .add(
                        egui::Button::new(
                            RichText::new("Reply")
                                .color(theme::TEXT_SECONDARY)
                                .size(11.0),
                        )
                        .frame(false),
                    )
                    .clicked()
                {
                    act = Some(MessageAction::Reply(conv_id.clone(), msg.clone()));
                }
            });
        });
    act
}

fn render_date_divider(ui: &mut Ui, label: &str) {
    ui.add_space(10.0);
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 18.0), Sense::hover());
    let painter = ui.painter();

    let galley = painter.layout_no_wrap(
        label.to_string(),
        egui::FontId::proportional(11.5),
        theme::TEXT_MUTED,
    );
    let text_w = galley.size().x + 16.0;
    let y = rect.center().y;
    let cx = rect.center().x;

    let left_end = (cx - text_w * 0.5).max(rect.left() + 16.0);
    let right_start = (cx + text_w * 0.5).min(rect.right() - 16.0);

    painter.line_segment(
        [Pos2::new(rect.left() + 16.0, y), Pos2::new(left_end, y)],
        Stroke::new(1.0_f32, theme::DIVIDER_SUBTLE),
    );
    painter.line_segment(
        [Pos2::new(right_start, y), Pos2::new(rect.right() - 16.0, y)],
        Stroke::new(1.0_f32, theme::DIVIDER_SUBTLE),
    );
    painter.galley(
        Pos2::new(cx - galley.size().x * 0.5, y - galley.size().y * 0.5),
        galley,
        theme::TEXT_MUTED,
    );
    ui.add_space(4.0);
}

fn render_typing_strip(ui: &mut Ui, state: &AppState) {
    let typing_name = state
        .active_conversation()
        .filter(|c| c.peer_typing)
        .map(|c| c.peer.display_name.clone());

    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 20.0), Sense::hover());
    if let Some(name) = typing_name {
        let t = ui.input(|i| i.time);
        let p = ui.painter();
        let base_x = rect.left() + 22.0;
        let cy = rect.center().y;

        for idx in 0..3 {
            let phase = ((t * 5.0) - (idx as f64 * 0.65)).sin();
            let dy = (phase.max(0.0) as f32) * -3.0;
            p.circle_filled(
                Pos2::new(base_x + idx as f32 * 7.5, cy + dy),
                2.4,
                theme::TEXT_PRIMARY,
            );
        }

        p.text(
            Pos2::new(base_x + 26.0, cy),
            egui::Align2::LEFT_CENTER,
            format!("{} is typing...", name),
            egui::FontId::proportional(12.0),
            theme::TEXT_SECONDARY,
        );
    }
}

fn render_composer(ui: &mut Ui, state: &mut AppState) {
    let Some(peer_handle) = state
        .active_conversation()
        .map(|c| c.peer.handle.clone())
    else {
        return;
    };

    Frame::new()
        .fill(theme::BG_CHAT)
        .inner_margin(Margin {
            left: 16,
            right: 16,
            top: 2,
            bottom: 16,
        })
        .show(ui, |ui| {
            // Optional Replying / Editing top attachment bar.
            let has_banner = state.replying_to.is_some() || state.editing.is_some();
            if let Some(reply) = state.replying_to.clone() {
                Frame::new()
                    .fill(theme::BG_SIDEBAR)
                    .corner_radius(CornerRadius {
                        nw: 8,
                        ne: 8,
                        sw: 0,
                        se: 0,
                    })
                    .inner_margin(Margin::symmetric(12, 6))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(format!("Replying to {}", reply.author_name))
                                    .color(theme::TEXT_SECONDARY)
                                    .strong()
                                    .size(12.0),
                            );
                            ui.label(
                                RichText::new(format!("— {}", reply.preview))
                                    .color(theme::TEXT_MUTED)
                                    .size(12.0),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new("×")
                                                .color(theme::TEXT_MUTED)
                                                .size(15.0),
                                        )
                                        .frame(false),
                                    )
                                    .clicked()
                                {
                                    state.cancel_composer_mode();
                                }
                            });
                        });
                    });
            } else if state.editing.is_some() {
                Frame::new()
                    .fill(theme::BG_SIDEBAR)
                    .corner_radius(CornerRadius {
                        nw: 8,
                        ne: 8,
                        sw: 0,
                        se: 0,
                    })
                    .inner_margin(Margin::symmetric(12, 6))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("Editing message")
                                    .color(theme::BLURPLE)
                                    .strong()
                                    .size(12.0),
                            );
                            ui.label(
                                RichText::new("· Press Esc to cancel")
                                    .color(theme::TEXT_MUTED)
                                    .size(12.0),
                            );
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui
                                    .add(
                                        egui::Button::new(
                                            RichText::new("Cancel")
                                                .color(theme::TEXT_SECONDARY)
                                                .size(12.0),
                                        )
                                        .frame(false),
                                    )
                                    .clicked()
                                {
                                    state.cancel_composer_mode();
                                }
                            });
                        });
                    });
            }

            let box_radius = if has_banner {
                CornerRadius {
                    nw: 0,
                    ne: 0,
                    sw: 8,
                    se: 8,
                }
            } else {
                CornerRadius::same(8)
            };

            let mut draft = state.current_draft();
            let mut should_send = false;
            let mut should_cancel = false;

            Frame::new()
                .fill(theme::BG_INPUT)
                .corner_radius(box_radius)
                .inner_margin(Margin::symmetric(12, 8))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        // Discord-style "+" circle button on the left of the input.
                        let (plus_rect, plus_resp) =
                            ui.allocate_exact_size(Vec2::splat(24.0), Sense::click());
                        let p = ui.painter();
                        let circle_col = if plus_resp.hovered() {
                            theme::TEXT_PRIMARY
                        } else {
                            theme::TEXT_SECONDARY
                        };
                        p.circle_filled(plus_rect.center(), 11.0, circle_col);
                        let c = plus_rect.center();
                        p.line_segment(
                            [Pos2::new(c.x - 5.0, c.y), Pos2::new(c.x + 5.0, c.y)],
                            Stroke::new(2.0_f32, theme::BG_INPUT),
                        );
                        p.line_segment(
                            [Pos2::new(c.x, c.y - 5.0), Pos2::new(c.x, c.y + 5.0)],
                            Stroke::new(2.0_f32, theme::BG_INPUT),
                        );
                        plus_resp.on_hover_text(
                            "File attachments can be hooked up once your server supports uploads",
                        );

                        ui.add_space(4.0);

                        // Intercept plain Enter (without Shift) before TextEdit inserts a newline.
                        let enter_without_shift = ui.input(|i| {
                            i.key_pressed(Key::Enter) && !i.modifiers.shift && !i.modifiers.ctrl
                        });
                        let escape_pressed = ui.input(|i| i.key_pressed(Key::Escape));

                        let input_width = (ui.available_width() - 78.0).max(120.0);
                        let hint = if state.editing.is_some() {
                            "Edit your message...".to_string()
                        } else {
                            format!("Message @{}", peer_handle)
                        };

                        let output = TextEdit::multiline(&mut draft)
                            .hint_text(RichText::new(hint).color(theme::TEXT_MUTED))
                            .frame(false)
                            .desired_rows(1)
                            .desired_width(input_width)
                            .lock_focus(true)
                            .show(ui);

                        if output.response.has_focus() {
                            if enter_without_shift {
                                // Remove the trailing newline egui may have added on Enter.
                                if draft.ends_with('\n') {
                                    draft.pop();
                                }
                                should_send = true;
                            } else if escape_pressed && has_banner {
                                should_cancel = true;
                            }
                        }

                        // Send / Save button on the right.
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let label = if state.editing.is_some() {
                                "Save"
                            } else {
                                "Send"
                            };
                            let can_send = !draft.trim().is_empty();
                            let btn_fill = if can_send {
                                theme::BLURPLE
                            } else {
                                theme::BG_SELECTED
                            };
                            let btn_text = if can_send {
                                Color32::WHITE
                            } else {
                                theme::TEXT_MUTED
                            };

                            let btn = egui::Button::new(
                                RichText::new(label).color(btn_text).strong().size(12.5),
                            )
                            .fill(btn_fill)
                            .corner_radius(CornerRadius::same(4))
                            .min_size(Vec2::new(58.0, 28.0));

                            if ui.add_enabled(can_send, btn).clicked() {
                                should_send = true;
                            }
                        });
                    });
                });

            // Subtle outline around composer when editing.
            if state.editing.is_some() {
                let rect = ui.min_rect();
                ui.painter().rect_stroke(
                    rect,
                    CornerRadius::same(8),
                    Stroke::new(1.0_f32, theme::BLURPLE),
                    StrokeKind::Inside,
                );
            }

            state.set_current_draft(draft);
            if should_cancel {
                state.cancel_composer_mode();
            } else if should_send {
                state.submit_composer();
            }
        });
}

fn format_discord_timestamp(ts: DateTime<Utc>) -> String {
    let local: DateTime<Local> = ts.with_timezone(&Local);
    let today = Local::now().date_naive();
    let msg_date = local.date_naive();
    let time_str = local.format("%-I:%M %p");

    if msg_date == today {
        format!("Today at {}", time_str)
    } else if Some(msg_date) == today.pred_opt() {
        format!("Yesterday at {}", time_str)
    } else {
        format!("{} {}", local.format("%m/%d/%Y"), time_str)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration as ChronoDuration;

    use crate::backend::{BackendCommand, BackendEvent, MessagingBackend};
    use crate::models::{DirectConversation, Presence, Rgb, ServerConfig, User, UserId};

    struct TestBackend {
        events: Vec<BackendEvent>,
        me_id: UserId,
    }

    impl MessagingBackend for TestBackend {
        fn send_command(&mut self, cmd: BackendCommand) {
            if let BackendCommand::SendMessage {
                conversation_id,
                local_id,
                content,
                reply_to,
            } = cmd
            {
                self.events.push(BackendEvent::MessageSent {
                    conversation_id: conversation_id.clone(),
                    local_id,
                    message: Message {
                        id: MessageId::random(),
                        conversation_id,
                        sender_id: self.me_id.clone(),
                        content,
                        created_at: Utc::now(),
                        edited_at: None,
                        reply_to,
                        attachments: Vec::new(),
                        delivery: MessageDelivery::Sent,
                    },
                });
            }
        }

        fn poll_events(&mut self) -> Vec<BackendEvent> {
            std::mem::take(&mut self.events)
        }
    }

    fn make_user(id: &str, name: &str, handle: &str) -> User {
        User {
            id: UserId::new(id),
            display_name: name.to_string(),
            handle: handle.to_string(),
            presence: Presence::Online,
            status_text: None,
            about_me: String::new(),
            member_since: "Dec 2026".to_string(),
            avatar_color: Rgb(88, 101, 242),
            banner_color: Rgb(64, 78, 237),
            avatar_image: None,
            banner_image: None,
        }
    }

    fn make_messages(conv_id: &ConversationId, prefix: &str, me: &UserId, peer: &UserId, count: usize) -> Vec<Message> {
        let base = Utc::now() - ChronoDuration::hours(10);
        (0..count)
            .map(|i| Message {
                id: MessageId::new(format!("{prefix}_msg_{i}")),
                conversation_id: conv_id.clone(),
                sender_id: if i % 2 == 0 { peer.id().clone() } else { me.id().clone() },
                content: format!("{prefix} test message number {i} with enough text to occupy normal chat row height"),
                created_at: base + ChronoDuration::minutes((i as i64) * 6),
                edited_at: None,
                reply_to: None,
                attachments: Vec::new(),
                delivery: MessageDelivery::Sent,
            })
            .collect()
    }

    trait UserIdClone {
        fn id(&self) -> &UserId;
    }

    impl UserIdClone for UserId {
        fn id(&self) -> &UserId {
            self
        }
    }

    fn setup_test_state() -> (AppState, ConversationId, ConversationId) {
        let me = make_user("me", "You", "you");
        let peer1 = make_user("peer1", "Maya Lin", "mayalin");
        let peer2 = make_user("peer2", "Devon Park", "devonp");

        let conv1_id = ConversationId::new("conv_1");
        let conv2_id = ConversationId::new("conv_2");

        let conv1 = DirectConversation {
            id: conv1_id.clone(),
            peer: peer1.clone(),
            messages: make_messages(&conv1_id, "c1", &me.id, &peer1.id, 30),
            unread_count: 0,
            peer_typing: false,
            pinned: true,
            note: String::new(),
            has_more_history: false,
            loading_older_messages: false,
        };
        let conv2 = DirectConversation {
            id: conv2_id.clone(),
            peer: peer2.clone(),
            messages: make_messages(&conv2_id, "c2", &me.id, &peer2.id, 30),
            unread_count: 0,
            peer_typing: false,
            pinned: false,
            note: String::new(),
            has_more_history: false,
            loading_older_messages: false,
        };

        let backend = TestBackend {
            me_id: me.id.clone(),
            events: vec![BackendEvent::SyncSnapshot {
                current_user: me,
                conversations: vec![conv1, conv2],
            }],
        };

        let state = AppState::with_backend(ServerConfig::default(), Box::new(backend));
        (state, conv1_id, conv2_id)
    }

    fn step_frames(
        ctx: &egui::Context,
        state: &mut AppState,
        frames: usize,
    ) -> (f32, egui::Rect, Option<egui::Rect>) {
        let mut last = (0.0, egui::Rect::NOTHING, None);
        for frame_idx in 0..frames {
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    Pos2::ZERO,
                    Vec2::new(900.0, 600.0),
                )),
                time: Some(frame_idx as f64 * 0.016),
                ..Default::default()
            };
            let _ = ctx.run(raw, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let (_, offset_y, viewport_rect, highlighted_rect) =
                        render_message_feed_inner(ui, state);
                    last = (offset_y, viewport_rect, highlighted_rect);
                });
            });
        }
        last
    }

    #[test]
    fn jump_to_message_scrolls_and_stays_at_target() {
        let ctx = egui::Context::default();
        let (mut state, conv1_id, conv2_id) = setup_test_state();

        // 1. Initial render with 30 messages starts scrolled to the bottom.
        let (bottom_offset, viewport, _) = step_frames(&ctx, &mut state, 4);
        assert!(
            bottom_offset > 400.0,
            "expected initial feed to start scrolled to bottom, got offset_y={bottom_offset}"
        );

        // 2. Jump to first message (top) and verify offset moves near top and stays there after 4 frames.
        state.jump_to_message(conv1_id.clone(), MessageId::new("c1_msg_0"));
        let (top_offset, _, top_highlight) = step_frames(&ctx, &mut state, 4);
        assert!(
            top_offset < 150.0,
            "expected jump to msg_0 to scroll near top, got offset_y={top_offset}"
        );
        let top_rect = top_highlight.expect("msg_0 should be highlighted");
        assert!(
            top_rect.max.y >= viewport.min.y && top_rect.min.y <= viewport.max.y,
            "msg_0 ({top_rect:?}) should be visible inside viewport ({viewport:?})"
        );
        assert!(
            state.scroll_to_message.is_none(),
            "scroll_to_message should clear after settling"
        );

        // 3. Jump to a middle message (msg_14) and verify it is centered in the viewport and stays there.
        state.jump_to_message(conv1_id.clone(), MessageId::new("c1_msg_14"));
        let (mid_offset, mid_viewport, mid_highlight) = step_frames(&ctx, &mut state, 4);
        assert!(
            mid_offset > top_offset + 100.0 && mid_offset < bottom_offset - 50.0,
            "expected middle jump offset ({mid_offset}) strictly between top ({top_offset}) and bottom ({bottom_offset})"
        );
        let mid_rect = mid_highlight.expect("msg_14 should be highlighted");
        assert!(
            (mid_rect.center().y - mid_viewport.center().y).abs() < 60.0,
            "expected msg_14 ({:?}) to be centered in viewport ({:?})",
            mid_rect.center().y,
            mid_viewport.center().y
        );

        // 4. Jump to a message in another DM (conv2 msg_0) and verify cross-DM switch + scroll to top.
        state.jump_to_message(conv2_id.clone(), MessageId::new("c2_msg_0"));
        let (other_offset, other_viewport, other_highlight) = step_frames(&ctx, &mut state, 4);
        assert_eq!(state.active_conversation_id.as_ref(), Some(&conv2_id));
        assert!(
            other_offset < 150.0,
            "expected cross-DM jump to c2_msg_0 near top, got offset_y={other_offset}"
        );
        let other_rect = other_highlight.expect("c2_msg_0 should be highlighted");
        assert!(
            other_rect.max.y >= other_viewport.min.y && other_rect.min.y <= other_viewport.max.y,
            "c2_msg_0 ({other_rect:?}) should be visible in viewport ({other_viewport:?})"
        );

        // 5. Sending a new message after jumping scrolls back to the bottom.
        state.set_current_draft("Back to the bottom!".to_string());
        state.submit_composer();
        state.poll_backend();
        let (after_send_offset, _, _) = step_frames(&ctx, &mut state, 3);
        assert!(
            after_send_offset > 400.0,
            "expected sending a message to scroll back to bottom, got offset_y={after_send_offset}"
        );
    }
}
