//! 桌面文件夹卡片的文件操作与确认对话框。
use super::*;
use crate::desktop_window::folder::Command;
use crate::platform::desktop_files::{self as shell_files, ClipboardEffect};
use mochi_core::desktop_cards::{
    folder::{self, FolderConfig, FolderSort, FolderStack},
    folder_operations as files,
};
use std::sync::Mutex;

/// Serialize host file jobs with the background auto-organizer pass.
pub(super) static FILE_OPERATIONS: Mutex<()> = Mutex::new(());

pub(super) struct Outcome {
    message: String,
    folder: Option<FolderConfig>,
    organize: Option<files::OrganizePlan>,
    feedback: Option<status::NoticeKind>,
}
pub(super) struct FileJob {
    epoch: u64,
    card: String,
    page: String,
    config: FolderConfig,
    command: Command,
    rx: Receiver<std::result::Result<Outcome, String>>,
}
impl Outcome {
    fn message(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            folder: None,
            organize: None,
            feedback: None,
        }
    }
    fn folder(folder: FolderConfig) -> Self {
        Self {
            message: String::new(),
            folder: Some(folder),
            organize: None,
            feedback: None,
        }
    }
    fn with_feedback(mut self, kind: status::NoticeKind) -> Self {
        self.feedback = Some(kind);
        self
    }
}

impl App {
    pub(super) fn desktop_folder_command(
        &mut self,
        index: usize,
        page_id: &str,
        command: Command,
        mut paths: Vec<String>,
    ) {
        if self.overlays.dialog.is_some() {
            self.desktop_show_main();
            return;
        }
        let Some(page) = self.desktop.config.cards[index]
            .active_page()
            .filter(|p| p.id == page_id && p.module == Module::Folder)
            .cloned()
        else {
            return;
        };
        let card = self.desktop.config.cards[index].id.clone();
        if self.desktop.file_job.is_some() {
            self.desktop_error(
                mochi_i18n::text("app.desktop_cards.folder_action.operation_running_wait").into(),
            );
            return;
        }
        if command == Command::Refresh {
            self.desktop_refresh();
            return;
        }
        if command == Command::Organize {
            // Dismissing a plan preview must not implicitly approve that stale
            // plan on the next menu invocation.
            self.desktop.organize_plan = None;
        }
        if command == Command::Import && paths.is_empty() {
            paths = platform::pick_files(HWND(self.hwnd_raw as *mut _))
                .unwrap_or_default()
                .into_iter()
                .map(|p| p.to_string_lossy().into_owned())
                .collect();
            if paths.is_empty() {
                return;
            }
        }
        // Selection paths must come from this card's current snapshot, never another page.
        if command != Command::Import {
            let key = model::page_key(&card, page_id);
            paths.retain(|path| {
                self.desktop
                    .snapshot
                    .pages
                    .get(&key)
                    .is_some_and(|s| s.rows.iter().any(|r| r.meta.path == *path))
            });
        }
        match command {
            Command::NewFolder
            | Command::Rename
            | Command::Filter
            | Command::Stack
            | Command::Managed
            | Command::Merge
            | Command::AutoOrganize
            | Command::Recycle
            | Command::Import => {
                if matches!(command, Command::Rename) && paths.len() != 1 {
                    return;
                }
                if matches!(command, Command::Recycle) && paths.is_empty()
                    || matches!(command, Command::Stack) && paths.len() < 2
                {
                    return;
                }
                self.desktop_folder_dialog(&card, page_id, command, paths);
            }
            Command::Group | Command::Unstack | Command::MoveEarlier | Command::MoveLater => {
                let current = &mut self.desktop.config.cards[index]
                    .pages
                    .iter_mut()
                    .find(|p| p.id == page_id)
                    .unwrap()
                    .folder;
                let names: Vec<String> = paths
                    .iter()
                    .filter_map(|p| {
                        Path::new(p)
                            .file_name()
                            .map(|s| s.to_string_lossy().into_owned())
                    })
                    .collect();
                if command == Command::Group {
                    current.group_by_type = !current.group_by_type;
                } else if command == Command::Unstack {
                    for stack in &mut current.stacks {
                        stack.items.retain(|name| !names.contains(name));
                    }
                    current.stacks.retain(|s| s.items.len() > 1);
                } else {
                    let visible: Vec<String> = self
                        .desktop
                        .snapshot
                        .pages
                        .get(&model::page_key(&card, page_id))
                        .map(|s| {
                            s.rows
                                .iter()
                                .filter_map(|r| {
                                    Path::new(&r.meta.path)
                                        .file_name()
                                        .map(|n| n.to_string_lossy().into_owned())
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    current.manual_order = visible;
                    if command == Command::MoveEarlier {
                        for i in 1..current.manual_order.len() {
                            if names.contains(&current.manual_order[i])
                                && !names.contains(&current.manual_order[i - 1])
                            {
                                current.manual_order.swap(i, i - 1);
                            }
                        }
                    } else {
                        for i in (0..current.manual_order.len().saturating_sub(1)).rev() {
                            if names.contains(&current.manual_order[i])
                                && !names.contains(&current.manual_order[i + 1])
                            {
                                current.manual_order.swap(i, i + 1);
                            }
                        }
                    }
                    current.sort = FolderSort::Manual;
                }
                self.desktop_config_changed();
                self.desktop_refresh();
            }
            Command::Split => self.desktop_folder_split(index, page_id),
            _ => self.desktop_folder_work(
                card,
                page_id.into(),
                page.folder,
                command,
                paths,
                String::new(),
                false,
            ),
        }
    }

    fn desktop_folder_dialog(
        &mut self,
        card: &str,
        page: &str,
        command: Command,
        paths: Vec<String>,
    ) {
        let config = self
            .desktop
            .config
            .cards
            .iter()
            .find(|c| c.id == card)
            .and_then(|c| c.pages.iter().find(|p| p.id == page));
        let initial = match command {
            Command::Rename => paths
                .first()
                .and_then(|p| Path::new(p).file_name())
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default(),
            Command::Filter => config.map(|p| p.folder.filter.clone()).unwrap_or_default(),
            Command::Merge => self
                .desktop
                .config
                .cards
                .iter()
                .find(|c| c.id != card && c.pages.iter().all(|p| p.module == Module::Folder))
                .map(|c| c.title.clone())
                .unwrap_or_default(),
            Command::Managed => {
                mochi_i18n::text("app.desktop_cards.folder_action.managed_folder_name").into()
            }
            _ => String::new(),
        };
        let (title, description, field_label, button) = match command {
            Command::AutoOrganize => (
                "app.desktop_cards.folder_action.auto_organize.title",
                "app.desktop_cards.folder_action.auto_organize.description",
                "",
                if config.is_some_and(|p| p.folder.auto_organize) {
                    "app.desktop_cards.folder_action.auto_organize.disable"
                } else {
                    "app.desktop_cards.folder_action.auto_organize.enable"
                },
            ),
            Command::Rename => (
                "app.desktop_cards.folder_action.rename.title",
                "app.desktop_cards.folder_action.rename.description",
                "app.desktop_cards.folder_action.rename.placeholder",
                "app.desktop_cards.folder_action.rename.confirm",
            ),
            Command::NewFolder => (
                "app.desktop_cards.folder_action.new_folder.title",
                "app.desktop_cards.folder_action.new_folder.description",
                "app.desktop_cards.folder_action.folder_name_placeholder",
                "app.common.create",
            ),
            Command::Filter => (
                "app.desktop_cards.folder_action.filter.title",
                "app.desktop_cards.folder_action.filter.description",
                "app.desktop_cards.folder_action.filter.placeholder",
                "app.desktop_cards.folder_action.filter.apply",
            ),
            Command::Stack => (
                "app.desktop_cards.folder_action.stack.title",
                "app.desktop_cards.folder_action.stack.description",
                "app.desktop_cards.folder_action.stack.placeholder",
                "app.desktop_cards.folder_action.stack.create",
            ),
            Command::Managed => (
                "app.desktop_cards.folder_action.managed.title",
                "app.desktop_cards.folder_action.managed.description",
                "app.desktop_cards.folder_action.folder_name_placeholder",
                "app.common.create",
            ),
            Command::Merge => (
                "app.desktop_cards.folder_action.merge.title",
                "app.desktop_cards.folder_action.merge.description",
                "app.desktop_cards.folder_action.merge.placeholder",
                "app.desktop_cards.folder_action.merge.confirm",
            ),
            Command::Recycle => (
                "app.desktop_cards.folder_action.recycle.title",
                "app.desktop_cards.folder_action.recycle.description",
                "",
                "app.desktop_cards.folder_action.recycle.confirm",
            ),
            _ => (
                "app.desktop_cards.folder_action.import.title",
                "app.desktop_cards.folder_action.import.description",
                "",
                "app.desktop_cards.folder_action.import.copy_here",
            ),
        };
        let field = if field_label.is_empty() {
            None
        } else {
            let mut field = TextField::localized(field_label);
            field.set_text(&initial);
            Some(field)
        };
        let mut buttons = vec![DialogButton {
            label: mochi_i18n::text("app.common.cancel").into(),
            kind: ButtonKind::Ghost,
            action: DialogAction::Dismiss,
        }];
        if command == Command::Import {
            buttons.push(DialogButton {
                label: mochi_i18n::text("app.desktop_cards.folder_action.import.move_here").into(),
                kind: ButtonKind::Ghost,
                action: DialogAction::DesktopFiles {
                    card: card.into(),
                    page: page.into(),
                    command: command.clone(),
                    paths: paths.clone(),
                    move_files: true,
                },
            });
        }
        buttons.push(DialogButton {
            label: mochi_i18n::text(button).into(),
            kind: if command == Command::Recycle {
                ButtonKind::Danger
            } else {
                ButtonKind::Primary
            },
            action: DialogAction::DesktopFiles {
                card: card.into(),
                page: page.into(),
                command: command.clone(),
                paths: paths.clone(),
                move_files: false,
            },
        });
        self.desktop_show_main();
        self.overlays.dialog = Some(Dialog {
            title: mochi_i18n::text(title).into(),
            description: mochi_i18n::text(description).into(),
            field,
            fields: Vec::new(),
            active_field: 0,
            error: String::new(),
            note: (!paths.is_empty()).then(|| {
                mochi_i18n::message(
                    "app.desktop_cards.folder_action.selected_items",
                    &[
                        ("count", paths.len().to_string()),
                        (
                            "items",
                            paths
                                .iter()
                                .take(8)
                                .filter_map(|p| Path::new(p).file_name())
                                .map(|n| n.to_string_lossy())
                                .collect::<Vec<_>>()
                                .join("\n"),
                        ),
                    ],
                )
                .into()
            }),
            buttons,
            dismiss: DialogAction::Dismiss,
            hover: None,
        });
        self.focus = Focus::Dialog;
        self.invalidate_main();
    }

    pub(in crate::app) fn desktop_folder_confirm(
        &mut self,
        card: &str,
        page: &str,
        command: Command,
        paths: Vec<String>,
        move_files: bool,
    ) {
        let value = self
            .overlays
            .dialog
            .as_ref()
            .and_then(|d| d.field.as_ref())
            .map(|f| f.text().trim().to_string())
            .unwrap_or_default();
        let Some(index) = self.desktop.config.cards.iter().position(|c| c.id == card) else {
            self.close_dialog();
            return;
        };
        let Some(config) = self.desktop.config.cards[index]
            .pages
            .iter()
            .find(|p| p.id == page)
            .map(|p| p.folder.clone())
        else {
            self.close_dialog();
            return;
        };
        if matches!(
            command,
            Command::Rename
                | Command::NewFolder
                | Command::Stack
                | Command::Managed
                | Command::Merge
        ) && value.is_empty()
        {
            if let Some(d) = &mut self.overlays.dialog {
                d.error = mochi_i18n::text("app.desktop_cards.folder_action.name_required").into();
            }
            return;
        }
        if command == Command::Merge {
            let result = self.desktop_folder_merge(index, &value);
            if let Err(error) = result {
                if let Some(d) = &mut self.overlays.dialog {
                    d.error = error;
                }
                return;
            }
            self.close_dialog();
            self.desktop_config_changed();
            self.desktop_refresh();
            return;
        }
        if command == Command::AutoOrganize {
            if let Some(p) = self.desktop.config.cards[index]
                .pages
                .iter_mut()
                .find(|p| p.id == page)
            {
                p.folder.auto_organize = !p.folder.auto_organize;
            }
            self.close_dialog();
            self.desktop_config_changed();
            self.desktop_refresh();
            return;
        }
        if matches!(command, Command::Filter | Command::Stack) {
            let mut changed = config;
            if command == Command::Filter {
                changed.filter = value;
            } else {
                let names = paths
                    .iter()
                    .filter_map(|p| {
                        Path::new(p)
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                    })
                    .collect::<Vec<_>>();
                for stack in &mut changed.stacks {
                    stack.items.retain(|n| !names.contains(n));
                }
                changed
                    .stacks
                    .retain(|s| s.items.len() > 1 && s.name != value);
                changed.stacks.push(FolderStack {
                    name: value,
                    items: names,
                });
            }
            if let Err(e) = folder::validate(&changed) {
                if let Some(d) = &mut self.overlays.dialog {
                    d.error = e.to_string();
                }
                return;
            }
            self.desktop.config.cards[index]
                .pages
                .iter_mut()
                .find(|p| p.id == page)
                .unwrap()
                .folder = changed;
            self.close_dialog();
            self.desktop_config_changed();
            self.desktop_refresh();
            return;
        }
        self.close_dialog();
        self.desktop_folder_work(
            card.into(),
            page.into(),
            config,
            command,
            paths,
            value,
            move_files,
        );
    }

    fn desktop_folder_split(&mut self, index: usize, page: &str) {
        if self.desktop.config.cards.len() >= model::MAX_CARDS
            || self.desktop.config.cards[index].pages.len() < 2
        {
            return;
        }
        let source = &mut self.desktop.config.cards[index];
        let Some(at) = source.pages.iter().position(|p| p.id == page) else {
            return;
        };
        let page = source.pages.remove(at);
        source.active_page = source.pages[0].id.clone();
        let mut card = model::Card::new(&page.title, Module::Folder);
        card.appearance = source.appearance.clone();
        card.x = source.x + 32;
        card.y = source.y + 32;
        card.width = source.width;
        card.height = source.height;
        card.active_page = page.id.clone();
        card.pages = vec![page];
        self.desktop.config.cards.push(card);
        self.desktop_config_changed();
        self.desktop_refresh();
    }

    fn desktop_folder_merge(
        &mut self,
        target: usize,
        title: &str,
    ) -> std::result::Result<(), String> {
        let sources: Vec<_> = self
            .desktop
            .config
            .cards
            .iter()
            .enumerate()
            .filter(|(i, c)| {
                *i != target
                    && c.title == title
                    && c.pages.iter().all(|p| p.module == Module::Folder)
            })
            .map(|(i, _)| i)
            .collect();
        if sources.len() != 1 {
            return Err(
                mochi_i18n::text("app.desktop_cards.folder_action.merge.unique_title").into(),
            );
        }
        let source = sources[0];
        if self.desktop.config.cards[target].pages.len()
            + self.desktop.config.cards[source].pages.len()
            > model::MAX_PAGES_PER_CARD
        {
            return Err(
                mochi_i18n::text("app.desktop_cards.folder_action.merge.page_limit").into(),
            );
        }
        let pages = self.desktop.config.cards[source].pages.clone();
        self.desktop.config.cards[target].pages.extend(pages);
        self.desktop.config.cards.remove(source);
        Ok(())
    }

    fn desktop_folder_work(
        &mut self,
        card: String,
        page: String,
        config: FolderConfig,
        command: Command,
        paths: Vec<String>,
        value: String,
        move_files: bool,
    ) {
        if self.desktop.file_job.is_some() {
            self.desktop_error(
                mochi_i18n::text("app.desktop_cards.folder_action.operation_running").into(),
            );
            return;
        }
        let owner = self.hwnd_raw;
        let root = self.desktop.root.clone();
        let organize = self
            .desktop
            .organize_plan
            .take()
            .filter(|(c, p, f, _)| c == &card && p == &page && f == &config)
            .map(|(_, _, _, p)| p);
        let before = config.clone();
        let job_command = command.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        let spawn = std::thread::Builder::new()
            .name("desktop-file-operation".into())
            .spawn(move || {
                // SAFETY: 为当前线程幂等初始化 COM 套间，传入空保留指针符合 Win32 契约。
                let _com = mochi_platform::com::ComGuard::sta().ok();
                let result = match FILE_OPERATIONS.lock() {
                    Ok(_file_operation_guard) => run(
                        HWND(owner as *mut _),
                        root.as_deref(),
                        config,
                        command,
                        paths,
                        value,
                        move_files,
                        organize,
                    )
                    .map_err(|e| format!("{e:#}")),
                    Err(_) => Err(mochi_i18n::text(
                        "app.desktop_cards.folder_action.queue_unavailable",
                    )
                    .into()),
                };
                let _ = tx.send(result);
                if owner != 0 {
                    unsafe {
                        let _ = PostMessageW(
                            Some(HWND(owner as *mut _)),
                            desktop_window::MESSAGE,
                            WPARAM(0),
                            LPARAM(0),
                        );
                    }
                }
            });
        match spawn {
            Ok(_) => {
                self.desktop.file_job = Some(FileJob {
                    epoch: self.desktop.epoch,
                    card,
                    page,
                    config: before,
                    command: job_command,
                    rx,
                })
            }
            Err(e) => self.desktop_error(e.to_string()),
        }
        self.desktop_timer_state();
    }

    pub(super) fn desktop_take_file_result(&mut self) {
        let Some(job) = &self.desktop.file_job else {
            return;
        };
        let result = match job.rx.try_recv() {
            Ok(v) => v,
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(_) => {
                Err(mochi_i18n::text("app.desktop_cards.folder_action.worker_stopped").into())
            }
        };
        let FileJob {
            epoch,
            card,
            page,
            config,
            command,
            ..
        } = self.desktop.file_job.take().unwrap();
        if epoch != self.desktop.epoch {
            match result {
                Ok(_) if matches!(command, Command::Copy | Command::Cut | Command::CopyPath) => {}
                Ok(outcome) if outcome.organize.is_some() => {
                    self.show_global_notice(mochi_i18n::text(
                        "app.desktop_cards.folder_action.old_workspace.organize_preview_discarded",
                    ));
                }
                Ok(outcome) if outcome.folder.is_some() => {
                    self.show_global_notice(mochi_i18n::text(
                        "app.desktop_cards.folder_action.old_workspace.mapping_not_updated",
                    ));
                }
                Ok(outcome) if !outcome.message.is_empty() => self.show_global_feedback_in(
                    crate::ui::notifications::Category::System,
                    outcome.feedback.unwrap_or(status::NoticeKind::Activity),
                    mochi_i18n::message(
                        "app.desktop_cards.folder_action.old_workspace.result",
                        &[("result", outcome.message)],
                    ),
                ),
                Ok(_) => {}
                Err(error) => self.show_global_error_in(
                    crate::ui::notifications::Category::System,
                    mochi_i18n::message(
                        "app.desktop_cards.folder_action.old_workspace.failed",
                        &[("error", error)],
                    ),
                ),
            }
            self.desktop_refresh();
            self.invalidate_main();
            return;
        }
        match result {
            Ok(outcome) => {
                if let Some(folder) = outcome.folder {
                    if let Some(p) = self
                        .desktop
                        .config
                        .cards
                        .iter_mut()
                        .find(|c| c.id == card)
                        .and_then(|c| {
                            c.pages
                                .iter_mut()
                                .find(|p| p.id == page && p.folder == config)
                        })
                    {
                        p.folder = folder;
                        self.desktop_config_changed();
                    }
                }
                if let Some(plan) = outcome.organize {
                    self.desktop.organize_plan = Some((card.clone(), page.clone(), config, plan));
                    self.desktop_show_main();
                    self.overlays.dialog = Some(Dialog {
                        title: mochi_i18n::text("app.desktop_cards.folder_action.organize.title")
                            .into(),
                        description: mochi_i18n::text(
                            "app.desktop_cards.folder_action.organize.description",
                        )
                        .into(),
                        field: None,
                        fields: Vec::new(),
                        active_field: 0,
                        error: String::new(),
                        note: Some(outcome.message.into()),
                        buttons: vec![
                            DialogButton {
                                label: mochi_i18n::text("app.common.cancel").into(),
                                kind: ButtonKind::Ghost,
                                action: DialogAction::Dismiss,
                            },
                            DialogButton {
                                label: mochi_i18n::text(
                                    "app.desktop_cards.folder_action.organize.confirm",
                                )
                                .into(),
                                kind: ButtonKind::Primary,
                                action: DialogAction::DesktopFiles {
                                    card,
                                    page,
                                    command: Command::Organize,
                                    paths: vec![],
                                    move_files: false,
                                },
                            },
                        ],
                        dismiss: DialogAction::Dismiss,
                        hover: None,
                    });
                    self.focus = Focus::Dialog;
                } else if !outcome.message.is_empty() {
                    if let Some(kind) = outcome.feedback {
                        self.show_global_feedback_in(
                            crate::ui::notifications::Category::System,
                            kind,
                            outcome.message,
                        );
                    } else {
                        match command {
                            Command::Copy | Command::Cut | Command::CopyPath => {}
                            Command::NewFolder
                            | Command::Rename
                            | Command::Recycle
                            | Command::Organize => {
                                self.set_local_status(outcome.message);
                            }
                            _ => self.show_global_notice(outcome.message),
                        }
                    }
                }
                self.desktop_refresh();
            }
            Err(error) => self.desktop_error(error),
        }
        self.invalidate_main();
    }
}

fn run(
    owner: HWND,
    workspace: Option<&Path>,
    config: FolderConfig,
    command: Command,
    paths: Vec<String>,
    value: String,
    move_files: bool,
    organize: Option<files::OrganizePlan>,
) -> anyhow::Result<Outcome> {
    if command == Command::Root {
        return Ok(Outcome::folder(folder::root(&config)?));
    }
    if command == Command::Up {
        return Ok(Outcome::folder(folder::parent(&config)?));
    }
    if command == Command::Managed {
        let root = workspace
            .ok_or_else(|| {
                anyhow::anyhow!(mochi_i18n::text(
                    "app.desktop_cards.folder_action.open_workspace_first"
                ))
            })?
            .join(".mochi")
            .join("desktop-files");
        std::fs::create_dir_all(&root)?;
        let base = FolderConfig {
            path: root.to_string_lossy().into_owned(),
            ..Default::default()
        };
        let path = files::create_subdirectory(&base, &value)?;
        return Ok(Outcome::folder(FolderConfig {
            path: path.to_string_lossy().into_owned(),
            ..Default::default()
        }));
    }
    if command == Command::Import || command == Command::Paste {
        let (sources, moving) = if command == Command::Paste {
            let data = shell_files::read_file_clipboard()?.ok_or_else(|| {
                anyhow::anyhow!(mochi_i18n::text(
                    "app.desktop_cards.folder_action.clipboard_has_no_files"
                ))
            })?;
            (data.paths, data.effect == ClipboardEffect::Move)
        } else {
            (paths.into_iter().map(PathBuf::from).collect(), move_files)
        };
        let plan = files::plan_transfer(
            &config,
            &sources,
            if moving {
                files::TransferKind::Move
            } else {
                files::TransferKind::Copy
            },
            files::TransferLimits::default(),
        )?;
        let results = shell_files::execute_transfer(owner, &config, &plan);
        if command == Command::Paste
            && moving
            && !results.is_empty()
            && results.iter().all(|r| r.succeeded)
        {
            let _ = shell_files::clear_file_clipboard_if_matches(&shell_files::FileClipboard {
                paths: sources,
                effect: ClipboardEffect::Move,
                owned_by_mochi: true,
            });
        }
        let outcome = Outcome::message(summarize(&results));
        return Ok(if results.iter().any(|result| !result.succeeded) {
            outcome.with_feedback(status::NoticeKind::Error)
        } else {
            outcome
        });
    }
    if command == Command::Organize {
        if let Some(plan) = organize {
            let results = files::apply_organize(&config, &plan);
            let outcome = Outcome::message(summarize(&results));
            return Ok(if results.iter().any(|result| !result.succeeded) {
                outcome.with_feedback(status::NoticeKind::Error)
            } else {
                outcome
            });
        }
        let plan = files::plan_organize(&config)?;
        let preview = plan
            .actions
            .iter()
            .take(60)
            .map(|item| format!("{} → {}", item.source.display(), item.target.display()))
            .collect::<Vec<_>>()
            .join("\n");
        if plan.actions.is_empty() {
            if !plan.failures.is_empty() || plan.truncated {
                let mut report = summarize(&plan.failures);
                if plan.truncated {
                    report.push_str(&format!(
                        "\n{}",
                        mochi_i18n::text("app.desktop_cards.folder_action.organize.scan_limit")
                    ));
                }
                return Ok(
                    Outcome::message(report).with_feedback(if plan.failures.is_empty() {
                        status::NoticeKind::Activity
                    } else {
                        status::NoticeKind::Error
                    }),
                );
            }
            anyhow::bail!(mochi_i18n::text(
                "app.desktop_cards.folder_action.organize.nothing_to_do"
            ));
        }
        let skipped = if plan.failures.is_empty() {
            String::new()
        } else {
            mochi_i18n::message(
                "app.desktop_cards.folder_action.organize.skipped",
                &[
                    ("count", plan.failures.len().to_string()),
                    ("items", summarize(&plan.failures)),
                ],
            )
        };
        let truncated = if plan.truncated {
            format!(
                "\n\n{}",
                mochi_i18n::text("app.desktop_cards.folder_action.organize.scan_limit")
            )
        } else {
            String::new()
        };
        return Ok(Outcome {
            message: mochi_i18n::message(
                "app.desktop_cards.folder_action.organize.preview",
                &[
                    ("count", plan.actions.len().to_string()),
                    ("preview", preview),
                    ("skipped", skipped),
                    ("truncated", truncated),
                ],
            ),
            folder: None,
            organize: Some(plan),
            feedback: None,
        });
    }
    if command == Command::NewFolder {
        let path = files::create_subdirectory(&config, &value)?;
        return Ok(Outcome::message(mochi_i18n::message(
            "app.desktop_cards.folder_action.folder_created",
            &[(
                "name",
                path.file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned(),
            )],
        )));
    }
    // Resolve multi-selection operations item by item. A stale row should be
    // reported beside that item without preventing valid siblings from opening,
    // being revealed, or entering the recycle bin.
    if command == Command::Open {
        anyhow::ensure!(
            !paths.is_empty(),
            mochi_i18n::text("app.desktop_cards.folder_action.select_files_first")
        );
        anyhow::ensure!(
            paths.len() <= 16,
            mochi_i18n::text("app.desktop_cards.folder_action.open_limit")
        );
        let mut resolved = Vec::new();
        let mut failed = Vec::new();
        for source in &paths {
            match folder::resolve_entry(&config, source) {
                Ok(path) => resolved.push(path),
                Err(error) => failed.push(mochi_i18n::message(
                    "app.desktop_cards.folder_action.item_failed",
                    &[("path", source.clone()), ("error", format!("{error:#}"))],
                )),
            }
        }
        if paths.len() == 1 {
            if let Some(path) = resolved.first().filter(|path| path.is_dir()) {
                return Ok(Outcome::folder(folder::navigate(
                    &config,
                    &path.to_string_lossy(),
                )?));
            }
        }
        let mut opened = 0;
        for path in &resolved {
            if platform::open_external(&path.to_string_lossy()) {
                opened += 1;
            } else {
                failed.push(mochi_i18n::message(
                    "app.desktop_cards.folder_action.item_could_not_open",
                    &[("path", path.display().to_string())],
                ));
            }
        }
        let mut message = mochi_i18n::message(
            "app.desktop_cards.folder_action.opened_count",
            &[
                ("opened", opened.to_string()),
                ("total", paths.len().to_string()),
            ],
        );
        append_item_failures(&mut message, &failed);
        let outcome = Outcome::message(message);
        return Ok(if failed.is_empty() {
            outcome
        } else {
            outcome.with_feedback(status::NoticeKind::Error)
        });
    }
    if command == Command::Recycle {
        anyhow::ensure!(
            !paths.is_empty(),
            mochi_i18n::text("app.desktop_cards.folder_action.select_files_first")
        );
        let mut done = 0;
        let mut failed = Vec::new();
        let mut cancelled = false;
        for (index, source) in paths.iter().enumerate() {
            let path = match folder::resolve_entry(&config, source) {
                Ok(path) => path,
                Err(error) => {
                    failed.push(mochi_i18n::message(
                        "app.desktop_cards.folder_action.item_failed",
                        &[("path", source.clone()), ("error", format!("{error:#}"))],
                    ));
                    continue;
                }
            };
            match shell_files::move_to_trash(owner, &path) {
                Ok(()) if !path.exists() => done += 1,
                Ok(()) => failed.push(mochi_i18n::message(
                    "app.desktop_cards.folder_action.recycle_source_remains",
                    &[("path", path.display().to_string())],
                )),
                Err(error) => {
                    cancelled = shell_files::is_shell_cancelled(&error);
                    failed.push(mochi_i18n::message(
                        "app.desktop_cards.folder_action.item_failed",
                        &[
                            ("path", path.display().to_string()),
                            ("error", format!("{error:#}")),
                        ],
                    ));
                    if cancelled {
                        failed.extend(paths.iter().skip(index + 1).map(|pending| {
                            mochi_i18n::message(
                                "app.desktop_cards.folder_action.cancelled_unprocessed",
                                &[("path", pending.clone())],
                            )
                        }));
                        break;
                    }
                }
            }
        }
        let mut message = mochi_i18n::message(
            "app.desktop_cards.folder_action.recycled_count",
            &[
                ("done", done.to_string()),
                ("total", paths.len().to_string()),
            ],
        );
        if cancelled {
            message.push_str(&format!(
                " {}",
                mochi_i18n::text("app.desktop_cards.folder_action.operation_cancelled")
            ));
        }
        append_item_failures(&mut message, &failed);
        let outcome = Outcome::message(message);
        return Ok(if failed.is_empty() {
            outcome
        } else {
            outcome.with_feedback(status::NoticeKind::Error)
        });
    }
    if command == Command::Preview {
        let source = paths.first().ok_or_else(|| {
            anyhow::anyhow!(mochi_i18n::text(
                "app.desktop_cards.folder_action.select_files_first"
            ))
        })?;
        let path = folder::resolve_entry(&config, source)?;
        anyhow::ensure!(
            shell_files::preview_if_quicklook_running(&path)?,
            mochi_i18n::text("app.desktop_cards.folder_action.quicklook_unavailable")
        );
        return Ok(Outcome::message(mochi_i18n::text(
            "app.desktop_cards.folder_action.quicklook_requested",
        )));
    }
    if command == Command::Reveal {
        anyhow::ensure!(
            !paths.is_empty(),
            mochi_i18n::text("app.desktop_cards.folder_action.select_files_first")
        );
        let processed = paths.len().min(8);
        let mut revealed = 0;
        let mut failed = Vec::new();
        for source in paths.iter().take(processed) {
            match folder::resolve_entry(&config, source) {
                Ok(path) => {
                    shell_files::reveal(&path);
                    revealed += 1;
                }
                Err(error) => failed.push(mochi_i18n::message(
                    "app.desktop_cards.folder_action.item_failed",
                    &[("path", source.clone()), ("error", format!("{error:#}"))],
                )),
            }
        }
        let mut message = mochi_i18n::message(
            "app.desktop_cards.folder_action.revealed_count",
            &[
                ("revealed", revealed.to_string()),
                ("processed", processed.to_string()),
            ],
        );
        if paths.len() > processed {
            message.push_str(&mochi_i18n::message(
                "app.desktop_cards.folder_action.unprocessed_count",
                &[("count", (paths.len() - processed).to_string())],
            ));
        }
        append_item_failures(&mut message, &failed);
        let outcome = Outcome::message(message);
        return Ok(if failed.is_empty() {
            outcome
        } else {
            outcome.with_feedback(status::NoticeKind::Error)
        });
    }
    let resolved = paths
        .iter()
        .map(|path| folder::resolve_entry(&config, path))
        .collect::<anyhow::Result<Vec<_>>>()?;
    anyhow::ensure!(
        !resolved.is_empty(),
        mochi_i18n::text("app.desktop_cards.folder_action.select_files_first")
    );
    match command {
        Command::Copy | Command::Cut => shell_files::set_file_clipboard(
            &resolved,
            if command == Command::Cut {
                ClipboardEffect::Move
            } else {
                ClipboardEffect::Copy
            },
        )?,
        Command::CopyPath => {
            anyhow::ensure!(
                platform::copy_to_clipboard(
                    &resolved
                        .iter()
                        .map(|p| mochi_core::paths::to_native_separators(&p.to_string_lossy()))
                        .collect::<Vec<_>>()
                        .join("\r\n")
                ),
                mochi_i18n::text("app.desktop_cards.folder_action.clipboard_write_failed")
            );
        }
        Command::Rename => {
            files::rename_entry(&config, &resolved[0].to_string_lossy(), &value)?;
        }
        _ => {}
    }
    Ok(Outcome::message(
        if matches!(command, Command::Copy | Command::Cut) {
            mochi_i18n::text("app.desktop_cards.folder_action.files_copied_to_clipboard")
        } else {
            mochi_i18n::text("app.desktop_cards.folder_action.operation_complete")
        },
    ))
}

fn append_item_failures(message: &mut String, failed: &[String]) {
    if failed.is_empty() {
        return;
    }
    message.push_str(&mochi_i18n::message(
        "app.desktop_cards.folder_action.failure_count",
        &[("count", failed.len().to_string())],
    ));
    for item in failed.iter().take(12) {
        message.push('\n');
        message.push_str(item);
    }
    if failed.len() > 12 {
        message.push_str(&mochi_i18n::message(
            "app.desktop_cards.folder_action.failure_items_collapsed",
            &[("count", (failed.len() - 12).to_string())],
        ));
    }
}

fn summarize(results: &[files::OperationResult]) -> String {
    let done = results.iter().filter(|r| r.succeeded).count();
    let failed_count = results.iter().filter(|r| !r.succeeded).count();
    let failed = results
        .iter()
        .filter_map(|r| {
            r.error.as_ref().map(|e| {
                mochi_i18n::message(
                    "app.desktop_cards.folder_action.item_failed",
                    &[
                        ("path", r.source.display().to_string()),
                        ("error", e.clone()),
                    ],
                )
            })
        })
        .take(12)
        .collect::<Vec<_>>();
    let mut summary = mochi_i18n::message(
        "app.desktop_cards.folder_action.operation_summary",
        &[
            ("done", done.to_string()),
            ("total", results.len().to_string()),
            (
                "failures",
                if failed.is_empty() {
                    String::new()
                } else {
                    format!("\n{}", failed.join("\n"))
                },
            ),
        ],
    );
    if failed_count > failed.len() {
        summary.push_str(&mochi_i18n::message(
            "app.desktop_cards.folder_action.more_failures",
            &[("count", (failed_count - failed.len()).to_string())],
        ));
    }
    summary
}
