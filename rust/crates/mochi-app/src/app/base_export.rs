//! 管理数据表导出任务的状态，并生成 XLSX 文件。
use super::*;
use mochi_core::foundation::work_pool;
use std::sync::mpsc::{self, Receiver, TryRecvError};

#[derive(Default)]
pub(super) struct State {
    job: Option<Receiver<std::result::Result<PathBuf, String>>>,
    source: Option<PathBuf>,
}

impl State {
    pub fn pending(&self) -> bool {
        self.job.is_some()
    }
}

impl App {
    pub(super) fn export_base_xlsx(&mut self) {
        if self.base_export.pending() {
            self.show_global_notice_in(
                crate::ui::notifications::Category::Document,
                mochi_i18n::text("app.base_export.starting"),
            );
            return;
        }
        let Some((source, state)) = self.active_base_path_and_state() else {
            return;
        };
        let source = source.to_path_buf();
        let title: String = format!("{}-{}", state.table().name, state.view().name)
            .chars()
            .map(|c| {
                if "<>:\"/\\|?*".contains(c) || c.is_control() {
                    '_'
                } else {
                    c
                }
            })
            .take(100)
            .collect();
        let default_name = format!("{title}.xlsx");
        let path = if self.hwnd_raw != 0 && std::env::var_os("MOCHI_VERIFY_OFFSCREEN").is_none() {
            let Some(chosen) = platform::save_file_with_filter(
                HWND(self.hwnd_raw as *mut _),
                &default_name,
                source.parent(),
                mochi_i18n::text("common.file.excel"),
                "*.xlsx",
                "xlsx",
            ) else {
                return;
            };
            chosen
        } else {
            source.with_file_name(&default_name)
        };
        if !path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("xlsx"))
        {
            self.show_global_notice_in(
                crate::ui::notifications::Category::Document,
                mochi_i18n::text("app.base_export.xlsx_filename_required"),
            );
            return;
        }
        let Some((_, state)) = self.active_base_path_and_state() else {
            return;
        };
        let table = state.table().clone();
        let view = state.view().clone();
        let query = state.query.clone();
        let located = state.located.is_some();
        if let Some(state) = self.active_base_state_mut() {
            state.exporting = true;
        }
        let (tx, rx) = mpsc::channel();
        self.base_export.job = Some(rx);
        self.base_export.source = Some(source);
        self.show_global_notice_in(
            crate::ui::notifications::Category::Document,
            mochi_i18n::text("app.base_export.exporting_view"),
        );
        work_pool::background()
            .spawn(move || {
                let result = (|| -> anyhow::Result<()> {
                    let fields = if located {
                        (0..table.fields.len()).collect()
                    } else {
                        mochi_core::base::visible_field_indices(&table, &view)
                    };
                    let indices: std::collections::HashMap<_, _> = table
                        .records
                        .iter()
                        .enumerate()
                        .map(|(i, r)| (r.id.as_str(), i))
                        .collect();
                    let rows: Vec<usize> = if located {
                        (0..table.records.len()).collect()
                    } else {
                        mochi_core::base::get_view_records(&table, &view, &query)
                            .iter()
                            .filter_map(|record| indices.get(record.id.as_str()).copied())
                            .collect()
                    };
                    let bytes =
                        mochi_core::base_export::export_view_xlsx(&table, &view, &rows, &fields)?;
                    mochi_core::files::FileService::new().write_bytes_safe(&path, &bytes)?;
                    Ok(())
                })()
                .map(|_| path)
                .map_err(|error| format!("{error:#}"));
                let _ = tx.send(result);
            })
            .expect("submit worker task");
    }

    pub(super) fn poll_base_export(&mut self) {
        let Some(job) = &self.base_export.job else {
            return;
        };
        let result = match job.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => {
                Err(mochi_i18n::text("app.base_export.export_thread_disconnected").into())
            }
        };
        self.base_export.job = None;
        if let Some(source) = self.base_export.source.take() {
            for tab in self.shell.tabs_mut() {
                if tab
                    .path()
                    .is_some_and(|path| same_export_path(path, &source))
                {
                    if let TabKind::Viewer {
                        content: viewer::Content::Base(state),
                        ..
                    } = &mut tab.kind
                    {
                        state.exporting = false;
                    }
                }
            }
            for entry in self.linked_base.entries.values_mut() {
                if same_export_path(&entry.path, &source) {
                    entry.state.exporting = false;
                }
            }
        }
        match result {
            Ok(path) => self.show_export_completed_toast(&path),
            Err(error) => self.show_global_error_in(
                crate::ui::notifications::Category::Document,
                mochi_i18n::message(
                    "app.base_export.export_failed",
                    &[("error", error.to_string())],
                ),
            ),
        }
    }
}

fn same_export_path(left: &Path, right: &Path) -> bool {
    if left == right {
        return true;
    }
    left.canonicalize()
        .ok()
        .zip(right.canonicalize().ok())
        .is_some_and(|(left, right)| {
            left.to_string_lossy()
                .eq_ignore_ascii_case(&right.to_string_lossy())
        })
}
