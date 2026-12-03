use super::*;
use mochi_ui_kit::abi::{HostHandle, NativeSurfaceExtension};
use mochi_ui_kit::{NativeSurfaceManifest, SurfaceFrameOutput};

const WORKSPACE_EVENT_KEY: &str = "test.nativeSurface.workspaceEvent";

struct WorkspaceProbe;

impl NativeSurfaceExtension for WorkspaceProbe {
    fn create(_host: HostHandle) -> Self {
        Self
    }

    fn manifest(&self) -> NativeSurfaceManifest {
        NativeSurfaceManifest {
            id: "workspace-probe".into(),
            name: "Workspace Probe".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            slots: vec![SurfaceSlotSpec {
                slot_id: "page".into(),
                kind: SurfaceSlotKind::NavigationPage,
                title: "Probe".into(),
                icon: "File".into(),
            }],
        }
    }

    fn paint(
        &mut self,
        _slot_id: &str,
        _req: &SurfacePaintRequest,
        _host: &HostHandle,
    ) -> SurfaceFrameOutput {
        SurfaceFrameOutput::default()
    }

    fn on_event(
        &mut self,
        _slot_id: &str,
        event: &SurfaceEvent,
        host: &HostHandle,
    ) -> Vec<SurfaceHostAction> {
        if matches!(event, SurfaceEvent::WorkspaceChanged { .. }) {
            assert!(host.set_setting(WORKSPACE_EVENT_KEY, "received"));
        }
        Vec::new()
    }
}

fn mounted_probe(settings: Arc<SettingsService>) -> SurfaceState {
    let mut host = NativeSurfaceHost::new(settings);
    host.register_in_process::<WorkspaceProbe>();
    SurfaceState {
        host: Some(host),
        painted: vec![PaintedSurface {
            plugin_id: "workspace-probe".into(),
            slot_id: "page".into(),
            area: Rect::from_size(0.0, 0.0, 100.0, 100.0),
            cursor: SurfaceCursor::Hand,
        }],
        active_focus: Some(("workspace-probe".into(), "page".into())),
    }
}

#[test]
fn disabled_reload_unloads_existing_surfaces_and_clears_interaction_state() {
    let fixture = crate::test_support::SettingsFixture::new();
    let settings = fixture.service();
    let mut surfaces = mounted_probe(Arc::clone(&settings));

    surfaces.reload(
        Arc::clone(&settings),
        Some(PathBuf::from("new-workspace")),
        true,
    );

    assert!(surfaces.host.is_none());
    assert!(surfaces.painted.is_empty());
    assert!(surfaces.active_focus.is_none());
    assert!(settings.get(WORKSPACE_EVENT_KEY).is_none());
}

#[test]
fn workspace_reload_drops_old_host_before_workspace_callback_and_ignores_workspace_dlls() {
    let fixture = crate::test_support::SettingsFixture::new();
    let settings = fixture.service();
    mochi_core::official_packs::write_installed_packs(
        &settings,
        mochi_core::official_packs::InstalledPacks::EMPTY,
    );
    let workspace = settings.file_path().parent().unwrap().join("workspace");
    let plugin_dir = workspace.join(".mochi/native-surfaces");
    std::fs::create_dir_all(&plugin_dir).unwrap();
    std::fs::write(plugin_dir.join("ignored.dll"), b"inert surface fixture").unwrap();
    let mut surfaces = mounted_probe(Arc::clone(&settings));

    surfaces.reload(Arc::clone(&settings), Some(workspace), false);

    let host = surfaces.host.as_ref().expect("enabled surface host");
    assert!(!host.is_loaded("workspace-probe"));
    assert!(host
        .slots_of_kind(SurfaceSlotKind::NavigationPage)
        .is_empty());
    assert!(surfaces.painted.is_empty());
    assert!(surfaces.active_focus.is_none());
    assert!(settings.get(WORKSPACE_EVENT_KEY).is_none());
}
