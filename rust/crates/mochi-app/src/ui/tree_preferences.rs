//! 目录树持久化着色样式、模块图标显隐与知识库导航显隐配置。
use super::theme::{self, Palette};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

pub const STYLES_KEY: &str = "sidebar.nodeStyles";
pub const MODULE_ICONS_KEY: &str = "sidebar.moduleIcons";
pub const HIDDEN_LIBRARIES_KEY: &str = "navigation.hiddenLibraries";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorTarget {
    Background,
    Text,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct NodeStyle {
    pub background: Option<u32>,
    pub text: Option<u32>,
    pub include_folders: bool,
    pub include_files: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Styles(pub BTreeMap<String, NodeStyle>);

/// 全局导航栏中的知识库外观与文件树根节点分开保存，键加此前缀。
pub const NAVIGATION_PREFIX: &str = "nav:";

/// 导航栏条目的样式键路径；与文件树节点的样式互不影响。
pub fn navigation_path(path: &Path) -> PathBuf {
    PathBuf::from(format!("{NAVIGATION_PREFIX}{}", path.display()))
}

pub fn path_key(path: &Path) -> String {
    mochi_core::paths::forward_slash_path(path)
        .trim_end_matches('/')
        .to_lowercase()
}

impl Styles {
    pub fn parse(value: &str) -> Self {
        serde_json::from_str(value).unwrap_or_default()
    }
    pub fn read() -> Self {
        Self::parse(&super::settings_values::text(STYLES_KEY, "{}"))
    }
    pub fn value(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| "{}".into())
    }
    pub fn style(&self, path: &Path) -> NodeStyle {
        self.0.get(&path_key(path)).cloned().unwrap_or_default()
    }
    pub fn set_color(&mut self, path: &Path, target: ColorTarget, color: Option<u32>) {
        let style = self.0.entry(path_key(path)).or_default();
        match target {
            ColorTarget::Background => style.background = color,
            ColorTarget::Text => style.text = color,
        }
    }
    /// 路径移动后把该节点及其子节点的样式（含导航栏条目）迁到新路径；返回是否有变化。
    pub fn remap(&mut self, from: &Path, to: &Path) -> bool {
        let tree = self.remap_key(path_key(from), path_key(to));
        let navigation = self.remap_key(
            path_key(&navigation_path(from)),
            path_key(&navigation_path(to)),
        );
        tree || navigation
    }
    fn remap_key(&mut self, from: String, to: String) -> bool {
        if from == to {
            return false;
        }
        let moved = self
            .0
            .keys()
            .filter(|key| {
                key.strip_prefix(from.as_str())
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
            })
            .cloned()
            .collect::<Vec<_>>();
        for key in &moved {
            if let Some(style) = self.0.remove(key) {
                self.0.insert(format!("{to}{}", &key[from.len()..]), style);
            }
        }
        !moved.is_empty()
    }
    pub fn toggle_scope(&mut self, path: &Path, folders: bool) {
        let style = self.0.entry(path_key(path)).or_default();
        if folders {
            style.include_folders = !style.include_folders;
        } else {
            style.include_files = !style.include_files;
        }
    }
    pub fn resolved(&self, path: &Path, is_dir: bool) -> (Option<u32>, Option<u32>) {
        let key = path_key(path);
        let direct = self.0.get(&key);
        let background = direct.and_then(|s| s.background).or_else(|| {
            self.0
                .iter()
                .filter(|(parent, style)| {
                    key.strip_prefix(parent.as_str())
                        .is_some_and(|rest| rest.starts_with('/'))
                        && if is_dir {
                            style.include_folders
                        } else {
                            style.include_files
                        }
                })
                .filter_map(|(parent, style)| style.background.map(|color| (parent.len(), color)))
                .max_by_key(|(len, _)| *len)
                .map(|(_, color)| color)
        });
        (background, direct.and_then(|s| s.text))
    }
    pub fn palette(&self, path: &Path, is_dir: bool, palette: &Palette) -> (Palette, Option<u32>) {
        let (background, text) = self.resolved(path, is_dir);
        let mut result = *palette;
        if let Some(background) = background {
            result.surface_muted = theme::mix(palette.accent, background, 0.16);
            let r = ((background >> 16) & 0xFF) as f32;
            let g = ((background >> 8) & 0xFF) as f32;
            let b = (background & 0xFF) as f32;
            result.foreground = if 0.2126 * r + 0.7152 * g + 0.0722 * b > 150.0 {
                0x243447
            } else {
                0xF3F4F6
            };
        }
        if let Some(text) = text {
            let surface = background.unwrap_or(palette.background);
            let target = if theme::contrast(0x000000, surface) >= theme::contrast(0xFFFFFF, surface)
            {
                0x000000
            } else {
                0xFFFFFF
            };
            result.foreground = (0..=32)
                .map(|step| theme::mix(target, text, step as f32 / 32.0))
                .find(|candidate| theme::contrast(*candidate, surface) >= 4.5)
                .unwrap_or(target);
        }
        (result, background)
    }
}

pub fn module_icons(value: &str, module: &str, fallback: bool) -> bool {
    serde_json::from_str::<BTreeMap<String, bool>>(value)
        .unwrap_or_default()
        .get(module)
        .copied()
        .unwrap_or(fallback)
}
pub fn show_module_icons(module: &str) -> bool {
    module_icons(
        &super::settings_values::text(MODULE_ICONS_KEY, "{}"),
        module,
        super::settings_values::boolean("sidebar.showFileIcons", true),
    )
}
pub fn set_module_icons(value: &str, module: &str, visible: bool) -> String {
    let mut values = serde_json::from_str::<BTreeMap<String, bool>>(value).unwrap_or_default();
    values.insert(module.to_owned(), visible);
    serde_json::to_string(&values).unwrap_or_else(|_| "{}".into())
}
pub fn hidden_libraries(value: &str) -> BTreeSet<String> {
    serde_json::from_str(value).unwrap_or_default()
}
pub fn set_library_hidden(value: &str, library: &str, hidden: bool) -> String {
    let mut values = hidden_libraries(value);
    if hidden {
        values.insert(library.to_owned());
    } else {
        values.remove(library);
    }
    serde_json::to_string(&values).unwrap_or_else(|_| "[]".into())
}
pub fn setting_summary(key: &str, value: &str) -> Option<String> {
    match key {
        HIDDEN_LIBRARIES_KEY => Some(mochi_i18n::message(
            "settings.tree.hiddenLibraries.summary",
            &[("count", hidden_libraries(value).len().to_string())],
        )),
        MODULE_ICONS_KEY => Some(mochi_i18n::text("settings.tree.moduleIcons.summary").into()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn background_inheritance_respects_file_and_folder_scopes_and_boundaries() {
        let mut styles = Styles::default();
        styles.set_color(
            Path::new("C:/notes/topic"),
            ColorTarget::Background,
            Some(0x112233),
        );
        styles.toggle_scope(Path::new("C:/notes/topic"), false);
        assert_eq!(
            styles
                .resolved(Path::new("c:\\notes\\topic\\child.md"), false)
                .0,
            Some(0x112233)
        );
        assert_eq!(
            styles.resolved(Path::new("C:/notes/topic/sub"), true).0,
            None
        );
        assert_eq!(
            styles
                .resolved(Path::new("C:/notes/topic-other/file.md"), false)
                .0,
            None
        );
        styles.toggle_scope(Path::new("C:/notes/topic"), true);
        styles.set_color(
            Path::new("C:/notes/topic/sub"),
            ColorTarget::Background,
            Some(0x445566),
        );
        styles.toggle_scope(Path::new("C:/notes/topic/sub"), false);
        styles.set_color(
            Path::new("C:/notes/topic/sub/child.md"),
            ColorTarget::Text,
            Some(0x778899),
        );
        assert_eq!(
            styles.resolved(Path::new("C:/notes/topic/sub/child.md"), false),
            (Some(0x445566), Some(0x778899))
        );
        assert_eq!(Styles::parse(&styles.value()), styles);
    }
    #[test]
    fn remap_moves_node_and_descendant_styles_but_not_siblings() {
        let mut styles = Styles::default();
        styles.set_color(Path::new("C:/n/a"), ColorTarget::Background, Some(1));
        styles.set_color(Path::new("C:/n/a/x.md"), ColorTarget::Text, Some(2));
        styles.set_color(Path::new("C:/n/ab"), ColorTarget::Background, Some(3));
        let nav = navigation_path(Path::new("C:/n/a"));
        styles.set_color(&nav, ColorTarget::Text, Some(4));
        assert!(styles.remap(Path::new("C:/n/a"), Path::new("C:/n/b")));
        assert_eq!(styles.style(Path::new("C:/n/b")).background, Some(1));
        assert_eq!(styles.style(Path::new("C:/n/b/x.md")).text, Some(2));
        assert_eq!(styles.style(Path::new("C:/n/a")), NodeStyle::default());
        assert_eq!(styles.style(Path::new("C:/n/ab")).background, Some(3));
        let moved_nav = navigation_path(Path::new("C:/n/b"));
        assert_eq!(styles.style(&moved_nav).text, Some(4));
        assert!(!styles.remap(Path::new("C:/n/missing"), Path::new("C:/n/c")));
    }
    #[test]
    fn navigation_styles_are_independent_of_tree_styles() {
        let root = Path::new("C:/n/lib");
        let mut styles = Styles::default();
        styles.set_color(root, ColorTarget::Background, Some(1));
        assert_eq!(styles.resolved(&navigation_path(root), true), (None, None));
        styles.set_color(&navigation_path(root), ColorTarget::Text, Some(2));
        assert_eq!(styles.resolved(root, true), (Some(1), None));
        assert_eq!(
            styles.resolved(&navigation_path(root), true),
            (None, Some(2))
        );
    }
    #[test]
    fn module_icons_override_only_the_selected_module() {
        let value = set_module_icons("{}", "knowledge-base", false);
        assert!(!module_icons(&value, "knowledge-base", true));
        assert!(module_icons(&value, "favorites", true));
        assert!(!module_icons(&value, "other", false));
    }
    #[test]
    fn hidden_library_preferences_use_stable_ids_and_round_trip() {
        let hidden = set_library_hidden("", "stable-id", true);
        assert!(hidden_libraries(&hidden).contains("stable-id"));
        assert_eq!(set_library_hidden(&hidden, "stable-id", false), "[]");
    }
    #[test]
    fn marked_rows_and_text_colors_remain_readable_in_both_themes() {
        let path = Path::new("C:/notes/topic");
        let mut styles = Styles::default();
        styles.set_color(path, ColorTarget::Background, Some(0xD5E6F6));
        for dark in [false, true] {
            let (palette, background) = styles.palette(path, true, theme::tokens().palette(dark));
            assert!(theme::contrast(palette.foreground, background.unwrap()) >= 4.5);
        }
        for color in [0xD64545, 0xD97706, 0xB58900, 0x25804C, 0x2878C7, 0x8056B3] {
            styles.set_color(path, ColorTarget::Text, Some(color));
            for dark in [false, true] {
                let (palette, background) =
                    styles.palette(path, true, theme::tokens().palette(dark));
                assert!(theme::contrast(palette.foreground, background.unwrap()) >= 4.5);
            }
        }
    }
}
