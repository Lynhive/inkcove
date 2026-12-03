use super::*;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Cursor, Write},
    path::PathBuf,
};

struct Fixture(crate::test_support::TempWorkspace);
impl Fixture {
    fn new() -> Self {
        Self(crate::test_support::TempWorkspace::new(
            "mochi-market-test-",
        ))
    }
    fn archive(&self, files: &[(&str, &str)], kind: &str) -> (Package, PathBuf) {
        self.archive_versioned(files, kind, "1.0.0")
    }
    fn archive_versioned(
        &self,
        files: &[(&str, &str)],
        kind: &str,
        version: &str,
    ) -> (Package, PathBuf) {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, content) in files {
            zip.start_file(*name, zip::write::SimpleFileOptions::default())
                .unwrap();
            zip.write_all(content.as_bytes()).unwrap();
        }
        let bytes = zip.finish().unwrap().into_inner();
        let mut package = package(kind);
        package.version = version.into();
        package.sha256 = Sha256::digest(&bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        package.size = bytes.len() as u64;
        let path = self.0.join(format!("{version}-{}", package.asset));
        fs::write(&path, bytes).unwrap();
        (package, path)
    }
}

fn package(kind: &str) -> Package {
    serde_json::from_value(serde_json::json!({"id":"coding-agent","kind":kind,"category":"template","title":"编码助手","version":"1.0.0","summary":"编码助手模版","asset":format!("coding-agent-{kind}.zip"),"sha256":"a".repeat(64)})).unwrap()
}
fn release(package: &Package) -> Release {
    Release {
        tag_name: "market-v1".into(),
        assets: vec![Asset {
            name: package.asset.clone(),
            browser_download_url: format!(
                "https://github.com/{REPOSITORY}/releases/download/market-v1/{}",
                package.asset
            ),
            size: 123,
        }],
    }
}

#[test]
fn marketplace_resolves_only_the_independent_asset_and_defaults_to_third_party() {
    assert_eq!(
        client().config().tls_config().provider(),
        ureq::tls::TlsProvider::NativeTls
    );
    let p = package("template");
    assert!(!p.official);
    let catalog = resolve_index(
        Index {
            schema_version: 1,
            packages: vec![p.clone()],
        },
        release(&p),
    )
    .unwrap();
    assert!(catalog.packages[0]
        .download_url
        .ends_with("coding-agent-template.zip"));
    assert_eq!(
        catalog.packages[0].install_command().unwrap(),
        "inkcove-community install template coding-agent"
    );
}
#[test]
fn marketplace_rejects_duplicate_missing_foreign_and_unsupported_catalog_assets() {
    let p = package("template");
    assert!(resolve_index(
        Index {
            schema_version: 1,
            packages: vec![p.clone(), p.clone()]
        },
        release(&p)
    )
    .is_err());
    assert!(resolve_index(
        Index {
            schema_version: 2,
            packages: vec![p.clone()]
        },
        release(&p)
    )
    .is_err());
    let mut rel = release(&p);
    rel.assets.clear();
    assert!(resolve_index(
        Index {
            schema_version: 1,
            packages: vec![p.clone()]
        },
        rel
    )
    .is_err());
    let mut rel = release(&p);
    rel.assets[0].browser_download_url = "https://example.com/package.zip".into();
    assert!(resolve_index(
        Index {
            schema_version: 1,
            packages: vec![p]
        },
        rel
    )
    .is_err());
}
#[test]
fn marketplace_installs_template_visible_in_template_center_and_preserves_existing() {
    let fixture = Fixture::new();
    let (p, archive) = fixture.archive(
        &[("编码助手.md", "# 编码助手"), ("assets/note.txt", "资源")],
        "template",
    );
    install_archive(&p, &archive, &fixture.0).unwrap();
    let templates = crate::templates::TemplateService::new(&fixture.0)
        .list()
        .unwrap();
    assert_eq!(templates.len(), 1);
    assert_eq!(templates[0].name, "编码助手");
    fs::write(&templates[0].path, "用户修改").unwrap();
    assert!(install_archive(&p, &archive, &fixture.0).is_err());
    assert_eq!(fs::read_to_string(&templates[0].path).unwrap(), "用户修改");
}
#[test]
fn marketplace_rejects_tampering_before_installing() {
    let fixture = Fixture::new();
    let (mut p, archive) = fixture.archive(&[("note.md", "original")], "template");
    p.sha256 = "0".repeat(64);
    assert!(install_archive(&p, &archive, &fixture.0).is_err());
    assert!(!fixture.0.join(".mochi").exists());
}
#[test]
fn marketplace_rejects_unsafe_archive_paths_before_writing() {
    for name in [
        "../escaped.md",
        "/escaped.md",
        "C:/escaped.md",
        "assets\\escaped.md",
        "assets/CON.txt",
        "assets/trailing./note.md",
    ] {
        let fixture = Fixture::new();
        let (p, archive) = fixture.archive(&[("valid.md", "ok"), (name, "bad")], "template");
        assert!(install_archive(&p, &archive, &fixture.0).is_err(), "{name}");
        assert!(!fixture.0.join(".mochi").exists());
    }
}
#[test]
fn marketplace_imported_workflow_is_available_but_not_scheduled() {
    let fixture = Fixture::new();
    let mut flow = crate::workflows::Workflow::blank();
    flow.name = "市场工作流".into();
    flow.trigger = crate::workflows::Trigger::Interval { minutes: 5 };
    let text = serde_json::to_string(&flow).unwrap();
    let (p, archive) = fixture.archive(&[("workflow.json", &text)], "workflow");
    install_archive(&p, &archive, &fixture.0).unwrap();
    let items = crate::workflows::Store::open(&fixture.0)
        .unwrap()
        .summaries()
        .unwrap();
    assert_eq!(items.len(), 1);
    assert!(!items[0].enabled);
    assert_ne!(items[0].id, flow.id);
}

#[test]
fn marketplace_imported_script_workflow_requires_local_approval_and_stays_unscheduled() {
    let fixture = Fixture::new();
    let mut flow = crate::workflows::Workflow::blank();
    flow.name = "脚本工作流".into();
    flow.trigger = crate::workflows::Trigger::Interval { minutes: 1 };
    let mut script_node = crate::workflows::Node::new("script1", "script", 120., 80.);
    script_node.config = serde_json::json!({"language": "cmd", "code": "@echo ok"});
    flow.nodes.insert(1, script_node);
    flow.edges = vec![
        crate::workflows::Edge {
            id: "e1".into(),
            source: "start".into(),
            target: "script1".into(),
            source_handle: None,
        },
        crate::workflows::Edge {
            id: "e2".into(),
            source: "script1".into(),
            target: "end".into(),
            source_handle: None,
        },
    ];
    let text = serde_json::to_string(&flow).unwrap();
    let (p, archive) = fixture.archive(&[("workflow.json", &text)], "workflow");
    install_archive(&p, &archive, &fixture.0).unwrap();
    let store = crate::workflows::Store::open(&fixture.0).unwrap();
    let items = store.summaries().unwrap();
    assert_eq!(items.len(), 1);
    assert!(!items[0].approved);
    assert!(!items[0].enabled);
    assert!(store
        .enqueue(&items[0].id, serde_json::json!({}), "manual", None)
        .is_err());
}
#[test]
fn marketplace_plugin_identity_must_match_catalog() {
    let fixture = Fixture::new();
    let manifest = r#"{"manifestVersion":2,"id":"different","name":"Other","version":"1.0.0"}"#;
    let (p, archive) = fixture.archive(&[("manifest.json", manifest)], "plugin");
    assert!(install_archive(&p, &archive, &fixture.0).is_err());
    assert!(!fixture.0.join(".mochi/plugins").exists());
}

#[test]
fn marketplace_installs_only_selected_native_plugin_and_preserves_existing() {
    let fixture = Fixture::new();
    let manifest = r#"{"manifestVersion":2,"id":"coding-agent","name":"Coding","version":"1.0.0"}"#;
    let (p, archive) = fixture.archive(&[("manifest.json", manifest), ("ui.json", "{}")], "plugin");
    install_archive(&p, &archive, &fixture.0).unwrap();
    let plugins = crate::plugins::PluginService::new(&fixture.0)
        .list()
        .unwrap();
    assert_eq!(plugins.len(), 1);
    assert_eq!(plugins[0].manifest.id, "coding-agent");
    assert!(install_archive(&p, &archive, &fixture.0).is_err());
    assert_eq!(
        fs::read_to_string(plugins[0].directory.join("ui.json")).unwrap(),
        "{}"
    );
}

#[test]
fn marketplace_version_comparison_handles_v_prefix_and_four_components() {
    assert_eq!(compare_versions("v1.0.0", "1.0.0"), Ordering::Equal);
    assert_eq!(compare_versions("1.2.0", "1.1.9"), Ordering::Greater);
    assert_eq!(compare_versions("1.10.0", "1.2.0"), Ordering::Greater);
    assert_eq!(compare_versions("1.0.0.1", "1.0.0"), Ordering::Greater);
    assert_eq!(compare_versions("0.9.5", "V1.0.0"), Ordering::Less);
}

#[test]
fn marketplace_plugin_and_template_status_lifecycle_and_auto_enable() {
    let fixture = Fixture::new();

    let manifest_v1 =
        r#"{"manifestVersion":2,"id":"coding-agent","name":"Coding","version":"1.0.0"}"#;
    let manifest_v2 =
        r#"{"manifestVersion":2,"id":"coding-agent","name":"Coding","version":"1.2.0"}"#;
    let (plugin_v1, plugin_zip_v1) = fixture.archive_versioned(
        &[("manifest.json", manifest_v1), ("ui.json", "{\"v\":1}")],
        "plugin",
        "1.0.0",
    );
    let (plugin_v2, plugin_zip_v2) = fixture.archive_versioned(
        &[("manifest.json", manifest_v2), ("ui.json", "{\"v\":2}")],
        "plugin",
        "1.2.0",
    );

    let (tpl_v1, tpl_zip_v1) =
        fixture.archive_versioned(&[("模版.md", "# v1")], "template", "1.0.0");
    let (tpl_v2, tpl_zip_v2) =
        fixture.archive_versioned(&[("模版.md", "# v2")], "template", "1.1.0");

    // 1. Initially NotInstalled (and must not create .mochi side-effects)
    let statuses = inspect_workspace_status(&fixture.0, &[plugin_v1.clone(), tpl_v1.clone()]);
    assert_eq!(
        statuses.get(&plugin_v1.key()),
        Some(&PackageStatus::NotInstalled)
    );
    assert_eq!(
        statuses.get(&tpl_v1.key()),
        Some(&PackageStatus::NotInstalled)
    );
    assert!(!fixture.0.join(".mochi").exists());

    // 2. Install v1 -> Installed, and plugin is auto-enabled even if pre-disabled
    let plugin_svc = crate::plugins::PluginService::new(&fixture.0);
    let _ = plugin_svc.set_enabled("coding-agent", false);

    let rec_plugin_v1 =
        install_or_update_archive(&plugin_v1, &plugin_zip_v1, &fixture.0, false).unwrap();
    assert_eq!(rec_plugin_v1.version, "1.0.0");
    let live = plugin_svc.list().unwrap();
    assert_eq!(live.len(), 1);
    assert!(live[0].enabled, "市场安装的插件应默认自动启用");

    let rec_tpl_v1 = install_or_update_archive(&tpl_v1, &tpl_zip_v1, &fixture.0, false).unwrap();
    assert_eq!(rec_tpl_v1.version, "1.0.0");

    let statuses = inspect_workspace_status(&fixture.0, &[plugin_v1.clone(), tpl_v1.clone()]);
    assert!(matches!(
        statuses.get(&plugin_v1.key()),
        Some(PackageStatus::Installed(r)) if r.version == "1.0.0"
    ));
    assert!(matches!(
        statuses.get(&tpl_v1.key()),
        Some(PackageStatus::Installed(r)) if r.version == "1.0.0"
    ));

    // 3. Catalog bumps to v2 / v1.1.0 -> UpdateAvailable
    let statuses = inspect_workspace_status(&fixture.0, &[plugin_v2.clone(), tpl_v2.clone()]);
    assert!(matches!(
        statuses.get(&plugin_v2.key()),
        Some(PackageStatus::UpdateAvailable { installed, latest_version })
            if installed.version == "1.0.0" && latest_version == "1.2.0"
    ));
    assert!(matches!(
        statuses.get(&tpl_v2.key()),
        Some(PackageStatus::UpdateAvailable { installed, latest_version })
            if installed.version == "1.0.0" && latest_version == "1.1.0"
    ));

    // Disable plugin before updating to verify update re-enables it
    plugin_svc.set_enabled("coding-agent", false).unwrap();

    // 4. In-place update with allow_update = true -> Installed at new version
    let rec_plugin_v2 =
        install_or_update_archive(&plugin_v2, &plugin_zip_v2, &fixture.0, true).unwrap();
    assert_eq!(rec_plugin_v2.version, "1.2.0");
    assert_eq!(
        fs::read_to_string(rec_plugin_v2.target_path.join("ui.json")).unwrap(),
        "{\"v\":2}"
    );
    assert!(plugin_svc.list().unwrap()[0].enabled);

    let rec_tpl_v2 = install_or_update_archive(&tpl_v2, &tpl_zip_v2, &fixture.0, true).unwrap();
    assert_eq!(rec_tpl_v2.version, "1.1.0");
    assert_eq!(
        fs::read_to_string(rec_tpl_v2.target_path.join("模版.md")).unwrap(),
        "# v2"
    );

    let statuses = inspect_workspace_status(&fixture.0, &[plugin_v2.clone(), tpl_v2.clone()]);
    assert!(matches!(
        statuses.get(&plugin_v2.key()),
        Some(PackageStatus::Installed(r)) if r.version == "1.2.0"
    ));
    assert!(matches!(
        statuses.get(&tpl_v2.key()),
        Some(PackageStatus::Installed(r)) if r.version == "1.1.0"
    ));

    // 5. Removing plugin directory from workspace reverts status to NotInstalled
    fs::remove_dir_all(&rec_plugin_v2.target_path).unwrap();
    let statuses = inspect_workspace_status(&fixture.0, &[plugin_v2.clone()]);
    assert_eq!(
        statuses.get(&plugin_v2.key()),
        Some(&PackageStatus::NotInstalled)
    );
}

#[test]
fn marketplace_extracts_content_package_and_tracks_ledger() {
    let fixture = Fixture::new();
    let (doc_pkg, doc_zip) =
        fixture.archive_versioned(&[("指南.md", "# 快速上手")], "document", "1.0.0");
    let record = install_or_update_archive(&doc_pkg, &doc_zip, &fixture.0, false).unwrap();
    assert!(record.target_path.is_file());
    assert_eq!(
        fs::read_to_string(&record.target_path).unwrap(),
        "# 快速上手"
    );

    let statuses = inspect_workspace_status(&fixture.0, &[doc_pkg.clone()]);
    assert!(matches!(
        statuses.get(&doc_pkg.key()),
        Some(PackageStatus::Installed(_))
    ));
}
