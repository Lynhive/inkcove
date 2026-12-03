//! 右键菜单管理：按功能模块列出菜单项，并逐项控制是否显示。
//!
//! 菜单项用其动作的稳定标识区分（变体名与子动作，去掉路径、ID 等易变数据），
//! 所以文件名、会话 ID 不同的同一种操作只占一个开关。
use crate::ui::interaction::HitList;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

use super::{
    draw::{Align, DrawList, Elevation, TextStyle},
    layout::Rect,
    text::{self, Emphasis},
    theme::{self, Palette},
    widgets::MenuItem,
};

pub const HIDDEN_KEY: &str = "contextMenus.hiddenItems";

/// (模块 ID, 名称键)。顺序即设置页中的显示顺序。
pub const MODULES: &[(&str, &str)] = &[
    ("navigation", "settings.contextMenus.modules.navigation"),
    (
        "navigation-library",
        "settings.contextMenus.modules.navigationLibrary",
    ),
    ("file-tree", "settings.contextMenus.modules.fileTree"),
    ("tabs", "settings.contextMenus.modules.tabs"),
    ("file-area", "settings.contextMenus.modules.fileArea"),
    ("title-bar", "settings.contextMenus.modules.titleBar"),
    ("assistant", "settings.contextMenus.modules.assistant"),
    ("other", "settings.contextMenus.modules.other"),
];

/// 由动作的 Debug 形式得到稳定标识：去掉字符串字面量与数字，保留变体与子动作。
pub fn item_id(debug: &str) -> String {
    let mut out = String::with_capacity(debug.len());
    let mut chars = debug.chars();
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                let mut escaped = false;
                for c in chars.by_ref() {
                    if escaped {
                        escaped = false;
                    } else if c == '\\' {
                        escaped = true;
                    } else if c == '"' {
                        break;
                    }
                }
            }
            c if c.is_ascii_digit() || c == '.' || c == '-' => {}
            c if c.is_whitespace() => {}
            c => out.push(c),
        }
    }
    out
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Hidden(pub BTreeMap<String, BTreeSet<String>>);

impl Hidden {
    pub fn parse(value: &str) -> Self {
        Self(serde_json::from_str(value).unwrap_or_default())
    }
    pub fn read() -> Self {
        Self::parse(&super::settings_values::text(HIDDEN_KEY, "{}"))
    }
    pub fn value(&self) -> String {
        let compact = self
            .0
            .iter()
            .filter(|(_, items)| !items.is_empty())
            .collect::<BTreeMap<_, _>>();
        serde_json::to_string(&compact).unwrap_or_else(|_| "{}".into())
    }
    pub fn is_hidden(&self, module: &str, id: &str) -> bool {
        self.0.get(module).is_some_and(|items| items.contains(id))
    }
    pub fn toggle(&mut self, module: &str, id: &str) {
        let items = self.0.entry(module.to_owned()).or_default();
        if !items.remove(id) {
            items.insert(id.to_owned());
        }
    }
    pub fn count(&self) -> usize {
        self.0.values().map(BTreeSet::len).sum()
    }
}

/// 去掉被隐藏的项。被隐藏项上方的分隔线交给下一个可见项，避免分组粘连。
pub fn filter<A: Clone + std::fmt::Debug>(
    module: &str,
    items: Vec<MenuItem<A>>,
    hidden: &Hidden,
) -> Vec<MenuItem<A>> {
    observe(module, &items);
    let mut out: Vec<MenuItem<A>> = Vec::with_capacity(items.len());
    let mut pending_separator = false;
    for mut item in items {
        if hidden.is_hidden(module, &item_id(&format!("{:?}", item.action))) {
            pending_separator |= item.separator_before;
            continue;
        }
        if pending_separator && !out.is_empty() {
            item.separator_before = true;
        }
        pending_separator = false;
        out.push(item);
    }
    if let Some(first) = out.first_mut() {
        first.separator_before = false;
    }
    out
}

#[derive(Debug, Clone, PartialEq)]
pub struct CatalogItem {
    pub id: String,
    pub label: String,
}

thread_local! {
    static CATALOG: RefCell<BTreeMap<String, Vec<CatalogItem>>> = const { RefCell::new(BTreeMap::new()) };
}

/// 合并一个模块的菜单项。打开过的菜单也会并入，使依赖上下文的项同样可管理。
pub fn observe<A: Clone + std::fmt::Debug>(module: &str, items: &[MenuItem<A>]) {
    CATALOG.with(|catalog| {
        let mut catalog = catalog.borrow_mut();
        let known = catalog.entry(module.to_owned()).or_default();
        for item in items
            .iter()
            .filter(|item| !item.hint && !item.label.is_empty())
        {
            let id = item_id(&format!("{:?}", item.action));
            match known.iter_mut().find(|known| known.id == id) {
                Some(known) => known.label = item.label.clone(),
                None => known.push(CatalogItem {
                    id,
                    label: item.label.clone(),
                }),
            }
        }
    });
}

pub fn catalog() -> Vec<(&'static str, &'static str, Vec<CatalogItem>)> {
    CATALOG.with(|catalog| {
        let catalog = catalog.borrow();
        MODULES
            .iter()
            .filter_map(|(id, label)| {
                let items = catalog.get(*id).cloned().unwrap_or_default();
                (!items.is_empty()).then_some((*id, *label, items))
            })
            .collect()
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Toggle(String, String),
    Reset,
}

#[derive(Debug, Clone)]
pub enum Row {
    Module(&'static str),
    Item {
        module: &'static str,
        item: CatalogItem,
        visible: bool,
    },
}

#[derive(Debug, Clone, Default)]
pub struct Layout {
    pub rect: Rect,
    pub rows: Vec<(Rect, Row)>,
    pub entries: Vec<(Rect, Action)>,
}

impl Layout {
    pub fn hit(&self, x: f32, y: f32) -> Option<Action> {
        HitList::new(&self.entries)
            .last_at(x, y)
            .map(|(_, action)| action.clone())
    }
    pub fn control(&self, action: &Action) -> Option<Rect> {
        HitList::new(&self.entries).last_rect(action)
    }
}

const ROW_HEIGHT: f32 = 40.0;
const MODULE_HEIGHT: f32 = 36.0;

fn title_height() -> f32 {
    TextStyle::Large.line_height().max(28.0)
}

fn header_height() -> f32 {
    title_height() + 44.0
}

pub fn height() -> f32 {
    let catalog = catalog();
    header_height()
        + catalog
            .iter()
            .map(|(_, _, items)| MODULE_HEIGHT + ROW_HEIGHT * items.len() as f32)
            .sum::<f32>()
        + 1.0
}

pub fn layout(left: f32, right: f32, top: f32, hidden: &Hidden) -> Layout {
    let mut result = Layout {
        rect: Rect::new(left, top, right, top + height()),
        ..Default::default()
    };
    result.entries.push((
        Rect::new(right - 96.0, top, right, top + 30.0),
        Action::Reset,
    ));
    let mut y = top + header_height();
    for (module, _, items) in catalog() {
        result.rows.push((
            Rect::new(left, y, right, y + MODULE_HEIGHT),
            Row::Module(module),
        ));
        y += MODULE_HEIGHT;
        for item in items {
            let row = Rect::new(left, y, right, y + ROW_HEIGHT);
            let toggle = Rect::new(right - 60.0, y + 8.0, right - 16.0, y + 32.0);
            let action = Action::Toggle(module.to_owned(), item.id.clone());
            result.entries.push((
                Rect::new(left + 8.0, y + 2.0, toggle.left - 8.0, y + ROW_HEIGHT - 2.0),
                action.clone(),
            ));
            result.entries.push((toggle, action));
            let visible = !hidden.is_hidden(module, &item.id);
            result.rows.push((
                row,
                Row::Item {
                    module,
                    item,
                    visible,
                },
            ));
            y += ROW_HEIGHT;
        }
    }
    result
}

pub fn paint(list: &mut DrawList, layout: &Layout, p: &Palette) {
    if layout.rect.is_empty() {
        return;
    }
    let dark = theme::is_dark(p);
    let r = layout.rect;
    let title_height = title_height();
    list.text_run(
        Rect::new(r.left, r.top, r.right - 112.0, r.top + title_height),
        mochi_i18n::text("settings.contextMenus.title"),
        TextStyle::Large,
        p.foreground,
        Align::Leading,
        Emphasis::Bold,
    );
    list.text(
        Rect::new(
            r.left,
            r.top + title_height + 8.0,
            r.right,
            r.top + title_height + 28.0,
        ),
        mochi_i18n::text("settings.contextMenus.help"),
        TextStyle::Caption,
        p.muted,
    );
    if let Some(reset) = layout.control(&Action::Reset) {
        super::workspace_ui::button(
            list,
            reset,
            mochi_i18n::text("settings.reset"),
            None,
            false,
            false,
            p,
        );
    }
    let card = Rect::new(r.left, r.top + header_height(), r.right, r.bottom);
    if card.height() > 2.0 {
        list.elevation(card, theme::RADIUS_CONTROL, Elevation::Card, p);
        list.rounded_rect_alpha(
            card,
            theme::RADIUS_CONTROL,
            if dark { p.surface_elevated } else { 0xffffff },
            if dark { 0.96 } else { 0.98 },
        );
        list.rounded_border(card, theme::RADIUS_CONTROL, p.border);
    }
    for (index, (row_rect, row)) in layout.rows.iter().enumerate() {
        if index > 0 {
            list.hline(
                row_rect.left + 16.0,
                row_rect.right - 16.0,
                row_rect.top,
                p.border,
            );
        }
        match row {
            Row::Module(module) => {
                list.rect(
                    Rect::new(
                        row_rect.left + 1.0,
                        row_rect.top + 1.0,
                        row_rect.right - 1.0,
                        row_rect.bottom - 1.0,
                    ),
                    p.surface_muted,
                );
                let label = MODULES
                    .iter()
                    .find(|(id, _)| id == module)
                    .map(|(_, label)| mochi_i18n::text(label))
                    .unwrap_or_default();
                list.text_run(
                    Rect::new(
                        row_rect.left + 18.0,
                        row_rect.top,
                        row_rect.right,
                        row_rect.bottom,
                    ),
                    label,
                    TextStyle::Label,
                    p.foreground,
                    Align::Leading,
                    Emphasis::Bold,
                );
            }
            Row::Item {
                module,
                item,
                visible,
            } => {
                let color = if *visible { p.foreground } else { p.muted };
                let label = Rect::new(
                    row_rect.left + 32.0,
                    row_rect.top,
                    row_rect.right - 72.0,
                    row_rect.bottom,
                );
                list.text(
                    label,
                    text::ellipsize(&item.label, TextStyle::Label, label.width()),
                    TextStyle::Label,
                    color,
                );
                let action = Action::Toggle((*module).to_owned(), item.id.clone());
                if let Some(toggle) = layout.control(&action) {
                    list.toggle_switch(toggle, *visible, p);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, Clone)]
    #[allow(dead_code)]
    enum Probe {
        Open(std::path::PathBuf),
        Message(String, String, Kind),
        Insert(usize, bool),
    }
    #[derive(Debug, Clone)]
    enum Kind {
        Insert,
        Copy,
    }

    #[test]
    fn ids_ignore_paths_and_numbers_but_keep_sub_actions() {
        let id = |action: Probe| item_id(&format!("{action:?}"));
        assert_eq!(
            id(Probe::Open("C:/a/b.md".into())),
            id(Probe::Open("D:/x \"y\".md".into()))
        );
        assert_ne!(
            id(Probe::Message("s".into(), "m".into(), Kind::Insert)),
            id(Probe::Message("t".into(), "n".into(), Kind::Copy))
        );
        assert_eq!(id(Probe::Insert(3, true)), id(Probe::Insert(97, true)));
        assert_ne!(id(Probe::Insert(3, true)), id(Probe::Insert(3, false)));
    }

    #[test]
    fn filtering_hides_items_and_moves_group_separators() {
        let items = vec![
            MenuItem::new("a", Probe::Insert(0, true)),
            MenuItem::new("b", Probe::Insert(0, false)).separated(),
            MenuItem::new("c", Probe::Open("x".into())),
        ];
        let mut hidden = Hidden::default();
        hidden.toggle("tabs", &item_id(&format!("{:?}", Probe::Insert(0, false))));
        let visible = filter("tabs", items.clone(), &hidden);
        assert_eq!(
            visible.iter().map(|i| i.label.as_str()).collect::<Vec<_>>(),
            ["a", "c"]
        );
        assert!(visible[1].separator_before);
        assert_eq!(filter("tree", items, &hidden).len(), 3);
        assert_eq!(Hidden::parse(&hidden.value()), hidden);
        hidden.toggle("tabs", &item_id(&format!("{:?}", Probe::Insert(0, false))));
        assert_eq!(hidden.value(), "{}");
        assert!(catalog()
            .iter()
            .any(|(module, _, items)| *module == "tabs"
                && items.iter().any(|item| item.label == "b")));
    }
}
