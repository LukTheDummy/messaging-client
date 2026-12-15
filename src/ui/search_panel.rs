use chrono::{DateTime, Local};
use egui::{
    Align, Color32, CornerRadius, Frame, Layout, Margin, Pos2, RichText, ScrollArea, Sense, Stroke,
    Ui, Vec2,
};

use crate::models::{AttachmentKind, ConversationId, MessageId};
use crate::state::{truncate_preview, AppState, SearchHit, SearchScope, SearchSection};
use crate::ui::{theme, widgets};

/// Discord-style right-hand Search Results Drawer (`#2B2D31`), divided into
/// **Messages**, **Images**, **Links**, and **Files** sections with per-section counts,
/// scope toggle (`This DM` / `All DMs`), and click-to-jump into the chat feed.
pub fn render_search_panel(ui: &mut Ui, state: &mut AppState) {
    let counts = state.search_counts();
    let results = state.search_results();
    let active_count = counts.for_section(state.search_section);

    // 1. Top Header (48px aligned with chat header): result count + scope toggle + close button.
    Frame::new()
        .fill(theme::BG_USER_PANEL)
        .inner_margin(Margin::symmetric(14, 10))
        .show(ui, |ui| {
            ui.set_min_height(28.0);
            ui.horizontal(|ui| {
                let title = if active_count == 1 {
                    "1 Result".to_string()
                } else {
                    format!("{} Results", active_count)
                };
                ui.label(
                    RichText::new(title)
                        .color(theme::TEXT_PRIMARY)
                        .strong()
                        .size(14.5),
                );

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new("×")
                                    .color(theme::TEXT_SECONDARY)
                                    .size(18.0),
                            )
                            .frame(false),
                        )
                        .on_hover_text("Close Search (Esc)")
                        .clicked()
                    {
                        state.close_search();
                    }

                    // Scope toggle pills: This DM vs All DMs.
                    let all_active = state.search_scope == SearchScope::AllDms;
                    if scope_pill(ui, "All DMs", all_active).clicked() {
                        state.search_scope = SearchScope::AllDms;
                    }
                    if scope_pill(ui, "This DM", !all_active).clicked() {
                        state.search_scope = SearchScope::CurrentDm;
                    }
                });
            });
        });

    // 2. Discord-style Section Tabs bar: Messages | Images | Links | Files.
    Frame::new()
        .fill(theme::BG_USER_PANEL)
        .inner_margin(Margin {
            left: 10,
            right: 10,
            top: 2,
            bottom: 0,
        })
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                for section in SearchSection::all() {
                    let is_active = state.search_section == section;
                    let count = counts.for_section(section);
                    if section_tab(ui, section.label(), count, is_active).clicked() {
                        state.search_section = section;
                    }
                }
            });
        });

    let (sep_rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
    ui.painter()
        .rect_filled(sep_rect, CornerRadius::ZERO, theme::DIVIDER_DARK);

    // 3. Active query / filter status strip.
    if !state.chat_search.trim().is_empty() {
        Frame::new()
            .fill(theme::BG_SIDEBAR)
            .inner_margin(Margin::symmetric(14, 7))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!(
                            "Filtering {} for \"{}\"",
                            state.search_section.label().to_lowercase(),
                            state.chat_search.trim()
                        ))
                        .color(theme::TEXT_MUTED)
                        .size(11.5),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new("Clear")
                                        .color(theme::BLURPLE)
                                        .size(11.5),
                                )
                                .frame(false),
                            )
                            .clicked()
                        {
                            state.chat_search.clear();
                        }
                    });
                });
            });
    }

    // 4. Scrollable results body tailored to each section.
    let mut jump_target: Option<(ConversationId, MessageId)> = None;
    let show_dm_tag = state.search_scope == SearchScope::AllDms;

    ScrollArea::vertical()
        .id_salt("search_results_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            Frame::new()
                .inner_margin(Margin::symmetric(12, 12))
                .show(ui, |ui| {
                    if results.is_empty() {
                        render_empty_search(ui, state);
                        return;
                    }

                    match state.search_section {
                        SearchSection::Images => {
                            if let Some(target) = render_images_section(ui, &results, show_dm_tag) {
                                jump_target = Some(target);
                            }
                        }
                        SearchSection::Links => {
                            if let Some(target) = render_links_section(ui, &results, show_dm_tag) {
                                jump_target = Some(target);
                            }
                        }
                        SearchSection::Files => {
                            if let Some(target) = render_files_section(ui, &results, show_dm_tag) {
                                jump_target = Some(target);
                            }
                        }
                        SearchSection::Messages => {
                            if let Some(target) = render_messages_section(ui, &results, show_dm_tag)
                            {
                                jump_target = Some(target);
                            }
                        }
                    }
                });
        });

    if let Some((cid, mid)) = jump_target {
        state.jump_to_message(cid, mid);
    }
}

fn scope_pill(ui: &mut Ui, label: &str, active: bool) -> egui::Response {
    let btn = egui::Button::new(
        RichText::new(label)
            .color(if active {
                Color32::WHITE
            } else {
                theme::TEXT_MUTED
            })
            .size(11.0),
    )
    .fill(if active {
        theme::BLURPLE
    } else {
        theme::BG_SIDEBAR
    })
    .corner_radius(CornerRadius::same(4))
    .min_size(Vec2::new(0.0, 22.0));
    ui.add(btn)
}

fn section_tab(ui: &mut Ui, label: &str, count: usize, active: bool) -> egui::Response {
    let text = if count > 0 {
        format!("{} ({})", label, count)
    } else {
        label.to_string()
    };
    let (rect, resp) = ui.allocate_exact_size(
        Vec2::new((text.len() as f32 * 6.4 + 14.0).max(58.0), 30.0),
        Sense::click(),
    );

    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        let text_color = if active {
            theme::TEXT_PRIMARY
        } else if resp.hovered() {
            theme::TEXT_NORMAL
        } else {
            theme::TEXT_MUTED
        };

        p.text(
            Pos2::new(rect.center().x, rect.center().y - 1.0),
            egui::Align2::CENTER_CENTER,
            text,
            egui::FontId::proportional(11.5),
            text_color,
        );

        if active {
            let underline = egui::Rect::from_min_max(
                Pos2::new(rect.left() + 4.0, rect.bottom() - 2.5),
                Pos2::new(rect.right() - 4.0, rect.bottom()),
            );
            p.rect_filled(underline, CornerRadius::same(1), theme::BLURPLE);
        }
    }

    resp
}

fn render_empty_search(ui: &mut Ui, state: &AppState) {
    ui.add_space(36.0);
    ui.vertical_centered(|ui| {
        ui.label(
            RichText::new(format!("No {} found", state.search_section.label().to_lowercase()))
                .color(theme::TEXT_PRIMARY)
                .strong()
                .size(15.0),
        );
        ui.add_space(6.0);
        ui.label(
            RichText::new(if state.chat_search.trim().is_empty() {
                "Try switching tabs or searching across All DMs."
            } else {
                "Try a different keyword or switch between This DM and All DMs."
            })
            .color(theme::TEXT_MUTED)
            .size(12.5),
        );
    });
}

fn render_messages_section(
    ui: &mut Ui,
    hits: &[SearchHit],
    show_dm_tag: bool,
) -> Option<(ConversationId, MessageId)> {
    let mut jump = None;
    for hit in hits {
        if let Some(target) = render_result_card(ui, hit, show_dm_tag, |ui| {
            ui.label(
                RichText::new(truncate_preview(&hit.message.content, 160))
                    .color(theme::TEXT_NORMAL)
                    .size(13.0),
            );
            if !hit.message.attachments.is_empty() {
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    for att in &hit.message.attachments {
                        let tag = if att.is_image() {
                            format!("[Image: {}]", att.filename)
                        } else {
                            format!("[File: {}]", att.filename)
                        };
                        Frame::new()
                            .fill(theme::BG_RAIL)
                            .corner_radius(CornerRadius::same(4))
                            .inner_margin(Margin::symmetric(6, 2))
                            .show(ui, |ui| {
                                ui.label(RichText::new(tag).color(theme::TEXT_SECONDARY).size(11.0));
                            });
                    }
                });
            }
        }) {
            jump = Some(target);
        }
        ui.add_space(8.0);
    }
    jump
}

fn render_images_section(
    ui: &mut Ui,
    hits: &[SearchHit],
    show_dm_tag: bool,
) -> Option<(ConversationId, MessageId)> {
    let mut jump = None;
    for hit in hits {
        if let Some(target) = render_result_card(ui, hit, show_dm_tag, |ui| {
            let card_w = (ui.available_width() - 4.0).clamp(180.0, 290.0);
            for att in &hit.message.attachments {
                if let AttachmentKind::Image {
                    width,
                    height,
                    accent_color,
                } = att.kind
                {
                    let resp = widgets::draw_image_card(
                        ui,
                        &att.filename,
                        width,
                        height,
                        accent_color.to_color32(),
                        Vec2::new(card_w, 126.0),
                    );
                    if resp.clicked() {
                        jump = Some((hit.conversation_id.clone(), hit.message.id.clone()));
                    }
                    ui.add_space(4.0);
                }
            }
            if !hit.message.content.trim().is_empty() {
                ui.label(
                    RichText::new(truncate_preview(&hit.message.content, 90))
                        .color(theme::TEXT_MUTED)
                        .size(12.0),
                );
            }
        }) {
            jump = Some(target);
        }
        ui.add_space(8.0);
    }
    jump
}

fn render_links_section(
    ui: &mut Ui,
    hits: &[SearchHit],
    show_dm_tag: bool,
) -> Option<(ConversationId, MessageId)> {
    let mut jump = None;
    for hit in hits {
        if let Some(target) = render_result_card(ui, hit, show_dm_tag, |ui| {
            for url in hit.message.extracted_links() {
                Frame::new()
                    .fill(theme::BG_RAIL)
                    .corner_radius(CornerRadius::same(4))
                    .inner_margin(Margin::symmetric(8, 5))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(truncate_preview(&url, 44))
                                .color(Color32::from_rgb(0x00, 0xA8, 0xFC))
                                .size(12.0),
                        );
                    });
                ui.add_space(4.0);
            }
            ui.label(
                RichText::new(truncate_preview(&hit.message.content, 110))
                    .color(theme::TEXT_MUTED)
                    .size(12.0),
            );
        }) {
            jump = Some(target);
        }
        ui.add_space(8.0);
    }
    jump
}

fn render_files_section(
    ui: &mut Ui,
    hits: &[SearchHit],
    show_dm_tag: bool,
) -> Option<(ConversationId, MessageId)> {
    let mut jump = None;
    for hit in hits {
        if let Some(target) = render_result_card(ui, hit, show_dm_tag, |ui| {
            let max_w = (ui.available_width() - 4.0).max(160.0);
            for att in &hit.message.attachments {
                if att.is_file() {
                    let resp = widgets::draw_file_card(ui, &att.filename, &att.size_label(), max_w);
                    if resp.clicked() {
                        jump = Some((hit.conversation_id.clone(), hit.message.id.clone()));
                    }
                    ui.add_space(4.0);
                }
            }
            if !hit.message.content.trim().is_empty() {
                ui.label(
                    RichText::new(truncate_preview(&hit.message.content, 90))
                        .color(theme::TEXT_MUTED)
                        .size(12.0),
                );
            }
        }) {
            jump = Some(target);
        }
        ui.add_space(8.0);
    }
    jump
}

fn render_result_card(
    ui: &mut Ui,
    hit: &SearchHit,
    show_dm_tag: bool,
    body: impl FnOnce(&mut Ui),
) -> Option<(ConversationId, MessageId)> {
    let mut clicked_jump = false;
    let card_id = ui.id().with(("search_hit", &hit.message.id.0));
    let was_hovered = ui.memory(|m| m.data.get_temp::<bool>(card_id).unwrap_or(false));

    let resp = Frame::new()
        .fill(theme::BG_CHAT)
        .stroke(Stroke::new(
            1.0_f32,
            if was_hovered {
                theme::BLURPLE
            } else {
                theme::DIVIDER_DARK
            },
        ))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::same(10))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());

            if show_dm_tag {
                ui.label(
                    RichText::new(format!("DM with @{}", hit.peer_handle))
                        .color(theme::TEXT_MUTED)
                        .size(10.5),
                );
                ui.add_space(2.0);
            }

            // Author header + timestamp + Jump button.
            ui.horizontal(|ui| {
                widgets::draw_avatar(
                    ui,
                    24.0,
                    &hit.author_initials,
                    hit.author_color.to_color32(),
                    hit.author_avatar_image.as_deref(),
                    None,
                    theme::BG_CHAT,
                );
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ui.label(
                        RichText::new(&hit.author_name)
                            .color(theme::TEXT_PRIMARY)
                            .strong()
                            .size(13.0),
                    );
                    let local: DateTime<Local> = hit.message.created_at.with_timezone(&Local);
                    ui.label(
                        RichText::new(local.format("%b %-d, %-I:%M %p").to_string())
                            .color(theme::TEXT_MUTED)
                            .size(10.5),
                    );
                });

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let jump_btn = egui::Button::new(
                        RichText::new("Jump")
                            .color(theme::TEXT_PRIMARY)
                            .size(11.0),
                    )
                    .fill(if was_hovered {
                        theme::BLURPLE
                    } else {
                        theme::BG_SIDEBAR
                    })
                    .corner_radius(CornerRadius::same(4))
                    .min_size(Vec2::new(42.0, 22.0));
                    if ui.add(jump_btn).clicked() {
                        clicked_jump = true;
                    }
                });
            });

            ui.add_space(6.0);
            body(ui);
        })
        .response;

    let now_hovered = resp.hovered() || ui.rect_contains_pointer(resp.rect);
    ui.memory_mut(|m| m.data.insert_temp(card_id, now_hovered));

    if clicked_jump {
        Some((hit.conversation_id.clone(), hit.message.id.clone()))
    } else {
        None
    }
}
