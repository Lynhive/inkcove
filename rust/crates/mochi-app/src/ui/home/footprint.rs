//! 首页下半部分：足迹（年度、写作、节奏）、回顾与积累、探索。
use super::*;

/// 写作柱状图覆盖的天数。
const WRITING_DAYS: usize = 30;

/// 两张卡片能否并排：每张至少要放得下一张可读的图表。
fn side_by_side(b: &Builder) -> bool {
    // 节奏格有 24 列，低于约 420px 时格子窄到难以辨认。
    b.width() >= 2.0 * 420.0 + column_gap()
}

impl Builder {
    pub(super) fn footprint(&mut self, analytics: Option<&HomeAnalytics>) {
        let note = analytics
            .map(|a| {
                msg(
                    "ui.home.band.footprint_note",
                    &[("days", a.range_days.to_string())],
                )
            })
            .unwrap_or_default();
        self.band(tr("ui.home.band.footprint"), &note, None);
        let Some(a) = analytics else {
            let card = self.open_card();
            self.line(tr("ui.home.pending"), TextStyle::Body, true);
            self.close_card(card);
            return;
        };
        self.year(a);
        self.space(gap());
        if side_by_side(self) {
            let lanes = self.split(2, column_gap());
            let mut writing = self.column(lanes[0].0, lanes[0].1);
            let mut rhythm = self.column(lanes[1].0, lanes[1].1);
            writing.writing(a);
            rhythm.rhythm(a);
            // 并排的卡片等高，底边对齐。
            let bottom = writing.y.max(rhythm.y);
            stretch_last_card(&mut writing, bottom);
            stretch_last_card(&mut rhythm, bottom);
            self.join(vec![writing, rhythm]);
        } else {
            self.writing(a);
            self.space(gap());
            self.rhythm(a);
        }
    }

    fn year(&mut self, a: &HomeAnalytics) {
        let card = self.open_card();
        let points = &a.activity.contributions;
        let active = points.iter().filter(|p| p.count > 0).count();
        let meta = if active == 0 {
            tr("ui.home.year.empty").to_owned()
        } else {
            msg("ui.home.year.meta", &[("days", active.to_string())])
        };
        self.card_title(tr("ui.home.year.title"), &meta);
        self.space(4.0);

        let facts = vec![
            (
                tr("ui.home.year.active_days").to_owned(),
                msg(
                    "ui.home.value.days",
                    &[("count", a.streak.active_days_in_range.to_string())],
                ),
            ),
            (
                tr("ui.home.year.longest").to_owned(),
                msg(
                    "ui.home.value.days",
                    &[("count", a.streak.longest.to_string())],
                ),
            ),
            (
                tr("ui.home.year.this_week").to_owned(),
                msg(
                    "ui.home.value.week_days",
                    &[("count", a.streak.active_days_this_week.to_string())],
                ),
            ),
            (
                tr("ui.home.year.words_added").to_owned(),
                msg(
                    "ui.home.value.words",
                    &[("count", grouped(a.writing.total_words_added.max(0)))],
                ),
            ),
        ];
        // 宽屏把四项事实放在热力图右侧一列；窄屏放到下方两两并排。
        let facts_w = 168.0;
        let facts_beside = self.inner_width() >= 640.0 + facts_w;
        let grid_right = if facts_beside {
            self.inner_right() - facts_w - 32.0
        } else {
            self.inner_right()
        };
        let top = self.y;
        let grid = charts::year_grid(points, self.inner_left(), grid_right, self.y);
        let grid_bottom = grid.origin.1 + 7.0 * grid.step - (grid.step - grid.cell);
        let grid_rect = Rect::new(self.inner_left(), self.y, grid_right, grid_bottom);
        self.blocks.push(Block::YearHeatmap {
            rect: grid_rect,
            grid,
        });
        self.y = grid_bottom + 12.0;
        let legend_w = charts::legend_width();
        self.blocks.push(Block::Legend {
            rect: Rect::new(grid_right - legend_w, self.y, grid_right, self.y + 18.0),
        });
        self.y += 18.0;

        let fact_h = 44.0;
        if facts_beside {
            let x = self.inner_right() - facts_w;
            let rows = facts.len() as f32;
            let total = rows * fact_h + (rows - 1.0) * 8.0;
            let mut y = top + ((self.y - top) - total).max(0.0) * 0.5;
            self.blocks.push(Block::Divider {
                rect: Rect::new(x - 16.0, top, x - 15.0, self.y),
            });
            for (label, value) in facts {
                self.blocks.push(Block::Fact {
                    rect: Rect::new(x, y, self.inner_right(), y + fact_h),
                    label,
                    value,
                });
                y += fact_h + 8.0;
            }
            // 事实列比热力图高时，卡片按事实列收口。
            self.y = self.y.max(y - 8.0);
            if let Some(Block::Divider { rect }) = self
                .blocks
                .iter_mut()
                .rev()
                .find(|b| matches!(b, Block::Divider { .. }))
            {
                rect.bottom = self.y;
            }
        } else {
            self.space(16.0);
            let per_row = if self.inner_width() >= 4.0 * 120.0 {
                4
            } else {
                2
            };
            let w = self.inner_width() / per_row as f32;
            let count = facts.len();
            for (i, (label, value)) in facts.into_iter().enumerate() {
                let x = self.inner_left() + (i % per_row) as f32 * w;
                let y = self.y + (i / per_row) as f32 * (fact_h + 8.0);
                self.blocks.push(Block::Fact {
                    rect: Rect::new(x, y, x + w - 8.0, y + fact_h),
                    label,
                    value,
                });
            }
            let rows = count.div_ceil(per_row) as f32;
            self.y += rows * fact_h + (rows - 1.0) * 8.0;
        }
        self.close_card(card);
    }

    fn writing(&mut self, a: &HomeAnalytics) {
        let card = self.open_card();
        let start = a.writing.day.len().saturating_sub(WRITING_DAYS);
        let days = &a.writing.day[start..];
        let total: i64 = days.iter().map(|p| p.words_added.max(0)).sum();
        self.card_title(
            tr("ui.home.writing.title"),
            &msg(
                "ui.home.writing.window",
                &[("days", days.len().to_string())],
            ),
        );
        let peak = days
            .iter()
            .filter(|p| p.words_added > 0)
            .max_by_key(|p| p.words_added);
        let caption = match peak {
            Some(p) => format!(
                "{}{}{}",
                msg(
                    "ui.home.writing.average",
                    &[(
                        "count",
                        grouped((total as f32 / days.len().max(1) as f32).round() as i64)
                    )]
                ),
                " · ",
                msg(
                    "ui.home.writing.peak",
                    &[
                        ("count", grouped(p.words_added)),
                        ("date", short_date(&p.key))
                    ],
                )
            ),
            // 空状态的说明画在图表中央，这里不再重复。
            None => String::new(),
        };
        self.figure(grouped(total), tr("ui.home.unit.words"), caption, None);
        self.space(16.0);
        let chart = charts::daily_columns(
            days,
            self.inner_left(),
            self.inner_right(),
            self.y,
            chart_height(),
            true,
        );
        let bottom = chart.plot.bottom + charts::AXIS_HEIGHT;
        self.blocks.push(Block::ColumnChart {
            rect: Rect::new(self.inner_left(), self.y, self.inner_right(), bottom),
            chart,
        });
        self.y = bottom;
        self.close_card(card);
    }

    fn rhythm(&mut self, a: &HomeAnalytics) {
        let card = self.open_card();
        let has_data = a.activity.hourly.iter().any(|p| p.weight > 0);
        let tag = a
            .persona
            .chronotype
            .as_ref()
            .filter(|_| has_data)
            .map(chronotype_label)
            .unwrap_or_default();
        self.card_title(tr("ui.home.rhythm.title"), "");
        if !tag.is_empty() {
            if let Some(Block::CardTitle { rect, .. }) = self.blocks.last() {
                let title_rect = *rect;
                let w = text::measure(tag, TextStyle::Caption) + 16.0;
                self.blocks.push(Block::Tag {
                    rect: Rect::new(
                        title_rect.right - w,
                        title_rect.top + (title_rect.height() - 22.0) * 0.5,
                        title_rect.right,
                        title_rect.top + (title_rect.height() + 22.0) * 0.5,
                    ),
                    text: tag.to_owned(),
                });
            }
        }
        let summary = if has_data {
            let peak = a.persona.peak_hour.map(|h| format!("{h:02}:00"));
            match (peak, a.persona.busiest_weekday) {
                (Some(hour), Some(day)) => msg(
                    "ui.home.rhythm.peak",
                    &[("hour", hour), ("weekday", weekday_label(day).to_owned())],
                ),
                (Some(hour), None) => msg("ui.home.rhythm.peak_hour", &[("hour", hour)]),
                _ => tr("ui.home.active_hours.empty").to_owned(),
            }
        } else {
            tr("ui.home.active_hours.empty").to_owned()
        };
        self.paragraph(&summary, TextStyle::Body, false, 2);
        self.space(14.0);
        let grid = charts::rhythm_grid(
            &a.activity.hourly,
            self.inner_left(),
            self.inner_right(),
            self.y,
        );
        let bottom =
            grid.origin.1 + 7.0 * grid.step_y - (grid.step_y - grid.cell_h) + charts::AXIS_HEIGHT;
        self.blocks.push(Block::Rhythm {
            rect: Rect::new(self.inner_left(), self.y, self.inner_right(), bottom),
            grid,
        });
        self.y = bottom;
        if has_data {
            self.space(14.0);
            let s = &a.persona.time_of_day_shares;
            let parts = vec![
                (tr("ui.home.rhythm.part.dawn").to_owned(), s.dawn as f32),
                (
                    tr("ui.home.rhythm.part.morning").to_owned(),
                    s.morning as f32,
                ),
                (
                    tr("ui.home.rhythm.part.afternoon").to_owned(),
                    s.afternoon as f32,
                ),
                (tr("ui.home.rhythm.part.night").to_owned(), s.night as f32),
            ];
            let h = 8.0 + 8.0 + TextStyle::Caption.line_height();
            self.blocks.push(Block::Shares {
                rect: Rect::new(self.inner_left(), self.y, self.inner_right(), self.y + h),
                parts,
            });
            self.y += h;
        }
        self.close_card(card);
    }

    /// 大号数值 + 说明。
    pub(super) fn figure(
        &mut self,
        value: String,
        unit: &str,
        caption: String,
        delta: Option<Delta>,
    ) {
        let h = TextStyle::Metric.line_height() + TextStyle::Caption.line_height() + 2.0;
        self.blocks.push(Block::Figure {
            rect: Rect::new(self.inner_left(), self.y, self.inner_right(), self.y + h),
            value,
            unit: unit.to_owned(),
            caption,
            delta,
        });
        self.y += h;
    }

    pub(super) fn reflection(&mut self, analytics: Option<&HomeAnalytics>, dashboard: &Dashboard) {
        let Some(a) = analytics else {
            return;
        };
        self.band(tr("ui.home.band.reflection"), "", None);
        if side_by_side(self) {
            let lanes = self.split(2, column_gap());
            let mut review = self.column(lanes[0].0, lanes[0].1);
            let mut stock = self.column(lanes[1].0, lanes[1].1);
            review.review(a, 0.0);
            stock.stock(a, dashboard);
            // 积累卡更高时，将多出的高度分配给本周柱状图以填满双栏对齐高度。
            let extra = (stock.y - review.y).clamp(0.0, 120.0);
            if extra > 8.0 {
                review = self.column(lanes[0].0, lanes[0].1);
                review.review(a, extra);
            }
            let bottom = review.y.max(stock.y);
            stretch_last_card(&mut review, bottom);
            stretch_last_card(&mut stock, bottom);
            self.join(vec![review, stock]);
        } else {
            self.review(a, 0.0);
            self.space(gap());
            self.stock(a, dashboard);
        }
    }

    fn review(&mut self, a: &HomeAnalytics, extra: f32) {
        let card = self.open_card();
        self.card_title(tr("ui.home.review.title"), tr("ui.home.review.range"));
        let s = &a.streak;
        if a.activity.contributions.iter().all(|p| p.count == 0) {
            self.paragraph(tr("ui.home.review.empty"), TextStyle::Body, true, 3);
            self.close_card(card);
            return;
        }
        let diff = s.this_week_words - s.last_week_words;
        let delta = (s.last_week_words > 0 || s.this_week_words > 0)
            .then(|| Delta {
                text: msg("ui.home.delta.vs_last_week", &[("value", signed(diff))]),
                up: diff > 0,
            })
            .filter(|_| diff != 0);
        self.figure(
            grouped(s.this_week_words.max(0)),
            tr("ui.home.unit.words"),
            tr("ui.home.review.daily").to_owned(),
            delta,
        );
        self.space(14.0);
        let chart = charts::week_columns(
            &a.writing.day,
            self.inner_left(),
            self.inner_right(),
            self.y,
            (chart_height() * 0.55).max(56.0) + extra,
        );
        let bottom = chart.plot.bottom + charts::AXIS_HEIGHT;
        self.blocks.push(Block::ColumnChart {
            rect: Rect::new(self.inner_left(), self.y, self.inner_right(), bottom),
            chart,
        });
        self.y = bottom + 10.0;

        let mut insights = Vec::new();
        let p = &a.persona;
        insights.push((
            Icon::CALENDAR_DAYS,
            if p.average_active_minutes > 0 && s.active_days_this_week > 0 {
                msg(
                    "ui.home.review.active_days_with_time",
                    &[
                        ("days", s.active_days_this_week.to_string()),
                        ("duration", duration(p.average_active_minutes)),
                    ],
                )
            } else {
                msg(
                    "ui.home.review.active_days",
                    &[("days", s.active_days_this_week.to_string())],
                )
            },
        ));
        if s.current > 0 {
            insights.push((
                Icon::FLAME,
                msg(
                    "ui.home.review.streak",
                    &[
                        ("count", s.current.to_string()),
                        ("longest", s.longest.max(s.current).to_string()),
                    ],
                ),
            ));
        }
        for (icon, text) in insights {
            for (i, line) in wrap(&text, TextStyle::Body, self.inner_width() - 28.0, 2)
                .into_iter()
                .enumerate()
            {
                let h = TextStyle::Body.line_height();
                self.blocks.push(Block::Insight {
                    rect: Rect::new(self.inner_left(), self.y, self.inner_right(), self.y + h),
                    icon: (i == 0).then_some(icon),
                    text: line,
                });
                self.y += h;
            }
            self.space(4.0);
        }
        self.y -= 4.0;
        self.close_card(card);
    }

    fn stock(&mut self, a: &HomeAnalytics, dashboard: &Dashboard) {
        let card = self.open_card();
        self.card_title(tr("ui.home.stock.title"), "");
        let words = a.files.total_words as i64;
        let facts = [
            (
                tr("ui.home.statistics.notes"),
                msg(
                    "ui.home.value.notes",
                    &[("count", grouped(a.files.total_notes as i64))],
                ),
            ),
            (
                tr("ui.home.statistics.total_words"),
                msg("ui.home.value.words", &[("count", grouped(words))]),
            ),
            (tr("ui.home.stock.links"), grouped(a.graph.local_link_count)),
        ];
        let w = self.inner_width() / facts.len() as f32;
        let fact_h = 44.0;
        for (i, (label, value)) in facts.into_iter().enumerate() {
            let x = self.inner_left() + i as f32 * w;
            self.blocks.push(Block::Fact {
                rect: Rect::new(x, self.y, x + w - 8.0, self.y + fact_h),
                label: label.to_owned(),
                value,
            });
        }
        self.y += fact_h + 14.0;

        if let Some(target) = next_milestone(words) {
            let previous = previous_milestone(target);
            let ratio = (words - previous) as f32 / (target - previous).max(1) as f32;
            let h = TextStyle::Caption.line_height() + 10.0;
            self.blocks.push(Block::Milestone {
                rect: Rect::new(self.inner_left(), self.y, self.inner_right(), self.y + h),
                label: msg("ui.home.stock.milestone", &[("target", grouped(target))]),
                caption: msg(
                    "ui.home.stock.milestone_left",
                    &[("count", grouped(target - words))],
                ),
                ratio,
            });
            self.y += h + 16.0;
        }

        self.divider();
        self.space(12.0);
        let nodes: Vec<(usize, &DashboardGraphNode)> = dashboard
            .graph
            .nodes
            .iter()
            .enumerate()
            .filter(|(_, n)| n.link_count > 0)
            .take(3)
            .collect();
        if nodes.is_empty() {
            self.paragraph(tr("ui.home.empty.graph"), TextStyle::Body, true, 3);
        } else {
            self.line(tr("ui.home.stock.hubs"), TextStyle::Caption, true);
            self.space(2.0);
            let top = nodes.first().map(|(_, n)| n.link_count).unwrap_or(1).max(1);
            let h = graph_row_height();
            for (i, node) in nodes {
                self.blocks.push(Block::Hub {
                    rect: Rect::new(
                        self.inner_left() - 8.0,
                        self.y,
                        self.inner_right() + 8.0,
                        self.y + h,
                    ),
                    title: node.title.clone(),
                    links: msg(
                        "ui.home.graph.link_count",
                        &[("count", node.link_count.to_string())],
                    ),
                    ratio: node.link_count as f32 / top as f32,
                    action: Action::OpenGraphNode(i),
                });
                self.y += h;
            }
            if a.graph.isolated_note_count > 0 {
                self.space(8.0);
                let text = msg(
                    "ui.home.stock.isolated",
                    &[("count", a.graph.isolated_note_count.to_string())],
                );
                let (left, right) = (self.inner_left(), self.inner_right());
                self.chips(
                    vec![(Icon::WAYPOINTS, text, Action::OpenIsolatedGraph)],
                    left,
                    right,
                );
            }
        }
        if !dashboard.libraries.is_empty() {
            self.space(14.0);
            self.line(tr("ui.home.stock.libraries"), TextStyle::Caption, true);
            self.space(6.0);
            let chips = dashboard
                .libraries
                .iter()
                .take(6)
                .enumerate()
                .map(|(i, lib)| (Icon::BOOK_OPEN, lib.name.clone(), Action::OpenLibrary(i)))
                .collect();
            let (left, right) = (self.inner_left(), self.inner_right());
            self.chips(chips, left, right);
        }
        self.close_card(card);
    }

    /// 探索：按真实使用缺口挑选三个还没怎么用过的功能。
    pub(super) fn discover(&mut self, analytics: Option<&HomeAnalytics>, dashboard: &Dashboard) {
        let picks = discover_picks(analytics, dashboard);
        if picks.is_empty() {
            return;
        }
        self.band(tr("ui.home.band.discover"), "", None);
        let columns = if self.width() >= 3.0 * 220.0 + 2.0 * gap() {
            3
        } else {
            1
        };
        let lanes = self.split(columns, gap());
        let pad = panel_padding();
        let body_w = lanes[0].1 - lanes[0].0 - pad * 2.0 - if columns == 1 { 44.0 } else { 0.0 };
        let entries: Vec<_> = picks
            .into_iter()
            .map(|(icon, title, body, action)| {
                (
                    icon,
                    title,
                    wrap(body, TextStyle::Caption, body_w, 2),
                    action,
                )
            })
            .collect();
        let lines = entries.iter().map(|e| e.2.len()).max().unwrap_or(1) as f32;
        let h = if columns == 1 {
            pad * 2.0 + TextStyle::Title.line_height() + lines * TextStyle::Caption.line_height()
        } else {
            pad * 2.0
                + 32.0
                + 12.0
                + TextStyle::Title.line_height()
                + 2.0
                + lines * TextStyle::Caption.line_height()
        };
        let mut row_top = self.y;
        for (i, (icon, title, body, action)) in entries.into_iter().enumerate() {
            let lane = lanes[i % columns];
            if i > 0 && i % columns == 0 {
                row_top += h + gap();
            }
            self.blocks.push(Block::Discover {
                rect: Rect::new(lane.0, row_top, lane.1, row_top + h),
                icon,
                title: title.to_owned(),
                body,
                action,
            });
        }
        self.y = row_top + h;
    }
}

/// 让列中最后一张卡片延伸到 `bottom`，并排卡片底边对齐。
fn stretch_last_card(b: &mut Builder, bottom: f32) {
    if let Some(Block::Card { rect }) = b
        .blocks
        .iter_mut()
        .rev()
        .find(|block| matches!(block, Block::Card { .. }))
    {
        rect.bottom = bottom;
    }
    b.y = bottom;
}

const MILESTONES: [i64; 9] = [
    1_000, 10_000, 50_000, 100_000, 200_000, 500_000, 1_000_000, 2_000_000, 5_000_000,
];

pub(super) fn next_milestone(words: i64) -> Option<i64> {
    MILESTONES.iter().copied().find(|m| *m > words)
}

fn previous_milestone(target: i64) -> i64 {
    MILESTONES
        .iter()
        .copied()
        .take_while(|m| *m < target)
        .last()
        .unwrap_or(0)
}

/// 按已安装功能、收件箱状态和 AI 使用记录生成首页推荐。
pub(super) fn discover_picks(
    analytics: Option<&HomeAnalytics>,
    dashboard: &Dashboard,
) -> Vec<(Icon, &'static str, &'static str, Action)> {
    use mochi_core::official_packs::OfficialPackId;
    let packs = crate::ui::settings_values::installed_packs();
    let mut picks = Vec::new();
    let ai_unused = packs.supports(OfficialPackId::MochiAi)
        && dashboard.ai_sessions.is_empty()
        && analytics.is_none_or(|a| a.ai.total_sessions == 0);
    if ai_unused {
        picks.push((
            Icon::SPARKLES,
            tr("ui.home.discover.ai.title"),
            tr("ui.home.discover.ai.body"),
            Action::OpenAi,
        ));
    }
    if dashboard.inbox_items.is_empty() {
        picks.push((
            Icon::PEN_LINE,
            tr("ui.home.discover.capture.title"),
            tr("ui.home.discover.capture.body"),
            Action::Capture,
        ));
    }
    picks.push((
        Icon::LAYOUT_GRID,
        tr("ui.home.discover.templates.title"),
        tr("ui.home.discover.templates.body"),
        Action::OpenTemplates,
    ));
    if packs.supports(OfficialPackId::Automations) {
        picks.push((
            Icon::ZAP,
            tr("ui.home.discover.automations.title"),
            tr("ui.home.discover.automations.body"),
            Action::OpenAutomations,
        ));
    }
    if packs.supports(OfficialPackId::DesktopCards) {
        picks.push((
            Icon::MONITOR,
            tr("ui.home.discover.desktop.title"),
            tr("ui.home.discover.desktop.body"),
            Action::OpenDesktopCards,
        ));
    }
    picks.push((
        Icon::BOXES,
        tr("ui.home.discover.marketplace.title"),
        tr("ui.home.discover.marketplace.body"),
        Action::OpenMarketplace,
    ));
    picks.truncate(3);
    picks
}
