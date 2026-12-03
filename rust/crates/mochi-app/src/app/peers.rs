//! 管理角色模板和会话状态，合并用户输入并调度后台回复任务。也负责发送卡片、整理会话记忆和更新任务栏及托盘提示。

use mochi_core::foundation::work_pool;
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::{Datelike, Local, Timelike};
use mochi_core::ai::providers;
use mochi_core::peers::sensors::{self, AgendaContextBrief, KnowledgeSnippet};
use mochi_core::peers::{
    self, psyche, AutonomousStudyState, ConversationKind, EpisodicMemory, GroupTurnPlan,
    MomentPost, OpenLoopHook, PeerAgent, PeerConversation, PeerMessage, PeerMessageType, PeerStore,
    PlannedBubble, ProactiveDecision, SharedLexiconEntry, SimulationReport, StickerItem,
    WorkspaceFileCardMeta,
};

use super::*;
use crate::ui::peers::{
    chat_paint, MainHit, MainLayout, PersonaConfigForm, RightDrawer, SidebarHit, SidebarLayout,
    SidebarTab, ViewContext,
};

#[allow(clippy::enum_variant_names)]
pub(super) enum WorkerEvent {
    ReplyReady {
        conversation_id: String,
        generation: u64,
        bubbles: Vec<PlannedBubble>,
        captured_schedule: Option<(String, String)>,
        kb_snippets: Vec<KnowledgeSnippet>,
        agenda_brief: AgendaContextBrief,
    },
    ProactiveReady {
        conversation_id: Option<String>,
        bubbles: Vec<PlannedBubble>,
    },
    RadarScanReady {
        conversation_id: Option<String>,
        bubbles: Vec<PlannedBubble>,
    },
    SedimentReady {
        distilled_memories: usize,
        created_open_loops: usize,
    },
    StudySyncReady {
        conversation_id: String,
        study_state: Option<AutonomousStudyState>,
        bubbles: Vec<PlannedBubble>,
    },
    StickerSearchReady {
        result: std::result::Result<usize, String>,
    },
    ChatLogPersonaReady {
        result: std::result::Result<String, String>,
    },
}

pub(super) struct ScheduledDelivery {
    pub conversation_id: String,
    pub bubble: PlannedBubble,
    pub typing_start: Instant,
    pub deliver_at: Instant,
    pub recall_previous_msg_id: Option<String>,
}

pub(super) struct State {
    pub store_workspace: Option<Option<PathBuf>>,
    pub store: Option<Arc<PeerStore>>,
    pub tab: SidebarTab,
    pub drawer: RightDrawer,
    pub search: TextField,
    pub composer: TextField,
    pub sticker_search: TextField,
    pub sticker_searching: bool,
    pub config_form: Option<PersonaConfigForm>,
    pub agents: Vec<PeerAgent>,
    pub agent_map: HashMap<String, PeerAgent>,
    pub active_blueprint_id: Option<String>,
    pub conversations: Vec<PeerConversation>,
    pub active_conv_id: Option<String>,
    pub messages: Vec<PeerMessage>,
    pub stickers: Vec<StickerItem>,
    pub sticker_map: HashMap<String, StickerItem>,
    pub workspace_docs: Vec<WorkspaceFileCardMeta>,
    pub moments: Vec<MomentPost>,
    pub sim_agent_id: Option<String>,
    pub sim_seed: u64,
    pub sim_report: Option<SimulationReport>,
    pub agenda_brief: AgendaContextBrief,
    pub kb_snippets: Vec<KnowledgeSnippet>,
    pub open_loops: Vec<OpenLoopHook>,
    pub lexicon: Vec<SharedLexiconEntry>,
    pub memories: Vec<EpisodicMemory>,
    pub sticker_picker_open: bool,
    pub doc_picker_open: bool,
    pub quote_msg_id: Option<String>,
    pub hovered_hit: Option<MainHit>,
    pub hovered_sidebar_hit: Option<SidebarHit>,
    pub sidebar_scroll: f32,
    pub roles_scroll: f32,
    pub messages_scroll: f32,
    pub moments_scroll: f32,
    pub drawer_scroll: f32,
    pub dragging_slider: Option<(bool, usize)>,
    pub sidebar_layout: SidebarLayout,
    pub main_layout: MainLayout,
    pub total_unread: usize,

    pub burst_conv_id: Option<String>,
    pub burst_lines: Vec<String>,
    pub burst_last_msg_id: Option<String>,
    pub burst_started_at: Option<Instant>,
    pub debounce_due_at: Option<Instant>,
    pub last_composer_edit_at: Option<Instant>,
    pub turn_generation: u64,
    pub active_cancel: Option<Arc<AtomicBool>>,

    pub delivery_queue: VecDeque<ScheduledDelivery>,
    pub tx: Sender<WorkerEvent>,
    pub rx: Receiver<WorkerEvent>,
    pub last_hawkes_tick: Instant,
    pub entertainment_started_at: Option<Instant>,
    pub tray_blinking: bool,
    pub tray_blink_phase: bool,
    pub last_blink_flip: Instant,
    pub timer_armed: bool,
    pub study_sync_in_flight: bool,
    pub radar_scan_in_flight: bool,
}

impl Default for State {
    fn default() -> Self {
        let (tx, rx) = channel();
        let mut composer = TextField::localized("ui.peers.composer.placeholder").multiline();
        composer.style = TextStyle::Body;
        let sticker_search = TextField::new(mochi_i18n::pick(
            "输入梗词回车联网搜表情包（如：吗喽、猫猫叹气）…",
            "Search memes online (Enter)…",
        ));
        Self {
            store_workspace: None,
            store: None,
            tab: SidebarTab::Chats,
            drawer: RightDrawer::None,
            search: TextField::localized("ui.peers.search.placeholder"),
            composer,
            sticker_search,
            sticker_searching: false,
            config_form: None,
            agents: Vec::new(),
            agent_map: HashMap::new(),
            active_blueprint_id: None,
            conversations: Vec::new(),
            active_conv_id: None,
            messages: Vec::new(),
            stickers: Vec::new(),
            sticker_map: HashMap::new(),
            workspace_docs: Vec::new(),
            moments: Vec::new(),
            sim_agent_id: None,
            sim_seed: 20261122,
            sim_report: None,
            agenda_brief: AgendaContextBrief::default(),
            kb_snippets: Vec::new(),
            open_loops: Vec::new(),
            lexicon: Vec::new(),
            memories: Vec::new(),
            sticker_picker_open: false,
            doc_picker_open: false,
            quote_msg_id: None,
            hovered_hit: None,
            hovered_sidebar_hit: None,
            sidebar_scroll: 0.0,
            roles_scroll: 0.0,
            messages_scroll: 100_000.0,
            moments_scroll: 0.0,
            drawer_scroll: 0.0,
            dragging_slider: None,
            sidebar_layout: SidebarLayout::default(),
            main_layout: MainLayout::default(),
            total_unread: 0,
            burst_conv_id: None,
            burst_lines: Vec::new(),
            burst_last_msg_id: None,
            burst_started_at: None,
            debounce_due_at: None,
            last_composer_edit_at: None,
            turn_generation: 0,
            active_cancel: None,
            delivery_queue: VecDeque::new(),
            tx,
            rx,
            last_hawkes_tick: Instant::now(),
            entertainment_started_at: None,
            tray_blinking: false,
            tray_blink_phase: false,
            last_blink_flip: Instant::now(),
            timer_armed: false,
            study_sync_in_flight: false,
            radar_scan_in_flight: false,
        }
    }
}

impl App {
    pub(super) fn ensure_peers_loaded(&mut self) {
        if !self.has_peers() {
            return;
        }
        let current_ws = self.shell.workspace().map(|ws| ws.root.clone());
        if self.peers.store.is_some() && self.peers.store_workspace.as_ref() == Some(&current_ws) {
            return;
        }
        self.peers.store_workspace = Some(current_ws.clone());
        if let Ok(store) = PeerStore::open_for_workspace(current_ws.as_deref()) {
            self.peers.store = Some(Arc::new(store));
            self.reload_peers_snapshot(true);
            // 当尚未实例化任何对话时，首次进入默认展示「角色」定制页
            if self.peers.conversations.is_empty() {
                self.peers.tab = SidebarTab::Contacts;
            } else {
                let hwnd = HWND(self.hwnd_raw as *mut _);
                let _ = self.check_real_calendar_study_advance(hwnd);
                let _ = self.check_periodic_web_radar(hwnd, false);
            }
        }
    }

    pub(super) fn reload_peers_snapshot(&mut self, reset_selection: bool) {
        let Some(store) = self.peers.store.clone() else {
            return;
        };
        if let Ok(agents) = store.list_agents() {
            self.peers.agent_map = agents.iter().map(|a| (a.id.clone(), a.clone())).collect();
            if self
                .peers
                .active_blueprint_id
                .as_ref()
                .is_none_or(|id| !self.peers.agent_map.contains_key(id))
            {
                self.peers.active_blueprint_id = agents.first().map(|a| a.id.clone());
            }
            self.peers.agents = agents;
        }
        if let Ok(convs) = store.list_conversations() {
            if reset_selection
                || self
                    .peers
                    .active_conv_id
                    .as_ref()
                    .is_none_or(|id| !convs.iter().any(|c| &c.id == id))
            {
                self.peers.active_conv_id = convs.first().map(|c| c.id.clone());
            }
            self.peers.conversations = convs;
        }
        if let Ok(stickers) = store.list_stickers() {
            self.peers.sticker_map = stickers.iter().map(|s| (s.id.clone(), s.clone())).collect();
            self.peers.stickers = stickers;
        }
        if let Ok(moments) = store.list_moments(40) {
            self.peers.moments = moments;
        }
        self.peers.total_unread = store.total_unread_count().unwrap_or(0);
        self.reload_active_peer_conversation();
        self.ensure_peer_simulation();
    }

    pub(super) fn reload_active_peer_conversation(&mut self) {
        let Some(store) = self.peers.store.clone() else {
            return;
        };
        let ws_root = self.shell.workspace().map(|w| w.root.clone());
        self.peers.agenda_brief = if self.has_agenda() {
            sensors::collect_agenda_brief(ws_root.as_deref())
        } else {
            AgendaContextBrief::default()
        };

        let Some(conv_id) = self.peers.active_conv_id.clone() else {
            self.peers.messages.clear();
            self.peers.memories.clear();
            self.peers.open_loops.clear();
            self.peers.lexicon.clear();
            return;
        };
        if let Ok(msgs) = store.list_messages(&conv_id, 140) {
            self.peers.messages = msgs;
        }

        if let Some(conv) = self.peers.conversations.iter().find(|c| c.id == conv_id) {
            let primary_id = if !conv.blueprint_agent_id.is_empty() {
                Some(conv.blueprint_agent_id.clone())
            } else {
                conv.member_agent_ids.first().cloned()
            };
            if let Some(aid) = primary_id {
                self.peers.open_loops = store.list_open_loops(&aid).unwrap_or_default();
                self.peers.lexicon = store.list_lexicon(&aid).unwrap_or_default();
                self.peers.memories = store
                    .recall_memories_for_conversation(&aid, &conv_id, 10)
                    .unwrap_or_default();
            }
        }
    }

    pub(super) fn refresh_workspace_doc_picker_items(&mut self) {
        let ws_root = self.shell.workspace().map(|w| w.root.clone());
        let ws_index = self.shell.workspace().map(|w| Arc::clone(&w.index));
        self.peers.workspace_docs =
            peers::list_workspace_doc_cards(ws_root.as_deref(), ws_index.as_ref(), "", 8);
    }

    pub(super) fn ensure_peer_simulation(&mut self) {
        let target_id = self
            .peers
            .sim_agent_id
            .clone()
            .filter(|id| self.peers.agent_map.contains_key(id))
            .or_else(|| self.peers.agents.first().map(|a| a.id.clone()));
        let Some(id) = target_id else {
            self.peers.sim_agent_id = None;
            self.peers.sim_report = None;
            return;
        };
        if self
            .peers
            .sim_report
            .as_ref()
            .is_none_or(|r| r.agent_id != id)
        {
            if let Some(agent) = self.peers.agent_map.get(&id) {
                self.peers.sim_agent_id = Some(id);
                self.peers.sim_report = Some(peers::simulate_week_168h(agent, self.peers.sim_seed));
            }
        }
    }

    pub(super) fn peers_unread_badge(&mut self) -> usize {
        if !self.has_peers() {
            return 0;
        }
        self.ensure_peers_loaded();
        self.peers.total_unread
    }

    pub fn on_peers_window_activated(&mut self, hwnd: HWND) {
        platform::flash_window_taskbar(hwnd, false);
        if self.peers.tray_blinking {
            self.peers.tray_blinking = false;
            self.peers.tray_blink_phase = false;
            self.desktop_set_tray_blink(hwnd, false);
        }
        if self.state.view == WorkspaceView::Peers {
            self.acknowledge_active_peer_chat();
        }
    }

    pub(super) fn acknowledge_active_peer_chat(&mut self) {
        let Some(store) = self.peers.store.clone() else {
            return;
        };
        if let Some(conv_id) = self.peers.active_conv_id.clone() {
            let _ = store.mark_conversation_read(&conv_id);
            if let Ok(convs) = store.list_conversations() {
                self.peers.conversations = convs;
            }
            self.peers.total_unread = store.total_unread_count().unwrap_or(0);
        }
    }

    pub(super) fn peers_timer_delay(&mut self) -> Option<u32> {
        if !self.has_peers() || crate::window_launch::current().secondary || self.peers.timer_armed
        {
            return None;
        }
        self.ensure_peers_loaded();
        let fast = self.peers.debounce_due_at.is_some()
            || !self.peers.delivery_queue.is_empty()
            || self.peers.tray_blinking;
        self.peers.timer_armed = true;
        Some(if fast { 220 } else { 15_000 })
    }

    pub(super) fn peers_on_timer(&mut self, hwnd: HWND) -> bool {
        self.peers.timer_armed = false;
        if !self.has_peers() {
            return false;
        }
        let mut dirty = self.take_peer_worker_events(hwnd);
        let now = Instant::now();

        if self.peers.tray_blinking
            && now.duration_since(self.peers.last_blink_flip) >= Duration::from_millis(280)
        {
            self.peers.last_blink_flip = now;
            self.peers.tray_blink_phase = !self.peers.tray_blink_phase;
            self.desktop_set_tray_blink(hwnd, self.peers.tray_blink_phase);
        }

        if let Some(due) = self.peers.debounce_due_at {
            let started = self.peers.burst_started_at.unwrap_or(now);
            let still_typing = !self.peers.composer.text().trim().is_empty()
                && self
                    .peers
                    .last_composer_edit_at
                    .is_some_and(|t| now.duration_since(t) < Duration::from_millis(2000));
            if now >= due {
                if still_typing && now.duration_since(started) < Duration::from_millis(6000) {
                    self.peers.debounce_due_at = Some(now + Duration::from_millis(900));
                } else {
                    self.flush_debounced_user_burst(hwnd);
                    dirty = true;
                }
            }
        }

        while let Some(front) = self.peers.delivery_queue.front() {
            if now < front.deliver_at {
                if now >= front.typing_start && self.state.view == WorkspaceView::Peers {
                    dirty = true;
                }
                break;
            }
            let item = self.peers.delivery_queue.pop_front().unwrap();
            self.deliver_scheduled_bubble(hwnd, item);
            dirty = true;
        }

        if now.duration_since(self.peers.last_hawkes_tick) >= Duration::from_secs(60) {
            self.peers.last_hawkes_tick = now;
            if self.run_hawkes_proactive_tick(hwnd) {
                dirty = true;
            }
        }

        if dirty {
            self.invalidate_main();
        }
        dirty
    }

    pub fn take_peer_worker_events(&mut self, hwnd: HWND) -> bool {
        let mut changed = false;
        while let Ok(ev) = self.peers.rx.try_recv() {
            match ev {
                WorkerEvent::ReplyReady {
                    conversation_id,
                    generation,
                    bubbles,
                    captured_schedule,
                    kb_snippets,
                    agenda_brief,
                } => {
                    if generation != self.peers.turn_generation {
                        continue;
                    }
                    self.peers.agenda_brief = agenda_brief;
                    if !kb_snippets.is_empty() {
                        self.peers.kb_snippets = kb_snippets;
                    }
                    if let Some((agent_name, title)) = captured_schedule {
                        self.agenda_refresh_if_stale();
                        self.show_global_notice_in(
                            crate::ui::notifications::Category::Schedule,
                            mochi_i18n::message(
                                "ui.peers.notice.schedule_captured",
                                &[("name", agent_name), ("title", title)],
                            ),
                        );
                    }
                    if bubbles.iter().any(|b| {
                        matches!(
                            b.msg_type,
                            PeerMessageType::WorkspaceFileCard | PeerMessageType::Sticker
                        )
                    }) {
                        self.shell.refresh_tree();
                        self.sync_state();
                    }
                    self.reload_peers_snapshot(false);
                    self.enqueue_planned_bubbles(&conversation_id, bubbles);
                    changed = true;
                }
                WorkerEvent::ProactiveReady {
                    conversation_id,
                    bubbles,
                } => {
                    self.reload_peers_snapshot(false);
                    if let Some(conv_id) = conversation_id {
                        self.enqueue_planned_bubbles(&conv_id, bubbles);
                    }
                    changed = true;
                }
                WorkerEvent::RadarScanReady {
                    conversation_id,
                    bubbles,
                } => {
                    self.peers.radar_scan_in_flight = false;
                    self.reload_peers_snapshot(false);
                    if let Some(conv_id) = conversation_id {
                        if !bubbles.is_empty() {
                            self.enqueue_planned_bubbles(&conv_id, bubbles);
                        }
                    }
                    changed = true;
                }
                WorkerEvent::SedimentReady {
                    distilled_memories,
                    created_open_loops,
                } => {
                    self.reload_active_peer_conversation();
                    self.peers.drawer = RightDrawer::SideDesk;
                    self.show_global_notice_in(
                        crate::ui::notifications::Category::Assistant,
                        mochi_i18n::message(
                            "ui.peers.notice.memory_sedimented",
                            &[
                                ("memories", distilled_memories.to_string()),
                                ("loops", created_open_loops.to_string()),
                            ],
                        ),
                    );
                    changed = true;
                }
                WorkerEvent::StudySyncReady {
                    conversation_id,
                    study_state,
                    bubbles,
                } => {
                    self.peers.study_sync_in_flight = false;
                    if let Some(st) = study_state {
                        if let Some(store) = self.peers.store.as_ref() {
                            let _ = store.save_conversation_study_state(&conversation_id, st);
                        }
                        self.shell.refresh_tree();
                        self.sync_state();
                        self.reload_peers_snapshot(false);
                        if !bubbles.is_empty() {
                            self.enqueue_planned_bubbles(&conversation_id, bubbles);
                        }
                        changed = true;
                    }
                }
                WorkerEvent::StickerSearchReady { result } => {
                    self.peers.sticker_searching = false;
                    self.reload_peers_snapshot(false);
                    if let Err(err) = result {
                        self.show_global_notice_in(
                            crate::ui::notifications::Category::Assistant,
                            err,
                        );
                    }
                    changed = true;
                }
                WorkerEvent::ChatLogPersonaReady { result } => {
                    match result {
                        Ok(new_agent_id) => {
                            self.reload_peers_snapshot(false);
                            self.peers.tab = SidebarTab::Contacts;
                            self.peers.active_blueprint_id = Some(new_agent_id);
                            self.show_global_notice_in(
                                crate::ui::notifications::Category::Assistant,
                                "已从聊天记录创建角色模板".to_owned(),
                            );
                        }
                        Err(err) => {
                            self.show_global_notice_in(
                                crate::ui::notifications::Category::Assistant,
                                err,
                            );
                        }
                    }
                    changed = true;
                }
            }
        }
        if changed && !hwnd.is_invalid() {
            self.peers.timer_armed = false;
        }
        changed
    }

    fn enqueue_planned_bubbles(&mut self, conversation_id: &str, bubbles: Vec<PlannedBubble>) {
        let mut cursor = self
            .peers
            .delivery_queue
            .back()
            .map(|b| b.deliver_at)
            .unwrap_or_else(Instant::now);

        for b in bubbles {
            let read_wait = Duration::from_millis(b.read_delay_ms);
            let typing_dur = Duration::from_millis(b.typing_ms.max(240));

            if let Some(typo_text) = b.transient_typo_before_fix.clone() {
                let typo_msg_id = format!("msg-typo-{}", Self::now_ms());
                let mut typo_bubble = b.clone();
                typo_bubble.content = typo_text;
                typo_bubble.transient_typo_before_fix = None;

                let t_start = cursor + read_wait;
                let t_deliver = t_start + typing_dur;
                self.peers.delivery_queue.push_back(ScheduledDelivery {
                    conversation_id: conversation_id.to_owned(),
                    bubble: typo_bubble,
                    typing_start: t_start,
                    deliver_at: t_deliver,
                    recall_previous_msg_id: Some(format!("ASSIGN:{}", typo_msg_id)),
                });

                let fix_start = t_deliver + Duration::from_millis(750);
                let fix_deliver = fix_start + Duration::from_millis(900);
                let mut clean_b = b;
                clean_b.transient_typo_before_fix = None;
                self.peers.delivery_queue.push_back(ScheduledDelivery {
                    conversation_id: conversation_id.to_owned(),
                    bubble: clean_b,
                    typing_start: fix_start,
                    deliver_at: fix_deliver,
                    recall_previous_msg_id: Some(typo_msg_id),
                });
                cursor = fix_deliver + Duration::from_millis(240);
            } else {
                let t_start = cursor + read_wait;
                let t_deliver = t_start + typing_dur;
                self.peers.delivery_queue.push_back(ScheduledDelivery {
                    conversation_id: conversation_id.to_owned(),
                    bubble: b,
                    typing_start: t_start,
                    deliver_at: t_deliver,
                    recall_previous_msg_id: None,
                });
                cursor = t_deliver + Duration::from_millis(240);
            }
        }
    }

    fn deliver_scheduled_bubble(&mut self, hwnd: HWND, item: ScheduledDelivery) {
        let Some(store) = self.peers.store.clone() else {
            return;
        };
        let now_ms = Self::now_ms();
        let mut msg_id = format!(
            "msg-{}-{}-{}",
            item.bubble.sender_id,
            now_ms,
            self.peers.messages.len()
        );
        if let Some(tag) = &item.recall_previous_msg_id {
            if let Some(assigned) = tag.strip_prefix("ASSIGN:") {
                msg_id = assigned.to_owned();
            } else {
                let _ = store.recall_message(&item.conversation_id, tag);
            }
        }

        let window_focused = !hwnd.is_invalid()
            // SAFETY: 只读查询系统当前前台窗口句柄。
            && unsafe { windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow() } == hwnd;
        let viewing_this_chat = window_focused
            && self.state.view == WorkspaceView::Peers
            && self.peers.tab == SidebarTab::Chats
            && self.peers.active_conv_id.as_deref() == Some(item.conversation_id.as_str());

        let is_silent_notice = item.bubble.msg_type == PeerMessageType::MemoryNotice;

        let msg = PeerMessage {
            id: msg_id,
            conversation_id: item.conversation_id.clone(),
            sender_id: item.bubble.sender_id.clone(),
            msg_type: item.bubble.msg_type,
            content: item.bubble.content.clone(),
            sticker_id: item.bubble.sticker_id.clone(),
            reply_to_msg_id: item.bubble.reply_to_msg_id.clone(),
            link_card: item.bubble.link_card.clone(),
            file_card: item.bubble.file_card.clone(),
            schedule_card: item.bubble.schedule_card.clone(),
            subconscious_trace: item.bubble.subconscious_trace.clone(),
            is_recalled: false,
            created_at: now_ms,
        };
        let _ = store.append_message(&msg, !viewing_this_chat && !is_silent_notice);
        self.reload_peers_snapshot(false);
        if self.peers.active_conv_id.as_deref() == Some(item.conversation_id.as_str()) {
            self.peers.messages_scroll = 100_000.0;
        }

        let conv_muted = self
            .peers
            .conversations
            .iter()
            .find(|c| c.id == item.conversation_id)
            .is_some_and(|c| c.is_muted);

        if !viewing_this_chat && !conv_muted && !is_silent_notice {
            let sender_name = self
                .peers
                .agent_map
                .get(&item.bubble.sender_id)
                .map(|a| a.name.clone())
                .unwrap_or_else(|| "伙伴".into());

            if !window_focused && !hwnd.is_invalid() {
                platform::flash_window_taskbar(hwnd, true);
                self.peers.tray_blinking = true;
                self.publish_peer_message_reminder(&sender_name, &item.bubble.content);
            }
        }
    }

    pub(super) fn flush_debounced_user_burst(&mut self, hwnd: HWND) {
        self.peers.debounce_due_at = None;
        self.peers.burst_started_at = None;
        let Some(conv_id) = self.peers.burst_conv_id.take() else {
            return;
        };
        let merged = std::mem::take(&mut self.peers.burst_lines).join("\n");
        let last_msg_id = self.peers.burst_last_msg_id.take();
        if merged.trim().is_empty() {
            return;
        }

        let Some(store) = self.peers.store.clone() else {
            return;
        };
        let Some(conv) = self
            .peers
            .conversations
            .iter()
            .find(|c| c.id == conv_id)
            .cloned()
        else {
            return;
        };

        if let Some(prev_cancel) = self.peers.active_cancel.take() {
            prev_cancel.store(true, Ordering::Relaxed);
        }
        self.peers.turn_generation = self.peers.turn_generation.wrapping_add(1);
        let generation = self.peers.turn_generation;
        let cancel = Arc::new(AtomicBool::new(false));
        self.peers.active_cancel = Some(Arc::clone(&cancel));

        let settings = Arc::clone(&self.settings);
        let ws_root = self.shell.workspace().map(|w| w.root.clone());
        let ws_index = self.shell.workspace().map(|w| Arc::clone(&w.index));
        let tx = self.peers.tx.clone();
        let hwnd_raw = hwnd.0 as isize;

        let mut members: Vec<PeerAgent> = Vec::new();
        if !conv.blueprint_agent_id.is_empty() {
            if let Some(bp) = self.peers.agent_map.get(&conv.blueprint_agent_id).cloned() {
                members.push(bp);
            }
        }
        if members.is_empty() {
            members = conv
                .member_agent_ids
                .iter()
                .filter_map(|id| self.peers.agent_map.get(id).cloned())
                .collect();
        }
        let last_agent_speaker = self
            .peers
            .messages
            .iter()
            .rev()
            .find(|m| m.sender_id != "user" && m.sender_id != "system")
            .map(|m| m.sender_id.clone());

        work_pool::interactive().spawn(move || {
            if conv.kind == ConversationKind::Direct {
                if let Some(agent) = members.into_iter().next() {
                    let agent_name = agent.name.clone();
                    if let Ok(outcome) = peers::execute_agent_reply(
                        &store,
                        &settings,
                        ws_root.as_deref(),
                        ws_index.as_ref(),
                        &conv,
                        agent,
                        &merged,
                        last_msg_id.as_deref(),
                        None,
                        cancel,
                    ) {
                        let _ = tx.send(WorkerEvent::ReplyReady {
                            conversation_id: conv.id,
                            generation,
                            bubbles: outcome.bubbles,
                            captured_schedule: outcome
                                .captured_schedule_title
                                .map(|t| (agent_name, t)),
                            kb_snippets: outcome.related_kb_snippets,
                            agenda_brief: outcome.agenda_brief,
                        });
                    }
                }
            } else {
                let roll = ((mochi_core::jstime::now_millis() % 100) as f32) / 100.0;
                if let Some(plan) = psyche::arbitrate_group_turn(
                    &members,
                    &merged,
                    last_agent_speaker.as_deref(),
                    roll,
                ) {
                    let (primary_id, followup_id, sticker_echo_id) = match plan {
                        GroupTurnPlan::SingleSpeaker { primary_agent_id } => {
                            (primary_agent_id, None, None)
                        }
                        GroupTurnPlan::BanterRelay {
                            primary_agent_id,
                            followup_agent_id,
                        } => (primary_agent_id, Some(followup_agent_id), None),
                        GroupTurnPlan::SpeakerWithStickerEcho {
                            primary_agent_id,
                            sticker_agent_id,
                        } => (primary_agent_id, None, Some(sticker_agent_id)),
                    };

                    let mut all_bubbles = Vec::new();
                    let mut first_reply_summary = String::new();
                    let mut captured_sched = None;
                    let mut kb_snips = Vec::new();
                    let mut ag_brief = AgendaContextBrief::default();

                    if let Some(primary) = members.iter().find(|a| a.id == primary_id).cloned() {
                        let p_name = primary.name.clone();
                        if let Ok(out1) = peers::execute_agent_reply(
                            &store,
                            &settings,
                            ws_root.as_deref(),
                            ws_index.as_ref(),
                            &conv,
                            primary,
                            &merged,
                            last_msg_id.as_deref(),
                            Some("这是多人熟人小群，只用你自己的口吻接一两句短话，不要替群里别人发言"),
                            Arc::clone(&cancel),
                        ) {
                            first_reply_summary = out1
                                .bubbles
                                .iter()
                                .map(|b| b.content.as_str())
                                .collect::<Vec<_>>()
                                .join("，");
                            captured_sched =
                                out1.captured_schedule_title.map(|t| (p_name.clone(), t));
                            kb_snips = out1.related_kb_snippets;
                            ag_brief = out1.agenda_brief;
                            all_bubbles.extend(out1.bubbles);
                        }
                    }

                    if let Some(fid) = followup_id {
                        if !cancel.load(Ordering::Relaxed) {
                            if let Some(second) = members.iter().find(|a| a.id == fid).cloned() {
                                let group_ctx = format!(
                                    "群友刚才已经接话：「{}」。请你从你的性格立场简短接茬补充或唱反调（最多2个短气泡）",
                                    first_reply_summary
                                );
                                if let Ok(out2) = peers::execute_agent_reply(
                                    &store,
                                    &settings,
                                    ws_root.as_deref(),
                                    ws_index.as_ref(),
                                    &conv,
                                    second,
                                    &merged,
                                    None,
                                    Some(&group_ctx),
                                    Arc::clone(&cancel),
                                ) {
                                    all_bubbles.extend(out2.bubbles.into_iter().take(2));
                                }
                            }
                        }
                    } else if let Some(sid) = sticker_echo_id {
                        if let Ok(Some(stk)) = store
                            .match_sticker_for_intent("赞同围观", mochi_core::jstime::now_millis())
                        {
                            all_bubbles.push(PlannedBubble {
                                sender_id: sid,
                                msg_type: PeerMessageType::Sticker,
                                content: format!("[{}]", stk.title),
                                sticker_id: Some(stk.id),
                                read_delay_ms: 400,
                                typing_ms: 500,
                                ..Default::default()
                            });
                        }
                    }

                    let _ = tx.send(WorkerEvent::ReplyReady {
                        conversation_id: conv.id,
                        generation,
                        bubbles: all_bubbles,
                        captured_schedule: captured_sched,
                        kb_snippets: kb_snips,
                        agenda_brief: ag_brief,
                    });
                }
            }
            if hwnd_raw != 0 {
                // SAFETY: 跨线程向主窗口句柄投递自定义无指针消息唤醒 UI。
                unsafe {
                    let _ = PostMessageW(
                        Some(HWND(hwnd_raw as *mut _)),
                        platform::WM_APP_PEER_READY,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
            }
        }).expect("submit worker task");
    }

    pub(super) fn run_hawkes_proactive_tick(&mut self, hwnd: HWND) -> bool {
        if self.check_real_calendar_study_advance(hwnd) {
            return true;
        }
        if self.check_periodic_web_radar(hwnd, false) {
            return true;
        }
        self.trigger_proactive_cruiser(hwnd, false)
    }

    /// 定时巡检开启了全网热点雷达（如每 10 分钟扫一次的「大肥鱼」）的对话实例：
    /// 按计划或手动触发热点扫描，将入选结果发到会话中，附上来源链接。
    pub(super) fn check_periodic_web_radar(&mut self, hwnd: HWND, manual_force: bool) -> bool {
        if self.peers.radar_scan_in_flight {
            return false;
        }
        let Some(store) = self.peers.store.clone() else {
            return false;
        };
        let now_ms = Self::now_ms();

        let chosen = if manual_force {
            self.peers
                .active_conv_id
                .as_ref()
                .and_then(|cid| self.peers.conversations.iter().find(|c| &c.id == cid))
                .and_then(|conv| {
                    let aid = if !conv.blueprint_agent_id.is_empty() {
                        &conv.blueprint_agent_id
                    } else {
                        conv.member_agent_ids.first()?
                    };
                    let bp = self.peers.agent_map.get(aid)?;
                    conv.effective_agent(bp)
                        .mounts
                        .web_radar_enabled
                        .then(|| (conv.clone(), bp.clone()))
                })
        } else {
            self.peers.conversations.iter().find_map(|conv| {
                let aid = if !conv.blueprint_agent_id.is_empty() {
                    &conv.blueprint_agent_id
                } else {
                    conv.member_agent_ids.first()?
                };
                let bp = self.peers.agent_map.get(aid)?;
                peers::is_radar_scan_due(&store, conv, bp, now_ms)
                    .then(|| (conv.clone(), bp.clone()))
            })
        };

        let Some((conv, bp)) = chosen else {
            return false;
        };

        self.peers.radar_scan_in_flight = true;
        if manual_force {
            self.show_global_notice_in(
                crate::ui::notifications::Category::Assistant,
                format!("{} 正在查找 AI 新动态…", conv.title),
            );
        }

        let settings = Arc::clone(&self.settings);
        let ws_root = self.shell.workspace().map(|w| w.root.clone());
        let tx = self.peers.tx.clone();
        let hwnd_raw = hwnd.0 as isize;
        let cid = conv.id.clone();

        work_pool::background()
            .spawn(move || {
                let bubbles = peers::run_periodic_radar_scan(
                    &store,
                    &settings,
                    ws_root.as_deref(),
                    &conv,
                    &bp,
                    manual_force,
                    now_ms,
                )
                .ok()
                .flatten()
                .unwrap_or_default();

                let _ = tx.send(WorkerEvent::RadarScanReady {
                    conversation_id: Some(cid),
                    bubbles,
                });
                if hwnd_raw != 0 {
                    // SAFETY: 跨线程唤醒主窗口拉取雷达扫描结果。
                    unsafe {
                        let _ = PostMessageW(
                            Some(HWND(hwnd_raw as *mut _)),
                            platform::WM_APP_PEER_READY,
                            WPARAM(0),
                            LPARAM(0),
                        );
                    }
                }
            })
            .expect("submit worker task");
        true
    }

    /// 查找已启用学习进度、配置了伙伴知识库且需要跨日补算进度的会话。
    /// 在后台推进章节，写入新笔记并将文件卡片发送到会话。
    pub(super) fn check_real_calendar_study_advance(&mut self, hwnd: HWND) -> bool {
        if self.peers.study_sync_in_flight {
            return false;
        }
        let Some(store) = self.peers.store.clone() else {
            return false;
        };
        let today = Local::now().format("%Y-%m-%d").to_string();
        let due_conv = self
            .peers
            .conversations
            .iter()
            .find(|c| {
                c.study_state.as_ref().is_some_and(|s| {
                    s.enabled
                        && !s.peer_library_path.trim().is_empty()
                        && !s.last_study_date.is_empty()
                        && s.last_study_date < today
                })
            })
            .cloned();
        let Some(conv) = due_conv else {
            return false;
        };
        let aid = if !conv.blueprint_agent_id.is_empty() {
            conv.blueprint_agent_id.clone()
        } else if let Some(first) = conv.member_agent_ids.first() {
            first.clone()
        } else {
            return false;
        };
        let Some(agent) = self.peers.agent_map.get(&aid).cloned() else {
            return false;
        };

        self.peers.study_sync_in_flight = true;
        let settings = Arc::clone(&self.settings);
        let ws_root = self.shell.workspace().map(|w| w.root.clone());
        let tx = self.peers.tx.clone();
        let hwnd_raw = hwnd.0 as isize;
        let cid = conv.id.clone();

        work_pool::background()
            .spawn(move || {
                let outcome = peers::advance_study_by_calendar_or_manual(
                    &store,
                    &settings,
                    ws_root.as_deref(),
                    &conv,
                    &agent,
                    false,
                )
                .ok()
                .flatten();
                let (st, bubbles) = match outcome {
                    Some((s, b)) => (Some(s), b),
                    None => (None, Vec::new()),
                };
                let _ = tx.send(WorkerEvent::StudySyncReady {
                    conversation_id: cid,
                    study_state: st,
                    bubbles,
                });
                if hwnd_raw != 0 {
                    // SAFETY: 跨线程唤醒主窗口拉取平行库笔记完成事件。
                    unsafe {
                        let _ = PostMessageW(
                            Some(HWND(hwnd_raw as *mut _)),
                            platform::WM_APP_PEER_READY,
                            WPARAM(0),
                            LPARAM(0),
                        );
                    }
                }
            })
            .expect("submit worker task");
        true
    }

    pub(super) fn trigger_proactive_cruiser(&mut self, hwnd: HWND, manual_force: bool) -> bool {
        if manual_force && self.check_periodic_web_radar(hwnd, true) {
            return true;
        }
        let Some(store) = self.peers.store.clone() else {
            return false;
        };
        if self.peers.conversations.is_empty() && !manual_force {
            return false;
        }
        let now_dt = Local::now();
        let hour = now_dt.hour() as usize;
        let is_weekend = matches!(
            now_dt.weekday(),
            chrono::Weekday::Sat | chrono::Weekday::Sun
        );
        let now_ms = Self::now_ms();
        let ws_root = self.shell.workspace().map(|w| w.root.clone());

        let any_desktop_aware = self.peers.agents.iter().any(|a| a.mounts.desktop_awareness);
        let (in_deep_focus, ent_app) = if any_desktop_aware && !hwnd.is_invalid() {
            platform::sample_foreground_activity(hwnd)
        } else {
            (false, None)
        };

        let agenda = if self.has_agenda() {
            sensors::collect_agenda_brief(ws_root.as_deref())
        } else {
            AgendaContextBrief::default()
        };
        let mut slacking_reason: Option<String> = None;
        if let (Some(ent), Some(slot)) = (ent_app, &agenda.active_slot) {
            let started = *self
                .peers
                .entertainment_started_at
                .get_or_insert_with(Instant::now);
            if manual_force || started.elapsed() >= Duration::from_secs(15 * 60) {
                self.peers.entertainment_started_at = None;
                slacking_reason = Some(format!(
                    "当前日程安排是「{}」，但发现对方切去逛了「{}」，冷幽默提醒收心",
                    slot, ent
                ));
            }
        } else {
            self.peers.entertainment_started_at = None;
        }

        let mut chosen_job: Option<(PeerAgent, ProactiveDecision, Option<String>)> = None;
        for mut agent in self.peers.agents.clone() {
            if agent.mounts.web_radar_enabled && !manual_force {
                continue;
            }
            let has_instance = self.peers.conversations.iter().any(|c| {
                c.blueprint_agent_id == agent.id || c.member_agent_ids.first() == Some(&agent.id)
            });
            if !has_instance && !manual_force {
                continue;
            }
            let new_badge = psyche::dynamic_status_badge(&agent, hour, is_weekend);
            if agent.status_badge != new_badge {
                agent.status_badge = new_badge;
                let _ = store.save_agent(&agent);
            }

            let mut stim = agent.pending_stimulus;
            if agent.mounts.mount_agenda {
                stim = stim.max(agenda.supervision_stimulus);
            }
            if agent.mounts.desktop_awareness && slacking_reason.is_some() {
                stim = stim.max(0.95);
            }
            if manual_force {
                stim = stim.max(0.86);
            }

            let intensity =
                psyche::hawkes_intensity(&agent, hour, is_weekend, Some(45.0), stim, in_deep_focus);
            let decision = if manual_force {
                if has_instance && self.peers.tab == SidebarTab::Chats {
                    ProactiveDecision::SendDirectMessage
                } else {
                    ProactiveDecision::PostMoment
                }
            } else {
                let unit = ((now_ms as u64 % 97) as f32) / 97.0;
                psyche::decide_proactive_action(&agent, intensity, now_ms, unit)
            };

            if decision != ProactiveDecision::StayQuiet && chosen_job.is_none() {
                let reason = if agent.mounts.desktop_awareness {
                    slacking_reason.clone()
                } else {
                    None
                };
                chosen_job = Some((agent, decision, reason));
            }
        }
        self.reload_peers_snapshot(false);

        if let Some((agent, decision, reason)) = chosen_job {
            let settings = Arc::clone(&self.settings);
            let tx = self.peers.tx.clone();
            let hwnd_raw = hwnd.0 as isize;
            work_pool::background()
                .spawn(move || {
                    if let Ok(res) = peers::execute_proactive_action(
                        &store,
                        &settings,
                        ws_root.as_deref(),
                        agent,
                        decision,
                        reason.as_deref(),
                    ) {
                        let (conv_id, bubbles) = match res {
                            Some((cid, b)) => (Some(cid), b),
                            None => (None, Vec::new()),
                        };
                        let _ = tx.send(WorkerEvent::ProactiveReady {
                            conversation_id: conv_id,
                            bubbles,
                        });
                        if hwnd_raw != 0 {
                            // SAFETY: 向主窗口投递自定义通知消息。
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
            return true;
        }
        false
    }

    pub(super) fn paint_peers_sidebar(&mut self, area: Rect, p: &Palette) {
        self.ensure_peers_loaded();
        let now_ms = Self::now_ms();
        let typing_name = self.current_typing_agent_name();
        let all_providers = providers::list(&self.settings);
        let active_global = providers::selected(&self.settings);
        let user_libs = self.collect_user_non_peer_libraries();
        let quote_msg = self
            .peers
            .quote_msg_id
            .as_ref()
            .and_then(|qid| self.peers.messages.iter().find(|m| &m.id == qid));

        let ctx = ViewContext {
            tab: self.peers.tab,
            drawer: self.peers.drawer,
            agents: &self.peers.agents,
            agent_map: &self.peers.agent_map,
            active_blueprint_id: self.peers.active_blueprint_id.as_deref(),
            conversations: &self.peers.conversations,
            active_conv_id: self.peers.active_conv_id.as_deref(),
            messages: &self.peers.messages,
            stickers: &self.peers.stickers,
            sticker_map: &self.peers.sticker_map,
            workspace_docs: &self.peers.workspace_docs,
            user_libraries: &user_libs,
            moments: &self.peers.moments,
            sim_report: self.peers.sim_report.as_ref(),
            agenda_brief: &self.peers.agenda_brief,
            kb_snippets: &self.peers.kb_snippets,
            open_loops: &self.peers.open_loops,
            lexicon: &self.peers.lexicon,
            memories: &self.peers.memories,
            global_providers: &all_providers,
            active_global_provider: active_global.as_ref(),
            typing_agent_name: typing_name.as_deref(),
            debouncing_listen: self.peers.debounce_due_at.is_some(),
            sticker_picker_open: self.peers.sticker_picker_open,
            sticker_searching: self.peers.sticker_searching,
            doc_picker_open: self.peers.doc_picker_open,
            quote_msg,
            hovered_hit: self.peers.hovered_hit.as_ref(),
            hovered_sidebar_hit: self.peers.hovered_sidebar_hit.as_ref(),
            sidebar_scroll: self.peers.sidebar_scroll,
            roles_scroll: self.peers.roles_scroll,
            messages_scroll: self.peers.messages_scroll,
            moments_scroll: self.peers.moments_scroll,
            drawer_scroll: self.peers.drawer_scroll,
        };
        let search_focused = self.focus == Focus::PeerSearch;
        let lay = crate::ui::peers::paint_sidebar(
            &mut self.list,
            area,
            &mut self.peers.search,
            search_focused,
            &ctx,
            now_ms,
            p,
        );
        self.peers.sidebar_scroll = self.peers.sidebar_scroll.clamp(0.0, lay.max_scroll());
        self.peers.sidebar_layout = lay;
    }

    pub(super) fn paint_peers_main(&mut self, area: Rect, p: &Palette) {
        self.ensure_peers_loaded();
        let now_ms = Self::now_ms();
        let typing_name = self.current_typing_agent_name();
        let all_providers = providers::list(&self.settings);
        let active_global = providers::selected(&self.settings);
        let user_libs = self.collect_user_non_peer_libraries();
        let quote_msg = self
            .peers
            .quote_msg_id
            .as_ref()
            .and_then(|qid| self.peers.messages.iter().find(|m| &m.id == qid));

        let composer_focused = self.focus == Focus::PeerInput;
        let sticker_search_focused = self.focus == Focus::PeerConfigField(99);
        let focused_cfg = match self.focus {
            Focus::PeerConfigField(slot) if slot < 90 => Some(slot),
            _ => None,
        };

        let ctx = ViewContext {
            tab: self.peers.tab,
            drawer: self.peers.drawer,
            agents: &self.peers.agents,
            agent_map: &self.peers.agent_map,
            active_blueprint_id: self.peers.active_blueprint_id.as_deref(),
            conversations: &self.peers.conversations,
            active_conv_id: self.peers.active_conv_id.as_deref(),
            messages: &self.peers.messages,
            stickers: &self.peers.stickers,
            sticker_map: &self.peers.sticker_map,
            workspace_docs: &self.peers.workspace_docs,
            user_libraries: &user_libs,
            moments: &self.peers.moments,
            sim_report: self.peers.sim_report.as_ref(),
            agenda_brief: &self.peers.agenda_brief,
            kb_snippets: &self.peers.kb_snippets,
            open_loops: &self.peers.open_loops,
            lexicon: &self.peers.lexicon,
            memories: &self.peers.memories,
            global_providers: &all_providers,
            active_global_provider: active_global.as_ref(),
            typing_agent_name: typing_name.as_deref(),
            debouncing_listen: self.peers.debounce_due_at.is_some(),
            sticker_picker_open: self.peers.sticker_picker_open,
            sticker_searching: self.peers.sticker_searching,
            doc_picker_open: self.peers.doc_picker_open,
            quote_msg,
            hovered_hit: self.peers.hovered_hit.as_ref(),
            hovered_sidebar_hit: self.peers.hovered_sidebar_hit.as_ref(),
            sidebar_scroll: self.peers.sidebar_scroll,
            roles_scroll: self.peers.roles_scroll,
            messages_scroll: self.peers.messages_scroll,
            moments_scroll: self.peers.moments_scroll,
            drawer_scroll: self.peers.drawer_scroll,
        };

        let start_cmd_len = self.list.len();
        let mut lay = chat_paint::paint_main_view(
            &mut self.list,
            area,
            &mut self.peers.composer,
            composer_focused,
            &mut self.peers.sticker_search,
            sticker_search_focused,
            self.peers.config_form.as_mut(),
            focused_cfg,
            &ctx,
            now_ms,
            p,
        );

        let modal_open = self
            .peers
            .config_form
            .as_ref()
            .is_some_and(|f| f.instantiating_modal);
        if self.peers.drawer != RightDrawer::None || modal_open {
            self.peers.drawer_scroll = self.peers.drawer_scroll.clamp(0.0, lay.max_drawer_scroll());
        }

        let max_scroll = lay.max_messages_scroll();
        if self.peers.tab == SidebarTab::Contacts && !modal_open {
            let clamped = self.peers.roles_scroll.clamp(0.0, max_scroll);
            if (clamped - self.peers.roles_scroll).abs() > 0.5 {
                self.peers.roles_scroll = clamped;
                self.list.truncate(start_cmd_len);
                let ctx2 = ViewContext {
                    roles_scroll: clamped,
                    ..ctx
                };
                lay = chat_paint::paint_main_view(
                    &mut self.list,
                    area,
                    &mut self.peers.composer,
                    composer_focused,
                    &mut self.peers.sticker_search,
                    sticker_search_focused,
                    self.peers.config_form.as_mut(),
                    focused_cfg,
                    &ctx2,
                    now_ms,
                    p,
                );
            }
        } else if self.peers.tab == SidebarTab::Moments {
            let clamped = self.peers.moments_scroll.clamp(0.0, max_scroll);
            if (clamped - self.peers.moments_scroll).abs() > 0.5 {
                self.peers.moments_scroll = clamped;
                self.list.truncate(start_cmd_len);
                let ctx2 = ViewContext {
                    moments_scroll: clamped,
                    ..ctx
                };
                lay = chat_paint::paint_main_view(
                    &mut self.list,
                    area,
                    &mut self.peers.composer,
                    composer_focused,
                    &mut self.peers.sticker_search,
                    sticker_search_focused,
                    self.peers.config_form.as_mut(),
                    focused_cfg,
                    &ctx2,
                    now_ms,
                    p,
                );
            }
        } else if self.peers.tab == SidebarTab::Chats && !self.peers.conversations.is_empty() {
            let clamped = self.peers.messages_scroll.clamp(0.0, max_scroll);
            if (clamped - self.peers.messages_scroll).abs() > 0.5 {
                self.peers.messages_scroll = clamped;
                self.list.truncate(start_cmd_len);
                let ctx2 = ViewContext {
                    messages_scroll: clamped,
                    ..ctx
                };
                lay = chat_paint::paint_main_view(
                    &mut self.list,
                    area,
                    &mut self.peers.composer,
                    composer_focused,
                    &mut self.peers.sticker_search,
                    sticker_search_focused,
                    self.peers.config_form.as_mut(),
                    focused_cfg,
                    &ctx2,
                    now_ms,
                    p,
                );
            }
        }
        self.peers.main_layout = lay;
    }

    fn current_typing_agent_name(&self) -> Option<String> {
        let now = Instant::now();
        let active_id = self.peers.active_conv_id.as_deref()?;
        let front = self.peers.delivery_queue.iter().find(|d| {
            d.conversation_id == active_id && now >= d.typing_start && now < d.deliver_at
        })?;
        self.peers
            .conversations
            .iter()
            .find(|c| c.id == active_id && c.kind == ConversationKind::Direct)
            .map(|c| c.title.clone())
            .or_else(|| {
                self.peers
                    .agent_map
                    .get(&front.bubble.sender_id)
                    .map(|a| a.name.clone())
            })
    }
}

#[cfg(test)]
mod tests;
