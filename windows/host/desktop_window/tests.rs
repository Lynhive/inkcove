use super::*;

#[test]
fn native_desktop_window_can_create_dispatch_and_release_without_an_owner() {
    // SAFETY: 在当前测试线程按 STA 模式初始化 COM。
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let mut manager = Manager::default();
    let spec = Spec {
        // 纯色背景会按窗口透明度淡化整个分层窗口。
        appearance: mochi_core::desktop_cards::Appearance {
            background_color: None,
            ..Default::default()
        },
        id: "native-lifecycle".into(),
        title: "生命周期验证".into(),
        x: 40,
        y: 40,
        width: 280,
        height: 220,
        locked: false,
        dark: false,
        embedded: false,
    };
    let view = View {
        page_id: "a".into(),
        tabs: vec![("a".into(), "日程".into())],
        ..Default::default()
    };
    assert!(manager
        .sync(HWND::default(), vec![(spec.clone(), view.clone())])
        .is_empty());
    let hwnd = manager.windows[&spec.id];
    // SAFETY: hwnd 为当前线程创建的有效桌面卡片窗口，单线程校验窗口样式并同步派发消息。
    unsafe {
        assert!(IsWindow(Some(hwnd)).as_bool());
        let mut alpha = 0u8;
        GetLayeredWindowAttributes(hwnd, None, Some(&mut alpha), None).unwrap();
        assert_eq!(alpha, 216);
        assert!(!IsWindowVisible(hwnd).as_bool());
        assert!(GetWindow(hwnd, GW_OWNER).unwrap_or_default().is_invalid());
        assert_ne!(
            GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0,
            0
        );
        assert_ne!(
            GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_NOACTIVATE.0,
            0
        );
        assert_ne!(
            GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_LAYERED.0,
            0
        );
        assert_eq!(
            SendMessageW(hwnd, WM_MOUSEACTIVATE, Some(WPARAM(0)), Some(LPARAM(0))).0,
            MA_NOACTIVATE as isize
        );
        let point = LPARAM((150 << 16) | 100);
        let _ = SendMessageW(hwnd, WM_LBUTTONDOWN, Some(WPARAM(0)), Some(point));
        let _ = SendMessageW(hwnd, WM_LBUTTONUP, Some(WPARAM(0)), Some(point));
        assert!(!manager.events().iter().any(|e| e.kind == EventKind::Hide));
        let _ = SendMessageW(hwnd, WM_CLOSE, Some(WPARAM(0)), Some(LPARAM(0)));
    }
    assert!(manager
        .events()
        .iter()
        .any(|e| e.card == spec.id && e.kind == EventKind::Hide));
    assert!(manager.sync(HWND::default(), vec![]).is_empty());
    assert!(manager.is_empty());
    // SAFETY: IsWindow 可安全检查已销毁的窗口句柄值。
    unsafe {
        assert!(!IsWindow(Some(hwnd)).as_bool());
    }
}

#[test]
fn glass_cards_blur_behind_instead_of_fading_and_switch_back_to_layered() {
    // SAFETY: 在当前测试线程按 STA 模式初始化 COM。
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let mut manager = Manager::default();
    let mut spec = Spec {
        appearance: Default::default(),
        id: "glass-lifecycle".into(),
        title: "毛玻璃验证".into(),
        x: 40,
        y: 40,
        width: 280,
        height: 220,
        locked: false,
        dark: false,
        embedded: false,
    };
    let view = View {
        page_id: "a".into(),
        tabs: vec![("a".into(), "日程".into())],
        ..Default::default()
    };
    assert!(painting::is_glass(&spec));
    assert!(manager
        .sync(HWND::default(), vec![(spec.clone(), view.clone())])
        .is_empty());
    let hwnd = manager.windows[&spec.id];
    // SAFETY: hwnd 在闭包调用期间为有效卡片窗口句柄，只读查询扩展样式位。
    let layered = || unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_LAYERED.0 != 0 };
    // SAFETY: hwnd 为当前线程有效卡片窗口，无重入借用。
    let glass = unsafe { state(hwnd) }.is_some_and(|s| s.glass);
    // 系统不支持强调色 API 时，使用淡化后的分层窗口作为备用方案。
    assert_eq!(layered(), !glass);
    spec.appearance.background_color = Some(0xf5f5f2);
    assert!(manager
        .sync(HWND::default(), vec![(spec.clone(), view.clone())])
        .is_empty());
    assert!(layered());
    // SAFETY: hwnd 为当前线程有效卡片窗口，无重入借用。
    assert!(!unsafe { state(hwnd) }.is_some_and(|s| s.glass));
    assert!(manager.sync(HWND::default(), vec![]).is_empty());
}

#[test]
fn context_menu_defers_layer_refresh_and_drawer_motion_until_closed() {
    // SAFETY: 在当前测试线程按 STA 模式初始化 COM。
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let mut manager = Manager::default();
    let spec = Spec {
        id: "context-lifecycle".into(),
        title: String::new(),
        x: 80,
        y: 120,
        width: 400,
        height: 400,
        locked: false,
        dark: false,
        embedded: false,
        appearance: mochi_core::desktop_cards::Appearance {
            pinned: true,
            ..Default::default()
        },
    };
    assert!(manager
        .sync(HWND::default(), vec![(spec.clone(), View::default())])
        .is_empty());
    let hwnd = manager.windows[&spec.id];
    // SAFETY: hwnd 为当前线程有效卡片窗口，单线程顺序调整状态并校验右键菜单期间的延迟重排。
    unsafe {
        // 使用独立的 Z 层级，即使测试窗口不可见，也能观察到任何意外的位置变化，
        // 而且不会在用户桌面上打开菜单。
        state(hwnd).unwrap().spec.appearance.pinned = true;
        dock::configure(hwnd);
        state(hwnd).unwrap().spec.appearance.pinned = false;
        state(hwnd).unwrap().context_active = true;
        let mut changed = spec.clone();
        changed.locked = true;
        changed.appearance.pinned = false;
        manager.sync(HWND::default(), vec![(changed, View::default())]);
        manager.arrange(HWND::default());
        assert_ne!(
            GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0,
            0
        );
        state(hwnd).unwrap().spec.appearance.edge_dock = true;
        state(hwnd).unwrap().dock.reveal_until =
            Some(std::time::Instant::now() + std::time::Duration::from_secs(5));
        dock::tick(hwnd);
        assert_eq!(state(hwnd).unwrap().dock.progress, 0.0);
        context::resume_after_menu(hwnd);
        assert!(!state(hwnd).unwrap().context_active);
        assert_eq!(state(hwnd).unwrap().dock.timer_period, 16);
        // 退出菜单先启动动画；人工推进下一帧，避免依赖系统定时器或等待墙钟时间。
        state(hwnd).unwrap().dock.last =
            Some(std::time::Instant::now() - std::time::Duration::from_millis(16));
        SendMessageW(
            hwnd,
            WM_TIMER,
            Some(WPARAM(dock::TIMER_ID)),
            Some(LPARAM(0)),
        );
        assert!(state(hwnd).unwrap().dock.progress > 0.0);

        state(hwnd).unwrap().dock.reveal_until = None;
        state(hwnd).unwrap().spec.appearance.edge_dock = false;
        state(hwnd).unwrap().spec.appearance.pinned = false;
        dock::configure(hwnd);
        manager.arrange(HWND::default());
        let hwnd = manager.windows[&spec.id];
        assert_eq!(
            GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0,
            0
        );
    }
}

#[test]
fn desktop_drawer_and_pin_use_global_topmost_without_taking_focus() {
    // SAFETY: 在当前测试线程按 STA 模式初始化 COM。
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let mut manager = Manager::default();
    let mut spec = Spec {
        id: "dock-lifecycle".into(),
        title: String::new(),
        x: 80,
        y: 120,
        width: 400,
        height: 400,
        locked: false,
        dark: false,
        embedded: false,
        appearance: Default::default(),
    };
    spec.appearance.edge_dock = true;
    let view = View::default();
    assert!(manager
        .sync(HWND::default(), vec![(spec.clone(), view.clone())])
        .is_empty());
    let hwnd = manager.windows[&spec.id];
    // SAFETY: hwnd 为当前线程有效卡片窗口，单线程校验置顶样式且不抢占前台焦点。
    unsafe {
        assert_ne!(
            GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0,
            0
        );
        let foreground = GetForegroundWindow();
        state(hwnd).unwrap().spec.appearance.pinned = true;
        dock::tick(hwnd);
        assert_eq!(GetForegroundWindow(), foreground);
    }
    spec.appearance.edge_dock = false;
    spec.appearance.pinned = true;
    manager.sync(HWND::default(), vec![(spec.clone(), view.clone())]);
    // SAFETY: hwnd 为当前线程有效卡片窗口，只读校验置顶样式与窗口矩形。
    unsafe {
        assert_ne!(
            GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0,
            0
        );
        let mut r = RECT::default();
        GetWindowRect(hwnd, &mut r).unwrap();
        assert_eq!((r.left, r.top), (80, 120));
    }
    spec.appearance.pinned = false;
    manager.sync(HWND::default(), vec![(spec.clone(), view.clone())]);
    let hwnd = manager.windows[&spec.id];
    // SAFETY: hwnd 为当前线程有效卡片窗口，只读查询扩展样式位。
    unsafe {
        assert_eq!(
            GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0,
            0
        );
    }
    spec.appearance.edge_dock = true;
    let id = spec.id.clone();
    manager.sync(HWND::default(), vec![(spec, view)]);
    let hwnd = manager.windows[&id];
    // SAFETY: hwnd 为当前线程有效卡片窗口，只读查询扩展样式位。
    unsafe {
        assert_ne!(
            GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0,
            0
        );
    }
}

#[test]
fn positions_survive_negative_and_disconnected_displays() {
    let work = RECT {
        left: -1920,
        top: 0,
        right: 0,
        bottom: 1040,
    };
    let r = clamp_geometry(-2500, 1100, 360, 440, work);
    assert_eq!(
        (r.left, r.top, r.right, r.bottom),
        (-1920, 600, -1560, 1040)
    );
    let r = clamp_geometry(9000, -5000, 4000, 3000, work);
    assert_eq!((r.left, r.top, r.right, r.bottom), (-1920, 0, 0, 1040));
}

#[test]
fn compact_card_controls_fit_and_checkbox_does_not_overlap_open_action() {
    // 紧凑卡片：只显示标题行，便于数出可见的勾选目标。
    let spec = Spec {
        appearance: mochi_core::desktop_cards::Appearance {
            font_size: 18,
            row_padding: 4,
            show_details: false,
            ..Default::default()
        },
        id: "c".into(),
        title: "待办".into(),
        x: 0,
        y: 0,
        width: 280,
        height: 220,
        locked: false,
        dark: false,
        embedded: false,
    };
    let view = View {
        page_id: "p".into(),
        tabs: (0..8).map(|i| (format!("p{i}"), "页面".into())).collect(),
        rows: (0..12)
            .map(|i| Row {
                id: i.to_string(),
                title: "条目".into(),
                detail: "详情".into(),
                checked: Some(false),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    };
    let a = Rect::new(0.0, 0.0, 280.0, 220.0);
    let hits = painting::controls(&spec, &view, a, 0);
    assert!(painting::scroll_max(&spec, &view, a) > 0);
    for (r, _) in &hits {
        assert!(r.left >= 0.0 && r.top >= 0.0 && r.right <= 280.0 && r.bottom <= 220.0);
    }
    assert_eq!(
        hits.iter()
            .filter(|(_, h)| matches!(h, Hit::Row(_, true)))
            .count(),
        5
    );
    for (r, hit) in &hits {
        if let Hit::Row(id, true) = hit {
            let text = hits
                .iter()
                .find(|(_, h)| *h == Hit::Row(id.clone(), false))
                .unwrap()
                .0;
            assert!(text.right <= r.left);
        }
    }
}

#[test]
fn desktop_card_has_content_only_and_clicks_do_not_hide() {
    let spec = Spec {
        id: "minimal".into(),
        title: "不要展示的卡片标题".into(),
        x: 0,
        y: 0,
        width: 480,
        height: 480,
        locked: false,
        dark: false,
        embedded: false,
        appearance: Default::default(),
    };
    let view = View {
        page_id: "p".into(),
        tabs: vec![("p".into(), "日程".into())],
        subtitle: "不要展示的描述".into(),
        ..Default::default()
    };
    let area = Rect::from_size(0.0, 0.0, 480.0, 480.0);
    let hits = painting::controls(&spec, &view, area, 0);
    assert!(!hits
        .iter()
        .any(|(_, h)| matches!(h, Hit::Lock | Hit::Manage | Hit::Hide | Hit::Open)));
    let mut list = DrawList::new();
    painting::paint(&mut list, &spec, &view, area, 0, None, None);
    assert!(list.finish().is_ok());
}

#[test]
fn customized_rows_keep_paint_and_hit_capacity_in_sync() {
    let mut spec = Spec {
        appearance: Default::default(),
        id: "c".into(),
        title: "test".into(),
        x: 0,
        y: 0,
        width: 280,
        height: 220,
        locked: false,
        dark: false,
        embedded: false,
    };
    let view = View {
        rows: (0..12)
            .map(|i| Row {
                id: i.to_string(),
                checked: Some(false),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    };
    let area = Rect::from_size(0.0, 0.0, 280.0, 220.0);
    for spacing in 0..=2 {
        for details in [false, true] {
            for size in [12, 18, 24] {
                spec.appearance.spacing = spacing;
                spec.appearance.show_details = details;
                spec.appearance.font_size = size;
                let hits = painting::controls(&spec, &view, area, 0);
                let first = hits
                    .iter()
                    .find(|(_, h)| *h == Hit::Row("0".into(), false))
                    .unwrap()
                    .0;
                assert!(first.height() >= size as f32 + 8.0);
                let end = painting::scroll_max(&spec, &view, area);
                assert!(painting::controls(&spec, &view, area, end)
                    .iter()
                    .any(|(_, h)| *h == Hit::Row("11".into(), false)));
                for (rect, _) in hits {
                    assert!(rect.bottom <= area.bottom);
                }
            }
        }
    }
}

#[test]
fn desktop_ai_composer_accepts_chinese_and_sends_without_opening_main() {
    // SAFETY: 在当前测试线程按 STA 模式初始化 COM。
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let mut m = Manager::default();
    let spec = Spec {
        id: "composer-test".into(),
        title: "AI".into(),
        x: 40,
        y: 40,
        width: 480,
        height: 480,
        locked: false,
        dark: false,
        embedded: false,
        appearance: Default::default(),
    };
    let v = View {
        module: Some(mochi_core::desktop_cards::Module::Ai),
        ..Default::default()
    };
    assert!(m.sync(HWND::default(), vec![(spec.clone(), v)]).is_empty());
    let hwnd = m.windows[&spec.id];
    // SAFETY: hwnd 与其子编辑框属于当前线程，写入文本后结束 State 借用再调用 widgets::send。
    unsafe {
        let s = state(hwnd).unwrap();
        let edit = s.composer.expect("IME text input");
        let _ = SetWindowTextW(edit, w!("测试中文输入"));
        assert_eq!(
            GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_NOACTIVATE.0,
            0
        );
        widgets::send(hwnd);
    }
    assert!(m
        .events()
        .iter()
        .any(|e| e.kind == EventKind::AiSend("测试中文输入".into())));
    m.clear_composer(&spec.id);
    // SAFETY: hwnd 与其子编辑框有效，只读查询清空后的文本长度。
    unsafe {
        assert_eq!(
            GetWindowTextLengthW(state(hwnd).unwrap().composer.unwrap()),
            0
        );
    }
    m.sync(HWND::default(), vec![]);
}

#[test]
fn desktop_parent_defers_child_composer_setcursor_to_the_edit_control() {
    // SAFETY: 在当前测试线程按 STA 模式初始化 COM。
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let mut manager = Manager::default();
    let spec = Spec {
        appearance: Default::default(),
        id: "composer-cursor".into(),
        title: "AI".into(),
        x: 40,
        y: 40,
        width: 480,
        height: 480,
        locked: false,
        dark: false,
        embedded: false,
    };
    let view = View {
        module: Some(mochi_core::desktop_cards::Module::Ai),
        ..Default::default()
    };
    manager.sync(HWND::default(), vec![(spec.clone(), view)]);
    let hwnd = manager.windows[&spec.id];
    // SAFETY: hwnd 与 composer 属于当前线程，WM_SETCURSOR 模拟从 EDIT 转发到父窗口。
    unsafe {
        let edit = state(hwnd).unwrap().composer.unwrap();
        let result = SendMessageW(
            hwnd,
            WM_SETCURSOR,
            Some(WPARAM(edit.0 as usize)),
            Some(LPARAM(HTCLIENT as isize)),
        );
        assert_eq!(result, LRESULT(0));
    }
    manager.sync(HWND::default(), vec![]);
}

#[test]
fn desktop_grid_height_and_custom_focus_palette_are_stable() {
    let mut spec = Spec {
        id: "grid".into(),
        title: String::new(),
        x: 0,
        y: 0,
        width: 480,
        height: 480,
        locked: false,
        dark: false,
        embedded: false,
        appearance: Default::default(),
    };
    spec.appearance.background_color = Some(0x152c42);
    spec.appearance.font_color = Some(0xffffff);
    let p = painting::palette(&spec);
    assert_eq!(p.surface, 0x152c42);
    assert_eq!(p.foreground, 0xffffff);
    assert_ne!(p.surface_muted, 0xffffff);
    let mut v = View {
        module: Some(mochi_core::desktop_cards::Module::Automations),
        rows: (0..12)
            .map(|i| Row {
                id: i.to_string(),
                title: format!("流程{i}"),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    };
    v.presentation.grid = true;
    v.presentation.columns = 3;
    v.presentation.grid_height = 120;
    v.presentation.grid_lines = true;
    let a = Rect::from_size(0.0, 0.0, 480.0, 480.0);
    let controls = painting::controls(&spec, &v, a, 0);
    let rows: Vec<_> = controls
        .iter()
        .filter(|(_, h)| matches!(h, Hit::Row(..)))
        .collect();
    assert_eq!(rows[0].0.height(), 120.0);
    assert!(painting::scroll_max(&spec, &v, a) > 0);
}
#[test]
fn desktop_live_clock_repaints_on_timer_and_analog_hands_advance() {
    use mochi_core::desktop_cards::{
        studio::{Kind, Node},
        Module,
    };
    // SAFETY: 在当前测试线程按 STA 模式初始化 COM。
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let mut manager = Manager::default();
    let spec = Spec {
        id: "live-clock".into(),
        title: String::new(),
        x: 30,
        y: 40,
        width: 480,
        height: 480,
        locked: false,
        dark: false,
        embedded: false,
        // 不可见的非分层（玻璃）窗口没有可用于断言的更新区域。
        appearance: mochi_core::desktop_cards::Appearance {
            background_color: None,
            ..Default::default()
        },
    };
    let mut view = View {
        module: Some(Module::Clock),
        ..Default::default()
    };
    view.studio.nodes.push(Node::new(Kind::AnalogClock));
    manager.sync(HWND::default(), vec![(spec.clone(), view)]);
    let hwnd = manager.windows[&spec.id];
    // SAFETY: hwnd 为当前线程有效卡片窗口，同步发送 WM_TIMER 后读取更新后的状态与脏区域。
    unsafe {
        assert!((USER_TIMER_MINIMUM..=1000).contains(&state(hwnd).unwrap().live_timer_period));
        SendMessageW(hwnd, WM_TIMER, Some(WPARAM(LIVE_TIMER)), Some(LPARAM(0)));
        assert!(state(hwnd).unwrap().view.live.now > 0);
        assert!(GetUpdateRect(hwnd, None, false).as_bool());
        assert!(!IsWindowVisible(hwnd).as_bool());
    }
    let n = Node::new(Kind::AnalogClock);
    let r = Rect::from_size(0.0, 0.0, 240.0, 240.0);
    let mut first = DrawList::new();
    let mut next = DrawList::new();
    widgets::paint_node(
        &mut first,
        &n,
        r,
        0x202020,
        0xdddddd,
        &widgets::Live {
            now: 1789977600,
            ..Default::default()
        },
        std::path::Path::new(""),
        false,
    );
    widgets::paint_node(
        &mut next,
        &n,
        r,
        0x202020,
        0xdddddd,
        &widgets::Live {
            now: 1789977615,
            ..Default::default()
        },
        std::path::Path::new(""),
        false,
    );
    assert_ne!(first.cmds(), next.cmds());
}
#[test]
fn desktop_ai_markdown_loading_and_native_ime_enter_are_integrated() {
    use mochi_core::desktop_cards::Module;
    // SAFETY: 在当前测试线程按 STA 模式初始化 COM。
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let spec = Spec {
        id: "rich-ai".into(),
        title: String::new(),
        x: 30,
        y: 40,
        width: 480,
        height: 480,
        locked: false,
        dark: false,
        embedded: false,
        appearance: Default::default(),
    };
    let mut v = View {
        module: Some(Module::Ai),
        live: widgets::Live {
            streaming: true,
            messages: vec![(
                "assistant".into(),
                "## 安排\n\n**今天**先处理任务。\n\n| 项目 | 状态 |\n|---|---|\n| 测试 | 完成 |"
                    .into(),
            )],
            ..Default::default()
        },
        ..Default::default()
    };
    let mut list = DrawList::new();
    painting::paint(
        &mut list,
        &spec,
        &v,
        Rect::from_size(0.0, 0.0, 480.0, 480.0),
        0,
        None,
        None,
    );
    list.finish().unwrap();
    let texts: Vec<_> = list
        .cmds()
        .iter()
        .filter_map(|c| match c {
            crate::ui::draw::DrawCmd::Text { text, .. }
            | crate::ui::draw::DrawCmd::ScaledText { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert!(texts
        .iter()
        .any(|t| t.contains(mochi_i18n::text("app.desktop.chat.thinking"))));
    assert!(texts.iter().any(|t| t.contains("安排")));
    assert!(!texts
        .iter()
        .any(|t| t.contains("##") || t.contains("**") || t.contains("|---")));
    v.live.streaming = false;
    let mut m = Manager::default();
    m.sync(HWND::default(), vec![(spec.clone(), v)]);
    let hwnd = m.windows[&spec.id];
    // SAFETY: hwnd 为当前线程有效卡片窗口，短暂借用状态取出子编辑框句柄。
    let edit = unsafe { state(hwnd).unwrap().composer.unwrap() };
    // SAFETY: edit 为当前线程有效子编辑框，模拟 IME 组合输入期间按下回车键。
    unsafe {
        assert_eq!(GetWindowLongPtrW(edit, GWL_STYLE) as u32 & WS_VSCROLL.0, 0);
        SetWindowTextW(edit, w!("中文输入测试")).unwrap();
        SendMessageW(
            edit,
            WM_IME_STARTCOMPOSITION,
            Some(WPARAM(0)),
            Some(LPARAM(0)),
        );
        SendMessageW(edit, WM_KEYDOWN, Some(WPARAM(13)), Some(LPARAM(0)));
    }
    assert!(!m
        .events()
        .iter()
        .any(|e| matches!(e.kind, EventKind::AiSend(_))));
    // SAFETY: edit 为当前线程有效子编辑框，模拟结束 IME 组合后按下回车提交。
    unsafe {
        SendMessageW(
            edit,
            WM_IME_ENDCOMPOSITION,
            Some(WPARAM(0)),
            Some(LPARAM(0)),
        );
        SendMessageW(edit, WM_KEYDOWN, Some(WPARAM(13)), Some(LPARAM(0)));
    }
    assert!(m
        .events()
        .iter()
        .any(|e| matches!(&e.kind,EventKind::AiSend(v) if v.contains("中文输入测试"))));
}
#[test]
fn desktop_page_split_and_schedule_checks_share_visible_hit_geometry() {
    use mochi_core::desktop_cards::Module;
    let mut spec = Spec {
        id: "split".into(),
        title: String::new(),
        x: 0,
        y: 0,
        width: 600,
        height: 480,
        locked: false,
        dark: false,
        embedded: false,
        appearance: Default::default(),
    };
    spec.appearance.tabs_left = true;
    spec.appearance.tabs_ratio = 30;
    spec.appearance.tabs_divider = true;
    let mut v = View {
        module: Some(Module::Schedule),
        tabs: vec![
            ("one".into(), "日程".into()),
            ("two".into(), "工作台".into()),
        ],
        page_id: "one".into(),
        rows: vec![Row {
            id: "task".into(),
            title: "任务".into(),
            checked: Some(false),
            ..Default::default()
        }],
        ..Default::default()
    };
    let r = Rect::from_size(0.0, 0.0, 600.0, 480.0);
    assert_eq!(painting::content_rect(&spec, &v, r).left, 188.0);
    assert!(painting::controls(&spec, &v, r, 0)
        .iter()
        .any(|(_, h)| matches!(h, Hit::Row(_, true))));
    v.presentation.show_checks = false;
    assert!(!painting::controls(&spec, &v, r, 0)
        .iter()
        .any(|(_, h)| matches!(h, Hit::Row(_, true))));
    spec.appearance.tabs_left = false;
    assert_eq!(painting::content_rect(&spec, &v, r).top, 152.0);
}

#[test]
fn data_component_displays_share_paint_and_hit_geometry() {
    use mochi_core::desktop_cards::studio::{DataBinding, Display, Kind, Node};
    let rows: Vec<Row> = (0..6)
        .map(|i| Row {
            id: i.to_string(),
            title: format!("条目{i}"),
            detail: "详情".into(),
            checked: Some(i < 2),
            ..Default::default()
        })
        .collect();
    let r = Rect::from_size(0.0, 0.0, 300.0, 160.0);
    for display in Display::ALL {
        let mut n = Node::new(Kind::Data);
        n.font_size = 14;
        n.data = Some(DataBinding {
            module: "schedule".into(),
            display,
            ..Default::default()
        });
        let hits = data_widget::hits(&n, r, Some(&rows), 0);
        assert!(!hits.is_empty());
        for (rect, _) in &hits {
            assert!(
                rect.left >= r.left && rect.right <= r.right + 0.5 && rect.bottom <= r.bottom + 0.5
            );
        }
        match display {
            // 列表：放不下时出现翻页，每个可见行都能点。
            Display::List => {
                assert!(hits
                    .iter()
                    .any(|(_, h)| matches!(h, Hit::WidgetScroll(_, 1))));
                assert!(
                    hits.iter()
                        .filter(|(_, h)| matches!(h, Hit::WidgetRow(..)))
                        .count()
                        >= 2
                );
            }
            Display::Spotlight => {
                assert!(matches!(&hits[0].1, Hit::WidgetRow(_, row) if row == "0"))
            }
            Display::Count | Display::Progress => {
                assert!(matches!(&hits[0].1, Hit::Widget(_, _)));
            }
        }
        let mut list = DrawList::new();
        data_widget::paint(
            &mut list,
            &n,
            r,
            Some(&rows),
            0,
            &crate::ui::theme::configured_palette(false),
            &View::default(),
            None,
            0x202428,
        );
        assert!(list.finish().is_ok());
    }
}

#[test]
fn embedded_cards_hide_window_chrome_and_route_clicks_to_card_events() {
    let spec = Spec {
        appearance: Default::default(),
        id: "side".into(),
        title: "侧栏".into(),
        x: 0,
        y: 0,
        width: 320,
        height: 400,
        locked: false,
        dark: false,
        embedded: true,
    };
    let view = View {
        module: Some(mochi_core::desktop_cards::Module::Schedule),
        page_id: "p1".into(),
        tabs: vec![("p1".into(), "日程".into()), ("p2".into(), "收件箱".into())],
        rows: vec![Row {
            id: "task".into(),
            title: "任务".into(),
            checked: Some(false),
            ..Default::default()
        }],
        ..Default::default()
    };
    let area = Rect::from_size(0.0, 0.0, 320.0, 400.0);
    let hits = painting::controls(&spec, &view, area, 0);
    assert!(!hits
        .iter()
        .any(|(_, h)| matches!(h, Hit::Pin | Hit::Capsule)));

    let mut embedded = embedded::Embedded::default();
    let tab = hits
        .iter()
        .find(|(_, h)| *h == Hit::Page("p2".into()))
        .unwrap()
        .0;
    assert_eq!(
        embedded.click(&spec, &view, area, tab.left + 4.0, tab.top + 4.0),
        Some(EventKind::Page("p2".into()))
    );
    let check = hits
        .iter()
        .find(|(_, h)| *h == Hit::Row("task".into(), true))
        .unwrap()
        .0;
    assert_eq!(
        embedded.click(&spec, &view, area, check.left + 4.0, check.top + 4.0),
        Some(EventKind::Row {
            page: "p1".into(),
            row: "task".into(),
            toggle: true
        })
    );
    assert!(embedded.pointer(&spec, &view, area, check.left + 4.0, check.top + 4.0));
    let mut list = DrawList::new();
    embedded.paint(&mut list, &spec, &view, area);
    assert!(list.finish().is_ok());
}

#[test]
fn inline_card_inputs_and_pomodoro_capsule() {
    use crate::ui::draw::DrawCmd;
    use mochi_core::desktop_cards::{Interaction, Module};

    let area = Rect::from_size(0.0, 0.0, 320.0, 220.0);
    let mut spec = Spec {
        appearance: Default::default(),
        id: "utility".into(),
        title: "卡片".into(),
        x: 0,
        y: 0,
        width: 320,
        height: 220,
        locked: false,
        dark: false,
        embedded: false,
    };
    spec.appearance.corner_radius = 18;

    for (module, expected_mode) in [
        (Module::Search, InputMode::Search),
        (Module::Schedule, InputMode::AddTask),
        (Module::QuickNote, InputMode::QuickNote),
    ] {
        let v = View {
            module: Some(module),
            interaction: Interaction::Smart,
            page_id: "p".into(),
            ..Default::default()
        };
        let hits = painting::controls(&spec, &v, area, 0);
        assert!(
            hits.iter()
                .any(|(_, h)| *h == Hit::InlineInput(expected_mode)),
            "missing inline input bar for {module:?}"
        );
    }

    spec.appearance.set_capsule(true);
    let cap_area = Rect::from_size(0.0, 0.0, 260.0, 40.0);

    let mut pomo_view = View {
        module: Some(Module::Pomodoro),
        page_id: "pomo".into(),
        ..Default::default()
    };
    pomo_view.live.timer = "18:42".into();
    pomo_view.live.title = "完成架构评审".into();
    let mut pomo_list = DrawList::new();
    painting::paint(&mut pomo_list, &spec, &pomo_view, cap_area, 0, None, None);
    assert!(pomo_list.finish().is_ok());
    assert!(pomo_list.cmds().iter().any(|c| match c {
        DrawCmd::Text { text, .. } | DrawCmd::ScaledText { text, .. } => text.contains("🍅"),
        _ => false,
    }));
    assert!(pomo_list.cmds().iter().any(|c| match c {
        DrawCmd::Text { text, .. } | DrawCmd::ScaledText { text, .. } => text.contains("18:42"),
        _ => false,
    }));
}
