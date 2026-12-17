//! C-007 #23：⌘S 原子保存、脏闸门（prepare_close）、外部变化自动重载、冲突状态。

use std::io::Write;

use std::cell::RefCell;
use objc2::rc::Retained;
use objc2::MainThreadMarker;
use objc2_app_kit::{NSAlert, NSAlertFirstButtonReturn, NSAlertSecondButtonReturn, NSButton};
use objc2_foundation::NSString;
use objc2::runtime::AnyObject;
use objc2::ClassType;

use crate::platform_macos::state::Document;
use crate::platform_macos::tabs::TabState;
use crate::platform_macos::{with_runtime, Runtime};

/// 当前脏闸门 NSAlert 的句柄（证据驱动在 modal run loop 里截图 / 点按钮）。
pub struct GateHandles {
    pub alert: Retained<NSAlert>,
    pub save: Retained<NSButton>,
    pub dont_save: Retained<NSButton>,
    pub cancel: Retained<NSButton>,
}

thread_local! {
    static CURRENT_GATE: RefCell<Option<GateHandles>> = const { RefCell::new(None) };
}

/// 弹一个 3 选 1 的 NSAlert，并记下句柄供证据驱动使用。
fn show_gate_alert(message: &str, informative: &str) -> isize {
    let mtm = MainThreadMarker::new().expect("save gate: main thread");
    let alert = NSAlert::new(mtm);
    alert.setMessageText(&NSString::from_str(message));
    alert.setInformativeText(&NSString::from_str(informative));
    let save = alert.addButtonWithTitle(&NSString::from_str("保存"));
    let dont_save = alert.addButtonWithTitle(&NSString::from_str("不保存"));
    let cancel = alert.addButtonWithTitle(&NSString::from_str("取消"));
    CURRENT_GATE.with(|slot| {
        *slot.borrow_mut() = Some(GateHandles {
            alert: alert.clone(),
            save,
            dont_save,
            cancel,
        })
    });
    let response = alert.runModal();
    CURRENT_GATE.with(|slot| *slot.borrow_mut() = None);
    response
}

/// 证据驱动：把当前闸门 NSAlert 的 window contentView 截成 PNG。
pub fn capture_gate_alert_snapshot(name: &str) -> bool {
    let alert = CURRENT_GATE.with(|slot| slot.borrow().as_ref().map(|h| h.alert.clone()));
    let Some(alert) = alert else {
        eprintln!("[c007] no gate alert to capture");
        return false;
    };
    let window = alert.window();
    let Some(view) = window.contentView() else {
        eprintln!("[c007] gate alert has no contentView");
        return false;
    };
    let bounds = view.bounds();
    let Some(rep) = view.bitmapImageRepForCachingDisplayInRect(bounds) else {
        eprintln!("[c007] gate alert: no bitmap rep");
        return false;
    };
    view.cacheDisplayInRect_toBitmapImageRep(bounds, &rep);
    let out = std::env::var_os("INKCOVE_C007_OUT")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from("artifacts/c007"));
    crate::platform_macos::c007_drive::write_rep_png_pub(&rep, &out.join(name))
}

/// 证据驱动：点闸门的「取消」。
pub fn gate_click_cancel() -> bool {
    let button = CURRENT_GATE.with(|slot| slot.borrow().as_ref().map(|h| h.cancel.clone()));
    let Some(button) = button else { return false };
    unsafe { button.performClick(None) };
    true
}

/// 证据驱动：点闸门的「保存」。
pub fn gate_click_save() -> bool {
    let button = CURRENT_GATE.with(|slot| slot.borrow().as_ref().map(|h| h.save.clone()));
    let Some(button) = button else { return false };
    unsafe { button.performClick(None) };
    true
}

/// 证据驱动：点闸门的「不保存」。
pub fn gate_click_dont_save() -> bool {
    let button = CURRENT_GATE.with(|slot| slot.borrow().as_ref().map(|h| h.dont_save.clone()));
    let Some(button) = button else { return false };
    unsafe { button.performClick(None) };
    true
}

/// 写盘（舞台 / 保存共用）：同目录 staging → 保留原权限位 → sync_all → rename。
pub fn write_atomic_preserving_mode(path: &std::path::Path, text: &str) -> Result<(), String> {
    let permissions = std::fs::metadata(path)
        .map_err(|error| format!("无法读取文件权限：{error}"))?
        .permissions();
    let mut staged = mochi_core::fs_atomic::StagedFile::new(path)
        .map_err(|error| format!("创建临时文件失败：{error}"))?;
    staged
        .file_mut()
        .write_all(text.as_bytes())
        .map_err(|error| format!("写入临时文件失败：{error}"))?;
    std::fs::set_permissions(staged.path(), permissions)
        .map_err(|error| format!("设置文件权限失败：{error}"))?;
    staged
        .commit(path)
        .map_err(|error| format!("写入文件失败：{error}"))?;
    Ok(())
}

/// 用 buffer 的当前文本重建 `Document` / slides / mindmap（内存同步，不写盘）。
pub fn sync_tab_source(tab: &mut TabState, backend: &crate::render::backend::Backend) {
    if tab.document.source == tab.buffer.text() {
        return;
    }
    tab.sync_document_from_buffer(backend);
    if !tab.slides.is_empty() {
        let title = tab
            .path
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_else(|| "演示".to_owned());
        tab.slides = mochi_core::markdown_mindmap::split_markdown_slides(&title, &tab.document.source);
        if tab.slide_index >= tab.slides.len() {
            tab.slide_index = tab.slides.len().saturating_sub(1);
        }
        tab.slide_docs.clear();
    }
    tab.mindmap = None;
    tab.find.current = None;
}

/// ⌘S / File → Save：写当前 tab。先核对快照，再 StagedFile（保留权限）原子写。
/// 失败/冲突都不写盘、不丢编辑文本。
pub fn save_tab(rt: &mut Runtime, index: usize) -> bool {
    let Some(tab) = rt.tabs.get(index) else { return false };
    if tab.saving {
        eprintln!("[inkcove] save: in-flight, skip re-entry");
        return false;
    }
    rt.tabs[index].saving = true;
    let path = rt.tabs[index].path.clone();
    let text = rt.tabs[index].buffer.text().to_owned();
    let disk = match std::fs::read_to_string(&path) {
        Ok(disk) => disk,
        Err(error) => {
            eprintln!("[inkcove] save: read {} failed: {error}", path.display());
            rt.tabs[index].saving = false;
            return false;
        }
    };
    // 快照检查：buffer 的上次保存文本必须和盘上当前全文一致（磁盘被他人改过 → 拒绝覆盖）。
    if !rt.tabs[index].buffer.matches_saved(&disk) {
        rt.tabs[index].conflict = true;
        rt.tabs[index].saving = false;
        eprintln!(
            "[inkcove] save refused: disk changed since last save ({}); conflict=true",
            path.display()
        );
        rt.dirty = true;
        return false;
    }
    if let Err(error) = write_atomic_preserving_mode(&path, &text) {
        eprintln!("[inkcove] save: write {} failed: {error}", path.display());
        rt.tabs[index].saving = false;
        return false;
    }
    let tab = &mut rt.tabs[index];
    tab.buffer.mark_saved();
    tab.buffer.break_undo_group();
    tab.disk_text = text;
    tab.conflict = false;
    tab.conflict_error = None;
    tab.saving = false;
    let backend = rt.session.backend.clone();
    if let Some(tab) = rt.tabs.get_mut(index) {
        sync_tab_source(tab, &backend);
    }
    rt.dirty = true;
    rt.update_title();
    eprintln!(
        "[inkcove] saved {} ({} bytes)",
        path.display(),
        rt.tabs[index].buffer.text().len()
    );
    true
}

pub fn save_active(rt: &mut Runtime) -> bool {
    // C-016: Cmd+S is also a native menu key equivalent, so it can bypass the
    // view's keyDown handler. Commit an active filename-title edit here before
    // saving; a colliding/invalid title keeps the field open and skips the
    // save instead of writing to a name the user has already replaced.
    if rt.title_edit.is_some() && !rt.commit_title_edit() {
        return false;
    }
    match rt.active {
        Some(index) => save_tab(rt, index),
        None => false,
    }
}

/// 丢弃一个 tab 的本地改动（回到已保存的文本；undo 栈按外部重载语义清空）。
pub fn discard_tab(rt: &mut Runtime, index: usize) {
    let backend = rt.session.backend.clone();
    let Some(tab) = rt.tabs.get_mut(index) else { return };
    let disk = tab.disk_text.clone();
    tab.buffer.reload_from_disk(&disk);
    tab.conflict = false;
    tab.conflict_error = None;
    sync_tab_source(tab, &backend);
    rt.dirty = true;
}

/// C-009 #42：冲突时选「用磁盘」。
///
/// 以点击这一刻的盘上全文为准（不只看轮询缓存），成功后清脏／清冲突并重建派生状态；
/// 读失败时保留本地文本与冲突，把错误留在 tab 上给冲突条显示。
pub fn resolve_conflict_use_disk(rt: &mut Runtime, index: usize) -> Result<(), String> {
    let Some(tab) = rt.tabs.get(index) else {
        return Err("tab 不存在".to_owned());
    };
    let path = tab.path.clone();
    let disk = match std::fs::read_to_string(&path) {
        Ok(disk) => disk,
        Err(error) => {
            let message = format!("用磁盘失败：无法读取 {}：{error}", path.display());
            if let Some(tab) = rt.tabs.get_mut(index) {
                tab.conflict_error = Some(message.clone());
            }
            rt.dirty = true;
            eprintln!("[inkcove] conflict use-disk failed: {error}");
            return Err(message);
        }
    };
    let backend = rt.session.backend.clone();
    let tab = &mut rt.tabs[index];
    tab.disk_text = disk.clone();
    tab.buffer.reload_from_disk(&disk);
    tab.conflict = false;
    tab.conflict_error = None;
    sync_tab_source(tab, &backend);
    rt.dirty = true;
    rt.update_title();
    eprintln!("[inkcove] conflict resolved with disk ({} bytes)", disk.len());
    Ok(())
}

/// C-009 #42：冲突时选「用本地」。
///
/// 只有明确的按钮点击才走这里；原子写成功后以本地全文为新基线，失败则本地文本与冲突状态都保留。
pub fn resolve_conflict_use_local(rt: &mut Runtime, index: usize) -> Result<(), String> {
    let Some(tab) = rt.tabs.get(index) else {
        return Err("tab 不存在".to_owned());
    };
    let path = tab.path.clone();
    let text = tab.buffer.text().to_owned();
    if let Err(error) = write_atomic_preserving_mode(&path, &text) {
        let message = format!("用本地失败：{error}");
        if let Some(tab) = rt.tabs.get_mut(index) {
            tab.conflict_error = Some(message.clone());
        }
        rt.dirty = true;
        eprintln!("[inkcove] conflict use-local failed: {error}");
        return Err(message);
    }
    let backend = rt.session.backend.clone();
    let tab = &mut rt.tabs[index];
    tab.buffer.mark_saved();
    tab.buffer.break_undo_group();
    tab.disk_text = text.clone();
    tab.conflict = false;
    tab.conflict_error = None;
    sync_tab_source(tab, &backend);
    rt.dirty = true;
    rt.update_title();
    eprintln!("[inkcove] conflict resolved with local ({} bytes)", text.len());
    Ok(())
}

/// 外部变化轮询：每 ≤1s 比较一次盘上全文与基线；干净 → 自动重载，脏 → 标冲突不覆盖。
pub fn poll_external_changes(rt: &mut Runtime) -> bool {
    if rt.last_external_poll.elapsed().as_millis() < 1000 {
        return false;
    }
    rt.last_external_poll = std::time::Instant::now();
    let backend = rt.session.backend.clone();
    let mut changed = false;
    for index in 0..rt.tabs.len() {
        let path = rt.tabs[index].path.clone();
        let Ok(disk) = std::fs::read_to_string(&path) else {
            continue;
        };
        if disk == rt.tabs[index].disk_text {
            continue;
        }
        rt.tabs[index].disk_text = disk.clone();
        if disk == rt.tabs[index].buffer.text() {
            rt.tabs[index].conflict = false;
            rt.tabs[index].conflict_error = None;
            changed = true;
            continue;
        }
        if rt.tabs[index].buffer.dirty() {
            if !rt.tabs[index].conflict {
                eprintln!(
                    "[inkcove] external change while dirty: conflict=true ({})",
                    path.display()
                );
            }
            rt.tabs[index].conflict = true;
            rt.tabs[index].conflict_error = None;
            changed = true;
        } else {
            let tab = &mut rt.tabs[index];
            tab.buffer.reload_from_disk(&disk);
            let scroll = tab.scroll;
            let old_width = tab.document.layout_width.max(1.0);
            let old_hint = tab.document.viewport_height_hint;
            let mut doc = Document::from_source(&backend, &path, disk.clone(), old_width);
            doc.viewport_height_hint = old_hint;
            tab.document = doc;
            tab.pane.invalidate();
            tab.conflict = false;
            tab.conflict_error = None;
            tab.scroll = scroll;
            if !tab.slides.is_empty() {
                let title = tab
                    .path
                    .file_stem()
                    .map(|stem| stem.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "演示".to_owned());
                tab.slides = mochi_core::markdown_mindmap::split_markdown_slides(&title, &disk);
                if tab.slide_index >= tab.slides.len() {
                    tab.slide_index = tab.slides.len().saturating_sub(1);
                }
                tab.slide_docs.clear();
            }
            tab.mindmap = None;
            eprintln!("[inkcove] external change reloaded (clean) {}", path.display());
            changed = true;
        }
    }
    if changed {
        rt.dirty = true;
        rt.update_title();
    }
    changed
}

/// 脏 tab 的 NSAlert 三选一：保存 / 不保存 / 取消。
/// 返回 true 才允许关闭（全清）；Cancel 或保存失败 → false。
pub fn confirm_dirty_tabs() -> bool {
    let dirty: Vec<usize> = with_runtime(|rt| {
        rt.tabs
            .iter()
            .enumerate()
            .filter(|(_, tab)| tab.buffer.dirty())
            .map(|(index, _)| index)
            .collect()
    });
    if dirty.is_empty() {
        return true;
    }
    let mtm = MainThreadMarker::new().expect("save gate: main thread");
    for index in dirty {
        let title = with_runtime(|rt| {
            rt.tabs
                .get(index)
                .map(|tab| tab.title())
                .unwrap_or_default()
        });
        let response = show_gate_alert(
            &format!("“{title}” 有未保存的改动"),
            "关闭前要保存这个文件的改动吗？",
        );
        eprintln!("[inkcove] close gate: {} -> response {response}", title);
        if response == NSAlertFirstButtonReturn {
            let saved = with_runtime(|rt| save_tab(rt, index));
            if !saved {
                eprintln!("[inkcove] close gate: save failed, stay open");
                return false;
            }
        } else if response == NSAlertSecondButtonReturn {
            with_runtime(|rt| discard_tab(rt, index));
            eprintln!("[inkcove] close gate: discarded {}", title);
        } else {
            eprintln!("[inkcove] close gate: cancelled");
            return false;
        }
    }
    true
}


/// 关单个 tab 的脏闸门（点 tab × 时用；三选一与关窗同一套）。
pub fn confirm_tab_close(index: usize) -> bool {
    let title = with_runtime(|rt| {
        rt.tabs
            .get(index)
            .map(|tab| tab.title())
            .unwrap_or_default()
    });
    let response = show_gate_alert(
        &format!("“{title}” 有未保存的改动"),
        "关闭这个标签前要保存改动吗？",
    );
    eprintln!("[inkcove] tab close gate: {title} -> response {response}");
    if response == NSAlertFirstButtonReturn {
        with_runtime(|rt| save_tab(rt, index))
    } else if response == NSAlertSecondButtonReturn {
        with_runtime(|rt| discard_tab(rt, index));
        true
    } else {
        false
    }
}


impl Runtime {
    /// App 层调用（display link tick）：调用 free fn 的外部变化轮询。
    pub fn poll_external_changes(&mut self) -> bool {
        poll_external_changes(self)
    }
}
