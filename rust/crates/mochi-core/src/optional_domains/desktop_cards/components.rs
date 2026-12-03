//! 用户组件库：把设计工作台里的一组组件保存下来，在任何卡片里复用、导入导出或交给 Agent 管理。
//!
//! 组件里的坐标相对组件自身的外框（0..10000 基点），插入时再映射到目标画布的位置和尺寸。
//! 插入采用值复制语义：卡片内保存独立的组件副本，分享卡片时无需依赖接收方的组件库。
use super::studio::{Kind, Node, Studio};
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const COMPONENTS_FILE: &str = ".mochi/desktop-components.json";
pub const COMPONENTS_VERSION: u32 = 1;
pub const MAX_COMPONENTS: usize = 200;
pub const MAX_COMPONENT_NODES: usize = 64;
pub const MAX_LIBRARY_BYTES: usize = 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct Component {
    pub id: String,
    pub name: String,
    pub description: String,
    /// 图标名，取自墨池图标集（如 `calendar`、`timer`）；为空时按首个组件类型选择。
    pub icon: String,
    pub created_at: String,
    pub updated_at: String,
    /// 推荐尺寸：占目标画布宽高的基点。
    pub width: u16,
    pub height: u16,
    pub nodes: Vec<Node>,
}

impl Default for Component {
    fn default() -> Self {
        Self {
            id: super::new_id("component"),
            name: String::new(),
            description: String::new(),
            icon: String::new(),
            created_at: String::new(),
            updated_at: String::new(),
            width: 10000,
            height: 10000,
            nodes: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct Library {
    pub version: u32,
    pub components: Vec<Component>,
}

impl Default for Library {
    fn default() -> Self {
        Self {
            version: COMPONENTS_VERSION,
            components: Vec::new(),
        }
    }
}

impl Component {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            !self.id.is_empty() && self.id.len() <= super::MAX_ID_CHARS,
            "{}",
            mochi_i18n::text("desktop.components.invalid_id")
        );
        ensure!(
            !self.name.trim().is_empty()
                && self.name.chars().count() <= super::MAX_TITLE_CHARS
                && self.description.chars().count() <= 400
                && self.icon.len() <= 64,
            "{}",
            mochi_i18n::text("desktop.components.invalid_name")
        );
        ensure!(
            !self.nodes.is_empty() && self.nodes.len() <= MAX_COMPONENT_NODES,
            "{}",
            mochi_i18n::text("desktop.components.node_count")
        );
        ensure!(
            (250..=10000).contains(&self.width) && (100..=10000).contains(&self.height),
            "{}",
            mochi_i18n::text("desktop.components.size")
        );
        // 组件内的组件遵循与卡片画布完全相同的约束。
        Studio {
            nodes: self.nodes.clone(),
            ..Studio::default()
        }
        .validate()
    }

    /// 把画布上的一组组件收拢成组件：以它们的外框为新的坐标系。
    pub fn capture(name: &str, nodes: &[Node]) -> Result<Self> {
        ensure!(
            !nodes.is_empty(),
            "{}",
            mochi_i18n::text("desktop.components.node_count")
        );
        let left = nodes.iter().map(|n| n.x as u32).min().unwrap_or(0);
        let top = nodes.iter().map(|n| n.y as u32).min().unwrap_or(0);
        let right = nodes
            .iter()
            .map(|n| n.x as u32 + n.width as u32)
            .max()
            .unwrap_or(10000)
            .min(10000);
        let bottom = nodes
            .iter()
            .map(|n| n.y as u32 + n.height as u32)
            .max()
            .unwrap_or(10000)
            .min(10000);
        let w = (right - left).max(1);
        let h = (bottom - top).max(1);
        let scale =
            |v: u32, origin: u32, span: u32| ((v - origin) * 10000 / span).min(10000) as u16;
        let now = crate::jstime::now();
        let mut component = Component {
            name: crate::text_util::truncate_chars(name.trim(), super::MAX_TITLE_CHARS).to_owned(),
            created_at: now.clone(),
            updated_at: now,
            width: w.clamp(250, 10000) as u16,
            height: h.clamp(100, 10000) as u16,
            nodes: nodes
                .iter()
                .map(|n| {
                    let mut c = n.clone();
                    c.id = super::new_id("node");
                    c.x = scale(n.x as u32, left, w);
                    c.y = scale(n.y as u32, top, h);
                    c.width = ((n.width as u32 * 10000 / w).clamp(1, 10000)) as u16;
                    c.height = ((n.height as u32 * 10000 / h).clamp(1, 10000)) as u16;
                    c.clamp();
                    c
                })
                .collect(),
            ..Component::default()
        };
        if component.name.is_empty() {
            component.name = mochi_i18n::text("desktop.components.untitled").into();
        }
        component.icon = default_icon(&component.nodes).into();
        component.validate()?;
        Ok(component)
    }

    /// 生成可插入画布的组件副本：新 ID，放在 (x, y)，按推荐尺寸映射并夹紧到画布内。
    pub fn instantiate(&self, x: u16, y: u16) -> Vec<Node> {
        let w = self.width.clamp(250, 10000) as u32;
        let h = self.height.clamp(100, 10000) as u32;
        let x = (x as u32).min(10000 - w);
        let y = (y as u32).min(10000 - h);
        self.nodes
            .iter()
            .map(|n| {
                let mut c = n.clone();
                c.id = super::new_id("node");
                c.x = (x + n.x as u32 * w / 10000) as u16;
                c.y = (y + n.y as u32 * h / 10000) as u16;
                c.width = ((n.width as u32 * w / 10000).max(250)) as u16;
                c.height = ((n.height as u32 * h / 10000).max(100)) as u16;
                c.clamp();
                c
            })
            .collect()
    }
}

fn default_icon(nodes: &[Node]) -> &'static str {
    match nodes.first().map(|n| n.kind) {
        Some(Kind::Clock | Kind::AnalogClock) => "clock",
        Some(Kind::Date) => "calendar",
        Some(Kind::Timer) => "timer",
        Some(Kind::Data) => "layout-grid",
        Some(Kind::AiChat) => "bot",
        Some(Kind::Shortcut) => "link",
        Some(Kind::Button) => "mouse-pointer-2",
        _ => "blocks",
    }
}

impl Library {
    pub fn path(workspace: impl AsRef<Path>) -> PathBuf {
        workspace.as_ref().join(COMPONENTS_FILE)
    }

    pub fn load(workspace: impl AsRef<Path>) -> Result<Self> {
        let path = Self::path(workspace);
        match std::fs::read(&path) {
            Ok(bytes) => Self::parse(&bytes),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error).with_context(|| path.display().to_string()),
        }
    }

    pub fn parse(bytes: &[u8]) -> Result<Self> {
        ensure!(
            bytes.len() <= MAX_LIBRARY_BYTES,
            "{}",
            mochi_i18n::text("desktop.components.too_large")
        );
        let library: Self = serde_json::from_slice(bytes)?;
        library.validate()?;
        Ok(library)
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.version == COMPONENTS_VERSION,
            "{}",
            mochi_i18n::text("desktop.components.version")
        );
        ensure!(
            self.components.len() <= MAX_COMPONENTS,
            "{}",
            mochi_i18n::text("desktop.components.too_many")
        );
        let mut ids = std::collections::HashSet::new();
        for component in &self.components {
            ensure!(
                ids.insert(component.id.as_str()),
                "{}",
                mochi_i18n::text("desktop.components.invalid_id")
            );
            component.validate()?;
        }
        Ok(())
    }

    /// 原子写入：先写临时文件再替换，失败时保留原有组件库。
    pub fn save(&self, workspace: impl AsRef<Path>) -> Result<()> {
        self.validate()?;
        let path = Self::path(workspace);
        let text = serde_json::to_string_pretty(self)?;
        ensure!(
            text.len() <= MAX_LIBRARY_BYTES,
            "{}",
            mochi_i18n::text("desktop.components.too_large")
        );
        crate::fs_atomic::write_str_atomic(&path, &text)?;
        Ok(())
    }

    /// 新增或按 ID 替换一个组件，保留其原始创建时间。
    pub fn upsert(&mut self, mut component: Component) -> Result<()> {
        component.updated_at = crate::jstime::now();
        if let Some(existing) = self.components.iter_mut().find(|c| c.id == component.id) {
            if !existing.created_at.is_empty() {
                component.created_at = existing.created_at.clone();
            }
            component.validate()?;
            *existing = component;
        } else {
            ensure!(
                self.components.len() < MAX_COMPONENTS,
                "{}",
                mochi_i18n::text("desktop.components.too_many")
            );
            if component.created_at.is_empty() {
                component.created_at = component.updated_at.clone();
            }
            component.validate()?;
            self.components.push(component);
        }
        Ok(())
    }

    pub fn remove(&mut self, id: &str) -> bool {
        let before = self.components.len();
        self.components.retain(|c| c.id != id);
        before != self.components.len()
    }

    /// 导出选中的组件；`ids` 为空时导出全部。
    pub fn export_json(&self, ids: &[String]) -> Result<String> {
        let components = self
            .components
            .iter()
            .filter(|c| ids.is_empty() || ids.contains(&c.id))
            .cloned()
            .collect();
        Ok(serde_json::to_string_pretty(&Library {
            version: COMPONENTS_VERSION,
            components,
        })?)
    }

    /// 合并导入的组件。ID 冲突时重新分配，绝不覆盖用户已有的组件；返回新增组件的 ID。
    pub fn merge_import(&mut self, text: &str) -> Result<Vec<String>> {
        let incoming = Self::parse(text.as_bytes())?;
        ensure!(
            self.components.len() + incoming.components.len() <= MAX_COMPONENTS,
            "{}",
            mochi_i18n::text("desktop.components.too_many")
        );
        let mut added = Vec::new();
        for mut component in incoming.components {
            if self.components.iter().any(|c| c.id == component.id) {
                component.id = super::new_id("component");
            }
            for node in &mut component.nodes {
                node.id = super::new_id("node");
            }
            added.push(component.id.clone());
            self.components.push(component);
        }
        self.validate()?;
        Ok(added)
    }
}

/// 随应用提供的入门组件：展示数据绑定的几种典型用法，也是用户自建组件的范例。
pub fn builtin() -> Vec<Component> {
    use super::studio::{DataBinding, Display};
    let data = |title: &str, module: &str, display: Display, x, y, w, h, font| {
        let mut n = Node::new(Kind::Data);
        n.title = title.into();
        n.target = module.into();
        n.font_size = font;
        n.x = x;
        n.y = y;
        n.width = w;
        n.height = h;
        n.data = Some(DataBinding {
            module: module.into(),
            display,
            ..DataBinding::default()
        });
        n
    };
    let mut clock = Node::new(Kind::Clock);
    clock.target = "%H:%M".into();
    clock.x = 0;
    clock.y = 0;
    clock.width = 10000;
    clock.height = 5200;
    clock.font_size = 48;
    let mut date = Node::new(Kind::Date);
    date.x = 0;
    date.y = 5600;
    date.width = 10000;
    date.height = 3600;
    date.font_size = 16;
    let mut timer = Node::new(Kind::Timer);
    timer.x = 0;
    timer.y = 0;
    timer.width = 10000;
    timer.height = 10000;
    let make =
        |id: &str, name_key: &str, description_key: &str, icon: &str, width, height, nodes| {
            Component {
                id: format!("builtin:{id}"),
                name: mochi_i18n::text(name_key).into(),
                description: mochi_i18n::text(description_key).into(),
                icon: icon.into(),
                width,
                height,
                nodes,
                ..Component::default()
            }
        };
    vec![
        make(
            "today-progress",
            "desktop.components.builtin.today_progress",
            "desktop.components.builtin.today_progress_body",
            "check-circle-2",
            4800,
            2600,
            vec![data(
                mochi_i18n::text("desktop.components.builtin.today_progress"),
                "schedule",
                Display::Progress,
                0,
                0,
                10000,
                10000,
                16,
            )],
        ),
        make(
            "inbox-count",
            "desktop.components.builtin.inbox_count",
            "desktop.components.builtin.inbox_count_body",
            "inbox",
            3200,
            2600,
            vec![data(
                mochi_i18n::text("desktop.components.builtin.inbox_count"),
                "inbox",
                Display::Count,
                0,
                0,
                10000,
                10000,
                16,
            )],
        ),
        make(
            "next-up",
            "desktop.components.builtin.next_up",
            "desktop.components.builtin.next_up_body",
            "calendar",
            6000,
            2600,
            vec![data(
                mochi_i18n::text("desktop.components.builtin.next_up"),
                "schedule",
                Display::Spotlight,
                0,
                0,
                10000,
                10000,
                16,
            )],
        ),
        make(
            "recent-list",
            "desktop.components.builtin.recent_list",
            "desktop.components.builtin.recent_list_body",
            "history",
            10000,
            4800,
            vec![data(
                mochi_i18n::text("desktop.components.builtin.recent_list"),
                "recent",
                Display::List,
                0,
                0,
                10000,
                10000,
                14,
            )],
        ),
        make(
            "clock-date",
            "desktop.components.builtin.clock_date",
            "desktop.components.builtin.clock_date_body",
            "clock",
            6000,
            2600,
            vec![clock, date],
        ),
        make(
            "focus-timer",
            "desktop.components.builtin.focus_timer",
            "desktop.components.builtin.focus_timer_body",
            "timer",
            6000,
            2600,
            vec![timer],
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop_cards::studio::{DataBinding, Display};

    fn node(kind: Kind, x: u16, y: u16, w: u16, h: u16) -> Node {
        let mut n = Node::new(kind);
        n.x = x;
        n.y = y;
        n.width = w;
        n.height = h;
        n
    }

    #[test]
    fn capture_normalizes_to_the_group_bounds_and_instantiates_with_new_ids() {
        let nodes = vec![
            node(Kind::Text, 2000, 1000, 4000, 2000),
            node(Kind::Date, 4000, 3000, 2000, 1000),
        ];
        let component = Component::capture("问候", &nodes).unwrap();
        assert_eq!((component.width, component.height), (4000, 3000));
        assert_eq!((component.nodes[0].x, component.nodes[0].y), (0, 0));
        assert_eq!(component.nodes[1].x, 5000);
        assert!(component
            .nodes
            .iter()
            .all(|n| !nodes.iter().any(|o| o.id == n.id)));

        let placed = component.instantiate(6000, 7000);
        // 推荐尺寸放不下时向左上收，组件仍完整留在画布内。
        assert!(
            placed
                .iter()
                .all(|n| n.x as u32 + n.width as u32 <= 10000
                    && n.y as u32 + n.height as u32 <= 10000)
        );
        assert_eq!(placed[0].x, 6000);
        assert_eq!(placed[0].y, 7000);
        assert_ne!(placed[0].id, component.nodes[0].id);
        assert!(Studio {
            nodes: placed,
            ..Studio::default()
        }
        .validate()
        .is_ok());
    }

    #[test]
    fn library_round_trips_and_import_never_overwrites_existing_components() {
        let dir = crate::test_support::TempWorkspace::new("mochi-components-");
        let mut library = Library::default();
        let mut data = node(Kind::Data, 0, 0, 10000, 10000);
        data.data = Some(DataBinding {
            module: "document".into(),
            sources: vec!["知识库/项目".into()],
            display: Display::List,
            ..DataBinding::default()
        });
        let component = Component::capture("项目文档", &[data]).unwrap();
        let id = component.id.clone();
        library.upsert(component).unwrap();
        library.save(&dir).unwrap();
        let loaded = Library::load(&dir).unwrap();
        assert_eq!(loaded, library);

        let exported = loaded.export_json(&[]).unwrap();
        let mut merged = loaded.clone();
        let added = merged.merge_import(&exported).unwrap();
        assert_eq!(merged.components.len(), 2);
        assert_ne!(added[0], id, "冲突的 ID 必须重新分配");
        assert!(merged.remove(&added[0]));
        assert_eq!(merged.components.len(), 1);
    }

    #[test]
    fn invalid_components_are_rejected() {
        let mut bad = Component::capture("x", &[node(Kind::Text, 0, 0, 1000, 1000)]).unwrap();
        bad.nodes[0].data = Some(DataBinding {
            module: "document".into(),
            sources: vec!["../outside".into()],
            ..DataBinding::default()
        });
        assert!(bad.validate().is_err(), "绑定路径不能逃出工作区");
        assert!(Library::parse(
            b"{\"version\":1,\"components\":[{\"id\":\"a\",\"name\":\"\",\"nodes\":[]}]}"
        )
        .is_err());
        assert!(Library::default().merge_import("not json").is_err());
    }

    #[test]
    fn builtin_components_are_valid() {
        for component in builtin() {
            component.validate().unwrap();
            assert!(component.id.starts_with("builtin:"));
        }
    }
}

#[cfg(test)]
mod binding_tests {
    use crate::desktop_cards::{
        binding_page,
        studio::{DataBinding, Display, Kind, Node},
        CompletedBehavior, Module,
    };

    #[test]
    fn bindings_expand_into_pages_with_objects_options_limit_and_progress_rows() {
        let mut node = Node::new(Kind::Data);
        node.target = "inbox".into();
        // 没有结构化绑定时沿用 target，读取模块默认选项。
        let legacy = binding_page(&node).unwrap();
        assert_eq!(legacy.module, Module::Inbox);
        assert_eq!(legacy.limit, 0);

        node.data = Some(DataBinding {
            module: "document".into(),
            sources: vec!["知识库/项目".into()],
            limit: 5,
            display: Display::List,
            ..DataBinding::default()
        });
        let page = binding_page(&node).unwrap();
        assert_eq!(page.module, Module::Document);
        assert_eq!(page.sources, vec!["知识库/项目".to_string()]);
        assert_eq!(page.limit, 5);

        node.data = Some(DataBinding {
            module: "schedule".into(),
            display: Display::Progress,
            ..DataBinding::default()
        });
        let page = binding_page(&node).unwrap();
        assert!(
            page.options.iter().any(|o| o == "completed"),
            "进度需要读入已完成条目"
        );
        assert_eq!(page.completed_behavior(), CompletedBehavior::Keep);

        node.data = Some(DataBinding {
            module: "search".into(),
            ..DataBinding::default()
        });
        assert!(binding_page(&node).is_none(), "没有条目的模块不展开");
    }
}
