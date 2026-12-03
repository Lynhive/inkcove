//! 墨池（Inkcove）多角色伙伴（Peers）核心引擎：
//! 支持自定义角色模板和带初始条件的会话，以及
//! ±15% 有界性格微调、真实工具接入（联网搜索 / 网页读取 / 墨池文档检索 / 日程同步 / 记忆沉淀）、
//! 富媒体卡片（链接卡片 / 墨池文件跳转卡片 / 日程卡片）、消息撤回与重新编辑。

pub mod chatlog_import;
pub mod curriculum;
pub mod memory;
pub mod models;
pub mod pipeline;
pub mod presets;
pub mod prosody;
pub mod psyche;
pub mod radar;
pub mod sensors;
pub mod simulator;
pub mod store;
pub mod tools;
pub mod web_sticker;

pub use chatlog_import::{
    build_persona_from_chatlog, discover_chatlog_speakers, ChatLogSpeakerSummary,
};
pub use curriculum::{
    advance_study_by_calendar_or_manual, bootstrap_parallel_library_and_opening,
    build_initial_study_state, SYLLABUS_408,
};
pub use memory::sediment_conversation_memories;
pub use models::*;
pub use pipeline::{
    custom_agent_secret_key, execute_agent_reply, execute_proactive_action, resolve_agent_provider,
    TurnOutcome,
};
pub use presets::apply_archetype_preset;
pub use psyche::{GroupTurnPlan, ProactiveDecision};
pub use radar::{
    collect_live_ai_hotspot_candidates, is_radar_scan_due, run_periodic_radar_scan, RadarCandidate,
    RadarLedger,
};
pub use simulator::{simulate_week_168h, SimulationHourSample, SimulationReport};
pub use store::{PeerStore, SleepConsolidationReport};
pub use tools::{
    detect_first_url_card, detect_wikilink_file_card, list_workspace_doc_cards,
    resolve_and_read_workspace_file,
};
pub use web_sticker::search_and_cache_web_stickers;
