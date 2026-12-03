use crate::ui::{
    background,
    draw::{DrawCmd, DrawList},
    layout::Rect,
    theme,
};

use super::*;

const GEMINI_PURCHASING_POWER: &str = r##"{
  "title": "10万元在不同选择下的真实购买力变化",
  "metrics": [
    {
      "label": "纯现金期末购买力",
      "formula": "principal / pow(1 + inflation / 100, years)",
      "prefix": "¥",
      "decimals": 0
    },
    {
      "label": "低息存款期末购买力",
      "formula": "principal * pow(1.015, years) / pow(1 + inflation / 100, years)",
      "prefix": "¥",
      "decimals": 0
    },
    {
      "label": "均值投资期末购买力",
      "formula": "principal * pow(1 + invest_rate / 100, years) / pow(1 + inflation / 100, years)",
      "prefix": "¥",
      "decimals": 0,
      "tone": "positive"
    }
  ],
  "chart": {
    "type": "area",
    "yLabel": "实际购买力",
    "xLabel": "持有时间（年）",
    "prefix": "¥",
    "xRange": { "from": 0, "to": "years", "step": 1 },
    "series": [
      {
        "name": "均值投资（实际购买力）",
        "formula": "principal * pow(1 + invest_rate / 100, x) / pow(1 + inflation / 100, x)",
        "color": "#7dd3fc",
        "area": true
      },
      {
        "name": "低息存款 1.5%（实际购买力）",
        "formula": "principal * pow(1.015, x) / pow(1 + inflation / 100, x)",
        "color": "#facc15"
      },
      {
        "name": "纯现金 0%（实际购买力）",
        "formula": "principal / pow(1 + inflation / 100, x)",
        "color": "#f472b6"
      }
    ]
  },
  "controlsTitle": "调整长期均值假设",
  "presets": [
    { "label": "高通胀冲击", "values": { "inflation": 6, "invest_rate": 5 } },
    { "label": "长期稳健", "values": { "inflation": 2, "invest_rate": 8 } }
  ],
  "controls": [
    { "id": "principal", "label": "初始本金", "min": 10000, "max": 500000, "step": 10000, "default": 100000, "prefix": "¥" },
    { "id": "inflation", "label": "年均通胀率 (%)", "min": 0, "max": 10, "step": 0.5, "default": 3, "suffix": "%" },
    { "id": "invest_rate", "label": "投资年化均值 (%)", "min": 0, "max": 15, "step": 0.5, "default": 7, "suffix": "%" },
    { "id": "years", "label": "时间跨度（年）", "min": 5, "max": 40, "step": 1, "default": 20 }
  ],
  "footnote": "*所有曲线均已扣除通胀水分，展示折算为今日物价的真实购买力。"
}"##;

const MINIMAL_INLINE_CHART: &str = r##"{
  "type": "line",
  "variant": "minimal",
  "yMin": 45,
  "yMax": 105,
  "suffix": "万元",
  "x": ["现在", "5年", "10年", "15年", "20年"],
  "series": [
    {
      "name": "真实购买力",
      "values": [100, 88.6, 78.4, 69.4, 61.4],
      "color": "#a78bfa",
      "dots": true
    }
  ],
  "footnote": "仅为数学情景，并非通胀预测。"
}"##;

#[test]
fn gemini_purchasing_power_formulas_match_financial_benchmarks_and_live_drag() {
    let w = WidgetHandle::new("购买力", GEMINI_PURCHASING_POWER);
    assert_eq!(w.metric_values(), vec!["¥55,368", "¥74,572", "¥214,255"]);
    assert!(!w.is_modified());

    let h = measure_height(GEMINI_PURCHASING_POWER, 680.0).expect("valid height");
    let area = Rect::new(20.0, 30.0, 700.0, 30.0 + h);
    let mut list = DrawList::default();
    let palette = *theme::tokens().palette(true);
    w.paint(&mut list, area, &palette);

    // 拖动第 0 个滑块（初始本金）到最右端 500,000：三项 KPI 实时翻 5 倍
    let track = w.slider_track(0).expect("principal slider");
    assert!(w.press(area, track.left + 2.0, (track.top + track.bottom) * 0.5));
    assert!(w.drag_to(track.right + 10.0, (track.top + track.bottom) * 0.5));
    assert!(w.release());
    assert_eq!(w.var("principal"), Some(500_000.0));
    assert_eq!(
        w.metric_values(),
        vec!["¥276,838", "¥372,860", "¥1,071,275"]
    );
    assert!(w.is_modified());

    // 重绘后出现右上角「重置」按钮，点击即可一键恢复默认假设
    list = DrawList::default();
    w.paint(&mut list, area, &palette);
    let reset = w
        .reset_rect()
        .expect("reset button visible after modification");
    assert!(!w.press(
        area,
        (reset.left + reset.right) * 0.5,
        (reset.top + reset.bottom) * 0.5
    ));
    assert!(!w.is_modified());
    assert_eq!(w.var("principal"), Some(100_000.0));
    assert_eq!(w.metric_values(), vec!["¥55,368", "¥74,572", "¥214,255"]);
}

#[test]
fn minimal_inline_chart_renders_clean_haloed_dots_and_hover_crosshair() {
    let spec = parse_spec(MINIMAL_INLINE_CHART).unwrap();
    assert_eq!(spec.variant, Variant::Minimal);

    let h = measure_height(MINIMAL_INLINE_CHART, 560.0).unwrap();
    let area = Rect::new(0.0, 0.0, 560.0, h);
    let w = WidgetHandle::new("图表", MINIMAL_INLINE_CHART);
    let mut list = DrawList::default();
    let palette = *theme::tokens().palette(false);
    w.paint(&mut list, area, &palette);

    // 5 个数据点各画外圈光晕圆 + 内圈色彩圆 = 10 个 Circle 指令
    let circles = list
        .cmds()
        .iter()
        .filter(|c| matches!(c, DrawCmd::Circle { .. }))
        .count();
    assert_eq!(circles, 10);

    // 悬停在图表中部吸附到第 2 个点（"10年" -> 78.4万元）并渲染悬浮提示卡
    let plot = w.plot_rect().unwrap();
    let changed = w.hover(
        area,
        (plot.left + plot.right) * 0.5,
        (plot.top + plot.bottom) * 0.5,
    );
    assert!(changed);
    assert_eq!(w.hovered_point(), Some(2));

    let mut hover_list = DrawList::default();
    w.paint(&mut hover_list, area, &palette);
    assert!(hover_list.cmds().iter().any(|cmd| matches!(
        cmd,
        DrawCmd::Text { text, .. } if text.contains("78.4万元")
    )));
}

#[test]
fn narrow_sidebar_reflows_controls_to_single_column_and_resists_wallpaper_bleed() {
    let wide_h = measure_height(GEMINI_PURCHASING_POWER, 720.0).unwrap();
    let narrow_h = measure_height(GEMINI_PURCHASING_POWER, 340.0).unwrap();
    // 窄侧栏自动把 2×2 滑块网格排成 4 行单列，高度显著大于宽屏双列
    assert!(narrow_h > wide_h + 90.0, "wide={wide_h}, narrow={narrow_h}");

    let area = Rect::new(0.0, 0.0, 340.0, narrow_h);
    let w = WidgetHandle::new("购买力", GEMINI_PURCHASING_POWER);
    let mut list = DrawList::default();
    let base = *theme::tokens().palette(true);
    w.paint(&mut list, area, &base);
    background::apply(&mut list, "wall.jpg", (1920, 1080), area, &base);
    assert!(
        !list
            .cmds()
            .iter()
            .any(|c| matches!(c, DrawCmd::WallpaperSurface { .. })),
        "generative UI card must never be rewritten into a hollow WallpaperSurface"
    );
}

#[test]
fn streaming_title_extraction_and_donut_bar_specs_work() {
    let partial = "{\n  \"title\": \"2026 资产配置比例\",\n  \"slices\": [{\"label\": \"权益\"";
    assert_eq!(
        extract_streaming_title(partial).as_deref(),
        Some("2026 资产配置比例")
    );

    let donut = r#"{
      "title": "资产配置",
      "type": "donut",
      "suffix": "%",
      "slices": [
        { "label": "指数基金", "value": 55 },
        { "label": "国债逆回购", "value": 30 },
        { "label": "现金储备", "value": 15 }
      ]
    }"#;
    let w = WidgetHandle::new("资产配置", donut);
    let h = measure_height(donut, 480.0).unwrap();
    let mut list = DrawList::default();
    w.paint(
        &mut list,
        Rect::new(0.0, 0.0, 480.0, h),
        theme::tokens().palette(true),
    );
    assert!(list.cmds().iter().any(|cmd| matches!(
        cmd,
        DrawCmd::Text { text, .. } if text == "100%"
    )));
}
