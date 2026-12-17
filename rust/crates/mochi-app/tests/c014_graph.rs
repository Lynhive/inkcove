//! C-014: the Knowledge Graph page is built from real workspace files/links and
//! its renderer's nodes and controls respond to the normal pointer/wheel path.

use std::sync::Mutex;

use mochi_app::platform_macos::tabs::{MainView, PageKind};
use mochi_app::platform_macos::Runtime;
use mochi_app::ui::workspace_graph::Hit;

static SERIAL: Mutex<()> = Mutex::new(());

fn graph_runtime() -> (Runtime, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("A.md"),
        "# A\n\n#project #project #123\n\n[[B]] and [C](C.md)\n",
    )
    .unwrap();
    std::fs::write(dir.path().join("B.md"), "# B\n\n[[A]]\n").unwrap();
    std::fs::write(dir.path().join("C.md"), "# C\n\nno links here\n").unwrap();
    std::fs::write(dir.path().join("D.md"), "# D\n\nreally isolated\n").unwrap();
    std::fs::write(dir.path().join("Ignored.txt"), "not a graph node").unwrap();
    std::env::set_var("INKCOVE_MACOS_STATE", dir.path().join("state.json"));
    let mut rt = Runtime::new(mochi_app::platform_macos::state::Session::new().unwrap());
    rt.open_workspace(dir.path());
    rt.open_page(PageKind::Graph);
    rt.dirty = true;
    assert!(rt.ensure_frame(1000.0, 700.0, 1.0));
    (rt, dir)
}

fn center(rect: mochi_app::ui::layout::Rect) -> (f32, f32) {
    ((rect.left + rect.right) * 0.5, (rect.top + rect.bottom) * 0.5)
}

fn hit_center(rt: &Runtime, mut predicate: impl FnMut(&Hit) -> bool) -> (f32, f32) {
    let (rect, _) = rt
        .workspace_graph
        .hits
        .iter()
        .find(|(_, hit)| predicate(hit))
        .expect("rendered graph hit");
    center(*rect)
}

#[test]
fn graph_page_is_built_from_real_files_and_links() {
    let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let (rt, _dir) = graph_runtime();
    let g = &rt.workspace_graph;
    assert!(g.loaded);
    assert_eq!(g.nodes.len(), 4, "only .md workspace documents become nodes (txt ignored)");
    let mut titles: Vec<_> = g.nodes.iter().map(|n| n.title.as_str()).collect();
    titles.sort_unstable();
    assert_eq!(titles, ["A", "B", "C", "D"]);
    assert_eq!(g.libraries.len(), 1);
    assert!(!g.edges.is_empty(), "real links produce edges");
    let a = g.nodes.iter().find(|n| n.title == "A").unwrap();
    let c = g.nodes.iter().find(|n| n.title == "D").unwrap();
    assert!(a.link_count >= 1, "linked note has real degree");
    assert_eq!(a.tags, ["project"], "inline tags are read like the source graph");
    assert_eq!(g.tags, ["project"], "tag facet is ranked/deduped, numeric noise ignored");
    assert!(g.hits.iter().any(|(_, hit)| matches!(hit, Hit::TagFilter(Some(0)))));
    assert_eq!(c.link_count, 0, "unlinked note is isolated");
    assert!(g.canvas_rect.width() > 200.0, "graph renderer laid out its canvas");
    assert!(!g.hits.is_empty());
}

#[test]
fn graph_node_click_opens_that_document() {
    let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let (mut rt, dir) = graph_runtime();
    let index = rt
        .workspace_graph
        .nodes
        .iter()
        .position(|n| n.title == "A")
        .unwrap();
    let (x, y) = hit_center(&rt, |hit| matches!(hit, Hit::Node(idx) if *idx == index));
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    assert_eq!(rt.main_view, MainView::Editor);
    assert_eq!(
        rt.active_tab().unwrap().path.canonicalize().unwrap(),
        dir.path().join("A.md").canonicalize().unwrap()
    );
}

#[test]
fn graph_shift_click_selects_a_node_without_navigating() {
    let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let (mut rt, _dir) = graph_runtime();
    let index = rt
        .workspace_graph
        .nodes
        .iter()
        .position(|n| n.title == "B")
        .unwrap();
    let (x, y) = hit_center(&rt, |hit| matches!(hit, Hit::Node(i) if *i == index));
    rt.graph_shift_down = true;
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    assert_eq!(rt.main_view, MainView::Page(PageKind::Graph));
    assert!(rt.workspace_graph.selected.contains(&index));
    assert!(rt.ensure_frame(1000.0, 700.0, 1.0));
    assert!(rt.workspace_graph.hits.iter().any(|(_, hit)| matches!(hit, Hit::ClearSelection)));
    rt.graph_shift_down = false;
}

#[test]
fn graph_controls_zoom_filter_fit_refresh_pan_through_real_pointer() {
    let _guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let (mut rt, _dir) = graph_runtime();
    let zoom_before = rt.workspace_graph.zoom;
    let (x, y) = hit_center(&rt, |hit| matches!(hit, Hit::ZoomIn));
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    assert!(rt.workspace_graph.zoom > zoom_before + 0.01, "zoom-in button changes scale");
    assert_eq!(rt.main_view, MainView::Page(PageKind::Graph));

    // The new scale needs a frame before its hit rectangles can be used again.
    assert!(rt.ensure_frame(1000.0, 700.0, 1.0));
    let visible_before = rt.workspace_graph.visible_mask().iter().filter(|v| **v).count();
    let (x, y) = hit_center(&rt, |hit| matches!(hit, Hit::ToggleIsolated));
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    assert!(rt.workspace_graph.only_isolated);
    let visible_after = rt.workspace_graph.visible_mask().iter().filter(|v| **v).count();
    assert!(visible_after < visible_before, "isolated filter leaves only unlinked notes");

    assert!(rt.ensure_frame(1000.0, 700.0, 1.0));
    let (x, y) = hit_center(&rt, |hit| matches!(hit, Hit::ZoomFit));
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    assert!(!rt.workspace_graph.needs_auto_fit);

    // Empty canvas drag pans (in normal, non-box mode) and does not open a file.
    assert!(rt.ensure_frame(1000.0, 700.0, 1.0));
    let before = (rt.workspace_graph.pan_x, rt.workspace_graph.pan_y);
    let canvas = rt.workspace_graph.canvas_rect;
    let (px, py) = (canvas.left + 22.0, canvas.bottom - 22.0);
    rt.pointer_down(px, py);
    rt.pointer_drag(px + 30.0, py + 16.0);
    rt.pointer_up(px + 30.0, py + 16.0);
    assert!(
        (rt.workspace_graph.pan_x - before.0 - 30.0).abs() < 0.1,
        "pan follows the pointer on the real graph canvas"
    );
    assert_eq!(rt.main_view, MainView::Page(PageKind::Graph));
}
