//! Debug-only native screenshots driven by the real document, export and font controllers.
use super::*;

impl App {
    pub fn platform_snapshot(scenario: &str, output: &std::path::Path) -> Result<()> {
        let render = || -> anyhow::Result<()> {
            anyhow::ensure!(
                std::env::var_os("MOCHI_VERIFY_OFFSCREEN").is_some(),
                "offscreen isolation is required"
            );
            anyhow::ensure!(
                [
                    "platform-document-light",
                    "platform-document-dark",
                    "platform-export-pdf-light",
                    "platform-export-card-light",
                    "platform-export-markdown-dark",
                    "platform-font-picker-light",
                    "platform-font-picker-dark",
                ]
                .contains(&scenario),
                "unknown platform snapshot: {scenario}"
            );
            let root = output.parent().unwrap().join("runtime").join(scenario);
            std::fs::create_dir_all(&root)?;
            let settings = Arc::new(SettingsService::new(Some(root.join("settings.json"))));
            for (key, value) in [
                ("app.general.language", "en"),
                ("appearance.uiFontFamily", "Arial"),
                ("typography.fontFamily", "Arial"),
                ("code.fontFamily", "Courier New"),
                ("assistant.codeFontFamily", "Courier New"),
                ("appearance.uiFontSize", "14"),
                ("typography.fontSize", "16"),
                ("code.fontSize", "14"),
            ] {
                let key = if key.starts_with("app.") {
                    key.to_owned()
                } else {
                    format!("app.{key}")
                };
                settings.set(&key, value);
            }
            let mut app = App::with_settings(settings)?;
            app.load_chrome_settings();
            let families = [
                crate::gfx::fonts::active_ui_font_family(),
                crate::gfx::fonts::active_document_font_family(),
                crate::gfx::fonts::active_code_font_family(),
            ];
            anyhow::ensure!(
                families == ["Arial", "Arial", "Courier New"],
                "controlled fonts are unavailable: {families:?}"
            );
            let fixture = std::env::var_os("MOCHI_PLATFORM_FIXTURE")
                .ok_or_else(|| anyhow::anyhow!("missing controlled fixture"))?;
            let workspace = root.join("workspace");
            std::fs::create_dir_all(workspace.join(".mochi"))?;
            let path = workspace.join("Project notebook.md");
            std::fs::copy(fixture, &path)?;
            app.shell.open_workspace(&workspace, || {})?;
            anyhow::ensure!(app.shell.open_file(&path), "fixture did not open");
            let snapshot = app.renderer.prepare_snapshot(1200, 800, 96.0)?;
            app.state.dark = scenario.ends_with("dark");
            app.state.view = WorkspaceView::Editor;
            app.focus = Focus::Main;
            app.sync_state();
            app.paint(HWND::default())?;
            if scenario.contains("export") {
                let format = if scenario.contains("card") {
                    "share-card"
                } else if scenario.contains("markdown") {
                    "markdown"
                } else {
                    "pdf"
                };
                app.overlays.export_form =
                    Some(crate::ui::export_dialog::State::new(path, format.into()));
                app.focus = Focus::Dialog;
            }
            if scenario.contains("font-picker") {
                let index = app_settings::descriptors()
                    .iter()
                    .position(|d| d.key == "typography.fontFamily")
                    .unwrap();
                app.open_font_picker(index, Rect::from_size(400.0, 170.0, 340.0, 34.0));
                let menu = app
                    .overlays
                    .menu
                    .as_mut()
                    .ok_or_else(|| anyhow::anyhow!("font picker did not open"))?;
                menu.search
                    .as_mut()
                    .ok_or_else(|| anyhow::anyhow!("font search is missing"))?
                    .set_text("Courier New");
                anyhow::ensure!(
                    menu.items
                        .iter()
                        .any(|item| !item.disabled && item.label.contains("Courier New")),
                    "controlled font query has no results"
                );
            }
            app.paint(HWND::default())?;
            app.renderer.save_snapshot(&snapshot, output)?;
            std::fs::write(
                output.with_extension("json"),
                serde_json::to_vec_pretty(&serde_json::json!({
                    "schema": 1, "scenario": scenario, "passed": true, "renderer": "Direct2D/DirectWrite",
                    "width": 1200, "height": 800, "dpi": 96, "locale": "en", "fonts": families,
                    "fixture": "Project notebook.md", "controller": "App::platform_snapshot",
                }))?,
            )?;
            Ok(())
        };
        render().map_err(|e| {
            windows::core::Error::new(windows::Win32::Foundation::E_FAIL, e.to_string())
        })
    }
}
