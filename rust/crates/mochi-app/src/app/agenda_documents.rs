//! 日程事项与关联文档的双向控制器，存储与 AI 会话挂载相互独立。
use super::*;
use crate::ui::agenda::document_chips::Chip;
use mochi_core::agenda::{
    documents::{self, AgendaDocumentService, AncestorOptions},
    AgendaStore, Kind,
};
use mochi_core::object_reference::{self as objects, ObjectCandidate, ObjectKind, ObjectReference};

#[derive(Default)]
pub(super) struct BacklinkCache {
    key: Option<(
        PathBuf,
        PathBuf,
        mochi_core::agenda::store::Stamp,
        Option<mochi_core::agenda::store::Stamp>,
    )>,
    chips: Vec<Chip>,
}

impl App {
    pub(super) fn agenda_refresh_document_chips(&mut self) {
        let Some(root) = self.shell.workspace().map(|ws| ws.root.clone()) else {
            return;
        };
        let Some(data) = self.sched.view.data.as_ref() else {
            return;
        };
        let Some(pn) = self.sched.view.panel.as_mut() else {
            return;
        };
        let Some(id) = pn.record_id().map(str::to_owned) else {
            return;
        };
        let service = AgendaDocumentService::new(&root);
        match service.docs_for_item(data, &id) {
            Ok(mounts) => {
                pn.documents = mounts
                    .into_iter()
                    .map(|mount| {
                        let path = service.document_absolute_path(&mount);
                        Chip {
                            key: mount.document_path.clone(),
                            title: Path::new(&mount.document_path)
                                .file_stem()
                                .map(|x| x.to_string_lossy().into_owned())
                                .unwrap_or_else(|| mount.document_path.clone()),
                            kind: mount.kind,
                            missing: path.as_ref().is_none_or(|path| !path.is_file()),
                            automatic: !mount.manual,
                        }
                    })
                    .collect()
            }
            Err(error) => pn.error = error.to_string(),
        }
    }

    pub(super) fn agenda_pick_documents(&mut self, key: &str) {
        self.agenda_commit_panel();
        let id = if key.contains('@') {
            let Some(id) = self.agenda_mutate(None, |editor| editor.resolve_entry(key)) else {
                return;
            };
            self.agenda_open_in_place(&id);
            id
        } else {
            key.to_owned()
        };
        self.open_object_picker(object_picker_host::Purpose::AgendaDocuments(id));
    }

    /// Used by both the document tree and an open document tab's context menu.
    pub(super) fn agenda_attach_document(&mut self, path: PathBuf) {
        self.reload_schedule();
        self.open_object_picker(object_picker_host::Purpose::AgendaItems(path));
    }

    pub(super) fn agenda_finish_document_mounts(&mut self, id: &str, paths: &[PathBuf]) {
        let Some(root) = self.shell.workspace().map(|ws| ws.root.clone()) else {
            return;
        };
        let Some(data) = self.sched.view.data.as_ref() else {
            return;
        };
        let result = AgendaDocumentService::new(root).set_manual_documents(data, id, paths);
        self.agenda_document_result(result);
    }

    pub(super) fn agenda_finish_item_mounts(
        &mut self,
        path: &Path,
        references: &[ObjectReference],
        options: AncestorOptions,
    ) {
        let Some(root) = self.shell.workspace().map(|ws| ws.root.clone()) else {
            return;
        };
        let Some(data) = self.sched.view.data.as_ref() else {
            return;
        };
        let ids = references
            .iter()
            .filter(|reference| {
                reference.kind.scope() == mochi_core::object_reference::ObjectScope::Schedule
            })
            .filter_map(|reference| reference.item_id.clone())
            .collect::<Vec<_>>();
        let result = AgendaDocumentService::new(root).set_document_items(data, path, &ids, options);
        self.agenda_document_result(result);
    }

    fn agenda_document_result(&mut self, result: anyhow::Result<()>) {
        match result {
            Ok(()) => {
                self.agenda_refresh_document_chips();
                self.agenda_refresh_document_backlinks();
                self.refresh_right_panel();
                self.state.status_text = mochi_i18n::text("agenda_documents.saved").into();
                self.invalidate_main();
            }
            Err(error) => self.show_global_error_in(
                crate::ui::notifications::Category::Document,
                error.to_string(),
            ),
        }
    }

    pub(super) fn agenda_detach_document(&mut self, id: &str, relative: &str) {
        let Some(root) = self.shell.workspace().map(|ws| ws.root.clone()) else {
            return;
        };
        let Some(data) = self.sched.view.data.as_ref() else {
            return;
        };
        let service = AgendaDocumentService::new(&root);
        let result = service.detach(data, id, &root.join(relative));
        self.agenda_document_result(result);
    }

    pub(super) fn agenda_open_document(&mut self, relative: &str) {
        let Some(root) = self.shell.workspace().map(|ws| ws.root.clone()) else {
            return;
        };
        let service = AgendaDocumentService::new(&root);
        let path = root.join(relative);
        if service.relative_document_path(&path).is_err() || !path.is_file() {
            self.show_global_error_in(
                crate::ui::notifications::Category::Document,
                mochi_i18n::text("agenda_documents.missing"),
            );
            return;
        }
        self.agenda_commit_panel();
        if self.open_file_from_ui(&path) {
            if self.agenda_read_popup_active() {
                self.sched.view.panel = None;
            }
            self.state.view = WorkspaceView::Editor;
            self.focus = Focus::Main;
            self.sync_state();
            self.invalidate_main();
        }
    }

    /// Generates a file and immediately links it, so canceling the picker cannot leave
    /// an orphan generated document. Additional selections can still be added afterward.
    pub(super) fn agenda_generate_document(&mut self) {
        let Some((root, id)) = self.overlays.object_picker.as_ref().and_then(|dialog| {
            if let object_picker_host::Purpose::AgendaDocuments(id) = &dialog.purpose {
                self.shell
                    .workspace()
                    .filter(|ws| ws.root == dialog.workspace)
                    .map(|ws| (ws.root.clone(), id.clone()))
            } else {
                None
            }
        }) else {
            return;
        };
        let result = (|| -> anyhow::Result<(PathBuf, String)> {
            let data = AgendaStore::new(&root).load()?;
            let kind = Kind::of_id(&id).ok_or_else(|| {
                anyhow::anyhow!(mochi_i18n::text("agenda_documents.error.invalid_kind"))
            })?;
            let title = data.title_of(&id).ok_or_else(|| {
                anyhow::anyhow!(mochi_i18n::text("agenda_documents.error.missing_item"))
            })?;
            let service = AgendaDocumentService::new(&root);
            let markdown = format!("# {title}\n\n");
            let path = service.create_document(
                documents::folder_for_kind(kind),
                &title,
                mochi_core::agenda::time::today(),
                &markdown,
            )?;
            service.attach_items(
                &data,
                &path,
                std::slice::from_ref(&id),
                AncestorOptions::default(),
            )?;
            Ok((path, title))
        })();
        match result {
            Ok((path, title)) => {
                self.shell.refresh_tree();
                let url = objects::build_document_reference(
                    &path,
                    ObjectKind::Document,
                    Some(&root),
                    Some(&title),
                );
                if let Some(dialog) = self.overlays.object_picker.as_mut() {
                    dialog.state.candidates.push(ObjectCandidate::new(
                        url.clone(),
                        title,
                        path.to_string_lossy().to_string(),
                        ObjectKind::Document,
                    ));
                    if !dialog.state.is_selected(&url) {
                        dialog.state.toggle_url(&url);
                    }
                    dialog.state.description =
                        mochi_i18n::text("agenda_documents.generated").into();
                }
                self.agenda_refresh_document_chips();
                self.agenda_refresh_document_backlinks();
                self.refresh_right_panel();
            }
            Err(error) => self.show_global_error_in(
                crate::ui::notifications::Category::Document,
                error.to_string(),
            ),
        }
    }

    /// Reverse links for the document currently shown in the editor. Includes broken
    /// agenda targets so the user can unlink them instead of silently losing records.
    pub(super) fn agenda_document_backlinks(&self) -> Vec<Chip> {
        self.panels.agenda_document_cache.chips.clone()
    }

    pub(super) fn agenda_refresh_document_backlinks(&mut self) {
        let Some((root, path)) = self
            .shell
            .workspace()
            .map(|ws| ws.root.clone())
            .zip(self.active_file_path())
        else {
            self.panels.agenda_document_cache = BacklinkCache::default();
            return;
        };
        let service = AgendaDocumentService::new(&root);
        let key = (root, path.clone(), service.stamp(), self.sched.stamp);
        if self.panels.agenda_document_cache.key.as_ref() == Some(&key) {
            return;
        }
        let Some(data) = self.sched.view.data.as_ref() else {
            self.panels.agenda_document_cache = BacklinkCache::default();
            return;
        };
        let mounts = match service.items_for_document(data, &path) {
            Ok(mounts) => mounts,
            Err(error) => {
                self.show_global_error_in(
                    crate::ui::notifications::Category::Document,
                    error.to_string(),
                );
                self.panels.agenda_document_cache = BacklinkCache::default();
                return;
            }
        };
        let chips = mounts
            .into_iter()
            .map(|mount| {
                let title = data.title_of(&mount.item_id);
                Chip {
                    key: mount.item_id,
                    missing: title.is_none(),
                    title: title.unwrap_or_else(|| {
                        mochi_i18n::text("agenda_documents.deleted_item").into()
                    }),
                    kind: mount.kind,
                    automatic: !mount.manual,
                }
            })
            .collect();
        self.panels.agenda_document_cache = BacklinkCache {
            key: Some(key),
            chips,
        };
    }

    pub(super) fn agenda_detach_document_backlink(&mut self, id: &str) {
        let Some(root) = self.shell.workspace().map(|ws| ws.root.clone()) else {
            return;
        };
        let Some(path) = self.active_file_path() else {
            return;
        };
        let result = (|| -> anyhow::Result<()> {
            let data = AgendaStore::new(&root).load()?;
            AgendaDocumentService::new(root).detach(&data, id, &path)
        })();
        self.agenda_document_result(result);
    }
}
