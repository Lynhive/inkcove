use super::{parse, serialize, template, Content, MindMapDocument, NodePosition};

#[test]
fn freeplane_extensions_and_xml_order_survive_a_roundtrip() {
    let source = r#"<?xml version="1.0" encoding="UTF-8"?>
<!-- before map -->
<map version="1.0.1" xmlns:fp="urn:freeplane" extra="A&amp;B">
  <attribute_registry custom="v"><attribute_name NAME="tag"><attribute_value VALUE="t"/></attribute_name></attribute_registry>
  <node TEXT="Map &amp; Plan" ID="ID_1" fp:custom="x &amp; y" FOLDED="true">
    <!-- node comment -->
    <fp:future first="1" second="2">x&amp;y<![CDATA[raw<]]><inner a="b"/></fp:future>
    <richcontent TYPE="NODE"><html><body><p>Rich <b>title</b></p><p>second</p></body></html></richcontent>
    <node TEXT="child" ID="ID_2" POSITION="left" vendor="keep"></node>
  </node>
</map>
<?after target?>"#;

    let document = parse(source).unwrap();
    assert_eq!(
        document.node_title(&[]).as_deref(),
        Some("Rich title\nsecond")
    );
    assert_eq!(document.node_title(&[0]).as_deref(), Some("child"));
    assert_eq!(document.node_position(&[0]), Some(NodePosition::Left));

    let node = document.node_at(&[]).unwrap();
    assert_eq!(
        node.attributes,
        vec![
            ("TEXT".into(), "Map & Plan".into()),
            ("ID".into(), "ID_1".into()),
            ("fp:custom".into(), "x & y".into()),
            ("FOLDED".into(), "true".into()),
        ]
    );
    let child_element_names = node
        .content
        .iter()
        .filter_map(|content| match content {
            Content::Element(element) => Some(element.name.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        child_element_names,
        vec!["fp:future", "richcontent", "node"]
    );

    let serialized = serialize(&document).unwrap();
    assert!(serialized.contains("xmlns:fp=\"urn:freeplane\""));
    assert!(serialized.contains("first=\"1\" second=\"2\""));
    assert!(serialized.contains("<!-- node comment -->"));
    assert!(serialized.contains("<![CDATA[raw<]]>"));
    assert_eq!(parse(&serialized).unwrap(), document);
}

#[test]
fn special_characters_and_attribute_whitespace_roundtrip() {
    let title = "R&D <plan> \"quoted\" 'apostrophe'\nsecond\tcolumn\rreturn";
    let source = template(title);
    assert!(source.contains("&amp;"));
    assert!(source.contains("&lt;"));
    assert!(source.contains("&quot;"));
    assert!(source.contains("&#10;"));
    assert!(source.contains("&#9;"));
    assert!(source.contains("&#13;"));
    let parsed = parse(&source).unwrap();
    assert_eq!(parsed.node_title(&[]).as_deref(), Some(title));
    assert_eq!(parse(&serialize(&parsed).unwrap()).unwrap(), parsed);
}

#[test]
fn template_is_a_minimal_versioned_map() {
    let document = parse(&template("Mind map")).unwrap();
    assert_eq!(document.root().name, "map");
    assert_eq!(document.root().attribute("version"), Some("1.0.1"));
    assert_eq!(document.node_id(&[]), Some("ID_1"));
    assert_eq!(document.node_title(&[]).as_deref(), Some("Mind map"));
}

#[test]
fn structural_and_node_operations_keep_paths_and_ids_consistent() {
    let mut document = MindMapDocument::new("Root");
    let first = document.add_child(&[], "First").unwrap();
    document
        .set_position(&first, Some(NodePosition::Left))
        .unwrap();
    let second = document.add_sibling(&first, "Second").unwrap();
    let grandchild = document.add_child(&first, "Grandchild").unwrap();

    assert_eq!(first, vec![0]);
    assert_eq!(second, vec![1]);
    assert_eq!(grandchild, vec![0, 0]);
    assert_eq!(document.node_children(&[]).unwrap(), vec![vec![0], vec![1]]);
    assert_eq!(document.node_id(&[]), Some("ID_1"));
    assert_eq!(document.node_id(&first), Some("ID_2"));
    assert_eq!(document.node_id(&second), Some("ID_3"));
    assert_eq!(document.node_id(&grandchild), Some("ID_4"));
    assert_eq!(document.node_position(&second), Some(NodePosition::Left));
    assert_eq!(
        document.node_position(&grandchild),
        Some(NodePosition::Left)
    );

    document.set_folded(&first, true).unwrap();
    assert_eq!(document.node_folded(&first), Some(true));
    document.set_title(&grandchild, "Updated").unwrap();
    assert_eq!(document.node_title(&grandchild).as_deref(), Some("Updated"));
    document.remove_node(&second).unwrap();
    assert!(document.node_at(&[1]).is_none());
    assert!(document.remove_node(&[]).is_err());
    assert!(document.set_title(&[8], "missing").is_err());

    let saved = serialize(&document).unwrap();
    assert_eq!(parse(&saved).unwrap(), document);
}

#[test]
fn title_edit_removes_only_rich_node_title_and_preserves_other_content() {
    let source = r#"<map version="1.0.1"><node TEXT="old" ID="ID_1"><richcontent TYPE="NODE"><html><body><p>old title</p></body></html></richcontent><richcontent TYPE="NOTE"><html><body>keep note</body></html></richcontent><future x="y"/></node></map>"#;
    let mut document = parse(source).unwrap();
    document.set_title(&[], "新标题 & plain").unwrap();
    assert_eq!(document.node_title(&[]).as_deref(), Some("新标题 & plain"));
    let node = document.node_at(&[]).unwrap();
    assert_eq!(node.child_elements_named("richcontent").count(), 1);
    assert_eq!(
        node.child_elements_named("richcontent")
            .next()
            .unwrap()
            .attribute("TYPE"),
        Some("NOTE")
    );
    assert!(node.child_elements_named("future").next().is_some());
    let serialized = serialize(&document).unwrap();
    assert!(!serialized.contains("old title"));
    assert!(serialized.contains("keep note"));
}

#[test]
fn adding_root_children_balances_left_and_right_sides() {
    let mut document = MindMapDocument::new("Root");
    let first = document.add_child(&[], "First").unwrap();
    let second = document.add_child(&[], "Second").unwrap();
    let third = document.add_child(&[], "Third").unwrap();
    assert_eq!(document.node_position(&first), Some(NodePosition::Right));
    assert_eq!(document.node_position(&second), Some(NodePosition::Left));
    assert_eq!(document.node_position(&third), Some(NodePosition::Right));
}

#[test]
fn parser_rejects_malformed_maps_dtds_non_utf8_and_overdeep_xml() {
    let invalid = [
        "",
        "not xml",
        "<other version=\"1\"><node TEXT=\"x\"/></other>",
        "<map><node TEXT=\"missing version\"/></map>",
        "<map version=\"1\"/>",
        "<map version=\"1\"><node></map>",
        "<map version=\"1\"><node/><node/></map>",
        "<map version=\"1\"><node TEXT=\"&unknown;\"/></map>",
        "<!DOCTYPE map><map version=\"1\"><node/></map>",
        "<?xml version=\"1.0\" encoding=\"ISO-8859-1\"?><map version=\"1\"><node/></map>",
        "<!-- prior --><?xml version=\"1.0\"?><map version=\"1\"><node/></map>",
    ];
    for source in invalid {
        assert!(parse(source).is_err(), "accepted invalid source: {source}");
    }

    let mut deep = String::from("<map version=\"1.0.1\"><node TEXT=\"root\">");
    for _ in 0..255 {
        deep.push_str("<extension>");
    }
    for _ in 0..255 {
        deep.push_str("</extension>");
    }
    deep.push_str("</node></map>");
    assert!(
        parse(&deep).is_err(),
        "accepted XML deeper than the parser limit"
    );
}

#[test]
fn edits_reject_xml_forbidden_title_characters() {
    let mut document = MindMapDocument::new("Root");
    assert!(document.set_title(&[], "bad\u{0}title").is_err());
    assert!(document.add_child(&[], "bad\u{1}title").is_err());
    assert!(document
        .set_link(&[], Some("inkcove://bad\u{0}link"))
        .is_err());
}

#[test]
fn mochi_links_and_reparenting_preserve_subtrees_and_reject_cycles() {
    let mut document = MindMapDocument::new("Root");
    let first = document.add_child(&[], "First").unwrap();
    let second = document.add_child(&[], "Second").unwrap();
    let child_of_first = document.add_child(&first, "Sub").unwrap();

    let url = "inkcove://obj_abc123?block=blk_9&view=preview";
    document.set_link(&child_of_first, Some(url)).unwrap();
    assert_eq!(document.node_link(&child_of_first), Some(url));

    let serialized = serialize(&document).unwrap();
    assert!(serialized.contains("LINK=\"inkcove://obj_abc123?block=blk_9&amp;view=preview\""));
    let mut reloaded = parse(&serialized).unwrap();
    assert_eq!(reloaded.node_link(&child_of_first), Some(url));

    // Reject moving root or moving onto self/descendant
    assert!(reloaded.reparent_node(&[], &first, None).is_err());
    assert!(reloaded.reparent_node(&first, &first, None).is_err());
    assert!(reloaded
        .reparent_node(&first, &child_of_first, None)
        .is_err());

    // Move `first` (&[0]) onto `second` (&[1]) — sibling shift adjusts target &[1] -> &[0].
    reloaded.set_folded(&second, true).unwrap();
    let moved_path = reloaded.reparent_node(&first, &second, None).unwrap();
    assert_eq!(moved_path, vec![0, 0]);
    assert_eq!(reloaded.node_title(&[0]).as_deref(), Some("Second"));
    assert_eq!(reloaded.node_folded(&[0]), Some(false));
    assert_eq!(reloaded.node_title(&moved_path).as_deref(), Some("First"));
    assert_eq!(reloaded.node_title(&[0, 0, 0]).as_deref(), Some("Sub"));
    assert_eq!(reloaded.node_link(&[0, 0, 0]), Some(url));
    assert_eq!(
        reloaded.node_position(&moved_path),
        Some(NodePosition::Left)
    );
    assert_eq!(reloaded.node_position(&[0, 0, 0]), Some(NodePosition::Left));

    // Move `Sub` (&[0, 0, 0]) directly onto Root's Right side
    let promoted = reloaded
        .reparent_node(&[0, 0, 0], &[], Some(NodePosition::Right))
        .unwrap();
    assert_eq!(promoted, vec![1]);
    assert_eq!(reloaded.node_title(&promoted).as_deref(), Some("Sub"));
    assert_eq!(reloaded.node_position(&promoted), Some(NodePosition::Right));
    assert_eq!(reloaded.node_link(&promoted), Some(url));

    reloaded.set_link(&promoted, None).unwrap();
    assert_eq!(reloaded.node_link(&promoted), None);
}
