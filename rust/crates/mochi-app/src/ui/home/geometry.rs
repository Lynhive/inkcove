//! 组合首页各区块的位置，并处理点击、悬停说明和键盘顺序。
use super::*;
use crate::ui::interaction::ScrollState;

/// 页面左右留白：宽窗口留得多一些，窄窗口保住内容宽度。
fn page_inset(width: f32) -> f32 {
    if width >= 1100.0 {
        40.0
    } else if width >= 720.0 {
        28.0
    } else {
        16.0
    }
}

/// 两栏布局（继续 + 今天）所需的最小内容宽度。
fn two_columns(width: f32) -> bool {
    width >= side_width() + column_gap() + 440.0
}

/// 排版首页。分析数据加载前后，问候、指标条、继续和今天的点击区域保持不动；
/// 统计只替换数值并在下方补出足迹与回顾。
pub fn layout_with_dashboard(
    analytics: Option<&HomeAnalytics>,
    dashboard: &Dashboard,
    area: Rect,
) -> Layout {
    layout_at(analytics, dashboard, area, chrono::Local::now())
}

pub(super) fn layout_at(
    analytics: Option<&HomeAnalytics>,
    dashboard: &Dashboard,
    area: Rect,
    now: chrono::DateTime<chrono::Local>,
) -> Layout {
    let inset = page_inset(area.width());
    let content = (area.width() - inset * 2.0).min(max_width()).max(1.0);
    let left = area.left + ((area.width() - content) * 0.5).max(0.0);
    let right = left + content;
    let mut b = Builder::new(
        left,
        right,
        area.top + if area.width() >= 720.0 { 36.0 } else { 20.0 },
    );

    b.masthead(analytics, now);
    b.space(24.0);
    b.today_strip(analytics);
    b.space(36.0);

    if two_columns(content) {
        let side = side_width().min(content * 0.42);
        let mut main = b.column(left, right - side - column_gap());
        let mut today = b.column(right - side, right);
        main.continue_column(dashboard, analytics);
        today.today_column(dashboard);
        b.join(vec![main, today]);
    } else {
        b.continue_column(dashboard, analytics);
        b.space(36.0);
        b.today_column(dashboard);
    }

    b.space(48.0);
    b.footprint(analytics);
    if analytics.is_some() {
        b.space(48.0);
        b.reflection(analytics, dashboard);
    }
    b.space(48.0);
    b.discover(analytics, dashboard);

    Layout {
        height: b.y - area.top + 40.0,
        blocks: b.blocks,
    }
}

impl Layout {
    /// C-008：所有可点 block 的 (action, 屏幕矩形)（scroll 已计入）。
    pub fn action_rects(&self, scroll: f32) -> Vec<(Action, Rect)> {
        self.blocks
            .iter()
            .filter_map(|block| {
                block_action(block).map(|action| (action, shift(block_rect(block), -scroll)))
            })
            .collect()
    }

    /// 返回滚动后视口中的首页入口。
    pub fn hit(&self, x: f32, y: f32, scroll: f32) -> Option<Action> {
        if let Some(i) = self.hit_index(x, y, scroll) {
            if let Some(Block::TimelineRow {
                rect,
                checkable: true,
                action: Action::OpenScheduleItem(id),
                ..
            }) = self.blocks.get(i)
            {
                // 左侧时间与圆形复选框区域原位切换完成状态；右侧标题区打开日程详情。
                if x < rect.left + 78.0 {
                    return Some(Action::ToggleScheduleItem(id.clone()));
                }
            }
            return self.action(i);
        }
        let py = y + scroll;
        self.blocks.iter().rev().find_map(|block| match block {
            Block::YearHeatmap { rect, grid } if rect.contains(x, py) => {
                let (idx, ..) = charts::year_hit(grid, x, py)?;
                let (_, _, _, _, date) = grid.cells.get(idx)?;
                (!date.is_empty()).then(|| Action::OpenDailyNote(date.clone()))
            }
            _ => None,
        })
    }

    pub fn hit_index(&self, x: f32, y: f32, scroll: f32) -> Option<usize> {
        self.blocks.iter().rposition(|block| {
            block_action(block).is_some() && shift(block_rect(block), -scroll).contains(x, y)
        })
    }

    pub fn action(&self, index: usize) -> Option<Action> {
        self.blocks.get(index).and_then(block_action)
    }

    pub fn action_rect(&self, index: usize) -> Option<Rect> {
        self.blocks
            .get(index)
            .filter(|b| block_action(b).is_some())
            .map(block_rect)
    }

    /// 指针下的图表标记：年度热力格、柱子或节奏格。
    pub fn inspect(&self, x: f32, y: f32, scroll: f32) -> Option<Inspect> {
        let y = y + scroll;
        self.blocks.iter().enumerate().find_map(|(block, b)| {
            let hit = match b {
                Block::YearHeatmap { rect, grid } if rect.contains(x, y) => {
                    charts::year_hit(grid, x, y)
                }
                Block::ColumnChart { rect, chart } if rect.contains(x, y) => {
                    charts::columns_hit(chart, x, y)
                }
                Block::Rhythm { rect, grid } if rect.contains(x, y) => {
                    charts::rhythm_hit(grid, x, y)
                }
                _ => None,
            }?;
            let (item, anchor, title, detail) = hit;
            Some(Inspect {
                block,
                item,
                anchor,
                title,
                detail,
            })
        })
    }

    pub fn next_action(&self, current: Option<usize>, backwards: bool) -> Option<usize> {
        // 焦点按阅读顺序移动：两栏布局时先遍历左栏再进入右栏，避免在两栏间左右跳动。
        let mut actions: Vec<_> = self
            .blocks
            .iter()
            .enumerate()
            .filter(|(_, b)| block_action(b).is_some())
            .collect();
        let columns = self.columns();
        actions.sort_by(|(_, a), (_, b)| {
            let a = block_rect(a);
            let b = block_rect(b);
            let lane = |r: &Rect| {
                columns
                    .iter()
                    .position(|c| c.contains(r))
                    .unwrap_or(usize::MAX)
            };
            lane(&a)
                .cmp(&lane(&b))
                .then(a.top.total_cmp(&b.top))
                .then(a.left.total_cmp(&b.left))
        });
        let count = actions.len();
        if count == 0 {
            return None;
        }
        let next = match current.and_then(|i| actions.iter().position(|(index, _)| *index == i)) {
            Some(i) if backwards => (i + count - 1) % count,
            Some(i) => (i + 1) % count,
            None if backwards => count - 1,
            None => 0,
        };
        Some(actions[next].0)
    }

    /// 两栏区域：继续栏与今天栏各自的纵向范围。其余入口在栏外，按页面顺序排列。
    fn columns(&self) -> Vec<Lane> {
        let bands: Vec<Rect> = self
            .blocks
            .iter()
            .filter_map(|b| match b {
                Block::BandTitle { rect, title, .. }
                    if title == tr("ui.home.band.continue")
                        || title == tr("ui.home.band.today") =>
                {
                    Some(*rect)
                }
                _ => None,
            })
            .collect();
        if bands.len() != 2 || (bands[0].top - bands[1].top).abs() > 0.5 {
            return Vec::new();
        }
        let top = bands[0].top;
        // 两栏一直延伸到下一个分区标题。
        let bottom = self
            .blocks
            .iter()
            .filter_map(|b| match b {
                Block::BandTitle { rect, .. } if rect.top > top + 1.0 => Some(rect.top),
                _ => None,
            })
            .fold(f32::INFINITY, f32::min);
        let mut lanes: Vec<Lane> = bands
            .iter()
            .map(|r| Lane {
                top,
                bottom,
                left: r.left - 1.0,
                right: f32::INFINITY,
            })
            .collect();
        lanes.sort_by(|a, b| a.left.total_cmp(&b.left));
        // 首栏的右边界是第二栏的左边界；栏外的入口排在两栏之前或之后。
        lanes[0].right = lanes[1].left;
        let mut all = vec![Lane {
            top: f32::NEG_INFINITY,
            bottom: top,
            left: f32::NEG_INFINITY,
            right: f32::INFINITY,
        }];
        all.extend(lanes);
        all.push(Lane {
            top: bottom,
            bottom: f32::INFINITY,
            left: f32::NEG_INFINITY,
            right: f32::INFINITY,
        });
        all
    }
}

struct Lane {
    top: f32,
    bottom: f32,
    left: f32,
    right: f32,
}

impl Lane {
    fn contains(&self, r: &Rect) -> bool {
        let cy = (r.top + r.bottom) * 0.5;
        let cx = (r.left + r.right) * 0.5;
        cy >= self.top - 40.0 && cy < self.bottom && cx >= self.left && cx < self.right
    }
}

pub(super) fn block_rect(b: &Block) -> Rect {
    match b {
        Block::Card { rect }
        | Block::BandTitle { rect, .. }
        | Block::CardTitle { rect, .. }
        | Block::Text { rect, .. }
        | Block::Greeting { rect, .. }
        | Block::QuickAction { rect, .. }
        | Block::Link { rect, .. }
        | Block::Divider { rect }
        | Block::Meter { rect, .. }
        | Block::TimelineRow { rect, .. }
        | Block::Notice { rect, .. }
        | Block::Journal { rect, .. }
        | Block::Resume { rect, .. }
        | Block::Row { rect, .. }
        | Block::Chip { rect, .. }
        | Block::Kpi { rect, .. }
        | Block::Streak { rect, .. }
        | Block::YearHeatmap { rect, .. }
        | Block::Legend { rect }
        | Block::ColumnChart { rect, .. }
        | Block::Rhythm { rect, .. }
        | Block::Fact { rect, .. }
        | Block::Figure { rect, .. }
        | Block::Insight { rect, .. }
        | Block::Tag { rect, .. }
        | Block::Shares { rect, .. }
        | Block::Milestone { rect, .. }
        | Block::Hub { rect, .. }
        | Block::Discover { rect, .. } => *rect,
    }
}

pub(super) fn block_action(b: &Block) -> Option<Action> {
    match b {
        Block::QuickAction { action, .. }
        | Block::Link { action, .. }
        | Block::TimelineRow { action, .. }
        | Block::Journal { action, .. }
        | Block::Resume { action, .. }
        | Block::Row { action, .. }
        | Block::Chip { action, .. }
        | Block::Hub { action, .. }
        | Block::Discover { action, .. } => Some(action.clone()),
        _ => None,
    }
}

pub(super) fn shift(r: Rect, dy: f32) -> Rect {
    Rect::new(r.left, r.top + dy, r.right, r.bottom + dy)
}

/// 滚动上界。
pub fn max_scroll(page: &Layout, area: Rect) -> f32 {
    ScrollState::new(page.height, area.height()).max_offset()
}
