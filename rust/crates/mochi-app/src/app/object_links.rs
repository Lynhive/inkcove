//! 打开块对象链接，并从日程或文档位置创建链接。
use super::*;

impl App {
    /// 打开持久化的块 URL，并在正式编辑器中选中对应的精确源码区间。对每个
    /// 语法合法的块 URL 都返回 `true`，以阻断 `App::open_link` 继续走通用
    /// `inkcove://open` 兜底；解析失败时在状态栏报告错误，保留块定位语义。
    pub(super) fn open_block_object_url(&mut self, target: &str) -> bool {
        let Some(reference) = mochi_core::object_reference::ObjectReference::parse(target) else {
            return false;
        };
        if reference.kind != mochi_core::object_reference::ObjectKind::Block {
            return false;
        }
        let Some(workspace) = self
            .shell
            .workspace()
            .map(|workspace| workspace.root.clone())
        else {
            self.show_global_error_in(
                crate::ui::notifications::Category::Document,
                mochi_i18n::text("app.object_links.no_workspace"),
            );
            return true;
        };
        let Some(path) = reference.resolve_path(Some(&workspace)) else {
            self.show_global_error_in(
                crate::ui::notifications::Category::Document,
                mochi_i18n::text("app.object_links.invalid_path"),
            );
            return true;
        };
        let root = workspace.canonicalize().unwrap_or(workspace.clone());
        let existing = match path.canonicalize() {
            Ok(path) if path.is_file() && mochi_core::paths::path_is_within(&root, &path) => path,
            _ => {
                self.show_global_error_in(
                    crate::ui::notifications::Category::Document,
                    mochi_i18n::message(
                        "app.object_links.file_missing",
                        &[(
                            "path",
                            reference.path.as_deref().unwrap_or_default().to_owned(),
                        )],
                    ),
                );
                return true;
            }
        };
        // `canonicalize` 可能加上 Windows 的 `\\?\` 前缀。只把它用于工作区
        // 边界检查；Shell 的标签去重会保留已打开路径的原有写法，若直接打开
        // 规范化路径会多建一个标签页并丢掉脏缓冲区。
        let open_path = self
            .shell
            .tabs()
            .iter()
            .filter_map(|tab| tab.path())
            .find(|open| open.canonicalize().ok().as_deref() == Some(existing.as_path()))
            .map(Path::to_path_buf)
            .unwrap_or(path);
        if !self.open_file_from_ui(&open_path) {
            self.show_global_error_in(
                crate::ui::notifications::Category::Document,
                mochi_i18n::text("app.object_links.document_open_failed"),
            );
            return true;
        }
        self.state.view = WorkspaceView::Editor;
        self.editor_engaged = true;
        let source_path = self.active_file_path().unwrap_or(open_path);

        let range = self
            .shell
            .active()
            .and_then(|tab| tab.buffer())
            .and_then(|buffer| {
                let document =
                    mochi_core::document_blocks::document_from_source(&source_path, buffer.text())
                        .ok()?;
                let id = reference.block_id.as_deref()?;
                let block = document.find_block(id).ok()?;
                block.marker_span?;
                Some((block.source_span.start, block.source_span.end))
            });
        let Some((start, end)) = range else {
            self.show_global_error_in(
                crate::ui::notifications::Category::Document,
                mochi_i18n::message(
                    "app.object_links.block_missing",
                    &[(
                        "id",
                        reference.block_id.as_deref().unwrap_or_default().to_owned(),
                    )],
                ),
            );
            self.invalidate_main();
            self.sync_state();
            return true;
        };
        if let Some(buffer) = self.shell.active_buffer_mut() {
            buffer.set_cursor(start, false);
            buffer.set_cursor(end, true);
        }
        self.focus = Focus::Main;
        self.after_doc_selection_change(false);
        self.state.status_text = mochi_i18n::message(
            "app.object_links.located",
            &[(
                "id",
                reference.block_id.as_deref().unwrap_or_default().to_owned(),
            )],
        );
        self.invalidate_main();
        self.sync_state();
        true
    }

    /// 打开 `inkcove://agenda` 与 `inkcove://page` 指向的位置。
    pub(super) fn open_app_destination(&mut self, destination: mochi_url::AppDestination) {
        use crate::ui::agenda::View;
        use mochi_url::{AgendaView, AppDestination, AppPage};
        match destination {
            AppDestination::Agenda { date, view, .. } => {
                if !self.has_agenda() {
                    self.notify_pack_required(mochi_core::official_packs::OfficialPackId::Agenda);
                    return;
                }
                self.agenda_commit_panel();
                if self.focus == Focus::ScheduleForm {
                    self.agenda_blur();
                }
                self.state.view = WorkspaceView::Schedule;
                self.reload_schedule();
                let st = &mut self.sched.view;
                let date = date.unwrap_or_else(|| st.today());
                match view {
                    AgendaView::Day => st.goto_day(date),
                    AgendaView::Month => {
                        st.select_week_day(date);
                        st.set_view(View::Month);
                    }
                    AgendaView::WeekPlan => {
                        st.select_week_day(date);
                        st.set_view(View::WeekPlan);
                    }
                    AgendaView::Countdowns => st.set_view(View::Countdowns),
                    AgendaView::Todos => st.set_view(View::Todos),
                    AgendaView::Goals => st.set_view(View::Goals),
                    AgendaView::Projects => st.set_view(View::Projects),
                }
                self.focus = Focus::Main;
            }
            AppDestination::Page { page, .. } => match page {
                AppPage::Home => {
                    self.state.view = WorkspaceView::Home;
                    self.reload_home_dashboard();
                }
                AppPage::Inbox => self.state.view = WorkspaceView::Inbox,
                AppPage::Templates => self.open_auxiliary_page(WorkspaceView::Templates),
                AppPage::Schedule => {
                    if !self.has_agenda() {
                        self.notify_pack_required(
                            mochi_core::official_packs::OfficialPackId::Agenda,
                        );
                        return;
                    }
                    self.state.view = WorkspaceView::Schedule;
                    self.reload_schedule();
                }
                AppPage::Ai => {
                    if !self.has_mochi_ai() {
                        self.notify_pack_required(
                            mochi_core::official_packs::OfficialPackId::MochiAi,
                        );
                        return;
                    }
                    self.ai_focus_surface(ai_surfaces::Surface::Page);
                    if !self.focus_workspace_ai() {
                        self.state.view = WorkspaceView::MochiAi;
                    }
                }
                AppPage::Recent => self.state.view = WorkspaceView::Recent,
                AppPage::QuickNote => {
                    if self.ensure_quick_note_tab() {
                        self.state.view = WorkspaceView::QuickNote;
                        self.focus = Focus::Main;
                        self.editor_engaged = true;
                    }
                }
                AppPage::Graph => self.open_workspace_graph(false),
                AppPage::Settings => {
                    self.open_settings("general");
                    return;
                }
                AppPage::Plugins => {
                    self.open_settings("plugins");
                    return;
                }
                AppPage::Marketplace => self.open_marketplace(),
                AppPage::Automations => {
                    if !self.has_automations() {
                        self.notify_pack_required(
                            mochi_core::official_packs::OfficialPackId::Automations,
                        );
                        return;
                    }
                    self.workflows_open();
                }
                AppPage::DesktopCards => {
                    self.open_desktop_manager();
                    return;
                }
            },
        }
        self.invalidate_main();
        self.sync_state();
    }

    pub(super) fn schedule_link_at(&self, x: f32, y: f32) -> Option<String> {
        if self.state.view != WorkspaceView::Schedule {
            return None;
        }
        use crate::ui::agenda::Hit;
        let id = match self.sched.layout.hit(x, y)? {
            Hit::Slot(id) | Hit::Todo(id) | Hit::Open(id) | Hit::Check(id) => id,
            _ => return None,
        };
        let data = self.sched.view.data.as_ref()?;
        let id = match data.entry(&id).and_then(|e| e.task_id.clone()) {
            Some(task) => task,
            None if id.contains('@') => id.split('@').next()?.to_owned(),
            None => id,
        };
        let kind = match mochi_core::agenda::Kind::of_id(&id)? {
            mochi_core::agenda::Kind::Task => "task",
            mochi_core::agenda::Kind::Project => "project",
            _ => "event",
        };
        let title = data.title_of(&id)?;
        Some(format!(
            "inkcove://open?path=agenda&kind={kind}&item={}&label={}",
            mochi_url::form_encode(&id),
            mochi_url::form_encode(&title)
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 打开块链接时需对照活动标签页解析文档身份；等价路径写法（如 `sub/../note.md`）
    /// 应复用现有的未保存标签页，避免传入规范化的 `\\?\` 路径导致重复开启标签页。
    #[test]
    fn block_url_reuses_dirty_tab_and_selects_the_live_block_range() {
        // SAFETY: 为当前线程幂等初始化 COM 套间，传入空保留指针符合 Win32 契约。
        let _com = mochi_platform::com::ComGuard::sta().ok();
        let root_dir = tempfile::Builder::new()
            .prefix("mochi-block-link-app-")
            .tempdir()
            .unwrap();
        let root = root_dir.path().to_path_buf();
        {
            let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
                root.join("settings.json"),
            ))))
            .unwrap();
            app.shell.open_workspace(&root, || {}).unwrap();

            // 用旧版转换格式生成带块 ID 的文档，作为对象链接的兼容性样例。
            let path = root.join("note.md");
            let conversion = mochi_core::document_blocks::prepare_conversion(
                &path,
                "第一块（磁盘版本）\n\n第二块（磁盘版本）\n",
            )
            .unwrap();
            std::fs::write(&path, &conversion.converted_source).unwrap();
            let persisted = mochi_core::document_blocks::document_from_source(
                &path,
                &conversion.converted_source,
            )
            .unwrap();
            let target = persisted.blocks[0].id.to_string();

            // 待工作区迁移完成后再建立别名，确保此处路径代表等价路径写法，
            // 避免触发知识库迁移逻辑。
            let subdir = root.join("sub");
            std::fs::create_dir_all(&subdir).unwrap();
            let alias = subdir.join("..").join("note.md");
            assert!(app.shell.open_file(&alias));
            let dirty = conversion
                .converted_source
                .replace("第一块（磁盘版本）", "第一块（未保存的当前版本😀）");
            let buffer = app.shell.active_buffer_mut().unwrap();
            buffer.replace_range(0..buffer.text().len(), &dirty);
            assert!(buffer.dirty());
            let before_text = buffer.text().to_owned();
            let before_tabs = app.shell.tabs().len();
            let url = mochi_core::object_reference::build_block_reference(
                &path,
                &target,
                Some(&root),
                Some("当前块"),
            )
            .unwrap();

            assert!(app.open_block_object_url(&url));
            assert_eq!(app.shell.tabs().len(), before_tabs);
            let active = app.shell.active().unwrap();
            assert_eq!(active.path(), Some(alias.as_path()));
            let buffer = active.buffer().unwrap();
            assert!(buffer.dirty());
            assert_eq!(buffer.text(), before_text);

            let live =
                mochi_core::document_blocks::document_from_source(&alias, &before_text).unwrap();
            let block = live.find_block(&target).unwrap();
            let expected = (block.source_span.start, block.source_span.end);
            assert_eq!(buffer.selection(), expected);
            assert_eq!(buffer.selected_text(), &before_text[expected.0..expected.1]);
            assert!(buffer.selected_text().contains("未保存的当前版本😀"));
            assert!(!buffer.selected_text().contains("磁盘版本"));
        }
        let resolved = root.canonicalize().unwrap();
        let temp = std::env::temp_dir().canonicalize().unwrap();
        assert!(
            resolved.starts_with(&temp)
                && resolved.file_name().is_some_and(|name| name
                    .to_string_lossy()
                    .starts_with("mochi-block-link-app-"))
        );
    }

    #[test]
    fn all_jump_list_deep_links_route_to_their_target_views_without_error() {
        let _com = mochi_platform::com::ComGuard::sta().ok();
        let root_dir = tempfile::tempdir().unwrap();
        let root = root_dir.path().to_path_buf();
        {
            let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
                root.join("settings.json"),
            ))))
            .unwrap();
            app.shell.open_workspace(&root, || {}).unwrap();

            app.open_link("inkcove://page?name=quick_note");
            assert_eq!(app.state.view, WorkspaceView::QuickNote);
            assert!(
                app.active_file_path()
                    .is_some_and(|p| p == root.join("小记.md")),
                "quick_note deep link must open workspace 小记.md"
            );

            app.open_link("inkcove://agenda");
            assert_eq!(app.state.view, WorkspaceView::Schedule);

            app.open_link("inkcove://page?name=graph");
            assert_eq!(app.state.view, WorkspaceView::Graph);

            // Also verify ObjectLink card display resolves localized titles for both new pages
            let quick_card =
                crate::ui::object_link::ObjectLink::parse("inkcove://page?name=quick_note")
                    .unwrap();
            assert!(!quick_card.label.is_empty() && !quick_card.label.contains("surfaces."));
            let graph_card =
                crate::ui::object_link::ObjectLink::parse("inkcove://page?name=graph").unwrap();
            assert!(!graph_card.label.is_empty() && !graph_card.label.contains("surfaces."));
        }
    }
}
