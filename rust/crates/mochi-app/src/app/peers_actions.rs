//! 伙伴（Peers）交互事件处理：
//! 负责角色模板创建与编辑、必填初始条件校验与对话实例化、实例 ±15% 性格微调、
//! 富媒体卡片发送与跳转（链接卡片 / 墨池文档卡片 / 日程跳转）、主动记忆沉淀、以及消息撤回与重新编辑。

use mochi_core::foundation::work_pool;
use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

use mochi_core::ai::providers;
use mochi_core::peers::{
    self, DialogueExemplar, MomentComment, OcVoiceAnchors, PeerAiMode, PeerMessage,
    PeerMessageType, PeerMountConfig, PersonaCapsule, MAX_INSTANCE_TUNE_DELTA,
};

use super::peers::WorkerEvent;
use super::*;
use crate::ui::peers::{
    MainHit, PersonaConfigForm, RightDrawer, SidebarHit, SidebarTab, CONFIG_FIELD_COUNT,
};

impl App {
    pub(super) fn on_peers_sidebar_click(&mut self, x: f32, y: f32) {
        let Some(hit) = self.peers.sidebar_layout.hit(x, y) else {
            return;
        };
        match hit {
            SidebarHit::SwitchTab(tab) => {
                self.peers.tab = tab;
                self.peers.sticker_picker_open = false;
                self.peers.doc_picker_open = false;
                if let Some(f) = self.peers.config_form.as_mut() {
                    f.instantiating_modal = false;
                }
                if tab == SidebarTab::Contacts {
                    self.peers.drawer = RightDrawer::None;
                } else if tab == SidebarTab::Simulator {
                    self.ensure_peer_simulation();
                }
                self.focus = Focus::Main;
            }
            SidebarHit::SearchField => {
                self.focus = Focus::PeerSearch;
                let r = self.peers.sidebar_layout.search_rect;
                self.peers.search.click(x - (r.left + 32.0), false);
            }
            SidebarHit::NewAgent => {
                self.create_new_custom_peer();
            }
            SidebarHit::ImportCard => {
                self.start_import_chatlog_flow(HWND(self.hwnd_raw as *mut _), x, y);
            }
            SidebarHit::SelectConversation(conv_id) => {
                self.peers.tab = SidebarTab::Chats;
                self.peers.active_conv_id = Some(conv_id);
                self.peers.sticker_picker_open = false;
                self.peers.doc_picker_open = false;
                self.peers.quote_msg_id = None;
                self.acknowledge_active_peer_chat();
                self.reload_active_peer_conversation();
                self.peers.messages_scroll = 100_000.0;
                if self.peers.drawer == RightDrawer::PersonaConfig {
                    self.open_active_instance_tuning_form();
                }
                self.focus = Focus::PeerInput;
            }
            SidebarHit::SelectContact(agent_id) => {
                self.peers.tab = SidebarTab::Contacts;
                self.peers.active_blueprint_id = Some(agent_id.clone());
                self.peers.roles_scroll = 0.0;
                if let Some(f) = self.peers.config_form.as_mut() {
                    f.instantiating_modal = false;
                }
                if self.peers.drawer == RightDrawer::PersonaConfig {
                    self.open_blueprint_editor_form(&agent_id);
                }
                self.focus = Focus::Main;
            }
        }
        self.sync_input_scopes();
        self.invalidate_main();
    }

    pub(super) fn on_peers_main_click(&mut self, hwnd: HWND, x: f32, y: f32) {
        self.peers.dragging_slider = None;
        let Some(hit) = self.peers.main_layout.hit(x, y) else {
            self.peers.sticker_picker_open = false;
            self.peers.doc_picker_open = false;
            self.focus = Focus::Main;
            self.sync_input_scopes();
            self.invalidate_main();
            return;
        };

        match hit {
            MainHit::SwitchToRolesTab => {
                self.peers.tab = SidebarTab::Contacts;
                self.peers.drawer = RightDrawer::None;
                self.focus = Focus::Main;
            }
            MainHit::CreateBlueprint => {
                self.create_new_custom_peer();
            }
            MainHit::ImportChatLogPersona => {
                self.start_import_chatlog_flow(hwnd, x, y);
            }
            MainHit::OpenBlueprintEditor(agent_id) => {
                self.peers.active_blueprint_id = Some(agent_id.clone());
                self.open_blueprint_editor_form(&agent_id);
                self.peers.drawer = RightDrawer::PersonaConfig;
            }
            MainHit::DeleteBlueprint(agent_id) => {
                if let Some(store) = self.peers.store.clone() {
                    let _ = store.delete_agent(&agent_id);
                    if self.peers.active_blueprint_id.as_deref() == Some(agent_id.as_str()) {
                        self.peers.active_blueprint_id = None;
                    }
                    self.peers.drawer = RightDrawer::None;
                    self.peers.config_form = None;
                    self.reload_peers_snapshot(false);
                }
            }
            MainHit::OpenInstantiateModal(agent_id) => {
                self.peers.active_blueprint_id = Some(agent_id.clone());
                self.open_instantiation_modal(&agent_id);
            }
            MainHit::PickAvatarPreset(av_id) => {
                if let Some(form) = self.peers.config_form.as_mut() {
                    form.selected_avatar = av_id;
                }
            }
            MainHit::PickCustomAvatarFile => {
                if let Some(path) = platform::pick_file(hwnd) {
                    if let Some(form) = self.peers.config_form.as_mut() {
                        form.selected_avatar = format!("custom:{}", path.to_string_lossy());
                    }
                }
            }
            MainHit::PickConditionOption(cond_idx, opt_idx) => {
                if let Some(form) = self.peers.config_form.as_mut() {
                    if let Some(opt) = form
                        .condition_specs
                        .get(cond_idx)
                        .and_then(|s| s.options.get(opt_idx))
                        .cloned()
                    {
                        let slot = 18 + cond_idx;
                        if slot < CONFIG_FIELD_COUNT {
                            form.fields[slot].set_text(&opt);
                            form.instantiation_error.clear();
                            self.focus = Focus::PeerConfigField(slot);
                        }
                    }
                }
            }
            MainHit::ToggleCreateParallelLib => {
                if let Some(form) = self.peers.config_form.as_mut() {
                    form.create_parallel_library = !form.create_parallel_library;
                }
            }
            MainHit::ToggleInstAgenda => {
                if let Some(form) = self.peers.config_form.as_mut() {
                    form.mount_agenda = !form.mount_agenda;
                }
            }
            MainHit::ToggleInstKb => {
                let first_lib = self
                    .collect_user_non_peer_libraries()
                    .into_iter()
                    .next()
                    .map(|(_, p)| p);
                if let Some(form) = self.peers.config_form.as_mut() {
                    form.mount_kb = !form.mount_kb;
                    if form.mount_kb && form.selected_kb_paths.is_empty() {
                        if let Some(p) = first_lib {
                            form.selected_kb_paths.push(p);
                        }
                    }
                }
            }
            MainHit::ToggleInstKbLibrary(lib_path) => {
                if let Some(form) = self.peers.config_form.as_mut() {
                    if let Some(pos) = form.selected_kb_paths.iter().position(|p| p == &lib_path) {
                        form.selected_kb_paths.remove(pos);
                    } else {
                        form.selected_kb_paths.push(lib_path);
                    }
                }
            }
            MainHit::CancelInstantiate => {
                if let Some(f) = self.peers.config_form.as_mut() {
                    f.instantiating_modal = false;
                    f.instantiation_error.clear();
                }
                self.focus = Focus::Main;
            }
            MainHit::ConfirmInstantiate => {
                self.confirm_instantiate_conversation(hwnd);
            }
            MainHit::TriggerStudyStep => {
                self.spawn_manual_study_step_job(hwnd);
            }
            MainHit::ToggleLiveWebSearch => {
                self.toggle_live_conv_permission(0, None);
            }
            MainHit::ToggleLiveAgenda => {
                self.toggle_live_conv_permission(1, None);
            }
            MainHit::ToggleLiveKb => {
                self.toggle_live_conv_permission(2, None);
            }
            MainHit::ToggleLiveKbLibrary(path) => {
                self.toggle_live_conv_permission(3, Some(path));
            }
            MainHit::StickerSearchField => {
                self.focus = Focus::PeerConfigField(99);
                let r = self.peers.main_layout.sticker_search_rect;
                self.peers.sticker_search.click(x - (r.left + 10.0), false);
            }
            MainHit::StickerSearchSubmit => {
                self.trigger_live_sticker_web_search(hwnd);
            }
            MainHit::SelectConversationFromRole(conv_id) => {
                self.peers.tab = SidebarTab::Chats;
                self.peers.active_conv_id = Some(conv_id);
                self.peers.drawer = RightDrawer::None;
                self.acknowledge_active_peer_chat();
                self.reload_active_peer_conversation();
                self.peers.messages_scroll = 100_000.0;
                self.focus = Focus::PeerInput;
            }
            MainHit::ComposerField => {
                self.peers.sticker_picker_open = false;
                self.peers.doc_picker_open = false;
                self.focus = Focus::PeerInput;
                let rect = self.peers.main_layout.composer_rect;
                self.peers.composer.multiline_click(rect, x, y);
            }
            MainHit::SendButton => {
                self.submit_peer_user_message();
            }
            MainHit::ToggleStickerPicker => {
                self.peers.doc_picker_open = false;
                self.peers.sticker_picker_open = !self.peers.sticker_picker_open;
            }
            MainHit::ToggleDocPicker => {
                self.peers.sticker_picker_open = false;
                self.peers.doc_picker_open = !self.peers.doc_picker_open;
                if self.peers.doc_picker_open {
                    self.refresh_workspace_doc_picker_items();
                }
            }
            MainHit::SendWorkspaceDocCard(idx) => {
                self.peers.doc_picker_open = false;
                if let Some(card) = self.peers.workspace_docs.get(idx).cloned() {
                    self.send_peer_user_file_card(card);
                }
            }
            MainHit::SendSticker(sticker_id) => {
                self.peers.sticker_picker_open = false;
                self.send_peer_user_sticker(&sticker_id);
            }
            MainHit::StealClipboardSticker => {
                self.steal_sticker_from_clipboard();
            }
            MainHit::NudgeAgent(agent_id) => {
                if !agent_id.is_empty() {
                    self.send_peer_nudge(&agent_id);
                }
            }
            MainHit::QuoteMessage(msg_id) => {
                self.peers.quote_msg_id = Some(msg_id);
                self.focus = Focus::PeerInput;
            }
            MainHit::ClearQuote => {
                self.peers.quote_msg_id = None;
            }
            MainHit::RecallMessage(msg_id) => {
                self.recall_peer_message_and_cancel_pending(&msg_id);
            }
            MainHit::ReeditMessage(msg_id) => {
                if let Some(msg) = self
                    .peers
                    .messages
                    .iter()
                    .find(|m| m.id == msg_id && m.sender_id == "user")
                {
                    let draft = msg.content.clone();
                    self.peers.composer.set_text(&draft);
                    self.focus = Focus::PeerInput;
                }
            }
            MainHit::OpenLinkUrl(url) => {
                let _ = platform::open_external(&url);
            }
            MainHit::JumpToSchedule => {
                self.state.view = WorkspaceView::Schedule;
                self.focus = Focus::Main;
                self.sync_state();
            }
            MainHit::TogglePin => {
                if let (Some(store), Some(cid)) =
                    (self.peers.store.clone(), self.peers.active_conv_id.clone())
                {
                    if let Some(mut conv) = self
                        .peers
                        .conversations
                        .iter()
                        .find(|c| c.id == cid)
                        .cloned()
                    {
                        conv.is_pinned = !conv.is_pinned;
                        let _ = store.save_conversation(&conv);
                        self.reload_peers_snapshot(false);
                    }
                }
            }
            MainHit::ToggleMute => {
                if let (Some(store), Some(cid)) =
                    (self.peers.store.clone(), self.peers.active_conv_id.clone())
                {
                    if let Some(mut conv) = self
                        .peers
                        .conversations
                        .iter()
                        .find(|c| c.id == cid)
                        .cloned()
                    {
                        conv.is_muted = !conv.is_muted;
                        let _ = store.save_conversation(&conv);
                        self.reload_peers_snapshot(false);
                    }
                }
            }
            MainHit::TriggerCruiser => {
                let _ = self.trigger_proactive_cruiser(hwnd, true);
            }
            MainHit::TriggerMemorySediment => {
                self.spawn_memory_sedimentation_job(hwnd);
            }
            MainHit::DeleteMemory(mem_id) => {
                if let Some(store) = self.peers.store.clone() {
                    let _ = store.delete_memory(&mem_id);
                    self.reload_active_peer_conversation();
                }
            }
            MainHit::ToggleSideDesk => {
                self.peers.drawer_scroll = 0.0;
                self.peers.drawer = if self.peers.drawer == RightDrawer::SideDesk {
                    RightDrawer::None
                } else {
                    self.reload_active_peer_conversation();
                    RightDrawer::SideDesk
                };
            }
            MainHit::TogglePersonaDrawer => {
                self.peers.drawer_scroll = 0.0;
                if self.peers.drawer == RightDrawer::PersonaConfig {
                    self.peers.drawer = RightDrawer::None;
                    self.focus = Focus::Main;
                } else {
                    if self.peers.tab == SidebarTab::Contacts {
                        if let Some(id) = self.peers.active_blueprint_id.clone() {
                            self.open_blueprint_editor_form(&id);
                        }
                    } else {
                        self.open_active_instance_tuning_form();
                    }
                    self.peers.drawer = RightDrawer::PersonaConfig;
                }
            }
            MainHit::OpenWorkspaceNote(path_str) => {
                let path = Path::new(&path_str);
                if path.is_file() && self.open_file_from_ui(path) {
                    self.state.view = WorkspaceView::Editor;
                    self.focus = Focus::Main;
                    self.sync_state();
                }
            }
            MainHit::LikeMoment(moment_id) => {
                if let Some(store) = self.peers.store.clone() {
                    let _ = store.toggle_moment_like(&moment_id);
                    if let Ok(m) = store.list_moments(40) {
                        self.peers.moments = m;
                    }
                }
            }
            MainHit::CommentMomentToChat(moment_id) => {
                self.comment_moment_and_jump_to_chat(&moment_id);
            }
            MainHit::SelectSimAgent(agent_id) => {
                self.peers.sim_agent_id = Some(agent_id.clone());
                if let Some(ag) = self.peers.agent_map.get(&agent_id) {
                    self.peers.sim_report =
                        Some(peers::simulate_week_168h(ag, self.peers.sim_seed));
                }
            }
            MainHit::RerunSimulation => {
                self.peers.sim_seed = self.peers.sim_seed.wrapping_add(7919);
                self.peers.sim_report = None;
                self.ensure_peer_simulation();
            }
            MainHit::ApplyArchetype(idx) => {
                if let Some(form) = self.peers.config_form.as_mut() {
                    if !form.is_instance_mode {
                        let mut anchors = OcVoiceAnchors::default();
                        peers::apply_archetype_preset(
                            idx,
                            &mut form.personality,
                            &mut form.voice,
                            &mut anchors,
                        );
                        form.fields[7].set_text(&anchors.catchphrases);
                        form.fields[8].set_text(&anchors.ending_particles);
                        let (u_say, a_rep) = match idx {
                            0 => ("这道题卡半小时了 好烦", "第几行卡了\n发来"),
                            1 => (
                                "今晚不想学了 想直接躺平",
                                "不是哥们 这才八点半\n先瘫十分钟起来把收尾弄完",
                            ),
                            2 => (
                                "刚考完出来 人麻了",
                                "救命 哪道大题这么阴间？？\n我也刚被折磨完 快吐苦水",
                            ),
                            3 => (
                                "大半夜睡不着 脑子乱转",
                                "巧了 我也在盯屏幕\n刚踩了个挺邪门的坑",
                            ),
                            _ => (
                                "最近事情堆一块儿 有点喘不过气",
                                "慢慢来 一件件顺\n今晚先把最急的那件放一边歇会儿",
                            ),
                        };
                        form.fields[14].set_text(u_say);
                        form.fields[15].set_text(a_rep);
                    }
                }
            }
            MainHit::PersonalitySlider(idx) => {
                if idx < self.peers.main_layout.personality_slider_rects.len() {
                    let track = self.peers.main_layout.personality_slider_rects[idx];
                    if track.width() > 2.0 {
                        let raw_v = ((x - track.left) / track.width()).clamp(0.0, 1.0);
                        if let Some(form) = self.peers.config_form.as_mut() {
                            let v = if form.is_instance_mode {
                                let base = form.baseline_personality.get(idx);
                                raw_v.clamp(
                                    (base - MAX_INSTANCE_TUNE_DELTA).max(0.0),
                                    (base + MAX_INSTANCE_TUNE_DELTA).min(1.0),
                                )
                            } else {
                                raw_v
                            };
                            form.personality.set(idx, v);
                            self.peers.dragging_slider = Some((true, idx));
                        }
                    }
                }
            }
            MainHit::VoiceSlider(idx) => {
                if idx < self.peers.main_layout.voice_slider_rects.len() {
                    let track = self.peers.main_layout.voice_slider_rects[idx];
                    if track.width() > 2.0 {
                        let raw_v = ((x - track.left) / track.width()).clamp(0.0, 1.0);
                        if let Some(form) = self.peers.config_form.as_mut() {
                            let v = if form.is_instance_mode {
                                let base = form.baseline_voice.get(idx);
                                raw_v.clamp(
                                    (base - MAX_INSTANCE_TUNE_DELTA).max(0.0),
                                    (base + MAX_INSTANCE_TUNE_DELTA).min(1.0),
                                )
                            } else {
                                raw_v
                            };
                            form.voice.set(idx, v);
                            self.peers.dragging_slider = Some((false, idx));
                        }
                    }
                }
            }
            MainHit::SelectAiMode(mode) => {
                if let Some(form) = self.peers.config_form.as_mut() {
                    form.ai_mode_kind = mode;
                    if mode == 1 && form.selected_provider_id.is_empty() {
                        if let Some(first) = providers::list(&self.settings).first() {
                            form.selected_provider_id = first.id.clone();
                        }
                    }
                }
            }
            MainHit::CycleSelectedProvider => {
                let all = providers::list(&self.settings);
                if !all.is_empty() {
                    if let Some(form) = self.peers.config_form.as_mut() {
                        let cur = all
                            .iter()
                            .position(|p| p.id == form.selected_provider_id)
                            .unwrap_or(0);
                        form.selected_provider_id = all[(cur + 1) % all.len()].id.clone();
                    }
                }
            }
            MainHit::CycleCustomProtocol => {
                const PROTOS: &[&str] = &[
                    "openai-completions",
                    "anthropic-messages",
                    "codex-subscription",
                    "claude-code",
                    "grok-cli",
                ];
                if let Some(form) = self.peers.config_form.as_mut() {
                    let idx = PROTOS
                        .iter()
                        .position(|p| *p == form.custom_protocol)
                        .unwrap_or(0);
                    form.custom_protocol = PROTOS[(idx + 1) % PROTOS.len()].to_owned();
                }
            }
            MainHit::ToggleWebSearchTool => {
                if let Some(form) = self.peers.config_form.as_mut() {
                    form.enable_web_search = !form.enable_web_search;
                }
            }
            MainHit::ToggleMountAgenda => {
                if let Some(form) = self.peers.config_form.as_mut() {
                    form.mount_agenda = !form.mount_agenda;
                }
            }
            MainHit::ToggleMountKb => {
                if let Some(form) = self.peers.config_form.as_mut() {
                    form.mount_kb = !form.mount_kb;
                }
            }
            MainHit::ToggleDesktopAware => {
                if let Some(form) = self.peers.config_form.as_mut() {
                    form.desktop_awareness = !form.desktop_awareness;
                }
            }
            MainHit::ConfigField(slot) => {
                if slot < CONFIG_FIELD_COUNT {
                    self.focus = Focus::PeerConfigField(slot);
                    let r = self.peers.main_layout.config_field_rects[slot];
                    if let Some(form) = self.peers.config_form.as_mut() {
                        form.instantiation_error.clear();
                        if PersonaConfigForm::is_multiline_slot(slot) {
                            form.fields[slot].multiline_click(r, x, y);
                        } else if slot == 13 {
                            form.fields[13].click_masked(x - (r.left + 10.0), false);
                        } else {
                            form.fields[slot].click(x - (r.left + 10.0), false);
                        }
                    }
                }
            }
            MainHit::SavePersonaConfig => {
                self.save_active_persona_config();
            }
            MainHit::ExportPersonaJson => {
                self.export_active_persona_to_clipboard();
            }
            MainHit::ImportPersonaJson => {
                self.import_persona_from_clipboard();
            }
        }

        self.sync_input_scopes();
        self.invalidate_main();
    }

    pub(super) fn on_peers_key(&mut self, key: u16, shift: bool, ctrl: bool) -> bool {
        match self.focus {
            Focus::PeerSearch => match self.peers.search.key(key, shift, ctrl) {
                FieldKey::Cancel => {
                    self.peers.search.clear();
                    self.focus = Focus::Main;
                    true
                }
                FieldKey::Submit | FieldKey::Edited => {
                    self.peers.sidebar_scroll = 0.0;
                    true
                }
                FieldKey::Ignored => false,
            },
            Focus::PeerInput => {
                if key == 0x0d && !shift && !ctrl {
                    self.submit_peer_user_message();
                    return true;
                }
                let rect = self.peers.main_layout.composer_rect;
                match self.peers.composer.multiline_key(rect, key, shift, ctrl) {
                    FieldKey::Submit => {
                        if !shift {
                            self.submit_peer_user_message();
                        }
                        true
                    }
                    FieldKey::Cancel => {
                        if self.peers.quote_msg_id.is_some() {
                            self.peers.quote_msg_id = None;
                        } else {
                            self.focus = Focus::Main;
                        }
                        true
                    }
                    FieldKey::Edited => {
                        self.peers.last_composer_edit_at = Some(Instant::now());
                        true
                    }
                    FieldKey::Ignored => false,
                }
            }
            Focus::PeerConfigField(99) => match self.peers.sticker_search.key(key, shift, ctrl) {
                FieldKey::Submit => {
                    self.trigger_live_sticker_web_search(HWND(self.hwnd_raw as *mut _));
                    true
                }
                FieldKey::Cancel => {
                    self.focus = Focus::PeerInput;
                    true
                }
                FieldKey::Edited => true,
                FieldKey::Ignored => false,
            },
            Focus::PeerConfigField(slot) => {
                let Some(form) = self.peers.config_form.as_mut() else {
                    self.focus = Focus::Main;
                    return false;
                };
                let instantiating = form.instantiating_modal;
                if key == 0x09 {
                    let next = if instantiating {
                        let max_slot = 18 + form.condition_specs.len().clamp(1, 5) - 1;
                        if shift {
                            if slot <= 17 {
                                max_slot
                            } else {
                                slot - 1
                            }
                        } else if slot >= max_slot {
                            17
                        } else {
                            slot + 1
                        }
                    } else if shift {
                        (slot + 16) % 17
                    } else {
                        (slot + 1) % 17
                    };
                    self.focus = Focus::PeerConfigField(next);
                    return true;
                }
                let idx = slot.min(CONFIG_FIELD_COUNT - 1);
                let rect = self.peers.main_layout.config_field_rects[idx];
                let is_multi = PersonaConfigForm::is_multiline_slot(idx);
                let outcome = if is_multi {
                    form.fields[idx].multiline_key(rect, key, shift, ctrl)
                } else {
                    form.fields[idx].key(key, shift, ctrl)
                };
                match outcome {
                    FieldKey::Submit if !is_multi || ctrl => {
                        if instantiating {
                            self.confirm_instantiate_conversation(HWND(self.hwnd_raw as *mut _));
                        } else {
                            self.save_active_persona_config();
                        }
                        true
                    }
                    FieldKey::Cancel => {
                        self.focus = Focus::Main;
                        true
                    }
                    FieldKey::Submit | FieldKey::Edited => true,
                    FieldKey::Ignored => false,
                }
            }
            _ => false,
        }
    }

    pub(super) fn on_peers_wheel(&mut self, x: f32, y: f32, step: f32) -> bool {
        if self.peers.sidebar_layout.list_area.contains(x, y) {
            self.peers.sidebar_scroll = (self.peers.sidebar_scroll - step)
                .clamp(0.0, self.peers.sidebar_layout.max_scroll());
            return true;
        }
        let modal_open = self
            .peers
            .config_form
            .as_ref()
            .is_some_and(|f| f.instantiating_modal);
        if (self.peers.drawer != RightDrawer::None || modal_open)
            && self.peers.main_layout.drawer_area.contains(x, y)
        {
            self.peers.drawer_scroll = (self.peers.drawer_scroll - step)
                .clamp(0.0, self.peers.main_layout.max_drawer_scroll());
            return true;
        }
        if self.peers.main_layout.messages_area.contains(x, y) {
            let max = self.peers.main_layout.max_messages_scroll();
            if self.peers.tab == SidebarTab::Moments {
                self.peers.moments_scroll = (self.peers.moments_scroll - step).clamp(0.0, max);
            } else if self.peers.tab == SidebarTab::Contacts {
                self.peers.roles_scroll = (self.peers.roles_scroll - step).clamp(0.0, max);
            } else {
                self.peers.messages_scroll = (self.peers.messages_scroll - step).clamp(0.0, max);
            }
            return true;
        }
        false
    }

    pub(super) fn on_peers_hover(&mut self, x: f32, y: f32) -> bool {
        let mut slider_dragged = false;
        if let Some((is_personality, idx)) = self.peers.dragging_slider {
            // SAFETY: 只读查询鼠标左键按下态，用于实时拖动滑块。
            let lbutton_down =
                unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState(0x01) < 0 };
            if lbutton_down {
                let track = if is_personality {
                    self.peers.main_layout.personality_slider_rects[idx]
                } else {
                    self.peers.main_layout.voice_slider_rects[idx]
                };
                if track.width() > 2.0 {
                    let raw_v = ((x - track.left) / track.width()).clamp(0.0, 1.0);
                    if let Some(form) = self.peers.config_form.as_mut() {
                        if is_personality {
                            let v = if form.is_instance_mode {
                                let b = form.baseline_personality.get(idx);
                                raw_v.clamp(
                                    (b - MAX_INSTANCE_TUNE_DELTA).max(0.0),
                                    (b + MAX_INSTANCE_TUNE_DELTA).min(1.0),
                                )
                            } else {
                                raw_v
                            };
                            form.personality.set(idx, v);
                        } else {
                            let v = if form.is_instance_mode {
                                let b = form.baseline_voice.get(idx);
                                raw_v.clamp(
                                    (b - MAX_INSTANCE_TUNE_DELTA).max(0.0),
                                    (b + MAX_INSTANCE_TUNE_DELTA).min(1.0),
                                )
                            } else {
                                raw_v
                            };
                            form.voice.set(idx, v);
                        }
                        slider_dragged = true;
                    }
                }
            } else {
                self.peers.dragging_slider = None;
            }
        }

        let hit = self.peers.main_layout.hit(x, y);
        let side_hit = self.peers.sidebar_layout.hit(x, y);
        let changed = self.peers.hovered_hit != hit
            || self.peers.hovered_sidebar_hit != side_hit
            || slider_dragged;
        self.peers.hovered_hit = hit;
        self.peers.hovered_sidebar_hit = side_hit;
        changed
    }

    pub(super) fn submit_peer_user_message(&mut self) {
        let text = self.peers.composer.text().trim().to_owned();
        if text.is_empty() {
            return;
        }
        self.peers.composer.clear();
        let Some(store) = self.peers.store.clone() else {
            return;
        };
        let Some(conv_id) = self.peers.active_conv_id.clone() else {
            return;
        };
        let ws_root = self.shell.workspace().map(|w| w.root.clone());
        let now_ms = Self::now_ms();
        let msg_id = format!("msg-user-{}", now_ms);
        let msg = PeerMessage {
            id: msg_id.clone(),
            conversation_id: conv_id.clone(),
            sender_id: "user".into(),
            msg_type: PeerMessageType::Text,
            content: text.clone(),
            reply_to_msg_id: self.peers.quote_msg_id.take(),
            created_at: now_ms,
            ..Default::default()
        };
        let _ = store.append_message(&msg, false);

        // 若用户消息中自带 URL 或 [[墨池双链]]，自动在气泡下渲染对应可点击卡片！
        if let Some(lcard) = peers::detect_first_url_card(&text, false) {
            let card_msg = PeerMessage {
                id: format!("msg-user-link-{}", now_ms + 1),
                conversation_id: conv_id.clone(),
                sender_id: "user".into(),
                msg_type: PeerMessageType::LinkCard,
                content: lcard.title.clone(),
                link_card: Some(lcard),
                created_at: now_ms + 1,
                ..Default::default()
            };
            let _ = store.append_message(&card_msg, false);
        }
        if let Some(fcard) = peers::detect_wikilink_file_card(ws_root.as_deref(), &text) {
            let card_msg = PeerMessage {
                id: format!("msg-user-file-{}", now_ms + 2),
                conversation_id: conv_id.clone(),
                sender_id: "user".into(),
                msg_type: PeerMessageType::WorkspaceFileCard,
                content: fcard.title.clone(),
                file_card: Some(fcard),
                created_at: now_ms + 2,
                ..Default::default()
            };
            let _ = store.append_message(&card_msg, false);
        }

        self.reload_peers_snapshot(false);
        self.peers.messages_scroll = 100_000.0;

        self.queue_user_burst_line(conv_id, text, msg_id, 1600);
    }

    fn send_peer_user_file_card(&mut self, card: peers::WorkspaceFileCardMeta) {
        let Some(store) = self.peers.store.clone() else {
            return;
        };
        let Some(conv_id) = self.peers.active_conv_id.clone() else {
            return;
        };
        let now_ms = Self::now_ms();
        let msg_id = format!("msg-user-fcard-{}", now_ms);
        let msg = PeerMessage {
            id: msg_id.clone(),
            conversation_id: conv_id.clone(),
            sender_id: "user".into(),
            msg_type: PeerMessageType::WorkspaceFileCard,
            content: card.title.clone(),
            file_card: Some(card.clone()),
            created_at: now_ms,
            ..Default::default()
        };
        let _ = store.append_message(&msg, false);
        self.reload_peers_snapshot(false);
        self.peers.messages_scroll = 100_000.0;

        self.queue_user_burst_line(
            conv_id,
            format!(
                "我给你发了一篇我的墨池文档卡片 [[{}]]（{}）",
                card.title, card.rel_path
            ),
            msg_id,
            1200,
        );
    }

    fn queue_user_burst_line(
        &mut self,
        conv_id: String,
        line: String,
        msg_id: String,
        delay_ms: u64,
    ) {
        if let Some(cancel) = self.peers.active_cancel.take() {
            cancel.store(true, Ordering::Relaxed);
        }
        if self.peers.burst_conv_id.as_deref() != Some(conv_id.as_str()) {
            self.peers.burst_conv_id = Some(conv_id);
            self.peers.burst_lines.clear();
            self.peers.burst_started_at = Some(Instant::now());
        }
        self.peers.burst_lines.push(line);
        self.peers.burst_last_msg_id = Some(msg_id);
        self.peers.debounce_due_at = Some(Instant::now() + Duration::from_millis(delay_ms));
        self.peers.timer_armed = false;
    }

    /// 撤回消息：若撤回的是用户刚发出的消息，立即取消待触发防抖与正在生成的 AI 回复队列，防止 AI 对已撤回内容继续作答！
    pub(super) fn recall_peer_message_and_cancel_pending(&mut self, msg_id: &str) {
        let Some(store) = self.peers.store.clone() else {
            return;
        };
        let Some(cid) = self.peers.active_conv_id.clone() else {
            return;
        };
        if let Ok(Some(recalled)) = store.recall_message(&cid, msg_id) {
            if recalled.sender_id == "user" {
                if let Some(cancel) = self.peers.active_cancel.take() {
                    cancel.store(true, Ordering::Relaxed);
                }
                self.peers.turn_generation = self.peers.turn_generation.wrapping_add(1);
                if self.peers.burst_conv_id.as_deref() == Some(cid.as_str()) {
                    self.peers.burst_lines.retain(|l| l != &recalled.content);
                    if self.peers.burst_lines.is_empty() {
                        self.peers.debounce_due_at = None;
                        self.peers.burst_conv_id = None;
                    }
                }
                self.peers
                    .delivery_queue
                    .retain(|d| d.conversation_id != cid);
            }
            self.reload_peers_snapshot(false);
        }
    }

    fn spawn_memory_sedimentation_job(&mut self, hwnd: HWND) {
        let Some(store) = self.peers.store.clone() else {
            return;
        };
        let Some(cid) = self.peers.active_conv_id.clone() else {
            return;
        };
        let Some(conv) = self
            .peers
            .conversations
            .iter()
            .find(|c| c.id == cid)
            .cloned()
        else {
            return;
        };
        let aid = if !conv.blueprint_agent_id.is_empty() {
            conv.blueprint_agent_id.clone()
        } else if let Some(first) = conv.member_agent_ids.first() {
            first.clone()
        } else {
            return;
        };
        let Some(bp) = self.peers.agent_map.get(&aid).cloned() else {
            return;
        };
        let eff_agent = conv.effective_agent(&bp);
        let settings = Arc::clone(&self.settings);
        let ws_root = self.shell.workspace().map(|w| w.root.clone());
        let tx = self.peers.tx.clone();
        let hwnd_raw = hwnd.0 as isize;
        let now_ms = Self::now_ms();

        work_pool::background()
            .spawn(move || {
                if let Ok(rep) = peers::sediment_conversation_memories(
                    &store,
                    &settings,
                    ws_root.as_deref(),
                    &conv,
                    &eff_agent,
                    now_ms,
                ) {
                    let _ = tx.send(WorkerEvent::SedimentReady {
                        distilled_memories: rep.distilled_memories,
                        created_open_loops: rep.created_open_loops,
                    });
                    if hwnd_raw != 0 {
                        // SAFETY: 向主窗口发送完成唤醒消息。
                        unsafe {
                            let _ = PostMessageW(
                                Some(HWND(hwnd_raw as *mut _)),
                                platform::WM_APP_PEER_READY,
                                WPARAM(0),
                                LPARAM(0),
                            );
                        }
                    }
                }
            })
            .expect("submit worker task");
    }

    fn send_peer_user_sticker(&mut self, sticker_id: &str) {
        let Some(store) = self.peers.store.clone() else {
            return;
        };
        let Some(conv_id) = self.peers.active_conv_id.clone() else {
            return;
        };
        let Some(stk) = self.peers.sticker_map.get(sticker_id).cloned() else {
            return;
        };
        let now_ms = Self::now_ms();
        let msg_id = format!("msg-user-stk-{}", now_ms);
        let msg = PeerMessage {
            id: msg_id.clone(),
            conversation_id: conv_id.clone(),
            sender_id: "user".into(),
            msg_type: PeerMessageType::Sticker,
            content: format!("[{}]", stk.title),
            sticker_id: Some(stk.id.clone()),
            created_at: now_ms,
            ..Default::default()
        };
        let _ = store.append_message(&msg, false);
        self.reload_peers_snapshot(false);
        self.peers.messages_scroll = 100_000.0;

        self.queue_user_burst_line(
            conv_id,
            format!("[发送了表情：{}（{}）]", stk.title, stk.emotion_tags),
            msg_id,
            1400,
        );
    }

    fn steal_sticker_from_clipboard(&mut self) {
        let Some(store) = self.peers.store.clone() else {
            return;
        };
        if let Ok(Some(png_bytes)) = platform::read_clipboard_image() {
            if let Ok(item) = store.ingest_stolen_sticker_bytes(
                &png_bytes,
                "私藏表情",
                "表情,调侃,哈哈,回应",
                Self::now_ms(),
            ) {
                self.reload_peers_snapshot(false);
                if self.peers.active_conv_id.is_some() {
                    self.send_peer_user_sticker(&item.id);
                }
                self.show_global_notice_in(
                    crate::ui::notifications::Category::Assistant,
                    mochi_i18n::text("ui.peers.notice.sticker_stolen"),
                );
            }
        }
    }

    fn send_peer_nudge(&mut self, agent_id: &str) {
        let Some(store) = self.peers.store.clone() else {
            return;
        };
        let Some(conv_id) = self.peers.active_conv_id.clone() else {
            return;
        };
        let Some(ag) = self.peers.agent_map.get(agent_id).cloned() else {
            return;
        };
        let now_ms = Self::now_ms();
        let msg_id = format!("msg-nudge-{}", now_ms);
        let nudge_text = format!("你拍了拍「{}」的肩膀（{}）", ag.name, ag.status_badge);
        let msg = PeerMessage {
            id: msg_id.clone(),
            conversation_id: conv_id.clone(),
            sender_id: "user".into(),
            msg_type: PeerMessageType::SystemNudge,
            content: nudge_text,
            created_at: now_ms,
            ..Default::default()
        };
        let _ = store.append_message(&msg, false);
        self.reload_peers_snapshot(false);
        self.peers.messages_scroll = 100_000.0;

        self.queue_user_burst_line(
            conv_id,
            format!("（拍了拍{}，想找你搭话）", ag.name),
            msg_id,
            900,
        );
    }

    fn comment_moment_and_jump_to_chat(&mut self, moment_id: &str) {
        let Some(store) = self.peers.store.clone() else {
            return;
        };
        let Some(mut post) = self
            .peers
            .moments
            .iter()
            .find(|m| m.id == moment_id)
            .cloned()
        else {
            return;
        };
        let now_ms = Self::now_ms();
        post.liked_by_user = true;
        post.comments.push(MomentComment {
            sender_id: "user".into(),
            sender_name: "我".into(),
            content: "刚刷到你这条动态 展开细说 👀".into(),
            created_at: now_ms,
        });
        let _ = store.save_moment(&post);

        if let Some(conv) = self
            .peers
            .conversations
            .iter()
            .find(|c| {
                c.kind == mochi_core::peers::ConversationKind::Direct
                    && (c.blueprint_agent_id == post.agent_id
                        || c.member_agent_ids.first() == Some(&post.agent_id))
            })
            .cloned()
        {
            self.peers.tab = SidebarTab::Chats;
            self.peers.active_conv_id = Some(conv.id.clone());
            self.peers.composer.set_text(&format!(
                "刚看到你那条动态「{}」 展开聊聊？",
                mochi_core::text_util::truncate_chars(&post.content, 18)
            ));
            self.reload_peers_snapshot(false);
            self.focus = Focus::PeerInput;
        }
    }

    pub(super) fn open_blueprint_editor_form(&mut self, agent_id: &str) {
        let Some(agent) = self.peers.agent_map.get(agent_id) else {
            return;
        };
        let secret = self
            .settings
            .get_secret(&peers::custom_agent_secret_key(&agent.id))
            .unwrap_or_default();
        let all = providers::list(&self.settings);
        self.peers.drawer_scroll = 0.0;
        self.peers.config_form = Some(PersonaConfigForm::for_blueprint(agent, &secret, &all));
    }

    pub(super) fn open_active_instance_tuning_form(&mut self) {
        let Some(conv_id) = self.peers.active_conv_id.as_ref() else {
            return;
        };
        let Some(conv) = self.peers.conversations.iter().find(|c| &c.id == conv_id) else {
            return;
        };
        let aid = if !conv.blueprint_agent_id.is_empty() {
            &conv.blueprint_agent_id
        } else if let Some(first) = conv.member_agent_ids.first() {
            first
        } else {
            return;
        };
        let Some(agent) = self.peers.agent_map.get(aid) else {
            return;
        };
        let secret = self
            .settings
            .get_secret(&peers::custom_agent_secret_key(&agent.id))
            .unwrap_or_default();
        let all = providers::list(&self.settings);
        self.peers.drawer_scroll = 0.0;
        self.peers.config_form = Some(PersonaConfigForm::for_instance(agent, conv, &secret, &all));
    }

    pub(super) fn open_instantiation_modal(&mut self, agent_id: &str) {
        let Some(agent) = self.peers.agent_map.get(agent_id) else {
            return;
        };
        let secret = self
            .settings
            .get_secret(&peers::custom_agent_secret_key(&agent.id))
            .unwrap_or_default();
        let all = providers::list(&self.settings);
        self.peers.drawer = RightDrawer::None;
        self.peers.drawer_scroll = 0.0;
        self.peers.config_form = Some(PersonaConfigForm::for_instantiation(agent, &secret, &all));
        self.focus = Focus::PeerConfigField(17);
    }

    fn save_active_persona_config(&mut self) {
        let Some(store) = self.peers.store.clone() else {
            return;
        };
        let Some(form) = self.peers.config_form.as_ref() else {
            return;
        };

        let base_mounts = if form.is_instance_mode {
            form.conversation_id
                .as_deref()
                .and_then(|cid| self.peers.conversations.iter().find(|c| c.id == cid))
                .and_then(|c| c.instance_mounts.clone())
                .or_else(|| {
                    self.peers
                        .agent_map
                        .get(&form.agent_id)
                        .map(|a| a.mounts.clone())
                })
                .unwrap_or_default()
        } else {
            self.peers
                .agent_map
                .get(&form.agent_id)
                .map(|a| a.mounts.clone())
                .unwrap_or_default()
        };

        let mounts = PeerMountConfig {
            enable_web_search: form.enable_web_search,
            mount_agenda: form.mount_agenda,
            mount_workspace_kb: form.mount_kb,
            kb_paths: form.selected_kb_paths.clone(),
            feed_urls: form.fields[10]
                .text()
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .collect(),
            desktop_awareness: form.desktop_awareness,
            ..base_mounts
        };

        let ai_mode = match form.ai_mode_kind {
            1 => PeerAiMode::SelectProvider {
                provider_id: form.selected_provider_id.clone(),
                model_override: form.fields[12].text().trim().to_owned(),
            },
            2 => {
                let secret = form.fields[13].text().trim();
                let _ = self
                    .settings
                    .set_secret(&peers::custom_agent_secret_key(&form.agent_id), secret);
                let _ = self.settings.flush();
                PeerAiMode::CustomProvider {
                    name: format!("{} 专属模型", form.fields[0].text().trim()),
                    protocol: form.custom_protocol.clone(),
                    base_url: form.fields[11].text().trim().to_owned(),
                    model: form.fields[12].text().trim().to_owned(),
                }
            }
            _ => PeerAiMode::InheritGlobal,
        };

        if form.is_instance_mode {
            // 实例模式通过 `save_instance_tuning` 保存会话的微调参数和工具配置。
            if let Some(cid) = form.conversation_id.as_deref() {
                let title = form.fields[0].text().trim();
                let _ = store.save_instance_tuning(
                    cid,
                    Some(title),
                    &form.personality,
                    &form.voice,
                    ai_mode,
                    mounts,
                );
            }
            self.reload_peers_snapshot(false);
            self.peers.drawer = RightDrawer::None;
            self.focus = Focus::Main;
            return;
        }

        // 角色模板模式：完整保存角色模板
        let Some(mut agent) = self.peers.agent_map.get(&form.agent_id).cloned() else {
            return;
        };

        let new_name = form.fields[0].text().trim();
        if !new_name.is_empty() {
            agent.name = new_name.to_owned();
            agent.avatar_glyph = new_name
                .chars()
                .next()
                .map(|c| c.to_string())
                .unwrap_or(agent.avatar_glyph);
        }
        let new_role = form.fields[1].text().trim();
        if !new_role.is_empty() {
            agent.role_tag = new_role.to_owned();
        }
        agent.persona_prompt = form.fields[2].text().trim().to_owned();
        agent.anchors = OcVoiceAnchors {
            life_context: form.fields[3].text().trim().to_owned(),
            relationship_dynamic: form.fields[4].text().trim().to_owned(),
            self_reference: form.fields[5].text().trim().to_owned(),
            user_address: form.fields[6].text().trim().to_owned(),
            catchphrases: form.fields[7].text().trim().to_owned(),
            ending_particles: form.fields[8].text().trim().to_owned(),
            taboo_phrases: form.fields[9].text().trim().to_owned(),
        };
        agent.condition_schema = form.parse_condition_schema_field();
        agent.personality = form.personality.clone();
        agent.voice = form.voice.clone();
        agent.sync_vectors_to_runtime();

        let sample_user = form.fields[14].text().trim();
        let sample_bubbles: Vec<String> = form.fields[15]
            .text()
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect();
        if !sample_user.is_empty() && !sample_bubbles.is_empty() {
            let custom_ex = DialogueExemplar {
                scene: "custom_anchor".into(),
                user_says: sample_user.to_owned(),
                agent_bubbles: sample_bubbles,
            };
            if agent.exemplars.is_empty() {
                agent.exemplars.push(custom_ex);
            } else {
                agent.exemplars[0] = custom_ex;
            }
        }

        agent.mounts = mounts;
        agent.ai_mode = ai_mode;

        let saved_id = agent.id.clone();
        let _ = store.save_agent(&agent);
        if self.peers.sim_agent_id.as_deref() == Some(saved_id.as_str()) {
            self.peers.sim_report = None;
        }
        self.reload_peers_snapshot(false);
        self.peers.drawer = RightDrawer::None;
        self.focus = Focus::Main;
    }

    fn create_new_custom_peer(&mut self) {
        let Some(store) = self.peers.store.clone() else {
            return;
        };
        let capsule = PersonaCapsule {
            name: "未命名角色".into(),
            role_tag: "待定制搭子".into(),
            avatar_glyph: "新".into(),
            accent_color: 0x6366F1,
            bio: "定制 OC 角色模板".into(),
            persona_prompt: String::new(),
            ..Default::default()
        };
        if let Ok(ag) = store.import_persona_capsule(capsule, Self::now_ms()) {
            let new_id = ag.id.clone();
            self.reload_peers_snapshot(false);
            self.peers.tab = SidebarTab::Contacts;
            self.peers.active_blueprint_id = Some(new_id.clone());
            self.open_blueprint_editor_form(&new_id);
            self.peers.drawer = RightDrawer::PersonaConfig;
            self.focus = Focus::PeerConfigField(0);
        }
    }

    fn export_active_persona_to_clipboard(&mut self) {
        let Some(form) = self.peers.config_form.as_ref() else {
            return;
        };
        if let Some(ag) = self.peers.agent_map.get(&form.agent_id) {
            if let Ok(json) = serde_json::to_string_pretty(&ag.to_capsule()) {
                let _ = platform::copy_payload(HWND(self.hwnd_raw as *mut _), &json, None);
            }
        }
    }

    fn import_persona_from_clipboard(&mut self) {
        let Some(store) = self.peers.store.clone() else {
            return;
        };
        use windows::Win32::System::DataExchange::{
            CloseClipboard, GetClipboardData, OpenClipboard,
        };
        let raw_clip = unsafe {
            if OpenClipboard(None).is_err() {
                None
            } else {
                let text = GetClipboardData(13u32).ok().and_then(|h| {
                    let ptr = windows::Win32::System::Memory::GlobalLock(
                        windows::Win32::Foundation::HGLOBAL(h.0),
                    ) as *const u16;
                    if ptr.is_null() {
                        return None;
                    }
                    let mut len = 0usize;
                    while *ptr.add(len) != 0 && len < 65536 {
                        len += 1;
                    }
                    let s = String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len));
                    let _ = windows::Win32::System::Memory::GlobalUnlock(
                        windows::Win32::Foundation::HGLOBAL(h.0),
                    );
                    Some(s)
                });
                let _ = CloseClipboard();
                text
            }
        };
        if let Some(json_str) = raw_clip {
            if let Ok(capsule) = serde_json::from_str::<PersonaCapsule>(&json_str) {
                if let Ok(ag) = store.import_persona_capsule(capsule, Self::now_ms()) {
                    let new_id = ag.id.clone();
                    self.reload_peers_snapshot(false);
                    self.peers.tab = SidebarTab::Contacts;
                    self.peers.active_blueprint_id = Some(new_id);
                }
            }
        }
    }
}
