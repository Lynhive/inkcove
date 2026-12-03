//! 管理桌面卡片管理窗口的状态、布局和输入。
use super::*;

/// 查询卡片目标坐标（或主窗口）所在显示器的工作区像素矩形与 DPI 缩放比。
fn monitor_work_area_for(owner: HWND, card_pt: Option<(i32, i32)>) -> (Rect, f32) {
    use windows::Win32::{
        Foundation::POINT,
        Graphics::Gdi::{
            GetMonitorInfoW, MonitorFromPoint, MonitorFromWindow, MONITORINFO,
            MONITOR_DEFAULTTONEAREST,
        },
        UI::HiDpi::GetDpiForWindow,
    };
    // SAFETY: MONITORINFO 按结构体大小初始化，句柄与输出缓冲区在调用期间有效。
    unsafe {
        let monitor = if let Some((x, y)) = card_pt {
            MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST)
        } else {
            MonitorFromWindow(owner, MONITOR_DEFAULTTONEAREST)
        };
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let work = if !monitor.is_invalid() && GetMonitorInfoW(monitor, &mut info).as_bool() {
            let r = info.rcWork;
            Rect::new(r.left as f32, r.top as f32, r.right as f32, r.bottom as f32)
        } else {
            Rect::new(0.0, 0.0, 1920.0, 1040.0)
        };
        let dpi = if !owner.is_invalid() {
            GetDpiForWindow(owner)
        } else {
            96
        };
        let scale = if dpi > 0 {
            (dpi as f32 / 96.0).clamp(0.75, 4.0)
        } else {
            1.0
        };
        (work, scale)
    }
}

/// 卡片管理器持有模态输入时，原生弹出菜单也可以正常使用。
fn transfer_menu(owner: HWND, importing: bool) -> u32 {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::UI::WindowsAndMessaging::*;
    let (first_label, second_label) = if importing {
        (
            mochi_i18n::text("app.desktop_cards.manager.menu.import_file"),
            mochi_i18n::text("app.desktop_cards.manager.menu.import_json"),
        )
    } else {
        (
            mochi_i18n::text("app.desktop_cards.manager.menu.export_file"),
            mochi_i18n::text("app.desktop_cards.manager.menu.copy_json"),
        )
    };
    let first_label: Vec<u16> = mochi_platform::utf16::wide_null(first_label);
    let second_label: Vec<u16> = mochi_platform::utf16::wide_null(second_label);
    // SAFETY: 菜单项文本已编码为以 NUL 结尾的 UTF-16 切片并在菜单生命周期内保持有效。
    unsafe {
        let Ok(menu) = CreatePopupMenu() else {
            return 0;
        };
        let _ = AppendMenuW(
            menu,
            MF_STRING,
            1,
            windows::core::PCWSTR(first_label.as_ptr()),
        );
        let _ = AppendMenuW(
            menu,
            MF_STRING,
            2,
            windows::core::PCWSTR(second_label.as_ptr()),
        );
        let mut point = POINT::default();
        let _ = GetCursorPos(&mut point);
        let selected = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            point.x,
            point.y,
            Some(0),
            owner,
            None,
        )
        .0 as u32;
        let _ = DestroyMenu(menu);
        selected
    }
}

impl App {
    pub fn desktop_icons_ready(&mut self) {
        self.desktop_take_target_results();
        self.invalidate_main();
    }
    pub(in crate::app) fn desktop_manager_active(&self) -> bool {
        self.desktop
            .panel
            .as_ref()
            .is_some_and(|p| !p.embedded || self.state.view == WorkspaceView::DesktopCards)
    }
    pub(in crate::app) fn desktop_manager_modal(&self) -> bool {
        self.desktop_manager_active()
            && self
                .desktop
                .panel
                .as_ref()
                .is_some_and(|p| !p.embedded || p.confirm_cancel || p.confirm_delete.is_some())
    }
    pub(in crate::app) fn desktop_manager_area(&self) -> Rect {
        if self.desktop.panel.as_ref().is_some_and(|p| p.embedded) {
            let chrome = Chrome::build(&self.state, self.renderer.viewport());
            chrome.tree.rect(chrome.editor)
        } else {
            self.renderer.viewport()
        }
    }
    pub(in crate::app) fn desktop_manager_input_active(&self) -> bool {
        self.desktop_manager_active()
            && !self.has_overlay_modal()
            && matches!(self.focus, Focus::Main | Focus::Dialog)
    }
    pub(in crate::app) fn desktop_manager_captures_pointer(&self, x: f32, y: f32) -> bool {
        self.desktop_manager_active()
            && !self.has_overlay_modal()
            && self.desktop.panel.as_ref().is_some_and(|p| {
                !p.embedded
                    || p.confirm_cancel
                    || p.confirm_delete.is_some()
                    || p.dragging()
                    || self.desktop_manager_area().contains(x, y)
            })
    }

    pub(in crate::app) fn open_desktop_manager(&mut self) {
        if !self.has_desktop_cards() {
            self.notify_pack_required(mochi_core::official_packs::OfficialPackId::DesktopCards);
            return;
        }
        if !self.commit_title() || !self.commit_table_cell() {
            return;
        }
        self.close_notifications();
        self.close_search();
        self.overlays.command = None;
        self.overlays.menu = None;
        if self.desktop.panel.is_some() {
            self.open_auxiliary_page(WorkspaceView::DesktopCards);
            self.focus = Focus::Main;
            self.desktop_sync_live_preview();
            self.invalidate_main();
            return;
        }
        let live = self.desktop_widget_live();
        let mut panel = ui::State::workspace(&self.desktop.config);
        let card_pt = panel
            .selected_card_ref()
            .map(|c| (c.x.saturating_add(32), c.y.saturating_add(32)));
        let (work_area, monitor_scale) =
            monitor_work_area_for(HWND(self.hwnd_raw as *mut _), card_pt);
        panel.work_area = work_area;
        panel.monitor_scale = monitor_scale;
        panel.preview_snapshot = self.desktop.snapshot.clone();
        panel.preview_live = live;
        panel.preview_dark = self.state.dark;
        panel.error = if self.desktop.root.is_none() {
            Some(mochi_i18n::text("app.desktop_cards.manager.workspace_required").into())
        } else if !self.desktop.loaded {
            Some(self.desktop.error.clone().unwrap_or_else(|| {
                mochi_i18n::text("app.desktop_cards.manager.layout_loading").into()
            }))
        } else {
            self.desktop.error.clone()
        };
        self.desktop.editing_base = Some(self.desktop.config.clone());
        self.desktop.panel = Some(panel);
        self.desktop_timer_state();
        self.open_auxiliary_page(WorkspaceView::DesktopCards);
        self.focus = Focus::Main;
        self.invalidate_main();
        if !self.desktop.loaded && self.desktop.job.is_none() {
            if let Some(root) = self.desktop.root.clone() {
                self.desktop_enqueue(runtime::Job::Load(root));
            }
        }
    }

    pub(in crate::app) fn desktop_sync_live_preview(&mut self) {
        if self.desktop.loaded || self.desktop.previewing_draft {
            self.desktop_sync_windows();
        }
    }

    pub(in crate::app) fn desktop_manager_click(&mut self, x: f32, y: f32) {
        self.focus = Focus::Main;
        if self.desktop.saving_editor {
            return;
        }
        if !self.desktop.loaded && self.desktop.job.is_some() {
            return;
        }
        let viewport = self.desktop_manager_area();
        let action = self.desktop.panel.as_mut().and_then(|p| {
            let l = p.layout(viewport);
            if p.pointer_down(&l, x, y) {
                None
            } else {
                p.click(&l, x, y)
            }
        });
        self.desktop_manager_action(action);
        self.desktop_sync_live_preview();
    }
    pub(in crate::app) fn desktop_manager_key(
        &mut self,
        key: u16,
        shift: bool,
        ctrl: bool,
        alt: bool,
    ) -> bool {
        if self.desktop.saving_editor {
            return true;
        }
        if self.desktop.panel.as_ref().is_some_and(|p| p.embedded)
            && (alt
                || (ctrl && !matches!(key, 0x41 | 0x43 | 0x58 | 0x56 | 0x53 | 0x5a | 0x59 | 0x44)))
        {
            return false;
        }
        if alt && key == 0x73 {
            let action = self
                .desktop
                .panel
                .as_mut()
                .and_then(|p| p.key(0x1b, false, false));
            self.desktop_manager_action(action);
            self.desktop_sync_live_preview();
            return true;
        }
        if ctrl && matches!(key, 0x43 | 0x58 | 0x56) {
            if let Some(panel) = self.desktop.panel.as_mut() {
                let max_input = if matches!(panel.focus_field, Some(ui::Field::Studio(_))) {
                    4096
                } else if matches!(panel.focus_field, Some(ui::Field::FolderPath)) {
                    model::MAX_SOURCE_CHARS
                } else if matches!(panel.focus_field, Some(ui::Field::GroupRule(_))) {
                    1024
                } else {
                    model::MAX_TITLE_CHARS
                };
                if let Some(field) = panel.focused_field_mut() {
                    match key {
                        0x43 | 0x58
                            if platform::copy_to_clipboard(field.buffer.selected_text())
                                && key == 0x58 =>
                        {
                            field.buffer.insert("");
                        }
                        0x43 | 0x58 => {}
                        0x56 => {
                            if let Some(value) = platform::read_clipboard_text() {
                                let value: String = value
                                    .chars()
                                    .filter(|c| !c.is_control())
                                    .take(max_input)
                                    .collect();
                                field.buffer.insert(&value);
                            }
                        }
                        _ => {}
                    }
                }
                panel.commit_focused_field();
            }
            self.desktop_sync_live_preview();
            return true;
        }
        let viewport = self.desktop_manager_area();
        let action = self.desktop.panel.as_mut().and_then(|p| {
            let action = p.key(key, shift, ctrl);
            if key == 0x09 {
                p.reveal_focused_control(viewport);
            }
            action
        });
        self.desktop_manager_action(action);
        self.desktop_sync_live_preview();
        true
    }
    pub(in crate::app) fn desktop_manager_pointer(&mut self, x: f32, y: f32) -> bool {
        let viewport = self.desktop_manager_area();
        let changed = self.desktop.panel.as_mut().is_some_and(|p| {
            let l = p.layout(viewport);
            p.pointer(&l, x, y)
        });
        if changed {
            self.desktop_sync_live_preview();
        }
        changed
    }
    pub(in crate::app) fn desktop_manager_wheel(&mut self, x: f32, y: f32, delta: i16) {
        let viewport = self.desktop_manager_area();
        if let Some(p) = self.desktop.panel.as_mut() {
            let l = p.layout(viewport);
            p.wheel(&l, x, y, delta as f32 / 120.0 * 60.0);
        }
        self.desktop_sync_live_preview();
    }
    pub(in crate::app) fn paint_desktop_manager(&mut self, palette: &Palette) {
        if !self.desktop_manager_active() {
            return;
        }
        // 设计工作台的组件库与实时预览数据在每次重画时同步，覆盖所有重建草稿的路径。
        if self.desktop.panel.is_some() {
            let components = self.desktop_components();
            let live = self.desktop_widget_live();
            let snapshot = self.desktop.snapshot.clone();
            let dark = self.state.dark;
            if let Some(panel) = self.desktop.panel.as_mut() {
                let card_pt = panel
                    .selected_card_ref()
                    .map(|c| (c.x.saturating_add(32), c.y.saturating_add(32)));
                let (work_area, monitor_scale) =
                    monitor_work_area_for(HWND(self.hwnd_raw as *mut _), card_pt);
                panel.work_area = work_area;
                panel.monitor_scale = monitor_scale;
                panel.components = components;
                panel.preview_snapshot = snapshot;
                panel.preview_live = live;
                panel.preview_dark = dark;
            }
        }
        let viewport = self.desktop_manager_area();
        desktop_window::shortcut_icon::watch(HWND(self.hwnd_raw as *mut _));
        let interactive = self.desktop_manager_input_active();
        if let Some(panel) = self.desktop.panel.as_mut() {
            if !interactive {
                panel.clear_pointer();
            }
            panel.icon_workspace = self.desktop.root.clone().unwrap_or_default();
            let layout = panel.layout(viewport);
            self.list.clear_carets();
            panel.paint(&mut self.list, &layout, viewport, palette);
        }
    }

    pub(super) fn desktop_manager_action(&mut self, action: Option<ui::Action>) {
        let Some(action) = action else {
            return;
        };
        if matches!(action, ui::Action::Cancel) {
            if let Some(panel) = self.desktop.panel.as_mut().filter(|p| p.embedded) {
                panel.reset_to_config(&self.desktop.config);
                self.desktop.editing_base = Some(self.desktop.config.clone());
            } else {
                self.desktop.panel = None;
            }
            self.focus = Focus::Main;
            self.desktop_sync_live_preview();
            return;
        }
        let can_import_before_load = matches!(action, ui::Action::Import)
            && self.desktop.root.is_some()
            && self.desktop.job.is_none();
        if !(self.desktop.loaded || can_import_before_load) {
            self.desktop_error(
                mochi_i18n::text("app.desktop_cards.manager.layout_not_ready").into(),
            );
            return;
        }
        let owner = HWND(self.hwnd_raw as *mut _);
        let keep_open = matches!(action, ui::Action::SaveKeepOpen(_))
            || self.desktop.panel.as_ref().is_some_and(|p| p.embedded);
        match action {
            ui::Action::PickItemColor { background, item } => {
                if let Some(panel) = self.desktop.panel.as_mut() {
                    if let Some(page) = panel.selected_page_mut() {
                        let current = if let Some(key) = &item {
                            page.item_styles.get(key).and_then(|s| {
                                if background {
                                    s.background
                                } else {
                                    s.foreground
                                }
                            })
                        } else if background {
                            page.presentation.item_background
                        } else {
                            page.presentation.item_foreground
                        };
                        let swap =
                            |rgb: u32| (rgb & 0xff00) | ((rgb >> 16) & 0xff) | ((rgb & 0xff) << 16);
                        use windows::Win32::UI::Controls::Dialogs::*;
                        let mut colors = [windows::Win32::Foundation::COLORREF(0xffffff); 16];
                        let mut picker = CHOOSECOLORW {
                            lStructSize: std::mem::size_of::<CHOOSECOLORW>() as u32,
                            hwndOwner: owner,
                            rgbResult: windows::Win32::Foundation::COLORREF(swap(
                                current.unwrap_or(if background { 0xffffff } else { 0x20242b }),
                            )),
                            lpCustColors: colors.as_mut_ptr(),
                            Flags: CC_FULLOPEN | CC_RGBINIT,
                            ..Default::default()
                        };
                        // SAFETY: CHOOSECOLORW 与 16 项自定义颜色数组在栈上初始化，生命周期覆盖模态对话框调用。
                        if unsafe { ChooseColorW(&mut picker).as_bool() } {
                            let color = Some(swap(picker.rgbResult.0));
                            if let Some(key) = item {
                                let style = page.item_styles.entry(key).or_default();
                                if background {
                                    style.background = color
                                } else {
                                    style.foreground = color
                                }
                            } else if background {
                                page.presentation.item_background = color
                            } else {
                                page.presentation.item_foreground = color
                            }
                            panel.dirty = true;
                        }
                    }
                }
            }

            ui::Action::PickFontColor
            | ui::Action::PickBackgroundColor
            | ui::Action::PickStudioColor(_) => {
                let component = matches!(action, ui::Action::PickStudioColor(_));
                let background = matches!(
                    action,
                    ui::Action::PickBackgroundColor | ui::Action::PickStudioColor(true)
                );
                use windows::Win32::UI::Controls::Dialogs::*;
                if let Some(panel) = self.desktop.panel.as_mut() {
                    let current = if component {
                        panel.studio_color(background)
                    } else {
                        panel.selected_card_ref().and_then(|c| {
                            if background {
                                c.appearance.background_color
                            } else {
                                c.appearance.font_color
                            }
                        })
                    }
                    .unwrap_or(0x20242b);
                    let swap =
                        |rgb: u32| (rgb & 0xff00) | ((rgb >> 16) & 0xff) | ((rgb & 0xff) << 16);
                    let mut colors = [windows::Win32::Foundation::COLORREF(0xffffff); 16];
                    let mut picker = CHOOSECOLORW {
                        lStructSize: std::mem::size_of::<CHOOSECOLORW>() as u32,
                        hwndOwner: owner,
                        rgbResult: windows::Win32::Foundation::COLORREF(swap(current)),
                        lpCustColors: colors.as_mut_ptr(),
                        Flags: CC_FULLOPEN | CC_RGBINIT,
                        ..Default::default()
                    };
                    // SAFETY: CHOOSECOLORW 与 16 项自定义颜色数组在栈上初始化，生命周期覆盖模态对话框调用。
                    if unsafe { ChooseColorW(&mut picker).as_bool() } {
                        if component {
                            panel.set_studio_color(background, swap(picker.rgbResult.0));
                        } else if let Some(card) = panel.selected_card_mut() {
                            if background {
                                card.appearance.background_color = Some(swap(picker.rgbResult.0));
                            } else {
                                card.appearance.font_color = Some(swap(picker.rgbResult.0));
                            }
                            panel.dirty = true;
                        }
                    }
                }
            }
            ui::Action::Save(mut config) | ui::Action::SaveKeepOpen(mut config) => {
                self.desktop.keep_editor_open = keep_open;
                // 草稿打开期间，用户仍可能拖动或隐藏桌面卡片。
                // 除非编辑器明确修改过，否则保留卡片当前的字段值。
                Self::merge_unmodified_live_cards(
                    &mut config.cards,
                    self.desktop.editing_base.as_ref(),
                    &self.desktop.config,
                );
                if let Err(e) = config.validate() {
                    self.desktop_error(e.to_string());
                    return;
                }
                if self.desktop.job.is_some() || !self.desktop.pending.is_empty() {
                    self.desktop_error(
                        mochi_i18n::text("app.desktop_cards.manager.card_updating").into(),
                    );
                    return;
                }
                if let Some(root) = self.desktop.root.clone() {
                    self.desktop.saving_editor = true;
                    self.desktop.save_at = None;
                    if let Some(p) = self.desktop.panel.as_mut() {
                        p.error = Some(
                            mochi_i18n::text("app.desktop_cards.manager.saving_applying").into(),
                        );
                    }
                    let job = if self.desktop.recovery {
                        runtime::Job::Recover(root, config, self.desktop.revision + 1)
                    } else {
                        runtime::Job::Save(root, config, self.desktop.revision + 1, true)
                    };
                    self.desktop_enqueue(job);
                }
            }
            ui::Action::Import => {
                if self.desktop.job.is_some() {
                    self.desktop_error(
                        mochi_i18n::text("app.desktop_cards.manager.action_in_progress").into(),
                    );
                    return;
                }
                let job = match transfer_menu(owner, true) {
                    1 => platform::pick_file(owner).map(|path| (Some(path), String::new())),
                    2 => match platform::read_clipboard_text() {
                        Some(text) if !text.trim().is_empty() => Some((None, text)),
                        _ => {
                            self.desktop_error(
                                mochi_i18n::text("app.desktop_cards.manager.clipboard_empty")
                                    .into(),
                            );
                            return;
                        }
                    },
                    _ => None,
                };
                if let Some((path, text)) = job {
                    if let Some(p) = self.desktop.panel.as_mut() {
                        p.commit_focused_field();
                        let draft = p.config.clone();
                        self.desktop.saving_editor = true;
                        p.error = Some(
                            mochi_i18n::text("app.desktop_cards.manager.importing_layout").into(),
                        );
                        self.desktop_enqueue(match path {
                            Some(path) => runtime::Job::Import(path, draft),
                            None => runtime::Job::ImportJson(text, draft),
                        });
                    }
                }
            }
            ui::Action::ExportAll | ui::Action::ExportCard(_) => {
                let Some(p) = self.desktop.panel.as_mut() else {
                    return;
                };
                p.commit_focused_field();
                let mut config = p.config.clone();
                if let ui::Action::ExportCard(id) = action {
                    config.cards.retain(|c| c.id == id);
                }
                match transfer_menu(owner, false) {
                    1 => {
                        if let Some(path) = platform::save_file(
                            owner,
                            mochi_i18n::text("app.desktop_cards.manager.export_filename"),
                        ) {
                            self.desktop_enqueue(runtime::Job::Export(path, config));
                        }
                    }
                    2 => match config.export_json() {
                        Ok(text) if platform::copy_to_clipboard(&text) => {}
                        Ok(_) => self.desktop_error(
                            mochi_i18n::text("app.desktop_cards.manager.copy_failed").into(),
                        ),
                        Err(error) => self.desktop_error(mochi_i18n::message(
                            "app.desktop_cards.manager.export_failed",
                            &[("error", error.to_string())],
                        )),
                    },
                    _ => {}
                }
            }
            ui::Action::ChooseFolder { card_id, page_id } => {
                if let Some(path) = platform::pick_folder(owner) {
                    if let Some(panel) = self.desktop.panel.as_mut() {
                        panel.set_folder_source(
                            &card_id,
                            &page_id,
                            path.to_string_lossy().into_owned(),
                        );
                    }
                }
            }
            ui::Action::ChooseSource { card_id, page_id } => {
                let module = self
                    .desktop
                    .panel
                    .as_ref()
                    .and_then(|p| p.config.cards.iter().find(|c| c.id == card_id))
                    .and_then(|c| c.pages.iter().find(|p| p.id == page_id))
                    .map_or(Module::Document, |p| p.module);
                self.open_object_picker(
                    super::super::object_picker_host::Purpose::DesktopSources {
                        card: card_id,
                        page: page_id,
                        module,
                        node: None,
                    },
                );
            }
            ui::Action::SaveComponent { name, nodes } => {
                self.desktop_save_component(&name, &nodes);
            }
            ui::Action::ChooseNodeSources {
                card_id,
                page_id,
                node_id,
            } => {
                // 只有文档、表格、画布、试卷能限定到具体对象；其他模块选对象即视为文档集合。
                let module = self
                    .desktop
                    .panel
                    .as_ref()
                    .and_then(|p| p.config.cards.iter().find(|c| c.id == card_id))
                    .and_then(|c| c.pages.iter().find(|p| p.id == page_id))
                    .and_then(|p| p.studio.nodes.iter().find(|n| n.id == node_id))
                    .and_then(|n| Module::from_wire(n.data_module()))
                    .filter(|m| {
                        matches!(
                            m,
                            Module::Document | Module::Base | Module::Canvas | Module::Exam
                        )
                    })
                    .unwrap_or(Module::Document);
                self.open_object_picker(
                    super::super::object_picker_host::Purpose::DesktopSources {
                        card: card_id,
                        page: page_id,
                        module,
                        node: Some(node_id),
                    },
                );
            }

            ui::Action::LocateCard(id) => {
                let draft = self
                    .desktop
                    .panel
                    .as_ref()
                    .and_then(|p| p.config.cards.iter().find(|c| c.id == id))
                    .map(|c| {
                        (
                            c.x,
                            c.y,
                            c.width,
                            c.height,
                            c.appearance.edge_dock,
                            c.appearance.pinned,
                        )
                    });
                if self
                    .desktop
                    .config
                    .cards
                    .iter()
                    .any(|c| c.id == id && c.enabled)
                    && !self.desktop.paused
                {
                    self.desktop.windows.locate_with_draft(&id, draft);
                } else {
                    self.desktop_error(
                        mochi_i18n::text("app.desktop_cards.manager.locate_requires_visible")
                            .into(),
                    );
                }
            }
            ui::Action::OpenModule { module, .. } => {
                self.desktop_open_module(module);
                self.desktop.panel = None;
                self.desktop_sync_live_preview();
            }
            ui::Action::Cancel => {}
        }
    }
}
