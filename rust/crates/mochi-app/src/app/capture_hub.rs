//! 打开快速收集面板，并处理收集条目的查看操作。
use super::*;
use crate::capture_window::{Action, Entry};

impl App {
    pub fn show_capture(&mut self) {
        if self.capture.as_ref().is_some_and(|c| c.hide_if_visible()) {
            return;
        }
        let root = self
            .shell
            .workspace()
            .map(|ws| ws.root.as_path())
            .or_else(|| self.deferred_workspace_root())
            .map(Path::to_path_buf);
        let mut pages: [Vec<Entry>; 5] = Default::default();
        if let Some(root) = &root {
            if self.shell.has_workspace() {
                self.reload_recent();
                self.reload_favorites();
                pages[1] = capture_documents(&self.views.recent.docs);
                pages[2] = capture_documents(&self.views.favorites.docs);
            } else {
                let (recent, favorites) = capture_workspace_documents(root);
                pages[1] = capture_documents(&recent);
                pages[2] = capture_documents(&favorites);
            }
            self.reload_schedule();
            if let Some(data) = &self.sched.view.data {
                use mochi_core::agenda::{query, time as at};
                let now = at::now();
                let today = now.date();
                let mut rows: Vec<(String, Entry)> = Vec::new();
                for slot in query::slots_between(data, today, at::add_days(today, 7), now) {
                    if slot.status != mochi_core::agenda::EntryStatus::Planned || slot.end < now {
                        continue;
                    }
                    let when = if slot.all_day {
                        at::relative_date_label(slot.start.date(), today)
                    } else {
                        format!(
                            "{} {}",
                            at::relative_date_label(slot.start.date(), today),
                            at::hm(slot.start.time())
                        )
                    };
                    rows.push((
                        at::stamp(slot.start),
                        Entry {
                            title: slot.title.clone(),
                            detail: when,
                            action: Action::Schedule(slot.key.clone()),
                        },
                    ));
                }
                for task in data
                    .tasks
                    .iter()
                    .filter(|t| query::is_visible_task(t) && t.status.is_open())
                {
                    let detail = task
                        .due
                        .as_deref()
                        .map(|d| {
                            mochi_i18n::message(
                                "app.capture_hub.due",
                                &[("date", at::due_label(d, today))],
                            )
                        })
                        .unwrap_or_else(|| mochi_i18n::text("app.capture_hub.todo").into());
                    let order = task.due.clone().unwrap_or_else(|| "9999".into());
                    rows.push((
                        order,
                        Entry {
                            title: task.title.clone(),
                            detail,
                            action: Action::Schedule(task.id.clone()),
                        },
                    ));
                }
                rows.sort_by(|a, b| a.0.cmp(&b.0));
                pages[3] = rows.into_iter().map(|(_, e)| e).collect();
            }
            let mut sessions = AiSessionService::new(root).load_index().sessions;
            sessions.sort_by_key(|b| std::cmp::Reverse(b.updated_at.clone()));
            pages[4] = sessions
                .into_iter()
                .map(|s| Entry {
                    title: s.title,
                    detail: mochi_i18n::message(
                        "app.capture_hub.message_count",
                        &[("count", s.message_count.to_string())],
                    ),
                    action: Action::Chat(s.id),
                })
                .collect();
        }
        if let Some(capture) = &self.capture {
            capture.show(root, self.state.dark, pages);
        }
    }

    pub fn open_capture_item(&mut self) {
        let Some(action) = self.capture.as_ref().and_then(|c| c.take_action()) else {
            return;
        };
        if self.hwnd_raw != 0 {
            let hwnd = HWND(self.hwnd_raw as *mut _);
            self.activate_workspace(hwnd);
            crate::platform::deep_link::restore_window_preserving_maximized(hwnd);
        }
        match action {
            Action::File(path) => {
                if self.open_file_from_ui(&path) {
                    self.state.view = WorkspaceView::Editor;
                    self.sync_state();
                }
            }
            Action::Chat(id) => {
                if !self.has_mochi_ai() {
                    self.notify_pack_required(mochi_core::official_packs::OfficialPackId::MochiAi);
                    return;
                }
                self.state.view = WorkspaceView::MochiAi;
                self.ai_open_session(&id);
            }
            Action::Schedule(id) => {
                if !self.has_agenda() {
                    self.notify_pack_required(mochi_core::official_packs::OfficialPackId::Agenda);
                    return;
                }
                self.agenda_open(&id);
            }
            Action::Page(page) => match page {
                1 => self.state.view = WorkspaceView::Recent,
                2 => self.open_favorites(),
                3 => {
                    if !self.has_agenda() {
                        self.notify_pack_required(
                            mochi_core::official_packs::OfficialPackId::Agenda,
                        );
                        return;
                    }
                    self.state.view = WorkspaceView::Schedule;
                }
                4 => {
                    if !self.has_mochi_ai() {
                        self.notify_pack_required(
                            mochi_core::official_packs::OfficialPackId::MochiAi,
                        );
                        return;
                    }
                    self.state.view = WorkspaceView::MochiAi;
                    self.ai_new_session();
                }
                _ => self.state.view = WorkspaceView::Inbox,
            },
            Action::AskAi(question) => {
                if !self.has_mochi_ai() {
                    self.notify_pack_required(mochi_core::official_packs::OfficialPackId::MochiAi);
                    return;
                }
                self.state.ai_panel_open = true;
                self.state.right_panel = crate::ui::chrome::RightPanel::Assistant;
                self.ai.panel.input.set_text(&question);
                self.focus = Focus::AiInput;
                self.sync_state();
            }
            Action::Command(cmd) => {
                let lower = cmd.to_lowercase();
                if lower.contains("graph") || lower.contains("图谱") || lower.contains("星图") {
                    self.open_workspace_graph(false);
                } else if lower.contains("agenda")
                    || lower.contains("todo")
                    || lower.contains("日程")
                {
                    if !self.has_agenda() {
                        self.notify_pack_required(
                            mochi_core::official_packs::OfficialPackId::Agenda,
                        );
                        return;
                    }
                    self.state.view = WorkspaceView::Schedule;
                    self.reload_schedule();
                } else if lower.contains("inbox") || lower.contains("收件箱") {
                    self.state.view = WorkspaceView::Inbox;
                } else if lower.contains("home") || lower.contains("首页") {
                    self.state.view = WorkspaceView::Home;
                    self.reload_home_dashboard();
                } else if lower.contains("setting") || lower.contains("设置") {
                    self.open_settings("general");
                } else {
                    self.toggle_command(crate::ui::command::Mode::Commands);
                }
            }
            Action::VoiceCapture => {
                if !self.has_mochi_ai() {
                    self.notify_pack_required(mochi_core::official_packs::OfficialPackId::MochiAi);
                    return;
                }
                self.state.ai_panel_open = true;
                self.state.right_panel = crate::ui::chrome::RightPanel::Assistant;
                self.toggle_voice_input();
            }
        }
        self.invalidate_main();
    }
}

fn capture_documents(docs: &[views::recent::Doc]) -> Vec<Entry> {
    docs.iter()
        .map(|doc| Entry {
            title: doc.title.clone(),
            detail: doc.parent.clone(),
            action: Action::File(doc.path.clone()),
        })
        .collect()
}

fn capture_workspace_documents(root: &Path) -> (Vec<views::recent::Doc>, Vec<views::recent::Doc>) {
    let libraries: Vec<mochi_core::domain::Library> =
        mochi_core::json2::read_from_file(mochi_core::paths::libraries_file(root))
            .ok()
            .flatten()
            .unwrap_or_default();
    let favorite_libraries: Vec<_> = libraries
        .iter()
        .map(|lib| (lib.name.clone(), PathBuf::from(&lib.path)))
        .collect();
    let recent_libraries: Vec<_> = libraries
        .into_iter()
        .filter(|lib| lib.kind != navigation::HIDDEN_TYPE_ID)
        .map(|lib| (lib.name, PathBuf::from(lib.path)))
        .collect();
    let recent = mochi_core::files::FileService::new()
        .build_file_tree(root)
        .map(|tree| views::recent::collect(&tree, root, &recent_libraries))
        .unwrap_or_default();
    let favorites = mochi_core::favorites::Favorites::load(root)
        .map(|store| views::favorites::collect(&store.paths(), root, &favorite_libraries))
        .unwrap_or_default();
    (recent, favorites)
}
