//! 导航栏的显示方式和排序，与 Electron 版偏好设置共用。
use crate::ui::interaction::HitList;
use std::collections::HashSet;

use super::{
    draw::{Align, DrawList, Elevation, TextStyle},
    icons::Icon,
    layout::Rect,
    navigation::NavItem,
    text::{self, Emphasis},
    theme::{self, Palette},
};

pub const ORDER_KEY: &str = "navigation.itemOrder";
pub const HIDDEN_KEY: &str = "navigation.hiddenItems";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Entry {
    Fixed(NavItem),
    /// `library:<稳定 ID>`；未列入顺序的库继续使用原有分组顺序。
    Library(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Preferences {
    /// 本次发布可配置的入口；`entries` 仍保留未发布模块的历史位置。
    pub items: Vec<NavItem>,
    pub hidden: HashSet<NavItem>,
    pub entries: Vec<Entry>,
}

impl Default for Preferences {
    fn default() -> Self {
        Self::parse("", "")
    }
}

impl Preferences {
    pub fn parse(order: &str, hidden: &str) -> Self {
        let mut entries = Vec::new();
        for token in order.split(',').map(str::trim) {
            if let Some(id) = token
                .strip_prefix("library:")
                .map(str::trim)
                .filter(|id| !id.is_empty())
            {
                let entry = Entry::Library(id.to_owned());
                if !entries.contains(&entry) {
                    entries.push(entry);
                }
            } else if let Some(item) = NavItem::from_id(token).filter(is_supported_item) {
                let entry = Entry::Fixed(item);
                if !entries.contains(&entry) {
                    entries.push(entry);
                }
            }
        }
        for item in NavItem::ALL.into_iter().filter(is_supported_item) {
            let entry = Entry::Fixed(item);
            if !entries.contains(&entry) {
                if item == NavItem::Peers {
                    if let Some(sched_idx) = entries
                        .iter()
                        .position(|e| *e == Entry::Fixed(NavItem::Schedule))
                    {
                        entries.insert(sched_idx, entry);
                        continue;
                    }
                }
                entries.push(entry);
            }
        }
        let items = entries
            .iter()
            .filter_map(|entry| match entry {
                Entry::Fixed(item) => Some(*item),
                Entry::Library(_) => None,
            })
            .filter(|item| item.required_pack().is_none_or(|pack| pack.is_available()))
            .collect();
        Self {
            items,
            hidden: hidden.split(',').filter_map(NavItem::from_id).collect(),
            entries,
        }
    }

    pub fn read() -> Self {
        Self::parse(
            &super::settings_values::text(ORDER_KEY, ""),
            &super::settings_values::text(HIDDEN_KEY, ""),
        )
    }

    pub fn visible(&self) -> Vec<NavItem> {
        self.items
            .iter()
            .copied()
            .filter(|item| !self.hidden.contains(item))
            .collect()
    }

    pub fn order_value(&self) -> String {
        self.entries
            .iter()
            .map(|entry| match entry {
                Entry::Fixed(item) => item.id().to_owned(),
                Entry::Library(id) => format!("library:{id}"),
            })
            .collect::<Vec<_>>()
            .join(",")
    }

    pub fn place_library(&mut self, source: &str, target: &Entry, after: bool) -> bool {
        if source.trim().is_empty() {
            return false;
        }
        let entry = Entry::Library(source.to_owned());
        if target == &entry || !self.entries.contains(target) {
            return false;
        }

        let original = self.entries.clone();
        self.entries.retain(|current| current != &entry);
        let Some(target_index) = self.entries.iter().position(|current| current == target) else {
            return false;
        };
        let insertion_index = if after {
            target_index + 1
        } else {
            target_index
        };
        self.entries.insert(insertion_index, entry);
        self.entries != original
    }

    pub fn remove_library(&mut self, id: &str) -> bool {
        let original_len = self.entries.len();
        self.entries
            .retain(|entry| !matches!(entry, Entry::Library(value) if value == id));
        self.entries.len() != original_len
    }

    pub fn library_is_promoted(&self, id: &str) -> bool {
        self.entries
            .iter()
            .any(|entry| matches!(entry, Entry::Library(value) if value == id))
    }

    pub fn retain_libraries(&mut self, ids: &std::collections::HashSet<&str>) {
        self.entries.retain(|entry| match entry {
            Entry::Fixed(_) => true,
            Entry::Library(id) => ids.contains(id.as_str()),
        });
    }

    pub fn hidden_value(&self) -> String {
        NavItem::ALL
            .into_iter()
            .filter(|item| self.hidden.contains(item))
            .map(NavItem::id)
            .collect::<Vec<_>>()
            .join(",")
    }

    pub fn apply(&mut self, action: Action) -> bool {
        match action {
            Action::Reset => {
                *self = Self::default();
                true
            }
            Action::Toggle(item) => {
                if !self.hidden.remove(&item) {
                    self.hidden.insert(item);
                }
                true
            }
            Action::Up(item) | Action::Down(item) => {
                let Some(index) = self.items.iter().position(|value| *value == item) else {
                    return false;
                };
                let next = if matches!(action, Action::Up(_)) {
                    index.checked_sub(1)
                } else {
                    (index + 1 < self.items.len()).then_some(index + 1)
                };
                if let Some(next) = next {
                    let current_item = self.items[index];
                    let next_item = self.items[next];
                    let Some(current_entry) = self
                        .entries
                        .iter()
                        .position(|entry| *entry == Entry::Fixed(current_item))
                    else {
                        return false;
                    };
                    let Some(next_entry) = self
                        .entries
                        .iter()
                        .position(|entry| *entry == Entry::Fixed(next_item))
                    else {
                        return false;
                    };
                    self.items.swap(index, next);
                    self.entries.swap(current_entry, next_entry);
                    true
                } else {
                    false
                }
            }
        }
    }
}

fn is_supported_item(item: &NavItem) -> bool {
    !matches!(item, NavItem::Templates | NavItem::Automations)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Toggle(NavItem),
    Up(NavItem),
    Down(NavItem),
    Reset,
}

#[derive(Debug, Clone)]
pub struct Row {
    pub item: NavItem,
    pub rect: Rect,
    pub visible: bool,
    pub up: bool,
    pub down: bool,
}

#[derive(Debug, Clone, Default)]
pub struct Layout {
    pub rect: Rect,
    pub rows: Vec<Row>,
    pub entries: Vec<(Rect, Action)>,
}

impl Layout {
    pub fn hit(&self, x: f32, y: f32) -> Option<Action> {
        HitList::new(&self.entries)
            .last_at(x, y)
            .map(|(_, action)| *action)
    }
    pub fn control(&self, action: Action) -> Option<Rect> {
        HitList::new(&self.entries).last_rect(&action)
    }
}

const ROW_HEIGHT: f32 = 48.0;

fn title_height() -> f32 {
    TextStyle::Large.line_height().max(28.0)
}

fn header_height() -> f32 {
    title_height() + 44.0
}

pub fn height() -> f32 {
    header_height() + ROW_HEIGHT * Preferences::default().items.len() as f32 + 1.0
}

pub fn layout(left: f32, right: f32, top: f32, preferences: &Preferences) -> Layout {
    let mut result = Layout {
        rect: Rect::new(left, top, right, top + height()),
        ..Default::default()
    };
    result.entries.push((
        Rect::new(right - 96.0, top, right, top + 30.0),
        Action::Reset,
    ));
    for (i, item) in preferences.items.iter().copied().enumerate() {
        let y = top + header_height() + i as f32 * ROW_HEIGHT;
        let row = Rect::new(left, y, right, y + ROW_HEIGHT);
        let toggle = Rect::new(right - 138.0, y + 12.0, right - 94.0, y + 36.0);
        let up = Rect::new(right - 80.0, y + 8.0, right - 48.0, y + 40.0);
        let down = Rect::new(right - 44.0, y + 8.0, right - 12.0, y + 40.0);
        result.entries.push((
            Rect::new(left + 8.0, y + 4.0, toggle.left - 8.0, y + ROW_HEIGHT - 4.0),
            Action::Toggle(item),
        ));
        result.entries.push((toggle, Action::Toggle(item)));
        if i > 0 {
            result.entries.push((up, Action::Up(item)));
        }
        if i + 1 < preferences.items.len() {
            result.entries.push((down, Action::Down(item)));
        }
        result.rows.push(Row {
            item,
            rect: row,
            visible: !preferences.hidden.contains(&item),
            up: i > 0,
            down: i + 1 < preferences.items.len(),
        });
    }
    result
}

pub fn paint(list: &mut DrawList, layout: &Layout, p: &Palette) {
    if layout.rect.is_empty() {
        return;
    }
    let dark = theme::is_dark(p);
    let ctrl_border = p.border;
    let r = layout.rect;
    let title_height = title_height();
    list.text_run(
        Rect::new(r.left, r.top, r.right - 112.0, r.top + title_height),
        mochi_i18n::text("settings.navigationPreferences.title"),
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
        mochi_i18n::text("settings.navigationPreferences.help"),
        TextStyle::Caption,
        p.muted,
    );
    if let Some(reset) = layout.control(Action::Reset) {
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
    list.elevation(card, theme::RADIUS_CONTROL, Elevation::Card, p);
    list.rounded_rect_alpha(
        card,
        theme::RADIUS_CONTROL,
        if dark { p.surface_elevated } else { 0xffffff },
        if dark { 0.96 } else { 0.98 },
    );
    list.rounded_border(card, theme::RADIUS_CONTROL, p.border);
    let divider = p.border;
    for (index, row) in layout.rows.iter().enumerate() {
        let r = row.rect;
        if index > 0 {
            list.hline(r.left + 18.0, r.right - 18.0, r.top, divider);
        }
        let color = if row.visible { p.foreground } else { p.muted };
        list.icon_centered(
            Rect::new(r.left + 16.0, r.top, r.left + 36.0, r.bottom),
            row.item.icon(),
            17.0,
            color,
        );
        let label = Rect::new(r.left + 46.0, r.top, r.right - 150.0, r.bottom);
        list.text(
            label,
            text::ellipsize(
                mochi_i18n::text(row.item.label_key()),
                TextStyle::Label,
                label.width(),
            ),
            TextStyle::Label,
            color,
        );
        if let Some(toggle) = layout.control(Action::Toggle(row.item)) {
            list.toggle_switch(toggle, row.visible, p);
        }
        for (rect, icon, enabled) in [
            (
                Rect::new(r.right - 80.0, r.top + 8.0, r.right - 48.0, r.top + 40.0),
                Icon::CHEVRON_UP,
                row.up,
            ),
            (
                Rect::new(r.right - 44.0, r.top + 8.0, r.right - 12.0, r.top + 40.0),
                Icon::CHEVRON_DOWN,
                row.down,
            ),
        ] {
            if enabled {
                list.rounded_rect(rect, theme::RADIUS_CONTROL, p.surface);
                list.rounded_border(rect, theme::RADIUS_CONTROL, ctrl_border);
            } else {
                list.rounded_rect(rect, theme::RADIUS_CONTROL, p.surface_muted);
            }
            list.icon_centered(
                rect,
                icon,
                15.0,
                if enabled {
                    p.foreground
                } else {
                    theme::mix(p.muted, p.background, 0.65)
                },
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_defaults_match_the_shared_setting_contract() {
        let read = |key| {
            mochi_core::app_settings::descriptor(key)
                .unwrap()
                .default_value
                .to_storage()
        };
        assert_eq!(
            Preferences::parse(&read(ORDER_KEY), &read(HIDDEN_KEY)),
            Preferences::default()
        );
        // 旧版共享设置中仍可能包含已经移动的两个项目。
        let preferences = Preferences::parse(&read(ORDER_KEY), &read(HIDDEN_KEY));
        assert_eq!(
            preferences.order_value(),
            Preferences::default().order_value()
        );
        assert!(!preferences.items.contains(&NavItem::Knowledge));
        assert!(!preferences.items.contains(&NavItem::AgentConfig));
    }

    #[test]
    fn malformed_preferences_keep_every_known_item_once_and_ignore_unknown_ids() {
        let preferences =
            Preferences::parse("notes,unknown,home,notes, favorites ", "home,missing,home");
        assert_eq!(preferences.items.len(), NavItem::ALL.len() - 3);
        assert!(!preferences.items.contains(&NavItem::Peers));
        assert!(!preferences.items.contains(&NavItem::Templates));
        assert!(!preferences.items.contains(&NavItem::Automations));
        assert_eq!(
            &preferences.items[..3],
            &[NavItem::QuickNote, NavItem::Home, NavItem::Favorites]
        );
        assert_eq!(preferences.hidden, HashSet::from([NavItem::Home]));
        assert_eq!(preferences.visible().first(), Some(&NavItem::QuickNote));
        assert_eq!(
            Preferences::parse(&preferences.order_value(), &preferences.hidden_value()),
            preferences
        );
    }

    #[test]
    fn unavailable_pack_keeps_saved_preferences_without_settings_controls() {
        let mut preferences = Preferences::parse("home,peers,inbox", "peers");
        assert!(!preferences.items.contains(&NavItem::Peers));
        assert!(preferences.hidden.contains(&NavItem::Peers));
        assert_eq!(preferences.entries[1], Entry::Fixed(NavItem::Peers));
        let layout = layout(480.0, 1176.0, 160.0, &preferences);
        assert!(layout.rows.iter().all(|row| row.item != NavItem::Peers));
        assert!(layout.control(Action::Toggle(NavItem::Peers)).is_none());

        assert!(preferences.apply(Action::Down(NavItem::Home)));
        assert_eq!(preferences.items[0], NavItem::Inbox);
        assert_eq!(preferences.entries[1], Entry::Fixed(NavItem::Peers));
        assert_eq!(
            Preferences::parse(&preferences.order_value(), &preferences.hidden_value()),
            preferences
        );
    }

    #[test]
    fn legacy_order_migrates_without_changing_the_fixed_item_order() {
        let legacy = "notes,home,favorites,inbox";
        let preferences = Preferences::parse(legacy, "");
        assert_eq!(
            &preferences.items[..4],
            &[
                NavItem::QuickNote,
                NavItem::Home,
                NavItem::Favorites,
                NavItem::Inbox,
            ]
        );
        assert_eq!(
            &preferences.entries[..4],
            &[
                Entry::Fixed(NavItem::QuickNote),
                Entry::Fixed(NavItem::Home),
                Entry::Fixed(NavItem::Favorites),
                Entry::Fixed(NavItem::Inbox),
            ]
        );
    }

    #[test]
    fn mixed_fixed_and_library_order_round_trips() {
        let order = "notes,library:stable-a,home,library:stable-b,favorites";
        let preferences = Preferences::parse(order, "");
        assert_eq!(
            &preferences.entries[..5],
            &[
                Entry::Fixed(NavItem::QuickNote),
                Entry::Library("stable-a".to_owned()),
                Entry::Fixed(NavItem::Home),
                Entry::Library("stable-b".to_owned()),
                Entry::Fixed(NavItem::Favorites),
            ]
        );
        assert_eq!(
            Preferences::parse(&preferences.order_value(), ""),
            preferences
        );
    }

    #[test]
    fn fixed_item_reordering_preserves_library_positions() {
        let mut preferences =
            Preferences::parse("notes,library:stable-a,home,library:stable-b,favorites", "");
        assert!(preferences.apply(Action::Down(NavItem::QuickNote)));
        assert_eq!(
            &preferences.entries[..5],
            &[
                Entry::Fixed(NavItem::Home),
                Entry::Library("stable-a".to_owned()),
                Entry::Fixed(NavItem::QuickNote),
                Entry::Library("stable-b".to_owned()),
                Entry::Fixed(NavItem::Favorites),
            ]
        );
        assert_eq!(
            preferences
                .entries
                .iter()
                .filter(|entry| matches!(entry, Entry::Library(_)))
                .cloned()
                .collect::<Vec<_>>(),
            vec![
                Entry::Library("stable-a".to_owned()),
                Entry::Library("stable-b".to_owned())
            ]
        );
    }

    #[test]
    fn duplicate_and_empty_library_tokens_are_ignored() {
        let preferences =
            Preferences::parse("library:stable-a,library:,library:stable-a,notes,notes", "");
        assert_eq!(
            preferences
                .entries
                .iter()
                .filter(|entry| matches!(entry, Entry::Library(_)))
                .count(),
            1
        );
        assert_eq!(
            preferences.entries[0],
            Entry::Library("stable-a".to_owned())
        );
        assert_eq!(preferences.items[0], NavItem::QuickNote);
    }

    #[test]
    fn moving_hidden_items_keeps_their_visibility_and_reset_restores_all_entries() {
        let mut preferences = Preferences::default();
        assert!(preferences.apply(Action::Toggle(NavItem::Inbox)));
        assert!(preferences.apply(Action::Up(NavItem::Inbox)));
        assert_eq!(preferences.items[0], NavItem::Inbox);
        assert!(!preferences.visible().contains(&NavItem::Inbox));
        assert!(!preferences.apply(Action::Up(NavItem::Inbox)));
        for item in NavItem::ALL {
            preferences.hidden.insert(item);
        }
        assert!(preferences.visible().is_empty());
        preferences.apply(Action::Reset);
        assert_eq!(preferences.visible(), Preferences::default().items);
    }

    #[test]
    fn control_hit_regions_follow_the_reordered_rows() {
        let preferences = Preferences::parse("favorites", "inbox");
        let layout = layout(480.0, 1176.0, 160.0, &preferences);
        assert!(layout.control(Action::Up(NavItem::Favorites)).is_none());
        let control = layout.control(Action::Down(NavItem::Favorites)).unwrap();
        assert_eq!(
            layout.hit(control.left + 8.0, control.top + 8.0),
            Some(Action::Down(NavItem::Favorites))
        );
        let mut list = DrawList::new();
        paint(&mut list, &layout, theme::tokens().palette(false));
        assert!(list.finish().is_ok());
    }
}
