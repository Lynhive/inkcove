//! SQLite WAL 持久层：角色模板（Blueprints）、对话实例（Instances + 不可变初始锁定条件 + 有界微调）、
//! 富媒体消息、分层沉淀记忆（进度 / 事实 / 经历 / 约定 / 暗语）与原创表情包库。

use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use rusqlite::{params, Connection, OptionalExtension};
use sha2::{Digest, Sha256};

use super::models::*;
use super::presets;
use super::prosody::UserStyleProfile;

pub struct PeerStore {
    db_path: PathBuf,
}

#[derive(Debug, Clone, Default)]
pub struct SleepConsolidationReport {
    pub distilled_memories: usize,
    pub created_open_loops: usize,
    pub blurred_old_memories: usize,
}

impl PeerStore {
    pub fn open_for_workspace(workspace_root: Option<&Path>) -> Result<Self> {
        let db_path = if let Some(root) = workspace_root {
            let dir = root.join(".mochi");
            std::fs::create_dir_all(&dir)?;
            dir.join("peers.db")
        } else {
            let base = std::env::var_os("APPDATA")
                .map(PathBuf::from)
                .unwrap_or_else(std::env::temp_dir)
                .join("mochi");
            std::fs::create_dir_all(&base)?;
            base.join("peers-default.db")
        };
        Self::open_path(db_path)
    }

    pub fn open_path(db_path: PathBuf) -> Result<Self> {
        if let Some(parent) = db_path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let store = Self { db_path };
        store.init_schema_and_seed(crate::jstime::now_millis())?;
        Ok(store)
    }

    pub fn db_path(&self) -> &Path {
        &self.db_path
    }

    fn conn(&self) -> Result<Connection> {
        let conn = Connection::open(&self.db_path)
            .with_context(|| format!("无法打开伙伴数据库 {}", self.db_path.display()))?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.busy_timeout(std::time::Duration::from_millis(3000))?;
        Ok(conn)
    }

    fn init_schema_and_seed(&self, now_ms: i64) -> Result<()> {
        let conn = self.conn()?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS peer_agents (
                id TEXT PRIMARY KEY,
                payload_json TEXT NOT NULL,
                sort_order INTEGER NOT NULL DEFAULT 0
            );
            CREATE TABLE IF NOT EXISTS peer_conversations (
                id TEXT PRIMARY KEY,
                payload_json TEXT NOT NULL,
                last_active_at INTEGER NOT NULL DEFAULT 0
            );
            CREATE TABLE IF NOT EXISTS peer_messages (
                id TEXT PRIMARY KEY,
                conversation_id TEXT NOT NULL,
                created_at INTEGER NOT NULL,
                payload_json TEXT NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_peer_messages_conv_time
                ON peer_messages(conversation_id, created_at);
            CREATE TABLE IF NOT EXISTS peer_stickers (
                id TEXT PRIMARY KEY,
                file_hash TEXT NOT NULL UNIQUE,
                payload_json TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS peer_episodic_memories (
                id TEXT PRIMARY KEY,
                agent_id TEXT NOT NULL,
                occurred_at INTEGER NOT NULL,
                salience REAL NOT NULL,
                compression_level INTEGER NOT NULL DEFAULT 0,
                payload_json TEXT NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_peer_episodic_agent
                ON peer_episodic_memories(agent_id, occurred_at DESC);
            CREATE TABLE IF NOT EXISTS peer_open_loops (
                id TEXT PRIMARY KEY,
                agent_id TEXT NOT NULL,
                check_after_ts INTEGER NOT NULL,
                resolved INTEGER NOT NULL DEFAULT 0,
                payload_json TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS peer_lexicon (
                id TEXT PRIMARY KEY,
                agent_id TEXT NOT NULL,
                term TEXT NOT NULL,
                payload_json TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS peer_moments (
                id TEXT PRIMARY KEY,
                created_at INTEGER NOT NULL,
                payload_json TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS peer_kv (
                key TEXT PRIMARY KEY,
                value_json TEXT NOT NULL
            );",
        )?;

        for sticker in presets::default_stickers() {
            conn.execute(
                "INSERT OR IGNORE INTO peer_stickers (id, file_hash, payload_json) VALUES (?1, ?2, ?3)",
                params![sticker.id, sticker.file_hash, serde_json::to_string(&sticker)?],
            )?;
        }

        let ver: Option<String> = conn
            .query_row(
                "SELECT value_json FROM peer_kv WHERE key = 'seed_version'",
                [],
                |r| r.get(0),
            )
            .optional()?;
        if ver.as_deref() != Some("\"6\"") {
            for aid in presets::LEGACY_PRESET_AGENT_IDS {
                conn.execute("DELETE FROM peer_agents WHERE id = ?1", params![aid])?;
                conn.execute(
                    "DELETE FROM peer_episodic_memories WHERE agent_id = ?1",
                    params![aid],
                )?;
                conn.execute(
                    "DELETE FROM peer_open_loops WHERE agent_id = ?1",
                    params![aid],
                )?;
                conn.execute("DELETE FROM peer_lexicon WHERE agent_id = ?1", params![aid])?;
            }
            for cid in presets::LEGACY_PRESET_CONV_IDS {
                conn.execute("DELETE FROM peer_conversations WHERE id = ?1", params![cid])?;
                conn.execute(
                    "DELETE FROM peer_messages WHERE conversation_id = ?1",
                    params![cid],
                )?;
            }
            conn.execute("DELETE FROM peer_messages WHERE id LIKE 'msg-seed-%'", [])?;
            conn.execute("DELETE FROM peer_moments WHERE id LIKE 'moment-seed-%'", [])?;

            // 迁移时逐个更新内置角色模板。
            for (idx, bp) in presets::default_agents(now_ms).into_iter().enumerate() {
                conn.execute(
                    "INSERT OR REPLACE INTO peer_agents (id, payload_json, sort_order) VALUES (?1, ?2, ?3)",
                    params![bp.id, serde_json::to_string(&bp)?, idx as i64],
                )?;
            }
            conn.execute(
                "INSERT OR REPLACE INTO peer_kv (key, value_json) VALUES ('seed_version', '\"6\"')",
                [],
            )?;
        } else {
            // 用 `INSERT OR IGNORE` 补入缺少的内置角色模板。
            for (idx, bp) in presets::default_agents(now_ms).into_iter().enumerate() {
                conn.execute(
                    "INSERT OR IGNORE INTO peer_agents (id, payload_json, sort_order) VALUES (?1, ?2, ?3)",
                    params![bp.id, serde_json::to_string(&bp)?, idx as i64],
                )?;
            }
        }
        Ok(())
    }

    pub fn list_agents(&self) -> Result<Vec<PeerAgent>> {
        let conn = self.conn()?;
        let mut stmt =
            conn.prepare("SELECT payload_json FROM peer_agents ORDER BY sort_order ASC, id ASC")?;
        let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
        let mut out = Vec::new();
        for raw in rows {
            if let Ok(agent) = serde_json::from_str::<PeerAgent>(&raw?) {
                out.push(agent);
            }
        }
        Ok(out)
    }

    pub fn get_agent(&self, id: &str) -> Result<Option<PeerAgent>> {
        let conn = self.conn()?;
        let raw: Option<String> = conn
            .query_row(
                "SELECT payload_json FROM peer_agents WHERE id = ?1",
                params![id],
                |row| row.get(0),
            )
            .optional()?;
        Ok(raw.and_then(|s| serde_json::from_str(&s).ok()))
    }

    pub fn save_agent(&self, agent: &PeerAgent) -> Result<()> {
        let conn = self.conn()?;
        let order: i64 = conn
            .query_row(
                "SELECT sort_order FROM peer_agents WHERE id = ?1",
                params![agent.id],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or_else(|| {
                conn.query_row(
                    "SELECT COALESCE(MAX(sort_order), 0) + 1 FROM peer_agents",
                    [],
                    |r| r.get(0),
                )
                .unwrap_or(1)
            });
        conn.execute(
            "INSERT INTO peer_agents (id, payload_json, sort_order) VALUES (?1, ?2, ?3)
             ON CONFLICT(id) DO UPDATE SET payload_json = excluded.payload_json",
            params![agent.id, serde_json::to_string(agent)?, order],
        )?;
        Ok(())
    }

    pub fn delete_agent(&self, agent_id: &str) -> Result<()> {
        let conn = self.conn()?;
        conn.execute("DELETE FROM peer_agents WHERE id = ?1", params![agent_id])?;
        Ok(())
    }

    /// 将导入的角色保存到模板库，创建会话时再填写初始条件。
    pub fn import_persona_capsule(
        &self,
        capsule: PersonaCapsule,
        now_ms: i64,
    ) -> Result<PeerAgent> {
        let agent_id = format!("peer-{now_ms}");
        let mut agent = PeerAgent {
            id: agent_id,
            name: capsule.name.clone(),
            role_tag: capsule.role_tag,
            avatar_glyph: capsule.avatar_glyph,
            avatar_preset: if capsule.avatar_preset.trim().is_empty() {
                "study_headphones".into()
            } else {
                capsule.avatar_preset
            },
            accent_color: if capsule.accent_color == 0 {
                0x6366F1
            } else {
                capsule.accent_color
            },
            status_badge: "☕ 在线待命".into(),
            bio: capsule.bio,
            persona_prompt: capsule.persona_prompt,
            knowledge_boundary: capsule.knowledge_boundary,
            personality: capsule.personality,
            voice: capsule.voice,
            anchors: capsule.anchors,
            condition_schema: if capsule.condition_schema.is_empty() {
                default_condition_schema()
            } else {
                capsule.condition_schema
            },
            big_five: capsule.big_five,
            affect: AffectiveAndSocialState {
                updated_at: now_ms,
                familiarity: 0.55,
                trust: 0.65,
                ..Default::default()
            },
            dist: capsule.dist,
            ai_mode: PeerAiMode::InheritGlobal,
            mounts: capsule.mounts,
            exemplars: capsule.exemplars,
            is_muted: false,
            last_proactive_at: now_ms,
            pending_stimulus: 0.0,
            pending_stimulus_reason: String::new(),
        };
        agent.sync_vectors_to_runtime();
        self.save_agent(&agent)?;
        Ok(agent)
    }

    /// 从角色模板「实例化」生成一场新对话：
    /// 强制校验必填初始条件非空，并将 `initial_conditions` 永久锁定在实例上，快照性格基线供后续 ±15% 微调。
    pub fn instantiate_conversation(
        &self,
        blueprint: &PeerAgent,
        custom_title: Option<&str>,
        initial_conditions: Vec<InitialConditionEntry>,
        now_ms: i64,
    ) -> Result<PeerConversation> {
        self.instantiate_conversation_with_study(
            blueprint,
            custom_title,
            initial_conditions,
            None,
            now_ms,
        )
    }

    pub fn instantiate_conversation_with_study(
        &self,
        blueprint: &PeerAgent,
        custom_title: Option<&str>,
        initial_conditions: Vec<InitialConditionEntry>,
        study_state: Option<AutonomousStudyState>,
        now_ms: i64,
    ) -> Result<PeerConversation> {
        let fallback_name = custom_title
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&blueprint.name);
        self.instantiate_conversation_full(
            blueprint,
            fallback_name,
            &blueprint.avatar_preset,
            initial_conditions,
            blueprint.mounts.clone(),
            study_state,
            now_ms,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn instantiate_conversation_full(
        &self,
        blueprint: &PeerAgent,
        instance_name: &str,
        instance_avatar: &str,
        initial_conditions: Vec<InitialConditionEntry>,
        initial_mounts: PeerMountConfig,
        study_state: Option<AutonomousStudyState>,
        now_ms: i64,
    ) -> Result<PeerConversation> {
        let clean_name = instance_name.trim();
        if clean_name.is_empty() {
            bail!("请输入伙伴名称");
        }
        // 校验模板定义的必填初始条件
        for spec in &blueprint.condition_schema {
            if spec.required {
                let filled = initial_conditions
                    .iter()
                    .any(|c| c.label.trim() == spec.label.trim() && !c.value.trim().is_empty());
                if !filled {
                    bail!("必须先填写初始条件「{}」才能实例化对话", spec.label);
                }
            }
        }
        let cleaned_conds: Vec<InitialConditionEntry> = initial_conditions
            .into_iter()
            .filter(|c| !c.label.trim().is_empty() && !c.value.trim().is_empty())
            .collect();
        if cleaned_conds.is_empty() {
            bail!("请至少填写一项初始条件");
        }

        let conv_id = format!("conv-inst-{}-{}", blueprint.id, now_ms);
        let summary_preview = cleaned_conds
            .iter()
            .map(|c| format!("{}: {}", c.label, c.value))
            .collect::<Vec<_>>()
            .join(" · ");

        let avatar_val = if instance_avatar.trim().is_empty() {
            blueprint.avatar_preset.clone()
        } else {
            instance_avatar.trim().to_owned()
        };

        let conv = PeerConversation {
            id: conv_id.clone(),
            kind: ConversationKind::Direct,
            title: clean_name.to_owned(),
            instance_name: clean_name.to_owned(),
            instance_avatar: avatar_val,
            familiarity: 0.05,
            turn_count: 0,
            blueprint_agent_id: blueprint.id.clone(),
            member_agent_ids: vec![blueprint.id.clone()],
            initial_conditions: cleaned_conds,
            conditions_locked: true,
            instantiated_at: now_ms,
            baseline_personality: Some(blueprint.personality.clone()),
            baseline_voice: Some(blueprint.voice.clone()),
            tuned_personality: Some(blueprint.personality.clone()),
            tuned_voice: Some(blueprint.voice.clone()),
            instance_ai_mode: Some(blueprint.ai_mode.clone()),
            instance_mounts: Some(initial_mounts),
            study_state,
            unread_count: 0,
            is_pinned: false,
            is_muted: false,
            last_message_preview: format!("刚建立连接 · {summary_preview}"),
            last_active_at: now_ms,
        };
        self.save_conversation(&conv)?;

        let lock_banner = PeerMessage {
            id: format!("msg-lock-{now_ms}"),
            conversation_id: conv_id,
            sender_id: "system".into(),
            msg_type: PeerMessageType::SystemNudge,
            content: format!("🔒 已锁定初始起点（彼此初识）：{summary_preview}"),
            created_at: now_ms,
            ..Default::default()
        };
        self.append_message(&lock_banner, false)?;
        Ok(conv)
    }

    pub fn save_conversation_mounts(
        &self,
        conversation_id: &str,
        mounts: PeerMountConfig,
    ) -> Result<()> {
        let mut convs = self.list_conversations()?;
        if let Some(conv) = convs.iter_mut().find(|c| c.id == conversation_id) {
            conv.instance_mounts = Some(mounts);
            self.save_conversation(conv)?;
        }
        Ok(())
    }

    pub fn bump_conversation_turn_familiarity(
        &self,
        conversation_id: &str,
        delta_familiarity: f32,
    ) -> Result<()> {
        let mut convs = self.list_conversations()?;
        if let Some(conv) = convs.iter_mut().find(|c| c.id == conversation_id) {
            conv.turn_count = conv.turn_count.saturating_add(1);
            conv.familiarity = (conv.familiarity + delta_familiarity).clamp(0.05, 1.0);
            self.save_conversation(conv)?;
        }
        Ok(())
    }

    pub fn save_conversation_study_state(
        &self,
        conversation_id: &str,
        study: AutonomousStudyState,
    ) -> Result<()> {
        let mut convs = self.list_conversations()?;
        if let Some(conv) = convs.iter_mut().find(|c| c.id == conversation_id) {
            conv.study_state = Some(study);
            self.save_conversation(conv)?;
        }
        Ok(())
    }

    /// 保存对话实例的微调参数：
    /// 保留初始条件和基线快照，将性格和声纹参数限制在各自基线的 ±15% 以内。
    pub fn save_instance_tuning(
        &self,
        conversation_id: &str,
        new_title: Option<&str>,
        desired_personality: &OcPersonalityVector,
        desired_voice: &OcVoiceVector,
        ai_mode: PeerAiMode,
        mounts: PeerMountConfig,
    ) -> Result<PeerConversation> {
        let mut convs = self.list_conversations()?;
        let Some(conv) = convs.iter_mut().find(|c| c.id == conversation_id) else {
            bail!("未找到该对话实例");
        };

        let blueprint = self.get_agent(&conv.blueprint_agent_id)?.or_else(|| {
            conv.member_agent_ids
                .first()
                .and_then(|id| self.get_agent(id).ok().flatten())
        });

        let base_p = conv
            .baseline_personality
            .clone()
            .or_else(|| blueprint.as_ref().map(|b| b.personality.clone()))
            .unwrap_or_default();
        let base_v = conv
            .baseline_voice
            .clone()
            .or_else(|| blueprint.as_ref().map(|b| b.voice.clone()))
            .unwrap_or_default();

        // 保留会话的初始条件，将 `conditions_locked` 设为 `true`。
        conv.conditions_locked = true;
        conv.baseline_personality = Some(base_p.clone());
        conv.baseline_voice = Some(base_v.clone());
        conv.tuned_personality =
            Some(desired_personality.clamped_around(&base_p, MAX_INSTANCE_TUNE_DELTA));
        conv.tuned_voice = Some(desired_voice.clamped_around(&base_v, MAX_INSTANCE_TUNE_DELTA));
        conv.instance_ai_mode = Some(ai_mode);
        conv.instance_mounts = Some(mounts);
        if let Some(t) = new_title.map(str::trim).filter(|s| !s.is_empty()) {
            conv.title = t.to_owned();
        }
        let updated = conv.clone();
        self.save_conversation(&updated)?;
        Ok(updated)
    }

    pub fn list_conversations(&self) -> Result<Vec<PeerConversation>> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare("SELECT payload_json FROM peer_conversations")?;
        let rows = stmt.query_map([], |row| row.get::<_, String>(0))?;
        let mut list = Vec::new();
        for raw in rows {
            if let Ok(conv) = serde_json::from_str::<PeerConversation>(&raw?) {
                list.push(conv);
            }
        }
        list.sort_by(|a, b| {
            b.is_pinned
                .cmp(&a.is_pinned)
                .then_with(|| b.last_active_at.cmp(&a.last_active_at))
        });
        Ok(list)
    }

    pub fn total_unread_count(&self) -> Result<usize> {
        Ok(self
            .list_conversations()?
            .into_iter()
            .filter(|c| !c.is_muted)
            .map(|c| c.unread_count as usize)
            .sum())
    }

    pub fn save_conversation(&self, conv: &PeerConversation) -> Result<()> {
        let conn = self.conn()?;
        conn.execute(
            "INSERT INTO peer_conversations (id, payload_json, last_active_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(id) DO UPDATE SET payload_json = excluded.payload_json, last_active_at = excluded.last_active_at",
            params![conv.id, serde_json::to_string(conv)?, conv.last_active_at],
        )?;
        Ok(())
    }

    pub fn delete_conversation(&self, conversation_id: &str) -> Result<()> {
        let conn = self.conn()?;
        conn.execute(
            "DELETE FROM peer_conversations WHERE id = ?1",
            params![conversation_id],
        )?;
        conn.execute(
            "DELETE FROM peer_messages WHERE conversation_id = ?1",
            params![conversation_id],
        )?;
        Ok(())
    }

    pub fn mark_conversation_read(&self, conversation_id: &str) -> Result<()> {
        let mut convs = self.list_conversations()?;
        if let Some(conv) = convs.iter_mut().find(|c| c.id == conversation_id) {
            if conv.unread_count > 0 {
                conv.unread_count = 0;
                self.save_conversation(conv)?;
            }
        }
        Ok(())
    }

    pub fn list_messages(&self, conversation_id: &str, limit: usize) -> Result<Vec<PeerMessage>> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare(
            "SELECT payload_json FROM peer_messages
             WHERE conversation_id = ?1
             ORDER BY created_at DESC LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![conversation_id, limit as i64], |r| {
            r.get::<_, String>(0)
        })?;
        let mut out = Vec::new();
        for raw in rows {
            if let Ok(msg) = serde_json::from_str::<PeerMessage>(&raw?) {
                out.push(msg);
            }
        }
        out.reverse();
        Ok(out)
    }

    pub fn append_message(&self, msg: &PeerMessage, increment_unread: bool) -> Result<()> {
        let conn = self.conn()?;
        conn.execute(
            "INSERT OR REPLACE INTO peer_messages (id, conversation_id, created_at, payload_json)
             VALUES (?1, ?2, ?3, ?4)",
            params![
                msg.id,
                msg.conversation_id,
                msg.created_at,
                serde_json::to_string(msg)?
            ],
        )?;
        drop(conn);

        if msg.msg_type == PeerMessageType::MemoryNotice {
            return Ok(());
        }

        let mut convs = self.list_conversations()?;
        if let Some(conv) = convs.iter_mut().find(|c| c.id == msg.conversation_id) {
            conv.last_active_at = conv.last_active_at.max(msg.created_at);
            conv.last_message_preview = format_message_preview(msg);
            if increment_unread {
                conv.unread_count = conv.unread_count.saturating_add(1);
            }
            self.save_conversation(conv)?;
        }
        Ok(())
    }

    /// 撤回消息（保留内部原文本以支持己方「重新编辑」恢复到输入框，并同步左侧会话摘要预览）。
    pub fn recall_message(
        &self,
        conversation_id: &str,
        message_id: &str,
    ) -> Result<Option<PeerMessage>> {
        let msgs = self.list_messages(conversation_id, 200)?;
        let last_id = msgs.last().map(|m| m.id.clone());
        let Some(mut target) = msgs.into_iter().find(|m| m.id == message_id) else {
            return Ok(None);
        };
        target.is_recalled = true;
        let conn = self.conn()?;
        conn.execute(
            "UPDATE peer_messages SET payload_json = ?1 WHERE id = ?2",
            params![serde_json::to_string(&target)?, message_id],
        )?;
        drop(conn);

        if last_id.as_deref() == Some(message_id) {
            let mut convs = self.list_conversations()?;
            if let Some(conv) = convs.iter_mut().find(|c| c.id == conversation_id) {
                conv.last_message_preview = if target.sender_id == "user" {
                    mochi_i18n::text("ui.peers.msg.recalled_self").into()
                } else {
                    mochi_i18n::message(
                        "ui.peers.msg.recalled_peer",
                        &[("name", conv.title.clone())],
                    )
                };
                self.save_conversation(conv)?;
            }
        }
        Ok(Some(target))
    }

    pub fn list_stickers(&self) -> Result<Vec<StickerItem>> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare("SELECT payload_json FROM peer_stickers")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        let mut out = Vec::new();
        for raw in rows {
            if let Ok(stk) = serde_json::from_str::<StickerItem>(&raw?) {
                out.push(stk);
            }
        }
        Ok(out)
    }

    pub fn match_sticker_for_intent(
        &self,
        intent: &str,
        now_ms: i64,
    ) -> Result<Option<StickerItem>> {
        let mut stickers = self.list_stickers()?;
        if stickers.is_empty() {
            return Ok(None);
        }
        let q = intent.trim().to_lowercase();
        let mut best_idx = 0usize;
        let mut best_score = -1.0f32;
        for (idx, s) in stickers.iter().enumerate() {
            let mut raw_score = 0.1f32;
            for tag in s.emotion_tags.split(',') {
                let t = tag.trim();
                if !t.is_empty() && (q.contains(t) || t.contains(&q)) {
                    raw_score += 1.2;
                }
            }
            for ch in q.chars() {
                if !ch.is_whitespace() && (s.scene_desc.contains(ch) || s.title.contains(ch)) {
                    raw_score += 0.18;
                }
            }
            if s.source == StickerSource::StolenFromUser {
                raw_score += 0.25;
            }
            let age_sec = ((now_ms - s.last_used_at).max(0) as f32) / 1000.0;
            let recency_penalty = 1.0 - 0.65 * (-age_sec / 1800.0).exp();
            let final_score = raw_score * recency_penalty;
            if final_score > best_score {
                best_score = final_score;
                best_idx = idx;
            }
        }
        let mut chosen = stickers.swap_remove(best_idx);
        chosen.last_used_at = now_ms;
        let conn = self.conn()?;
        conn.execute(
            "UPDATE peer_stickers SET payload_json = ?1 WHERE id = ?2",
            params![serde_json::to_string(&chosen)?, chosen.id],
        )?;
        Ok(Some(chosen))
    }

    pub fn ingest_stolen_sticker_bytes(
        &self,
        bytes: &[u8],
        caption_hint: &str,
        tags_hint: &str,
        now_ms: i64,
    ) -> Result<StickerItem> {
        let mut hasher = Sha256::new();
        hasher.update(bytes);
        let hash = format!("{:x}", hasher.finalize());

        let conn = self.conn()?;
        if let Some(existing) = conn
            .query_row(
                "SELECT payload_json FROM peer_stickers WHERE file_hash = ?1",
                params![hash],
                |r| r.get::<_, String>(0),
            )
            .optional()?
            .and_then(|s| serde_json::from_str::<StickerItem>(&s).ok())
        {
            return Ok(existing);
        }

        let ext = super::web_sticker::detect_image_extension(bytes).unwrap_or("png");
        let sticker_dir = self
            .db_path
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .join("peer-stickers");
        std::fs::create_dir_all(&sticker_dir)?;
        let img_path = sticker_dir.join(format!("{}.{}", &hash[..16], ext));
        std::fs::write(&img_path, bytes)?;

        let item = StickerItem {
            id: format!("stk-stolen-{}", &hash[..10]),
            file_hash: hash,
            code: "saved_sticker".into(),
            title: if caption_hint.trim().is_empty() {
                "私藏表情".into()
            } else {
                caption_hint.trim().to_owned()
            },
            glyph: "🖼️".into(),
            caption: if caption_hint.trim().is_empty() {
                "私藏图片".into()
            } else {
                caption_hint.trim().to_owned()
            },
            tint_color: 0x8B5CF6,
            image_path: Some(img_path.to_string_lossy().into_owned()),
            emotion_tags: if tags_hint.trim().is_empty() {
                "调侃,回应,哈哈,吐槽".into()
            } else {
                tags_hint.trim().to_owned()
            },
            scene_desc: "从聊天或剪贴板收藏的专属表情".into(),
            source: StickerSource::StolenFromUser,
            last_used_at: now_ms,
        };
        conn.execute(
            "INSERT INTO peer_stickers (id, file_hash, payload_json) VALUES (?1, ?2, ?3)",
            params![item.id, item.file_hash, serde_json::to_string(&item)?],
        )?;
        Ok(item)
    }

    pub fn ingest_web_sticker_bytes(
        &self,
        bytes: &[u8],
        caption_hint: &str,
        tags_hint: &str,
        now_ms: i64,
    ) -> Result<StickerItem> {
        self.ingest_stolen_sticker_bytes(bytes, caption_hint, tags_hint, now_ms)
    }

    pub fn add_episodic_memory(&self, mem: &EpisodicMemory) -> Result<()> {
        let _ = self.upsert_sedimented_memory(mem)?;
        Ok(())
    }

    /// 沉淀单条记忆并做文本相似度去重（若已有高度重合条目则刷新时间戳与显著度，返回是否为新增）。
    pub fn upsert_sedimented_memory(&self, mem: &EpisodicMemory) -> Result<bool> {
        let existing = self.recall_memories_for_agent(&mem.agent_id, 40)?;
        let norm_new = mem.summary.trim();
        if norm_new.is_empty() {
            return Ok(false);
        }
        if let Some(mut dup) = existing.into_iter().find(|old| {
            (old.conversation_id == mem.conversation_id || old.conversation_id.is_empty())
                && (old.summary.trim() == norm_new
                    || (norm_new.chars().count() >= 8 && old.summary.contains(norm_new))
                    || (old.summary.chars().count() >= 8 && norm_new.contains(old.summary.trim())))
        }) {
            dup.last_recalled_at = mem.occurred_at;
            dup.emotional_salience = dup.emotional_salience.max(mem.emotional_salience);
            dup.category = mem.category;
            let conn = self.conn()?;
            conn.execute(
                "UPDATE peer_episodic_memories SET salience = ?1, payload_json = ?2 WHERE id = ?3",
                params![dup.emotional_salience, serde_json::to_string(&dup)?, dup.id],
            )?;
            return Ok(false);
        }

        let conn = self.conn()?;
        conn.execute(
            "INSERT OR REPLACE INTO peer_episodic_memories
             (id, agent_id, occurred_at, salience, compression_level, payload_json)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                mem.id,
                mem.agent_id,
                mem.occurred_at,
                mem.emotional_salience,
                mem.compression_level as i64,
                serde_json::to_string(mem)?
            ],
        )?;
        Ok(true)
    }

    pub fn delete_memory(&self, memory_id: &str) -> Result<()> {
        let conn = self.conn()?;
        conn.execute(
            "DELETE FROM peer_episodic_memories WHERE id = ?1",
            params![memory_id],
        )?;
        Ok(())
    }

    pub fn recall_memories_for_agent(
        &self,
        agent_id: &str,
        limit: usize,
    ) -> Result<Vec<EpisodicMemory>> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare(
            "SELECT payload_json FROM peer_episodic_memories
             WHERE agent_id = ?1 AND compression_level < 2
             ORDER BY (salience * 1.4) DESC, occurred_at DESC LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![agent_id, limit as i64], |r| r.get::<_, String>(0))?;
        let mut out = Vec::new();
        for raw in rows {
            if let Ok(m) = serde_json::from_str::<EpisodicMemory>(&raw?) {
                out.push(m);
            }
        }
        Ok(out)
    }

    pub fn recall_memories_for_conversation(
        &self,
        agent_id: &str,
        conversation_id: &str,
        limit: usize,
    ) -> Result<Vec<EpisodicMemory>> {
        let all = self.recall_memories_for_agent(agent_id, limit * 3)?;
        Ok(all
            .into_iter()
            .filter(|m| m.conversation_id.is_empty() || m.conversation_id == conversation_id)
            .take(limit)
            .collect())
    }

    pub fn add_open_loop(&self, hook: &OpenLoopHook) -> Result<()> {
        let conn = self.conn()?;
        conn.execute(
            "INSERT OR REPLACE INTO peer_open_loops (id, agent_id, check_after_ts, resolved, payload_json)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                hook.id,
                hook.agent_id,
                hook.check_after_ts,
                i32::from(hook.resolved),
                serde_json::to_string(hook)?
            ],
        )?;
        Ok(())
    }

    pub fn list_open_loops(&self, agent_id: &str) -> Result<Vec<OpenLoopHook>> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare(
            "SELECT payload_json FROM peer_open_loops
             WHERE agent_id = ?1 AND resolved = 0
             ORDER BY check_after_ts ASC",
        )?;
        let rows = stmt.query_map(params![agent_id], |r| r.get::<_, String>(0))?;
        let mut out = Vec::new();
        for raw in rows {
            if let Ok(h) = serde_json::from_str::<OpenLoopHook>(&raw?) {
                out.push(h);
            }
        }
        Ok(out)
    }

    pub fn take_due_open_loop(&self, agent_id: &str, now_ms: i64) -> Result<Option<OpenLoopHook>> {
        let loops = self.list_open_loops(agent_id)?;
        for mut hook in loops {
            if hook.check_after_ts <= now_ms {
                hook.resolved = true;
                self.add_open_loop(&hook)?;
                if hook.expire_ts == 0 || now_ms <= hook.expire_ts {
                    return Ok(Some(hook));
                }
            }
        }
        Ok(None)
    }

    pub fn upsert_lexicon(&self, agent_id: &str, term: &str, meaning: &str) -> Result<()> {
        let trimmed = term.trim();
        if trimmed.is_empty() {
            return Ok(());
        }
        let conn = self.conn()?;
        let existing: Option<String> = conn
            .query_row(
                "SELECT payload_json FROM peer_lexicon WHERE agent_id = ?1 AND term = ?2",
                params![agent_id, trimmed],
                |r| r.get(0),
            )
            .optional()?;
        let entry = if let Some(mut old) =
            existing.and_then(|s| serde_json::from_str::<SharedLexiconEntry>(&s).ok())
        {
            old.usage_count = old.usage_count.saturating_add(1);
            if !meaning.trim().is_empty() {
                old.meaning_context = meaning.trim().to_owned();
            }
            old
        } else {
            SharedLexiconEntry {
                id: format!("lex-{}-{}", agent_id, crate::jstime::now_millis()),
                agent_id: agent_id.to_owned(),
                term: trimmed.to_owned(),
                meaning_context: meaning.trim().to_owned(),
                usage_count: 1,
            }
        };
        conn.execute(
            "INSERT OR REPLACE INTO peer_lexicon (id, agent_id, term, payload_json) VALUES (?1, ?2, ?3, ?4)",
            params![entry.id, entry.agent_id, entry.term, serde_json::to_string(&entry)?],
        )?;
        Ok(())
    }

    pub fn list_lexicon(&self, agent_id: &str) -> Result<Vec<SharedLexiconEntry>> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare(
            "SELECT payload_json FROM peer_lexicon WHERE agent_id = ?1 ORDER BY rowid DESC LIMIT 16",
        )?;
        let rows = stmt.query_map(params![agent_id], |r| r.get::<_, String>(0))?;
        let mut out = Vec::new();
        for raw in rows {
            if let Ok(item) = serde_json::from_str::<SharedLexiconEntry>(&raw?) {
                out.push(item);
            }
        }
        Ok(out)
    }

    pub fn list_moments(&self, limit: usize) -> Result<Vec<MomentPost>> {
        let conn = self.conn()?;
        let mut stmt = conn
            .prepare("SELECT payload_json FROM peer_moments ORDER BY created_at DESC LIMIT ?1")?;
        let rows = stmt.query_map(params![limit as i64], |r| r.get::<_, String>(0))?;
        let mut out = Vec::new();
        for raw in rows {
            if let Ok(m) = serde_json::from_str::<MomentPost>(&raw?) {
                out.push(m);
            }
        }
        Ok(out)
    }

    pub fn save_moment(&self, post: &MomentPost) -> Result<()> {
        let conn = self.conn()?;
        conn.execute(
            "INSERT OR REPLACE INTO peer_moments (id, created_at, payload_json) VALUES (?1, ?2, ?3)",
            params![post.id, post.created_at, serde_json::to_string(post)?],
        )?;
        Ok(())
    }

    pub fn toggle_moment_like(&self, moment_id: &str) -> Result<bool> {
        let mut posts = self.list_moments(100)?;
        if let Some(post) = posts.iter_mut().find(|p| p.id == moment_id) {
            post.liked_by_user = !post.liked_by_user;
            let liked = post.liked_by_user;
            self.save_moment(post)?;
            return Ok(liked);
        }
        Ok(false)
    }

    pub fn load_user_style(&self) -> UserStyleProfile {
        self.conn()
            .ok()
            .and_then(|c| {
                c.query_row(
                    "SELECT value_json FROM peer_kv WHERE key = 'user_style_profile'",
                    [],
                    |r| r.get::<_, String>(0),
                )
                .optional()
                .ok()
                .flatten()
            })
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save_user_style(&self, style: &UserStyleProfile) -> Result<()> {
        let conn = self.conn()?;
        conn.execute(
            "INSERT OR REPLACE INTO peer_kv (key, value_json) VALUES ('user_style_profile', ?1)",
            params![serde_json::to_string(style)?],
        )?;
        Ok(())
    }

    pub fn get_kv_json<T: serde::de::DeserializeOwned>(&self, key: &str) -> Option<T> {
        self.conn()
            .ok()
            .and_then(|c| {
                c.query_row(
                    "SELECT value_json FROM peer_kv WHERE key = ?1",
                    params![key],
                    |r| r.get::<_, String>(0),
                )
                .optional()
                .ok()
                .flatten()
            })
            .and_then(|s| serde_json::from_str(&s).ok())
    }

    pub fn set_kv_json<T: serde::Serialize>(&self, key: &str, value: &T) -> Result<()> {
        let conn = self.conn()?;
        conn.execute(
            "INSERT OR REPLACE INTO peer_kv (key, value_json) VALUES (?1, ?2)",
            params![key, serde_json::to_string(value)?],
        )?;
        Ok(())
    }

    pub fn age_old_memories_only(&self, now_ms: i64) -> Result<usize> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare("SELECT payload_json FROM peer_episodic_memories")?;
        let all_raw: Vec<String> = stmt
            .query_map([], |r| r.get::<_, String>(0))?
            .filter_map(|r| r.ok())
            .collect();
        drop(stmt);

        let mut blurred = 0usize;
        let day_ms = 24 * 3_600_000i64;
        for raw in all_raw {
            let Ok(mut mem) = serde_json::from_str::<EpisodicMemory>(&raw) else {
                continue;
            };
            let age_days = (now_ms - mem.occurred_at) / day_ms;
            if age_days >= 60 && mem.emotional_salience < 0.45 && mem.compression_level < 2 {
                mem.compression_level = 2;
                conn.execute(
                    "UPDATE peer_episodic_memories SET compression_level = 2, payload_json = ?1 WHERE id = ?2",
                    params![serde_json::to_string(&mem)?, mem.id],
                )?;
                blurred += 1;
            } else if age_days >= 15 && mem.emotional_salience < 0.75 && mem.compression_level == 0
            {
                mem.compression_level = 1;
                let vague: String = crate::text_util::truncate_chars(&mem.summary, 18).to_owned();
                mem.summary = format!("模糊印象（细节已淡忘）：好像之前{vague}…");
                conn.execute(
                    "UPDATE peer_episodic_memories SET compression_level = 1, payload_json = ?1 WHERE id = ?2",
                    params![serde_json::to_string(&mem)?, mem.id],
                )?;
                blurred += 1;
            }
        }
        Ok(blurred)
    }

    pub fn run_sleep_consolidation(&self, now_ms: i64) -> Result<SleepConsolidationReport> {
        let mut report = SleepConsolidationReport::default();
        let convs = self.list_conversations()?;
        for conv in &convs {
            if conv.kind != ConversationKind::Direct {
                continue;
            }
            let agent_id = if !conv.blueprint_agent_id.is_empty() {
                &conv.blueprint_agent_id
            } else if let Some(first) = conv.member_agent_ids.first() {
                first
            } else {
                continue;
            };
            let recent = self.list_messages(&conv.id, 30)?;
            let user_msgs: Vec<&PeerMessage> = recent
                .iter()
                .filter(|m| {
                    m.sender_id == "user"
                        && !m.is_recalled
                        && m.msg_type == PeerMessageType::Text
                        && now_ms - m.created_at <= 24 * 3_600_000
                })
                .collect();

            for m in user_msgs.iter().rev().take(2) {
                let text = m.content.trim();
                if text.chars().count() < 6 {
                    continue;
                }
                let is_progress = [
                    "刷完", "看完", "做完", "学完", "搞定", "过半", "写完", "跑通",
                ]
                .iter()
                .any(|kw| text.contains(kw));
                let high_emotion = [
                    "考", "炸了", "开心", "烦", "累", "痛", "决定", "面试", "截止", "熬夜", "上岸",
                ]
                .iter()
                .any(|kw| text.contains(kw));
                let mem_id = format!("mem-sed-{}", m.id);
                if self.upsert_sedimented_memory(&EpisodicMemory {
                    id: mem_id,
                    agent_id: agent_id.clone(),
                    conversation_id: conv.id.clone(),
                    category: if is_progress {
                        MemoryCategory::Progress
                    } else {
                        MemoryCategory::Episode
                    },
                    summary: format!("提到：{}", crate::text_util::truncate_chars(text, 36)),
                    emotional_salience: if is_progress || high_emotion {
                        0.85
                    } else {
                        0.55
                    },
                    compression_level: 0,
                    occurred_at: m.created_at,
                    last_recalled_at: now_ms,
                })? {
                    report.distilled_memories += 1;
                }

                if ["明天", "周", "下周", "面试", "考试", "汇报", "交稿"]
                    .iter()
                    .any(|kw| text.contains(kw))
                {
                    let loop_id = format!("loop-sed-{}", m.id);
                    self.add_open_loop(&OpenLoopHook {
                        id: loop_id,
                        agent_id: agent_id.clone(),
                        conversation_id: conv.id.clone(),
                        topic_desc: format!(
                            "跟进关心：{}",
                            crate::text_util::truncate_chars(text, 32)
                        ),
                        check_after_ts: now_ms + 18 * 3_600_000,
                        expire_ts: now_ms + 96 * 3_600_000,
                        resolved: false,
                    })?;
                    report.created_open_loops += 1;
                }
            }
        }
        report.blurred_old_memories = self.age_old_memories_only(now_ms)?;
        Ok(report)
    }
}

fn format_message_preview(msg: &PeerMessage) -> String {
    match msg.msg_type {
        PeerMessageType::Sticker => mochi_i18n::text("ui.peers.msg.sticker_preview").into(),
        PeerMessageType::LinkCard => {
            let title = msg
                .link_card
                .as_ref()
                .map(|c| c.title.clone())
                .unwrap_or_else(|| msg.content.clone());
            mochi_i18n::message("ui.peers.msg.link_preview", &[("title", title)])
        }
        PeerMessageType::WorkspaceFileCard => {
            let title = msg
                .file_card
                .as_ref()
                .map(|c| c.title.clone())
                .unwrap_or_else(|| msg.content.clone());
            mochi_i18n::message("ui.peers.msg.file_preview", &[("title", title)])
        }
        PeerMessageType::ScheduleCard => format!("📅 {}", msg.content),
        _ => msg.content.clone(),
    }
}
