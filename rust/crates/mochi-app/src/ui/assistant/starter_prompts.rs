//! 空白 AI 对话的引导抬头与随机预设问题卡片的布局和绘制。
use super::*;

#[derive(Debug, Clone)]
pub struct LaidStarterPrompts {
    pub hero_top: f32,
    pub open_settings: Option<Rect>,
    pub card: Option<Rect>,
    pub shuffle: Option<Rect>,
    pub buttons: Vec<(Rect, String)>,
}

/// 计算空白对话区的布局（无论是否已配置 API 均展示随机预设问题），并写入可点击命中项。
pub(super) fn layout_empty(s: &State, messages: Rect, out: &mut Layout) {
    let questions: Vec<String> = s
        .starter_prompts
        .iter()
        .filter_map(|id| mochi_core::ai::starter_prompts::find(id))
        .map(|prompt| prompt.question().to_owned())
        .collect();

    let hero_h = if s.provider_missing {
        88.0
    } else {
        let title_h = if s.standalone {
            TextStyle::Display.line_height().max(40.0)
        } else {
            36.0
        };
        title_h + 8.0 + 20.0
    };

    let max_card_w = if s.standalone { 560.0 } else { 440.0 };
    let card_w = (messages.width() - MSG_PAD_X * 2.0).clamp(160.0, max_card_w);
    let inner_w = (card_w - 24.0).max(80.0);
    let text_w = (inner_w - 20.0).max(20.0);

    let mut rel_buttons: Vec<(Rect, String)> = Vec::with_capacity(questions.len());
    let mut btn_y = 0.0f32;
    for q in questions {
        let lines_h =
            wrapped_height(&q, text_w, TextStyle::Small, None).max(TextStyle::Small.line_height());
        let btn_h = (lines_h + 10.0).max(28.0);
        rel_buttons.push((Rect::new(0.0, btn_y, inner_w, btn_y + btn_h), q));
        btn_y += btn_h + 6.0;
    }
    let has_card = !rel_buttons.is_empty();
    let buttons_total_h = if has_card {
        (btn_y - 6.0).max(0.0)
    } else {
        0.0
    };
    let card_header_h = 28.0;
    let card_h = if has_card {
        card_header_h + 6.0 + buttons_total_h + 10.0
    } else {
        0.0
    };
    let gap = if has_card { 18.0 } else { 0.0 };
    let total_h = hero_h + gap + card_h;

    let top_in_content = if total_h + 32.0 <= messages.height() {
        (messages.height() - total_h) * 0.44
    } else {
        16.0
    };
    out.content_height = if total_h + 32.0 > messages.height() {
        top_in_content + total_h + 16.0
    } else {
        0.0
    };

    let hero_top = messages.top + top_in_content - s.scroll;
    let cx = messages.left + messages.width() * 0.5;

    let open_settings = if s.provider_missing {
        let r = Rect::new(cx - 48.0, hero_top + 60.0, cx + 48.0, hero_top + 88.0);
        out.entries.push((r, Hit::OpenSettings));
        Some(r)
    } else {
        None
    };

    let (card, shuffle, buttons) = if has_card {
        let card_left = cx - card_w * 0.5;
        let card_top = hero_top + hero_h + gap;
        let card_rect = Rect::new(card_left, card_top, card_left + card_w, card_top + card_h);

        let shuffle_label = tr("ui.assistant.starter.shuffle");
        let shuffle_w = (text::measure(shuffle_label, TextStyle::Caption) + 16.0).clamp(48.0, 96.0);
        let shuffle_rect = Rect::new(
            card_rect.right - 10.0 - shuffle_w,
            card_rect.top + 5.0,
            card_rect.right - 10.0,
            card_rect.top + 27.0,
        );
        out.entries.push((shuffle_rect, Hit::StarterPromptRefresh));

        let mut abs_buttons = Vec::with_capacity(rel_buttons.len());
        for (idx, (rel, q)) in rel_buttons.into_iter().enumerate() {
            let r = Rect::new(
                card_rect.left + 12.0 + rel.left,
                card_rect.top + card_header_h + 6.0 + rel.top,
                card_rect.left + 12.0 + rel.right,
                card_rect.top + card_header_h + 6.0 + rel.bottom,
            );
            out.entries.push((r, Hit::StarterPrompt(idx)));
            abs_buttons.push((r, q));
        }
        (Some(card_rect), Some(shuffle_rect), abs_buttons)
    } else {
        (None, None, Vec::new())
    };

    out.starter_prompts = Some(LaidStarterPrompts {
        hero_top,
        open_settings,
        card,
        shuffle,
        buttons,
    });
}

/// 绘制空白对话抬头（未配置或已配置 API）以及下方的随机预设问题卡片。
pub(super) fn paint_empty(list: &mut DrawList, mr: Rect, s: &State, lay: &Layout, p: &Palette) {
    let Some(empty) = &lay.starter_prompts else {
        return;
    };
    let top = empty.hero_top;

    if s.provider_missing {
        list.text_aligned(
            Rect::new(mr.left + 12.0, top, mr.right - 12.0, top + 24.0),
            tr("ui.assistant.provider_missing.title"),
            TextStyle::Search,
            p.muted,
            Align::Center,
        );
        list.text_aligned(
            Rect::new(mr.left + 12.0, top + 28.0, mr.right - 12.0, top + 48.0),
            if mr.width() < 400.0 {
                tr("ui.assistant.provider_missing.short_hint")
            } else {
                tr("ui.assistant.provider_missing.hint")
            },
            TextStyle::Body,
            p.muted,
            Align::Center,
        );
        if let Some(r) = empty.open_settings {
            crate::ui::workspace_ui::button(
                list,
                r,
                tr("ui.common.open_settings"),
                None,
                true,
                s.hover_hit == Some(Hit::OpenSettings),
                p,
            );
        }
    } else {
        let title_height = if s.standalone {
            TextStyle::Display.line_height().max(40.0)
        } else {
            36.0
        };
        let subtitle_top = top + title_height + 8.0;
        list.text_aligned(
            Rect::new(mr.left + 16.0, top, mr.right - 16.0, top + title_height),
            if s.standalone {
                tr("ui.assistant.empty.standalone_title")
            } else {
                tr("ui.assistant.empty.panel_title")
            },
            if s.standalone {
                TextStyle::Display
            } else {
                TextStyle::Search
            },
            p.foreground,
            Align::Center,
        );
        list.text_aligned(
            Rect::new(
                mr.left + 12.0,
                subtitle_top,
                mr.right - 12.0,
                subtitle_top + 20.0,
            ),
            if s.standalone && mr.width() < 500.0 {
                tr("ui.assistant.empty.standalone_short")
            } else if s.standalone {
                tr("ui.assistant.empty.standalone_hint")
            } else {
                tr("ui.assistant.empty.panel_hint")
            },
            TextStyle::Caption,
            p.muted,
            Align::Center,
        );
    }

    let Some(card) = empty.card else {
        return;
    };
    let radius = super::card_radius();
    list.rounded_rect(card, radius, theme::mix(p.surface_muted, p.surface, 0.5));
    list.rounded_border(card, radius, p.border);

    let shuffle_left = empty
        .shuffle
        .map(|r| r.left - 6.0)
        .unwrap_or(card.right - 12.0);
    let header_title = if s.provider_missing {
        tr("ui.assistant.starter.offline_title")
    } else {
        tr("ui.assistant.starter.title")
    };
    let title_rect = Rect::new(
        card.left + 12.0,
        card.top + 7.0,
        shuffle_left.max(card.left + 40.0),
        card.top + 25.0,
    );
    list.text(
        title_rect,
        text::ellipsize(header_title, TextStyle::Caption, title_rect.width()),
        TextStyle::Caption,
        p.muted,
    );

    if let Some(shuffle_rect) = empty.shuffle {
        let hovered = s.hover_hit == Some(Hit::StarterPromptRefresh);
        if hovered {
            list.rounded_rect(shuffle_rect, 4.0, p.surface_elevated);
            list.rounded_border(shuffle_rect, 4.0, p.accent);
        }
        list.text_aligned(
            shuffle_rect,
            tr("ui.assistant.starter.shuffle"),
            TextStyle::Caption,
            if hovered { p.accent } else { p.muted },
            Align::Center,
        );
    }

    for (idx, (r, q)) in empty.buttons.iter().enumerate() {
        let is_hovered = s.hover_hit == Some(Hit::StarterPrompt(idx));
        let btn_bg = if is_hovered {
            p.surface_elevated
        } else {
            p.surface
        };
        list.rounded_rect(*r, theme::RADIUS_CONTROL, btn_bg);
        list.rounded_border(
            *r,
            theme::RADIUS_CONTROL,
            if is_hovered { p.accent } else { p.border },
        );
        let text_rect = Rect::new(r.left + 10.0, r.top + 5.0, r.right - 10.0, r.bottom - 5.0);
        paint_wrapped_text(list, q, text_rect, TextStyle::Small, p.foreground, None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::draw::DrawCmd;

    const AREA: Rect = Rect {
        left: 780.0,
        top: 72.0,
        right: 1200.0,
        bottom: 800.0,
    };

    fn texts(list: &DrawList) -> Vec<String> {
        list.cmds()
            .iter()
            .filter_map(|cmd| match cmd {
                DrawCmd::Text { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn empty_state_renders_starter_prompts_with_and_without_provider() {
        for provider_missing in [false, true] {
            let mut s = State::default();
            s.provider_missing = provider_missing;
            let lay = layout(&s, AREA);
            assert_eq!(
                lay.rect_of(Hit::OpenSettings).is_some(),
                provider_missing,
                "provider_missing={provider_missing}"
            );
            assert!(lay.rect_of(Hit::StarterPromptRefresh).is_some());
            let composer = lay.composer_rect.unwrap();
            for i in 0..mochi_core::ai::starter_prompts::DEFAULT_COUNT {
                let rect = lay
                    .rect_of(Hit::StarterPrompt(i))
                    .expect("缺少预设问题命中项");
                assert!(
                    rect.bottom <= lay.messages_rect.bottom && rect.bottom <= composer.top,
                    "预设问题不能越界压住输入区: {rect:?} vs {composer:?}"
                );
            }
            let mut list = DrawList::new();
            paint(
                &mut list,
                AREA,
                &s,
                &lay,
                false,
                theme::tokens().palette(false),
            );
            let rendered = texts(&list);
            assert!(rendered.iter().any(|t| t == "换一批"), "{rendered:?}");
            assert!(list.finish().is_ok());
        }
    }

    #[test]
    fn short_viewport_enables_scrolling_and_clips_starter_hits() {
        let tiny = Rect {
            left: 0.0,
            top: 0.0,
            right: 320.0,
            bottom: 340.0,
        };
        let mut s = State::default();
        s.provider_missing = true;
        let lay = layout(&s, tiny);
        assert!(lay.content_height > lay.messages_rect.height());
        let composer = lay.composer_rect.unwrap();
        for (rect, hit) in &lay.entries {
            if matches!(
                hit,
                Hit::StarterPrompt(_) | Hit::StarterPromptRefresh | Hit::OpenSettings
            ) {
                assert!(rect.top >= lay.messages_rect.top);
                assert!(rect.bottom <= lay.messages_rect.bottom);
                assert!(rect.bottom <= composer.top);
            }
        }
    }
}
