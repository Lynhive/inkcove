use super::*;
use crate::ui::draw::DrawCmd;

const AREA: Rect = Rect {
    left: 780.0,
    top: 72.0,
    right: 1200.0,
    bottom: 800.0,
};

fn texts(list: &DrawList) -> Vec<String> {
    list.cmds()
        .iter()
        .filter_map(|c| match c {
            DrawCmd::Text { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn the_pomodoro_counts_down_pauses_and_resets() {
    let mut s = pomodoro::State::default();
    assert_eq!(pomodoro::format_duration(s.remaining_now()), "25:00");
    s.start();
    assert!(s.running);
    assert!(s.remaining_now() <= pomodoro::SECONDS && s.remaining_now() >= pomodoro::SECONDS - 1);
    s.pause();
    assert!(!s.running);
    s.remaining = 0;
    assert!(s.is_complete());
    s.start();
    let restarted = s.remaining_now();
    assert!(
        (pomodoro::SECONDS - 1..=pomodoro::SECONDS).contains(&restarted),
        "完成后再开始要从 25 分钟重来，实际 {restarted}"
    );
    s.reset();
    assert_eq!(s.remaining, pomodoro::SECONDS);
    assert_eq!(pomodoro::format_duration(65), "01:05");

    let lay = pomodoro::layout(AREA);
    let (toggle, _) = lay
        .iter()
        .find(|(_, h)| *h == pomodoro::Hit::Toggle)
        .unwrap();
    assert_eq!(toggle.width(), 112.0);
    let mut list = DrawList::new();
    pomodoro::paint(&mut list, AREA, &s, &lay, theme::tokens().palette(false));
    let t = texts(&list);
    assert!(t.contains(&"25:00".to_owned()) && t.contains(&"开始".to_owned()));
    assert!(list.finish().is_ok());
}

fn comment(id: &str, parent: Option<&str>, content: &str) -> DocumentComment {
    DocumentComment {
        resolved: false,
        id: id.into(),
        parent_id: parent.map(str::to_owned),
        target_type: "document".into(),
        author: "我".into(),
        content: content.into(),
        created_at: "2026-09-02T10:00:00.000Z".into(),
        updated_at: None,
        anchor: None,
        attachments: Vec::new(),
    }
}

#[test]
fn comment_threads_are_flattened_with_indentation_and_deleted_recursively() {
    let mut s = comments::State::default();
    s.source = Some(PathBuf::from("a.md"));
    s.comments = vec![
        comment("r1", None, "根一"),
        comment("c1", Some("r1"), "回复一"),
        comment("c2", Some("c1"), "回复的回复"),
        comment("r2", None, "根二"),
    ];
    let lay = comments::layout(&s, AREA);
    assert_eq!(lay.rows.len(), 4);
    assert_eq!(
        lay.rows.iter().map(|(_, d, _)| *d).collect::<Vec<_>>(),
        vec![0, 1, 2, 0]
    );
    assert_eq!(lay.rows[1].2.left - lay.rows[0].2.left, 28.0);
    assert!(lay.rect_of(comments::Hit::Compose).is_some());
    assert!(lay.compose.is_none());

    s.delete_thread("r1");
    assert_eq!(
        s.comments.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(),
        vec!["r2"]
    );

    s.start_compose(None, String::new());
    let lay = comments::layout(&s, AREA);
    assert!(lay.compose.is_some());
    assert!(lay.rect_of(comments::Hit::Send).is_some());
    let mut list = DrawList::new();
    comments::paint(
        &mut list,
        AREA,
        &s,
        &lay,
        true,
        theme::tokens().palette(false),
    );
    let t = texts(&list);
    assert!(t.contains(&"全文评论".to_owned()) && t.contains(&"发送".to_owned()));
    assert!(list.finish().is_ok());
}

#[test]
fn mounts_are_grouped_session_first() {
    let mk = |scope: &str, title: &str| {
        let v = serde_json::json!({ "id": format!("m-{title}"), "scope": scope, "sessionId": "s", "sessionTitle": title, "snippet": "", "createdAt": 1756800000000i64 });
        AiDocumentMount::from_map(v.as_object().unwrap().clone())
    };
    let mut s = mounts::State::default();
    s.source = Some(PathBuf::from("a.md"));
    s.mounts = vec![mk("message", "问答"), mk("session", "整段")];
    let (session, message) = mounts::ordered(&s);
    assert_eq!((session, message), (vec![1], vec![0]));
    let lay = mounts::layout(&s, AREA);
    assert_eq!(
        lay.headings.iter().map(|(_, t)| *t).collect::<Vec<_>>(),
        vec!["会话挂载", "对话挂载"]
    );
    let mut list = DrawList::new();
    mounts::paint(&mut list, AREA, &s, &lay, theme::tokens().palette(false));
    let t = texts(&list);
    assert!(t.contains(&"整段".to_owned()) && t.contains(&"整个会话".to_owned()));
    assert!(list.finish().is_ok());
}

fn inbox_entry(id: &str, kind: &str, path: &str, title: &str) -> InboxEntry {
    let value = serde_json::json!({
        "id": id,
        "createdAt": 1756800000000i64,
        "taskId": null,
        "taskName": "夜间整理",
        "operation": {
            "id": format!("op-{id}"),
            "kind": kind,
            "path": path,
            "title": title,
            "summary": "待处理修改",
            "reason": "permission-suggest",
            "status": "pending"
        }
    });
    InboxEntry::from_value(&value).unwrap()
}

#[test]
fn inbox_entries_for_same_document_are_one_compact_group() {
    let mut s = inbox::State::default();
    s.entries = (0..45)
        .map(|i| {
            inbox_entry(
                &format!("i{i}"),
                "overwrite",
                r"D:\mochi\知识库\Code\算法\算法学习.mcb",
                "算法学习.mcb",
            )
        })
        .collect();

    let grouped = inbox::groups(&s);
    assert_eq!(grouped.len(), 1);
    assert_eq!(grouped[0].indices.len(), 45);
    assert_eq!(grouped[0].name, "算法学习.mcb");

    let lay = inbox::layout(&s, AREA);
    assert_eq!(lay.cards.len(), 1, "同一完整路径只占一行");
    assert_eq!(lay.cards[0].1.height(), 48.0);
    let open = lay.rect_of(inbox::Hit::Open(0)).unwrap();
    let approve = lay.rect_of(inbox::Hit::Approve(0)).unwrap();
    let reject = lay.rect_of(inbox::Hit::Reject(0)).unwrap();
    assert_eq!(
        lay.hit(open.left + 4.0, open.top + 20.0),
        Some(inbox::Hit::Open(0))
    );
    assert_eq!(
        lay.hit(approve.left + 4.0, approve.top + 4.0),
        Some(inbox::Hit::Approve(0))
    );
    assert_eq!(
        lay.hit(reject.left + 4.0, reject.top + 4.0),
        Some(inbox::Hit::Reject(0))
    );

    let mut list = DrawList::new();
    inbox::paint(&mut list, AREA, &s, &lay, theme::tokens().palette(false));
    let t = texts(&list);
    assert!(t.contains(&"文档".to_owned()));
    assert!(t.contains(&"算法学习.mcb · 45 项".to_owned()));
    assert!(t.contains(&"全部通过".to_owned()) && t.contains(&"全部拒绝".to_owned()));
    assert!(list.finish().is_ok());
}

#[test]
fn inbox_header_batch_actions_and_independent_request_groups_are_hit() {
    let mut s = inbox::State::default();
    s.entries = vec![
        inbox_entry("file-1", "write", "D:/ws/a.md", "a.md"),
        inbox_entry("file-2", "overwrite", r"d:\ws\A.md", "a.md"),
        inbox_entry("shell-1", "native-shell-command", "D:/ws", "运行命令"),
        inbox_entry("shell-2", "native-shell-command", "D:/ws", "运行命令"),
        inbox_entry(
            "export-1",
            "native-document-export",
            "D:/ws/a.pdf",
            "导出 PDF",
        ),
        inbox_entry("delete-1", "delete-file", "D:/ws/a.md", "删除 a.md"),
        inbox_entry("rename-1", "rename", "D:/ws/a.md", "重命名 a.md"),
    ];
    let grouped = inbox::grouped(&s);
    assert_eq!(
        grouped.len(),
        6,
        "内容修改按路径聚合，shell/export/delete/rename 各自独立"
    );
    assert_eq!(grouped[0].indices, vec![0, 1]);
    assert_eq!(grouped[1].indices, vec![2]);
    assert_eq!(grouped[2].indices, vec![3]);
    assert_eq!(grouped[3].indices, vec![4]);
    assert_eq!(grouped[4].indices, vec![5]);
    assert_eq!(grouped[5].indices, vec![6]);

    let lay = inbox::layout(&s, AREA);
    let approve_all = lay.rect_of(inbox::Hit::ApproveAll).unwrap();
    let reject_all = lay.rect_of(inbox::Hit::RejectAll).unwrap();
    let refresh = lay.rect_of(inbox::Hit::Refresh).unwrap();
    assert_eq!(
        lay.hit(approve_all.left + 4.0, approve_all.top + 4.0),
        Some(inbox::Hit::ApproveAll)
    );
    assert_eq!(
        lay.hit(reject_all.left + 4.0, reject_all.top + 4.0),
        Some(inbox::Hit::RejectAll)
    );
    assert_eq!(
        lay.hit(refresh.left + 4.0, refresh.top + 4.0),
        Some(inbox::Hit::Refresh)
    );
    assert!(lay.rect_of(inbox::Hit::Open(0)).is_some());
    assert!(lay.rect_of(inbox::Hit::Open(1)).is_some());
}

#[test]
fn inbox_same_names_in_different_directories_stay_separate() {
    let mut s = inbox::State::default();
    s.entries = vec![
        inbox_entry("a", "overwrite", "D:/ws/one/note.md", "note.md"),
        inbox_entry("b", "overwrite", "D:/ws/two/note.md", "note.md"),
    ];
    let grouped = inbox::groups(&s);
    assert_eq!(grouped.len(), 2);
    assert_eq!(grouped[0].path, "D:/ws/one/note.md");
    assert_eq!(grouped[1].path, "D:/ws/two/note.md");
}

#[test]
fn empty_states_say_something_and_zero_areas_paint_nothing() {
    let p = theme::tokens().palette(false);
    let s = inbox::State::default();
    let mut list = DrawList::new();
    inbox::paint(&mut list, AREA, &s, &inbox::layout(&s, AREA), p);
    assert!(texts(&list).contains(&"没有待批准的操作".to_owned()));
    let mut list = DrawList::new();
    inbox::paint(&mut list, Rect::ZERO, &s, &inbox::layout(&s, Rect::ZERO), p);
    assert!(list.is_empty());
    let mut list = DrawList::new();
    let m = mounts::State::default();
    mounts::paint(&mut list, AREA, &m, &mounts::layout(&m, AREA), p);
    assert!(texts(&list).contains(&"打开一个文档后查看挂载的会话和对话".to_owned()));
}

#[test]
fn pomodoro_presets_phase_switch_and_bound_task_hits() {
    let mut s = pomodoro::State::default();
    assert_eq!(s.focus_minutes, 25);
    assert_eq!(s.break_minutes, 5);

    s.set_preset(50, 10);
    assert_eq!(s.remaining, 50 * 60);
    s.adjust_focus(5);
    assert_eq!(s.focus_minutes, 55);
    assert_eq!(s.remaining, 55 * 60);

    s.switch_phase(pomodoro::Phase::Break);
    assert_eq!(s.remaining, 10 * 60);
    s.adjust_break(5);
    assert_eq!(s.break_minutes, 15);
    assert_eq!(s.remaining, 15 * 60);

    s.bind_task("tsk-focus-1".into(), "攻克动态规划专题".into());
    let hits = pomodoro::layout_for(AREA, &s);
    assert!(hits
        .iter()
        .any(|(_, h)| *h == pomodoro::Hit::SelectPreset(50, 10)));
    assert!(hits.iter().any(|(_, h)| *h == pomodoro::Hit::UnbindTask));

    let p = theme::tokens().palette(false);
    let mut list = DrawList::new();
    pomodoro::paint(&mut list, AREA, &s, &hits, p);
    assert!(list.finish().is_ok());
    let rendered = texts(&list);
    assert!(rendered.iter().any(|t| t.contains("攻克动态规划专题")));
    assert!(
        rendered.iter().all(|t| !t.contains("%{")),
        "unresolved i18n placeholder in pomodoro: {rendered:?}"
    );
    assert!(rendered.contains(&"55m".to_owned()));
    assert!(rendered.contains(&"15m".to_owned()));
    let f_dec = hits
        .iter()
        .find_map(|(r, h)| (*h == pomodoro::Hit::AdjustFocus(-5)).then_some(*r))
        .unwrap();
    let f_inc = hits
        .iter()
        .find_map(|(r, h)| (*h == pomodoro::Hit::AdjustFocus(5)).then_some(*r))
        .unwrap();
    assert!(
        f_inc.left - f_dec.right > text::measure("55m", TextStyle::Small) + 4.0,
        "focus stepper value must fit cleanly between - and + buttons"
    );
}

#[test]
fn narrow_240px_comments_and_inbox_cap_indentation_and_prevent_overlap() {
    let narrow = Rect::from_size(0.0, 0.0, 240.0, 680.0);
    let p = theme::tokens().palette(false);

    // Deeply nested comment thread (depth 5) must cap indentation at 3 * 20.0 = 60.0px.
    let mut cs = comments::State {
        source: Some(PathBuf::from("doc.md")),
        author: "超级长名称的协作者用户AuthorName".into(),
        ..Default::default()
    };
    for depth in 0..=5 {
        cs.comments.push(mochi_core::sidecars::DocumentComment {
            resolved: true,
            id: format!("c-{depth}"),
            target_type: if depth == 0 {
                "document".into()
            } else {
                "comment".into()
            },
            parent_id: (depth > 0).then(|| format!("c-{}", depth - 1)),
            author: "协作者特别长名字Reviewer".into(),
            content: "窄侧栏回复内容".into(),
            created_at: "2026-11-17T16:30:00Z".into(),
            updated_at: None,
            anchor: None,
            attachments: Vec::new(),
        });
    }
    let clay = comments::layout(&cs, narrow);
    assert_eq!(clay.rows.len(), 6);
    let (_, d5, r5) = clay.rows[5];
    assert_eq!(d5, 5);
    assert!(
        (r5.left - (narrow.left + 12.0 + 60.0)).abs() < 0.5,
        "depth >= 3 must cap indentation at 60px"
    );
    let mut clist = DrawList::new();
    comments::paint(&mut clist, narrow, &cs, &clay, false, p);
    assert!(clist.finish().is_ok());

    // Narrow 240px Agent Inbox header must keep non-overlapping title/subtitle and buttons.
    let mut is = inbox::State::default();
    is.entries.push(inbox_entry(
        "f1",
        "write",
        "D:/ws/long_document_name.md",
        "long_document_name.md",
    ));
    let ilay = inbox::layout(&is, narrow);
    let reject_all = ilay.rect_of(inbox::Hit::RejectAll).unwrap();
    assert!(reject_all.left >= narrow.left + 80.0);
    let mut ilist = DrawList::new();
    inbox::paint(&mut ilist, narrow, &is, &ilay, p);
    assert!(ilist.finish().is_ok());
}
