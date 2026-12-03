//! 快捷导航面板的 Flex 布局、可见性投影与纯绘制逻辑（零磁盘 I/O）。

use mochi_core::quick_navigation::{Group, Item, Model};

use super::draw::{DrawList, TextStyle};
use super::layout::{Edges, NodeId, Rect, Size, Style, Tree};
use super::theme::Palette;

/// 快捷导航面板内的交互命中语义。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuickNavHit {
    Select(String),
    Open(String),
    RunAsAdmin(String),
    ShowInFolder(String),
    ToggleFavorite(String),
    Remove(String),
    MoveItem(String, i32),
    MoveGroup(String, i32),
    EditItem(String),
    MoveItemToSelectedGroup(String),
    RenameGroup(String),
    DeleteGroup(String),
    MoveGroupToRoot(String),
    ConfigureBrowser,
    ImportItem,
    SetSort(String),
    SetLayout(String),
    SetGridColumns(i8),
    SetGridRows(i8),
    ToggleField(String),
    AddItem,
    AddGroup,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SlotHit {
    AddGroup,
    ImportItem,
    AddItem,
    RenameGroup,
    MoveGroupToRoot,
    DeleteGroup,
}

/// 顶层 Flex 布局解算结果。
#[derive(Debug, Clone, Copy)]
pub struct PanelGeometry {
    pub title: Rect,
    pub description: Rect,
    pub add_group: Rect,
    pub import_item: Rect,
    pub add_item: Rect,
    pub group_actions: Option<(Rect, Rect, Rect)>,
    pub sidebar: Rect,
    pub content: Rect,
}

/// 根据面板宽度和分组状态计算快捷导航布局。
pub fn compute_geometry(area: Rect, has_selected_group: bool) -> PanelGeometry {
    let compact = area.width() < 760.0;
    let outer_pad = if compact { 14.0 } else { 20.0 };
    let inner_w = (area.width() - outer_pad * 2.0).max(0.0);
    // 主操作按钮组在小屏下自适应压缩宽度，始终给左侧标题留出可读空间。
    let btn_gap = 8.0;
    let max_actions_w = (inner_w - 132.0).max(168.0);
    let ideal_btn_w = if compact { 92.0 } else { 116.0 };
    let btn_w = ((max_actions_w - btn_gap * 2.0) / 3.0).clamp(56.0, ideal_btn_w);

    let mut tree = Tree::<Option<SlotHit>>::empty(
        Style::column()
            .padding(Edges::xy(outer_pad, outer_pad))
            .gap(if compact { 10.0 } else { 12.0 }),
    );
    let header = tree.add_box(NodeId::ROOT, Style::row().h(Size::Fixed(56.0)).gap(12.0));
    let heading_col = tree.add_box(
        header,
        Style::column()
            .w(Size::Grow(1.0))
            .h(Size::Fixed(56.0))
            .min_w(96.0)
            .gap(4.0),
    );
    let title = tree.add_box(heading_col, Style::row().h(Size::Fixed(30.0)));
    let description = tree.add_box(heading_col, Style::row().h(Size::Fixed(22.0)));

    let actions = tree.add_box(
        header,
        Style::row()
            .w(Size::Fixed(btn_w * 3.0 + btn_gap * 2.0))
            .h(Size::Fixed(32.0))
            .gap(btn_gap),
    );
    let add_group = tree.add_hit(
        actions,
        SlotHit::AddGroup,
        Style::row().w(Size::Fixed(btn_w)).h(Size::Fixed(32.0)),
    );
    let import_item = tree.add_hit(
        actions,
        SlotHit::ImportItem,
        Style::row().w(Size::Fixed(btn_w)).h(Size::Fixed(32.0)),
    );
    let add_item = tree.add_hit(
        actions,
        SlotHit::AddItem,
        Style::row().w(Size::Fixed(btn_w)).h(Size::Fixed(32.0)),
    );

    let group_nodes = if has_selected_group {
        let g_btn_w = ((inner_w - btn_gap * 2.0) / 3.0).clamp(64.0, 124.0);
        let bar = tree.add_box(NodeId::ROOT, Style::row().h(Size::Fixed(28.0)).gap(btn_gap));
        let rename = tree.add_hit(
            bar,
            SlotHit::RenameGroup,
            Style::row().w(Size::Fixed(g_btn_w)).h(Size::Fixed(28.0)),
        );
        let to_root = tree.add_hit(
            bar,
            SlotHit::MoveGroupToRoot,
            Style::row().w(Size::Fixed(g_btn_w)).h(Size::Fixed(28.0)),
        );
        let delete = tree.add_hit(
            bar,
            SlotHit::DeleteGroup,
            Style::row().w(Size::Fixed(g_btn_w)).h(Size::Fixed(28.0)),
        );
        Some((rename, to_root, delete))
    } else {
        None
    };

    let sidebar_w = (inner_w * 0.24).clamp(148.0, 200.0);
    let body = tree.add_box(
        NodeId::ROOT,
        Style::row()
            .h(Size::Grow(1.0))
            .gap(if compact { 12.0 } else { 18.0 }),
    );
    let sidebar = tree.add_box(body, Style::column().w(Size::Fixed(sidebar_w)));
    let content = tree.add_box(body, Style::column().w(Size::Grow(1.0)).min_w(0.0));

    tree.layout(area);

    PanelGeometry {
        title: tree.rect(title),
        description: tree.rect(description),
        add_group: tree.rect(add_group),
        import_item: tree.rect(import_item),
        add_item: tree.rect(add_item),
        group_actions: group_nodes.map(|(r, m, d)| (tree.rect(r), tree.rect(m), tree.rect(d))),
        sidebar: tree.rect(sidebar),
        content: tree.rect(content),
    }
}

/// 计算分组嵌套深度；若磁盘数据损坏形成父子环路，最多迭代 `groups.len()` 步后安全终止。
pub fn group_path_depth(groups: &[Group], id: &str) -> usize {
    let mut depth = 0;
    let max_depth = groups.len();
    let mut current = groups.iter().find(|group| group.id == id);
    while let Some(group) = current {
        if depth >= max_depth {
            break;
        }
        let Some(parent) = group.parent_id.as_deref() else {
            break;
        };
        depth += 1;
        current = groups.iter().find(|candidate| candidate.id == parent);
    }
    depth
}

/// 快捷导航仅接受 6 位十六进制 RGB 背景色，避免损坏的 `data.json` 产生透明或越界色值。
pub fn quick_nav_color(value: &str) -> Option<u32> {
    mochi_core::color::parse_hex_rgb6(value)
}

pub fn quick_nav_icon(item: &Item) -> &'static str {
    if item.custom_icon.is_some() {
        return "◆";
    }
    match item.kind.as_str() {
        "web" => "◎",
        "application" => "▣",
        "folder" => "▰",
        _ => "◇",
    }
}

fn collect_subtree_group_ids(groups: &[Group], root_id: &str) -> Vec<String> {
    let mut ids = vec![root_id.to_owned()];
    let mut cursor = 0;
    while cursor < ids.len() {
        let parent = ids[cursor].clone();
        for group in groups {
            if group.parent_id.as_deref() == Some(&parent) && !ids.contains(&group.id) {
                ids.push(group.id.clone());
            }
        }
        cursor += 1;
    }
    ids
}

pub fn quick_nav_visible_items(model: &Model) -> Vec<Item> {
    let selected = model.ui.selected.as_str();
    let mut rows: Vec<_> = match selected {
        "favorites" => model
            .items
            .iter()
            .filter(|item| item.favorite)
            .cloned()
            .collect(),
        "recent" => model
            .items
            .iter()
            .filter(|item| item.open_count > 0)
            .cloned()
            .collect(),
        "all" | "settings" => model.items.clone(),
        group_id => {
            let ids = collect_subtree_group_ids(&model.groups, group_id);
            model
                .items
                .iter()
                .filter(|item| item.group_id.as_ref().is_some_and(|id| ids.contains(id)))
                .cloned()
                .collect()
        }
    };
    match model.settings.default_sort.as_str() {
        "recent" => rows.sort_by(|a, b| b.last_opened_at.cmp(&a.last_opened_at)),
        "usage" => rows.sort_by(|a, b| {
            b.open_count
                .cmp(&a.open_count)
                .then_with(|| a.name.cmp(&b.name))
        }),
        "created" => rows.sort_by(|a, b| a.created_at.cmp(&b.created_at)),
        "name" => rows.sort_by(|a, b| a.name.cmp(&b.name)),
        _ => rows.sort_by_key(|item| item.order),
    }
    rows
}

/// 纯内存绘制快捷导航主面板。调用方负责提供已缓存的 `Model`，本函数绝不执行磁盘 I/O。
pub fn paint(
    list: &mut DrawList,
    area: Rect,
    model: &Model,
    p: &Palette,
    hits: &mut Vec<(Rect, QuickNavHit)>,
) {
    hits.clear();
    let selected_group = model
        .groups
        .iter()
        .find(|group| group.id == model.ui.selected);
    let geom = compute_geometry(area, selected_group.is_some());

    list.text(
        geom.title,
        mochi_i18n::text("app.quick_navigation.title"),
        TextStyle::Large,
        p.foreground,
    );
    list.text(
        geom.description,
        mochi_i18n::text("app.quick_navigation.description"),
        TextStyle::Caption,
        p.muted,
    );

    for (rect, label, accent, hit) in [
        (
            geom.add_group,
            "app.quick_navigation.add_group",
            false,
            QuickNavHit::AddGroup,
        ),
        (
            geom.import_item,
            "app.quick_navigation.import_file",
            false,
            QuickNavHit::ImportItem,
        ),
        (
            geom.add_item,
            "app.quick_navigation.add_shortcut",
            true,
            QuickNavHit::AddItem,
        ),
    ] {
        paint_pill_button(list, rect, mochi_i18n::text(label), accent, p);
        hits.push((rect, hit));
    }

    if let (Some(group), Some((rename_r, root_r, delete_r))) = (selected_group, geom.group_actions)
    {
        for (rect, label, hit) in [
            (
                rename_r,
                "app.quick_navigation.rename_group",
                QuickNavHit::RenameGroup(group.id.clone()),
            ),
            (
                root_r,
                "app.quick_navigation.move_group_to_root",
                QuickNavHit::MoveGroupToRoot(group.id.clone()),
            ),
            (
                delete_r,
                "app.quick_navigation.delete_group",
                QuickNavHit::DeleteGroup(group.id.clone()),
            ),
        ] {
            paint_pill_button(list, rect, mochi_i18n::text(label), false, p);
            hits.push((rect, hit));
        }
    }

    paint_sidebar(list, geom.sidebar, model, p, hits);

    if model.ui.selected == "settings" {
        paint_settings(list, geom.content, model, p, hits);
        return;
    }

    paint_items(list, geom.content, model, p, hits);
}

fn paint_pill_button(list: &mut DrawList, rect: Rect, label: &str, accent: bool, p: &Palette) {
    list.rounded_rect(
        rect,
        6.0,
        if accent { p.accent } else { p.surface_elevated },
    );
    list.text(
        rect.inset(Edges::xy(6.0, 0.0)),
        label,
        TextStyle::Caption,
        if accent {
            p.accent_foreground
        } else {
            p.foreground
        },
    );
}

fn paint_sidebar(
    list: &mut DrawList,
    left: Rect,
    model: &Model,
    p: &Palette,
    hits: &mut Vec<(Rect, QuickNavHit)>,
) {
    list.rounded_rect(left, 8.0, p.surface);
    let count = |selection: &str| -> usize {
        match selection {
            "all" => model.items.len(),
            "favorites" => model.items.iter().filter(|item| item.favorite).count(),
            "recent" => model
                .items
                .iter()
                .filter(|item| item.open_count > 0)
                .count(),
            id => {
                let ids = collect_subtree_group_ids(&model.groups, id);
                model
                    .items
                    .iter()
                    .filter(|item| item.group_id.as_ref().is_some_and(|gid| ids.contains(gid)))
                    .count()
            }
        }
    };

    let mut rows = vec![
        (
            "all".to_owned(),
            format!("▦  {}", mochi_i18n::text("app.quick_navigation.filter.all")),
        ),
        (
            "favorites".to_owned(),
            format!(
                "★  {}",
                mochi_i18n::text("app.quick_navigation.filter.favorites")
            ),
        ),
        (
            "recent".to_owned(),
            format!(
                "◷  {}",
                mochi_i18n::text("app.quick_navigation.filter.recent")
            ),
        ),
    ];
    let mut groups = model.groups.clone();
    groups.sort_by_key(|group| (group.parent_id.clone(), group.order));
    rows.extend(groups.into_iter().map(|group| {
        let depth = group_path_depth(&model.groups, &group.id);
        (group.id, format!("{}▸  {}", "  ".repeat(depth), group.name))
    }));
    rows.push((
        "settings".to_owned(),
        format!("⚙  {}", mochi_i18n::text("app.quick_navigation.settings")),
    ));

    let mut y = left.top + 12.0;
    for (id, label) in rows {
        if y + 30.0 > left.bottom - 6.0 {
            break;
        }
        let rect = Rect::new(left.left + 8.0, y, left.right - 8.0, y + 30.0);
        let is_group = model.groups.iter().any(|group| group.id == id);
        let manual_group = is_group && model.settings.default_sort == "manual";
        let selected = model.ui.selected == id;
        if selected {
            list.rounded_rect(rect, 5.0, p.accent_hover);
        }
        let right_reserve = if manual_group { 74.0 } else { 36.0 };
        list.text(
            Rect::new(
                rect.left + 8.0,
                rect.top + 5.0,
                (rect.right - right_reserve).max(rect.left + 24.0),
                rect.bottom - 4.0,
            ),
            label,
            TextStyle::Caption,
            if selected {
                p.accent_foreground
            } else {
                p.foreground
            },
        );
        if id != "settings" {
            let count_right = if manual_group {
                rect.right - 52.0
            } else {
                rect.right - 6.0
            };
            let count_left = (count_right - 26.0).max(rect.left + 8.0);
            list.text(
                Rect::new(count_left, rect.top + 5.0, count_right, rect.bottom - 4.0),
                count(&id).to_string(),
                TextStyle::Caption,
                p.muted,
            );
        }
        hits.push((rect, QuickNavHit::Select(id.clone())));
        if manual_group {
            let up = Rect::new(
                rect.right - 48.0,
                rect.top + 5.0,
                rect.right - 28.0,
                rect.bottom - 4.0,
            );
            let down = Rect::new(
                rect.right - 26.0,
                rect.top + 5.0,
                rect.right - 6.0,
                rect.bottom - 4.0,
            );
            list.text(up, "↑", TextStyle::Caption, p.muted);
            list.text(down, "↓", TextStyle::Caption, p.muted);
            hits.push((up, QuickNavHit::MoveGroup(id.clone(), -1)));
            hits.push((down, QuickNavHit::MoveGroup(id, 1)));
        }
        y += 32.0;
    }
}

fn paint_items(
    list: &mut DrawList,
    content: Rect,
    model: &Model,
    p: &Palette,
    hits: &mut Vec<(Rect, QuickNavHit)>,
) {
    let visible = quick_nav_visible_items(model);
    if visible.is_empty() {
        list.rounded_rect(content, 8.0, p.surface);
        list.text(
            Rect::new(
                content.left + 24.0,
                content.top + 30.0,
                content.right - 24.0,
                content.top + 58.0,
            ),
            mochi_i18n::text("app.quick_navigation.empty_title"),
            TextStyle::Label,
            p.foreground,
        );
        list.text(
            Rect::new(
                content.left + 24.0,
                content.top + 62.0,
                content.right - 24.0,
                content.top + 84.0,
            ),
            mochi_i18n::text("app.quick_navigation.empty_hint"),
            TextStyle::Caption,
            p.muted,
        );
        return;
    }

    let list_layout = model.settings.appearance.layout == "list";
    let configured_columns = usize::from(model.settings.grid.columns.clamp(2, 10));
    let max_fit_cols = ((content.width() / 180.0).floor() as usize).max(1);
    let columns = if list_layout {
        1
    } else {
        configured_columns.min(max_fit_cols).max(1)
    };
    let gap = 10.0;
    let tile_width = if columns == 1 {
        content.width()
    } else {
        ((content.width() - gap * (columns - 1) as f32) / columns as f32).max(120.0)
    };
    let configured_rows = model.settings.grid.rows.clamp(2, 8) as f32;
    let tile_height = if list_layout {
        52.0
    } else {
        ((content.height() - (configured_rows - 1.0) * gap) / configured_rows).clamp(84.0, 132.0)
    };
    let row_step = tile_height + if list_layout { 8.0 } else { gap };
    let selected_group = model
        .groups
        .iter()
        .any(|group| group.id == model.ui.selected)
        .then_some(model.ui.selected.as_str());

    for (index, item) in visible.iter().enumerate() {
        let col = index % columns;
        let row = index / columns;
        let x = content.left + col as f32 * (tile_width + gap);
        let y = content.top + row as f32 * row_step;
        if y + tile_height > content.bottom {
            break;
        }
        let tile = Rect::new(x, y, x + tile_width, y + tile_height);
        list.rounded_rect(
            tile,
            8.0,
            item.background_color
                .as_deref()
                .and_then(quick_nav_color)
                .unwrap_or(p.surface),
        );

        let text_left = if model.settings.appearance.fields.icon {
            let icon = Rect::new(x + 12.0, y + 10.0, x + 40.0, y + 38.0);
            list.rounded_rect(icon, 6.0, p.surface_elevated);
            list.text(icon, quick_nav_icon(item), TextStyle::Caption, p.accent);
            x + 48.0
        } else {
            x + 14.0
        };
        let text_right =
            (tile.right - if list_layout { 220.0 } else { 14.0 }).max(text_left + 32.0);
        if model.settings.appearance.fields.name {
            list.text(
                Rect::new(text_left, y + 8.0, text_right, y + 30.0),
                &item.name,
                TextStyle::Label,
                p.foreground,
            );
        }
        if model.settings.appearance.fields.target {
            let top_off = if list_layout { 28.0 } else { 34.0 };
            list.text(
                Rect::new(text_left, y + top_off, text_right, y + top_off + 19.0),
                &item.target,
                TextStyle::Caption,
                p.muted,
            );
        }
        if !list_layout && model.settings.appearance.fields.note && !item.note.is_empty() {
            list.text(
                Rect::new(
                    text_left,
                    y + 54.0,
                    (tile.right - 14.0).max(text_left),
                    y + 72.0,
                ),
                &item.note,
                TextStyle::Caption,
                p.muted,
            );
        }

        let action_y = if list_layout {
            y + (tile_height - 22.0) * 0.5
        } else {
            tile.bottom - 26.0
        };
        paint_item_actions(list, tile, action_y, item, selected_group, model, p, hits);
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_item_actions(
    list: &mut DrawList,
    tile: Rect,
    action_y: f32,
    item: &Item,
    selected_group: Option<&str>,
    model: &Model,
    p: &Palette,
    hits: &mut Vec<(Rect, QuickNavHit)>,
) {
    let mut right = tile.right - 8.0;
    let remove = Rect::new(right - 20.0, action_y, right, action_y + 21.0);
    right -= 24.0;
    let favorite = Rect::new(right - 22.0, action_y, right, action_y + 21.0);
    right -= 26.0;

    list.text(remove, "×", TextStyle::Body, p.muted);
    list.text(
        favorite,
        if item.favorite { "★" } else { "☆" },
        TextStyle::Body,
        if item.favorite { p.accent } else { p.muted },
    );
    hits.push((favorite, QuickNavHit::ToggleFavorite(item.id.clone())));
    hits.push((remove, QuickNavHit::Remove(item.id.clone())));

    if model.settings.default_sort == "manual" && right - tile.left > 140.0 {
        let down = Rect::new(right - 20.0, action_y, right, action_y + 21.0);
        right -= 22.0;
        let up = Rect::new(right - 20.0, action_y, right, action_y + 21.0);
        right -= 26.0;
        list.text(up, "↑", TextStyle::Caption, p.muted);
        list.text(down, "↓", TextStyle::Caption, p.muted);
        hits.push((up, QuickNavHit::MoveItem(item.id.clone(), -1)));
        hits.push((down, QuickNavHit::MoveItem(item.id.clone(), 1)));
    }

    let open = Rect::new(
        (right - 42.0).max(tile.left + 8.0),
        action_y,
        right,
        action_y + 21.0,
    );
    right = open.left - 6.0;
    list.text(
        open,
        mochi_i18n::text("app.quick_navigation.open"),
        TextStyle::Caption,
        p.accent,
    );
    hits.push((open, QuickNavHit::Open(item.id.clone())));

    if item.kind == "application" && right - tile.left > 120.0 {
        let admin = Rect::new(right - 52.0, action_y, right, action_y + 21.0);
        right = admin.left - 6.0;
        list.text(
            admin,
            mochi_i18n::text("app.quick_navigation.run_as_admin"),
            TextStyle::Caption,
            p.muted,
        );
        hits.push((admin, QuickNavHit::RunAsAdmin(item.id.clone())));
    }

    if !item.source_path.trim().is_empty() && right - tile.left > 120.0 {
        let locate = Rect::new(right - 46.0, action_y, right, action_y + 21.0);
        right = locate.left - 6.0;
        list.text(
            locate,
            mochi_i18n::text("app.quick_navigation.locate"),
            TextStyle::Caption,
            p.muted,
        );
        hits.push((locate, QuickNavHit::ShowInFolder(item.id.clone())));
    }

    let edit = Rect::new(
        tile.left + 12.0,
        action_y,
        (tile.left + 50.0).min(right),
        action_y + 21.0,
    );
    if !edit.is_empty() {
        list.text(
            edit,
            mochi_i18n::text("app.quick_navigation.edit"),
            TextStyle::Caption,
            p.muted,
        );
        hits.push((edit, QuickNavHit::EditItem(item.id.clone())));
    }

    if let Some(group) = selected_group.filter(|g| item.group_id.as_deref() != Some(*g)) {
        let _ = group;
        let move_rect = Rect::new(
            edit.right + 6.0,
            action_y,
            (edit.right + 62.0).min(right),
            action_y + 21.0,
        );
        if move_rect.width() >= 36.0 {
            list.text(
                move_rect,
                mochi_i18n::text("app.quick_navigation.move_to_group"),
                TextStyle::Caption,
                p.muted,
            );
            hits.push((
                move_rect,
                QuickNavHit::MoveItemToSelectedGroup(item.id.clone()),
            ));
        }
    }
}

/// 绘制快捷导航内置设置子页，窄宽度下控件自动换行到卡片下半区。
pub fn paint_settings(
    list: &mut DrawList,
    area: Rect,
    model: &Model,
    p: &Palette,
    hits: &mut Vec<(Rect, QuickNavHit)>,
) {
    list.text(
        Rect::new(
            area.left + 8.0,
            area.top + 4.0,
            area.right - 8.0,
            area.top + 34.0,
        ),
        mochi_i18n::text("app.quick_navigation.settings_title"),
        TextStyle::Large,
        p.foreground,
    );

    let stacked = area.width() < 640.0;
    let card_h = if stacked { 114.0 } else { 84.0 };
    let ctrl_left = if stacked {
        area.left + 16.0
    } else {
        area.left + 202.0
    };
    let ctrl_top_off = if stacked { 68.0 } else { 27.0 };

    let mut y = area.top + 46.0;
    let paint_card_head = |list: &mut DrawList, y: f32, title_key: &str, desc_key: &str| {
        list.rounded_rect(
            Rect::new(area.left, y, area.right, y + card_h),
            8.0,
            p.surface,
        );
        list.text(
            Rect::new(area.left + 16.0, y + 12.0, area.right - 16.0, y + 34.0),
            mochi_i18n::text(title_key),
            TextStyle::Label,
            p.foreground,
        );
        let desc_right = if stacked {
            area.right - 16.0
        } else {
            area.left + 190.0
        };
        list.text(
            Rect::new(area.left + 16.0, y + 38.0, desc_right, y + 60.0),
            mochi_i18n::text(desc_key),
            TextStyle::Caption,
            p.muted,
        );
    };

    // 1. 默认排序
    paint_card_head(
        list,
        y,
        "app.quick_navigation.default_sort",
        "app.quick_navigation.default_sort_description",
    );
    let sorts = [
        ("manual", "app.quick_navigation.sort.manual"),
        ("recent", "app.quick_navigation.sort.recent"),
        ("usage", "app.quick_navigation.sort.usage"),
        ("created", "app.quick_navigation.sort.created"),
        ("name", "app.quick_navigation.sort.name"),
    ];
    let avail_w = (area.right - 16.0 - ctrl_left).max(160.0);
    let sort_btn_w = ((avail_w - 4.0 * 8.0) / 5.0).clamp(48.0, 76.0);
    for (idx, (value, label_key)) in sorts.into_iter().enumerate() {
        let bx = ctrl_left + idx as f32 * (sort_btn_w + 8.0);
        let rect = Rect::new(
            bx,
            y + ctrl_top_off,
            bx + sort_btn_w,
            y + ctrl_top_off + 32.0,
        );
        paint_pill_button(
            list,
            rect,
            mochi_i18n::text(label_key),
            model.settings.default_sort == value,
            p,
        );
        hits.push((rect, QuickNavHit::SetSort(value.into())));
    }
    y += card_h + 12.0;

    // 2. 网格密度
    paint_card_head(
        list,
        y,
        "app.quick_navigation.grid_density",
        "app.quick_navigation.grid_density_description",
    );
    for (idx, (label, value, hit_minus, hit_plus)) in [
        (
            "app.quick_navigation.columns",
            model.settings.grid.columns,
            QuickNavHit::SetGridColumns(-1),
            QuickNavHit::SetGridColumns(1),
        ),
        (
            "app.quick_navigation.rows",
            model.settings.grid.rows,
            QuickNavHit::SetGridRows(-1),
            QuickNavHit::SetGridRows(1),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let lx = ctrl_left + idx as f32 * 146.0;
        let cy = y + ctrl_top_off;
        list.text(
            Rect::new(lx, cy + 5.0, lx + 36.0, cy + 27.0),
            mochi_i18n::text(label),
            TextStyle::Caption,
            p.muted,
        );
        let minus = Rect::new(lx + 40.0, cy, lx + 66.0, cy + 30.0);
        let plus = Rect::new(lx + 104.0, cy, lx + 130.0, cy + 30.0);
        paint_pill_button(list, minus, "−", false, p);
        list.text(
            Rect::new(lx + 70.0, cy + 5.0, lx + 100.0, cy + 27.0),
            value.to_string(),
            TextStyle::Caption,
            p.foreground,
        );
        paint_pill_button(list, plus, "＋", false, p);
        hits.push((minus, hit_minus));
        hits.push((plus, hit_plus));
    }
    y += card_h + 12.0;

    // 3. 布局模式
    paint_card_head(
        list,
        y,
        "app.quick_navigation.layout",
        "app.quick_navigation.layout_description",
    );
    for (idx, (value, label)) in [
        ("grid", "app.quick_navigation.layout.grid"),
        ("list", "app.quick_navigation.layout.list"),
    ]
    .into_iter()
    .enumerate()
    {
        let bx = ctrl_left + idx as f32 * 84.0;
        let rect = Rect::new(bx, y + ctrl_top_off, bx + 76.0, y + ctrl_top_off + 32.0);
        paint_pill_button(
            list,
            rect,
            mochi_i18n::text(label),
            model.settings.appearance.layout == value,
            p,
        );
        hits.push((rect, QuickNavHit::SetLayout(value.into())));
    }
    y += card_h + 12.0;

    // 4. 卡片字段开关
    paint_card_head(
        list,
        y,
        "app.quick_navigation.card_fields",
        "app.quick_navigation.card_fields_description",
    );
    let field_btn_w = ((avail_w - 3.0 * 8.0) / 4.0).clamp(52.0, 76.0);
    for (idx, (field, label, active)) in [
        (
            "icon",
            "app.quick_navigation.field.icon",
            model.settings.appearance.fields.icon,
        ),
        (
            "name",
            "app.quick_navigation.field.name",
            model.settings.appearance.fields.name,
        ),
        (
            "target",
            "app.quick_navigation.field.target",
            model.settings.appearance.fields.target,
        ),
        (
            "note",
            "app.quick_navigation.field.note",
            model.settings.appearance.fields.note,
        ),
    ]
    .into_iter()
    .enumerate()
    {
        let bx = ctrl_left + idx as f32 * (field_btn_w + 8.0);
        let rect = Rect::new(
            bx,
            y + ctrl_top_off,
            bx + field_btn_w,
            y + ctrl_top_off + 32.0,
        );
        paint_pill_button(list, rect, mochi_i18n::text(label), active, p);
        hits.push((rect, QuickNavHit::ToggleField(field.into())));
    }
    y += card_h + 12.0;

    // 5. 浏览器配置
    list.rounded_rect(
        Rect::new(area.left, y, area.right, y + 84.0),
        8.0,
        p.surface,
    );
    list.text(
        Rect::new(area.left + 16.0, y + 12.0, area.right - 16.0, y + 34.0),
        mochi_i18n::text("app.quick_navigation.browser"),
        TextStyle::Label,
        p.foreground,
    );
    let browser_label = if model.settings.browser.mode == "custom"
        && !model.settings.browser.executable_path.is_empty()
    {
        mochi_i18n::message(
            "app.quick_navigation.browser.custom",
            &[("path", model.settings.browser.executable_path.clone())],
        )
    } else {
        mochi_i18n::text("app.quick_navigation.browser.system_default").to_owned()
    };
    let configure = Rect::new(
        (area.right - 136.0).max(area.left + 16.0),
        y + 27.0,
        area.right - 16.0,
        y + 59.0,
    );
    list.text(
        Rect::new(
            area.left + 16.0,
            y + 40.0,
            (configure.left - 12.0).max(area.left + 32.0),
            y + 63.0,
        ),
        browser_label,
        TextStyle::Caption,
        p.muted,
    );
    paint_pill_button(
        list,
        configure,
        mochi_i18n::text("app.quick_navigation.browser.configure"),
        false,
        p,
    );
    hits.push((configure, QuickNavHit::ConfigureBrowser));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::theme;

    #[test]
    fn flex_geometry_prevents_header_and_group_button_overlap_across_widths() {
        for width in [460.0, 620.0, 820.0, 1280.0] {
            let area = Rect::new(0.0, 0.0, width, 720.0);
            let g = compute_geometry(area, true);
            for btn in [g.add_group, g.import_item, g.add_item] {
                assert!(
                    g.title.intersect(&btn).is_empty(),
                    "title overlapped button at width {width}: {:?} vs {:?}",
                    g.title,
                    btn
                );
                assert!(
                    g.description.intersect(&btn).is_empty(),
                    "description overlapped button at width {width}: {:?} vs {:?}",
                    g.description,
                    btn
                );
                assert!(btn.right <= area.right + 0.5 && btn.left >= area.left - 0.5);
            }
            let (rename, to_root, delete) = g.group_actions.expect("group actions present");
            for gbtn in [rename, to_root, delete] {
                assert!(g.title.intersect(&gbtn).is_empty());
                assert!(g.description.intersect(&gbtn).is_empty());
                assert!(g.sidebar.intersect(&gbtn).is_empty());
            }
            assert!(g.sidebar.intersect(&g.content).is_empty());
        }
    }

    #[test]
    fn group_depth_terminates_cleanly_even_on_corrupted_parent_cycles() {
        let groups = vec![
            Group {
                id: "a".into(),
                name: "A".into(),
                parent_id: Some("b".into()),
                order: 0,
                created_at: String::new(),
            },
            Group {
                id: "b".into(),
                name: "B".into(),
                parent_id: Some("a".into()),
                order: 1,
                created_at: String::new(),
            },
        ];
        assert_eq!(group_path_depth(&groups, "a"), 2);
    }

    #[test]
    fn paint_populates_hits_without_touching_filesystem() {
        let mut model = Model::default();
        model.groups.push(Group {
            id: "dev".into(),
            name: "Dev".into(),
            parent_id: None,
            order: 0,
            created_at: String::new(),
        });
        model.ui.selected = "dev".into();
        let mut list = DrawList::default();
        let mut hits = Vec::new();
        paint(
            &mut list,
            Rect::new(0.0, 0.0, 520.0, 640.0),
            &model,
            theme::tokens().palette(true),
            &mut hits,
        );
        assert!(hits.iter().any(|(_, h)| *h == QuickNavHit::AddItem));
        assert!(hits
            .iter()
            .any(|(_, h)| *h == QuickNavHit::RenameGroup("dev".into())));
    }
}
