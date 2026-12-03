//! 桌面效率小组件复用桌面卡片后台快照管线。
use super::*;
use crate::platform::desktop_search;
use model::{Action, Page, PageSnapshot, Row, RowMeta};

fn row(
    id: &str,
    title: impl Into<String>,
    detail: impl Into<String>,
    action: Option<Action>,
    icon: &str,
) -> Row {
    Row {
        id: id.into(),
        title: title.into(),
        detail: detail.into(),
        action,
        meta: RowMeta {
            icon: icon.into(),
            always_detail: true,
            ..Default::default()
        },
        ..Default::default()
    }
}
pub(super) fn snapshot(root: &Path, config: &DesktopConfig) -> anyhow::Result<model::Snapshot> {
    let automatic = {
        match super::folder_actions::FILE_OPERATIONS.lock() {
            Ok(_guard) => model::folder_auto::refresh(config),
            Err(_) => vec![mochi_i18n::text("app.desktop.utilities.folder_queue_error").into()],
        }
    };
    let mut snapshot = model::build_snapshot(root, config)?;
    for card in config.cards.iter().filter(|c| c.enabled) {
        if let Some(page) = card
            .active_page()
            .filter(|p| p.module == Module::Folder && p.folder.auto_organize)
        {
            if let Some(data) = snapshot.pages.get_mut(&model::page_key(&card.id, &page.id)) {
                data.subtitle = format!(
                    "{}{}",
                    mochi_i18n::message(
                        "app.desktop.utilities.auto_organize_enabled",
                        &[("detail", data.subtitle.clone())],
                    ),
                    if automatic.is_empty() {
                        String::new()
                    } else {
                        format!(" · {}", automatic.join("；"))
                    }
                );
            }
        }
    }
    for card in config.cards.iter().filter(|c| c.enabled) {
        let Some(page) = card.active_page().filter(|p| p.module == Module::Search) else {
            continue;
        };
        let mut data = PageSnapshot::empty(page);
        let result = search(root, page);
        match result {
            Ok(value) => data = value,
            Err(e) => {
                data.empty_message = mochi_i18n::message(
                    "app.desktop.utilities.unavailable",
                    &[("error", format!("{e:#}"))],
                );
                data.subtitle = mochi_i18n::message(
                    "app.desktop.utilities.unavailable",
                    &[("error", format!("{e:#}"))],
                );
                if data.rows.is_empty() {
                    data.rows
                        .push(row("status", &data.empty_message, "", None, "file"));
                }
            }
        }
        snapshot
            .pages
            .insert(model::page_key(&card.id, &page.id), data);
    }
    Ok(snapshot)
}

fn search(root: &Path, page: &Page) -> anyhow::Result<PageSnapshot> {
    search_with_query(root, page, &page.utility.query)
}

pub(super) fn search_with_query(
    root: &Path,
    page: &Page,
    raw_query: &str,
) -> anyhow::Result<PageSnapshot> {
    let mut data = PageSnapshot::empty(page);
    let query = raw_query.trim();
    if query.is_empty() {
        data.empty_message =
            mochi_i18n::text("ui.desktop_cards.console.search_empty_prompt").into();
        return Ok(data);
    }
    let mut issues = Vec::new();
    let index = Arc::new(mochi_core::metadata_index::MetadataIndexService::new(root));
    match index.open() {
        Ok(_) => {
            let result = mochi_core::search::SearchService::new(root, index).search(
                query,
                &mochi_core::search::SearchOptions {
                    max_results: 100,
                    max_per_file: 1,
                    ..Default::default()
                },
            );
            if let Some(e) = result.error {
                issues.push(mochi_i18n::message(
                    "app.desktop.utilities.search_source_error",
                    &[
                        (
                            "source",
                            mochi_i18n::text("app.desktop.utilities.mochi_content").to_owned(),
                        ),
                        ("error", e.to_string()),
                    ],
                ));
            }
            for item in result.groups.into_iter().take(100) {
                let mut entry = row(
                    &format!("workspace:{}", item.rel_path),
                    item.title,
                    item.matches
                        .first()
                        .map(|m| m.content.clone())
                        .unwrap_or_default(),
                    Some(Action::OpenFile(item.rel_path)),
                    "file",
                );
                entry.meta.group = mochi_i18n::text("app.desktop.utilities.mochi_content").into();
                entry.meta.path = item.path;
                data.rows.push(entry);
            }
        }
        Err(e) => issues.push(mochi_i18n::message(
            "app.desktop.utilities.search_index_error",
            &[("error", e.to_string())],
        )),
    }
    match desktop_search::search(query, 100) {
        Ok(found) => {
            for item in found {
                let path = item.path.to_string_lossy().into_owned();
                if data
                    .rows
                    .iter()
                    .any(|r| r.meta.path.eq_ignore_ascii_case(&path))
                {
                    continue;
                }
                let mut entry = row(
                    &format!("file:{path}"),
                    item.name,
                    path.clone(),
                    Some(Action::DesktopUtility(format!("open:{path}"))),
                    if item.directory { "folder" } else { "file" },
                );
                entry.meta.group = mochi_i18n::text("app.desktop.utilities.computer_files").into();
                entry.meta.path = path;
                entry.meta.directory = item.directory;
                data.rows.push(entry);
            }
        }
        Err(e) => issues.push(mochi_i18n::message(
            "app.desktop.utilities.search_source_error",
            &[
                ("source", "Everything".to_owned()),
                ("error", e.to_string()),
            ],
        )),
    }
    data.subtitle = mochi_i18n::message(
        "app.desktop.utilities.search_result_count",
        &[
            ("count", data.rows.len().to_string()),
            ("query", query.to_owned()),
        ],
    );
    for (i, issue) in issues.into_iter().enumerate() {
        data.rows
            .push(row(&format!("search-status:{i}"), issue, "", None, "file"));
    }
    if data.rows.is_empty() {
        data.empty_message = mochi_i18n::text("app.desktop.utilities.no_search_results").into();
    }
    Ok(data)
}

impl App {
    pub(super) fn desktop_utility_action(&mut self, page: &Page, action: &str) {
        if let Some(path) = action
            .strip_prefix("open:")
            .filter(|_| page.module == Module::Search)
        {
            self.desktop_open_target(path);
        }
    }

    pub(super) fn desktop_live_search(&mut self, card_id: &str, page_id: &str, query: String) {
        let query: String = query
            .chars()
            .filter(|c| !c.is_control())
            .take(512)
            .collect();
        let mut target_page = None;
        if let Some(card) = self
            .desktop
            .config
            .cards
            .iter_mut()
            .find(|c| c.id == card_id)
        {
            if let Some(page) = card.pages.iter_mut().find(|p| p.id == page_id) {
                if page.module == Module::Search {
                    page.utility.query = query.clone();
                    target_page = Some(page.clone());
                }
            }
        }
        if let Some(panel) = self.desktop.panel.as_mut() {
            if let Some(card) = panel.config.cards.iter_mut().find(|c| c.id == card_id) {
                if let Some(page) = card.pages.iter_mut().find(|p| p.id == page_id) {
                    if page.module == Module::Search {
                        page.utility.query = query.clone();
                    }
                }
            }
        }
        let Some(page) = target_page else {
            return;
        };
        self.desktop.revision = self.desktop.revision.wrapping_add(1);
        self.desktop.unsaved = true;
        self.desktop.save_at = Some(Instant::now() + Duration::from_millis(900));
        self.desktop.search_seq = self.desktop.search_seq.wrapping_add(1);
        let seq = self.desktop.search_seq;

        if query.trim().is_empty() {
            let mut empty = PageSnapshot::empty(&page);
            empty.empty_message =
                mochi_i18n::text("ui.desktop_cards.console.search_empty_prompt").into();
            self.desktop
                .snapshot
                .pages
                .insert(model::page_key(card_id, page_id), empty);
            self.desktop_sync_windows();
            self.desktop_timer_state();
            return;
        }

        let Some(root) = self.desktop.root.clone() else {
            return;
        };
        let (tx, rx) = std::sync::mpsc::channel();
        self.desktop.search_job = Some(rx);
        let epoch = self.desktop.epoch;
        let card_id = card_id.to_owned();
        let page_id = page_id.to_owned();
        let hwnd_raw = self.hwnd_raw;
        let _ = mochi_core::foundation::work_pool::interactive().spawn(move || {
            let snap = search_with_query(&root, &page, &query).unwrap_or_else(|e| {
                let mut d = PageSnapshot::empty(&page);
                d.empty_message = format!("{e:#}");
                d
            });
            let _ = tx.send((epoch, seq, card_id, page_id, snap));
            if hwnd_raw != 0 {
                // SAFETY: PostMessageW 对目标 HWND 线程安全，仅投递无裸指针的标量通知消息。
                unsafe {
                    let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                        Some(HWND(hwnd_raw as *mut _)),
                        desktop_window::MESSAGE,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            }
        });
        self.desktop_timer_state();
    }

    pub(super) fn desktop_take_search_results(&mut self) -> bool {
        let Some(rx) = &self.desktop.search_job else {
            return false;
        };
        let mut latest = None;
        let mut disconnected = false;
        loop {
            match rx.try_recv() {
                Ok(msg) => latest = Some(msg),
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    disconnected = true;
                    break;
                }
            }
        }
        if disconnected {
            self.desktop.search_job = None;
        }
        let Some((epoch, seq, card_id, page_id, snap)) = latest else {
            return false;
        };
        if epoch != self.desktop.epoch || seq != self.desktop.search_seq {
            return false;
        }
        self.desktop
            .snapshot
            .pages
            .insert(model::page_key(&card_id, &page_id), snap);
        self.desktop_sync_windows();
        true
    }
}
