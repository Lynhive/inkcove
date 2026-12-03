//! 把 `App` 的实时布局、焦点、文档正文与弹窗投影为 Windows UI Automation 快照。
use super::*;
use crate::platform::accessibility::{AccessibilitySnapshot, RegionKind, RegionSnapshot};
use windows::Win32::Foundation::{LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::UI::Accessibility::{
    UIA_DocumentControlTypeId, UIA_EditControlTypeId, UIA_PaneControlTypeId,
    UIA_StatusBarControlTypeId, UIA_TreeControlTypeId, UIA_WindowControlTypeId,
};

const MAX_UIA_VALUE_CHARS: usize = 32_768;

fn clip_uia_text(text: &str) -> String {
    mochi_core::text_util::truncate_with_ellipsis(text, MAX_UIA_VALUE_CHARS, "…")
}

fn dip_rect_to_screen(hwnd: HWND, rect: Rect, dpi: f32) -> [f64; 4] {
    let scale = (dpi / 96.0).max(1.0) as f64;
    let left_px = (rect.left as f64 * scale).round() as i32;
    let top_px = (rect.top as f64 * scale).round() as i32;
    let width_px = (rect.width().max(0.0) as f64 * scale).round();
    let height_px = (rect.height().max(0.0) as f64 * scale).round();
    let mut origin = POINT {
        x: left_px,
        y: top_px,
    };
    if !hwnd.is_invalid() {
        // SAFETY: `hwnd` 有效且 `origin` 为栈上可写 `POINT`。
        let _ = unsafe { ClientToScreen(hwnd, &mut origin) };
    }
    [origin.x as f64, origin.y as f64, width_px, height_px]
}

fn workspace_view_label(view: WorkspaceView) -> &'static str {
    match view {
        WorkspaceView::Editor => "Editor",
        WorkspaceView::Home => "Home",
        WorkspaceView::Recent => "Recent",
        WorkspaceView::Templates => "Templates",
        WorkspaceView::Marketplace => "Marketplace",
        WorkspaceView::DesktopCards => "Desktop Cards",
        WorkspaceView::Plugin => "Plugin",
        WorkspaceView::AgentConfig => "Agents",
        WorkspaceView::AiMemory => "AI Memory",
        WorkspaceView::Automations => "Automations",
        WorkspaceView::Peers => "Peers",
        WorkspaceView::Schedule => "Schedule",
        WorkspaceView::MochiAi => "Inkcove AI",
        WorkspaceView::QuickNote => "Quick Note",
        WorkspaceView::Inbox => "Inbox",
        WorkspaceView::Graph => "Knowledge Graph",
    }
}

impl App {
    /// 响应 Win32 `WM_GETOBJECT`：为读屏软件、语音控制与放大镜提供 UIA 根节点。
    pub fn handle_wm_getobject(
        &mut self,
        hwnd: HWND,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> Option<LRESULT> {
        let initial = self.build_accessibility_snapshot(hwnd);
        self.accessibility
            .handle_wm_getobject(hwnd, wparam, lparam, || initial)
    }

    /// 仅当系统存在活动的 UIA 辅助客户端时刷新快照并派发无障碍事件。
    pub fn sync_accessibility(&mut self, hwnd: HWND) {
        if !self.accessibility.is_active() {
            return;
        }
        let snapshot = self.build_accessibility_snapshot(hwnd);
        self.accessibility.update(hwnd, || snapshot);
    }

    /// 窗口销毁前断开 UIA 提供程序。
    pub fn shutdown_accessibility(&mut self) {
        self.accessibility.disconnect();
    }

    fn focused_accessibility_region(&self) -> RegionKind {
        if self.overlays.dialog.is_some() {
            return RegionKind::Dialog;
        }
        match self.focus {
            Focus::NavNewLibrary => RegionKind::Navigation,
            Focus::SidebarSearch | Focus::SidebarEditor => RegionKind::Sidebar,
            Focus::AiInput | Focus::AiMessageQuery | Focus::AiSessionQuery => RegionKind::Assistant,
            _ if self.state.view == WorkspaceView::MochiAi => RegionKind::Assistant,
            _ => RegionKind::Main,
        }
    }

    fn build_accessibility_snapshot(&mut self, hwnd: HWND) -> AccessibilitySnapshot {
        let dpi = if hwnd.is_invalid() {
            96.0
        } else {
            platform::dpi_for_window(hwnd) as f32
        };
        let viewport = self.renderer.viewport();
        let chrome = self.build_chrome();
        let window_bounds = dip_rect_to_screen(hwnd, viewport, dpi);
        let workspace_label = self
            .state
            .workspace_name
            .as_deref()
            .filter(|s| !s.is_empty());
        let window_name = match workspace_label {
            Some(ws) => format!("{} — {ws}", mochi_i18n::text("common.app.name")),
            None => mochi_i18n::text("common.app.name").to_owned(),
        };

        let mut regions = Vec::with_capacity(6);
        let view_name = workspace_view_label(self.state.view);

        if !chrome.tree.is_hidden(chrome.navigation) {
            regions.push(RegionSnapshot {
                kind: RegionKind::Navigation,
                automation_id: "inkcove.navigation",
                name: format!("Navigation · {view_name}"),
                localized_control_type: "navigation".into(),
                control_type: UIA_PaneControlTypeId.0,
                bounds: dip_rect_to_screen(hwnd, chrome.tree.rect(chrome.navigation), dpi),
                value: Some(view_name.to_owned()),
                read_only: true,
                focusable: true,
                live_setting: 0,
            });
        }

        if !chrome.tree.is_hidden(chrome.sidebar) {
            let selected = self
                .shell
                .active()
                .and_then(|tab| tab.path())
                .and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| view_name.to_owned());
            regions.push(RegionSnapshot {
                kind: RegionKind::Sidebar,
                automation_id: "inkcove.sidebar",
                name: format!("Sidebar · {selected}"),
                localized_control_type: "tree".into(),
                control_type: UIA_TreeControlTypeId.0,
                bounds: dip_rect_to_screen(hwnd, chrome.tree.rect(chrome.sidebar), dpi),
                value: Some(selected),
                read_only: true,
                focusable: true,
                live_setting: 0,
            });
        }

        let main_rect = chrome.tree.rect(chrome.editor);
        let active_tab = self.shell.active();
        let active_buffer = active_tab.and_then(|tab| tab.buffer());
        let main_title = active_tab
            .and_then(|tab| tab.path())
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| view_name.to_owned());
        let main_value = active_buffer.map(|buf| clip_uia_text(buf.text()));
        let main_control_type = if active_buffer.is_some() && self.editor_engaged {
            UIA_EditControlTypeId.0
        } else {
            UIA_DocumentControlTypeId.0
        };
        regions.push(RegionSnapshot {
            kind: RegionKind::Main,
            automation_id: "inkcove.main",
            name: main_title,
            localized_control_type: if active_buffer.is_some() {
                "document".into()
            } else {
                "pane".into()
            },
            control_type: main_control_type,
            bounds: dip_rect_to_screen(hwnd, main_rect, dpi),
            value: main_value,
            read_only: active_buffer.is_none(),
            focusable: true,
            live_setting: 0,
        });

        let assistant_visible = self.state.view == WorkspaceView::MochiAi
            || (!chrome.tree.is_hidden(chrome.right_sidebar)
                && self.state.right_panel == RightPanel::Assistant);
        if assistant_visible {
            let assistant_rect = if self.state.view == WorkspaceView::MochiAi {
                main_rect
            } else {
                chrome.tree.rect(chrome.right_sidebar)
            };
            let latest_reply = self
                .ai
                .panel
                .active
                .as_ref()
                .and_then(|conv| conv.messages.last())
                .map(|msg| clip_uia_text(msg.content()))
                .filter(|s| !s.is_empty())
                .or_else(|| (!self.ai.panel.error.is_empty()).then(|| self.ai.panel.error.clone()));
            regions.push(RegionSnapshot {
                kind: RegionKind::Assistant,
                automation_id: "inkcove.assistant",
                name: "Inkcove AI".into(),
                localized_control_type: "assistant".into(),
                control_type: UIA_PaneControlTypeId.0,
                bounds: dip_rect_to_screen(hwnd, assistant_rect, dpi),
                value: latest_reply,
                read_only: false,
                focusable: true,
                live_setting: 1,
            });
        }

        if !chrome.tree.is_hidden(chrome.status_bar) {
            let status_value = if !self.status_bar.toast.message.is_empty() {
                format!(
                    "{} · {}",
                    self.status_bar.toast.message, self.state.status_text
                )
            } else {
                self.state.status_text.clone()
            };
            regions.push(RegionSnapshot {
                kind: RegionKind::StatusBar,
                automation_id: "inkcove.statusBar",
                name: "Status Bar".into(),
                localized_control_type: "status bar".into(),
                control_type: UIA_StatusBarControlTypeId.0,
                bounds: dip_rect_to_screen(hwnd, chrome.tree.rect(chrome.status_bar), dpi),
                value: Some(status_value),
                read_only: true,
                focusable: false,
                live_setting: 1,
            });
        }

        if let Some(dialog) = &self.overlays.dialog {
            let mut body = dialog.description.clone();
            if !dialog.error.is_empty() {
                if !body.is_empty() {
                    body.push('\n');
                }
                body.push_str(&dialog.error);
            }
            regions.push(RegionSnapshot {
                kind: RegionKind::Dialog,
                automation_id: "inkcove.dialog",
                name: dialog.title.clone(),
                localized_control_type: "dialog".into(),
                control_type: UIA_WindowControlTypeId.0,
                bounds: window_bounds,
                value: Some(body),
                read_only: dialog.field.is_none(),
                focusable: true,
                live_setting: 2,
            });
        }

        AccessibilitySnapshot {
            window_name,
            window_bounds,
            focused: Some(self.focused_accessibility_region()),
            regions,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_tracks_regions_and_shifts_focus_to_open_dialog() {
        let fixture = crate::test_support::SettingsFixture::new();
        let mut app = App::with_settings(fixture.service()).unwrap();
        let snap = app.build_accessibility_snapshot(HWND::default());
        assert!(!snap.window_name.is_empty());
        assert!(snap.regions.iter().any(|r| r.kind == RegionKind::Main));
        assert_eq!(snap.focused, Some(RegionKind::Main));

        app.overlays.dialog = Some(Dialog {
            title: "Confirm Action".into(),
            description: "Proceed with authorization?".into(),
            field: None,
            fields: Vec::new(),
            active_field: 0,
            error: String::new(),
            note: None,
            buttons: Vec::new(),
            dismiss: DialogAction::Dismiss,
            hover: None,
        });
        let snap_dialog = app.build_accessibility_snapshot(HWND::default());
        assert_eq!(snap_dialog.focused, Some(RegionKind::Dialog));
        let dlg = snap_dialog
            .regions
            .iter()
            .find(|r| r.kind == RegionKind::Dialog)
            .expect("dialog region");
        assert_eq!(dlg.name, "Confirm Action");
        assert_eq!(dlg.value.as_deref(), Some("Proceed with authorization?"));
    }
}
