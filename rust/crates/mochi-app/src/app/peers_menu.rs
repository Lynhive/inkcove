//! 伙伴（Peers）原生右键菜单、聊天记录导入发言人挑选、表情包实时联网搜图与动态权限开关控制器。

use mochi_core::foundation::work_pool;
use std::path::PathBuf;
use std::sync::Arc;

use mochi_core::peers::{self, PeerMountConfig};

use super::peers::WorkerEvent;
use super::*;
use crate::ui::peers::SidebarTab;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum PeerMenuCmd {
    QuoteMessage(String),
    CopyMessage(String),
    RecallMessage(String),
    TogglePinConv(String),
    ToggleMuteConv(String),
    DeleteConv(String),
    ImportChatLogSpeaker(PathBuf, String),
}

impl App {
    /// 处理伙伴页面的鼠标右键菜单：支持聊天框气泡右键「引用 / 复制 / 撤回」与左侧会话右键「置顶 / 免打扰 / 删除」。
    pub(super) fn on_peers_right_click(&mut self, x: f32, y: f32) -> bool {
        if self.peers.tab == SidebarTab::Chats {
            if let Some(msg_id) = self.peers.main_layout.message_at(x, y).map(str::to_owned) {
                if let Some(msg) = self
                    .peers
                    .messages
                    .iter()
                    .find(|m| m.id == msg_id && !m.is_recalled)
                    .cloned()
                {
                    let mut items = vec![MenuItem::new(
                        mochi_i18n::pick("引用回复", "Quote Reply"),
                        MenuAction::PeerMenu(PeerMenuCmd::QuoteMessage(msg.id.clone())),
                    )
                    .icon(Icon::MESSAGE_SQUARE)];

                    if !msg.content.trim().is_empty() {
                        items.push(
                            MenuItem::new(
                                mochi_i18n::pick("复制内容", "Copy Text"),
                                MenuAction::PeerMenu(PeerMenuCmd::CopyMessage(msg.id.clone())),
                            )
                            .icon(Icon::COPY),
                        );
                    }

                    items.push(
                        MenuItem::new(
                            mochi_i18n::pick("撤回消息", "Recall Message"),
                            MenuAction::PeerMenu(PeerMenuCmd::RecallMessage(msg.id)),
                        )
                        .icon(Icon::UNDO2),
                    );

                    self.overlays.menu = Some(Menu::open_at(items, x, y, self.renderer.viewport()));
                    self.invalidate_main();
                    return true;
                }
            }
        }

        if let Some(conv_id) = self.peers.sidebar_layout.conv_at(x, y).map(str::to_owned) {
            if let Some(conv) = self
                .peers
                .conversations
                .iter()
                .find(|c| c.id == conv_id)
                .cloned()
            {
                let items = vec![
                    MenuItem::new(
                        if conv.is_pinned {
                            mochi_i18n::pick("取消置顶", "Unpin Chat")
                        } else {
                            mochi_i18n::pick("置顶该对话", "Pin Chat")
                        },
                        MenuAction::PeerMenu(PeerMenuCmd::TogglePinConv(conv.id.clone())),
                    )
                    .icon(Icon::PIN),
                    MenuItem::new(
                        if conv.is_muted {
                            mochi_i18n::pick("开启消息提醒", "Unmute")
                        } else {
                            mochi_i18n::pick("消息免打扰", "Mute Notifications")
                        },
                        MenuAction::PeerMenu(PeerMenuCmd::ToggleMuteConv(conv.id.clone())),
                    )
                    .icon(Icon::EYE_OFF),
                    MenuItem::new(
                        mochi_i18n::pick("删除对话", "Delete Conversation"),
                        MenuAction::PeerMenu(PeerMenuCmd::DeleteConv(conv.id)),
                    )
                    .icon(Icon::TRASH2),
                ];
                self.overlays.menu = Some(Menu::open_at(items, x, y, self.renderer.viewport()));
                self.invalidate_main();
                return true;
            }
        }

        false
    }

    pub(super) fn run_peer_menu_cmd(&mut self, cmd: PeerMenuCmd) {
        match cmd {
            PeerMenuCmd::QuoteMessage(msg_id) => {
                self.peers.quote_msg_id = Some(msg_id);
                self.focus = Focus::PeerInput;
            }
            PeerMenuCmd::CopyMessage(msg_id) => {
                if let Some(msg) = self.peers.messages.iter().find(|m| m.id == msg_id) {
                    let _ =
                        platform::copy_payload(HWND(self.hwnd_raw as *mut _), &msg.content, None);
                }
            }
            PeerMenuCmd::RecallMessage(msg_id) => {
                self.recall_peer_message_and_cancel_pending(&msg_id);
            }
            PeerMenuCmd::TogglePinConv(cid) => {
                if let Some(store) = self.peers.store.clone() {
                    if let Some(mut c) = self
                        .peers
                        .conversations
                        .iter()
                        .find(|c| c.id == cid)
                        .cloned()
                    {
                        c.is_pinned = !c.is_pinned;
                        let _ = store.save_conversation(&c);
                        self.reload_peers_snapshot(false);
                    }
                }
            }
            PeerMenuCmd::ToggleMuteConv(cid) => {
                if let Some(store) = self.peers.store.clone() {
                    if let Some(mut c) = self
                        .peers
                        .conversations
                        .iter()
                        .find(|c| c.id == cid)
                        .cloned()
                    {
                        c.is_muted = !c.is_muted;
                        let _ = store.save_conversation(&c);
                        self.reload_peers_snapshot(false);
                    }
                }
            }
            PeerMenuCmd::DeleteConv(cid) => {
                if let Some(store) = self.peers.store.clone() {
                    let _ = store.delete_conversation(&cid);
                    if self.peers.active_conv_id.as_deref() == Some(cid.as_str()) {
                        self.peers.active_conv_id = None;
                    }
                    self.reload_peers_snapshot(true);
                }
            }
            PeerMenuCmd::ImportChatLogSpeaker(path, speaker) => {
                self.spawn_chatlog_persona_extract_job(
                    HWND(self.hwnd_raw as *mut _),
                    path,
                    speaker,
                );
            }
        }
        self.sync_input_scopes();
        self.invalidate_main();
    }

    /// 导入 JSON、CSV 或 TXT 聊天记录。识别出多位发言人时，先选择目标发言人，再在后台生成角色模板。
    pub(super) fn start_import_chatlog_flow(&mut self, hwnd: HWND, x: f32, y: f32) {
        let Some(path) = platform::pick_file(hwnd) else {
            return;
        };
        match peers::discover_chatlog_speakers(&path) {
            Ok(speakers) => {
                if speakers.len() == 1 {
                    self.spawn_chatlog_persona_extract_job(hwnd, path, speakers[0].name.clone());
                } else {
                    let items: Vec<MenuItem<MenuAction>> = speakers
                        .into_iter()
                        .take(10)
                        .map(|sp| {
                            let tag = if sp.is_likely_self {
                                " [本人发言]"
                            } else {
                                ""
                            };
                            let label = format!(
                                "提取「{}」{}（{} 条 · 例：{}）",
                                sp.name, tag, sp.message_count, sp.sample_line
                            );
                            MenuItem::new(
                                label,
                                MenuAction::PeerMenu(PeerMenuCmd::ImportChatLogSpeaker(
                                    path.clone(),
                                    sp.name,
                                )),
                            )
                            .icon(Icon("User"))
                        })
                        .collect();
                    self.overlays.menu = Some(Menu::open_at(items, x, y, self.renderer.viewport()));
                }
            }
            Err(err) => {
                self.show_global_notice_in(
                    crate::ui::notifications::Category::Assistant,
                    err.to_string(),
                );
            }
        }
    }

    fn spawn_chatlog_persona_extract_job(&mut self, hwnd: HWND, path: PathBuf, speaker: String) {
        let Some(store) = self.peers.store.clone() else {
            return;
        };
        self.show_global_notice_in(
            crate::ui::notifications::Category::Assistant,
            format!("正在从聊天记录创建「{}」的角色模板…", speaker),
        );
        let settings = Arc::clone(&self.settings);
        let tx = self.peers.tx.clone();
        let hwnd_raw = hwnd.0 as isize;
        let now_ms = Self::now_ms();

        work_pool::interactive()
            .spawn(move || {
                let res = peers::build_persona_from_chatlog(&path, Some(&speaker), Some(&settings))
                    .and_then(|cap| store.import_persona_capsule(cap, now_ms))
                    .map(|ag| ag.id)
                    .map_err(|e| e.to_string());
                let _ = tx.send(WorkerEvent::ChatLogPersonaReady { result: res });
                if hwnd_raw != 0 {
                    // SAFETY: 唤醒主窗口刷新角色模板列表并打开新提取的角色模板。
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
    }

    /// 更新当前会话的联网搜索、日程和知识库权限。
    pub(super) fn toggle_live_conv_permission(&mut self, kind: u8, lib_path: Option<String>) {
        let Some(store) = self.peers.store.clone() else {
            return;
        };
        let Some(cid) = self.peers.active_conv_id.clone() else {
            return;
        };
        let Some(conv) = self.peers.conversations.iter().find(|c| c.id == cid) else {
            return;
        };
        let mut mounts: PeerMountConfig = conv
            .instance_mounts
            .clone()
            .or_else(|| {
                self.peers
                    .agent_map
                    .get(&conv.blueprint_agent_id)
                    .map(|a| a.mounts.clone())
            })
            .unwrap_or_default();

        match kind {
            0 => mounts.enable_web_search = !mounts.enable_web_search,
            1 => mounts.mount_agenda = !mounts.mount_agenda,
            2 => {
                mounts.mount_workspace_kb = !mounts.mount_workspace_kb;
                if mounts.mount_workspace_kb && mounts.kb_paths.is_empty() {
                    if let Some((_, first_path)) = self.collect_user_non_peer_libraries().first() {
                        mounts.kb_paths.push(first_path.clone());
                    }
                }
            }
            3 => {
                if let Some(p) = lib_path {
                    if let Some(pos) = mounts.kb_paths.iter().position(|x| x == &p) {
                        mounts.kb_paths.remove(pos);
                    } else {
                        mounts.kb_paths.push(p);
                    }
                }
            }
            _ => {}
        }

        let _ = store.save_conversation_mounts(&cid, mounts);
        self.reload_peers_snapshot(false);
    }

    /// 表情选择器中按关键词实时联网搜图缓存。
    pub(super) fn trigger_live_sticker_web_search(&mut self, hwnd: HWND) {
        if self.peers.sticker_searching {
            return;
        }
        let query = self.peers.sticker_search.text().trim().to_owned();
        if query.is_empty() {
            return;
        }
        let Some(store) = self.peers.store.clone() else {
            return;
        };
        self.peers.sticker_searching = true;
        let tx = self.peers.tx.clone();
        let hwnd_raw = hwnd.0 as isize;
        let now_ms = Self::now_ms();

        work_pool::interactive()
            .spawn(move || {
                let res = peers::search_and_cache_web_stickers(&store, &query, 6, now_ms)
                    .map(|v| v.len())
                    .map_err(|e| e.to_string());
                let _ = tx.send(WorkerEvent::StickerSearchReady { result: res });
                if hwnd_raw != 0 {
                    // SAFETY: 唤醒主窗口刷新已下载的真实表情包缩略图网格。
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
    }

    /// 收集当前工作区中属于用户自己的知识库（自动排除伙伴平行自习库），供权限面板逐库勾选授权。
    pub(super) fn collect_user_non_peer_libraries(&self) -> Vec<(String, String)> {
        let Some(ws) = self.shell.workspace() else {
            return Vec::new();
        };
        let peer_paths: Vec<String> = self
            .peers
            .conversations
            .iter()
            .filter_map(|c| c.study_state.as_ref())
            .map(|s| mochi_core::paths::to_forward_slashes(&s.peer_library_path).to_lowercase())
            .filter(|s| !s.is_empty())
            .collect();

        ws.libraries
            .iter()
            .filter(|lib| {
                let norm = mochi_core::paths::to_forward_slashes(&lib.path).to_lowercase();
                !peer_paths.iter().any(|pp| pp == &norm)
                    && !lib.name.ends_with("的408笔记")
                    && !lib.name.ends_with("的自习笔记")
            })
            .map(|lib| (lib.name.clone(), lib.path.clone()))
            .collect()
    }

    pub(super) fn confirm_instantiate_conversation(&mut self, hwnd: HWND) {
        let Some(store) = self.peers.store.clone() else {
            return;
        };
        let Some(blueprint) = self
            .peers
            .config_form
            .as_ref()
            .and_then(|f| self.peers.agent_map.get(&f.agent_id))
            .cloned()
        else {
            return;
        };

        let (instance_name, selected_avatar, want_parallel_lib, initial_mounts, conds) = {
            let Some(form) = self.peers.config_form.as_mut() else {
                return;
            };
            let name = form.fields[17].text().trim().to_owned();
            if name.is_empty() {
                form.instantiation_error = "请输入伙伴名称".to_owned();
                self.focus = Focus::PeerConfigField(17);
                return;
            }
            let mut entries = Vec::new();
            for (idx, spec) in form.condition_specs.iter().take(5).enumerate() {
                let val = form.fields[18 + idx].text().trim().to_owned();
                if spec.required && val.is_empty() {
                    form.instantiation_error = format!("请先填写必填初始条件：「{}」", spec.label);
                    return;
                }
                entries.push(mochi_core::peers::InitialConditionEntry {
                    label: spec.label.clone(),
                    value: val,
                });
            }
            let mut mounts = PeerMountConfig {
                enable_web_search: form.enable_web_search,
                mount_agenda: form.mount_agenda,
                mount_workspace_kb: form.mount_kb,
                kb_paths: if form.mount_kb {
                    form.selected_kb_paths.clone()
                } else {
                    Vec::new()
                },
                desktop_awareness: false,
                ..blueprint.mounts.clone()
            };
            let mut allow_parallel_lib = form.create_parallel_library && !mounts.web_radar_enabled;
            for entry in &entries {
                if entry.value.contains("3 分钟") || entry.value.contains("3分钟") {
                    mounts.web_radar_interval_mins = 3;
                } else if entry.value.contains("5 分钟") || entry.value.contains("5分钟") {
                    mounts.web_radar_interval_mins = 5;
                } else if entry.value.contains("10 分钟") || entry.value.contains("10分钟") {
                    mounts.web_radar_interval_mins = 10;
                }
                if entry.value.contains("不落盘本地文档") {
                    allow_parallel_lib = false;
                }
            }
            (
                name,
                form.selected_avatar.clone(),
                allow_parallel_lib,
                mounts,
                entries,
            )
        };

        let study_opt = if want_parallel_lib {
            let clean_base: String = instance_name
                .chars()
                .filter(|c| !matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
                .collect();
            let suffix = if blueprint.role_tag.contains("408") {
                "的408笔记"
            } else {
                "的自习笔记"
            };
            let lib_name = format!(
                "{}{}",
                if clean_base.trim().is_empty() {
                    "伙伴"
                } else {
                    clean_base.trim()
                },
                suffix
            );
            let lib_path = if let Ok(p) = self
                .shell
                .ensure_peer_parallel_library(&lib_name, Some("GraduationCap".into()))
            {
                self.sync_state();
                p
            } else {
                let fallback = store
                    .db_path()
                    .parent()
                    .map(|d| d.to_path_buf())
                    .unwrap_or_else(|| std::env::temp_dir().join("mochi"))
                    .join("peer-vaults")
                    .join(&lib_name);
                let _ = std::fs::create_dir_all(&fallback);
                fallback
            };
            Some(peers::build_initial_study_state(
                &blueprint, &conds, lib_name, lib_path,
            ))
        } else {
            None
        };

        match store.instantiate_conversation_full(
            &blueprint,
            &instance_name,
            &selected_avatar,
            conds,
            initial_mounts,
            study_opt,
            Self::now_ms(),
        ) {
            Ok(conv) => {
                let new_cid = conv.id.clone();
                let has_study = conv.study_state.is_some();
                self.peers.config_form = None;
                self.peers.drawer = crate::ui::peers::RightDrawer::None;
                self.reload_peers_snapshot(false);
                self.peers.tab = SidebarTab::Chats;
                self.peers.active_conv_id = Some(new_cid.clone());
                self.reload_active_peer_conversation();
                self.peers.messages_scroll = 100_000.0;
                self.focus = Focus::PeerInput;

                if has_study {
                    self.peers.study_sync_in_flight = true;
                    let settings = Arc::clone(&self.settings);
                    let ws_root = self.shell.workspace().map(|w| w.root.clone());
                    let tx = self.peers.tx.clone();
                    let hwnd_raw = hwnd.0 as isize;
                    work_pool::interactive()
                        .spawn(move || {
                            let outcome = peers::bootstrap_parallel_library_and_opening(
                                &store,
                                &settings,
                                ws_root.as_deref(),
                                &conv,
                                &blueprint,
                            )
                            .ok();
                            let (st, bubbles) = match outcome {
                                Some((s, b)) => (Some(s), b),
                                None => (None, Vec::new()),
                            };
                            let _ = tx.send(WorkerEvent::StudySyncReady {
                                conversation_id: new_cid,
                                study_state: st,
                                bubbles,
                            });
                            if hwnd_raw != 0 {
                                // SAFETY: 唤醒主窗口刷新左侧平行库树与投递初识破冰问候。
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
                }
            }
            Err(err) => {
                if let Some(form) = self.peers.config_form.as_mut() {
                    form.instantiation_error = err.to_string();
                }
            }
        }
    }

    pub(super) fn spawn_manual_study_step_job(&mut self, hwnd: HWND) {
        if self.peers.study_sync_in_flight {
            return;
        }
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
        let Some(agent) = self.peers.agent_map.get(&aid).cloned() else {
            return;
        };

        self.peers.study_sync_in_flight = true;
        let settings = Arc::clone(&self.settings);
        let ws_root = self.shell.workspace().map(|w| w.root.clone());
        let tx = self.peers.tx.clone();
        let hwnd_raw = hwnd.0 as isize;

        work_pool::interactive()
            .spawn(move || {
                let outcome = peers::advance_study_by_calendar_or_manual(
                    &store,
                    &settings,
                    ws_root.as_deref(),
                    &conv,
                    &agent,
                    true,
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
                    // SAFETY: 唤醒主窗口刷新左侧平行库与投递最新自习笔记卡片。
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
    }
}
