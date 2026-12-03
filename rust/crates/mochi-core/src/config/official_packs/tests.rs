use super::*;
#[cfg(not(feature = "microsoft-store"))]
use std::io::Write;

#[test]
fn empty_plugin_settings_keep_mainline_ai_and_agenda_available() {
    assert_eq!(parse_installed_packs(None), InstalledPacks::EMPTY);
    assert_eq!(parse_installed_packs(Some("")), InstalledPacks::EMPTY);
    assert_eq!(parse_installed_packs(Some("[]")), InstalledPacks::EMPTY);
    let packs = InstalledPacks::EMPTY;
    assert!(packs.needs_llm_providers());
    for mainline in [OfficialPackId::MochiAi, OfficialPackId::Agenda] {
        assert!(packs.supports(mainline));
        assert!(packs.contains(mainline));
        assert!(!packs.is_installed(mainline));
        assert!(!mainline.is_available());
    }
    assert!(packs.ids().is_empty());
    assert_eq!(
        parse_installed_packs(Some(
            r#"["mochi-ai","inkcove-ai","ai","agenda","schedule"]"#
        )),
        InstalledPacks::EMPTY
    );
}

#[test]
fn mainline_lifecycle_calls_preserve_legacy_settings_and_data() {
    let temp = crate::test_support::TempWorkspace::new("inkcove-mainline-tests-");
    let settings = SettingsService::new(Some(temp.join("settings.json")));
    let legacy = r#"["mochi-ai","agenda"]"#;
    settings.set(INSTALLED_PACKS_KEY, legacy);
    let history = temp.join(".mochi/agenda/history.json");
    fs::create_dir_all(history.parent().unwrap()).unwrap();
    fs::write(&history, b"saved schedule").unwrap();
    for mainline in [OfficialPackId::MochiAi, OfficialPackId::Agenda] {
        assert!(install_official_pack(&settings, mainline).is_err());
        assert!(uninstall_official_pack(&settings, mainline).is_err());
        assert!(extract_pack_archive(mainline, Path::new("unused.zip")).is_err());
        assert!(locate_local_pack_archive(mainline).is_none());
        assert!(read_installed_packs(&settings).supports(mainline));
        assert!(read_installed_packs_for_runtime(&settings).supports(mainline));
    }
    assert_eq!(settings.get(INSTALLED_PACKS_KEY).as_deref(), Some(legacy));
    assert_eq!(fs::read(history).unwrap(), b"saved schedule");
}

#[test]
fn mainline_mcp_is_resolved_only_next_to_the_application() {
    let temp = crate::test_support::TempWorkspace::new("inkcove-mainline-mcp-");
    let application = temp.join("app/inkcove.exe");
    let adjacent = temp.join("app/inkcove-mcp.exe");
    let forged = temp.join("workspace/.mochi/inkcove-mcp.exe");
    fs::create_dir_all(application.parent().unwrap()).unwrap();
    fs::create_dir_all(forged.parent().unwrap()).unwrap();
    fs::write(&forged, b"workspace executable").unwrap();
    assert!(companion_next_to_executable(&application, "inkcove-mcp.exe").is_none());
    fs::write(&adjacent, b"application component").unwrap();
    assert_eq!(
        companion_next_to_executable(&application, "inkcove-mcp.exe"),
        Some(adjacent.canonicalize().unwrap())
    );
    assert!(resolve_mainline_companion_binary("other.exe").is_none());
    assert_eq!(
        resolve_companion_binary(OfficialPackId::MochiAi, "inkcove-mcp.exe"),
        resolve_mainline_companion_binary("inkcove-mcp.exe")
    );
}

#[test]
fn unavailable_peers_cannot_be_enabled_by_legacy_settings_or_runtime_fallbacks() {
    let mut packs = InstalledPacks::EMPTY;
    packs.insert(OfficialPackId::Peers);
    assert_eq!(packs, InstalledPacks::EMPTY);
    assert!(!packs.contains(OfficialPackId::Peers));
    assert!(packs.supports(OfficialPackId::MochiAi));
    assert!(packs.needs_llm_providers());
    assert!(!InstalledPacks::ALL.contains(OfficialPackId::Peers));
    assert!(!OfficialPackId::AVAILABLE.contains(&OfficialPackId::Peers));
    assert_eq!(
        OfficialPackId::from_id("companion"),
        Some(OfficialPackId::Peers)
    );
    assert_eq!(
        parse_installed_packs(Some(r#"["peers","companion","agenda"]"#)).ids(),
        Vec::<&str>::new()
    );

    let temp = crate::test_support::TempWorkspace::new("inkcove-unavailable-pack-tests-");
    let settings = SettingsService::new(Some(temp.join("settings.json")));
    assert!(!read_installed_packs_for_runtime(&settings).contains(OfficialPackId::Peers));
    settings.set(INSTALLED_PACKS_KEY, r#"["peers","companion"]"#);
    assert_eq!(
        read_installed_packs_for_runtime(&settings),
        InstalledPacks::EMPTY
    );
    assert_eq!(read_installed_packs(&settings), InstalledPacks::EMPTY);
    assert!(install_official_pack(&settings, OfficialPackId::Peers).is_err());
    assert!(validate_pack_installation(OfficialPackId::Peers).is_err());
    assert!(extract_pack_archive(OfficialPackId::Peers, Path::new("unused.zip")).is_err());
    assert!(locate_local_pack_archive(OfficialPackId::Peers).is_none());
    assert!(validated_native_pack_paths(&settings).is_empty());
    // Reading or rejecting a retired pack must leave its saved configuration intact.
    assert_eq!(
        settings.get(INSTALLED_PACKS_KEY).as_deref(),
        Some(r#"["peers","companion"]"#)
    );
}

#[test]
#[cfg(feature = "microsoft-store")]
fn store_uses_builtin_features_and_never_enables_native_dll_loading() {
    let temp = crate::test_support::TempWorkspace::new("inkcove-store-pack-tests-");
    let settings = SettingsService::new(Some(temp.join("settings.json")));
    for pack in [OfficialPackId::DesktopCards, OfficialPackId::Pomodoro] {
        assert!(install_official_pack(&settings, pack)
            .unwrap()
            .is_installed(pack));
        assert!(uninstall_official_pack(&settings, pack).unwrap().is_empty());
    }
    assert!(install_official_pack(&settings, OfficialPackId::Peers).is_err());
    assert!(validate_pack_installation(OfficialPackId::Peers).is_err());
    assert!(validated_native_pack_paths(&settings).is_empty());
    assert!(validate_installed_native_surface_dll(&settings, Path::new("any.dll")).is_err());
    let packs = read_installed_packs(&settings);
    assert!(packs.supports(OfficialPackId::MochiAi));
    assert!(packs.supports(OfficialPackId::Agenda));
    assert!(!packs.is_installed(OfficialPackId::MochiAi));
    assert!(install_official_pack(&settings, OfficialPackId::MochiAi).is_err());
    assert!(uninstall_official_pack(&settings, OfficialPackId::Agenda).is_err());
}

#[cfg(not(feature = "microsoft-store"))]
struct Fixture {
    settings: SettingsService,
    _paths: DevelopmentPackDirectories,
    catalog: PathBuf,
    root: PathBuf,
    _directory: crate::test_support::TempWorkspace,
}

#[cfg(not(feature = "microsoft-store"))]
impl Fixture {
    fn new() -> Self {
        let directory = crate::test_support::TempWorkspace::new("inkcove-pack-tests-");
        let catalog = directory.join("catalog");
        let root = directory.join("extensions");
        fs::create_dir(&catalog).unwrap();
        let settings = SettingsService::new(Some(directory.join("settings.json")));
        let paths = use_development_pack_directories(catalog.clone(), root.clone());
        Self {
            _directory: directory,
            _paths: paths,
            catalog,
            root,
            settings,
        }
    }

    fn archive(&self, pack: OfficialPackId, manifest: serde_json::Value, payload: bool) -> PathBuf {
        let path = self.catalog.join(pack.archive_file_name());
        let mut files = BTreeMap::from([(
            "manifest.json".to_owned(),
            serde_json::to_vec(&manifest).unwrap(),
        )]);
        if payload {
            for binary in pack.payload_binaries() {
                files.insert((*binary).to_owned(), b"test executable bytes".to_vec());
            }
        }
        let mut writer = zip::ZipWriter::new(File::create(&path).unwrap());
        for (name, bytes) in &files {
            writer
                .start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            writer.write_all(bytes).unwrap();
        }
        writer.finish().unwrap();
        let hashes: BTreeMap<_, _> = files
            .iter()
            .map(|(name, bytes)| (name, format!("{:x}", Sha256::digest(bytes))))
            .collect();
        let catalog = serde_json::json!({
            "version": env!("CARGO_PKG_VERSION"),
            "packs": [{"id": pack.id(), "version": env!("CARGO_PKG_VERSION"), "archive": pack.archive_file_name(),
                "sizeBytes": fs::metadata(&path).unwrap().len(), "sha256": file_hash(&path).unwrap(), "files": hashes}]
        });
        fs::write(
            self.catalog.join("packs-manifest.json"),
            serde_json::to_vec(&catalog).unwrap(),
        )
        .unwrap();
        path
    }

    fn valid_archive(&self, pack: OfficialPackId) -> PathBuf {
        self.archive(pack, serde_json::json!({"id": pack.id(), "version": env!("CARGO_PKG_VERSION"), "binaries": pack.payload_binaries()}), true)
    }

    fn previous_installation(&self, pack: OfficialPackId, version: &str, binaries: &[&str]) {
        let directory = self.root.join(pack.id());
        fs::create_dir_all(&directory).unwrap();
        let manifest = serde_json::to_vec(&serde_json::json!({
            "id": pack.id(), "version": version, "binaries": binaries
        }))
        .unwrap();
        let archive = self.catalog.join("previous-release.zip");
        let mut writer = zip::ZipWriter::new(File::create(&archive).unwrap());
        writer
            .start_file("manifest.json", zip::write::SimpleFileOptions::default())
            .unwrap();
        writer.write_all(&manifest).unwrap();
        fs::write(directory.join("manifest.json"), manifest).unwrap();
        for binary in binaries {
            writer
                .start_file(*binary, zip::write::SimpleFileOptions::default())
                .unwrap();
            writer.write_all(b"previous release payload").unwrap();
            fs::write(directory.join(binary), b"previous release payload").unwrap();
        }
        writer.finish().unwrap();
        fs::write(
            directory.join("installed.json"),
            serde_json::to_vec(&InstallReceipt {
                id: pack.id().to_owned(),
                version: version.to_owned(),
                archive_sha256: file_hash(&archive).unwrap(),
            })
            .unwrap(),
        )
        .unwrap();
        self.settings.set(
            INSTALLED_PACKS_KEY,
            &serde_json::to_string(&[pack.id()]).unwrap(),
        );
    }
}

#[test]
#[cfg(not(feature = "microsoft-store"))]
fn every_available_pack_can_still_be_installed_and_uninstalled() {
    for pack in OfficialPackId::AVAILABLE {
        let fixture = Fixture::new();
        fixture.valid_archive(pack);
        assert!(install_official_pack(&fixture.settings, pack)
            .unwrap()
            .contains(pack));
        assert!(validate_pack_installation(pack).is_ok());
        assert!(read_installed_packs(&fixture.settings).contains(pack));
        for binary in pack.companion_binaries() {
            assert!(resolve_companion_binary(pack, binary).unwrap().is_file());
        }
        for path in validated_native_pack_paths(&fixture.settings) {
            assert!(validate_installed_native_surface_dll(&fixture.settings, &path).is_ok());
        }
        assert!(uninstall_official_pack(&fixture.settings, pack)
            .unwrap()
            .is_empty());
    }
}

#[test]
#[cfg(not(feature = "microsoft-store"))]
fn startup_repairs_selected_previous_version_and_legacy_card_shape_with_current_archives() {
    for (pack, version, binaries) in [
        (
            OfficialPackId::Automations,
            "1.4.0",
            &["inkcove-workflow.exe"][..],
        ),
        (
            OfficialPackId::DesktopCards,
            env!("CARGO_PKG_VERSION"),
            &["inkcove_surface_pack.dll"][..],
        ),
    ] {
        let fixture = Fixture::new();
        fixture.previous_installation(pack, version, binaries);
        let data = fixture._directory.join("workspace/.mochi/plugin-data.json");
        fs::create_dir_all(data.parent().unwrap()).unwrap();
        fs::write(&data, b"saved user data").unwrap();
        fixture.valid_archive(pack);
        assert!(validate_pack_installation(pack).is_err());
        let packs = reconcile_official_pack_installations(&fixture.settings).unwrap();
        assert!(packs.is_installed(pack));
        validate_pack_installation(pack).unwrap();
        assert!(!fixture
            .root
            .join(pack.id())
            .join("inkcove_surface_pack.dll")
            .exists());
        assert!(validated_native_pack_paths(&fixture.settings).is_empty());
        assert_eq!(fs::read(&data).unwrap(), b"saved user data");
        assert!(reconcile_official_pack_installations(&fixture.settings)
            .unwrap()
            .is_installed(pack));
    }
}

#[test]
#[cfg(not(feature = "microsoft-store"))]
fn startup_does_not_accept_invalid_receipts_or_same_version_payload_tampering() {
    for invalid_receipt in [false, true] {
        let fixture = Fixture::new();
        let pack = OfficialPackId::Automations;
        fixture.valid_archive(pack);
        install_official_pack(&fixture.settings, pack).unwrap();
        if invalid_receipt {
            let path = fixture.root.join("automations/installed.json");
            let mut receipt: InstallReceipt =
                serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
            receipt.version = "1.4.0".to_owned();
            fs::write(path, serde_json::to_vec(&receipt).unwrap()).unwrap();
        } else {
            fs::write(
                fixture.root.join("automations/inkcove-workflow.exe"),
                b"tampered",
            )
            .unwrap();
        }
        assert!(reconcile_official_pack_installations(&fixture.settings).is_err());
        assert!(!read_installed_packs(&fixture.settings).is_installed(pack));
    }
}

#[test]
#[cfg(not(feature = "microsoft-store"))]
fn failed_upgrade_keeps_old_files_without_enabling_them() {
    let fixture = Fixture::new();
    let pack = OfficialPackId::DesktopCards;
    fixture.previous_installation(
        pack,
        env!("CARGO_PKG_VERSION"),
        &["inkcove_surface_pack.dll"],
    );
    let archive = fixture.valid_archive(pack);
    fs::write(archive, b"invalid current archive").unwrap();
    assert!(reconcile_official_pack_installations(&fixture.settings).is_err());
    assert!(!read_installed_packs(&fixture.settings).is_installed(pack));
    assert!(fixture
        .root
        .join("desktop-cards/inkcove_surface_pack.dll")
        .is_file());
    assert!(validated_native_pack_paths(&fixture.settings).is_empty());
    assert_eq!(
        fixture.settings.get(INSTALLED_PACKS_KEY).as_deref(),
        Some(r#"["desktop-cards"]"#)
    );
    fixture.valid_archive(pack);
    assert!(reconcile_official_pack_installations(&fixture.settings)
        .unwrap()
        .is_installed(pack));
}

#[test]
#[cfg(not(feature = "microsoft-store"))]
fn installing_and_removing_another_pack_preserves_pending_upgrade_selection() {
    let fixture = Fixture::new();
    fixture.previous_installation(
        OfficialPackId::Automations,
        "1.4.0",
        &["inkcove-workflow.exe"],
    );
    fixture.valid_archive(OfficialPackId::DesktopCards);
    let installed = install_official_pack(&fixture.settings, OfficialPackId::DesktopCards).unwrap();
    assert!(installed.is_installed(OfficialPackId::DesktopCards));
    assert!(!installed.is_installed(OfficialPackId::Automations));
    assert!(
        parse_installed_packs(fixture.settings.get(INSTALLED_PACKS_KEY).as_deref())
            .is_installed(OfficialPackId::Automations)
    );
    assert!(
        uninstall_official_pack(&fixture.settings, OfficialPackId::DesktopCards)
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        fixture.settings.get(INSTALLED_PACKS_KEY).as_deref(),
        Some(r#"["automations"]"#)
    );
}

#[test]
#[cfg(not(feature = "microsoft-store"))]
fn unavailable_pack_archive_and_existing_data_are_left_untouched() {
    let fixture = Fixture::new();
    let archive = fixture.valid_archive(OfficialPackId::Peers);
    let old_install = fixture.root.join("peers");
    let workspace_data = fixture._directory.join("workspace/.mochi/peers");
    fs::create_dir_all(&old_install).unwrap();
    fs::create_dir_all(&workspace_data).unwrap();
    let dll = old_install.join("inkcove_surface_pack.dll");
    fs::write(&dll, b"previous release payload").unwrap();
    let history = workspace_data.join("history.json");
    fs::write(&history, b"preserved peer history").unwrap();
    fixture.settings.set(INSTALLED_PACKS_KEY, r#"["peers"]"#);

    assert!(install_official_pack(&fixture.settings, OfficialPackId::Peers).is_err());
    assert!(extract_pack_archive(OfficialPackId::Peers, &archive).is_err());
    assert_eq!(
        read_installed_packs(&fixture.settings),
        InstalledPacks::EMPTY
    );
    assert!(validated_native_pack_paths(&fixture.settings).is_empty());
    assert!(validate_installed_native_surface_dll(&fixture.settings, &dll).is_err());
    assert_eq!(fs::read(&dll).unwrap(), b"previous release payload");
    assert_eq!(fs::read(history).unwrap(), b"preserved peer history");
    assert!(archive.is_file());
    assert_eq!(
        fixture.settings.get(INSTALLED_PACKS_KEY).as_deref(),
        Some(r#"["peers"]"#)
    );
}

#[test]
#[cfg(not(feature = "microsoft-store"))]
fn missing_archive_fails_actual_install_entry_without_enabling_pack() {
    let fixture = Fixture::new();
    assert!(install_official_pack(&fixture.settings, OfficialPackId::Automations).is_err());
    assert_eq!(
        read_installed_packs(&fixture.settings),
        InstalledPacks::EMPTY
    );
    assert!(!fixture.root.join("automations").exists());
}

#[test]
#[cfg(not(feature = "microsoft-store"))]
fn actual_install_supplies_workflow_and_uninstall_removes_payload() {
    let fixture = Fixture::new();
    fixture.valid_archive(OfficialPackId::Automations);
    let packs = install_official_pack(&fixture.settings, OfficialPackId::Automations).unwrap();
    assert!(packs.contains(OfficialPackId::Automations));
    assert!(
        resolve_companion_binary(OfficialPackId::Automations, "inkcove-workflow.exe")
            .unwrap()
            .is_file()
    );
    assert!(resolve_companion_binary(OfficialPackId::Automations, "other.exe").is_none());
    assert_eq!(
        uninstall_official_pack(&fixture.settings, OfficialPackId::Automations).unwrap(),
        InstalledPacks::EMPTY
    );
    assert!(!fixture.root.join("automations").exists());
}

#[test]
#[cfg(not(feature = "microsoft-store"))]
fn old_marker_only_install_is_disabled_without_erasing_selection_and_can_be_reinstalled() {
    let fixture = Fixture::new();
    let directory = fixture.root.join("automations");
    fs::create_dir_all(&directory).unwrap();
    fs::write(
        directory.join("installed.json"),
        br#"{"id":"automations","version":"1.5.0"}"#,
    )
    .unwrap();
    fixture
        .settings
        .set(INSTALLED_PACKS_KEY, "[\"automations\"]");
    assert_eq!(
        read_installed_packs(&fixture.settings),
        InstalledPacks::EMPTY
    );
    assert_eq!(
        fixture.settings.get(INSTALLED_PACKS_KEY).as_deref(),
        Some("[\"automations\"]")
    );
    fixture.valid_archive(OfficialPackId::Automations);
    assert!(
        install_official_pack(&fixture.settings, OfficialPackId::Automations)
            .unwrap()
            .contains(OfficialPackId::Automations)
    );
}

#[test]
#[cfg(not(feature = "microsoft-store"))]
fn modified_installed_binary_disables_pack_and_helper() {
    let fixture = Fixture::new();
    fixture.valid_archive(OfficialPackId::Automations);
    install_official_pack(&fixture.settings, OfficialPackId::Automations).unwrap();
    fs::write(
        fixture.root.join("automations/inkcove-workflow.exe"),
        b"changed",
    )
    .unwrap();
    assert!(
        resolve_companion_binary(OfficialPackId::Automations, "inkcove-workflow.exe").is_none()
    );
    assert_eq!(
        read_installed_packs(&fixture.settings),
        InstalledPacks::EMPTY
    );
}

#[test]
#[cfg(not(feature = "microsoft-store"))]
fn manifest_only_packs_reject_legacy_and_extra_native_dlls() {
    let fixture = Fixture::new();
    for pack in OfficialPackId::AVAILABLE {
        assert!(!pack
            .payload_binaries()
            .contains(&"inkcove_surface_pack.dll"));
    }
    fixture.valid_archive(OfficialPackId::DesktopCards);
    install_official_pack(&fixture.settings, OfficialPackId::DesktopCards).unwrap();
    assert!(OfficialPackId::DesktopCards.payload_binaries().is_empty());
    assert!(OfficialPackId::Pomodoro.payload_binaries().is_empty());
    let dll = fixture.root.join("desktop-cards/inkcove_surface_pack.dll");
    fs::write(&dll, b"legacy native component").unwrap();
    assert!(validate_installed_native_surface_dll(&fixture.settings, &dll).is_err());
    assert!(validated_native_pack_paths(&fixture.settings).is_empty());
    assert!(validate_pack_installation(OfficialPackId::DesktopCards).is_err());
    assert!(!read_installed_packs(&fixture.settings).is_installed(OfficialPackId::DesktopCards));
}

#[test]
#[cfg(not(feature = "microsoft-store"))]
fn manifest_only_pack_requires_a_valid_install_receipt() {
    let fixture = Fixture::new();
    let pack = OfficialPackId::Pomodoro;
    fixture.valid_archive(pack);
    install_official_pack(&fixture.settings, pack).unwrap();
    let receipt = fixture.root.join("pomodoro/installed.json");
    let mut record: serde_json::Value =
        serde_json::from_slice(&fs::read(&receipt).unwrap()).unwrap();
    record["archiveSha256"] = serde_json::Value::String("0".repeat(64));
    fs::write(&receipt, serde_json::to_vec(&record).unwrap()).unwrap();
    assert!(validate_pack_installation(pack).is_err());
    assert!(!read_installed_packs(&fixture.settings).is_installed(pack));
    assert_eq!(
        fixture.settings.get(INSTALLED_PACKS_KEY).as_deref(),
        Some("[\"pomodoro\"]")
    );
}

#[test]
#[cfg(not(feature = "microsoft-store"))]
fn invalid_archive_never_replaces_a_working_installation() {
    let fixture = Fixture::new();
    let archive = fixture.valid_archive(OfficialPackId::Automations);
    install_official_pack(&fixture.settings, OfficialPackId::Automations).unwrap();
    fs::write(archive, b"invalid zip").unwrap();
    assert!(install_official_pack(&fixture.settings, OfficialPackId::Automations).is_err());
    assert!(read_installed_packs(&fixture.settings).contains(OfficialPackId::Automations));
    assert_eq!(fs::read_dir(&fixture.root).unwrap().count(), 1);
}

#[test]
#[cfg(not(feature = "microsoft-store"))]
fn required_payload_and_manifest_identity_and_version_are_enforced() {
    let fixture = Fixture::new();
    let pack = OfficialPackId::Automations;
    for (id, version, payload) in [
        ("automations", env!("CARGO_PKG_VERSION"), false),
        ("agenda", env!("CARGO_PKG_VERSION"), true),
        ("automations", "0.0.0", true),
    ] {
        fixture.archive(
            pack,
            serde_json::json!({"id": id, "version": version, "binaries": pack.payload_binaries()}),
            payload,
        );
        assert!(install_official_pack(&fixture.settings, pack).is_err());
        assert_eq!(
            read_installed_packs(&fixture.settings),
            InstalledPacks::EMPTY
        );
        assert!(!fixture.root.join("automations").exists());
    }
}

#[test]
#[cfg(not(feature = "microsoft-store"))]
fn retry_recovers_previous_directory_after_interrupted_replacement() {
    let fixture = Fixture::new();
    fixture.valid_archive(OfficialPackId::Automations);
    install_official_pack(&fixture.settings, OfficialPackId::Automations).unwrap();
    fs::rename(
        fixture.root.join("automations"),
        fixture.root.join(".automations.previous"),
    )
    .unwrap();
    install_official_pack(&fixture.settings, OfficialPackId::Automations).unwrap();
    assert!(read_installed_packs(&fixture.settings).contains(OfficialPackId::Automations));
    assert_eq!(fs::read_dir(&fixture.root).unwrap().count(), 1);
}

#[test]
#[cfg(not(feature = "microsoft-store"))]
fn settings_save_failure_does_not_leave_an_enabled_bit() {
    let fixture = Fixture::new();
    fixture.valid_archive(OfficialPackId::Automations);
    fs::create_dir(fixture.settings.file_path()).unwrap();
    assert!(install_official_pack(&fixture.settings, OfficialPackId::Automations).is_err());
    assert_eq!(fixture.settings.get(INSTALLED_PACKS_KEY), None);
    assert!(validate_pack_installation(OfficialPackId::Automations).is_ok());
}

#[test]
fn zip_paths_reject_traversal_windows_prefixes_and_absolute_paths() {
    for path in [
        "../evil.dll",
        "/evil.dll",
        "C:/evil.dll",
        "nested\\evil.dll",
        "nested/../../evil.dll",
    ] {
        assert!(validate_relative_zip_path(path).is_err(), "{path}");
    }
}
