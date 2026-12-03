use super::*;
use crate::ui::icons::Icon;

#[test]
fn empty_provider_hint_follows_permissions_without_overlap() {
    for width in [124.0, 800.0] {
        let l = layout(&State::default(), Rect::from_size(0.0, 0.0, width, 700.0));
        let empty = l.empty.unwrap();
        assert!(l.entries.iter().all(|(rect, _)| rect.bottom < empty.top));
        assert!(empty.bottom - l.body.top <= l.height);
    }
}

#[test]
fn actions_stay_inside_narrow_settings_and_remain_reachable_after_scroll() {
    for width in [124.0, 180.0, 300.0, 380.0, 800.0] {
        for editing in [false, true] {
            let area = Rect::from_size(480.0, 69.0, width, 507.0);
            let mut s = State {
                all: vec![AiProvider::default()],
                form: editing.then(|| Form::new(AiProvider::default())),
                ..State::default()
            };
            let l = layout(&s, area);
            for (index, (rect, hit)) in l.entries.iter().enumerate() {
                assert!(
                    rect.width() > 0.0 && rect.left >= area.left && rect.right <= area.right,
                    "{hit:?} leaves {width} DIP settings area: {rect:?}"
                );
                for (other, _) in l.entries.iter().skip(index + 1) {
                    assert!(
                        rect.intersect(other).is_empty(),
                        "overlapping actions: {hit:?}"
                    );
                }
                if matches!(hit, Hit::Options | Hit::AgentLogs) {
                    assert!(
                        rect.intersect(&l.title).is_empty(),
                        "header action overlaps title"
                    );
                    assert!(rect.bottom < l.body.top);
                    assert_eq!(
                        l.hit(rect.left + rect.width() / 2.0, rect.top + 16.0),
                        Some(*hit)
                    );
                } else {
                    s.scroll = (rect.top - l.body.top).clamp(0.0, l.max_scroll());
                    let scrolled = layout(&s, area);
                    let (visible, _) = scrolled.entries.iter().find(|(_, h)| h == hit).unwrap();
                    assert!(
                        visible.top >= scrolled.body.top && visible.bottom <= scrolled.body.bottom,
                        "{hit:?} cannot scroll into view at {width} DIP"
                    );
                    let center_hit =
                        scrolled.hit(visible.left + visible.width() / 2.0, visible.top + 16.0);
                    let expected = if *hit == Hit::Field(2)
                        && scrolled.model_button.is_some_and(|button| {
                            button
                                .contains(visible.left + visible.width() / 2.0, visible.top + 16.0)
                        }) {
                        Some(Hit::Models)
                    } else {
                        Some(*hit)
                    };
                    assert_eq!(center_hit, expected);
                }
            }
        }
    }
}

#[test]
fn default_sidebars_leave_save_and_edit_inside_editor_at_1024_dip() {
    use super::super::chrome::{Chrome, ChromeState, WorkspaceView};
    let chrome = Chrome::build(
        &ChromeState {
            view: WorkspaceView::Editor,
            ai_panel_open: true,
            ..ChromeState::default()
        },
        Rect::from_size(0.0, 0.0, 1024.0, 768.0),
    );
    let area = chrome.tree.rect(chrome.editor);
    assert_eq!(area.width(), 124.0);
    let mut s = State {
        all: vec![AiProvider::default()],
        form: Some(Form::new(AiProvider::default())),
        ..State::default()
    };
    for target in [Hit::Save, Hit::Cancel, Hit::Edit(0), Hit::Delete(0)] {
        let l = layout(&s, area);
        let (rect, _) = l.entries.iter().find(|(_, hit)| *hit == target).unwrap();
        s.scroll = (s.scroll + rect.top - l.body.top).clamp(0.0, l.max_scroll());
        let l = layout(&s, area);
        let (rect, _) = l.entries.iter().find(|(_, hit)| *hit == target).unwrap();
        let x = rect.left + rect.width() / 2.0;
        let y = rect.top + rect.height() / 2.0;
        assert_eq!(
            chrome.hit(x, y),
            Some(super::super::layout::NodeKey::Editor)
        );
        assert_eq!(l.hit(x, y), Some(target));
    }
}

#[test]
fn options_button_is_clickable_above_scrollable_body() {
    let s = State::default();
    let l = layout(&s, Rect::new(0.0, 0.0, 800.0, 700.0));
    let (r, _) = l.entries.iter().find(|(_, h)| *h == Hit::Options).unwrap();
    assert_eq!(l.hit(r.left + 2.0, r.top + 2.0), Some(Hit::Options));
}

#[test]
fn model_picker_is_a_native_subcontrol_of_the_model_field() {
    let mut s = State {
        form: Some(Form::new(AiProvider::default())),
        ..State::default()
    };
    let area = Rect::from_size(0.0, 0.0, 800.0, 700.0);
    let initial = layout(&s, area);
    let initial_button = initial.model_button.expect("model picker button");
    s.scroll =
        (initial_button.bottom - initial.body.bottom + 12.0).clamp(0.0, initial.max_scroll());
    let l = layout(&s, area);
    let button = l.model_button.expect("model picker button");
    assert!(button.intersect(&l.body).height() > 0.0);
    assert_eq!(
        l.hit(button.left + 2.0, button.top + 2.0),
        Some(Hit::Models)
    );
    let field = l.field(2).unwrap();
    assert!(button.intersect(&field).width() > 0.0);
}

#[test]
fn protocol_picker_is_visible_and_separate_from_the_preset_picker() {
    let s = State {
        form: Some(Form::new(AiProvider::default())),
        ..State::default()
    };
    let l = layout(&s, Rect::from_size(0.0, 0.0, 800.0, 700.0));
    let protocol = l
        .entries
        .iter()
        .find(|(_, hit)| *hit == Hit::Protocol)
        .map(|(rect, _)| *rect)
        .expect("protocol picker");
    let preset = l
        .entries
        .iter()
        .find(|(_, hit)| *hit == Hit::Preset)
        .map(|(rect, _)| *rect)
        .expect("preset picker");
    assert!(protocol.intersect(&preset).is_empty());
    assert_eq!(
        protocol.top, preset.top,
        "API dropdowns should share one row"
    );
    assert_eq!(
        l.hit(protocol.left + 4.0, protocol.top + 4.0),
        Some(Hit::Protocol)
    );
    assert!(l.form_card.is_some_and(|card| {
        card.left <= protocol.left
            && card.right >= preset.right
            && card.top <= protocol.top
            && card.bottom >= preset.bottom
    }));
    assert_eq!(API_PROTOCOLS.len(), 2);
}

#[test]
fn local_agent_cards_are_fixed_and_keep_cli_actions_out_of_api_list() {
    let mut state = State::default();
    state.all = vec![
        AiProvider {
            id: "codex".into(),
            protocol: CODEX_PROTOCOL.into(),
            ..Default::default()
        },
        AiProvider {
            id: "claude".into(),
            protocol: CLAUDE_CODE_PROTOCOL.into(),
            ..Default::default()
        },
        AiProvider {
            id: "grok".into(),
            protocol: GROK_CLI_PROTOCOL.into(),
            ..Default::default()
        },
    ];
    for agent in &mut state.local_agents {
        agent.installed = Some(true);
    }
    state.selected = Some("claude".into());

    let l = layout(&state, Rect::from_size(0.0, 0.0, 800.0, 900.0));
    assert_eq!(l.local_agent_rows.len(), 3);
    assert!(
        l.rows.is_empty(),
        "CLI providers belong in fixed agent cards"
    );
    assert!(!l
        .entries
        .iter()
        .any(|(_, hit)| matches!(hit, Hit::Edit(_) | Hit::Delete(_))));
    assert_eq!(
        l.entries
            .iter()
            .filter(|(_, hit)| matches!(hit, Hit::LocalAgentSelect(_)))
            .count(),
        3
    );
    assert_eq!(
        l.entries
            .iter()
            .filter(|(_, hit)| matches!(hit, Hit::LocalAgentTest(_)))
            .count(),
        3
    );

    let selected_card = l
        .local_agent_rows
        .iter()
        .find(|(_, index)| *index == 1)
        .unwrap()
        .0;
    let (select_button, _) = l
        .local_agent_buttons
        .iter()
        .find(|(_, hit)| *hit == Hit::LocalAgentSelect(1))
        .unwrap();
    assert!(selected_card.contains(select_button.left, select_button.top));
}

#[test]
fn local_agent_status_is_always_visible_and_missing_agents_cannot_be_selected() {
    use crate::ui::draw::DrawCmd;

    let mut state = State::default();
    state.local_agents[0].installed = Some(true);
    state.local_agents[0].status = "CLI 已就绪".into();
    state.local_agents[1].installed = Some(false);
    state.local_agents[2].installed = None;
    let area = Rect::from_size(0.0, 0.0, 800.0, 900.0);
    let l = layout(&state, area);
    assert_eq!(l.local_agent_rows.len(), 3);
    assert!(l
        .entries
        .iter()
        .any(|(_, hit)| *hit == Hit::LocalAgentSelect(0)));
    assert!(!l
        .entries
        .iter()
        .any(|(_, hit)| *hit == Hit::LocalAgentSelect(1)));
    assert!(!l
        .entries
        .iter()
        .any(|(_, hit)| *hit == Hit::LocalAgentTest(2)));

    let mut draw = DrawList::new();
    paint(
        &mut draw,
        area,
        &mut state,
        &l,
        false,
        super::super::theme::tokens().palette(false),
    );
    let texts: Vec<String> = draw
        .cmds()
        .iter()
        .filter_map(|command| match command {
            DrawCmd::Text { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect();
    for expected in [
        "Codex",
        "Claude Code",
        "Grok",
        "CLI 已就绪",
        "未检测到本机 CLI",
        "正在检测安装状态…",
    ] {
        assert!(
            texts.iter().any(|text| text.contains(expected)),
            "缺少状态：{expected}"
        );
    }
    assert!(draw.finish().is_ok());
}

#[test]
fn narrow_agent_cards_keep_status_and_actions_inside_the_card() {
    let mut state = State::default();
    for agent in &mut state.local_agents {
        agent.installed = Some(false);
        agent.status = "本机安装路径状态说明可能很长，需要保持截断并避开按钮".into();
    }
    for width in [124.0, 180.0, 320.0, 800.0] {
        let area = Rect::from_size(40.0, 20.0, width, 700.0);
        let l = layout(&state, area);
        assert_eq!(l.local_agent_rows.len(), 3);
        for (card, index) in &l.local_agent_rows {
            let status = Rect::new(
                card.left + 12.0,
                card.top + 34.0,
                card.right - 10.0,
                card.top + 54.0,
            );
            let (select, test) = l
                .local_agent_buttons
                .iter()
                .filter(|(_, hit)| {
                    matches!(hit, Hit::LocalAgentSelect(i) | Hit::LocalAgentTest(i) if i == index)
                })
                .map(|(rect, _)| *rect)
                .collect::<Vec<_>>()
                .split_first()
                .map(|(first, rest)| (*first, rest[0]))
                .expect("disabled cards still show two disabled actions");
            assert!(card.left >= area.left && card.right <= area.right);
            assert!(card.contains(select.left, select.top));
            assert!(card.contains(test.right, test.bottom));
            assert!(status.bottom < select.top && status.bottom < test.top);
            assert!(!l.entries.iter().any(|(_, hit)| matches!(hit, Hit::LocalAgentSelect(i) | Hit::LocalAgentTest(i) if *i == *index)));
        }
    }
}

#[test]
fn cli_rows_are_filtered_without_changing_http_provider_indices() {
    let state = State {
        all: vec![
            AiProvider {
                id: "http-first".into(),
                protocol: OPENAI_PROTOCOL.into(),
                ..Default::default()
            },
            AiProvider {
                id: "codex-middle".into(),
                protocol: CODEX_PROTOCOL.into(),
                ..Default::default()
            },
            AiProvider {
                id: "http-last".into(),
                protocol: ANTHROPIC_PROTOCOL.into(),
                ..Default::default()
            },
        ],
        ..State::default()
    };
    let l = layout(&state, Rect::from_size(0.0, 0.0, 800.0, 900.0));
    assert_eq!(
        l.rows.iter().map(|(_, index)| *index).collect::<Vec<_>>(),
        vec![0, 2]
    );
    assert!(l.entries.iter().any(|(_, hit)| *hit == Hit::Select(2)));
    assert!(!l.entries.iter().any(|(_, hit)| *hit == Hit::Edit(1)));
}

#[test]
fn permission_checks_use_themed_vector_controls() {
    use crate::ui::draw::DrawCmd;

    let mut state = State::default();
    state
        .actions
        .set(mochi_core::ai::permission::AiToolAction::ALL[0], true);
    let area = Rect::from_size(0.0, 0.0, 800.0, 700.0);
    let l = layout(&state, area);
    let mut draw = DrawList::new();
    paint(
        &mut draw,
        area,
        &mut state,
        &l,
        false,
        super::super::theme::tokens().palette(false),
    );
    assert!(draw
        .cmds()
        .iter()
        .any(|command| matches!(command, DrawCmd::Icon { icon, .. } if *icon == Icon::CHECK)));
    let text = format!("{:?}", draw.cmds());
    assert!(!text.contains("☑") && !text.contains("☐"));
    assert!(draw.finish().is_ok());
}

#[test]
fn password_never_enters_draw_list() {
    let mut s = State {
        form: Some(Form::new(AiProvider {
            id: "a".into(),
            api_key: "SECRET".into(),
            protocol: OPENAI_PROTOCOL.into(),
            ..Default::default()
        })),
        ..State::default()
    };
    let area = Rect::new(0.0, 0.0, 800.0, 900.0);
    let l = layout(&s, area);
    let mut d = DrawList::new();
    paint(
        &mut d,
        area,
        &mut s,
        &l,
        true,
        super::super::theme::tokens().palette(false),
    );
    assert!(!format!("{:?}", d.cmds()).contains("SECRET"));
    assert!(d.finish().is_ok());
}

#[test]
fn switching_to_codex_clears_http_secrets_and_cli_path_never_becomes_a_url() {
    let mut form = Form::new(AiProvider {
        id: "codex-switch".into(),
        name: "旧提供商".into(),
        base_url: "https://custom.example/v1".into(),
        model: "vendor-model".into(),
        api_key: "secret-key".into(),
        protocol: OPENAI_PROTOCOL.into(),
        ..Default::default()
    });

    assert!(form.apply_protocol(CODEX_PROTOCOL));
    let codex = form.value();
    assert!(codex.base_url.is_empty());
    assert!(codex.model.is_empty());
    assert!(codex.api_key.is_empty());
    assert_eq!(form.focus, 2);
    assert_eq!(form.visible_fields(), 3);

    // Reapplying the active protocol focuses the last visible field and
    // preserves a custom model the user has already entered.
    form.fields[1].set_text("D:\\Tools\\codex.exe");
    form.fields[2].set_text("codex-custom-model");
    form.fields[3].set_text("must-not-leak");
    assert!(form.apply_protocol(CODEX_PROTOCOL));
    assert_eq!(form.focus, 2);
    assert_eq!(form.value().base_url, "D:\\Tools\\codex.exe");
    assert_eq!(form.value().model, "codex-custom-model");
    assert!(form.value().api_key.is_empty());

    assert!(form.apply_protocol(OPENAI_PROTOCOL));
    assert_eq!(form.value().base_url, OPENAI_BASE_URL);
    assert_eq!(form.value().model, OPENAI_DEFAULT_MODEL);
    assert!(form.value().api_key.is_empty());
}

#[test]
fn codex_form_hides_api_key_and_http_preset_controls() {
    let form = Form::new(AiProvider {
        id: "codex-form".into(),
        protocol: CODEX_PROTOCOL.into(),
        api_key: "stale-secret".into(),
        ..Default::default()
    });
    let mut state = State {
        form: Some(form),
        ..State::default()
    };
    let area = Rect::from_size(0.0, 0.0, 800.0, 900.0);
    let layout = layout(&state, area);
    assert!(
        layout.field(1).is_some(),
        "CLI path field should be visible"
    );
    assert!(
        layout.field(2).is_some(),
        "optional model field should be visible"
    );
    assert!(layout.field(3).is_none(), "API key must be hidden");
    assert!(!layout.entries.iter().any(|(_, hit)| *hit == Hit::Preset));
    assert!(!layout.entries.iter().any(|(_, hit)| *hit == Hit::Stream));

    let mut draw = DrawList::new();
    paint(
        &mut draw,
        area,
        &mut state,
        &layout,
        true,
        super::super::theme::tokens().palette(false),
    );
    let commands = format!("{:?}", draw.cmds());
    assert!(!commands.contains("stale-secret"));
    assert!(commands.contains("CLI 可执行路径"));
    assert!(draw.finish().is_ok());
}

#[test]
fn switching_between_cli_backends_clears_cli_specific_values() {
    let mut form = Form::new(AiProvider {
        id: "cli-switch".into(),
        name: "Claude Code".into(),
        base_url: "D:\\Tools\\claude.exe".into(),
        model: "opus".into(),
        api_key: "stale-secret".into(),
        protocol: CLAUDE_CODE_PROTOCOL.into(),
        stream: true,
    });

    assert!(form.apply_protocol(GROK_CLI_PROTOCOL));
    let grok = form.value();
    assert!(grok.base_url.is_empty());
    assert!(grok.model.is_empty());
    assert!(grok.api_key.is_empty());
    assert_eq!(form.field_label(1), "CLI 可执行路径（可选）");
    assert_eq!(form.field_label(2), "模型（留空使用 CLI 默认）");
    assert_eq!(form.visible_fields(), 3);

    form.fields[1].set_text("D:\\Tools\\grok.exe");
    form.fields[2].set_text("grok-4.7-build-fast");
    form.fields[3].set_text("must-not-leak");
    assert!(form.apply_protocol(CLAUDE_CODE_PROTOCOL));
    let claude = form.value();
    assert!(claude.base_url.is_empty());
    assert!(claude.model.is_empty());
    assert!(claude.api_key.is_empty());
}
