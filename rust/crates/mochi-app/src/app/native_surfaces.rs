//! 应用侧对 [`crate::native_surface_host::NativeSurfaceHost`] 的挂载、自绘回放与输入分发。

use mochi_ui_kit::{
    SurfaceCursor, SurfaceEvent, SurfaceHostAction, SurfaceModifiers, SurfacePaintRequest,
    SurfacePointerButton, SurfaceSlotKind, SurfaceSlotSpec,
};

use super::*;
use crate::native_surface_host::NativeSurfaceHost;
use crate::ui::surface_bridge::{
    from_surface_rect, replay_surface_draw_list, to_surface_palette, to_surface_rect,
};

pub(super) struct PaintedSurface {
    pub plugin_id: String,
    pub slot_id: String,
    pub area: Rect,
    pub cursor: SurfaceCursor,
}

#[derive(Default)]
pub(super) struct SurfaceState {
    pub host: Option<NativeSurfaceHost>,
    pub painted: Vec<PaintedSurface>,
    pub active_focus: Option<(String, String)>,
}

impl SurfaceState {
    fn reload(
        &mut self,
        settings: Arc<SettingsService>,
        workspace_root: Option<PathBuf>,
        disabled: bool,
    ) {
        // Drop the old host before updating its workspace or loading any replacement.
        // Previously mounted code must never receive callbacks for a new workspace.
        *self = Self::default();
        if disabled {
            return;
        }
        let mut host = NativeSurfaceHost::new(Arc::clone(&settings));
        host.set_workspace_root(workspace_root);
        for path in mochi_core::official_packs::validated_native_pack_paths(&settings) {
            let _ = host.load_dll(&path);
        }
        self.host = Some(host);
    }
}

impl App {
    pub(super) fn reload_native_surface_dlls(&mut self) {
        let workspace_root = self.shell.workspace().map(|ws| ws.root.clone());
        self.plugins.surfaces.reload(
            Arc::clone(&self.settings),
            workspace_root,
            std::env::var_os("MOCHI_DISABLE_PLUGINS").is_some(),
        );
    }

    pub(super) fn clear_painted_native_surfaces(&mut self) {
        self.plugins.surfaces.painted.clear();
    }

    pub(super) fn native_navigation_slots(&self) -> Vec<(String, SurfaceSlotSpec)> {
        self.plugins
            .surfaces
            .host
            .as_ref()
            .map(|h| h.slots_of_kind(SurfaceSlotKind::NavigationPage))
            .unwrap_or_default()
    }

    pub(super) fn combined_navigation_plugin_entries(&self) -> Vec<(String, String)> {
        let mut entries = self
            .plugin_slots()
            .into_iter()
            .filter(|slot| slot.contribution.slot == mochi_core::plugins::PluginSlot::Navigation)
            .map(|slot| (slot.plugin.manifest.id, slot.contribution.title))
            .collect::<Vec<_>>();
        for (id, spec) in self.native_navigation_slots() {
            if !entries.iter().any(|(existing, _)| existing == &id) {
                entries.push((id, spec.title));
            }
        }
        entries
    }

    /// 若 `plugin_id` 是已加载的原生自绘扩展，直接在 `area` 中回放其 `DrawList` 并返回 `true`。
    pub(super) fn paint_native_surface_page(
        &mut self,
        plugin_id: &str,
        area: Rect,
        p: &Palette,
    ) -> bool {
        let Some(slot_id) = self.plugins.surfaces.host.as_ref().and_then(|h| {
            h.slots_of_kind(SurfaceSlotKind::NavigationPage)
                .into_iter()
                .find(|(id, _)| id == plugin_id)
                .map(|(_, spec)| spec.slot_id)
        }) else {
            return false;
        };
        self.paint_native_surface_slot(plugin_id, &slot_id, area, p)
    }

    pub(super) fn paint_native_surface_slot(
        &mut self,
        plugin_id: &str,
        slot_id: &str,
        area: Rect,
        p: &Palette,
    ) -> bool {
        if area.is_empty() {
            return false;
        }
        let focused = self
            .plugins
            .surfaces
            .active_focus
            .as_ref()
            .is_some_and(|(pid, sid)| pid == plugin_id && sid == slot_id);
        let now_ms = mochi_core::jstime::now_millis();
        let req = SurfacePaintRequest {
            viewport: to_surface_rect(area),
            palette: to_surface_palette(p),
            focused,
            now_ms,
        };
        let Some(host) = self.plugins.surfaces.host.as_mut() else {
            return false;
        };
        let Some(frame) = host.paint(plugin_id, slot_id, &req) else {
            return false;
        };
        replay_surface_draw_list(&mut self.list, area, &frame.draw);
        if let Some(ime) = frame.ime_rect {
            self.list.caret(from_surface_rect(ime), p.accent);
        }
        self.plugins.surfaces.painted.push(PaintedSurface {
            plugin_id: plugin_id.to_owned(),
            slot_id: slot_id.to_owned(),
            area,
            cursor: frame.cursor,
        });
        true
    }

    pub(super) fn native_surface_click(&mut self, x: f32, y: f32, right_button: bool) -> bool {
        let Some(hit) = self
            .plugins
            .surfaces
            .painted
            .iter()
            .rev()
            .find(|s| s.area.contains(x, y))
        else {
            return false;
        };
        let (plugin_id, slot_id) = (hit.plugin_id.clone(), hit.slot_id.clone());
        self.plugins.surfaces.active_focus = Some((plugin_id.clone(), slot_id.clone()));
        let event = SurfaceEvent::PointerDown {
            x,
            y,
            button: if right_button {
                SurfacePointerButton::Right
            } else {
                SurfacePointerButton::Left
            },
            modifiers: SurfaceModifiers::default(),
        };
        let actions = self
            .plugins
            .surfaces
            .host
            .as_mut()
            .map(|h| h.dispatch_event(&plugin_id, &slot_id, &event))
            .unwrap_or_default();
        self.apply_native_surface_actions(actions);
        true
    }

    pub(super) fn native_surface_wheel(&mut self, x: f32, y: f32, delta_y: f32) -> bool {
        let Some(hit) = self
            .plugins
            .surfaces
            .painted
            .iter()
            .rev()
            .find(|s| s.area.contains(x, y))
        else {
            return false;
        };
        let (plugin_id, slot_id) = (hit.plugin_id.clone(), hit.slot_id.clone());
        let event = SurfaceEvent::PointerWheel {
            x,
            y,
            delta_y,
            modifiers: SurfaceModifiers::default(),
        };
        let actions = self
            .plugins
            .surfaces
            .host
            .as_mut()
            .map(|h| h.dispatch_event(&plugin_id, &slot_id, &event))
            .unwrap_or_default();
        self.apply_native_surface_actions(actions);
        true
    }

    pub(super) fn apply_native_surface_actions(&mut self, actions: Vec<SurfaceHostAction>) {
        let mut need_redraw = false;
        for action in actions {
            match action {
                SurfaceHostAction::RequestRedraw => need_redraw = true,
                SurfaceHostAction::FocusSurface => need_redraw = true,
                SurfaceHostAction::BlurSurface => {
                    self.plugins.surfaces.active_focus = None;
                    need_redraw = true;
                }
                SurfaceHostAction::SetCursor { .. } | SurfaceHostAction::SetImeRect { .. } => {
                    need_redraw = true;
                }
                SurfaceHostAction::OpenWorkspacePath { path } => {
                    self.open_file_from_ui(Path::new(&path));
                    need_redraw = true;
                }
                SurfaceHostAction::OpenExternalUrl { url } => {
                    let _ = platform::open_external(&url);
                }
                SurfaceHostAction::Notify { message } => {
                    self.show_global_error_in(crate::ui::notifications::Category::System, message);
                    need_redraw = true;
                }
                SurfaceHostAction::ExecuteCommand { id } => {
                    if let Some(cmd) = super::plugin_runtime::builtin_action_by_id(&id) {
                        self.run_command_action_unhooked(cmd);
                        need_redraw = true;
                    }
                }
            }
        }
        if need_redraw {
            self.invalidate_main();
        }
    }
}

#[cfg(test)]
mod tests;
