use super::*;
#[test]
fn persisted_identity_is_part_of_the_user_edit_undo_transaction() {
    let path = std::path::Path::new("note.md");
    let initial = mochi_core::document_blocks::prepare_conversion(path, "第一块\n")
        .unwrap()
        .converted_source;
    let mut buffer = TextBuffer::new(&initial);
    buffer.set_cursor(initial.len(), false);
    buffer.insert("\n新的块😀");
    let converted = mochi_core::document_blocks::prepare_conversion(path, buffer.text())
        .unwrap()
        .converted_source;
    buffer.replace_persisted_source(&converted, true);
    assert_eq!(buffer.cursor(), converted.len());
    assert!(buffer.undo());
    assert_eq!(buffer.text(), initial);
    assert!(buffer.redo());
    assert_eq!(buffer.text(), converted);
}

#[test]
fn chinese_ime_phrases_coalesce_with_idle_pause_boundary_and_expanded_undo_limit() {
    let mut b = TextBuffer::new("");
    b.commit_composition("墨池");
    b.commit_composition("混合检索");
    assert_eq!(b.text(), "墨池混合检索");
    // 连续双字/多字中文上屏在停顿窗口内合并为同一撤销组
    assert_eq!(b.undo.len(), 1);

    // 模拟停顿超时后再输入下一句，自动断成新的撤销组
    b.expire_undo_coalesce_window();
    b.insert("a");
    b.insert("b");
    assert_eq!(b.undo.len(), 2);
    assert!(b.undo());
    assert_eq!(b.text(), "墨池混合检索");
    assert!(b.undo());
    assert_eq!(b.text(), "");

    // UNDO_LIMIT >= 2000：连续写入 500 步独立词组不会丢失最早历史
    let mut long_buf = TextBuffer::new("");
    for i in 0..500 {
        long_buf.break_undo_group();
        long_buf.commit_composition(&format!("词{i}"));
    }
    for _ in 0..500 {
        assert!(long_buf.undo());
    }
    assert_eq!(long_buf.text(), "");
}

#[test]
fn reload_from_disk_shifts_selection_preserves_identity_and_never_pollutes_undo() {
    let mut buf = TextBuffer::new("第一段\n目标词组在这里\n结尾\n");
    let id_before = buf.identity;

    // 模拟本地曾编辑又保存过（undo 栈非空）后，用户选中正文词组时触发云同步/Git 头部更新
    buf.replace_range(0..0, "# 临时\n");
    buf.mark_saved();
    assert!(buf.can_undo());

    let sel_start = buf.text().find("目标词组").unwrap();
    let sel_end = sel_start + "目标词组".len();
    buf.set_cursor(sel_start, false);
    buf.set_cursor(sel_end, true);
    assert_eq!(buf.selected_text(), "目标词组");

    let synced = "---\ntitle: 云端新版本\n---\n\n# 新增引言\n\n第一段\n目标词组在这里\n结尾\n";
    buf.reload_from_disk(synced);

    assert_eq!(buf.identity, id_before);
    assert_eq!(buf.text(), synced);
    assert!(!buf.dirty());
    assert!(buf.matches_saved(synced));
    assert_eq!(
        buf.selected_text(),
        "目标词组",
        "外部在头部插入内容后，原选区应精准平移"
    );
    assert!(!buf.can_undo(), "热重载后绝不可保留旧版全文在撤销栈中");
    assert!(!buf.undo());
    assert!(!buf.dirty());
    assert_eq!(buf.text(), synced);
}
