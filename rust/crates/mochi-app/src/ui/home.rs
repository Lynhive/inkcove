//! 统计和入口摘要由宿主提供；此模块不查询工作区。
//!
//! 首页自上而下：问候与快捷操作 → 今日指标 → 继续 / 今天 → 足迹 → 回顾与积累 → 探索。

mod builder;
mod charts;
mod footprint;
mod formatting;
mod geometry;
mod models;
mod painting;
#[cfg(all(debug_assertions, windows))]
pub mod preview;
mod sections;

use builder::{wrap, Builder};
use formatting::{
    chronotype_label, compact, duration, grouped, long_date, now_ms, relative_time,
    schedule_kind_label, schedule_status_label, short_date, signed, today_narrative, weekday_label,
    weekday_of,
};
#[cfg(test)]
use geometry::block_action;
use geometry::{block_rect, shift};
pub use geometry::{layout_with_dashboard, max_scroll};
use models::{
    action_height, chart_height, column_gap, document_row_height, gap, graph_row_height, heat_cell,
    heat_gap, inbox_row_height, journal_height, max_width, panel_padding, schedule_row_height,
    session_row_height, side_width, tile_height, Block, Columns, Delta, ItemState, RhythmGrid,
    Weight, YearGrid, CARD_RADIUS, CONTROL_RADIUS,
};
pub use models::{
    Action, Dashboard, DashboardDocument, DashboardGraph, DashboardGraphNode, DashboardInboxItem,
    DashboardJournal, DashboardLibrary, DashboardScheduleItem, DashboardSession, Inspect, Layout,
};
#[allow(unused_imports)]
pub use painting::paint;
pub use painting::{paint_background, paint_interactive};

use std::path::PathBuf;

pub(super) use mochi_i18n::{message as msg, text as tr};

use mochi_core::analytics::{
    DailyActivityPoint, HomeAnalytics, HourlyActivityPoint, WritingTrendPoint,
};

use super::draw::{Align, DrawList, TextStyle};
use super::icons::Icon;
use super::layout::{Edges, Rect};
use super::text;
use super::theme::{self, Palette};

#[cfg(test)]
mod tests;
