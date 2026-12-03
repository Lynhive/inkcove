use super::*;
use crate::cloud_sync_runtime::{Notice, Snapshot};

fn fields() -> [TextField; FIELD_COUNT] {
    std::array::from_fn(|_| TextField::new(""))
}

fn layout_for(snapshot: &Snapshot) -> Layout {
    layout_with(snapshot, None, false)
}

fn layout_with(
    snapshot: &Snapshot,
    conflict_preview: Option<&ConflictPreview>,
    trash_expanded: bool,
) -> Layout {
    let mut list = DrawList::default();
    let mut fields = fields();
    let mut view = View {
        snapshot,
        fields: &mut fields,
        focus: None,
        folders: &[],
        hover: None,
        conflict_preview,
        trash_expanded,
        confirm_revoke: None,
        confirm_disconnect: false,
        now_ms: 0,
    };
    paint(
        &mut list,
        Rect::new(0.0, 0.0, 800.0, 4000.0),
        0.0,
        &mut view,
        &crate::ui::theme::configured_palette(false),
    )
}

#[test]
fn each_stage_offers_its_actions() {
    let mut snapshot = Snapshot {
        stage: Stage::NotConnected,
        ..Snapshot::default()
    };
    let lay = layout_for(&snapshot);
    assert!(lay.hits.iter().any(|(_, h)| *h == Hit::Connect));
    assert!(lay.field_rect(Field::Url).is_some() && lay.field_rect(Field::Token).is_some());

    snapshot.stage = Stage::NeedsVault;
    snapshot.vaults_exist = true;
    let lay = layout_for(&snapshot);
    assert!(lay.hits.iter().any(|(_, h)| *h == Hit::Join));
    assert!(lay.hits.iter().any(|(_, h)| *h == Hit::CreateVault));

    snapshot.stage = Stage::Ready;
    snapshot.notice = Some(Notice {
        error: true,
        text: "boom".into(),
    });
    let lay = layout_for(&snapshot);
    for hit in [
        Hit::SyncNow,
        Hit::TogglePause,
        Hit::SaveOptions,
        Hit::Disconnect,
        Hit::DismissNotice,
    ] {
        assert!(lay.hits.iter().any(|(_, h)| *h == hit), "{hit:?}");
    }
    assert!(!lay.hits.iter().any(|(_, h)| *h == Hit::Resync));

    // The recovery key hides everything else until it is confirmed, and offers card export.
    snapshot.recovery_words = Some(zeroize::Zeroizing::new(vec!["abandon"; 24].join(" ")));
    let lay = layout_for(&snapshot);
    assert!(lay.hits.iter().any(|(_, h)| *h == Hit::CopyWords));
    assert!(lay.hits.iter().any(|(_, h)| *h == Hit::ExportRecoveryCard));
    assert!(lay.hits.iter().any(|(_, h)| *h == Hit::ConfirmWords));
    assert!(!lay.hits.iter().any(|(_, h)| *h == Hit::SyncNow));

    // Reinstalled OS / unreadable DPAPI key offers an actionable local reset button instead of a dead end.
    snapshot.recovery_words = None;
    snapshot.stage = Stage::Failed("DPAPI cannot unlock key".into());
    snapshot.can_reset_local = true;
    let lay = layout_for(&snapshot);
    assert!(lay.hits.iter().any(|(_, h)| *h == Hit::ResetLocalBinding));
}

#[test]
fn recovery_card_text_and_paint_include_all_numbered_words() {
    let words: String = (1..=24)
        .map(|i| format!("word{i:02}"))
        .collect::<Vec<_>>()
        .join(" ");
    let meta = RecoveryCardMeta {
        workspace: "科研笔记",
        server_url: "https://sync.example.com",
        device_name: "ThinkPad",
        created_at: "2026-11-16 17:20",
    };
    let text = format_recovery_card_text(&words, &meta);
    assert!(text.contains("科研笔记"));
    assert!(text.contains("https://sync.example.com"));
    assert!(text.contains(" 1. word01"));
    assert!(text.contains("24. word24"));
    assert!(text.contains(&words));

    let mut list = DrawList::default();
    paint_recovery_card(
        &mut list,
        &words,
        &meta,
        &crate::ui::theme::configured_palette(false),
    );
    assert!(!list.cmds().is_empty());
}

#[test]
fn wrapping_respects_width_and_keeps_all_text() {
    let lines = wrap(
        "同步内容会先在本机加密，然后再上传到服务器。",
        TextStyle::Label,
        120.0,
    );
    assert!(lines.len() > 1);
    assert_eq!(
        lines.concat(),
        "同步内容会先在本机加密，然后再上传到服务器。"
    );
    for line in &lines {
        assert!(text::measure(line, TextStyle::Label) <= 121.0, "{line}");
    }
    let words = wrap("one two three four five six seven", TextStyle::Label, 80.0);
    assert!(words
        .iter()
        .all(|l| !l.starts_with(' ') && !l.ends_with(' ')));
    assert!(words.iter().all(|l| l
        .split(' ')
        .all(|w| "one two three four five six seven".contains(w))));
    // A CJK character after a number does not pull the line back to the space.
    let mixed = wrap(
        "请把这 24 个单词抄写下来或保存在密码管理器里",
        TextStyle::Label,
        200.0,
    );
    assert!(
        mixed[0].chars().count() > "请把这 24".chars().count(),
        "{mixed:?}"
    );
}

#[test]
fn pairing_conflicts_and_trash_expose_expected_hits() {
    use crate::cloud_sync_runtime::{DeviceRow, IncomingPairing, OutgoingPairing};
    use mochi_sync::{state::Conflict, trash::TrashItem};

    let mut snap = Snapshot {
        stage: Stage::NeedsVault,
        vaults_exist: true,
        outgoing_pairing: Some(OutgoingPairing {
            id: "p1".into(),
            vault_hex: "aa".repeat(16),
            sas: Some("123456".into()),
            expires: 9_999_999_999,
        }),
        ..Snapshot::default()
    };
    let lay = layout_for(&snap);
    assert!(lay.hits.iter().any(|(_, h)| *h == Hit::CancelPairing));
    assert!(!lay.hits.iter().any(|(_, h)| *h == Hit::Join));

    snap.outgoing_pairing = None;
    let lay = layout_for(&snap);
    assert!(lay.hits.iter().any(|(_, h)| *h == Hit::StartPairing));

    snap.stage = Stage::Ready;
    snap.incoming_pairings = vec![
        IncomingPairing {
            id: "in1".into(),
            device_name: "Phone".into(),
            fingerprint: "1122 3344".into(),
            state: "pending".into(),
            sas: None,
        },
        IncomingPairing {
            id: "in2".into(),
            device_name: "Tablet".into(),
            fingerprint: "5566 7788".into(),
            state: "claimed".into(),
            sas: Some("654321".into()),
        },
    ];
    snap.devices = vec![DeviceRow {
        id: "d1".into(),
        name: "Rogue".into(),
        last_seen: 100,
        this_device: false,
        fingerprint: "99aa bbcc".into(),
        verified: false,
    }];
    snap.conflicts = vec![Conflict {
        id: 7,
        created_ms: 1000,
        path: "a.md".into(),
        copy_path: "a (conflict).md".into(),
        reason: "both edited".into(),
    }];
    snap.trash_items = vec![TrashItem {
        id: "20261121-120000-abcdef/old.md".into(),
        original_path: "old.md".into(),
        deleted_at: "2026-11-21 12:00:00".into(),
        size: 12,
    }];
    let preview = ConflictPreview {
        conflict_id: 7,
        summary: "+1 / -1".into(),
        lines: vec![
            (DiffLineKind::Removed, "-old".into()),
            (DiffLineKind::Added, "+new".into()),
        ],
    };
    let lay = layout_with(&snap, Some(&preview), true);
    for expected in [
        Hit::ClaimPairing("in1".into()),
        Hit::ApprovePairing("in2".into()),
        Hit::RejectPairing("in2".into()),
        Hit::CompareConflict(7),
        Hit::ResolveKeepCurrent(7),
        Hit::ResolveUseCopy(7),
        Hit::ToggleTrash,
        Hit::RestoreTrash("20261121-120000-abcdef/old.md".into()),
    ] {
        assert!(lay.hits.iter().any(|(_, h)| *h == expected), "{expected:?}");
    }
}
