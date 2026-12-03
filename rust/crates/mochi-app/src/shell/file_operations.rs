//! 执行文件和文件夹的创建、复制、移动、重命名与删除。
use super::*;

impl Shell {
    /// 新建文件，初始内容为 `# 文件名\n\n`。成功后刷新树并返回路径。
    pub fn create_file(&mut self, parent: &Path, name: &str) -> Result<PathBuf> {
        let path = parent.join(name);
        if path.exists() {
            anyhow::bail!(mochi_i18n::text("runtime.files.same_name"));
        }
        let stem = name.rsplit_once('.').map(|(s, _)| s).unwrap_or(name);
        let content = if path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("mcb"))
        {
            mochi_core::base::serialize_base_document(&mochi_core::base::create_base_document())?
        } else if path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("mm"))
        {
            mochi_core::mindmap::template(stem)
        } else {
            format!("# {stem}\n\n")
        };
        self.create_file_with_content(parent, name, &content)
    }

    pub fn create_base_file(
        &mut self,
        parent: &Path,
        name: &str,
        template: mochi_core::base_templates::BaseTemplateKind,
    ) -> Result<PathBuf> {
        if !name.to_ascii_lowercase().ends_with(".mcb") {
            anyhow::bail!(mochi_i18n::text("runtime.files.base_extension"));
        }
        let content = mochi_core::base::serialize_base_document(
            &mochi_core::base_templates::create_base_template(template),
        )?;
        self.create_file_with_content(parent, name, &content)
    }

    fn create_file_with_content(
        &mut self,
        parent: &Path,
        name: &str,
        content: &str,
    ) -> Result<PathBuf> {
        let path = parent.join(name);
        if path.exists() {
            anyhow::bail!(mochi_i18n::text("runtime.files.same_name"));
        }
        FileService::new().write_file_safe(&path, content)?;
        self.tree_view.dirty |= self.expanded.insert(parent.to_path_buf());
        self.place_new_document(&path);
        self.refresh_tree();
        Ok(path)
    }

    /// 新建 Mochi 画布。`.mcanvas` 是 Mochi 专属 JSON 格式，卡片只保存
    /// 对原有对象的引用与位置，绝不复制文档内容。
    pub fn create_canvas(&mut self, parent: &Path, name: &str) -> Result<PathBuf> {
        let path = parent.join(name);
        if path.exists() {
            anyhow::bail!(mochi_i18n::text("runtime.files.same_name"));
        }
        if !path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case(mochi_core::canvas::EXTENSION))
        {
            anyhow::bail!(mochi_i18n::message(
                "runtime.files.canvas_extension",
                &[("arg1", (mochi_core::canvas::EXTENSION).to_string())]
            ));
        }
        let content = mochi_core::canvas::serialize(&mochi_core::canvas::CanvasDocument::empty())?;
        FileService::new().write_file_safe(&path, &content)?;
        self.tree_view.dirty |= self.expanded.insert(parent.to_path_buf());
        self.place_new_document(&path);
        self.refresh_tree();
        Ok(path)
    }

    /// 新建 FreeMind `.mm` 思维导图。
    pub fn create_mindmap(&mut self, parent: &Path, name: &str) -> Result<PathBuf> {
        let path = parent.join(name);
        if path.exists() {
            anyhow::bail!(mochi_i18n::text("runtime.files.same_name"));
        }
        if !path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("mm"))
        {
            anyhow::bail!(mochi_i18n::text("runtime.files.mindmap_extension"));
        }
        let title = path.file_stem().unwrap_or_default().to_string_lossy();
        self.create_file_with_content(parent, name, &mochi_core::mindmap::template(&title))
    }

    pub fn create_folder(&mut self, parent: &Path, name: &str) -> Result<PathBuf> {
        let path = parent.join(name);
        if path.exists() {
            anyhow::bail!(mochi_i18n::text("runtime.files.folder_exists"));
        }
        std::fs::create_dir_all(&path)?;
        self.tree_view.dirty |= self.expanded.insert(parent.to_path_buf());
        self.refresh_tree();
        Ok(path)
    }

    /// 复制单个文档为同目录副本。副本只包含文档本身；子文档伴生夹和其他
    /// 路径关联数据不应与原文档共用。首个名称为“源名称 1.ext”，冲突时递增。
    pub fn duplicate_file(&mut self, source: &Path) -> Result<PathBuf> {
        if !source.is_file() {
            anyhow::bail!(mochi_i18n::text("runtime.files.copy_files_only"));
        }
        let parent = source
            .parent()
            .context(mochi_i18n::text("runtime.files.copy_parent"))?;
        let name = source
            .file_name()
            .context(mochi_i18n::text("runtime.files.source_name"))?
            .to_string_lossy();
        let (stem, extension) = name
            .rfind('.')
            .filter(|dot| *dot > 0)
            .map(|dot| (&name[..dot], &name[dot..]))
            .unwrap_or((&name, ""));
        let target = (1..=1000)
            .map(|number| parent.join(format!("{stem} {number}{extension}")))
            .find(|candidate| !candidate.exists())
            .context(mochi_i18n::text("runtime.files.unique_name"))?;
        std::fs::copy(source, &target).with_context(|| {
            mochi_i18n::message(
                "runtime.files.copy_failed",
                &[("arg1", (source.display()).to_string())],
            )
        })?;
        if let Some(workspace) = &self.workspace {
            let _ = workspace.index.index_single_file(&target);
        }
        self.refresh_tree();
        Ok(target)
    }

    pub fn move_path(&mut self, from: &Path, to: &Path) -> Result<PathBuf> {
        if self.is_mapped_folder_root(from) {
            anyhow::bail!(mochi_i18n::text("runtime.shell.virtual_folder_move"));
        }
        let to = to.to_path_buf();
        if to == from {
            return Ok(to);
        }
        if to.exists() && !mochi_core::rename::is_case_only_rename(from, &to) {
            anyhow::bail!(mochi_i18n::text("runtime.files.same_name"));
        }
        // 在文件监听清掉旧目标记录之前取得反链与出链；正文改写放在重命名成功之后。
        let links = self
            .workspace
            .as_ref()
            .and_then(|ws| {
                if !from.is_dir() {
                    let _ = ws.index.index_single_file(from);
                }
                ws.index.get_links_for_rename(from).ok()
            })
            .unwrap_or_default();
        let live_moving_source = self
            .tabs
            .iter()
            .find(|t| t.path().is_some_and(|open| same_native_path(open, from)))
            .and_then(|t| t.buffer())
            .map(|b| b.text().to_owned());
        let rewritten_live_source = mochi_core::rename::with_companions_and_source(
            from,
            &to,
            live_moving_source.as_deref(),
        )?;
        if to.is_dir() {
            if let Some(ws) = &self.workspace {
                let library = to
                    .parent()
                    .and_then(|parent| self.library_root_for_path(parent));
                if let Err(error) = mochi_core::mapped_folders::Service::new(&ws.root).move_mounts(
                    from,
                    &to,
                    library.as_deref(),
                ) {
                    mochi_core::rename::with_companions(&to, from)
                        .context(mochi_i18n::text("runtime.files.mount_rollback_failed"))?;
                    return Err(error).context(mochi_i18n::text("runtime.files.mount_rolled_back"));
                }
            }
        }
        let mut agenda_document_warning = None;
        let warning = self
            .workspace
            .as_ref()
            .and_then(|ws| {
                mochi_core::sub_documents::update_path(
                    &ws.root,
                    &from.to_string_lossy(),
                    &to.to_string_lossy(),
                )
                .err()
            })
            .map(|e| mochi_i18n::message("runtime.files.renamed_index", &[("e", (e).to_string())]));
        if let Some(ws) = &self.workspace {
            if let Err(error) = mochi_core::agenda::documents::AgendaDocumentService::new(&ws.root)
                .remap_path(from, &to)
            {
                agenda_document_warning = Some(mochi_i18n::message(
                    "agenda_documents.path_sync_failed",
                    &[("error", error.to_string())],
                ));
            }
            if let Err(error) =
                mochi_core::document_unread::Store::new(&ws.root).relocate(from, &to)
            {
                self.status = mochi_i18n::message(
                    "runtime.files.moved_unread",
                    &[("error", (error).to_string())],
                );
            }
        }
        let old_side = PathBuf::from(mochi_core::sub_documents::sidecar_path(
            &from.to_string_lossy(),
        ));
        let new_side = PathBuf::from(mochi_core::sub_documents::sidecar_path(
            &to.to_string_lossy(),
        ));
        if let Some(ws) = &self.workspace {
            if let Err(error) = mochi_core::agenda::documents::AgendaDocumentService::new(&ws.root)
                .remap_path(&old_side, &new_side)
            {
                agenda_document_warning = Some(mochi_i18n::message(
                    "agenda_documents.path_sync_failed",
                    &[("error", error.to_string())],
                ));
            }
        }
        if let Some(service) = self.recovery() {
            if let Err(error) = service
                .remap_path(from, &to)
                .and_then(|()| service.remap_path(&old_side, &new_side))
            {
                self.status = mochi_i18n::message(
                    "runtime.files.moved_history",
                    &[("error", (error).to_string())],
                );
                if let Some(ws) = &mut self.workspace {
                    ws.recovery_error = self.status.clone();
                }
            }
        }
        for tab in &mut self.tabs {
            tab.history.remap(from, &to, &old_side, &new_side);
            let Some(path) = tab.path() else { continue };
            let changed = remap_moved_path(path, from, &to, &old_side, &new_side);
            if let Some(next) = changed {
                tab.title = next
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                match &mut tab.kind {
                    TabKind::File { path, buffer, .. } => {
                        if same_native_path(path, from) {
                            if let Some(updated_live) = rewritten_live_source.as_deref() {
                                let was_dirty = buffer.dirty();
                                let prev_len = buffer.text().len();
                                buffer.replace_range(0..prev_len, updated_live);
                                if !was_dirty {
                                    buffer.mark_saved();
                                }
                            }
                        }
                        *path = next;
                    }
                    TabKind::Viewer { path, content } => {
                        if !matches!(
                            content,
                            crate::ui::viewer::Content::Base(_)
                                | crate::ui::viewer::Content::MindMap(_)
                        ) {
                            *content =
                                crate::ui::viewer::load(&next, &crate::ui::viewer::detect(&next));
                        }
                        *path = next;
                    }
                    _ => {}
                }
            }
        }
        remap_expanded_paths(&mut self.expanded, from, &to);
        remap_expanded_paths(&mut self.favorites_expanded, from, &to);
        self.remap_tree_view(from, &to);
        let mut link_warning = None;
        if let Some(ws) = &self.workspace {
            let index = ws.index.clone();
            let root = ws.root.canonicalize().unwrap_or_else(|_| ws.root.clone());
            let link_root = index.workspace_path().to_path_buf();
            let _ = index.apply_file_events(&[mochi_core::watcher::WatchEvent::renamed(
                from.to_path_buf(),
                to.clone(),
                to.is_dir(),
            )]);
            let mut sources = std::collections::BTreeMap::<
                PathBuf,
                Vec<mochi_core::metadata_index::NoteLink>,
            >::new();
            for link in links {
                let path = remap_moved_path(&link.source_path, from, &to, &old_side, &new_side)
                    .unwrap_or_else(|| link.source_path.clone());
                sources.entry(path).or_default().push(link);
            }
            // 遍历所有已打开的文本缓冲区，这样索引更新后才插入的链接
            // 也能被改写。核心改写逻辑会检查
            // Mochi URL 对应的确切移动路径；已索引的链接则继续
            // 沿用普通维基链接的现有保护逻辑。
            for tab in &self.tabs {
                if tab.buffer().is_some() {
                    if let Some(path) = tab.path() {
                        sources.entry(path.to_path_buf()).or_default();
                    }
                }
            }
            for (path, links) in sources {
                if !path
                    .canonicalize()
                    .is_ok_and(|p| mochi_core::paths::path_is_within(&root, &p))
                {
                    continue;
                }
                if let Some(i) = self.tabs.iter().position(|t| {
                    t.path()
                        .is_some_and(|open| same_native_path(open, path.as_path()))
                        && t.buffer().is_some()
                }) {
                    let tab = &mut self.tabs[i];
                    let TabKind::File { buffer, .. } = &mut tab.kind else {
                        continue;
                    };
                    let dirty = buffer.dirty();
                    let source = buffer.text().to_owned();
                    let edits = mochi_core::rename_links::edits_for_move(
                        &path, &source, &links, from, &to, &link_root,
                    );
                    if edits.is_empty() {
                        continue;
                    }
                    let (a, b) = buffer.selection();
                    let cursor = buffer.cursor();
                    let anchor = if cursor == a { b } else { a };
                    let updated = mochi_core::rename_links::apply(&source, &edits);
                    buffer.replace_range(0..source.len(), &updated);
                    buffer.set_cursor(mochi_core::rename_links::map_offset(anchor, &edits), false);
                    buffer.set_cursor(mochi_core::rename_links::map_offset(cursor, &edits), true);
                    if !dirty && !self.save_tab_content(i, false, false) {
                        link_warning = Some(
                            mochi_i18n::text("runtime.files.renamed_unsaved_links").to_owned(),
                        );
                    }
                    continue;
                }
                let updated = (|| -> Result<()> {
                    let source = std::fs::read_to_string(&path)?;
                    let edits = mochi_core::rename_links::edits_for_move(
                        &path, &source, &links, from, &to, &link_root,
                    );
                    if edits.is_empty() {
                        return Ok(());
                    }
                    let updated = mochi_core::rename_links::apply(&source, &edits);
                    if std::fs::read_to_string(&path)? != source {
                        anyhow::bail!(mochi_i18n::text("runtime.files.reference_changed"))
                    };
                    FileService::new().write_file_safe(&path, &updated)?;
                    index.index_single_file(&path)?;
                    Ok(())
                })();
                if let Err(error) = updated {
                    link_warning = Some(mochi_i18n::message(
                        "runtime.files.renamed_links_failed",
                        &[("error", (error).to_string())],
                    ));
                }
            }
        }
        let base_warning = self.update_base_references_for_rename(from, &to);
        let favorites_warning = self.remap_favorites(from, &to);
        self.refresh_tree();
        let warnings = [
            warning,
            agenda_document_warning,
            link_warning,
            base_warning,
            favorites_warning,
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
        if !warnings.is_empty() {
            self.status = warnings.join("；");
        }
        self.remap_recent_files(from, &to);
        self.remap_recent_files(&old_side, &new_side);
        self.path_remaps.push((from.to_path_buf(), to.clone()));
        Ok(to)
    }

    /// 永久删除文件或目录，并同步关闭相关标签页，避免后续保存操作重新写回已删文件。
    pub fn delete(&mut self, path: &Path) -> Result<()> {
        if path.is_dir() {
            std::fs::remove_dir_all(path)?;
        } else {
            std::fs::remove_file(path)?;
        }
        self.remove_recent_files_under(path);
        if let Some(ws) = &self.workspace {
            mochi_core::document_unread::Store::new(&ws.root).remove_tree(path)?;
        }
        self.close_tabs_under(path);
        remove_expanded_under(&mut self.expanded, path);
        remove_expanded_under(&mut self.favorites_expanded, path);
        self.remove_tree_view_under(path);
        self.refresh_tree();
        self.remove_favorites_under(path);
        Ok(())
    }

    /// 已经在外部（回收站）删除后的收尾。
    pub fn after_external_delete(&mut self, path: &Path) {
        self.remove_recent_files_under(path);
        if let Some(ws) = &self.workspace {
            let _ = mochi_core::document_unread::Store::new(&ws.root).remove_tree(path);
        }
        self.close_tabs_under(path);
        remove_expanded_under(&mut self.expanded, path);
        remove_expanded_under(&mut self.favorites_expanded, path);
        self.remove_tree_view_under(path);
        self.refresh_tree();
        self.remove_favorites_under(path);
    }

    pub(super) fn close_tabs_under(&mut self, path: &Path) {
        self.remove_recent_files_under(path);
        let mut i = 0;
        while i < self.tabs.len() {
            let gone = self.tabs[i]
                .path()
                .is_some_and(|open| native_path_is_same_or_under(open, path));
            if gone {
                self.discard_tab(i);
            } else {
                i += 1;
            }
        }
    }
}

/// 升级格式前，先检查伴随文件的目标位置，避免覆盖已有文件。
/// `mochi_core::rename::with_companions` 移动文件时也会执行相同检查；
/// 这里先检查，可以避免升级失败后源码已经被改写，
/// 而缓冲区仍保留旧的已保存快照。
pub(super) fn companion_target_conflict(from: &Path, to: &Path) -> Option<PathBuf> {
    if to.exists() && !mochi_core::rename::is_case_only_rename(from, to) {
        return Some(to.to_path_buf());
    }
    if !from.is_file() {
        return None;
    }

    let old = from.to_string_lossy();
    let new = to.to_string_lossy();
    let pairs = [
        (
            PathBuf::from(format!("{old}.blocks-backup")),
            PathBuf::from(format!("{new}.blocks-backup")),
        ),
        (
            PathBuf::from(format!("{old}.blocks-restore-backup")),
            PathBuf::from(format!("{new}.blocks-restore-backup")),
        ),
        (
            PathBuf::from(mochi_core::sidecars::comment_sidecar_path(&old)),
            PathBuf::from(mochi_core::sidecars::comment_sidecar_path(&new)),
        ),
        (
            PathBuf::from(mochi_core::sidecars::comment_assets_dir(&old)),
            PathBuf::from(mochi_core::sidecars::comment_assets_dir(&new)),
        ),
        (
            PathBuf::from(mochi_core::sidecars::annotation_sidecar_path(&old)),
            PathBuf::from(mochi_core::sidecars::annotation_sidecar_path(&new)),
        ),
        (
            PathBuf::from(mochi_core::sidecars::outline_color_sidecar_path(&old)),
            PathBuf::from(mochi_core::sidecars::outline_color_sidecar_path(&new)),
        ),
        (
            PathBuf::from(mochi_core::sub_documents::sidecar_path(&old)),
            PathBuf::from(mochi_core::sub_documents::sidecar_path(&new)),
        ),
    ];
    pairs
        .into_iter()
        .find(|(source, target)| {
            source.exists()
                && source != target
                && target.exists()
                && !mochi_core::rename::is_case_only_rename(source, target)
        })
        .map(|(_, target)| target)
}

fn remap_moved_path(
    candidate: &Path,
    from: &Path,
    to: &Path,
    old_side: &Path,
    new_side: &Path,
) -> Option<PathBuf> {
    let cand_norm = mochi_core::paths::normalize_native_path(candidate);
    let from_norm = mochi_core::paths::normalize_native_path(from);
    if mochi_core::paths::paths_equal(&cand_norm, &from_norm) {
        return Some(to.to_path_buf());
    }
    if mochi_core::paths::path_is_within(&from_norm, &cand_norm) {
        let mut rest = PathBuf::new();
        for comp in cand_norm.components().skip(from_norm.components().count()) {
            rest.push(comp.as_os_str());
        }
        return Some(to.join(rest));
    }
    let old_side_norm = mochi_core::paths::normalize_native_path(old_side);
    if mochi_core::paths::path_is_within(&old_side_norm, &cand_norm) {
        let mut rest = PathBuf::new();
        for comp in cand_norm
            .components()
            .skip(old_side_norm.components().count())
        {
            rest.push(comp.as_os_str());
        }
        return Some(new_side.join(rest));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempMoveWs {
        path: PathBuf,
        _directory: tempfile::TempDir,
    }
    impl TempMoveWs {
        fn new(tag: &str) -> Self {
            let p_dir = tempfile::Builder::new()
                .prefix(&format!("mochi-file-ops-{tag}-"))
                .tempdir()
                .unwrap();
            let p = p_dir.path().to_path_buf();
            Self {
                path: p,
                _directory: p_dir,
            }
        }
        fn write(&self, rel: &str, content: &str) -> PathBuf {
            let p = self.path.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, content).unwrap();
            p
        }
    }
    #[test]
    fn move_path_updates_cross_folder_file_and_folder_rename_links_in_open_and_disk_notes() {
        let ws = TempMoveWs::new("cross-folder-and-dir-rename");
        ws.write(".mochi/libraries.json", "[]");

        let open_index = ws.write(
            "知识库/总览.md",
            concat!(
                "[普通](./sub/旧%20笔记.md#概览)\n",
                "[尖括号](<./sub/旧 笔记.md#概览>)\n",
                "[[sub/旧 笔记#概览|别名]]\n",
                "[专题](<./旧目录/子笔记 A.md#节>)\n",
                "![架构](./旧目录/架构图.png)\n",
            ),
        );
        let unopened_peer = ws.write(
            "知识库/参考.md",
            "[[旧 笔记]] 与 [[旧目录/子笔记 A|专题子笔记]]\n",
        );
        let _sibling = ws.write("知识库/sub/兄弟.md", "# 兄弟\n");
        let moving_note = ws.write("知识库/sub/旧 笔记.md", "[看兄弟](./兄弟.md)\n");
        let _folder_child = ws.write("知识库/旧目录/子笔记 A.md", "[回总览](../总览.md)\n");
        ws.write("知识库/旧目录/架构图.png", "png");

        let mut shell = Shell::new();
        shell.open_workspace(&ws.path, || {}).unwrap();
        ws.path.canonicalize().unwrap();
        shell.workspace().unwrap().index.run_full_index().unwrap();
        assert!(shell.open_file(&open_index));

        // 1. 跨文件夹移动并重命名单篇笔记
        let moved_note_dest = ws.path.join("知识库/archive/新 笔记.md");
        shell.move_path(&moving_note, &moved_note_dest).unwrap();

        // 2. 重命名并跨层级移动整个文件夹
        let old_dir = ws.path.join("知识库/旧目录");
        let new_dir = ws.path.join("知识库/归档/新目录");
        shell.move_path(&old_dir, &new_dir).unwrap();

        let expected_index = concat!(
            "[普通](./archive/新%20笔记.md#概览)\n",
            "[尖括号](<./archive/新 笔记.md#概览>)\n",
            "[[archive/新 笔记#概览|别名]]\n",
            "[专题](<./归档/新目录/子笔记 A.md#节>)\n",
            "![架构](./归档/新目录/架构图.png)\n",
        );
        let active_text = shell.active().unwrap().buffer().unwrap().text().to_owned();
        assert_eq!(active_text, expected_index);
        assert_eq!(
            std::fs::read_to_string(&open_index).unwrap(),
            expected_index
        );

        assert_eq!(
            std::fs::read_to_string(&unopened_peer).unwrap(),
            "[[新 笔记]] 与 [[归档/新目录/子笔记 A|专题子笔记]]\n"
        );
        assert_eq!(
            std::fs::read_to_string(&moved_note_dest).unwrap(),
            "[看兄弟](../sub/兄弟.md)\n"
        );
        assert_eq!(
            std::fs::read_to_string(new_dir.join("子笔记 A.md")).unwrap(),
            "[回总览](../../总览.md)\n"
        );
    }
}
