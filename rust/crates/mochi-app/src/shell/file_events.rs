//! 界面层与元数据索引共用同一批经去重合并后的文件变更事件。
use super::*;
use std::sync::Mutex;

#[cfg(test)]
mod tests;

#[derive(Default)]
pub(super) struct Batch {
    pub events: Vec<WatchEvent>,
    pub index_error: Option<String>,
}

pub(super) type Queue = Arc<Mutex<Vec<Batch>>>;
enum Message {
    Events(Vec<WatchEvent>),
    Stop,
}

#[derive(Clone)]
pub(super) struct Sender(std::sync::mpsc::Sender<Message>);

impl Sender {
    pub(super) fn send(
        &self,
        events: Vec<WatchEvent>,
    ) -> std::result::Result<(), std::sync::mpsc::SendError<Vec<WatchEvent>>> {
        self.0
            .send(Message::Events(events))
            .map_err(|error| match error.0 {
                Message::Events(events) => std::sync::mpsc::SendError(events),
                Message::Stop => unreachable!("only event batches are sent through this interface"),
            })
    }
}

/// Owns the worker until its index handle and callback have been released.
/// An explicit stop marker also closes the worker when a caller still holds a
/// sender clone. WorkspaceState stops its watcher before sending this marker.
pub(super) struct Dispatcher {
    sender: Sender,
    worker: Option<std::thread::JoinHandle<()>>,
}

impl Dispatcher {
    pub(super) fn sender(&self) -> Sender {
        self.sender.clone()
    }

    pub(super) fn send(
        &self,
        events: Vec<WatchEvent>,
    ) -> std::result::Result<(), std::sync::mpsc::SendError<Vec<WatchEvent>>> {
        self.sender.send(events)
    }

    pub(super) fn stop(&mut self) {
        let Some(worker) = self.worker.take() else {
            return;
        };
        let _ = self.sender.0.send(Message::Stop);
        if worker.thread().id() != std::thread::current().id() {
            let _ = worker.join();
        }
    }

    #[cfg(test)]
    pub(super) fn disconnected() -> Self {
        let (sender, _) = std::sync::mpsc::channel();
        Self {
            sender: Sender(sender),
            worker: None,
        }
    }
}

impl Drop for Dispatcher {
    fn drop(&mut self) {
        self.stop();
    }
}

/// One ordered consumer for both native batches and the no-watcher fallback.
/// The owner joins the worker after the watcher stops, draining queued batches
/// before releasing the workspace index.
pub(super) fn start_dispatcher(
    index: Arc<MetadataIndexService>,
    queue: Queue,
    notify: Arc<dyn Fn() + Send + Sync>,
) -> std::io::Result<Dispatcher> {
    let (sender, receiver) = std::sync::mpsc::channel();
    let worker = std::thread::Builder::new()
        .name("mochi-file-events".into())
        .spawn(move || {
            let mut retry = Vec::new();
            while let Ok(Message::Events(events)) = receiver.recv() {
                MetadataIndexService::merge_file_events_for_retry(&mut retry, &events);
                let index_error = match index.apply_file_events(&retry) {
                    Ok(_) => {
                        retry.clear();
                        None
                    }
                    Err(error) => Some(error.to_string()),
                };
                queue.lock().unwrap_or_else(|e| e.into_inner()).push(Batch {
                    events,
                    index_error,
                });
                notify();
            }
        })?;
    Ok(Dispatcher {
        sender: Sender(sender),
        worker: Some(worker),
    })
}

#[derive(Default)]
pub struct FileEventOutcome {
    pub changed: bool,
    pub conflict: bool,
    pub index_errors: Vec<String>,
    /// 本次消费的全部合并事件，供插件宿主转发为 `file.*` 钩子。
    pub events: Vec<WatchEvent>,
}

impl Shell {
    /// AI mutations are hints to the same coordinator as native notifications.
    /// Only the watcher worker decides whether they are creates, replacements or moves.
    pub fn reconcile_file_events(&mut self, events: Vec<WatchEvent>) {
        if events.is_empty() {
            return;
        }
        let Some(workspace) = self.workspace.as_ref() else {
            return;
        };
        if workspace
            ._watcher
            .as_ref()
            .is_some_and(|watcher| watcher.reconcile_events(&events))
        {
            return;
        }
        // A workspace with an unavailable native watcher still consumes confirmed
        // tool mutations through the same index and UI dispatcher.
        if let Err(error) = workspace.file_event_dispatcher.send(events) {
            workspace
                .file_events
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(Batch {
                    events: error.0,
                    index_error: Some("文件更新线程已退出，请重新打开工作区".into()),
                });
        }
    }

    pub fn consume_file_events(&mut self) -> FileEventOutcome {
        let batches = self
            .workspace
            .as_ref()
            .map(|workspace| {
                std::mem::take(
                    &mut *workspace
                        .file_events
                        .lock()
                        .unwrap_or_else(|e| e.into_inner()),
                )
            })
            .unwrap_or_default();
        let mut outcome = FileEventOutcome::default();
        for batch in batches {
            if let Some(error) = batch.index_error {
                outcome
                    .index_errors
                    .push(format!("文件已变化，索引更新失败：{error}"));
            }
            outcome.changed |= !batch.events.is_empty();
            outcome.events.extend(batch.events.iter().cloned());
            let mut reload = Vec::new();
            for event in batch.events {
                match event.kind {
                    WatchChangeType::Rename | WatchChangeType::RenameDir => {
                        if let Some(from) = event.old_path {
                            self.accept_file_event_rename(&from, &event.path);
                            self.document_format_changes
                                .push((from, event.path.clone()));
                            reload.extend(
                                self.tabs
                                    .iter()
                                    .filter_map(|tab| tab.path())
                                    .filter(|path| native_path_is_same_or_under(path, &event.path))
                                    .map(Path::to_path_buf),
                            );
                        }
                    }
                    WatchChangeType::Unlink | WatchChangeType::UnlinkDir => {
                        self.accept_file_event_delete(&event.path);
                    }
                    WatchChangeType::Add | WatchChangeType::Change => reload.push(event.path),
                    WatchChangeType::AddDir => {
                        reload.extend(
                            self.tabs
                                .iter()
                                .filter_map(|tab| tab.path())
                                .filter(|path| native_path_is_same_or_under(path, &event.path))
                                .map(Path::to_path_buf),
                        );
                    }
                }
            }
            let mut seen = HashSet::new();
            for path in reload {
                if seen.insert(native_path_identity(&path))
                    && self
                        .tabs
                        .iter()
                        .any(|tab| tab.path().is_some_and(|p| same_native_path(p, &path)))
                {
                    outcome.conflict |= self.reload_written_file(&path);
                }
            }
        }
        if outcome.changed {
            self.refresh_tree();
        }
        outcome
    }
}
