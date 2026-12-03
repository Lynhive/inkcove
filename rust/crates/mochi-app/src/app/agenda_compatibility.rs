//! 日程数据加载与只读兼容模式详情。
use super::*;
use crate::ui::agenda::{self, panel, Focused, Toast, View};
use anyhow::Context as _;
use mochi_core::agenda::{time as at, AgendaStore, Editor, Source};

impl App {
    pub(super) fn agenda_refresh_for_edit(&mut self) -> bool {
        self.agenda_refresh_if_stale();
        !self.sched.view.is_read_only() && self.sched.view.data.is_some()
    }

    /// 重读数据（打开页面、每次改动之后、磁盘被别处改过时）。
    pub(super) fn reload_schedule(&mut self) {
        let Some(store) = self.agenda_store() else {
            self.sched.view.data = None;
            self.sched.view.error.clear();
            self.sched.view.compatibility = Default::default();
            self.sched.view.unsupported_records.clear();
            self.sched.view.compatibility_raw_document = None;
            self.sched.view.close_compatibility_details();
            self.sched.stamp = None;
            return;
        };
        self.agenda_bind_workspace(&store);
        self.sched.view.now = at::now();
        match store.load_for_display() {
            Ok(snapshot) => {
                self.sched.stamp = Some(store.stamp());
                let read_only = snapshot.compatibility.is_read_only();
                self.sched.view.error.clear();
                self.sched.view.data = Some(snapshot.data);
                self.sched.view.compatibility = snapshot.compatibility;
                self.sched.view.unsupported_records = snapshot.unsupported_records;
                self.sched.view.compatibility_raw_document = snapshot.raw_document;
                self.sched.view.compatibility_record = None;
                if read_only {
                    self.sched.view.drag = None;
                    self.sched.view.plan = None;
                    self.sched.view.pressed = None;
                    self.sched.inspector_layout = Default::default();
                    if self
                        .drag
                        .as_ref()
                        .is_some_and(|drag| drag.target == DragTarget::ScheduleBlock)
                    {
                        self.drag = None;
                    }
                    if matches!(self.focus, Focus::ScheduleQuick | Focus::ScheduleForm) {
                        self.agenda_blur();
                    }
                } else {
                    self.sched.view.compatibility_details = false;
                }
                if self.sched.view.view == View::History {
                    self.sched.view.history = store.history(200);
                }
                if !read_only {
                    self.agenda_sync_panel();
                    self.agenda_refresh_document_chips();
                }
            }
            Err(error) => {
                self.sched.stamp = Some(store.stamp());
                self.sched.view.data = None;
                self.sched.view.compatibility = Default::default();
                self.sched.view.unsupported_records.clear();
                self.sched.view.compatibility_raw_document = None;
                self.sched.view.close_compatibility_details();
                self.sched.view.drag = None;
                self.sched.view.plan = None;
                self.sched.inspector_layout = Default::default();
                if self
                    .drag
                    .as_ref()
                    .is_some_and(|drag| drag.target == DragTarget::ScheduleBlock)
                {
                    self.drag = None;
                }
                if matches!(self.focus, Focus::ScheduleQuick | Focus::ScheduleForm) {
                    self.agenda_blur();
                }
                self.sched.view.error = format!("{error:#}");
            }
        }
    }

    /// 换了工作区就丢掉上一个工作区的撤销栈和页面状态。
    pub(super) fn agenda_bind_workspace(&mut self, store: &AgendaStore) {
        if self.sched.workspace.as_deref() != Some(store.workspace()) {
            self.sched.workspace = Some(store.workspace().to_path_buf());
            self.sched.undo.clear();
            self.sched.redo.clear();
            let placement_override = self.sched.view.panel_placement_override;
            self.sched.view = agenda::State::default();
            self.sched.view.panel_placement_override = placement_override;
            self.sched.view.panel_docked =
                placement_override.unwrap_or_else(|| self.agenda_panel_default_docked());
            self.sched.view.write_mode = self.sched.view.panel_docked;
        }
    }

    /// 磁盘上的数据被 AI、桌面卡片或另一个窗口改过就重读。
    pub(super) fn agenda_refresh_if_stale(&mut self) {
        let Some(store) = self.agenda_store() else {
            return;
        };
        if self.sched.stamp.is_none()
            || self.sched.workspace.as_deref() != Some(store.workspace())
            || self.sched.stamp != Some(store.stamp())
        {
            self.reload_schedule();
        }
    }

    /// 在只读界面中查看原始记录；保留已有检查器草稿。
    pub(super) fn agenda_open_compatibility_record(&mut self, key: &str) -> bool {
        let head = key.split('@').next().unwrap_or(key);
        let result = (|| -> anyhow::Result<(String, serde_json::Value)> {
            let raw = self
                .sched
                .view
                .compatibility_raw_document
                .as_ref()
                .context(mochi_i18n::text("app.agenda.record_missing"))?;
            let record = [
                "wishes",
                "goals",
                "tasks",
                "entries",
                "routines",
                "projects",
                "countdowns",
            ]
            .iter()
            .filter_map(|collection| raw.get(collection).and_then(serde_json::Value::as_array))
            .flatten()
            .find(|record| record.get("id").and_then(serde_json::Value::as_str) == Some(head))
            .cloned()
            .context(mochi_i18n::text("app.agenda.record_missing"))?;
            let title = self
                .sched
                .view
                .data
                .as_ref()
                .and_then(|data| data.title_of(head))
                .filter(|title| !title.is_empty())
                .or_else(|| {
                    record
                        .get("title")
                        .or_else(|| record.get("name"))
                        .and_then(serde_json::Value::as_str)
                        .map(str::to_owned)
                })
                .unwrap_or_else(|| head.to_owned());
            Ok((title, record))
        })();
        match result {
            Ok(record) => {
                self.sched.view.selected = Some(key.to_owned());
                self.sched.view.compatibility_details = false;
                self.sched.view.compatibility_record = Some(record);
                self.sched.view.scroll = 0.0;
                true
            }
            Err(error) => {
                self.sched.view.error = format!("{error:#}");
                false
            }
        }
    }

    pub(super) fn agenda_store(&self) -> Option<AgendaStore> {
        self.shell
            .workspace()
            .map(|workspace| workspace.root.as_path())
            .or_else(|| self.deferred_workspace_root())
            .map(AgendaStore::new)
    }

    /// 面板展示的记录在别处被改了：面板没有未保存的编辑时跟着刷新。
    fn agenda_sync_panel(&mut self) {
        if self.sched.view.is_read_only() {
            return;
        }
        let st = &mut self.sched.view;
        let (Some(data), Some(pn)) = (st.data.as_ref(), st.panel.as_ref()) else {
            return;
        };
        let Some(id) = pn.record_id().map(str::to_owned) else {
            return;
        };
        if pn.dirty() || pn.focus.is_some() {
            return;
        }
        match panel::Panel::open(data, &id) {
            Some(mut fresh) => {
                fresh.scroll = pn.scroll;
                fresh.prompt = pn.prompt.clone();
                st.panel = Some(fresh);
            }
            None => st.panel = None,
        }
    }
    pub(super) fn agenda_focused(&self) -> Option<Focused> {
        if (self.sched.view.is_read_only() || self.sched.view.data.is_none())
            && self.focus != Focus::ScheduleQuery
        {
            return None;
        }
        match self.focus {
            Focus::ScheduleQuick => Some(Focused::Quick),
            Focus::ScheduleQuery => Some(Focused::Query),
            Focus::ScheduleForm => self
                .sched
                .view
                .panel
                .as_ref()
                .and_then(|p| p.focus)
                .map(Focused::Field),
            _ => None,
        }
    }
    /// 执行一次修改并记入撤销栈。失败时展示错误并返回 `None`。
    pub(super) fn agenda_mutate<R>(
        &mut self,
        toast: Option<String>,
        f: impl FnOnce(&mut Editor<'_>) -> anyhow::Result<R>,
    ) -> Option<R> {
        if !self.agenda_refresh_for_edit() {
            return None;
        }
        let store = self.agenda_store()?;
        match store.mutate(Source::User, f) {
            Ok((result, change)) => {
                self.sched.view.error.clear();
                self.agenda_push_undo(change);
                self.sched.view.toast = toast.map(|message| Toast {
                    message,
                    undo: true,
                });
                self.reload_schedule();
                self.desktop_mark_stale();
                Some(result)
            }
            Err(error) => {
                self.reload_schedule();
                self.sched.view.toast = None;
                self.sched.view.error = format!("{error:#}");
                None
            }
        }
    }
}
