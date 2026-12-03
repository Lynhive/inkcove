use super::*;
use mochi_core::desktop_cards::{ItemStyle, Module};
fn spec(id: &str) -> Spec {
    Spec {
        id: id.into(),
        title: id.into(),
        x: 30,
        y: 40,
        width: 400,
        height: 400,
        locked: false,
        dark: false,
        embedded: false,
        appearance: Default::default(),
    }
}

#[test]
fn desktop_idle_chat_and_locked_cards_have_no_live_polling_and_remove_input_watchers() {
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let mut manager = Manager::default();
    let mut card = spec("idle-wake");
    card.locked = true;
    let mut view = View {
        module: Some(Module::Ai),
        ..Default::default()
    };
    manager.sync(HWND::default(), vec![(card.clone(), view.clone())]);
    let hwnd = manager.windows[&card.id];
    view.live.now = 1234;
    view.live.timer = "19:59".into();
    view.live.running = true;
    let before_sync = unsafe { state(hwnd).unwrap().invalidations };
    manager.sync(HWND::default(), vec![(card.clone(), view.clone())]);
    unsafe {
        assert_eq!(
            state(hwnd).unwrap().invalidations,
            before_sync,
            "unrelated clock and timer data must not repaint chat"
        );
    }
    unsafe {
        assert!(state(hwnd).unwrap().composer.is_some());
        assert_eq!(state(hwnd).unwrap().live_timer_period, 0);
        assert_eq!(state(hwnd).unwrap().dock.timer_period, 0);
        assert!(wake::watched(hwnd));
        let count = state(hwnd).unwrap().invalidations;
        SendMessageW(hwnd, WM_TIMER, Some(WPARAM(LIVE_TIMER)), Some(LPARAM(0)));
        assert_eq!(state(hwnd).unwrap().invalidations, count);
        assert_eq!(state(hwnd).unwrap().live_timer_period, 0);
    }
    view.live.streaming = true;
    manager.sync(HWND::default(), vec![(card.clone(), view.clone())]);
    unsafe {
        assert!((USER_TIMER_MINIMUM..=120).contains(&state(hwnd).unwrap().live_timer_period));
    }
    view.live.streaming = false;
    card.locked = false;
    manager.sync(HWND::default(), vec![(card.clone(), view)]);
    unsafe {
        assert_eq!(state(hwnd).unwrap().live_timer_period, 0);
    }
    assert!(!wake::watched(hwnd));
    manager.sync(HWND::default(), vec![]);
    assert!(!wake::watched(hwnd));
}

#[test]
fn desktop_spotlight_expiry_returns_to_idle_without_repainting_unchanged_ticks() {
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let mut manager = Manager::default();
    let card = spec("spotlight-idle");
    manager.sync(HWND::default(), vec![(card.clone(), View::default())]);
    let hwnd = manager.windows[&card.id];
    unsafe {
        let s = state(hwnd).unwrap();
        s.spotlight_until = Some(std::time::Instant::now() - std::time::Duration::from_millis(1));
        let before = s.invalidations;
        SendMessageW(hwnd, WM_TIMER, Some(WPARAM(LIVE_TIMER)), Some(LPARAM(0)));
        assert_eq!(state(hwnd).unwrap().invalidations, before + 1);
        assert!(state(hwnd).unwrap().spotlight_until.is_none());
        assert_eq!(state(hwnd).unwrap().live_timer_period, 0);
        SendMessageW(hwnd, WM_TIMER, Some(WPARAM(LIVE_TIMER)), Some(LPARAM(0)));
        assert_eq!(state(hwnd).unwrap().invalidations, before + 1);
    }
    manager.sync(HWND::default(), vec![]);
}

#[test]
fn desktop_card_is_unowned_popup_and_survives_app_minimization() {
    // SAFETY: 测试在同一线程初始化 COM、创建无主桌面卡片窗口并发送消息，末尾统一销毁窗口句柄。
    unsafe {
        let _com = mochi_platform::com::ComGuard::sta().ok();
        let owner = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("STATIC"),
            w!("Mochi test application"),
            WS_OVERLAPPEDWINDOW,
            100,
            100,
            800,
            600,
            None,
            None,
            None,
            None,
        )
        .unwrap();
        let mut card = spec("desktop-unowned");
        card.x = 150;
        card.y = 170;
        let (tx, _) = mpsc::channel();
        let hwnd = create(owner, card.clone(), View::default(), tx).unwrap();
        assert!(GetParent(hwnd).is_err());
        assert!(GetWindow(hwnd, GW_OWNER).unwrap_or_default().is_invalid());
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
        assert_eq!(style & WS_CHILD.0, 0);
        assert_ne!(style & WS_POPUP.0, 0);
        assert_ne!(style & WS_THICKFRAME.0, 0);
        let mut rect = RECT::default();
        GetWindowRect(hwnd, &mut rect).unwrap();
        assert_eq!((rect.left, rect.top), (card.x, card.y));
        let _ = ShowWindow(owner, SW_MINIMIZE);
        let _ = SendMessageW(
            hwnd,
            WM_SYSCOMMAND,
            Some(WPARAM(SC_MINIMIZE as usize)),
            Some(LPARAM(0)),
        );
        assert!(!IsIconic(hwnd).as_bool());
        DestroyWindow(owner).unwrap();
        assert!(IsWindow(Some(hwnd)).as_bool());
        DestroyWindow(hwnd).unwrap();
    }
}

#[test]
fn desktop_binding_recovers_destroyed_window_and_steady_sync_never_invalidates() {
    // SAFETY: 在当前测试线程按 STA 模式初始化 COM。
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let mut manager = Manager::default();
    let mut card = spec("shell-recovery");
    // 非毛玻璃分层窗口便于直接用 GetUpdateRect 断言无多余重绘。
    card.appearance.background_color = Some(0xf5f5f2);
    let view = View {
        subtitle: "保留内容".into(),
        ..Default::default()
    };
    assert!(manager
        .sync(HWND::default(), vec![(card.clone(), view.clone())])
        .is_empty());
    let first = manager.windows[&card.id];
    // SAFETY: first 为当前线程刚创建的有效卡片窗口，无重入借用。
    let baseline = unsafe { state(first).unwrap().invalidations };
    // 配置与内容未变时再次同步：不应触发重绘或重建窗口句柄，避免周期性闪烁。
    assert!(manager
        .sync(HWND::default(), vec![(card.clone(), view.clone())])
        .is_empty());
    assert_eq!(manager.windows[&card.id], first);
    // SAFETY: first 为当前线程持有的有效卡片窗口，单线程校验失效计数后主动销毁窗口模拟异常恢复。
    unsafe {
        assert_eq!(state(first).unwrap().invalidations, baseline);
        let mut updated_view = view.clone();
        updated_view.subtitle = "新内容".into();
        assert!(manager
            .sync(HWND::default(), vec![(card.clone(), updated_view)])
            .is_empty());
        assert_eq!(state(first).unwrap().invalidations, baseline + 1);
        assert!(manager
            .sync(HWND::default(), vec![(card.clone(), view.clone())])
            .is_empty());
        DestroyWindow(first).unwrap();
    }
    manager.arrange(HWND::default());
    let replacement = manager.windows[&card.id];
    // SAFETY: replacement 为 arrange 重建的有效卡片窗口，单线程读取状态并校验无父窗口。
    unsafe {
        assert!(IsWindow(Some(replacement)).as_bool());
        let s = state(replacement).unwrap();
        assert_eq!(s.spec, card);
        assert_eq!(s.view.subtitle, view.subtitle);
        assert!(GetParent(replacement).is_err());
    }
}

#[test]
fn switching_desktop_and_floating_modes_keeps_same_hwnd_and_lock_blocks_misoperation() {
    // SAFETY: 在当前测试线程按 STA 模式初始化 COM。
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let mut manager = Manager::default();
    let mut card = spec("binding-mode");
    let view = View {
        module: Some(Module::Ai),
        ..Default::default()
    };
    assert!(manager
        .sync(HWND::default(), vec![(card.clone(), view.clone())])
        .is_empty());
    let initial_hwnd = manager.windows[&card.id];
    // SAFETY: initial_hwnd 与其输入子窗口属于当前线程，写入静态 NUL 结尾 UTF-16 草稿。
    unsafe {
        SetWindowTextW(
            state(initial_hwnd).unwrap().composer.unwrap(),
            w!("保留未发送的中文草稿"),
        )
        .unwrap();
    }
    for (edge, pinned) in [(false, false), (false, true), (true, false), (false, false)] {
        card.appearance.edge_dock = edge;
        card.appearance.pinned = pinned;
        assert!(manager
            .sync(HWND::default(), vec![(card.clone(), view.clone())])
            .is_empty());
        let hwnd = manager.windows[&card.id];
        assert_eq!(hwnd, initial_hwnd, "模式切换应原地完成，不销毁重建窗口");
        assert_eq!(
            composer_draft(hwnd).as_deref(),
            Some("保留未发送的中文草稿")
        );
        // SAFETY: hwnd 为有效的桌面卡片窗口句柄，只读校验窗口样式与父窗口关系。
        unsafe {
            let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
            assert_eq!(style & WS_CHILD.0, 0);
            assert_ne!(style & WS_POPUP.0, 0);
            assert!(GetParent(hwnd).is_err());
            if edge || pinned {
                assert!(shell_layer::is_topmost(hwnd));
            }
        }
    }

    // 锁定后禁止误触拖拽或缩放边框；解锁后顶部空白条可拖、内容区不误判为标题栏。
    // SAFETY: initial_hwnd 为当前线程有效窗口，发送 WM_NCHITTEST 与读取窗口扩展样式均在单线程完成。
    unsafe {
        let mut rect = RECT::default();
        GetWindowRect(initial_hwnd, &mut rect).unwrap();
        let scale = GetDpiForWindow(initial_hwnd).max(96) as f32 / 96.0;
        let lparam = |dx: f32, dy: f32| {
            let px = rect.left + (dx * scale).round() as i32;
            let py = rect.top + (dy * scale).round() as i32;
            LPARAM((((py as u16 as usize) << 16) | (px as u16 as usize)) as isize)
        };
        let header_pt = lparam(90.0, 16.0);
        let edge_pt = lparam(2.0, 2.0);
        let body_pt = lparam(90.0, 64.0);
        assert_eq!(
            SendMessageW(initial_hwnd, WM_NCHITTEST, Some(WPARAM(0)), Some(header_pt)).0,
            HTCAPTION as isize
        );
        assert_eq!(
            SendMessageW(initial_hwnd, WM_NCHITTEST, Some(WPARAM(0)), Some(edge_pt)).0,
            HTTOPLEFT as isize
        );
        assert_eq!(
            SendMessageW(initial_hwnd, WM_NCHITTEST, Some(WPARAM(0)), Some(body_pt)).0,
            HTCLIENT as isize
        );

        card.locked = true;
        assert!(manager
            .sync(HWND::default(), vec![(card.clone(), view.clone())])
            .is_empty());
        let ex_style = GetWindowLongPtrW(initial_hwnd, GWL_EXSTYLE) as u32;
        assert_eq!(
            ex_style & (WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0),
            WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0,
            "locked card must apply WS_EX_LAYERED | WS_EX_TRANSPARENT for desktop icon click-through"
        );
        // 按住 Alt 悬停卡片时应临时解除穿透恢复可交互，松开 Alt 或移出卡片后立即恢复穿透
        assert!(!should_passthrough_input(true, false, true, true, false));
        assert!(should_passthrough_input(true, false, false, true, false));
        assert!(should_passthrough_input(true, false, true, false, false));
        assert!(!should_passthrough_input(true, true, false, false, false));
        for pt in [header_pt, edge_pt, body_pt] {
            assert_eq!(
                SendMessageW(initial_hwnd, WM_NCHITTEST, Some(WPARAM(0)), Some(pt)).0,
                HTCLIENT as isize
            );
        }
        let mut a = [(1920, 0, 2560, 1440), (0, 0, 1920, 1080)];
        let mut b = [(0, 0, 1920, 1080), (1920, 0, 2560, 1440)];
        assert_eq!(
            format_topology_key(&mut a),
            "2:0,0,1920x1080|1920,0,2560x1440"
        );
        assert_eq!(format_topology_key(&mut a), format_topology_key(&mut b));
    }
}
#[test]
fn desktop_all_tabs_remain_reachable_in_both_orientations() {
    let mut spec = spec("tabs");
    let mut view = View {
        page_id: "7".into(),
        tabs: (0..8)
            .map(|i| (i.to_string(), format!("分页 {i}")))
            .collect(),
        ..Default::default()
    };
    let area = Rect::from_size(0.0, 0.0, 280.0, 220.0);
    for left in [false, true] {
        spec.appearance.tabs_left = left;
        view.tab_scroll = None;
        assert!(navigation::controls(&spec, &view, area)
            .iter()
            .any(|(_, h)| *h == Hit::Page("7".into())));
        let mut seen = std::collections::HashSet::new();
        for _ in 0..10 {
            for (r, h) in navigation::controls(&spec, &view, area) {
                assert!(r.left >= 0.0 && r.right <= area.right && r.bottom <= area.bottom);
                if let Hit::Page(id) = h {
                    seen.insert(id);
                }
            }
            navigation::scroll(&spec, &mut view, area, -1);
        }
        assert_eq!(seen.len(), 8);
    }
}

#[test]
fn horizontal_tab_overflow_and_folder_chrome_do_not_overlap_at_narrow_widths() {
    use crate::ui::layout::Rect;

    let mut spec = spec("chrome-overflow");
    let view = View {
        module: Some(Module::Folder),
        page_id: "0".into(),
        tabs: (0..14)
            .map(|i| (i.to_string(), format!("分页 {i}")))
            .collect(),
        ..Default::default()
    };
    spec.appearance.tabs_left = false;

    for width in (280..=720).step_by(11) {
        let area = Rect::from_size(0.0, 0.0, width as f32, 320.0);
        let chrome: Vec<_> = painting::controls_with_chrome(&spec, &view, area, 0, true)
            .into_iter()
            .filter(|(_, hit)| {
                matches!(
                    hit,
                    Hit::Pin
                        | Hit::Lock
                        | Hit::Capsule
                        | Hit::Manage
                        | Hit::Page(_)
                        | Hit::TabScroll(_)
                        | Hit::FolderCommand(_)
                )
            })
            .collect();

        assert!(chrome
            .iter()
            .any(|(_, hit)| matches!(hit, Hit::TabScroll(_))));
        for (index, (rect, hit)) in chrome.iter().enumerate() {
            assert!(
                rect.left >= area.left && rect.right <= area.right,
                "width={width}, hit={hit:?}, rect={rect:?}"
            );
            for (other_rect, other_hit) in chrome.iter().skip(index + 1) {
                assert!(
                    rect.intersect(other_rect).is_empty(),
                    "width={width}, overlapping {hit:?} and {other_hit:?}: {rect:?} / {other_rect:?}"
                );
            }
        }
    }
}

#[test]
fn desktop_fixed_launcher_drag_and_temporary_dock_survive_sync() {
    // SAFETY: 在当前测试线程按 STA 模式初始化 COM。
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let mut manager = Manager::default();
    let mut spec = spec("organizer");
    spec.appearance.edge_dock = true;
    let mut view = View {
        module: Some(Module::Shortcuts),
        page_id: "icons".into(),
        ..Default::default()
    };
    view.studio
        .add_shortcuts(&["C:/a.lnk".into(), "C:/b.lnk".into(), "C:/c.lnk".into()]);
    view.presentation.columns = 2;
    view.presentation.grid_height = 80;
    let a = Rect::from_size(0.0, 0.0, 400.0, 400.0);
    let b = Rect::from_size(0.0, 0.0, 400.0, 800.0);
    assert_eq!(
        shortcuts::controls(&spec, &view, a, 0)[0].0.height(),
        shortcuts::controls(&spec, &view, b, 0)[0].0.height()
    );
    manager.sync(HWND::default(), vec![(spec.clone(), view.clone())]);
    let hwnd = manager.windows[&spec.id];
    dock::toggle_suspended(hwnd);
    manager.sync(HWND::default(), vec![(spec.clone(), view.clone())]);
    // SAFETY: hwnd 为当前线程有效卡片窗口，单线程读取停靠状态。
    unsafe {
        let s = state(hwnd).unwrap();
        assert!(s.spec.appearance.edge_dock && s.dock.suspended);
        assert_eq!(s.dock.progress, 1.0);
    }
    let r = shortcuts::controls(&spec, &view, a, 0)[0].0;
    shortcuts::pointer_down(hwnd, r.left + 10.0, r.top + 10.0);
    // SAFETY: hwnd 为当前线程有效卡片窗口，单线程回拨拖拽起始时间以模拟长按。
    unsafe {
        state(hwnd).unwrap().shortcut_drag.as_mut().unwrap().since -=
            std::time::Duration::from_millis(400);
    }
    assert!(shortcuts::pointer_move(hwnd, 380.0, 210.0));
    assert!(shortcuts::pointer_up(hwnd));
    assert!(manager
        .events()
        .iter()
        .any(|e| matches!(e.kind, EventKind::ShortcutMove(_, 3))));
    dock::toggle_suspended(hwnd);
    // SAFETY: hwnd 为当前线程有效卡片窗口，单线程读取恢复后的停靠状态。
    unsafe {
        assert!(!state(hwnd).unwrap().dock.suspended);
        assert!(state(hwnd).unwrap().spec.appearance.edge_dock);
    }
}
#[test]
fn desktop_tree_window_messages_deliver_children_and_cache_collapsed_directories() {
    // SAFETY: 在当前测试线程按 STA 模式初始化 COM。
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();
    std::fs::create_dir_all(root.join("Library/folder/deep")).unwrap();
    std::fs::write(root.join("Library/folder/note.md"), "note").unwrap();
    let mut view = View {
        workspace: root.clone(),
        module: Some(Module::Knowledge),
        page_id: "tree".into(),
        rows: vec![Row {
            id: "library".into(),
            title: "Library".into(),
            meta: mochi_core::desktop_cards::RowMeta {
                path: "Library".into(),
                directory: true,
                ..Default::default()
            },
            ..Default::default()
        }],
        ..Default::default()
    };
    view.presentation.expand_libraries = true;
    let spec = spec("tree");
    let mut manager = Manager::default();
    manager.sync(HWND::default(), vec![(spec.clone(), view)]);
    let hwnd = manager.windows[&spec.id];
    let library = root.join("Library").to_string_lossy().into_owned();
    // SAFETY: hwnd 为当前线程有效卡片窗口，单线程展开目录树节点。
    unsafe {
        let s = state(hwnd).unwrap();
        assert_eq!(s.view.tree_rows.len(), 1);
        assert_eq!(s.live_timer_period, 0);
        tree::toggle(s, &library);
    }
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        // SAFETY: 仅泵送当前线程窗口 hwnd 的消息，并在 DispatchMessageW 返回后读取窗口状态。
        unsafe {
            let mut message = MSG::default();
            while PeekMessageW(&mut message, Some(hwnd), 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&message);
            }
            if state(hwnd).unwrap().view.tree_rows.len() == 2 {
                break;
            }
        }
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    // SAFETY: hwnd 为当前线程有效卡片窗口，单线程校验目录树缓存状态。
    unsafe {
        let s = state(hwnd).unwrap();
        assert_eq!(s.view.tree_rows.len(), 2, "only one level is loaded");
        assert_eq!(s.view.tree_rows[1].depth, 1);
        tree::toggle(s, &library);
        tree::toggle(s, &library);
        assert_eq!(s.view.tree_rows.len(), 2);
        assert!(
            s.view.tree_loading.is_empty(),
            "reopening must use cached children"
        );
        let invalidations = s.invalidations;
        SendMessageW(hwnd, tree::READY, Some(WPARAM(0)), Some(LPARAM(0)));
        assert_eq!(
            state(hwnd).unwrap().invalidations,
            invalidations,
            "stale completion must not repaint"
        );
    }
    manager.sync(HWND::default(), vec![]);
    // 测试夹具的根目录仅供当前测试进程使用。
}
#[test]
fn desktop_single_item_color_overrides_do_not_leak_to_other_rows() {
    let spec = spec("colors");
    let mut view = View::default();
    view.presentation.item_foreground = Some(0x123456);
    view.item_styles.insert(
        "task-a".into(),
        ItemStyle {
            foreground: Some(0xffffff),
            background: Some(0x234567),
        },
    );
    let p = painting::palette(&spec);
    let (a, bg) = painting::item_palette(&p, &view, "task-a");
    let (b, other) = painting::item_palette(&p, &view, "task-b");
    assert_eq!(a.foreground, 0xffffff);
    assert_eq!(bg, Some(0x234567));
    assert_eq!(b.foreground, 0x123456);
    assert_eq!(other, None);
}

#[test]
fn edge_dock_locate_slides_open_and_retracted_emit_never_saves_offscreen_coords() {
    // SAFETY: 在当前测试线程按 STA 模式初始化 COM。
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let mut manager = Manager::default();
    let mut s_spec = spec("dock-locate");
    s_spec.x = 0;
    s_spec.y = 240;
    s_spec.width = 420;
    s_spec.height = 560;
    s_spec.appearance.edge_dock = true;
    manager.sync(HWND::default(), vec![(s_spec.clone(), View::default())]);
    let hwnd = manager.windows[&s_spec.id];
    emit_geometry(hwnd);
    let _ = manager.events();

    // SAFETY: hwnd 为当前线程有效卡片窗口，单线程更新贴边收起状态并验证几何上报保护。
    unsafe {
        let st = state(hwnd).unwrap();
        assert_eq!(st.dock.progress, 1.0, "new edge-dock card starts revealed");
        let anchor_x = st.spec.x;
        st.dock.progress = 0.0;
        st.dock.reveal_until = None;
        place(hwnd, &st.spec.clone());
        assert!(dock::retracted_edge(st, hwnd).is_some());
        emit_geometry(hwnd);
        assert_eq!(
            st.spec.x, anchor_x,
            "retracted window must never overwrite anchor x"
        );
    }
    assert!(
        !manager
            .events()
            .iter()
            .any(|e| matches!(e.kind, EventKind::Geometry { .. })),
        "retracted dock position must not emit off-screen Geometry event"
    );

    manager.locate_with_draft(&s_spec.id, Some((0, 360, 440, 580, true, false)));
    // SAFETY: hwnd 为当前线程有效卡片窗口，单线程校验定位滑出后的状态。
    unsafe {
        let st = state(hwnd).unwrap();
        assert_eq!(st.dock.progress, 1.0);
        assert!(st.dock.reveal_until.is_some());
        assert!(st.spotlight_until.is_some());
        assert_eq!((st.spec.y, st.spec.width, st.spec.height), (360, 440, 580));
    }
    manager.sync(HWND::default(), vec![]);
}
