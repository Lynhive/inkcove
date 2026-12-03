//! 首次启动欢迎页（Onboarding & Workspace）：工作区历史、快速新建/示例库、主题与本机 CLI Agent 自动检测。

use super::*;
use crate::ui::welcome::{DetectedAgent, RecentWorkspaceItem, WelcomeHit, WelcomeModel};
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

const RECENT_WORKSPACES_KEY: &str = "workspace.recentPaths";
const MAX_RECENT_WORKSPACES: usize = 6;

#[derive(Default)]
pub(super) struct State {
    layout: crate::ui::welcome::WelcomeLayout,
    hover: Option<WelcomeHit>,
    agents: Option<Vec<DetectedAgent>>,
}

impl State {
    pub(super) fn hit(&self, x: f32, y: f32) -> Option<WelcomeHit> {
        self.layout.hit(x, y)
    }

    pub(super) fn update_hover(&mut self, x: f32, y: f32) -> bool {
        let hover = self.hit(x, y);
        let changed = self.hover != hover;
        self.hover = hover;
        changed
    }
}

fn command_on_path(bin: &str) -> bool {
    let Some(path_var) = std::env::var_os("PATH") else {
        return false;
    };
    let exts: &[&str] = if cfg!(windows) {
        &["", ".exe", ".cmd", ".bat"]
    } else {
        &[""]
    };
    for dir in std::env::split_paths(&path_var) {
        for ext in exts {
            if dir.join(format!("{bin}{ext}")).is_file() {
                return true;
            }
        }
    }
    false
}

pub(super) fn detect_local_cli_agents() -> Vec<DetectedAgent> {
    let home = std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from);
    let has_home_dir = |folder: &str| home.as_ref().is_some_and(|h| h.join(folder).exists());
    vec![
        DetectedAgent {
            id: "claude",
            label: "Claude Code",
            installed: command_on_path("claude") || has_home_dir(".claude"),
        },
        DetectedAgent {
            id: "codex",
            label: "Codex CLI",
            installed: command_on_path("codex") || has_home_dir(".codex"),
        },
        DetectedAgent {
            id: "cursor",
            label: "Cursor",
            installed: command_on_path("cursor") || has_home_dir(".cursor"),
        },
        DetectedAgent {
            id: "gemini",
            label: "Gemini CLI",
            installed: command_on_path("gemini") || has_home_dir(".gemini"),
        },
    ]
}

fn write_new_note(path: &Path, body: &str) -> io::Result<()> {
    match OpenOptions::new().write(true).create_new(true).open(path) {
        Ok(mut file) => file.write_all(body.as_bytes()),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Ok(()),
        Err(error) => Err(error),
    }
}

fn is_empty_dir(dir: &Path) -> io::Result<bool> {
    Ok(fs::read_dir(dir)?.next().transpose()?.is_none())
}

/// 当用户选择了非空且尚非 Inkcove 工作区的目录时，自动在其下创建专属子文件夹，
/// 避免将 `.mochi`、`知识库` 等目录直接混入用户已有文件夹。
pub(super) fn resolve_safe_workspace_target(picked: &Path) -> io::Result<(PathBuf, bool)> {
    if picked.join(".mochi").is_dir() || is_empty_dir(picked)? {
        return Ok((picked.to_path_buf(), false));
    }
    let base = picked.join("Inkcove");
    if base.join(".mochi").is_dir() {
        return Ok((base, false));
    }
    if !base.exists() || (base.is_dir() && is_empty_dir(&base)?) {
        fs::create_dir_all(&base)?;
        return Ok((base, true));
    }
    for idx in 2..=99 {
        let candidate = picked.join(format!("Inkcove-{idx}"));
        if candidate.join(".mochi").is_dir() {
            return Ok((candidate, false));
        }
        if !candidate.exists() || (candidate.is_dir() && is_empty_dir(&candidate)?) {
            fs::create_dir_all(&candidate)?;
            return Ok((candidate, true));
        }
    }
    Ok((picked.to_path_buf(), false))
}

fn seed_new_workspace(root: &Path, initially_empty: bool) -> io::Result<()> {
    if initially_empty {
        write_new_note(
            &root.join(mochi_i18n::text("onboarding.initial.name")),
            mochi_i18n::text("onboarding.initial.body"),
        )?;
    }
    Ok(())
}

fn sample_workspace_dir(base: &Path) -> PathBuf {
    base.join("Inkcove")
        .join(mochi_i18n::text("onboarding.sample.folder"))
}

fn sample_workspace_base() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
}

fn is_sample_workspace(root: &Path) -> bool {
    let base = sample_workspace_base();
    ["zh-CN", "en"].into_iter().any(|locale| {
        mochi_i18n::with_locale(locale, || {
            mochi_core::paths::paths_equal(root, sample_workspace_dir(&base))
        })
    })
}

fn ensure_sample_workspace_files(root: &Path) -> io::Result<PathBuf> {
    fs::create_dir_all(root)?;
    let welcome_path = root.join(mochi_i18n::text("onboarding.sample.welcome.name"));
    let welcome_body = mochi_i18n::message(
        "onboarding.sample.welcome.body",
        &[("quick_open", crate::ui::shortcuts::binding("Ctrl+P"))],
    );
    write_new_note(&welcome_path, &welcome_body)?;

    let files = [
        (
            "onboarding.sample.links.name",
            "onboarding.sample.links.body",
        ),
        (
            "onboarding.sample.tasks.name",
            "onboarding.sample.tasks.body",
        ),
        (
            "onboarding.sample.assistant.name",
            "onboarding.sample.assistant.body",
        ),
    ];
    for (name_key, body_key) in files {
        write_new_note(
            &root.join(mochi_i18n::text(name_key)),
            mochi_i18n::text(body_key),
        )?;
    }
    Ok(welcome_path)
}

impl App {
    pub(super) fn recent_workspaces(&self) -> Vec<PathBuf> {
        let mut out: Vec<PathBuf> = self
            .settings
            .get(RECENT_WORKSPACES_KEY)
            .and_then(|raw| serde_json::from_str::<Vec<String>>(&raw).ok())
            .unwrap_or_default()
            .into_iter()
            .map(PathBuf::from)
            .filter(|p| p.is_dir())
            .collect();
        if out.is_empty() {
            if let Some(last) = self.settings.get("workspace.lastPath").map(PathBuf::from) {
                if last.is_dir() {
                    out.push(last);
                }
            }
        }
        out.truncate(MAX_RECENT_WORKSPACES);
        out
    }

    pub(super) fn record_recent_workspace(&self, path: &Path) {
        let current = path.to_string_lossy().to_string();
        let mut list: Vec<String> = self
            .settings
            .get(RECENT_WORKSPACES_KEY)
            .and_then(|raw| serde_json::from_str::<Vec<String>>(&raw).ok())
            .unwrap_or_default();
        list.retain(|item| !item.eq_ignore_ascii_case(&current));
        list.insert(0, current);
        list.truncate(MAX_RECENT_WORKSPACES);
        if let Ok(json) = serde_json::to_string(&list) {
            self.settings.set(RECENT_WORKSPACES_KEY, &json);
        }
    }

    pub(super) fn create_new_workspace(&mut self, hwnd: HWND) {
        let Some(picked) = platform::pick_folder(hwnd) else {
            return;
        };
        if let Err(error) = self.create_workspace_at(hwnd, &picked) {
            self.show_global_error_in(
                crate::ui::notifications::Category::System,
                error.to_string(),
            );
        }
    }

    fn create_workspace_at(&mut self, hwnd: HWND, picked: &Path) -> anyhow::Result<()> {
        // Serialize classification as well as installation: another window may
        // turn the selected empty directory into a workspace while we wait.
        let mut first_manual = self.settings.first_workspace_manual()?;
        let (target, created_subfolder) = resolve_safe_workspace_target(picked)?;
        let initially_empty = is_empty_dir(&target)?;
        let install_manual = first_manual.should_install(
            &target,
            initially_empty && !is_sample_workspace(picked) && !is_sample_workspace(&target),
        )?;
        if install_manual {
            first_manual.prepare_creation(&target)?;
        }
        self.open_workspace(hwnd, target.clone(), true)?;
        let manual_result = if install_manual {
            first_manual.install(&target, || {
                mochi_core::first_workspace_manual::install(&target)
            })
        } else {
            Ok(())
        };
        let welcome_result = seed_new_workspace(&target, initially_empty);
        self.shell.refresh_tree();
        if install_manual {
            self.shell
                .expand(&target.join(mochi_core::paths::KNOWLEDGE_BASE_TYPE_NAME));
            self.shell.expand(
                &target
                    .join(mochi_core::paths::KNOWLEDGE_BASE_TYPE_NAME)
                    .join("Inkcove"),
            );
        }
        self.sync_state();
        self.invalidate_main();
        manual_result?;
        welcome_result?;
        if created_subfolder {
            let folder_name = target
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| "Inkcove".to_string());
            self.show_global_notice(mochi_i18n::message(
                "common.workspace.created_subfolder",
                &[("name", folder_name)],
            ));
        }
        Ok(())
    }

    pub(super) fn open_sample_workspace(&mut self, hwnd: HWND) {
        let base = sample_workspace_base();
        let sample_dir = sample_workspace_dir(&base);
        let Ok(welcome_doc) = ensure_sample_workspace_files(&sample_dir) else {
            return;
        };
        if self.open_workspace(hwnd, sample_dir, true).is_ok() && welcome_doc.is_file() {
            self.open_file_from_ui(&welcome_doc);
        }
    }

    pub(super) fn paint_welcome(&mut self, area: Rect, p: &Palette) {
        let recent_items: Vec<RecentWorkspaceItem> = self
            .recent_workspaces()
            .into_iter()
            .map(|path| {
                let name = path
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| path.to_string_lossy().to_string());
                RecentWorkspaceItem {
                    name,
                    path_display: path.to_string_lossy().to_string(),
                }
            })
            .collect();
        let model = WelcomeModel {
            recent: &recent_items,
            agents: self
                .welcome
                .agents
                .get_or_insert_with(detect_local_cli_agents),
            dark: self.state.dark,
            hover: self.welcome.hover,
        };
        self.welcome.layout = crate::ui::welcome::paint(&mut self.list, area, &model, p);
    }

    pub(super) fn on_welcome_click(&mut self, x: f32, y: f32) {
        let Some(hit) = self.welcome.hit(x, y) else {
            return;
        };
        let hwnd = HWND(self.hwnd_raw as _);
        match hit {
            WelcomeHit::NewWorkspace => self.create_new_workspace(hwnd),
            WelcomeHit::OpenFolder => self.open_workspace_dialog(hwnd),
            WelcomeHit::OpenSample => self.open_sample_workspace(hwnd),
            WelcomeHit::RecentWorkspace(idx) => {
                if let Some(path) = self.recent_workspaces().into_iter().nth(idx) {
                    let _ = self.open_workspace(hwnd, path, true);
                }
            }
            WelcomeHit::ThemeLight => {
                self.persist_chrome_setting(
                    "appearance.themeMode",
                    SettingValue::Text("light".into()),
                );
                self.apply_setting_side_effects("appearance.themeMode");
            }
            WelcomeHit::ThemeDark => {
                self.persist_chrome_setting(
                    "appearance.themeMode",
                    SettingValue::Text("dark".into()),
                );
                self.apply_setting_side_effects("appearance.themeMode");
            }
            WelcomeHit::RefreshAgents => {
                self.welcome.agents = Some(detect_local_cli_agents());
                self.invalidate_main();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manual_path(root: &Path) -> PathBuf {
        root.join(mochi_core::paths::KNOWLEDGE_BASE_TYPE_NAME)
            .join("Inkcove/Inkcove-使用手册.mc")
    }

    #[test]
    fn first_explicit_creation_shows_manual_without_opening_it_and_preserves_deletion() {
        let temp = tempfile::tempdir().unwrap();
        let first = temp.path().join("first");
        let second = temp.path().join("second");
        fs::create_dir(&first).unwrap();
        fs::create_dir(&second).unwrap();
        let settings = Arc::new(SettingsService::new(Some(
            temp.path().join("settings.json"),
        )));
        let mut app = App::with_settings(settings).unwrap();
        app.create_workspace_at(HWND::default(), &first).unwrap();
        let manual = manual_path(&first);
        assert!(manual.is_file());
        assert!(app
            .shell
            .workspace()
            .unwrap()
            .libraries
            .iter()
            .any(|library| library.name == "Inkcove"
                && mochi_core::paths::paths_equal(
                    Path::new(&library.path),
                    first.join("知识库/Inkcove"),
                )));
        assert!(app
            .shell
            .rows()
            .iter()
            .any(|row| mochi_core::paths::paths_equal(&row.path, &manual)));
        assert!(!app.shell.tabs().iter().any(|tab| tab
            .path()
            .is_some_and(|path| mochi_core::paths::paths_equal(path, &manual))));
        let image = first.join("知识库/Inkcove/assets/manual-home.webp");
        fs::remove_file(&manual).unwrap();
        fs::remove_file(&image).unwrap();
        app.create_workspace_at(HWND::default(), &first).unwrap();
        assert!(!manual.exists());
        assert!(!image.exists());
        app.create_workspace_at(HWND::default(), &second).unwrap();
        assert!(!manual_path(&second).exists());
    }

    #[test]
    fn opening_and_selecting_existing_workspace_do_not_claim_first_manual() {
        let temp = tempfile::tempdir().unwrap();
        let existing = temp.path().join("existing");
        let fresh = temp.path().join("fresh");
        fs::create_dir_all(existing.join(".mochi")).unwrap();
        fs::create_dir(&fresh).unwrap();
        let settings = Arc::new(SettingsService::new(Some(
            temp.path().join("settings.json"),
        )));
        let mut app = App::with_settings(settings).unwrap();
        app.open_workspace(HWND::default(), existing.clone(), true)
            .unwrap();
        assert!(!manual_path(&existing).exists());
        app.create_workspace_at(HWND::default(), &existing).unwrap();
        assert!(!manual_path(&existing).exists());
        app.create_workspace_at(HWND::default(), &fresh).unwrap();
        assert!(manual_path(&fresh).is_file());
    }

    #[test]
    fn failed_manual_install_keeps_workspace_open_and_retries_its_original_root() {
        let temp = tempfile::tempdir().unwrap();
        let first = temp.path().join("first");
        let next = temp.path().join("next");
        fs::create_dir_all(first.join(".mochi")).unwrap();
        fs::create_dir(&next).unwrap();
        let blocker = first.join(mochi_core::paths::KNOWLEDGE_BASE_TYPE_NAME);
        fs::write(&blocker, "user file").unwrap();
        let settings = Arc::new(SettingsService::new(Some(
            temp.path().join("settings.json"),
        )));
        settings
            .first_workspace_manual()
            .unwrap()
            .prepare_creation(&first)
            .unwrap();
        let mut app = App::with_settings(settings).unwrap();
        assert!(app.create_workspace_at(HWND::default(), &first).is_err());
        assert!(app.shell.has_workspace());
        assert_eq!(fs::read_to_string(&blocker).unwrap(), "user file");
        app.create_workspace_at(HWND::default(), &next).unwrap();
        assert!(!manual_path(&next).exists());
        fs::remove_file(blocker).unwrap();
        app.create_workspace_at(HWND::default(), &first).unwrap();
        assert!(manual_path(&first).is_file());
    }

    #[test]
    fn sample_workspace_and_recent_history_work() {
        let root_dir = tempfile::tempdir().unwrap();
        let root = root_dir.path().to_path_buf();
        let legacy = root.join("Mochi").join("示例知识库");
        fs::create_dir_all(&legacy).unwrap();
        let legacy_note = legacy.join("00-欢迎来到墨池.md");
        fs::write(&legacy_note, "Existing sample").unwrap();

        crate::ui::shortcuts::load(None);
        let zh = mochi_i18n::with_locale("zh-CN", || {
            let sample = sample_workspace_dir(&root);
            let welcome = ensure_sample_workspace_files(&sample).unwrap();
            let body = fs::read_to_string(&welcome).unwrap();
            assert!(body.contains("欢迎来到 Inkcove"));
            assert!(body.contains("`Ctrl+P`"));
            assert!(sample.join("01-双链与知识图谱.md").is_file());
            fs::write(&welcome, "Edited sample").unwrap();
            ensure_sample_workspace_files(&sample).unwrap();
            assert_eq!(fs::read_to_string(welcome).unwrap(), "Edited sample");

            let fresh = root.join("FreshChineseVault");
            fs::create_dir(&fresh).unwrap();
            seed_new_workspace(&fresh, is_empty_dir(&fresh).unwrap()).unwrap();
            assert!(fresh.join("欢迎使用 Inkcove.md").is_file());
            sample
        });
        crate::ui::shortcuts::load(Some(r#"{"Ctrl+P":"Alt+Q"}"#));
        let en = mochi_i18n::with_locale("en", || {
            let sample = sample_workspace_dir(&root);
            let welcome = ensure_sample_workspace_files(&sample).unwrap();
            let body = fs::read_to_string(welcome).unwrap();
            assert!(body.contains("# Welcome to Inkcove"));
            assert!(body.contains("`Alt+Q`"));
            assert!(body.contains("[[01-Links and Knowledge Graph]]"));
            assert!(sample.join("01-Links and Knowledge Graph.md").is_file());

            let fresh = root.join("FreshVault");
            fs::create_dir(&fresh).unwrap();
            seed_new_workspace(&fresh, is_empty_dir(&fresh).unwrap()).unwrap();
            assert!(fresh.join("Welcome to Inkcove.md").is_file());
            mochi_i18n::with_locale("zh-CN", || {
                seed_new_workspace(&fresh, is_empty_dir(&fresh).unwrap())
            })
            .unwrap();
            assert!(!fresh.join("欢迎使用 Inkcove.md").exists());
            sample
        });
        crate::ui::shortcuts::load(None);
        assert_eq!(fs::read_to_string(legacy_note).unwrap(), "Existing sample");

        let prior = root.join("ExistingWorkspace");
        fs::create_dir(&prior).unwrap();
        fs::write(prior.join("Prior note.mc"), "Existing note").unwrap();
        seed_new_workspace(&prior, is_empty_dir(&prior).unwrap()).unwrap();
        assert_eq!(fs::read_dir(prior).unwrap().count(), 1);

        let settings = Arc::new(SettingsService::new(Some(root.join("settings.json"))));
        let app = App::with_settings(settings).unwrap();
        app.record_recent_workspace(&legacy);
        app.record_recent_workspace(&zh);
        app.record_recent_workspace(&en);
        app.record_recent_workspace(&zh);
        let recent = app.recent_workspaces();
        assert_eq!(recent, vec![zh, en, legacy]);
    }

    #[test]
    fn safe_workspace_target_isolates_non_empty_non_workspace_folders() {
        let root_dir = tempfile::tempdir().unwrap();
        let root = root_dir.path().to_path_buf();
        let empty_dir = root.join("Empty");
        let existing_ws = root.join("ExistingWs");
        let messy_dir = root.join("MessyTools");
        fs::create_dir_all(&empty_dir).unwrap();
        fs::create_dir_all(existing_ws.join(".mochi")).unwrap();
        fs::create_dir_all(&messy_dir).unwrap();
        fs::write(messy_dir.join("api.txt"), "hello").unwrap();

        assert_eq!(
            resolve_safe_workspace_target(&empty_dir).unwrap(),
            (empty_dir.clone(), false)
        );
        assert_eq!(
            resolve_safe_workspace_target(&existing_ws).unwrap(),
            (existing_ws.clone(), false)
        );
        assert_eq!(
            resolve_safe_workspace_target(&messy_dir).unwrap(),
            (messy_dir.join("Inkcove"), true)
        );
    }
}
