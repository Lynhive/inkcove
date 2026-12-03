use super::*;

#[test]
fn cached_shapes_keep_styles_and_positions_after_a_geometry_failure() {
    let styles = [
        ShapeStyle::Stroke,
        ShapeStyle::Fill(IconFill::Rgb(0x123456)),
        ShapeStyle::Fill(IconFill::CurrentColor),
    ];
    let shapes = styles.map(|style| IconShape {
        cmds: icons::parse_path("M0 0L10 0L10 10Z"),
        style,
        fill_rule: FillRule::Nonzero,
    });
    let mut index = 0;
    let cached = cache_shapes(&shapes, |_| {
        let result = (index != 1).then_some(index);
        index += 1;
        result
    });
    assert_eq!(cached.len(), shapes.len());
    assert_eq!(cached[0].geometry, Some(0));
    assert_eq!(cached[1].geometry, None);
    assert_eq!(cached[2].geometry, Some(2));
    for (actual, expected) in cached.iter().zip(styles) {
        assert_eq!(actual.style, expected);
    }
}

#[test]
fn filled_d2d_paths_respect_svg_nonzero_and_evenodd_rules() {
    use windows::Win32::Graphics::Direct2D::{
        D2D1CreateFactory, D2D1_FACTORY_TYPE_SINGLE_THREADED,
    };
    // SAFETY: 在当前测试线程创建单线程 Direct2D 工厂，不跨线程共享。
    let factory: ID2D1Factory =
        unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None).unwrap() };
    // 两个同向方形重叠：nonzero 填中心，evenodd 留中心镂空。
    let cmds = icons::parse_path("M0 0H20V20H0Z M5 5H15V15H5Z");
    let nonzero = build_geometry_styled(&factory, &cmds, true, FillRule::Nonzero).unwrap();
    let evenodd = build_geometry_styled(&factory, &cmds, true, FillRule::EvenOdd).unwrap();
    let hollow = build_geometry(&factory, &cmds).unwrap();
    // SAFETY: 所有路径几何均已完成 `sink.Close()`，在同一测试线程执行命中查询。
    unsafe {
        assert!(nonzero
            .FillContainsPoint(pt(10.0, 10.0), None, 0.25)
            .unwrap()
            .as_bool());
        assert!(!evenodd
            .FillContainsPoint(pt(10.0, 10.0), None, 0.25)
            .unwrap()
            .as_bool());
        assert!(evenodd
            .FillContainsPoint(pt(2.0, 2.0), None, 0.25)
            .unwrap()
            .as_bool());
        assert!(!hollow
            .FillContainsPoint(pt(2.0, 2.0), None, 0.25)
            .unwrap()
            .as_bool());
    }
}

#[test]
fn all_catalog_paths_build_as_d2d_geometries() {
    use windows::Win32::Graphics::Direct2D::{
        D2D1CreateFactory, D2D1_FACTORY_TYPE_SINGLE_THREADED,
    };
    // SAFETY: 在当前测试线程创建单线程 Direct2D 工厂用于验证全部图标目录。
    let factory: ID2D1Factory =
        unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None).unwrap() };
    for icon in icons::catalog() {
        let cached = CachedIcon::build(&factory, icon);
        assert_eq!(cached.view_box, icons::view_box(icon));
        assert_eq!(cached.shapes.len(), icons::lookup(icon).unwrap().len());
        for (index, shape) in cached.shapes.iter().enumerate() {
            assert!(shape.geometry.is_some(), "{} 路径 {index} 无法构建", icon.0);
        }
    }
}
