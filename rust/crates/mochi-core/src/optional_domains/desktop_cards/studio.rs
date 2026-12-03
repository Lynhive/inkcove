//! 可移植的桌面卡片布局。位置以基点表示（0..10000）。
use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct Studio {
    pub height: u16,
    pub nodes: Vec<Node>,
    pub snap: u16,
    pub accept_drop: bool,
}
impl Default for Studio {
    fn default() -> Self {
        Self {
            height: 100,
            nodes: vec![],
            snap: 250,
            accept_drop: true,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    Text,
    Clock,
    AnalogClock,
    Date,
    Button,
    Shortcut,
    Timer,
    Data,
    AiChat,
    Divider,
}
impl Kind {
    pub const ALL: [Self; 10] = [
        Self::Text,
        Self::Clock,
        Self::AnalogClock,
        Self::Date,
        Self::Button,
        Self::Shortcut,
        Self::Timer,
        Self::Data,
        Self::AiChat,
        Self::Divider,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::Text => mochi_i18n::text("core.desktop_cards.studio.kind.text"),
            Self::Clock => mochi_i18n::text("core.desktop_cards.studio.kind.clock"),
            Self::AnalogClock => mochi_i18n::text("core.desktop_cards.studio.kind.analog_clock"),
            Self::Date => mochi_i18n::text("core.desktop_cards.studio.kind.date"),
            Self::Button => mochi_i18n::text("core.desktop_cards.studio.kind.button"),
            Self::Shortcut => mochi_i18n::text("core.desktop_cards.studio.kind.shortcut"),
            Self::Timer => mochi_i18n::text("core.desktop_cards.studio.kind.timer"),
            Self::Data => mochi_i18n::text("core.desktop_cards.studio.kind.data"),
            Self::AiChat => mochi_i18n::text("core.desktop_cards.studio.kind.ai_chat"),
            Self::Divider => mochi_i18n::text("core.desktop_cards.studio.kind.divider"),
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Trigger {
    Click,
    DoubleClick,
    MouseEnter,
    MouseLeave,
    Interval,
    PageEnter,
    Custom,
}
impl Trigger {
    pub const ALL: [Self; 7] = [
        Self::Click,
        Self::DoubleClick,
        Self::MouseEnter,
        Self::MouseLeave,
        Self::Interval,
        Self::PageEnter,
        Self::Custom,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::Click => mochi_i18n::text("core.desktop_cards.studio.trigger.click"),
            Self::DoubleClick => mochi_i18n::text("core.desktop_cards.studio.trigger.double_click"),
            Self::MouseEnter => mochi_i18n::text("core.desktop_cards.studio.trigger.mouse_enter"),
            Self::MouseLeave => mochi_i18n::text("core.desktop_cards.studio.trigger.mouse_leave"),
            Self::Interval => mochi_i18n::text("core.desktop_cards.studio.trigger.interval"),
            Self::PageEnter => mochi_i18n::text("core.desktop_cards.studio.trigger.page_enter"),
            Self::Custom => mochi_i18n::text("core.desktop_cards.studio.trigger.custom"),
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Action {
    OpenTarget,
    OpenModule,
    SwitchPage,
    ToggleTimer,
    ResetTimer,
    SetText,
    ToggleVisible,
    Emit,
}
impl Action {
    pub const ALL: [Self; 8] = [
        Self::OpenTarget,
        Self::OpenModule,
        Self::SwitchPage,
        Self::ToggleTimer,
        Self::ResetTimer,
        Self::SetText,
        Self::ToggleVisible,
        Self::Emit,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Self::OpenTarget => mochi_i18n::text("core.desktop_cards.studio.action.open_target"),
            Self::OpenModule => mochi_i18n::text("core.desktop_cards.studio.action.open_module"),
            Self::SwitchPage => mochi_i18n::text("core.desktop_cards.studio.action.switch_page"),
            Self::ToggleTimer => mochi_i18n::text("core.desktop_cards.studio.action.toggle_timer"),
            Self::ResetTimer => mochi_i18n::text("core.desktop_cards.studio.action.reset_timer"),
            Self::SetText => mochi_i18n::text("core.desktop_cards.studio.action.set_text"),
            Self::ToggleVisible => {
                mochi_i18n::text("core.desktop_cards.studio.action.toggle_visible")
            }
            Self::Emit => mochi_i18n::text("core.desktop_cards.studio.action.emit"),
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct Binding {
    pub name: String,
    pub trigger: Trigger,
    pub action: Action,
    pub target: String,
    pub value: String,
    pub seconds: u32,
}
impl Default for Binding {
    fn default() -> Self {
        Self {
            name: String::new(),
            trigger: Trigger::Click,
            action: Action::OpenModule,
            target: "home".into(),
            value: String::new(),
            seconds: 60,
        }
    }
}
/// 数据组件怎样呈现绑定到的墨池数据。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Display {
    /// 条目列表。
    #[default]
    List,
    /// 一个大数字：未完成的条目数（没有勾选状态时为条目总数）。
    Count,
    /// 只突出第一条：大标题 + 说明。
    Spotlight,
    /// 已完成 / 总数与进度条，用于待办和日程。
    Progress,
}
impl Display {
    pub const ALL: [Self; 4] = [Self::List, Self::Count, Self::Spotlight, Self::Progress];
    pub fn label(self) -> &'static str {
        match self {
            Self::List => mochi_i18n::text("core.desktop_cards.studio.display.list"),
            Self::Count => mochi_i18n::text("core.desktop_cards.studio.display.count"),
            Self::Spotlight => mochi_i18n::text("core.desktop_cards.studio.display.spotlight"),
            Self::Progress => mochi_i18n::text("core.desktop_cards.studio.display.progress"),
        }
    }
}

/// 数据组件绑定的墨池数据：模块 + 具体对象 + 模块选项 + 条数 + 呈现方式。
///
/// 与分页使用同一套提供器：绑定在快照时被展开成一个隐藏的分页，
/// 因此能读取的数据、读取预算和错误提示都与分页一致。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct DataBinding {
    /// 模块 wire 名；为空时沿用组件的 `target`（旧版配置）。
    pub module: String,
    /// 工作区内的相对路径：知识库、文件夹或具体文件。
    pub sources: Vec<String>,
    /// 模块选项键；为空时使用模块默认选项。
    pub options: Vec<String>,
    /// 最多显示的条目数；0 表示不限制。
    pub limit: u16,
    pub display: Display,
}
pub const MAX_BINDING_SOURCES: usize = 16;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct Node {
    pub id: String,
    pub kind: Kind,
    pub title: String,
    pub target: String,
    pub x: u16,
    pub y: u16,
    pub width: u16,
    pub height: u16,
    pub font_size: u16,
    pub foreground: Option<u32>,
    pub background: Option<u32>,
    pub border: bool,
    pub show_icon: bool,
    pub hidden: bool,
    pub events: Vec<Binding>,
    /// 数据组件的结构化绑定；`None` 时数据组件按 `target` 的模块名读取。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<DataBinding>,
}
impl Default for Node {
    fn default() -> Self {
        Self {
            id: super::new_id("node"),
            kind: Kind::Text,
            title: mochi_i18n::text("desktop.studio.new_component").into(),
            target: String::new(),
            x: 500,
            y: 500,
            width: 4000,
            height: 2000,
            font_size: 24,
            foreground: None,
            background: None,
            border: false,
            show_icon: true,
            hidden: false,
            events: vec![],
            data: None,
        }
    }
}
impl Node {
    /// 数据组件实际读取的模块名：结构化绑定优先，旧版配置回落到 `target`。
    pub fn data_module(&self) -> &str {
        self.data
            .as_ref()
            .map(|d| d.module.as_str())
            .filter(|m| !m.is_empty())
            .unwrap_or(&self.target)
    }
    pub fn display(&self) -> Display {
        self.data.as_ref().map(|d| d.display).unwrap_or_default()
    }
    pub fn new(kind: Kind) -> Self {
        let mut n = Self {
            kind,
            title: kind.label().into(),
            ..Self::default()
        };
        match kind {
            Kind::AnalogClock => {
                n.width = 6000;
                n.height = 6000;
            }
            Kind::Clock => {
                n.font_size = 56;
                n.width = 9000;
                n.target = "%H:%M:%S".into()
            }
            Kind::Date => n.target = mochi_i18n::text("desktop.studio.date_format").into(),
            Kind::Button => {
                n.border = true;
                n.events.push(Binding::default());
            }
            Kind::Shortcut => {
                n.width = 2200;
                n.height = 2200;
                n.font_size = 14;
            }
            Kind::Timer => {
                n.font_size = 48;
                n.width = 9000;
                n.events.push(Binding {
                    action: Action::ToggleTimer,
                    ..Binding::default()
                });
            }
            Kind::Data => {
                // 结构化绑定在设计器或 Agent 用到时才创建；此前以 target 为准，兼容旧写法。
                n.target = "favorites".into();
                n.width = 9000;
                n.height = 5000;
                n.font_size = 16;
            }
            Kind::AiChat => {
                n.width = 9000;
                n.height = 8000;
            }
            Kind::Divider => n.height = 250,
            _ => {}
        }
        n
    }
    pub fn clamp(&mut self) {
        self.width = self.width.clamp(250, 10000);
        self.height = self.height.clamp(100, 10000);
        self.x = self.x.min(10000 - self.width);
        self.y = self.y.min(10000 - self.height);
    }
}
impl Studio {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            (100..=1600).contains(&self.height) && self.nodes.len() <= 256 && self.snap <= 2500,
            mochi_i18n::text("desktop.studio.node_limit")
        );
        ensure!(
            self.nodes.iter().filter(|n| n.kind == Kind::AiChat).count() <= 1,
            mochi_i18n::text("desktop.studio.ai_limit")
        );
        let mut ids = std::collections::HashSet::new();
        for n in &self.nodes {
            ensure!(
                !n.id.is_empty() && n.id.len() <= 160 && ids.insert(&n.id),
                mochi_i18n::text("desktop.studio.node_id")
            );
            ensure!(
                (1..=10000).contains(&n.width)
                    && (1..=10000).contains(&n.height)
                    && n.x as u32 + n.width as u32 <= 10000
                    && n.y as u32 + n.height as u32 <= 10000,
                mochi_i18n::text("desktop.studio.node_bounds")
            );
            ensure!(
                (8..=240).contains(&n.font_size) && n.title.len() <= 4096 && n.target.len() <= 4096,
                mochi_i18n::text("desktop.studio.content_limit")
            );
            ensure!(
                n.foreground.is_none_or(|c| c <= 0xffffff)
                    && n.background.is_none_or(|c| c <= 0xffffff),
                mochi_i18n::text("desktop.studio.color")
            );
            ensure!(
                n.events.len() <= 32,
                mochi_i18n::text("desktop.studio.events_limit")
            );
            if let Some(d) = &n.data {
                ensure!(
                    d.module.len() <= 64
                        && d.sources.len() <= MAX_BINDING_SOURCES
                        && d.options.len() <= 64
                        && d.sources.iter().all(|s| {
                            !s.is_empty()
                                && s.len() <= 1024
                                && !std::path::Path::new(s).is_absolute()
                                && !s.split(['/', '\\']).any(|part| part == "..")
                        })
                        && d.options.iter().all(|o| !o.is_empty() && o.len() <= 64),
                    mochi_i18n::text("desktop.studio.data_binding")
                );
            }
            for b in &n.events {
                ensure!(
                    b.seconds >= 1
                        && b.seconds <= 86400
                        && b.target.len() <= 4096
                        && b.value.len() <= 4096
                        && b.name.len() <= 160,
                    mochi_i18n::text("desktop.studio.event_args")
                );
            }
        }
        Ok(())
    }
    pub fn arrange_shortcuts(&mut self) {
        let count = self
            .nodes
            .iter()
            .filter(|n| n.kind == Kind::Shortcut)
            .count();
        let rows = count.div_ceil(4).max(4);
        self.height = (rows * 25).min(1600) as u16;
        for (i, n) in self
            .nodes
            .iter_mut()
            .filter(|n| n.kind == Kind::Shortcut)
            .enumerate()
        {
            n.x = ((i % 4) * 2500) as u16;
            n.y = ((i / 4) * 10000 / rows) as u16;
            n.width = 2200;
            n.height = 9000 / rows as u16;
        }
    }
    pub fn add_shortcuts(&mut self, paths: &[String]) {
        for path in paths {
            if self.nodes.len() >= 256 {
                break;
            }
            if self
                .nodes
                .iter()
                .any(|n| n.kind == Kind::Shortcut && n.target.eq_ignore_ascii_case(path))
            {
                continue;
            }
            let name = std::path::Path::new(path)
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            let index = self.nodes.len();
            let mut n = Node::new(Kind::Shortcut);
            n.title = name;
            n.target = path.clone();
            n.x = (index % 4) as u16 * 2500;
            n.y = ((index / 4) % 4) as u16 * 2500;
            self.nodes.push(n);
        }
    }
}
/// 将快捷方式移动到当前网格中的插入位置。
pub fn move_shortcut(studio: &mut Studio, id: &str, target: usize) {
    let positions: Vec<_> = studio
        .nodes
        .iter()
        .enumerate()
        .filter(|(_, n)| n.kind == Kind::Shortcut)
        .map(|(i, _)| i)
        .collect();
    let Some(ordinal) = positions.iter().position(|&i| studio.nodes[i].id == id) else {
        return;
    };
    let from = positions[ordinal];
    let to = positions.get(target).copied().unwrap_or(studio.nodes.len());
    let node = studio.nodes.remove(from);
    studio.nodes.insert(
        to.saturating_sub(usize::from(to > from))
            .min(studio.nodes.len()),
        node,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn desktop_studio_validates_coordinates_and_duplicates() {
        let mut s = Studio::default();
        s.nodes.push(Node::new(Kind::Clock));
        assert!(s.validate().is_ok());
        s.nodes.push(s.nodes[0].clone());
        assert!(s.validate().is_err());
        s.nodes.pop();
        s.nodes[0].width = 10001;
        assert!(s.validate().is_err());
    }
    #[test]
    fn desktop_shortcuts_preserve_targets_without_moving_files() {
        let mut s = Studio::default();
        s.add_shortcuts(&[
            "C:/Desktop/readme.lnk".into(),
            "C:/Desktop/readme.lnk".into(),
        ]);
        assert_eq!(s.nodes.len(), 1);
        assert_eq!(s.nodes[0].target, "C:/Desktop/readme.lnk");
        assert_eq!(s.nodes[0].title, "readme");
        assert!(s.validate().is_ok());
    }
}
