use super::*;
use crate::ui::draw::DrawCmd;

fn file(rel: &str) -> FlatFile {
    let name = rel.rsplit('/').next().unwrap().to_owned();
    FlatFile {
        path: PathBuf::from(format!("D:/ws/{rel}")),
        name,
        relative: rel.to_owned(),
        is_link: false,
        aliases: Vec::new(),
    }
}

#[test]
fn quick_open_mru_deduplicates_caps_and_ignores_missing_paths() {
    let files: Vec<FlatFile> = (0..12).map(|i| file(&format!("note{i}.md"))).collect();
    let mut recent = vec![PathBuf::from("D:/else/missing.md")];
    recent.push(files[0].path.clone());
    recent.push(files[0].path.clone());
    recent.extend(files[1..].iter().map(|file| file.path.clone()));

    let mut state = State::new(Mode::Files);
    state.files = files;
    state.recent = recent;
    let results = state.file_results();
    assert_eq!(results.len(), 10);
    assert_eq!(results[0].file.name, "note0.md");
    assert_eq!(results[9].file.name, "note9.md");
    assert!(results
        .iter()
        .all(|result| result.kind == FileResultKind::Existing));
}

#[test]
fn quick_open_mru_deduplicates_extended_and_regular_unc_paths() {
    let mut network_note = file("notes.md");
    network_note.path = PathBuf::from(r"\\server\share\notes.md");
    let mut state = State::new(Mode::Files);
    state.files = vec![network_note.clone()];
    state.recent = vec![
        PathBuf::from(r"\\?\UNC\SERVER\share\notes.md"),
        network_note.path.clone(),
    ];

    let results = state.file_results();
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].file.path, network_note.path);
}

#[test]
fn quick_open_aliases_resolve_to_real_paths_and_create_candidates_use_document_default() {
    let mut note = file("notes/real-name.md");
    note.aliases = vec!["Project Charter".to_owned()];
    let mut state = State::new(Mode::Files);
    state.files = vec![note.clone()];
    state.creation_root = Some(PathBuf::from("D:/ws"));
    state.creation_extension = ".mc".to_owned();

    state.query.set_text("Charter");
    let fuzzy = state.file_results();
    assert_eq!(
        fuzzy[0].kind,
        FileResultKind::Alias("Project Charter".into())
    );
    assert_eq!(fuzzy[0].file.path, note.path);
    assert!(matches!(
        &fuzzy.last().unwrap().kind,
        FileResultKind::Create
    ));

    state.query.set_text("Project Charter");
    let exact_alias = state.file_results();
    assert_eq!(exact_alias.len(), 1);
    assert_eq!(
        exact_alias[0].kind,
        FileResultKind::Alias("Project Charter".into())
    );

    state.query.set_text("folder/New Note");
    let create = state.file_results();
    let result = create.last().unwrap();
    assert_eq!(result.kind, FileResultKind::Create);
    assert_eq!(result.file.relative, "folder/New Note.mc");
    assert_eq!(result.file.path, PathBuf::from("D:/ws/folder/New Note.mc"));

    state.query.set_text("folder/New Note.md");
    assert_eq!(
        state.file_results().last().unwrap().file.relative,
        "folder/New Note.md"
    );
}

#[test]
fn quick_open_suppresses_duplicate_stem_creation_while_loading_and_for_invalid_windows_paths() {
    let mut state = State::new(Mode::Files);
    state.files = vec![file("notes/alpha.md")];
    state.creation_root = Some(PathBuf::from("D:/ws"));

    state.query.set_text("alpha");
    assert!(state
        .file_results()
        .iter()
        .all(|result| !matches!(&result.kind, FileResultKind::Create)));

    state.query.set_text("new-note");
    state.loading = true;
    assert!(state
        .file_results()
        .iter()
        .all(|result| !matches!(&result.kind, FileResultKind::Create)));
    state.loading = false;

    state.files.clear();
    for invalid in [
        "../outside",
        "nested/../../outside",
        "C:\\outside",
        "\\\\server\\share",
        "/rooted",
        "folder/bad?.md",
        "CON",
        "nested/LPT1.txt",
        "trailing.",
        "folder /name",
    ] {
        state.query.set_text(invalid);
        assert!(
            state.file_results().is_empty(),
            "unexpected result for {invalid:?}"
        );
    }
}

#[test]
fn quick_open_fuzzy_ties_follow_recent_order() {
    let alpha = file("a/alpha.md");
    let alpine = file("b/alpine.md");
    let mut state = State::new(Mode::Files);
    state.files = vec![alpha.clone(), alpine.clone()];
    state.recent = vec![alpine.path.clone(), alpha.path.clone()];
    state.query.set_text("a");

    let results = state.file_results();
    assert_eq!(results[0].file.path, alpine.path);
    assert_eq!(results[1].file.path, alpha.path);
}

#[test]
fn quick_open_filename_boundary_scores_do_not_borrow_directory_offsets() {
    let folder = file("folder/abc.md");
    let short_folder = file("x/abc.md");
    let mut state = State::new(Mode::Files);
    state.files = vec![folder.clone(), short_folder.clone()];
    state.query.set_text("c");

    let results = state.file_results();
    assert_eq!(results[0].file.path, folder.path);
    assert_eq!(results[1].file.path, short_folder.path);
}

#[test]
fn command_filtering_scores_like_the_tsx() {
    let all = filter_commands("");
    assert_eq!(all.len(), COMMANDS.len());
    let hits = filter_commands("新建");
    // 三个「新建…」都命中，且前缀命中的在前；「打开设置」不含「新建」但描述/分类也不含 → 淘汰
    assert!(hits.len() >= 3);
    assert!(hits
        .iter()
        .take(3)
        .all(|i| { mochi_i18n::text_in("zh-CN", COMMANDS[*i].label_key).starts_with("新建") }));
    assert!(!hits.contains(&(COMMANDS.len() - 1)));
    // 描述命中也算
    let by_desc = filter_commands("偏好");
    assert_eq!(by_desc, vec![COMMANDS.len() - 1]);
    assert!(filter_commands("zzzz").is_empty());
}

#[test]
fn pomodoro_command_requires_only_the_pomodoro_plugin() {
    use mochi_core::official_packs::{InstalledPacks, OfficialPackId};
    let available = || {
        filter_commands("")
            .into_iter()
            .map(|index| COMMANDS[index].action)
            .collect::<Vec<_>>()
    };
    crate::ui::settings_values::set_installed_packs(InstalledPacks::EMPTY);
    assert!(available().contains(&CommandAction::GoSchedule));
    assert!(!available().contains(&CommandAction::GoPomodoro));
    let mut packs = InstalledPacks::EMPTY;
    packs.insert(OfficialPackId::Pomodoro);
    crate::ui::settings_values::set_installed_packs(packs);
    assert!(available().contains(&CommandAction::GoPomodoro));
    assert!(!available().contains(&CommandAction::GoWorkflows));
    crate::ui::settings_values::reset();
}

#[test]
fn file_filtering_prefers_consecutive_and_boundary_matches_and_caps_at_50() {
    let files = vec![
        file("知识库/操作系统.md"),
        file("刷题库/LeetCode/两数之和.md"),
        file("a-b/xab.md"),
    ];
    let r = filter_files(&files, &[], "两数");
    assert_eq!(r.len(), 1);
    assert_eq!(r[0].name, "两数之和.md");
    // `ab` 在 `a-b/xab.md`：文件名里 a、b 连续 → 高分；顺序仍是稳定的
    let r = filter_files(&files, &[], "ab");
    assert_eq!(r[0].relative, "a-b/xab.md");
    // 50 上限
    let many: Vec<FlatFile> = (0..80).map(|i| file(&format!("d/note{i}.md"))).collect();
    assert_eq!(filter_files(&many, &[], "note").len(), 50);
    // 空查询只保留清单中仍存在的最近文件。
    let recent = vec![
        PathBuf::from("D:/ws/a-b/xab.md"),
        PathBuf::from("D:/else/gone.md"),
    ];
    let r = filter_files(&files, &recent, "");
    assert_eq!(r.len(), 1);
    assert_eq!(r[0].relative, "a-b/xab.md");
    // 没有可用最近文件时回退到清单，而非展示不存在的路径。
    let r = filter_files(&files, &[PathBuf::from("D:/else/gone.md")], "");
    assert_eq!(r.len(), files.len());
    assert!(r.iter().all(|file| files.contains(file)));
}

#[test]
fn the_card_is_672_wide_centered_and_20vh_from_the_top() {
    let state = State::new(Mode::Commands);
    let vp = Rect::new(0.0, 0.0, 1200.0, 800.0);
    let lay = layout(vp, &state);
    assert_eq!(lay.card.width(), max_width());
    assert_eq!(lay.card.left, (1200.0 - max_width()) / 2.0);
    assert_eq!(lay.card.top, 160.0);
    // 空查询：分组标题 + 全部命令
    let groups = lay
        .rows
        .iter()
        .filter(|(_, k)| matches!(k, RowKind::Group(_)))
        .count();
    assert_eq!(groups, 6, "文件/视图/导航/AI/版本控制/设置");
    assert!(
        lay.entries
            .iter()
            .filter(|(_, h)| matches!(h, Hit::Row(_)))
            .count()
            <= COMMANDS.len()
    );
    assert!(lay.list.height() <= 500.0);
    assert_eq!(lay.hit(vp.left + 1.0, vp.top + 1.0), Hit::Backdrop);
    let (r0, _) = lay.entries.iter().find(|(_, h)| *h == Hit::Row(0)).unwrap();
    assert_eq!(lay.hit(r0.left + 10.0, r0.top + 5.0), Hit::Row(0));
}

#[test]
fn selection_moves_within_bounds_and_resets_on_query_change() {
    let mut s = State::new(Mode::Commands);
    s.move_selection(-1);
    assert_eq!(s.selected, 0);
    s.move_selection(3);
    assert_eq!(s.selected, 3);
    s.move_selection(100);
    assert_eq!(s.selected, COMMANDS.len() - 1);
    s.query.set_text("zz");
    s.query_changed();
    assert_eq!(s.selected, 0);
    s.move_selection(1);
    assert_eq!(s.selected, 0, "没有结果时停在 0");
}

#[test]
fn painting_shows_labels_shortcuts_groups_and_footer() {
    let mut state = State::new(Mode::Commands);
    let vp = Rect::new(0.0, 0.0, 1200.0, 800.0);
    let lay = layout(vp, &state);
    let mut list = DrawList::new();
    paint(
        &mut list,
        vp,
        &lay,
        &mut state,
        theme::tokens().palette(false),
    );
    let texts: Vec<String> = list
        .cmds()
        .iter()
        .filter_map(|c| match c {
            DrawCmd::Text { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect();
    for expected in [
        "文件",
        "新建笔记",
        "Ctrl+N",
        "↑↓ 选择",
        "Enter 执行 · Esc 关闭",
    ] {
        assert!(texts.iter().any(|t| t == expected), "缺 {expected}");
    }
    assert!(list.finish().is_ok());

    // 某个分类里新增的命令可能把靠后的快捷键挤到首屏之外。滚动到该行
    // 后验证其渲染。
    let search = COMMANDS
        .iter()
        .position(|c| c.shortcut == Some("Ctrl+Shift+F"))
        .unwrap();
    state.scroll = (lay.item_rect(search).unwrap().top - lay.list.top).clamp(0.0, lay.max_scroll());
    let scrolled = layout(vp, &state);
    let mut scrolled_list = DrawList::new();
    paint(
        &mut scrolled_list,
        vp,
        &scrolled,
        &mut state,
        theme::tokens().palette(false),
    );
    assert!(scrolled_list
        .cmds()
        .iter()
        .any(|cmd| matches!(cmd, DrawCmd::Text { text, .. } if text == "Ctrl+Shift+F")));
    assert!(scrolled_list.finish().is_ok());

    let mut files = State::new(Mode::Files);
    files.files = vec![file("知识库/操作系统.md")];
    files.recent = vec![PathBuf::from("D:/ws/知识库/操作系统.md")];
    let lay = layout(vp, &files);
    let mut list = DrawList::new();
    paint(
        &mut list,
        vp,
        &lay,
        &mut files,
        theme::tokens().palette(false),
    );
    let texts: Vec<String> = list
        .cmds()
        .iter()
        .filter_map(|c| match c {
            DrawCmd::Text { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect();
    for expected in [
        "最近打开",
        "操作系统.md",
        "知识库/操作系统.md",
        "Enter 打开",
        "Ctrl+Enter 新标签",
        "Ctrl+Shift+Enter 右侧拆分",
    ] {
        assert!(
            texts.iter().any(|text| text.contains(expected)),
            "缺 {expected}: {texts:?}"
        );
    }
    assert!(list.finish().is_ok());
}

#[test]
fn painting_quick_open_identifies_alias_and_creation_rows_with_compact_shortcuts() {
    let mut note = file("notes/real-name.md");
    note.aliases = vec!["Project Charter".to_owned()];
    let mut state = State::new(Mode::Files);
    state.files = vec![note];
    state.creation_root = Some(PathBuf::from("D:/ws"));
    state.creation_extension = ".mc".to_owned();
    state.query.set_text("Project Charter");

    let wide = Rect::new(0.0, 0.0, 1200.0, 800.0);
    let lay = layout(wide, &state);
    let mut list = DrawList::new();
    paint(
        &mut list,
        wide,
        &lay,
        &mut state,
        theme::tokens().palette(false),
    );
    let texts: Vec<String> = list
        .cmds()
        .iter()
        .filter_map(|command| match command {
            DrawCmd::Text { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect();
    assert!(texts.iter().any(|text| text == "Project Charter"));
    assert!(texts.iter().any(|text| text == "notes/real-name.md"));
    assert!(texts.iter().any(
        |text| text.contains("Ctrl+Enter 新标签") && text.contains("Ctrl+Shift+Enter 右侧拆分")
    ));
    assert!(list.finish().is_ok());

    state.query.set_text("folder/new-note");
    let compact = Rect::new(0.0, 0.0, 280.0, 380.0);
    let lay = layout(compact, &state);
    assert!(lay.card.right <= compact.right);
    assert!(lay.card.bottom <= compact.bottom);
    assert!(lay.footer.height() > FOOTER_H);
    let mut list = DrawList::new();
    paint(
        &mut list,
        compact,
        &lay,
        &mut state,
        theme::tokens().palette(true),
    );
    let texts: Vec<String> = list
        .cmds()
        .iter()
        .filter_map(|command| match command {
            DrawCmd::Text { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect();
    for expected in [
        "创建笔记",
        "folder/new-note.mc",
        "Enter 创建",
        "Ctrl+Enter 新标签",
        "Ctrl+Shift+Enter",
        "右侧拆分",
    ] {
        assert!(
            texts.iter().any(|text| text.contains(expected)),
            "缺 {expected}: {texts:?}"
        );
    }
    assert!(list.finish().is_ok());
}
