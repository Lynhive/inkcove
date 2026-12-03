use std::collections::HashSet;

use super::*;

fn sample(fill: &str, rule: Option<serde_json::Value>) -> serde_json::Value {
    let mut shape = serde_json::json!({ "d": "M0 0L32 0L32 32Z", "fill": fill });
    if let Some(rule) = rule {
        shape["fillRule"] = rule;
    }
    serde_json::json!({
        "version": 1,
        "icons": [{
            "id": "TestIcon", "label": "测试", "category": "测试",
            "style": "color", "viewBox": 32, "shapes": [shape]
        }]
    })
}

#[test]
fn every_pictogram_has_valid_filled_paths_and_metadata() {
    let data: serde_json::Value = serde_json::from_str(RAW).unwrap();
    let mut ids = HashSet::new();
    let mut colors = 0;
    let mut solids = 0;
    for entry in data["icons"].as_array().unwrap() {
        let id = entry["id"].as_str().unwrap();
        assert!(ids.insert(id), "重复的图标 id: {id}");
        assert!(
            !super::super::table().contains_key(id),
            "新 id 覆盖了 Lucide: {id}"
        );
        let icon = super::super::named(id).unwrap();
        assert_eq!(icon.0, id);
        let asset = get(icon).unwrap();
        assert!(!asset.label.trim().is_empty(), "{id} 缺少显示名");
        assert!(!asset.category.trim().is_empty(), "{id} 缺少类别");
        assert_eq!(super::super::label(icon), asset.label);
        assert_eq!(super::super::category(icon), asset.category);
        assert_eq!(super::super::style_label(icon), asset.style.label());
        let search_terms = super::super::search_terms(icon);
        assert!(search_terms.contains(id));
        for field in ["label", "category", "labelEn", "sourcePath"] {
            if let Some(value) = entry.get(field).and_then(|value| value.as_str()) {
                assert!(search_terms.contains(value), "{id} 搜索文本遗漏 {field}");
            }
        }
        for field in ["search_terms", "tags"] {
            if let Some(values) = entry.get(field).and_then(|value| value.as_array()) {
                for value in values {
                    assert!(
                        search_terms.contains(value.as_str().unwrap()),
                        "{id} 搜索文本遗漏 {value}"
                    );
                }
            }
        }
        assert!(
            asset.view_box.is_finite() && asset.view_box > 0.0,
            "{id} 视图盒无效"
        );
        assert_eq!(
            super::super::view_box(icon),
            entry["viewBox"].as_f64().unwrap() as f32
        );
        assert_eq!(
            asset.shapes.len(),
            entry["shapes"].as_array().unwrap().len()
        );
        assert!(!asset.shapes.is_empty(), "{id} 缺少形状");
        match asset.style {
            Style::Color => colors += 1,
            Style::Solid => solids += 1,
        }
        for (shape, source) in asset.shapes.iter().zip(entry["shapes"].as_array().unwrap()) {
            let d = source["d"].as_str().unwrap();
            assert!(valid_path_syntax(d), "{id} SVG 路径语法无效: {d}");
            assert!(valid_commands(&shape.cmds), "{id} 路径为空或含非有限坐标");
            let fill = parse_fill(source["fill"].as_str().unwrap()).unwrap();
            assert_eq!(shape.style, ShapeStyle::Fill(fill));
            if asset.style == Style::Solid {
                assert_eq!(fill, IconFill::CurrentColor, "{id} 实心图标没有使用主题色");
            }
            assert_eq!(
                shape.fill_rule,
                match source["fillRule"].as_str() {
                    Some("evenodd") => FillRule::EvenOdd,
                    None | Some("nonzero") => FillRule::Nonzero,
                    other => panic!("{id} 的填充规则无效: {other:?}"),
                }
            );
        }
    }
    assert!(colors >= 64, "彩色图案只有 {colors} 个");
    assert!(solids >= 64, "实心图案只有 {solids} 个");
    assert_eq!(ids.len(), table().len());
}

#[test]
fn catalog_has_unique_ids_and_orders_color_solid_then_classic() {
    let catalog = super::super::catalog();
    let mut seen = HashSet::new();
    let mut previous: Option<(u8, &str)> = None;
    for icon in catalog {
        assert!(seen.insert(icon.0), "目录重复: {}", icon.0);
        let group = match get(icon).map(|asset| asset.style) {
            Some(Style::Color) => 0,
            Some(Style::Solid) => 1,
            None => 2,
        };
        let current = (group, icon.0);
        if let Some(previous) = previous {
            assert!(previous < current, "目录没有按样式和 id 排序");
        }
        previous = Some(current);
    }
    assert_eq!(seen.len(), table().len() + super::super::table().len());
}

#[test]
fn lucide_stable_names_and_stroke_styles_remain_compatible() {
    for (id, shapes) in super::super::table() {
        let icon = super::super::named(id).unwrap();
        assert_eq!(icon.0, id);
        assert_eq!(super::super::lookup(icon).unwrap(), shapes);
        assert_eq!(super::super::view_box(icon), super::super::VIEW_BOX);
        assert_eq!(super::super::label(icon), id);
        assert_eq!(super::super::category(icon), "经典");
        assert_eq!(super::super::style_label(icon), "线条");
        assert_eq!(super::super::search_terms(icon), id);
        for shape in shapes {
            assert_eq!(shape.style, ShapeStyle::Stroke);
            assert_eq!(shape.fill_rule, FillRule::Nonzero);
        }
    }
    assert!(super::super::named("DefinitelyNotAnIcon").is_none());
}

#[test]
fn svg_fill_defaults_to_nonzero_and_preserves_explicit_evenodd() {
    let default = parse_table(&sample("#123456", None).to_string()).unwrap();
    assert_eq!(default["TestIcon"].shapes[0].fill_rule, FillRule::Nonzero);
    let evenodd = parse_table(&sample("currentColor", Some("evenodd".into())).to_string()).unwrap();
    assert_eq!(evenodd["TestIcon"].shapes[0].fill_rule, FillRule::EvenOdd);
    assert_eq!(
        evenodd["TestIcon"].shapes[0].style,
        ShapeStyle::Fill(IconFill::CurrentColor)
    );
}

#[test]
fn english_names_source_basenames_and_aliases_are_cached_for_search() {
    let mut data = sample("#123456", None);
    data["icons"][0]["labelEn"] = "Books".into();
    data["icons"][0]["sourcePath"] = "assets/fill/books-fill.svg".into();
    data["icons"][0]["search_terms"] = serde_json::json!(["书籍", "读书", "reading"]);
    data["icons"][0]["tags"] = serde_json::json!(["library"]);
    let table = parse_table(&data.to_string()).unwrap();
    for term in [
        "TestIcon",
        "测试",
        "Books",
        "books-fill.svg",
        "书籍",
        "读书",
        "reading",
        "library",
    ] {
        assert!(
            table["TestIcon"].search_terms.contains(term),
            "遗漏搜索词 {term}"
        );
    }
}

#[test]
fn malformed_resources_are_rejected_without_silently_dropping_shapes() {
    for fill in ["none", "#123", "#12345678", "#12345g", "rgb(1,2,3)"] {
        assert!(
            parse_table(&sample(fill, None).to_string()).is_none(),
            "接受了错误颜色: {fill}"
        );
    }
    for rule in [
        serde_json::json!("unknown"),
        serde_json::json!(3),
        serde_json::Value::Null,
    ] {
        assert!(parse_table(&sample("#123456", Some(rule)).to_string()).is_none());
    }
    for path in [
        "",
        "M0 0",
        "L0 0L1 1",
        "M0 0L1",
        "M0 0X1 1",
        "M0 0L1e99 2",
        "M0 0A1 1 0 2 0 3 3",
    ] {
        let mut data = sample("#123456", None);
        data["icons"][0]["shapes"][0]["d"] = path.into();
        assert!(
            parse_table(&data.to_string()).is_none(),
            "接受了错误路径: {path}"
        );
    }
    for view_box in [0, -1] {
        let mut data = sample("#123456", None);
        data["icons"][0]["viewBox"] = view_box.into();
        assert!(parse_table(&data.to_string()).is_none());
    }
    let mut duplicate = sample("#123456", None);
    let entry = duplicate["icons"][0].clone();
    duplicate["icons"].as_array_mut().unwrap().push(entry);
    assert!(parse_table(&duplicate.to_string()).is_none());
}

#[test]
fn compact_numbers_and_all_supported_svg_commands_are_validated() {
    assert!(valid_path_syntax(
        "M.5.5l1-1h2v3c1 2 3 4 5 6s1 2 3 4q1 2 3 4t1 2a3 4 90 1 0 5 6z"
    ));
    assert!(valid_path_syntax("m1e-2 2E+1 L3 4Z"));
}
