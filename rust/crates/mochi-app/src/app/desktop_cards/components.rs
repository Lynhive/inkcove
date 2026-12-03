//! 桌面卡片组件库：读取、保存和交给设计工作台使用。
use super::*;
use model::components::{Component, Library};

impl App {
    /// 当前工作区的用户组件库。按文件修改时间缓存，外部编辑（含 Agent 写入）后自动重新读取。
    pub(in crate::app) fn desktop_components(&mut self) -> Vec<Component> {
        let Some(root) = self.desktop.root.clone() else {
            return Vec::new();
        };
        let modified = std::fs::metadata(Library::path(&root))
            .and_then(|m| m.modified())
            .ok();
        if let Some((cached_root, cached_time, components)) = &self.desktop.components {
            if *cached_root == root && *cached_time == modified {
                return components.clone();
            }
        }
        let components = Library::load(&root)
            .map(|library| library.components)
            .unwrap_or_else(|error| {
                self.desktop_error(error.to_string());
                Vec::new()
            });
        self.desktop.components = Some((root, modified, components.clone()));
        components
    }

    /// 把设计工作台里的组件存入组件库，成功后刷新设计器中的组件列表。
    pub(in crate::app) fn desktop_save_component(
        &mut self,
        name: &str,
        nodes: &[model::studio::Node],
    ) {
        let Some(root) = self.desktop.root.clone() else {
            return;
        };
        let result = (|| -> anyhow::Result<String> {
            let component = Component::capture(name, nodes)?;
            let saved = component.name.clone();
            let mut library = Library::load(&root)?;
            library.upsert(component)?;
            library.save(&root)?;
            Ok(saved)
        })();
        match result {
            Ok(saved) => {
                self.desktop.components = None;
                let components = self.desktop_components();
                if let Some(panel) = self.desktop.panel.as_mut() {
                    panel.components = components;
                    panel.error = None;
                }
                self.set_local_status(mochi_i18n::message(
                    "app.desktop_cards.components.saved",
                    &[("name", saved)],
                ));
            }
            Err(error) => {
                if let Some(panel) = self.desktop.panel.as_mut() {
                    panel.error = Some(error.to_string());
                }
            }
        }
    }
}
