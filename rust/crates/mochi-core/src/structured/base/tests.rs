use super::*;
#[test]
fn base_references_validate_format_convert_and_search_display_labels() {
    let note = "inkcove://open?path=%E7%AC%94%E8%AE%B0%2F%E5%A4%8D%E4%B9%A0.md";
    let block = "inkcove://block?path=%E7%AC%94%E8%AE%B0%2F%E5%A4%8D%E4%B9%A0.md&id=block_00000000-0000-4000-8000-000000000001&label=%E5%A4%8D%E4%B9%A0%E5%9D%97";
    let record = "inkcove://open?path=study.mcb&table=t&record=r&field=f";
    let task="inkcove://open?path=schedule&kind=task&item=task-1&label=%E5%A4%8D%E4%B9%A0%E8%AE%A1%E5%88%92";
    assert_eq!(format_base_reference(note), "复习");
    assert_eq!(format_base_reference(record), "study.mcb · r");
    assert_eq!(format_base_reference(task), "复习计划");
    for url in [
        note,
        block,
        record,
        task,
        "inkcove://open?path=C%3A%2Foutside.pdf",
        "inkcove://open?path=study.mcb&table=t&field=f",
        "inkcove://open?path=notes&kind=directory",
    ] {
        assert!(is_valid_base_reference(url), "{url}");
    }
    for url in [
        "inkcove://open?path=../secret",
        "inkcove://open?path=%2E%2E%2Fsecret",
        "inkcove://open?path=x&path=y",
        "inkcove://open?path=%GG",
        "inkcove://open?path=%FF",
        "inkcove://open?path=x%00",
        "inkcove://open?path=note.md&table=t",
        "inkcove://open?path=study.mcb&record=r",
        "inkcove://open?path=schedule&kind=task",
        "inkcove://open?path=x&kind=directory&item=i",
        "inkcove://open?path=x#heading",
        " inkcove://open?path=x",
        "inkcove://open?path=x&label=",
    ] {
        assert!(!is_valid_base_reference(url), "accepted {url}");
    }
    let mut document = create_base_document();
    let table = &mut document.tables[0];
    let field = create_base_field(FieldType::Reference, "学习材料");
    let field_id = field.id.clone();
    table.fields.push(field);
    let mut row = BaseRecord {
        id: "row".into(),
        ..Default::default()
    };
    row.values
        .insert(field_id.clone(), json!([note, task, block]));
    table.records.push(row);
    assert_eq!(
        get_view_records(table, &table.views[0], "复习计划").len(),
        1
    );
    assert_eq!(get_view_records(table, &table.views[0], "task-1").len(), 0);
    assert_eq!(
        format_cell_value(&table.fields[1], &table.records[0].values[&field_id]),
        "复习, 复习计划, 复习块"
    );
    assert_eq!(
        parse_base_document(&serialize_base_document(&document).unwrap()).unwrap(),
        document
    );
    document.tables[0].records[0]
        .values
        .insert(field_id.clone(), json!([note, note]));
    assert!(serialize_base_document(&document).is_err());
    document.tables[0].records[0]
        .values
        .insert(field_id.clone(), json!([note]));
    assert_eq!(
        convert_base_field_type(&mut document.tables[0], &field_id, FieldType::Text).unwrap(),
        0
    );
    assert_eq!(
        document.tables[0].records[0].values[&field_id],
        json!("复习")
    );
    document.tables[0].records[0]
        .values
        .insert(field_id.clone(), json!(note));
    assert_eq!(
        convert_base_field_type(&mut document.tables[0], &field_id, FieldType::Reference).unwrap(),
        0
    );
    assert_eq!(
        document.tables[0].records[0].values[&field_id],
        json!([note])
    );
}

#[test]
fn document_field_only_accepts_document_objects_and_round_trips() {
    let note = "inkcove://open?path=notes%2Fstudy.md";
    let block = "inkcove://block?path=notes%2Fstudy.md&id=block_00000000-0000-4000-8000-000000000001&label=%E5%AE%9E%E9%AA%8C%E5%9D%97";
    let task = "inkcove://open?path=schedule&kind=task&item=task-1";
    assert!(is_valid_document_reference(note));
    assert!(is_valid_document_reference(block));
    assert_eq!(format_base_reference(block), "实验块");
    assert!(!is_valid_document_reference(task));
    let mut document = create_base_document();
    let field = create_base_field(FieldType::Document, "文档");
    let field_id = field.id.clone();
    document.tables[0].fields.push(field);
    document.tables[0].records.push(BaseRecord {
        id: "document-row".into(),
        values: [(field_id.clone(), json!([note, block]))]
            .into_iter()
            .collect(),
        ..Default::default()
    });
    let raw = serialize_base_document(&document).unwrap();
    assert_eq!(parse_base_document(&raw).unwrap(), document);
    document.tables[0].records[0]
        .values
        .insert(field_id.clone(), json!([task]));
    assert!(serialize_base_document(&document).is_err());
}

use serde_json::json;

const FIXTURE: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../../tests/fixtures/base-v1.mcb"
));
fn fixture() -> BaseDocument {
    parse_base_document(FIXTURE).unwrap()
}
fn ids(table: &BaseTable, view: &BaseView, search: &str) -> Vec<String> {
    get_view_records(table, view, search)
        .iter()
        .map(|r| r.id.clone())
        .collect()
}

#[test]
fn base_time_cells_validate_calendar_minute_precision_and_order() {
    let mut document = create_base_document();
    let table = &mut document.tables[0];
    table
        .fields
        .push(create_base_field(FieldType::DateTime, "时间点"));
    table
        .fields
        .push(create_base_field(FieldType::DateRange, "时间段"));
    let point = table.fields[1].id.clone();
    let range = table.fields[2].id.clone();
    let mut record = BaseRecord {
        id: create_id("record"),
        ..Default::default()
    };
    record
        .values
        .insert(point.clone(), json!("2000-02-29T00:00"));
    record.values.insert(
        range.clone(),
        json!(["2026-09-12T09:00", "2026-09-12T18:30"]),
    );
    table.records.push(record);
    let raw = serialize_base_document(&document).unwrap();
    assert_eq!(parse_base_document(&raw).unwrap(), document);
    let original = serde_json::to_value(&document).unwrap();
    for invalid in [
        "0000-01-01T00:00",
        "1900-02-29T12:00",
        "2026-02-30T00:00",
        "2026-09-12T24:00",
        "2026-09-12T23:60",
        "2026-09-12",
        "2026-09-12 09:00",
        "2026-09-12T09:00:00",
        "2026-09-12T09:00Z",
        "2026-09-12T09:00+08:00",
        "2026-9-12T09:00",
        "123456789中01:00",
        "2026-09-中T09:00",
        "2026-09-12T中:00",
        "éééééT09:00",
        "2026-00中T09:00",
    ] {
        let mut value = original.clone();
        value["tables"][0]["records"][0]["values"][&point] = json!(invalid);
        assert!(
            parse_base_document(&value.to_string()).is_err(),
            "{invalid}"
        );
    }
    for invalid in [
        json!([]),
        json!(["2026-09-12T09:00"]),
        json!(["2026-09-12T09:00", "2026-09-12T18:00", "2026-09-13T00:00"]),
        json!(["2026-09-12", "2026-09-13"]),
        json!(["2026-09-12T18:00", "2026-09-12T09:00"]),
        json!("2026-09-12T09:00"),
        json!(["2026-09-12T09:00", null]),
    ] {
        let mut value = original.clone();
        value["tables"][0]["records"][0]["values"][&range] = invalid.clone();
        assert!(
            parse_base_document(&value.to_string()).is_err(),
            "{invalid}"
        );
    }
}
#[test]
fn base_time_ranges_format_sort_and_compare_as_ordered_endpoints() {
    let mut table = create_base_table("时间数据");
    let field = create_base_field(FieldType::DateRange, "时间段");
    let id = field.id.clone();
    table.fields.push(field);
    for (index, value) in [
        json!(["2026-09-12T09:00", "2026-09-12T12:00"]),
        json!(["2026-09-12T08:00", "2026-09-12T20:00"]),
        json!(["2026-09-12T09:00", "2026-09-12T10:00"]),
    ]
    .into_iter()
    .enumerate()
    {
        let mut record = BaseRecord {
            id: format!("r{index}"),
            ..Default::default()
        };
        record.values.insert(id.clone(), value);
        table.records.push(record);
    }
    let mut view = table.views[0].clone();
    view.sorts.push(BaseSort {
        field_id: id.clone(),
        direction: SortDirection::Asc,
        ..Default::default()
    });
    assert_eq!(ids(&table, &view, ""), vec!["r1", "r2", "r0"]);
    assert_eq!(
        format_cell_value(&table.fields[1], &table.records[0].values[&id]),
        "2026-09-12 09:00 至 2026-09-12 12:00"
    );
    for (value, expected) in [
        (json!(["2026-09-12T09:00", "2026-09-12T12:00"]), vec!["r0"]),
        (json!(["2026-09-12T12:00", "2026-09-12T09:00"]), vec![]),
        (json!("2026-09-12T09:00"), vec![]),
    ] {
        view.filters = vec![BaseFilter {
            field_id: id.clone(),
            operator: FilterOperator::Equals,
            value: Some(value),
            ..Default::default()
        }];
        assert_eq!(ids(&table, &view, ""), expected);
    }
    view.filters = vec![];
    assert_eq!(ids(&table, &view, "09:00 至"), vec!["r2", "r0"]);
}
#[test]
fn base_existing_field_conversion_preserves_labels_extensions_and_cleans_views() {
    let mut document = fixture();
    let table = &mut document.tables[0];
    let id = table.fields[3].id.clone();
    let old = table.fields[3].clone();
    let labels = table
        .records
        .iter()
        .map(|record| format_cell_value(&old, record.values.get(&id).unwrap_or(&Value::Null)))
        .collect::<Vec<_>>();
    convert_base_field_type(table, &id, FieldType::SingleSelect).unwrap();
    let field = table.fields[3].clone();
    for (record, label) in table.records.iter().zip(&labels) {
        assert_eq!(
            &format_cell_value(&field, record.values.get(&id).unwrap_or(&Value::Null),),
            label
        );
    }
    assert!(old
        .options
        .iter()
        .all(|option| field.options.contains(option)));
    assert_eq!(old.extra, field.extra);
    convert_base_field_type(table, &id, FieldType::Text).unwrap();
    assert!(table.fields[3].options.is_empty());
    for (record, label) in table.records.iter().zip(&labels) {
        assert_eq!(
            &format_cell_value(
                &table.fields[3],
                record.values.get(&id).unwrap_or(&Value::Null),
            ),
            label
        );
    }
    table.views[0].sorts.push(BaseSort {
        field_id: id.clone(),
        ..Default::default()
    });
    table.views[0].filters.push(BaseFilter {
        field_id: id.clone(),
        operator: FilterOperator::Contains,
        value: Some(json!("x")),
        ..Default::default()
    });
    convert_base_field_type(table, &id, FieldType::MultiSelect).unwrap();
    assert!(table.views[0].sorts.iter().all(|sort| sort.field_id != id));
    assert!(table.views[0]
        .filters
        .iter()
        .all(|filter| filter.field_id != id));
    assert!(serialize_base_document(&document).is_ok());
}
#[test]
fn base_field_conversion_normalizes_times_numbers_and_failed_values() {
    fn converted(text: &str, target: FieldType) -> Value {
        let mut table = create_base_table("数据表");
        let id = table.fields[0].id.clone();
        let mut record = BaseRecord {
            id: "record".into(),
            ..Default::default()
        };
        record.values.insert(id.clone(), json!(text));
        table.records.push(record);
        convert_base_field_type(&mut table, &id, target).unwrap();
        table.records[0].values[&id].clone()
    }
    assert_eq!(
        converted("2026-09-12", FieldType::DateTime),
        json!("2026-09-12T00:00")
    );
    assert_eq!(
        converted("2026-09-12", FieldType::DateRange),
        json!(["2026-09-12T00:00", "2026-09-12T23:59"])
    );
    assert_eq!(
        converted("2026-09-12 09:00 至 2026-09-12 10:30", FieldType::DateRange),
        json!(["2026-09-12T09:00", "2026-09-12T10:30"])
    );
    assert_eq!(
        converted("2026-09-12T09:00 → 2026-09-13T10:30", FieldType::Date),
        json!("2026-09-12")
    );
    assert_eq!(
        converted("2026-09-12T11:00 ~ 2026-09-12T10:00", FieldType::DateRange),
        Value::Null
    );
    assert_eq!(converted("175%", FieldType::Progress), json!(100.0));
    assert_eq!(converted("-20", FieldType::Progress), json!(0.0));
    assert_eq!(converted("1.2e3", FieldType::Number), json!(1200.0));
    assert_eq!(converted("NaN", FieldType::Number), Value::Null);
    assert_eq!(converted("  ", FieldType::SingleSelect), Value::Null);
    assert_eq!(converted("未勾选", FieldType::Checkbox), json!(false));
    let mut table = create_base_table("数据表");
    let id = table.fields[0].id.clone();
    let mut record = BaseRecord {
        id: "record".into(),
        ..Default::default()
    };
    record.values.insert(id.clone(), json!("not a date"));
    table.records.push(record);
    assert_eq!(
        convert_base_field_type(&mut table, &id, FieldType::DateTime).unwrap(),
        1
    );
    assert!(table.records[0].values[&id].is_null());
}

#[test]
fn base_field_conversion_preserves_missing_and_explicit_null_values() {
    let mut table = create_base_table("数据表");
    let id = table.fields[0].id.clone();
    for (index, value) in [
        None,
        Some(Value::Null),
        Some(json!("2026-09-12")),
        Some(json!("invalid")),
    ]
    .into_iter()
    .enumerate()
    {
        let mut record = BaseRecord {
            id: format!("record_{index}"),
            ..Default::default()
        };
        if let Some(value) = value {
            record.values.insert(id.clone(), value);
        }
        table.records.push(record);
    }
    assert_eq!(
        convert_base_field_type(&mut table, &id, FieldType::DateTime).unwrap(),
        1
    );
    assert!(!table.records[0].values.contains_key(&id));
    assert_eq!(table.records[1].values.get(&id), Some(&Value::Null));
    assert_eq!(table.records[2].values[&id], json!("2026-09-12T00:00"));
    assert_eq!(table.records[3].values.get(&id), Some(&Value::Null));
}

#[test]
fn base_empty_generic_document_and_unique_ids() {
    let document = create_base_document();
    assert_eq!(
        parse_base_document(&serialize_base_document(&document).unwrap()).unwrap(),
        document
    );
    assert_eq!(document.tables.len(), 1);
    assert!(document.tables[0].records.is_empty());
    assert_eq!(document.tables[0].fields.len(), 1);
    assert_eq!(document.tables[0].fields[0].field_type, FieldType::Text);
    assert_ne!(create_base_table("数据表").id, document.tables[0].id);
    assert!(create_base_field(FieldType::SingleSelect, "单选")
        .options
        .is_empty());
    assert!(parse_base_document(
        &serialize_base_document(&BaseDocument {
            tables: vec![BaseTable {
                views: vec![create_base_view("看板", ViewType::Board)],
                active_view_id: None,
                ..document.tables[0].clone()
            }],
            ..document
        })
        .unwrap()
    )
    .is_ok());
}

#[test]
fn base_fixture_roundtrips_all_fields_extensions_and_null_filter() {
    let document = fixture();
    assert_eq!(document.tables[0].fields.len(), 10);
    assert_eq!(document.tables[0].fields[8].field_type, FieldType::DateTime);
    assert_eq!(
        document.tables[0].fields[9].field_type,
        FieldType::DateRange
    );
    assert_eq!(
        parse_base_document(&serialize_base_document(&document).unwrap()).unwrap(),
        document
    );
    let original: Value = serde_json::from_str(FIXTURE).unwrap();
    let saved = serde_json::to_value(&document).unwrap();
    for path in [
        "/extension",
        "/tables/0/extension",
        "/tables/0/fields/0/extension",
        "/tables/0/fields/2/options/0/extension",
        "/tables/0/records/0/extension",
        "/tables/0/views/0/extension",
        "/tables/0/views/0/sorts/0/extension",
        "/tables/0/views/1/filters/0/extension",
    ] {
        assert_eq!(
            saved.pointer(path),
            original.pointer(path),
            "extension {path}"
        );
    }
    assert_eq!(
        document.tables[0].views[2].filters[0].value,
        Some(Value::Null)
    );
    assert_eq!(
        parse_base_document(&format!("\u{feff}{FIXTURE}")).unwrap(),
        document
    );
    assert!(parse_base_document(&FIXTURE.replace("\"version\": 1", "\"version\": 1e0")).is_ok());
}

#[test]
fn base_rejects_malformed_unsupported_and_invalid_references() {
    for (path, value) in [
        ("/format", json!("other")),
        ("/version", json!(2)),
        ("/tables", json!([])),
        ("/activeTableId", json!("missing")),
        ("/tables/0/fields", json!([])),
        ("/tables/0/fields/0/type", json!("unknown")),
        ("/tables/0/fields/0/width", json!(0)),
        ("/tables/0/fields/0/width", Value::Null),
        ("/tables/0/fields/2/options/0/color", json!("cyan")),
        ("/tables/0/records/0/values/name", json!(1)),
        ("/tables/0/records/0/values/amount", json!("2")),
        ("/tables/0/records/0/values/group", json!("missing")),
        ("/tables/0/records/0/values/tags", json!("tag_a")),
        ("/tables/0/records/0/values/tags", json!(["tag_a", "tag_a"])),
        ("/tables/0/records/0/values/tags", json!(["missing"])),
        ("/tables/0/records/0/values/day", json!("2025-02-29")),
        ("/tables/0/records/0/values/day", json!("1900-02-29")),
        ("/tables/0/records/0/values/day", json!("0000-01-01")),
        ("/tables/0/records/0/values/day", json!("2026-13-01")),
        ("/tables/0/records/0/values/checked", json!("false")),
        ("/tables/0/records/0/values/progress", json!(101)),
        ("/tables/0/records/0/values/progress", json!(-1)),
        ("/tables/0/views", json!([])),
        ("/tables/0/views/0/type", json!("unknown")),
        ("/tables/0/views/1/groupBy", json!("missing")),
        ("/tables/0/views/1/groupBy", json!("name")),
        ("/tables/0/views/0/sorts/0/fieldId", json!("missing")),
        ("/tables/0/views/0/sorts/0/direction", json!("up")),
        ("/tables/0/views/1/filters/0/fieldId", json!("missing")),
        ("/tables/0/views/1/filters/0/operator", json!("above")),
        ("/tables/0/views/1/filters/0/value", json!({})),
        ("/tables/0/activeViewId", json!("missing")),
    ] {
        let mut raw: Value = serde_json::from_str(FIXTURE).unwrap();
        *raw.pointer_mut(path).unwrap() = value;
        assert!(
            parse_base_document(&raw.to_string()).is_err(),
            "accepted invalid path {path}"
        );
    }
    let mut bad_formula: Value = serde_json::from_str(FIXTURE).unwrap();
    bad_formula
        .pointer_mut("/tables/0/fields/0")
        .unwrap()
        .as_object_mut()
        .unwrap()
        .insert("formula".into(), json!(123));
    assert!(parse_base_document(&bad_formula.to_string()).is_err());
    for path in [
        "/tables",
        "/tables/0/fields",
        "/tables/0/records",
        "/tables/0/views",
        "/tables/0/fields/2/options",
    ] {
        let mut raw: Value = serde_json::from_str(FIXTURE).unwrap();
        let array = raw.pointer_mut(path).unwrap().as_array_mut().unwrap();
        array.push(array[0].clone());
        assert!(
            parse_base_document(&raw.to_string()).is_err(),
            "accepted duplicate in {path}"
        );
    }
    let mut raw: Value = serde_json::from_str(FIXTURE).unwrap();
    raw["tables"][0]["records"][0]["values"]["missing"] = json!("x");
    assert!(parse_base_document(&raw.to_string()).is_err());
    let mut raw: Value = serde_json::from_str(FIXTURE).unwrap();
    raw["tables"][0]["views"][1]["filters"][0]
        .as_object_mut()
        .unwrap()
        .remove("value");
    assert!(parse_base_document(&raw.to_string()).is_err());
    assert!(parse_base_document("").is_err());
    assert!(parse_base_document("{}").is_err());
    assert!(parse_base_document(&FIXTURE.replace("\"amount\": 10", "\"amount\": 1e999")).is_err());
}

#[test]
fn base_queries_sort_numerically_with_stable_ties_and_empty_last() {
    let document = fixture();
    let table = &document.tables[0];
    let mut view = table.views[0].clone();
    assert_eq!(
        ids(table, &view, ""),
        ["record_b", "record_c", "record_a", "record_empty"]
    );
    view.sorts[0].direction = SortDirection::Desc;
    assert_eq!(
        ids(table, &view, ""),
        ["record_a", "record_b", "record_c", "record_empty"]
    );
    assert_eq!(
        table
            .records
            .iter()
            .map(|r| r.id.as_str())
            .collect::<Vec<_>>(),
        ["record_a", "record_b", "record_c", "record_empty"]
    );
}

#[test]
fn base_queries_sort_unicode_scalars_independently_of_locale() {
    let mut document = fixture();
    let table = &mut document.tables[0];
    table.records[0]
        .values
        .insert("name".into(), json!("\u{10000}"));
    table.records[1]
        .values
        .insert("name".into(), json!("\u{e000}"));
    table.records[2].values.insert("name".into(), json!("A"));
    table.views[0].sorts[0].field_id = "name".into();
    assert_eq!(
        ids(table, &table.views[0], ""),
        ["record_c", "record_b", "record_a", "record_empty"]
    );
}

#[test]
fn base_queries_search_labels_and_format_zero_false_and_tags() {
    let document = fixture();
    let table = &document.tables[0];
    assert_eq!(
        ids(table, &table.views[0], "ALPHA"),
        ["record_c", "record_a"]
    );
    assert_eq!(
        ids(table, &table.views[0], "标签甲"),
        ["record_b", "record_a"]
    );
    assert_eq!(
        format_cell_value(&table.fields[2], &json!("option_a")),
        "分组甲"
    );
    assert_eq!(
        format_cell_value(&table.fields[3], &json!(["tag_b", "tag_a"])),
        "标签乙, 标签甲"
    );
    assert_eq!(format_cell_value(&table.fields[5], &json!(false)), "false");
    assert_eq!(format_cell_value(&table.fields[7], &json!(0)), "0%");
    assert!(!is_cell_empty(&json!(false)));
    assert!(!is_cell_empty(&json!(0)));
    for (value, text) in [
        (1e21, "1e+21"),
        (1.25e22, "1.25e+22"),
        (1e-7, "1e-7"),
        (-1.25e-8, "-1.25e-8"),
        (1e-6, "0.000001"),
        (-0.0, "0"),
    ] {
        assert_eq!(format_cell_value(&table.fields[1], &json!(value)), text);
    }
}

#[test]
fn base_queries_typed_filters_match_typescript() {
    let document = fixture();
    let table = &document.tables[0];
    for (field, operator, value, expected) in [
        (
            "tags",
            FilterOperator::Equals,
            json!("tag_a"),
            vec!["record_a", "record_b"],
        ),
        (
            "tags",
            FilterOperator::Equals,
            json!(["tag_a", "tag_b"]),
            vec!["record_b"],
        ),
        (
            "group",
            FilterOperator::NotEquals,
            json!("option_a"),
            vec!["record_b", "record_c", "record_empty"],
        ),
        (
            "name",
            FilterOperator::Contains,
            json!("ALPHA"),
            vec!["record_a", "record_c"],
        ),
        (
            "group",
            FilterOperator::Contains,
            json!("分组甲"),
            vec!["record_a"],
        ),
        (
            "checked",
            FilterOperator::Equals,
            json!(false),
            vec!["record_a"],
        ),
        (
            "progress",
            FilterOperator::Equals,
            json!(0),
            vec!["record_c"],
        ),
        (
            "day",
            FilterOperator::Equals,
            Value::Null,
            vec!["record_c", "record_empty"],
        ),
        (
            "checked",
            FilterOperator::IsEmpty,
            Value::Null,
            vec!["record_empty"],
        ),
        (
            "tags",
            FilterOperator::IsEmpty,
            Value::Null,
            vec!["record_c", "record_empty"],
        ),
        (
            "progress",
            FilterOperator::IsNotEmpty,
            Value::Null,
            vec!["record_a", "record_b", "record_c"],
        ),
    ] {
        let view = BaseView {
            filters: vec![BaseFilter {
                field_id: field.into(),
                operator,
                value: Some(value),
                ..Default::default()
            }],
            sorts: vec![],
            ..table.views[0].clone()
        };
        assert_eq!(
            ids(table, &view, ""),
            expected,
            "filter {field} {operator:?}"
        );
    }
    let view = BaseView {
        filters: vec![
            BaseFilter {
                field_id: "checked".into(),
                operator: FilterOperator::Equals,
                value: Some(json!(true)),
                ..Default::default()
            },
            BaseFilter {
                field_id: "progress".into(),
                operator: FilterOperator::IsNotEmpty,
                ..Default::default()
            },
        ],
        ..table.views[0].clone()
    };
    assert_eq!(ids(table, &view, "alpha"), ["record_c"]);
}
