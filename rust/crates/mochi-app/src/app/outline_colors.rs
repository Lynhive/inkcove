//! 持久化文档大纲项颜色，并为左右大纲菜单提供颜色选择。
use super::*;

impl App {
    /// 标题颜色和文本锚点只写入 Sidecar，不修改编辑器正文。
    pub(super) fn set_outline_color(&mut self, heading: usize, color: Option<u32>) {
        let Some(path) = self.active_file_path() else {
            return;
        };
        let Some(source) = self
            .shell
            .active()
            .and_then(|tab| tab.buffer())
            .map(|buffer| buffer.text().to_owned())
        else {
            return;
        };
        let Some(anchor) = crate::ui::heading_colors::create(&source, heading) else {
            return;
        };
        let Some(start) = heading_start(&source, heading) else {
            return;
        };
        let result = (|| -> anyhow::Result<Vec<mochi_core::sidecars::HeadingColor>> {
            let mut colors =
                mochi_core::sidecars::load_outline_colors(&path.to_string_lossy())?.headings;
            let parsed = crate::ui::document::parse_ranged(&source);
            let mut existing = None;
            for resolved in crate::ui::heading_colors::resolve(&source, &parsed, &colors) {
                colors[resolved.index].anchor = resolved.anchor;
                if resolved.start == start {
                    existing = Some(resolved.index);
                }
            }
            match (existing, color) {
                (Some(index), Some(color)) => {
                    colors[index] = mochi_core::sidecars::HeadingColor {
                        anchor,
                        color: color & 0x00ff_ffff,
                    };
                }
                (Some(index), None) => {
                    colors.remove(index);
                }
                (None, Some(color)) => colors.push(mochi_core::sidecars::HeadingColor {
                    anchor,
                    color: color & 0x00ff_ffff,
                }),
                (None, None) => return Ok(colors),
            }
            mochi_core::sidecars::save_outline_colors(&path.to_string_lossy(), colors.clone())?;
            Ok(colors)
        })();
        match result {
            Ok(colors) => {
                if let Err(error) = self.doc.load_outline_colors(Some(&path)) {
                    self.show_global_error_in(
                        crate::ui::notifications::Category::Document,
                        mochi_i18n::message(
                            "app.outline.colors_read_failed",
                            &[("error", error.to_string())],
                        ),
                    );
                    return;
                }
                for pane in self.split.panes.values_mut() {
                    pane.doc.update_outline_colors_for(&path, &colors);
                }
                self.doc.update_outline_colors_for(&path, &colors);
                self.doc.invalidate();
                self.invalidate_main();
            }
            Err(error) => self.show_global_error_in(
                crate::ui::notifications::Category::Document,
                mochi_i18n::message(
                    "app.outline.colors_save_failed",
                    &[("error", error.to_string())],
                ),
            ),
        }
    }

    pub(super) fn outline_color_menu_items(heading: usize) -> Vec<MenuItem<MenuAction>> {
        Self::color_picker_items(
            super::color_picker::ColorChoices::Accent,
            None,
            MenuItem::new(
                mochi_i18n::text("app.outline.color.default"),
                MenuAction::OutlineColor {
                    heading,
                    color: None,
                },
            ),
            MenuAction::OutlineColor {
                heading,
                color: None,
            },
        )
    }
}

fn heading_start(source: &str, index: usize) -> Option<usize> {
    crate::ui::document::parse_ranged(source)
        .blocks
        .into_iter()
        .filter(|block| {
            matches!(
                block.block,
                crate::ui::document::Block::Heading { .. }
                    | crate::ui::document::Block::Aligned { level: 1..=6, .. }
            )
        })
        .nth(index)
        .map(|block| block.start)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn outline_color_sidecar_preserves_source_and_survives_reload_and_rename() {
        // SAFETY: 为当前线程幂等初始化 COM 套间，传入空保留指针符合 Win32 契约。
        let _com = mochi_platform::com::ComGuard::sta().ok();
        let root_dir = tempfile::tempdir().unwrap();
        let root = root_dir.path().to_path_buf();
        let path = root.join("同名标题.md");
        std::fs::write(&path, "# 同名\n\n## 同名\n\n# 同名\n").unwrap();
        let settings_path = root.join("settings.json");
        {
            let mut app =
                App::with_settings(Arc::new(SettingsService::new(Some(settings_path.clone()))))
                    .unwrap();
            app.shell.open_workspace(&root, || {}).unwrap();
            assert!(app.shell.open_file_with_mode(&path, true));
            app.state.view = WorkspaceView::Editor;
            app.sync_state();
            app.renderer.prepare_snapshot(1280, 800, 96.0).unwrap();
            app.paint(HWND::default()).unwrap();

            if let Some(buffer) = app.shell.active_buffer_mut() {
                buffer.set_cursor(2, false);
                buffer.set_cursor(4, true);
            }
            let selection = app.shell.active().unwrap().buffer().unwrap().selection();
            app.shell.set_active_scroll(37.0);
            app.set_outline_color(1, Some(0x2878c7));
            assert_eq!(
                app.shell.active().unwrap().buffer().unwrap().selection(),
                selection
            );
            assert_eq!(app.shell.active_scroll(), 37.0);
            app.paint(HWND::default()).unwrap();
            assert_eq!(app.doc.headings()[1].color, Some(0x2878c7));
            assert_eq!(app.doc.headings()[0].color, None);
            assert_eq!(app.doc.headings()[2].color, None);
            let buffer = app.shell.active().unwrap().buffer().unwrap();
            assert_eq!(buffer.text(), "# 同名\n\n## 同名\n\n# 同名\n");
            assert!(!buffer.dirty());
            assert!(app.doc.headings()[1].id.is_none());
            let colors =
                mochi_core::sidecars::load_outline_colors(&path.to_string_lossy()).unwrap();
            assert_eq!(colors.headings.len(), 1);
            assert_eq!(colors.headings[0].color, 0x2878c7);

            app.set_outline_color(1, None);
            app.paint(HWND::default()).unwrap();
            assert_eq!(app.doc.headings()[1].color, None);
            assert!(!app.shell.active_buffer().unwrap().dirty());
            assert_eq!(app.shell.active_buffer().unwrap().selection(), selection);
            app.set_outline_color(1, Some(0x2878c7));
            app.paint(HWND::default()).unwrap();

            let before_rename = app
                .shell
                .active()
                .unwrap()
                .buffer()
                .unwrap()
                .text()
                .to_owned();
            let start = before_rename.find("## 同名").unwrap();
            app.shell
                .active_buffer_mut()
                .unwrap()
                .replace_range(start..start + "## 同名".len(), "## 改名");
            app.doc.invalidate();
            app.paint(HWND::default()).unwrap();
            let renamed = app
                .shell
                .active()
                .unwrap()
                .buffer()
                .unwrap()
                .text()
                .to_owned();
            assert!(!renamed.contains("<!-- mochi:block"));
            assert_eq!(app.doc.headings()[1].text, "改名");
            assert_eq!(app.doc.headings()[1].color, Some(0x2878c7));
            app.shell.save_dirty_tabs().unwrap();

            // 文件区、左侧栏和 AI 侧栏大纲都复用同一套右键操作。
            for placement in ["editor-right", "left-sidebar", "ai-sidebar"] {
                let descriptor = app_settings::descriptor("outline.placement").unwrap();
                app.app_settings
                    .write(descriptor, &SettingValue::Text(placement.into()));
                app.apply_setting_side_effects("outline.placement");
                app.paint(HWND::default()).unwrap();
                assert!(!app.outline.viewport.area.is_empty(), "{placement}");
                let row = outline::hover_rect(
                    app.outline.viewport.area,
                    app.doc.headings().len(),
                    app.outline.viewport.scroll,
                    app.outline.viewport.area.left + 20.0,
                    outline::body(app.outline.viewport.area).top + 2.0,
                )
                .unwrap();
                app.on_right_click((row.left + row.right) / 2.0, (row.top + row.bottom) / 2.0);
                assert!(app
                    .overlays
                    .menu
                    .as_ref()
                    .is_some_and(|menu| menu.items.iter().any(|item| matches!(
                        item.action,
                        MenuAction::OutlineColor { heading: 0, .. }
                    ))));
                app.overlays.menu = None;
            }
        }

        let source = std::fs::read_to_string(&path).unwrap();
        let mut pane = crate::view::DocPane::default();
        pane.set_code_document(Path::new(&path));
        pane.load_outline_colors(Some(&path)).unwrap();
        pane.ensure(
            Rect::new(0.0, 0.0, 900.0, 600.0),
            Some(0),
            Some(&source),
            None,
        );
        pane.apply_outline_colors();
        assert!(pane.headings()[1].id.is_none());
        assert_eq!(pane.headings()[1].color, Some(0x2878c7));
        assert_eq!(pane.headings()[2].color, None);
        assert_eq!(
            mochi_core::sidecars::load_outline_colors(&path.to_string_lossy())
                .unwrap()
                .headings[0]
                .anchor
                .block_text,
            "改名"
        );
    }
}
