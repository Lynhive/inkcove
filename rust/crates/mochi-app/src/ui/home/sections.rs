//! 首页上半部分：问候与快捷操作、今日指标、继续、今天。
use super::*;

/// 快捷操作的顺序即重要性：新建笔记是唯一的主按钮。
fn quick_actions() -> Vec<(Icon, &'static str, Weight, Action)> {
    let packs = crate::ui::settings_values::installed_packs();
    let mut items = vec![
        (
            Icon::FILE_PLUS2,
            tr("ui.home.action.new_note"),
            Weight::Primary,
            Action::NewNote,
        ),
        (
            Icon::PEN_LINE,
            tr("ui.home.action.quick_capture"),
            Weight::Ghost,
            Action::Capture,
        ),
    ];
    if packs.supports(mochi_core::official_packs::OfficialPackId::MochiAi) {
        items.push((
            Icon::SPARKLES,
            tr("ui.home.action.ask_ai"),
            Weight::Ghost,
            Action::OpenAi,
        ));
    }
    if packs.supports(mochi_core::official_packs::OfficialPackId::Pomodoro) {
        items.push((
            Icon::TIMER,
            tr("ui.chrome.panel.pomodoro"),
            Weight::Ghost,
            Action::OpenPomodoro,
        ));
    }
    items.push((
        Icon::UPLOAD,
        tr("ui.home.action.import_file"),
        Weight::Ghost,
        Action::ImportFile,
    ));
    items
}

fn quick_action_width(label: &str) -> f32 {
    // 左右各 14，图标 16，图标与文字间 8。
    text::measure(label, TextStyle::Body) + 52.0
}

impl Builder {
    /// 日期眉题、问候、一句基于真实数据的今日概况，以及快捷操作。
    pub(super) fn masthead(
        &mut self,
        analytics: Option<&HomeAnalytics>,
        now: chrono::DateTime<chrono::Local>,
    ) {
        use chrono::{Datelike, Timelike};
        let eyebrow = msg(
            "ui.home.eyebrow",
            &[
                ("month", now.month().to_string()),
                ("day", now.day().to_string()),
                (
                    "weekday",
                    weekday_label(now.weekday().num_days_from_sunday() as usize).to_owned(),
                ),
            ],
        );
        let greeting = tr(match now.hour() {
            5..=11 => "ui.home.greeting.morning",
            12..=17 => "ui.home.greeting.afternoon",
            18..=22 => "ui.home.greeting.evening",
            _ => "ui.home.greeting.late_night",
        });
        let summary = match analytics {
            None => tr("ui.home.pending").to_owned(),
            Some(a) => match a.today.top_notes.first() {
                Some(top) if top.net_words != 0 || top.save_count > 1 => msg(
                    "ui.home.today.top_note",
                    &[
                        ("title", top.title.clone()),
                        ("saves", top.save_count.to_string()),
                        ("words", signed(top.net_words)),
                    ],
                ),
                _ => today_narrative(&a.today.day, a.streak.current),
            },
        };

        let actions = quick_actions();
        let widths: Vec<f32> = actions
            .iter()
            .map(|(_, l, _, _)| quick_action_width(l))
            .collect();
        let actions_width =
            widths.iter().sum::<f32>() + 8.0 * widths.len().saturating_sub(1) as f32;
        let text_width = text::measure(greeting, TextStyle::Display)
            .max(text::measure(&summary, TextStyle::Body).min(480.0));
        // 宽屏把快捷操作放在问候右侧，与问候底部对齐；放不下就整行移到下方。
        let inline = self.width() >= text_width + actions_width + 48.0;
        let text_right = if inline {
            self.right - actions_width - 32.0
        } else {
            self.right
        };

        let top = self.y;
        let caption_h = TextStyle::Caption.line_height();
        self.blocks.push(Block::Text {
            rect: Rect::new(self.left, self.y, text_right, self.y + caption_h),
            text: eyebrow,
            style: TextStyle::Caption,
            muted: true,
        });
        self.y += caption_h;
        let display_h = TextStyle::Display.line_height();
        self.blocks.push(Block::Greeting {
            rect: Rect::new(self.left, self.y, text_right, self.y + display_h),
            text: greeting.to_owned(),
        });
        self.y += display_h;
        if !summary.is_empty() {
            self.y += 2.0;
            let body_h = TextStyle::Body.line_height();
            self.blocks.push(Block::Text {
                rect: Rect::new(self.left, self.y, text_right, self.y + body_h),
                text: summary,
                style: TextStyle::Body,
                muted: true,
            });
            self.y += body_h;
        }

        let h = action_height();
        let mut x;
        let mut row_top;
        if inline {
            x = self.right - actions_width;
            row_top = self.y - h;
            // 问候区较矮时，按钮不能高过眉题。
            row_top = row_top.max(top);
        } else {
            self.y += 16.0;
            x = self.left;
            row_top = self.y;
        }
        for ((icon, label, weight, action), width) in actions.into_iter().zip(widths) {
            if !inline && x > self.left && x + width > self.right {
                x = self.left;
                row_top += h + 8.0;
            }
            self.blocks.push(Block::QuickAction {
                rect: Rect::new(x, row_top, x + width, row_top + h),
                icon,
                label: label.to_owned(),
                weight,
                action,
            });
            x += width + 8.0;
        }
        if !inline {
            self.y = row_top + h;
        }
    }

    /// 今日四项指标。统计还在计算时保留相同位置，只把数值换成占位。
    pub(super) fn today_strip(&mut self, analytics: Option<&HomeAnalytics>) {
        let card = self.open_card();
        let pad = panel_padding();
        // 指标格自带内边距，卡片顶部和底部的留白由格子承担。
        self.y -= pad;
        let width = self.width();
        let cells = kpi_cells(analytics);
        let per_row = if width >= 4.0 * 168.0 {
            4
        } else if width >= 2.0 * 168.0 {
            2
        } else {
            1
        }
        .min(cells.len().max(1));
        let cell_w = width / per_row as f32;
        let h = tile_height().max(96.0);
        let rows = cells.len().div_ceil(per_row);
        for (i, cell) in cells.into_iter().enumerate() {
            let col = i % per_row;
            let row = i / per_row;
            let rect = Rect::from_size(
                self.left + col as f32 * cell_w,
                self.y + row as f32 * h,
                cell_w,
                h,
            );
            if row > 0 && col == 0 {
                self.blocks.push(Block::Divider {
                    rect: Rect::new(self.left + pad, rect.top, self.right - pad, rect.top + 1.0),
                });
            }
            let divider = col > 0;
            self.blocks.push(match cell {
                KpiCell::Metric {
                    label,
                    value,
                    unit,
                    delta,
                    spark,
                } => Block::Kpi {
                    rect,
                    label,
                    value,
                    unit,
                    delta,
                    spark,
                    divider,
                },
                KpiCell::Streak {
                    label,
                    value,
                    unit,
                    caption,
                    week,
                } => Block::Streak {
                    rect,
                    label,
                    value,
                    unit,
                    caption,
                    week,
                    divider,
                },
            });
        }
        self.y += rows as f32 * h - pad;
        self.close_card(card);
    }

    /// 继续：最近那篇放大，其余最近文档、AI 会话、收件箱排成一张列表，收藏在下方。
    pub(super) fn continue_column(
        &mut self,
        dashboard: &Dashboard,
        analytics: Option<&HomeAnalytics>,
    ) {
        let link = (!dashboard.recent_documents.is_empty())
            .then(|| (tr("ui.home.link.all_recent"), Action::OpenRecentView));
        self.band(tr("ui.home.band.continue"), "", link);
        let now = now_ms();

        match dashboard.recent_documents.first() {
            Some(doc) => self.resume(doc, analytics, now),
            None => {
                let card = self.open_card();
                self.paragraph(
                    tr("ui.home.empty.recent_documents"),
                    TextStyle::Body,
                    true,
                    2,
                );
                self.space(12.0);
                let label = tr("ui.home.action.new_note");
                let w = quick_action_width(label);
                self.blocks.push(Block::QuickAction {
                    rect: Rect::from_size(self.inner_left(), self.y, w, action_height()),
                    icon: Icon::FILE_PLUS2,
                    label: label.to_owned(),
                    weight: Weight::Ghost,
                    action: Action::NewNote,
                });
                self.y += action_height();
                self.close_card(card);
            }
        }

        let mut rows: Vec<(Icon, String, String, String, Action, f32)> = dashboard
            .recent_documents
            .iter()
            .enumerate()
            .skip(1)
            .take(4)
            .map(|(i, doc)| {
                (
                    if doc.favorite {
                        Icon::STAR
                    } else {
                        Icon::FILE_TEXT
                    },
                    doc.title.clone(),
                    doc.subtitle.clone(),
                    relative_time(doc.mtime_ms, now),
                    Action::OpenRecent(i),
                    document_row_height(),
                )
            })
            .collect();
        if let Some(session) = dashboard.ai_sessions.first() {
            rows.push((
                Icon::MESSAGE_SQUARE,
                session.title.clone(),
                format!(
                    "{} · {}",
                    tr("ui.home.metric.ai_messages"),
                    msg(
                        "ui.home.continue.messages",
                        &[("count", session.message_count.to_string())]
                    )
                ),
                relative_time(session.updated_at_ms, now),
                Action::OpenAiSession(session.id.clone()),
                session_row_height(),
            ));
        }
        if let Some(item) = dashboard.inbox_items.first() {
            rows.push((
                Icon::INBOX,
                msg(
                    "ui.home.continue.inbox",
                    &[("count", dashboard.inbox_items.len().to_string())],
                ),
                item.content.clone(),
                relative_time(item.created_at_ms, now),
                Action::OpenInbox,
                inbox_row_height(),
            ));
        }
        if !rows.is_empty() {
            self.space(gap());
            let card = self.open_card();
            // 列表行的悬停底色铺满卡片内边距的一半，行首图标仍与标题对齐。
            self.y -= 8.0;
            let documents = rows
                .iter()
                .filter(|row| matches!(row.4, Action::OpenRecent(_)))
                .count();
            for (index, (icon, title, meta, trailing, action, h)) in rows.into_iter().enumerate() {
                if index == documents && index > 0 {
                    self.space(4.0);
                    self.divider();
                    self.space(4.0);
                }
                self.blocks.push(Block::Row {
                    rect: Rect::new(
                        self.inner_left() - 8.0,
                        self.y,
                        self.inner_right() + 8.0,
                        self.y + h,
                    ),
                    icon,
                    title,
                    meta,
                    trailing,
                    action,
                });
                self.y += h;
            }
            self.y -= 8.0;
            self.close_card(card);
        }

        if !dashboard.favorite_documents.is_empty() {
            self.space(gap() + 4.0);
            let label_h = TextStyle::Caption.line_height();
            let link = tr("ui.home.link.all_favorites");
            let link_w = text::measure(link, TextStyle::Caption) + 20.0;
            self.blocks.push(Block::Text {
                rect: Rect::new(self.left, self.y, self.right - link_w, self.y + label_h),
                text: tr("ui.home.favorite_documents").to_owned(),
                style: TextStyle::Caption,
                muted: true,
            });
            self.blocks.push(Block::Link {
                rect: Rect::new(
                    self.right - link_w,
                    self.y - 4.0,
                    self.right,
                    self.y + label_h + 4.0,
                ),
                text: link.to_owned(),
                action: Action::OpenFavoritesView,
            });
            self.y += label_h + 8.0;
            let chips = dashboard
                .favorite_documents
                .iter()
                .take(6)
                .enumerate()
                .map(|(i, doc)| (Icon::STAR, doc.title.clone(), Action::OpenFavorite(i)))
                .collect();
            self.chips(chips, self.left, self.right);
        }
    }

    fn resume(&mut self, doc: &DashboardDocument, analytics: Option<&HomeAnalytics>, now: i64) {
        let pad = panel_padding();
        let title_w = (self.width() - pad * 2.0 - 48.0).max(80.0);
        let title = wrap(&doc.title, TextStyle::Large, title_w, 2);
        let today = analytics.and_then(|a| {
            let path = mochi_core::paths::forward_slash_path(&doc.path);
            a.today
                .top_notes
                .iter()
                .find(|note| {
                    !note.path.is_empty()
                        && path.ends_with(&mochi_core::paths::to_forward_slashes(&note.path))
                })
                .map(|note| {
                    if note.net_words != 0 {
                        msg(
                            "ui.home.continue.today_words",
                            &[("words", signed(note.net_words))],
                        )
                    } else {
                        msg(
                            "ui.home.continue.today_saves",
                            &[("count", note.save_count.to_string())],
                        )
                    }
                })
        });
        let line_h = TextStyle::Large.line_height();
        let h = pad * 2.0
            + TextStyle::Caption.line_height()
            + 2.0
            + title.len().max(1) as f32 * line_h
            + 10.0
            + TextStyle::Caption.line_height();
        self.blocks.push(Block::Resume {
            rect: Rect::new(self.left, self.y, self.right, self.y + h),
            eyebrow: tr("ui.home.continue.last_edited").to_owned(),
            title,
            location: doc.subtitle.clone(),
            when: relative_time(doc.mtime_ms, now),
            today,
            action: Action::OpenRecent(0),
        });
        self.y += h;
    }

    /// 今天：日程时间线（安装日程扩展时）和今日日记。
    pub(super) fn today_column(&mut self, dashboard: &Dashboard) {
        let has_agenda = crate::ui::settings_values::installed_packs()
            .supports(mochi_core::official_packs::OfficialPackId::Agenda);
        self.band(
            tr("ui.home.band.today"),
            "",
            has_agenda.then(|| (tr("ui.home.link.schedule"), Action::OpenSchedule)),
        );
        if has_agenda {
            self.agenda(dashboard);
            self.space(gap());
        }
        self.journal(&dashboard.journal);
    }

    fn agenda(&mut self, dashboard: &Dashboard) {
        let items = &dashboard.schedule_items;
        let card = self.open_card();
        let done = items
            .iter()
            .filter(|item| matches!(item.status.as_str(), "done" | "completed"))
            .count();
        let meta = if items.is_empty() {
            String::new()
        } else {
            msg(
                "ui.home.schedule.summary",
                &[
                    ("total", items.len().to_string()),
                    ("done", done.to_string()),
                ],
            )
        };
        self.card_title(tr("ui.home.agenda.title"), &meta);
        if items.is_empty() {
            self.paragraph(
                tr("ui.home.schedule.make_time_for_yourself"),
                TextStyle::Body,
                true,
                2,
            );
            self.close_card(card);
            return;
        }
        self.blocks.push(Block::Meter {
            rect: Rect::new(
                self.inner_left(),
                self.y + 2.0,
                self.inner_right(),
                self.y + 6.0,
            ),
            ratio: done as f32 / items.len() as f32,
        });
        self.y += 14.0;

        // 供给侧把进行中和待办排在前面；首页取前五项，再按时间先后画成时间线。
        let mut shown: Vec<&DashboardScheduleItem> = items.iter().take(5).collect();
        shown.sort_by_key(|item| time_order(&item.time_label));
        let count = shown.len();
        let h = schedule_row_height();
        for (i, item) in shown.into_iter().enumerate() {
            let state = item_state(item);
            let mut meta = schedule_kind_label(&item.kind);
            if item.priority == "high" {
                meta = msg("ui.home.schedule.high_priority_kind", &[("kind", meta)]);
            }
            let status = schedule_status_label(&item.status);
            let meta = if meta.is_empty() {
                status.to_owned()
            } else {
                format!("{meta} · {status}")
            };
            let checkable = !item.id.is_empty()
                && item.kind != "日常作息"
                && item.kind != "daily_routine"
                && item.status != "time_passed";
            self.blocks.push(Block::TimelineRow {
                rect: Rect::new(
                    self.inner_left() - 8.0,
                    self.y,
                    self.inner_right() + 8.0,
                    self.y + h,
                ),
                time: item.time_label.clone(),
                title: item.title.clone(),
                meta,
                state,
                checkable,
                first: i == 0,
                last: i + 1 == count,
                action: Action::OpenScheduleItem(item.id.clone()),
            });
            self.y += h;
        }
        if items.len() > count {
            self.space(4.0);
            let label = msg(
                "ui.home.schedule.more",
                &[("count", (items.len() - count).to_string())],
            );
            let w = text::measure(&label, TextStyle::Caption) + 20.0;
            self.blocks.push(Block::Link {
                rect: Rect::from_size(self.inner_left() - 10.0, self.y, w, 28.0),
                text: label,
                action: Action::OpenSchedule,
            });
            self.y += 28.0;
        }
        let mut notices = Vec::new();
        if dashboard.schedule_conflict_count > 0 {
            notices.push(msg(
                "ui.home.schedule.conflict_note",
                &[("count", dashboard.schedule_conflict_count.to_string())],
            ));
        }
        if dashboard.schedule_risk == "high" {
            notices.push(tr("ui.home.schedule.heavy_day").to_owned());
        }
        if !notices.is_empty() {
            self.space(10.0);
            for notice in notices {
                let h = 32.0;
                self.blocks.push(Block::Notice {
                    rect: Rect::new(self.inner_left(), self.y, self.inner_right(), self.y + h),
                    text: notice,
                });
                self.y += h + 6.0;
            }
            self.y -= 6.0;
        }
        self.close_card(card);
    }

    fn journal(&mut self, journal: &DashboardJournal) {
        let pad = panel_padding();
        let width = self.width() - pad * 2.0;
        let (excerpt, meta, cta, action) = if journal.exists {
            let excerpt = if journal.excerpt.trim().is_empty() {
                vec![tr("ui.home.journal_empty_prompt").to_owned()]
            } else {
                wrap(&journal.excerpt, TextStyle::Body, width, 3)
            };
            (
                excerpt,
                msg(
                    "ui.home.journal.word_count",
                    &[("count", journal.words.to_string())],
                ),
                tr("ui.home.journal.continue"),
                Action::OpenJournal,
            )
        } else {
            (
                wrap(
                    tr("ui.home.journal_empty_prompt"),
                    TextStyle::Body,
                    width,
                    2,
                ),
                tr("ui.home.journal.not_created").to_owned(),
                tr("ui.home.journal.start"),
                Action::NewJournal,
            )
        };
        let content = TextStyle::Title.line_height()
            + 8.0
            + excerpt.len() as f32 * TextStyle::Body.line_height()
            + 12.0
            + TextStyle::Caption.line_height();
        let h = (content + pad * 2.0).max(journal_height());
        self.blocks.push(Block::Journal {
            rect: Rect::new(self.left, self.y, self.right, self.y + h),
            title: tr("ui.home.today_journal").to_owned(),
            excerpt,
            meta,
            cta: cta.to_owned(),
            action,
        });
        self.y += h;
    }
}

pub(super) enum KpiCell {
    Metric {
        label: String,
        value: String,
        unit: String,
        delta: Option<Delta>,
        spark: Vec<i64>,
    },
    Streak {
        label: String,
        value: String,
        unit: String,
        caption: String,
        week: Vec<(String, Option<bool>)>,
    },
}

fn delta(diff: i64, key: &str) -> Option<Delta> {
    (diff != 0).then(|| Delta {
        text: msg(key, &[("value", signed(diff))]),
        up: diff > 0,
    })
}

/// 最近 `n` 天（含今天）的某项日值，按日期从旧到新。
fn last_days<T>(points: &[T], n: usize, value: impl Fn(&T) -> i64) -> Vec<i64> {
    let start = points.len().saturating_sub(n);
    points[start..].iter().map(value).collect()
}

pub(super) fn kpi_cells(analytics: Option<&HomeAnalytics>) -> Vec<KpiCell> {
    let has_ai = crate::ui::settings_values::installed_packs()
        .supports(mochi_core::official_packs::OfficialPackId::MochiAi);
    let Some(a) = analytics else {
        let placeholder = |key: &str| KpiCell::Metric {
            label: tr(key).to_owned(),
            value: "—".into(),
            unit: String::new(),
            delta: None,
            spark: Vec::new(),
        };
        let mut cells = vec![
            placeholder("ui.home.metric.words_today"),
            placeholder("ui.home.metric.notes_edited"),
        ];
        if has_ai {
            cells.push(placeholder("ui.home.metric.ai_messages"));
        }
        cells.push(KpiCell::Streak {
            label: tr("ui.home.metric.streak").to_owned(),
            value: "—".into(),
            unit: String::new(),
            caption: String::new(),
            week: Vec::new(),
        });
        return cells;
    };
    let d = &a.today.day;
    let prev = &a.today.previous;
    let baseline = &a.today.baseline;
    // 趋势的最后一格是今天：用今日摘要的实时值，与左侧大数字保持一致。
    let with_today = |mut values: Vec<i64>, today: i64| {
        if let Some(last) = values.last_mut() {
            *last = today.max(0);
        }
        values
    };
    let words_spark = with_today(
        last_days(&a.writing.day, 7, |p| p.words_added.max(0)),
        d.words_added,
    );
    let notes_spark = with_today(
        last_days(&a.writing.day, 7, |p| p.note_count as i64),
        d.notes_edited as i64,
    );
    let ai_spark = with_today(
        last_days(&a.ai.day, 7, |p| {
            p.user_message_count + p.assistant_message_count
        }),
        d.ai_messages,
    );
    let mut cells = vec![
        KpiCell::Metric {
            label: tr("ui.home.metric.words_today").into(),
            value: grouped(d.words_added.max(0)),
            unit: tr("ui.home.unit.words").into(),
            delta: (baseline.days > 0)
                .then(|| {
                    delta(
                        d.words_added - baseline.words_added,
                        "ui.home.delta.vs_baseline",
                    )
                })
                .flatten(),
            spark: words_spark,
        },
        KpiCell::Metric {
            label: tr("ui.home.metric.notes_edited").into(),
            value: d.notes_edited.to_string(),
            unit: tr("ui.home.unit.notes").into(),
            delta: delta(
                d.notes_edited as i64 - prev.notes_edited as i64,
                "ui.home.delta_since_yesterday",
            ),
            spark: notes_spark,
        },
    ];
    if has_ai {
        cells.push(KpiCell::Metric {
            label: tr("ui.home.metric.ai_messages").into(),
            value: d.ai_messages.to_string(),
            unit: tr("ui.home.unit.messages").into(),
            delta: delta(
                d.ai_messages - prev.ai_messages,
                "ui.home.delta_since_yesterday",
            ),
            spark: ai_spark,
        });
    }
    cells.push(KpiCell::Streak {
        label: tr("ui.home.metric.streak").into(),
        value: a.streak.current.to_string(),
        unit: tr("ui.home.unit.days").into(),
        caption: if a.streak.longest > 0 {
            msg(
                "ui.home.streak.longest",
                &[("count", a.streak.longest.to_string())],
            )
        } else {
            String::new()
        },
        week: this_week(&a.activity.contributions),
    });
    cells
}

/// 本周一到周日的活跃情况；今天之后的日子为 `None`。
pub(super) fn this_week(points: &[DailyActivityPoint]) -> Vec<(String, Option<bool>)> {
    let Some(last) = points.last() else {
        return Vec::new();
    };
    // 0 = 周一 … 6 = 周日。
    let today = weekday_of(&last.date).map(|w| (w + 6) % 7).unwrap_or(6);
    let start = points.len().saturating_sub(today + 1);
    (0..7)
        .map(|i| {
            let label = weekday_label((i + 1) % 7).to_owned();
            let active = (i <= today).then(|| points.get(start + i).is_some_and(|p| p.count > 0));
            (label, active)
        })
        .collect()
}

/// 时间线排序：逾期、全天、具体时刻、没有时刻的待办。
fn time_order(label: &str) -> (u8, String) {
    if label == tr("ui.home.schedule.overdue_label") || label == "已逾期" {
        (0, String::new())
    } else if label.len() == 5 && label.as_bytes()[2] == b':' {
        (2, label.to_owned())
    } else if label == "全天" || label.eq_ignore_ascii_case("all day") {
        (1, String::new())
    } else {
        (3, label.to_owned())
    }
}

pub(super) fn item_state(item: &DashboardScheduleItem) -> ItemState {
    match item.status.as_str() {
        "done" | "completed" => ItemState::Done,
        "in_progress" => ItemState::Now,
        "cancelled" | "canceled" | "archived" | "time_passed" => ItemState::Faded,
        _ if item.time_label == "已逾期"
            || item.time_label == tr("ui.home.schedule.overdue_label") =>
        {
            ItemState::Overdue
        }
        _ => ItemState::Upcoming,
    }
}
