use super::*;
use crate::base::parse_base_document;
use std::io::Write;

#[test]
fn notion_zip_strips_uuids_dedups_all_csv_rewrites_links_and_builds_valid_base() {
    let root = crate::test_support::TempWorkspace::new("mochi-notion-test-");
    let ws = root.join("ws");
    let lib_dir = ws.join("知识库");
    fs::create_dir_all(ws.join(".mochi")).unwrap();
    fs::create_dir_all(&lib_dir).unwrap();
    fs::create_dir_all(root.join("src")).unwrap();

    let zip_path = root.join("src/Notion-Export.zip");
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);

    let mut inner_buf = Cursor::new(Vec::new());
    {
        let mut inner = zip::ZipWriter::new(&mut inner_buf);
        inner
            .start_file("Project Hub a1b2c3d4e5f60718293a4b5c6d7e8f90.md", opts)
            .unwrap();
        inner
            .write_all(
                b"# Project Hub\n\nSee [Tasks](Tasks%2011112222333344445555666677778888.csv) and [Spec](Project%20Hub%20a1b2c3d4e5f60718293a4b5c6d7e8f90/Design%20Spec%20abcdef01-2345-6789-abcd-ef0123456789.md) and ![diagram](Project%20Hub%20a1b2c3d4e5f60718293a4b5c6d7e8f90/arch.png).\n",
            )
            .unwrap();
        inner
            .start_file(
                "Project Hub a1b2c3d4e5f60718293a4b5c6d7e8f90/Design Spec abcdef01-2345-6789-abcd-ef0123456789.md",
                opts,
            )
            .unwrap();
        inner.write_all(b"# Design Spec\n").unwrap();
        inner
            .start_file(
                "Project Hub a1b2c3d4e5f60718293a4b5c6d7e8f90/arch.png",
                opts,
            )
            .unwrap();
        inner.write_all(b"PNGDATA").unwrap();

        let csv = "\u{feff}Name,Done,Due,Estimate,Status,Tags,URL,Spec\n\
\"Launch v1\",Yes,\"November 15, 2026\",8,In Progress,\"frontend, urgent\",https://example.com,Design Spec (Project%20Hub%20a1b2c3d4e5f60718293a4b5c6d7e8f90/Design%20Spec%20abcdef01-2345-6789-abcd-ef0123456789.md)\n\
\"Polish UI\",No,2026-11-20,3,In Progress,ui,https://example.org,Design Spec (abcdef0123456789abcdef0123456789)\n";
        inner
            .start_file("Tasks 11112222333344445555666677778888.csv", opts)
            .unwrap();
        inner.write_all(csv.as_bytes()).unwrap();
        inner
            .start_file("Tasks 11112222333344445555666677778888_all.csv", opts)
            .unwrap();
        inner.write_all(b"Name,Done\nLaunch v1,Yes\n").unwrap();
        inner
            .start_file(
                "Tasks 11112222333344445555666677778888/Launch v1 99998888777766665555444433332222.md",
                opts,
            )
            .unwrap();
        inner.write_all(b"# Launch v1 Subpage\n").unwrap();
        inner.finish().unwrap();
    }
    {
        let mut outer = zip::ZipWriter::new(fs::File::create(&zip_path).unwrap());
        outer.start_file("Export-nested.zip", opts).unwrap();
        outer.write_all(&inner_buf.into_inner()).unwrap();
        outer.finish().unwrap();
    }

    let report = super::super::copy_paths(&[zip_path], &lib_dir);
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    assert_eq!(report.imported.len(), 1);

    let imported_root = &report.imported[0];
    let hub_md = fs::read_to_string(imported_root.join("Project Hub.md")).unwrap();
    assert!(hub_md.contains("./Tasks.mcb"), "{hub_md}");
    assert!(hub_md.contains("./Project Hub/Design Spec.md"), "{hub_md}");
    assert!(hub_md.contains("./Project Hub/arch.png"), "{hub_md}");
    assert!(imported_root.join("Tasks.mcb").is_file());
    assert!(!imported_root.join("Tasks (1).mcb").exists());

    let base =
        parse_base_document(&fs::read_to_string(imported_root.join("Tasks.mcb")).unwrap()).unwrap();
    let table = &base.tables[0];
    assert_eq!(table.records.len(), 2);
    let ftypes: HashMap<&str, FieldType> = table
        .fields
        .iter()
        .map(|f| (f.name.as_str(), f.field_type))
        .collect();
    assert_eq!(ftypes.get("Name"), Some(&FieldType::Text));
    assert_eq!(ftypes.get("Done"), Some(&FieldType::Checkbox));
    assert_eq!(ftypes.get("Due"), Some(&FieldType::Date));
    assert_eq!(ftypes.get("Estimate"), Some(&FieldType::Number));
    assert_eq!(ftypes.get("Status"), Some(&FieldType::SingleSelect));
    assert_eq!(ftypes.get("Tags"), Some(&FieldType::MultiSelect));
    assert_eq!(ftypes.get("URL"), Some(&FieldType::Url));
    assert_eq!(ftypes.get("Spec"), Some(&FieldType::Document));
    assert_eq!(ftypes.get("关联页面"), Some(&FieldType::Document));
    assert_eq!(table.views.len(), 2);
}
