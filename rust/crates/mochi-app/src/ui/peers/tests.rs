use std::collections::HashMap;

use mochi_core::peers::sensors::AgendaContextBrief;
use mochi_core::peers::{
    default_condition_schema, ConversationKind, InitialConditionEntry, PeerAgent, PeerConversation,
    PeerMessage, PeerMessageType,
};

use super::*;
use crate::ui::draw::DrawCmd;

fn sample_agent() -> PeerAgent {
    PeerAgent {
        id: "bp-test".into(),
        name: "未命名角色".into(),
        role_tag: "待定制搭子".into(),
        bio: "定制 OC 角色模板".into(),
        avatar_preset: "study_headphones".into(),
        condition_schema: default_condition_schema(),
        ..Default::default()
    }
}

fn sample_conv() -> PeerConversation {
    PeerConversation {
        id: "conv-test".into(),
        kind: ConversationKind::Direct,
        title: "阿泽".into(),
        blueprint_agent_id: "bp-test".into(),
        member_agent_ids: vec!["bp-test".into()],
        instance_avatar: "hoodie_nightowl".into(),
        initial_conditions: vec![InitialConditionEntry {
            label: "当前进度".into(),
            value: "一轮进行中".into(),
        }],
        last_message_preview: "今天刷完操作系统虚拟内存".into(),
        last_active_at: 1_700_000_000_000,
        ..Default::default()
    }
}

#[test]
fn roles_page_primary_cta_uses_high_contrast_on_accent_text() {
    let agent = sample_agent();
    let agents = vec![agent.clone()];
    let mut agent_map = HashMap::new();
    agent_map.insert(agent.id.clone(), agent);
    let agenda = AgendaContextBrief::default();
    let sticker_map = HashMap::new();

    for dark in [false, true] {
        let p = theme::configured_palette(dark);
        let ctx = ViewContext {
            tab: SidebarTab::Contacts,
            drawer: RightDrawer::None,
            agents: &agents,
            agent_map: &agent_map,
            active_blueprint_id: Some("bp-test"),
            conversations: &[],
            active_conv_id: None,
            messages: &[],
            stickers: &[],
            sticker_map: &sticker_map,
            workspace_docs: &[],
            user_libraries: &[],
            moments: &[],
            sim_report: None,
            agenda_brief: &agenda,
            kb_snippets: &[],
            open_loops: &[],
            lexicon: &[],
            memories: &[],
            global_providers: &[],
            active_global_provider: None,
            typing_agent_name: None,
            debouncing_listen: false,
            sticker_picker_open: false,
            sticker_searching: false,
            doc_picker_open: false,
            quote_msg: None,
            hovered_hit: None,
            hovered_sidebar_hit: None,
            sidebar_scroll: 0.0,
            roles_scroll: 0.0,
            messages_scroll: 0.0,
            moments_scroll: 0.0,
            drawer_scroll: 0.0,
        };
        let mut list = DrawList::new();
        let mut composer = TextField::new("");
        let mut sticker_search = TextField::new("");
        let lay = chat_paint::paint_main_view(
            &mut list,
            Rect::from_size(0.0, 0.0, 960.0, 720.0),
            &mut composer,
            false,
            &mut sticker_search,
            false,
            None,
            None,
            &ctx,
            1_700_000_100_000,
            &p,
        );
        let inst_rect = lay
            .entries
            .iter()
            .find(|(_, h)| matches!(h, MainHit::OpenInstantiateModal(id) if id == "bp-test"))
            .map(|(r, _)| *r)
            .expect("instantiate button hit rect");
        let expected_fg = surfaces::on_accent_color(&p);
        assert_ne!(expected_fg, 0x000000);
        assert!(
            list.cmds().iter().any(|cmd| matches!(
                cmd,
                DrawCmd::Text { rect, color, text, .. }
                    if *color == expected_fg
                        && rect.top >= inst_rect.top - 1.0
                        && rect.bottom <= inst_rect.bottom + 1.0
                        && (text.contains("开启对话") || text.contains("Start Conversation"))
            )),
            "primary CTA must render high-contrast white label on default accent (dark={dark})"
        );
    }
}

#[test]
fn oc_studio_drawer_labels_identity_fields_and_exposes_all_sliders() {
    let agent = sample_agent();
    let agents = vec![agent.clone()];
    let mut agent_map = HashMap::new();
    agent_map.insert(agent.id.clone(), agent.clone());
    let agenda = AgendaContextBrief::default();
    let sticker_map = HashMap::new();
    let p = theme::configured_palette(false);
    let mut form = PersonaConfigForm::for_blueprint(&agent, "", &[]);

    let ctx = ViewContext {
        tab: SidebarTab::Contacts,
        drawer: RightDrawer::PersonaConfig,
        agents: &agents,
        agent_map: &agent_map,
        active_blueprint_id: Some("bp-test"),
        conversations: &[],
        active_conv_id: None,
        messages: &[],
        stickers: &[],
        sticker_map: &sticker_map,
        workspace_docs: &[],
        user_libraries: &[],
        moments: &[],
        sim_report: None,
        agenda_brief: &agenda,
        kb_snippets: &[],
        open_loops: &[],
        lexicon: &[],
        memories: &[],
        global_providers: &[],
        active_global_provider: None,
        typing_agent_name: None,
        debouncing_listen: false,
        sticker_picker_open: false,
        sticker_searching: false,
        doc_picker_open: false,
        quote_msg: None,
        hovered_hit: None,
        hovered_sidebar_hit: None,
        sidebar_scroll: 0.0,
        roles_scroll: 0.0,
        messages_scroll: 0.0,
        moments_scroll: 0.0,
        drawer_scroll: 0.0,
    };

    let mut list = DrawList::new();
    let mut composer = TextField::new("");
    let mut sticker_search = TextField::new("");
    let lay = chat_paint::paint_main_view(
        &mut list,
        Rect::from_size(0.0, 0.0, 1100.0, 900.0),
        &mut composer,
        false,
        &mut sticker_search,
        false,
        Some(&mut form),
        Some(0),
        &ctx,
        1_700_000_100_000,
        &p,
    );

    assert!(lay.drawer_area.width() > 300.0);
    assert!(lay.config_field_rects[0].width() > 60.0);
    assert!(lay.config_field_rects[1].width() > 60.0);
    assert!(lay
        .entries
        .iter()
        .any(|(_, h)| matches!(h, MainHit::SavePersonaConfig)));
    assert!(list.cmds().iter().any(|cmd| matches!(
        cmd,
        DrawCmd::Text { text, .. } if text.contains("内部代号") || text.contains("Internal Name")
    )));
    assert!(list.cmds().iter().any(|cmd| matches!(
        cmd,
        DrawCmd::Text { text, .. } if text.contains("角色身份定位") || text.contains("Role Tag")
    )));
    for r in lay.personality_slider_rects {
        assert!(r.width() > 40.0);
    }
    for r in lay.voice_slider_rects {
        assert!(r.width() > 40.0);
    }
}

#[test]
fn sidebar_and_chat_and_side_desk_produce_complete_hits_in_both_themes() {
    let agent = sample_agent();
    let agents = vec![agent.clone()];
    let mut agent_map = HashMap::new();
    agent_map.insert(agent.id.clone(), agent);
    let conv = sample_conv();
    let convs = vec![conv.clone()];
    let messages = vec![PeerMessage {
        id: "m1".into(),
        conversation_id: conv.id.clone(),
        sender_id: "user".into(),
        msg_type: PeerMessageType::Text,
        content: "你好".into(),
        created_at: 1_700_000_000_000,
        ..Default::default()
    }];
    let agenda = AgendaContextBrief::default();
    let sticker_map = HashMap::new();

    for dark in [false, true] {
        let p = theme::configured_palette(dark);
        let ctx = ViewContext {
            tab: SidebarTab::Chats,
            drawer: RightDrawer::SideDesk,
            agents: &agents,
            agent_map: &agent_map,
            active_blueprint_id: Some("bp-test"),
            conversations: &convs,
            active_conv_id: Some("conv-test"),
            messages: &messages,
            stickers: &[],
            sticker_map: &sticker_map,
            workspace_docs: &[],
            user_libraries: &[],
            moments: &[],
            sim_report: None,
            agenda_brief: &agenda,
            kb_snippets: &[],
            open_loops: &[],
            lexicon: &[],
            memories: &[],
            global_providers: &[],
            active_global_provider: None,
            typing_agent_name: None,
            debouncing_listen: false,
            sticker_picker_open: false,
            sticker_searching: false,
            doc_picker_open: false,
            quote_msg: None,
            hovered_hit: None,
            hovered_sidebar_hit: Some(&SidebarHit::SwitchTab(SidebarTab::Contacts)),
            sidebar_scroll: 0.0,
            roles_scroll: 0.0,
            messages_scroll: 0.0,
            moments_scroll: 0.0,
            drawer_scroll: 0.0,
        };
        let mut list = DrawList::new();
        let mut search = TextField::new("search");
        let side = paint_sidebar(
            &mut list,
            Rect::from_size(0.0, 0.0, 260.0, 720.0),
            &mut search,
            false,
            &ctx,
            1_700_000_100_000,
            &p,
        );
        assert!(side
            .entries
            .iter()
            .any(|(_, h)| matches!(h, SidebarHit::SwitchTab(SidebarTab::Contacts))));
        assert!(side
            .entries
            .iter()
            .any(|(_, h)| matches!(h, SidebarHit::SelectConversation(id) if id == "conv-test")));

        let mut composer = TextField::new("reply");
        let mut sticker_search = TextField::new("");
        let main = chat_paint::paint_main_view(
            &mut list,
            Rect::from_size(260.0, 0.0, 960.0, 720.0),
            &mut composer,
            false,
            &mut sticker_search,
            false,
            None,
            None,
            &ctx,
            1_700_000_100_000,
            &p,
        );
        assert!(main.drawer_area.width() > 280.0);
        assert!(main.drawer_content_height > 200.0);
        assert!(main
            .entries
            .iter()
            .any(|(_, h)| matches!(h, MainHit::ToggleSideDesk)));
        assert!(main
            .entries
            .iter()
            .any(|(_, h)| matches!(h, MainHit::SendButton)));
    }
}
