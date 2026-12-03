//! 处理桌面卡片窗口中的颜色选择和上下文菜单。
use super::*;
use mochi_core::desktop_cards::{item_key, ItemStyle, Module};

fn append_text(menu: HMENU, id: usize, label: &str) {
    let wide: Vec<u16> = mochi_platform::utf16::wide_null(label);
    // SAFETY: `menu` 有效，`wide` 以 NUL 结尾且在调用期间保持存活。
    unsafe {
        let _ = AppendMenuW(menu, MF_STRING, id, windows::core::PCWSTR(wide.as_ptr()));
    }
}

pub(super) fn choose_color(hwnd: HWND, current: u32) -> Option<u32> {
    use windows::Win32::UI::Controls::Dialogs::*;
    let swap = |rgb: u32| (rgb & 0xff00) | ((rgb >> 16) & 0xff) | ((rgb & 0xff) << 16);
    let mut colors = [windows::Win32::Foundation::COLORREF(0xffffff); 16];
    let mut picker = CHOOSECOLORW {
        lStructSize: std::mem::size_of::<CHOOSECOLORW>() as u32,
        hwndOwner: hwnd,
        rgbResult: windows::Win32::Foundation::COLORREF(swap(current)),
        lpCustColors: colors.as_mut_ptr(),
        Flags: CC_FULLOPEN | CC_RGBINIT,
        ..Default::default()
    };
    // SAFETY: `picker.lStructSize` 与 16 槽栈上 `colors` 缓冲在模态对话框返回前有效。
    unsafe {
        ChooseColorW(&mut picker)
            .as_bool()
            .then(|| swap(picker.rgbResult.0))
    }
}
pub(super) fn menu(hwnd: HWND) {
    // SAFETY: `context_active` 阻止模态 `TrackPopupMenu` 期间重入菜单；弹出菜单句柄在返回后立即由 `DestroyMenu` 释放。
    unsafe {
        let Some(s) = state(hwnd) else { return };
        if s.context_active {
            return;
        }
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        let mut local = pt;
        let _ = ScreenToClient(hwnd, &mut local);
        let scale = GetDpiForWindow(hwnd).max(96) as f32 / 96.0;
        let hit = painting::hit(
            s,
            area(hwnd),
            local.x as f32 / scale,
            local.y as f32 / scale,
        );
        if folder::menu(hwnd, hit.as_ref(), pt) {
            return;
        }
        let page = if let Some(Hit::Page(id)) = &hit {
            id.clone()
        } else {
            s.view.page_id.clone()
        };
        let item = match &hit {
            Some(Hit::Row(id, _)) => s
                .view
                .rows
                .iter()
                .find(|r| &r.id == id)
                .map(|r| item_key(id, &r.meta.path)),
            Some(Hit::Widget(id, _)) => Some(format!("node:{id}")),
            Some(Hit::WidgetRow(node, id)) => s
                .view
                .widget_rows
                .get(node)
                .and_then(|rows| rows.iter().find(|r| &r.id == id))
                .map(|r| item_key(id, &r.meta.path)),
            Some(Hit::TreeOpen(path) | Hit::TreeToggle(path)) => {
                Some(tree::style_key(&s.view, path))
            }
            _ if matches!(s.view.module, Some(Module::Ai | Module::Pomodoro)) => {
                Some("page".into())
            }
            _ => None,
        };
        let shortcut = if s.view.module == Some(Module::Shortcuts) {
            if let Some(Hit::Widget(id, _)) = &hit {
                Some(id.clone())
            } else {
                None
            }
        } else {
            None
        };
        let mut style = item
            .as_ref()
            .and_then(|key| s.view.item_styles.get(key))
            .cloned()
            .unwrap_or_default();
        let palette = painting::palette(&s.spec);
        let Ok(menu) = CreatePopupMenu() else { return };
        append_text(menu, 1, mochi_i18n::text("app.desktop.menu.manage_page"));
        if s.view.module == Some(Module::Search) {
            append_text(
                menu,
                22,
                mochi_i18n::text("ui.desktop_cards.console.context_configure_search"),
            );
        }
        if s.view.module == Some(Module::Folder) {
            append_text(
                menu,
                15,
                mochi_i18n::text("app.desktop.menu.refresh_folder"),
            );
            append_text(
                menu,
                4,
                mochi_i18n::text("app.desktop.menu.open_mapped_folder"),
            );
        }
        if item.is_some() {
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
            append_text(menu, 10, mochi_i18n::text("app.desktop.menu.text_color"));
            append_text(
                menu,
                11,
                mochi_i18n::text("app.desktop.menu.background_color"),
            );
            append_text(
                menu,
                12,
                mochi_i18n::text("app.desktop.menu.reset_page_colors"),
            );
        }
        if shortcut.is_some() {
            append_text(
                menu,
                13,
                mochi_i18n::text("app.desktop.menu.remove_shortcut"),
            );
        }
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
        append_text(
            menu,
            2,
            mochi_i18n::text(if s.spec.locked {
                "app.desktop.menu.unlock"
            } else {
                "app.desktop.menu.lock"
            }),
        );
        append_text(menu, 3, mochi_i18n::text("app.desktop.menu.hide"));
        if s.spec.appearance.edge_dock {
            append_text(
                menu,
                6,
                mochi_i18n::text(if s.dock.suspended {
                    "app.desktop.menu.resume_docking"
                } else {
                    "app.desktop.menu.stop_docking"
                }),
            );
        }
        if s.view.module == Some(Module::Schedule) {
            append_text(menu, 4, mochi_i18n::text("app.desktop.menu.open_schedule"));
            if s.view.presentation.schedule_view == 1 {
                append_text(
                    menu,
                    5,
                    mochi_i18n::text(if s.view.presentation.calendar_expanded {
                        "app.desktop.menu.collapse_weekly_schedule"
                    } else {
                        "app.desktop.menu.expand_all_schedule"
                    }),
                );
            }
        }
        if tree::enabled(&s.view) {
            append_text(menu, 14, mochi_i18n::text("app.desktop.menu.refresh_tree"));
        }
        // `TrackPopupMenu` 会处理各类消息，包括前台通知和
        // 刷新计时器。模态循环期间，不要让这些消息改变所属窗口的位置。
        s.context_active = true;
        s.dock.hold_open();
        let _ = SetForegroundWindow(hwnd);
        let command = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON,
            pt.x,
            pt.y,
            None,
            hwnd,
            None,
        )
        .0;
        let _ = DestroyMenu(menu);
        // 原生颜色对话框接管指针操作时，保持抽屉打开。
        match command {
            1 | 22 => emit(hwnd, EventKind::ManagePage(page.clone())),
            2 => activate(hwnd, Hit::Lock),
            3 => activate(hwnd, Hit::Hide),
            4 => activate(hwnd, Hit::Open),
            5 => activate(hwnd, Hit::CalendarExpanded),
            6 => dock::toggle_suspended(hwnd),
            15 => emit(hwnd, EventKind::Refresh),
            10..=12 => {
                if let Some(item) = item {
                    let changed = if command == 12 {
                        style = ItemStyle::default();
                        true
                    } else if let Some(color) = choose_color(
                        hwnd,
                        if command == 11 {
                            style.background.unwrap_or(palette.surface)
                        } else {
                            style.foreground.unwrap_or(palette.foreground)
                        },
                    ) {
                        if command == 11 {
                            style.background = Some(color)
                        } else {
                            style.foreground = Some(color)
                        }
                        true
                    } else {
                        false
                    };
                    if changed {
                        emit(hwnd, EventKind::ItemStyle { page, item, style });
                    }
                }
            }
            13 => {
                if let Some(id) = shortcut {
                    emit(hwnd, EventKind::ShortcutDelete(id));
                }
            }
            14 => {
                if let Some(s) = state(hwnd) {
                    s.tree = Default::default();
                    tree::attach(s, hwnd);
                    tree::sync(s);
                    invalidate(hwnd);
                }
            }
            _ => {}
        }
        resume_after_menu(hwnd);
    }
}

pub(super) fn resume_after_menu(hwnd: HWND) {
    // SAFETY: 模态菜单已经结束；先释放 State 借用，再恢复可能同步派发窗口消息的配置。
    unsafe {
        if let Some(s) = state(hwnd) {
            s.context_active = false;
            s.dock.hold_open();
        }
    }
    dock::configure(hwnd);
    // SAFETY: 队列通知恢复宿主重排，不在菜单调用栈内同步改变 Z 序。
    unsafe {
        if let Some(s) = state(hwnd) {
            let _ = PostMessageW(Some(s.owner), MESSAGE, WPARAM(0), LPARAM(0));
        }
        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
    }
}
