use super::*;

struct TempWorkspace(crate::test_support::TempWorkspace);

impl TempWorkspace {
    fn new(tag: &str) -> Self {
        Self(crate::test_support::TempWorkspace::tagged(
            "mochi-favorites",
            tag,
        ))
    }
}

#[test]
fn toggles_files_and_round_trips_relative_paths() {
    let workspace = TempWorkspace::new("round-trip");
    let file = workspace.0.join("知识库").join("项目").join("笔记.md");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, "内容").unwrap();

    let mut favorites = Favorites::load(&workspace.0).unwrap();
    assert!(favorites.toggle(&file).unwrap());
    assert!(favorites.contains(&file));
    assert_eq!(
        favorites.paths(),
        vec![paths::normalize_native_path(
            &fs::canonicalize(&file).unwrap()
        )]
    );
    assert_eq!(
        fs::read_to_string(workspace.0.join(".mochi/favorites.json")).unwrap(),
        "{\n  \"version\": 1,\n  \"paths\": [\n    \"知识库/项目/笔记.md\"\n  ]\n}\n"
    );

    let mut loaded = Favorites::load(&workspace.0).unwrap();
    assert!(loaded.contains(&file));
    assert!(!loaded.toggle(&file).unwrap());
    assert!(!loaded.contains(&file));
}

#[test]
fn missing_files_are_retained_until_explicitly_removed() {
    let workspace = TempWorkspace::new("missing");
    let missing = workspace.0.join("知识库").join("稍后恢复.md");
    fs::create_dir_all(missing.parent().unwrap()).unwrap();
    fs::write(&missing, "初始").unwrap();
    let mut favorites = Favorites::load(&workspace.0).unwrap();
    favorites.toggle(&missing).unwrap();
    fs::remove_file(&missing).unwrap();
    assert!(favorites.contains(&missing));
    assert_eq!(
        favorites.paths(),
        vec![paths::normalize_native_path(&missing)]
    );

    fs::create_dir_all(missing.parent().unwrap()).unwrap();
    fs::write(&missing, "恢复").unwrap();
    let mut reloaded = Favorites::load(&workspace.0).unwrap();
    assert!(reloaded.contains(&missing));
    assert_eq!(
        reloaded.paths(),
        vec![paths::normalize_native_path(
            &fs::canonicalize(&missing).unwrap()
        )]
    );

    reloaded.remove_under(missing.parent().unwrap()).unwrap();
    assert!(reloaded.paths().is_empty());
}

#[test]
fn rejects_escape_and_directories_without_touching_the_file() {
    let workspace = TempWorkspace::new("validation");
    fs::create_dir_all(workspace.0.join("知识库")).unwrap();
    let outside = workspace.0.parent().unwrap().join("outside-favorite.md");
    let mut favorites = Favorites::load(&workspace.0).unwrap();
    assert!(favorites
        .toggle(Path::new("../outside-favorite.md"))
        .is_err());
    assert!(favorites.toggle(&workspace.0.join("知识库")).is_err());
    assert!(!workspace.0.join(".mochi/favorites.json").exists());

    fs::create_dir_all(workspace.0.join(".mochi")).unwrap();
    fs::write(workspace.0.join(".mochi/favorites.json"), "{broken").unwrap();
    assert!(Favorites::load(&workspace.0).is_err());
    assert_eq!(
        fs::read_to_string(workspace.0.join(".mochi/favorites.json")).unwrap(),
        "{broken"
    );
    let _ = fs::remove_file(outside);
}

#[test]
fn remaps_directory_and_deduplicates_existing_target() {
    let workspace = TempWorkspace::new("rename");
    let old_dir = workspace.0.join("知识库").join("旧目录");
    let new_dir = workspace.0.join("知识库").join("新目录");
    fs::create_dir_all(old_dir.join("子目录")).unwrap();
    fs::create_dir_all(new_dir.join("子目录")).unwrap();
    let old_file = old_dir.join("子目录").join("a.md");
    let new_file = new_dir.join("子目录").join("a.md");
    fs::write(&old_file, "a").unwrap();
    fs::write(&new_file, "a").unwrap();

    let mut favorites = Favorites::load(&workspace.0).unwrap();
    favorites.toggle(&old_file).unwrap();
    favorites.toggle(&new_file).unwrap();
    favorites.remap_path(&old_dir, &new_dir).unwrap();
    assert_eq!(
        favorites.paths(),
        vec![paths::normalize_native_path(
            &fs::canonicalize(&new_file).unwrap()
        )]
    );
    assert!(!favorites.contains(&old_file));
    assert!(favorites.contains(&new_file));
}

#[cfg(windows)]
#[test]
fn case_only_rename_persists_the_new_favorite_spelling() {
    let workspace = TempWorkspace::new("case-only-rename");
    let old_dir = workspace.0.join("Notes");
    let new_dir = workspace.0.join("notes");
    fs::create_dir_all(&new_dir).unwrap();
    let file = new_dir.join("entry.md");
    fs::write(&file, "content").unwrap();
    fs::create_dir_all(workspace.0.join(".mochi")).unwrap();
    fs::write(
        workspace.0.join(".mochi/favorites.json"),
        serde_json::to_vec_pretty(&serde_json::json!({
            "version": 1,
            "paths": ["Notes/entry.md"]
        }))
        .unwrap(),
    )
    .unwrap();
    let mut favorites = Favorites::load(&workspace.0).unwrap();

    favorites.remap_path(&old_dir, &new_dir).unwrap();

    let saved: serde_json::Value =
        serde_json::from_slice(&fs::read(workspace.0.join(".mochi/favorites.json")).unwrap())
            .unwrap();
    assert_eq!(saved["paths"], serde_json::json!(["notes/entry.md"]));
    assert!(favorites.contains(&file));
}

#[test]
fn remapping_an_outside_path_leaves_unrelated_favorites_untouched() {
    let workspace = TempWorkspace::new("outside-remap");
    let kept = workspace.0.join("笔记.md");
    fs::write(&kept, "内容").unwrap();
    let mut favorites = Favorites::load(&workspace.0).unwrap();
    favorites.toggle(&kept).unwrap();
    let before = fs::read_to_string(workspace.0.join(".mochi/favorites.json")).unwrap();

    let outside = workspace
        .0
        .parent()
        .unwrap()
        .join("寻找两个正序数组的中位数.md");
    let moved = outside.with_extension("mc");
    favorites.remap_path(&outside, &moved).unwrap();
    favorites.remove_under(&outside).unwrap();

    assert!(favorites.contains(&kept));
    assert!(!favorites.contains(&outside));
    assert_eq!(
        fs::read_to_string(workspace.0.join(".mochi/favorites.json")).unwrap(),
        before
    );
}

#[test]
fn moving_a_favorite_outside_the_workspace_still_fails() {
    let workspace = TempWorkspace::new("favorite-escape");
    let file = workspace.0.join("笔记.md");
    fs::write(&file, "内容").unwrap();
    let mut favorites = Favorites::load(&workspace.0).unwrap();
    favorites.toggle(&file).unwrap();
    let outside = workspace.0.parent().unwrap().join("笔记.md");

    let error = favorites.remap_path(&file, &outside).unwrap_err();
    assert!(error.to_string().contains("路径越出工作区"), "{error}");
    assert!(favorites.contains(&file));
}

#[test]
fn remapping_an_unfavorited_directory_is_a_no_op() {
    let workspace = TempWorkspace::new("rename-empty");
    let old_dir = workspace.0.join("旧目录");
    let new_dir = workspace.0.join("新目录");
    fs::create_dir_all(&old_dir).unwrap();
    fs::create_dir_all(&new_dir).unwrap();

    let mut favorites = Favorites::load(&workspace.0).unwrap();
    favorites.remap_path(&old_dir, &new_dir).unwrap();
    assert!(favorites.paths().is_empty());
    assert!(!workspace.0.join(".mochi/favorites.json").exists());
}

#[test]
fn workspaces_are_isolated() {
    let first = TempWorkspace::new("first");
    let second = TempWorkspace::new("second");
    let first_file = first.0.join("a.md");
    let second_file = second.0.join("a.md");
    fs::write(&first_file, "a").unwrap();
    fs::write(&second_file, "a").unwrap();

    let mut favorites = Favorites::load(&first.0).unwrap();
    favorites.toggle(&first_file).unwrap();
    assert!(favorites.contains(&first_file));
    assert!(!favorites.contains(&second_file));
    assert_eq!(
        Favorites::load(&second.0).unwrap().paths(),
        Vec::<PathBuf>::new()
    );
}

#[test]
fn imports_file_pins_from_electron_workspace_storage_once() {
    let workspace = TempWorkspace::new("electron-import");
    let file = workspace.0.join("知识库").join("旧收藏.md");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, "旧版").unwrap();

    let settings = workspace.0.join("electron-settings.json");
    let document = serde_json::json!({
        "workspace-storage": serde_json::json!({
            "version": 1,
            "state": {
                "workspacePath": fs::canonicalize(&workspace.0).unwrap(),
                "pinnedEntries": [
                    {"id": file.to_string_lossy(), "name": "旧收藏.md", "path": file.to_string_lossy(), "type": "file"},
                    {"id": "directory", "name": "知识库", "path": workspace.0.join("知识库").to_string_lossy(), "type": "directory"}
                ]
            }
        }).to_string()
    });
    fs::write(&settings, serde_json::to_vec(&document).unwrap()).unwrap();

    let loaded = Favorites::load_with_settings(&workspace.0, Some(&settings)).unwrap();
    assert!(loaded.contains(&file));
    assert!(workspace.0.join(".mochi/favorites.json").is_file());
}
