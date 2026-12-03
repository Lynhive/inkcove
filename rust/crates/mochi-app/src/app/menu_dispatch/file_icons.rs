//! 目录树图标选择：本地化标签用于展示，稳定资源与样式 ID 用于操作。
use super::{MenuAction, MenuItem};
use crate::ui::icons::{self, Icon};
use std::path::Path;

pub(super) fn items(path: &Path) -> Vec<MenuItem<MenuAction>> {
    let catalog = icons::catalog();
    let mut items = vec![MenuItem::new(
        mochi_i18n::text("icons.action.reset"),
        MenuAction::SetFileIcon(path.to_owned(), None),
    )
    .icon(Icon::FILE)];
    let pictograms = catalog
        .iter()
        .copied()
        .filter(|icon| icons::style_id(*icon) != "line")
        .collect::<Vec<_>>();
    if !pictograms.is_empty() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos() as usize)
            .unwrap_or(0);
        let random = pictograms[nanos % pictograms.len()];
        items.push(
            MenuItem::new(
                mochi_i18n::text("icons.action.random"),
                MenuAction::SetFileIcon(path.to_owned(), Some(random.0.into())),
            )
            .icon(Icon::SPARKLES),
        );
    }
    let mut previous_style = "";
    for icon in catalog {
        let style_id = icons::style_id(icon);
        let style = icons::style_label(icon);
        let category = icons::category(icon);
        let mut item = MenuItem::new(
            icons::label(icon),
            MenuAction::SetFileIcon(path.to_owned(), Some(icon.0.into())),
        )
        .icon(icon)
        .shortcut(format!("{category} · {style}"))
        .search_terms(format!(
            "{} {} {category} {style}",
            icon.0,
            icons::search_terms(icon)
        ));
        if style_id != previous_style {
            item = item.separated();
            previous_style = style_id;
        }
        items.push(item);
    }
    items
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::{layout::Rect, widgets::Menu};

    #[test]
    fn english_icon_labels_keep_stable_actions_and_style_groups() {
        mochi_i18n::with_locale("en", || {
            let path = Path::new("C:/notes/example");
            let catalog = icons::catalog();
            let menu = items(path);
            assert_eq!(menu[0].label, "Restore default icon");
            let MenuAction::SetFileIcon(_, Some(random_id)) = &menu[1].action else {
                panic!("random icon must keep its stable action");
            };
            assert_ne!(icons::style_id(icons::named(random_id).unwrap()), "line");
            assert_eq!(menu.len(), catalog.len() + 2);
            for (item, icon) in menu.iter().skip(2).zip(catalog) {
                assert_eq!(
                    item.action,
                    MenuAction::SetFileIcon(path.to_owned(), Some(icon.0.into()))
                );
                assert!(!item.label.contains("[missing translation]"));
                assert!(!item
                    .label
                    .chars()
                    .any(|ch| ('\u{4e00}'..='\u{9fff}').contains(&ch)));
            }
            let books = icons::named("FluentBooks").unwrap();
            assert_eq!(icons::label(books), "Books");
            assert_eq!(icons::category(books), "Learning");
            assert_eq!(icons::style_label(books), "Color");
        });
    }

    #[test]
    fn tree_icon_search_preserves_ids_for_chinese_english_and_styles() {
        let path = Path::new("C:/notes/学习");
        for query in ["书籍", "FluentBooks", "reading", "学习", "彩色", "实心"] {
            let mut menu = Menu::open_searchable(
                items(path),
                10.0,
                10.0,
                Rect::from_size(0.0, 0.0, 900.0, 700.0),
                "搜索图标",
            );
            menu.search.as_mut().unwrap().set_text(query);
            let matching = menu
                .items
                .iter()
                .enumerate()
                .filter(|(index, _)| menu.item_rect(*index).is_some())
                .collect::<Vec<_>>();
            assert!(!matching.is_empty(), "{query}");
            for (_, item) in matching {
                let MenuAction::SetFileIcon(target, Some(id)) = &item.action else {
                    panic!("filtered icon must retain its action");
                };
                assert_eq!(target, path);
                assert_eq!(icons::named(id), item.icon);
            }
        }
    }

    #[test]
    fn tree_icon_picker_keeps_restore_and_legacy_choices_but_prioritizes_pictures() {
        let items = items(Path::new("C:/notes/topic"));
        assert!(matches!(items[0].action, MenuAction::SetFileIcon(_, None)));
        let first = items.iter().skip(2).find_map(|item| item.icon).unwrap();
        assert_eq!(icons::style_label(first), "彩色");
        assert!(items.iter().any(|item| item.icon == Some(Icon::FOLDER)));
        let MenuAction::SetFileIcon(_, Some(id)) = &items[1].action else {
            panic!("random icon missing");
        };
        assert_ne!(icons::style_label(icons::named(id).unwrap()), "线条");
    }
}
