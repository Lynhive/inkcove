//! AI 回复中的富内容：翻页、运行和操作互动演示、停止，以及齿轮菜单开关。
use super::*;
use crate::ui::ai_markdown::UiAction;
use mochi_core::ai::session::{AiConversation, AiStoredMessage};

const DEMO: &str = r#"```html
<!doctype html>
<html><head><meta name="mochi-interactive" content="height=260"><title>计数器</title></head>
<body>
<p id="status">还没点击</p>
<button id="go">点我</button>
<script>
document.getElementById('go').addEventListener('click', () => {
  document.getElementById('status').textContent = '已经点击';
});
</script>
</body></html>
```"#;

struct Fixture {
    app: App,
    root: PathBuf,
    _root_dir: tempfile::TempDir,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        crate::ui::settings_values::reset();
    }
}

fn fixture() -> Fixture {
    // SAFETY: 为当前线程幂等初始化 COM 套间，传入空保留指针符合 Win32 契约。
    let _com = mochi_platform::com::ComGuard::sta().ok();
    let root_dir = tempfile::tempdir().unwrap();
    let root = root_dir.path().to_path_buf();
    let settings = Arc::new(mochi_core::settings::SettingsService::new(Some(
        root.join("settings.json"),
    )));
    let mut app = App::with_settings(settings).unwrap();
    app.state.ai_panel_open = true;
    app.state.right_panel = RightPanel::Assistant;
    let list = (1..=7)
        .map(|i| format!("- [文档 {i}](inkcove://open?path=docs%2F{i}.md)"))
        .collect::<Vec<_>>()
        .join("\n");
    app.ai.panel.active = Some(AiConversation {
        id: "rich-reply".into(),
        title: "富内容".into(),
        messages: vec![AiStoredMessage::new(
            "assistant",
            &format!("相关文档：\n\n{list}\n\n试试这个演示：\n\n{DEMO}"),
        )],
        ..Default::default()
    });
    let _ = app.renderer.prepare_snapshot(1400, 1400, 96.0).unwrap();
    app.paint(HWND::default()).unwrap();
    Fixture {
        app,
        root,
        _root_dir: root_dir,
    }
}

fn assistant_message(app: &App) -> usize {
    app.ai
        .layout
        .messages
        .iter()
        .position(|m| m.role == "assistant")
        .unwrap()
}

/// 回复内控件在屏幕上的中心点。
fn action_point(app: &App, wanted: impl Fn(&UiAction) -> bool) -> Option<(f32, f32)> {
    let index = assistant_message(app);
    let message = &app.ai.layout.messages[index];
    let origin = app.ai.layout.body_origin(index, app.ai.panel.scroll)?;
    message
        .body
        .ui_actions(Some(&message.horizontal))
        .into_iter()
        .find(|(_, action)| wanted(action))
        .map(|(r, _)| {
            (
                origin.0 + (r.left + r.right) / 2.0,
                origin.1 + (r.top + r.bottom) / 2.0,
            )
        })
}

fn click(app: &mut App, (x, y): (f32, f32)) {
    app.on_click(x, y);
    app.end_drag_at(x, y);
    app.paint(HWND::default()).unwrap();
}

#[test]
fn reply_controls_page_lists_and_run_stop_embedded_demos() {
    let mut f = fixture();

    // 完整 HTML 演示进入视口后自动运行，无需额外点击“点击运行”。
    assert_eq!(f.app.ai.panel.embeds.len(), 1);

    // 翻到第二页后，同一位置的行指向第 6 篇文档。
    let next = action_point(&f.app, |a| matches!(a, UiAction::Page { page: 1, .. })).unwrap();
    // 内部 UI 动作（翻页、运行演示）绝不触发链接预览或整卡蓝色悬停遮罩。
    assert!(f.app.hovered_link(next.0, next.1).is_none());
    click(&mut f.app, next);
    let index = assistant_message(&f.app);
    let message = &f.app.ai.layout.messages[index];
    assert!(message.horizontal.values().any(|v| *v == 1.0));
    assert!(action_point(&f.app, |a| matches!(a, UiAction::Page { page: 0, .. })).is_some());

    let message = &f.app.ai.layout.messages[index];
    let anchor = message.body.embeds()[0].anchor;
    let key = crate::ui::ai_embeds::Key {
        session: f.app.ai.layout.session_id.clone(),
        message: message.scroll_key.clone(),
        anchor,
    };
    let state = f.app.ai.panel.embeds.get(&key).unwrap();
    assert!(state.started());
    let area = state.last_area().unwrap();
    assert_eq!(area.height(), 260.0);

    // 鼠标悬停在运行中 HTML 演示的任意位置，不会产生链接预览（mochi-ai-ui:run/...）或整卡选中遮罩。
    let blank_pt = (area.left + 20.0, area.bottom - 14.0);
    f.app.on_mouse_move(blank_pt.0, blank_pt.1);
    f.app.paint(HWND::default()).unwrap();
    assert!(f.app.hovered_link(blank_pt.0, blank_pt.1).is_none());
    assert!(f.app.ai.panel.hover_content.is_none());
    assert!(
        !f.app.list.cmds().iter().any(|cmd| matches!(
            cmd,
            crate::ui::draw::DrawCmd::Text { text, .. } if text.contains("mochi-ai-ui:")
        )),
        "internal UI link target must never leak into rendered preview"
    );
    assert_eq!(
        f.app.cursor_for(blank_pt.0, blank_pt.1),
        Some(windows::Win32::UI::WindowsAndMessaging::IDC_ARROW)
    );

    // 点击演示里的按钮：按钮处为手型光标，脚本收到 click 并修改页面。
    let go = state.element_by_id("go").unwrap();
    let (entries, _, _) = state.layout_entries(area);
    let (button, _) = entries
        .into_iter()
        .find(|(_, hit)| {
            *hit == crate::ui::interactive::Hit::Element(
                go,
                crate::ui::interactive::Control::Button,
            )
        })
        .unwrap();
    let button_pt = (
        (button.left + button.right) / 2.0,
        (button.top + button.bottom) / 2.0,
    );
    assert_eq!(
        f.app.cursor_for(button_pt.0, button_pt.1),
        Some(windows::Win32::UI::WindowsAndMessaging::IDC_HAND)
    );
    click(&mut f.app, button_pt);
    assert!(state.errors().is_empty(), "{:?}", state.errors());
    assert!(format!("{:?}", state.dom()).contains("已经点击"));
    // 点击演示不会开始文字选择。
    assert!(f.app.ai.panel.text_selection.is_none());

    // 右上角的停止按钮释放运行时，且重绘不会自动重启用户主动停止的演示；
    // 停止态悬停同样不显示链接预览或整卡蓝色选中遮罩，点击后可手动重新运行。
    click(&mut f.app, (area.right - 21.0, area.top + 21.0));
    assert!(f.app.ai.panel.embeds.is_empty());
    f.app.paint(HWND::default()).unwrap();
    assert!(f.app.ai.panel.embeds.is_empty());
    let run = action_point(&f.app, |a| matches!(a, UiAction::RunEmbed { .. })).unwrap();
    assert!(f.app.hovered_link(run.0, run.1).is_none());
    click(&mut f.app, run);
    assert_eq!(f.app.ai.panel.embeds.len(), 1);
}

#[test]
fn gear_switches_are_independent_and_turning_html_off_stops_demos() {
    let mut f = fixture();
    assert_eq!(f.app.ai.panel.embeds.len(), 1);

    let gear = f.app.ai.layout.rect_of(assistant::Hit::Settings).unwrap();
    click(
        &mut f.app,
        (
            (gear.left + gear.right) / 2.0,
            (gear.top + gear.bottom) / 2.0,
        ),
    );
    let html = f.app.ai.layout.rect_of(assistant::Hit::RenderHtml).unwrap();
    click(
        &mut f.app,
        (
            (html.left + html.right) / 2.0,
            (html.top + html.bottom) / 2.0,
        ),
    );
    assert!(f.app.ai.panel.show_gear, "toggling keeps the menu open");
    assert!(!crate::ui::settings_values::boolean(
        mochi_core::ai::rich_response::HTML_SETTING,
        true
    ));
    assert!(crate::ui::settings_values::boolean(
        mochi_core::ai::rich_response::IMAGES_SETTING,
        true
    ));
    assert!(f.app.ai.panel.embeds.is_empty());
    let index = assistant_message(&f.app);
    assert!(f.app.ai.layout.messages[index].body.embeds().is_empty());
    assert!(action_point(&f.app, |a| matches!(a, UiAction::RunEmbed { .. })).is_none());
    // 对象列表与 HTML 开关无关。
    assert!(action_point(&f.app, |a| matches!(a, UiAction::Page { .. })).is_some());

    let images = f
        .app
        .ai
        .layout
        .rect_of(assistant::Hit::RenderImages)
        .unwrap();
    click(
        &mut f.app,
        (
            (images.left + images.right) / 2.0,
            (images.top + images.bottom) / 2.0,
        ),
    );
    assert!(!crate::ui::settings_values::boolean(
        mochi_core::ai::rich_response::IMAGES_SETTING,
        true
    ));
}

#[test]
fn generative_ui_widget_streams_drags_sliders_hovers_and_migrates_on_commit() {
    let mut f = fixture();
    let widget_json = r##"{
  "title": "10万元在不同选择下的真实购买力变化",
  "metrics": [
    { "label": "纯现金期末购买力", "formula": "principal / pow(1 + inflation / 100, years)", "prefix": "¥", "decimals": 0 },
    { "label": "均值投资期末购买力", "formula": "principal * pow(1 + invest_rate / 100, years) / pow(1 + inflation / 100, years)", "prefix": "¥", "decimals": 0, "tone": "positive" }
  ],
  "chart": {
    "type": "area",
    "yLabel": "实际购买力",
    "xLabel": "持有时间（年）",
    "prefix": "¥",
    "xRange": { "from": 0, "to": "years", "step": 1 },
    "series": [
      { "name": "均值投资", "formula": "principal * pow(1 + invest_rate / 100, x) / pow(1 + inflation / 100, x)", "color": "#7dd3fc", "area": true },
      { "name": "纯现金 0%", "formula": "principal / pow(1 + inflation / 100, x)", "color": "#f472b6" }
    ]
  },
  "controlsTitle": "调整长期均值假设",
  "controls": [
    { "id": "principal", "label": "初始本金", "min": 10000, "max": 500000, "step": 10000, "default": 100000, "prefix": "¥" },
    { "id": "inflation", "label": "年均通胀率 (%)", "min": 0, "max": 10, "step": 0.5, "default": 3, "suffix": "%" },
    { "id": "invest_rate", "label": "投资年化均值 (%)", "min": 0, "max": 15, "step": 0.5, "default": 7, "suffix": "%" },
    { "id": "years", "label": "时间跨度（年）", "min": 5, "max": 40, "step": 1, "default": 20 }
  ],
  "footnote": "*所有曲线均已扣除通胀水分。"
}"##;

    f.app.ai.panel.embeds.clear();
    f.app.ai.panel.active = Some(AiConversation {
        id: "gen-ui-session".into(),
        title: "购买力推演".into(),
        messages: vec![AiStoredMessage::new("user", "10万元放20年会怎样？")],
        ..Default::default()
    });

    // 1. 流式未闭合围栏：展示提取标题的「正在生成…」占位卡，绝不裸露半截 JSON 源码
    let mut streaming = crate::ui::assistant::Streaming::default();
    streaming.content = format!("先看推演：\n\n```mochi-widget\n{}", &widget_json[..180]);
    f.app.ai.panel.streaming = Some(streaming);
    f.app.paint(HWND::default()).unwrap();
    let msg_idx = assistant_message(&f.app);
    assert!(!f.app.ai.layout.messages[msg_idx].body.embeds()[0].ready);
    assert_eq!(
        f.app.ai.layout.messages[msg_idx].body.embeds()[0].title,
        "10万元在不同选择下的真实购买力变化"
    );
    assert!(f.app.ai.panel.embeds.is_empty());

    // 2. 围栏闭合但流式仍在输出总结段落：立即激活原生可交互卡片
    let full_markdown =
        format!("先看推演：\n\n```mochi-widget\n{widget_json}\n```\n\n长期差距显著。");
    f.app.ai.panel.streaming.as_mut().unwrap().content = full_markdown.clone();
    f.app.paint(HWND::default()).unwrap();
    let msg_idx = assistant_message(&f.app);
    let anchor = f.app.ai.layout.messages[msg_idx].body.embeds()[0].anchor;
    let stream_key = crate::ui::ai_embeds::Key {
        session: Some("gen-ui-session".into()),
        message: "streaming".into(),
        anchor,
    };
    let widget = f
        .app
        .ai
        .panel
        .embeds
        .get_widget(&stream_key)
        .expect("widget active during stream");
    assert_eq!(widget.metric_values(), vec!["¥55,368", "¥214,255"]);
    // 已激活的原生图表/组件不再绘制底层的“点击运行 / 播放按钮”占位卡，避免 Minimal 透明底板透出重叠残影。
    let run_label = mochi_i18n::text("surfaces.markdown.embed_run");
    assert!(
        !f.app.list.cmds().iter().any(|cmd| matches!(
            cmd,
            crate::ui::draw::DrawCmd::Text { text, .. } if text == run_label
        )),
        "active widget must not paint underlying embed placeholder"
    );

    // 3. 在离屏布局中将“初始本金”滑块拖到最右端，途中让指针离开滑块所在行。
    let track = widget.slider_track(0).unwrap();
    let cy = (track.top + track.bottom) * 0.5;
    assert_eq!(
        f.app.cursor_for(track.left + 8.0, cy),
        Some(windows::Win32::UI::WindowsAndMessaging::IDC_HAND)
    );
    f.app.on_click(track.left + 4.0, cy);
    f.app.on_mouse_move(track.right + 12.0, cy - 80.0);
    f.app.end_drag_at(track.right + 12.0, cy - 80.0);
    f.app.paint(HWND::default()).unwrap();
    assert_eq!(widget.var("principal"), Some(500_000.0));
    assert_eq!(widget.metric_values(), vec!["¥276,838", "¥1,071,275"]);
    assert!(f.app.ai.panel.text_selection.is_none());

    // 4. 悬停在绘图区产生准星吸附，箭头光标，且不触发链接预览
    let plot = widget.plot_rect().unwrap();
    let plot_mid = (
        (plot.left + plot.right) * 0.5,
        (plot.top + plot.bottom) * 0.5,
    );
    f.app.on_mouse_move(plot_mid.0, plot_mid.1);
    f.app.paint(HWND::default()).unwrap();
    assert_eq!(widget.hovered_point(), Some(10));
    assert!(f.app.hovered_link(plot_mid.0, plot_mid.1).is_none());
    assert_eq!(
        f.app.cursor_for(plot_mid.0, plot_mid.1),
        Some(windows::Win32::UI::WindowsAndMessaging::IDC_ARROW)
    );

    // 5. 流式结束落盘为持久化消息（`streaming` -> `id:...`）：滑块修改状态平滑迁移不丢失
    f.app.ai.panel.streaming = None;
    let mut committed = AiStoredMessage::new("assistant", &full_markdown);
    committed.set("id", serde_json::json!("persisted-msg-1"));
    f.app
        .ai
        .panel
        .active
        .as_mut()
        .unwrap()
        .messages
        .push(committed);
    f.app.paint(HWND::default()).unwrap();

    let committed_key = crate::ui::ai_embeds::Key {
        session: Some("gen-ui-session".into()),
        message: "id:persisted-msg-1".into(),
        anchor,
    };
    let migrated = f
        .app
        .ai
        .panel
        .embeds
        .get_widget(&committed_key)
        .expect("migrated widget");
    assert_eq!(migrated.var("principal"), Some(500_000.0));
    assert_eq!(migrated.metric_values(), vec!["¥276,838", "¥1,071,275"]);
}

#[test]
fn copy_code_button_on_stopped_embed_card_does_not_trigger_run_embed() {
    let mut f = fixture();
    assert_eq!(f.app.ai.panel.embeds.len(), 1);

    let index = assistant_message(&f.app);
    let message = &f.app.ai.layout.messages[index];
    let anchor = message.body.embeds()[0].anchor;
    let key = crate::ui::ai_embeds::Key {
        session: f.app.ai.layout.session_id.clone(),
        message: message.scroll_key.clone(),
        anchor,
    };
    let area = f
        .app
        .ai
        .panel
        .embeds
        .get(&key)
        .unwrap()
        .last_area()
        .unwrap();

    // 停止运行，回到「点击运行」占位卡。
    click(&mut f.app, (area.right - 21.0, area.top + 21.0));
    assert!(f.app.ai.panel.embeds.is_empty());

    // 找到卡片右上角的「复制代码」按钮。
    let message = &f.app.ai.layout.messages[index];
    let origin = f
        .app
        .ai
        .layout
        .body_origin(index, f.app.ai.panel.scroll)
        .unwrap();
    let (_, hit_rect, _) = message
        .body
        .copy_targets()
        .find(|(_, _, kind)| *kind == crate::ui::ai_markdown::CopyKind::Code)
        .expect("embed card copy code target");
    let copy_pt = (
        origin.0 + (hit_rect.left + hit_rect.right) * 0.5,
        origin.1 + (hit_rect.top + hit_rect.bottom) * 0.5,
    );

    assert!(f.app.hovered_link(copy_pt.0, copy_pt.1).is_none());
    click(&mut f.app, copy_pt);
    // 点击「复制代码」不应被整卡 RunEmbed 链接截获而重新启动演示。
    assert!(
        f.app.ai.panel.embeds.is_empty(),
        "clicking copy code on embed card must not launch the embed"
    );
}
