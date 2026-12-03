//! 检查 Agent 更新，并处理更新详情和用户操作。
use super::*;
use mochi_core::ai::agent_config::AgentConfigService;

impl App {
    pub(in crate::app) fn check_agent_updates(&mut self, notify: bool) {
        let Some(root) = self.shell.workspace().map(|ws| ws.root.clone()) else {
            return;
        };
        let service = AgentConfigService::new(root);
        match service.agent_updates(true) {
            Ok(updates) => self.agent.updates = updates,
            Err(error) => {
                self.agent.error = Some(mochi_i18n::message(
                    "app.agent_updates.check_failed",
                    &[("error", error.to_string())],
                ));
                return;
            }
        }
        if notify {
            match service.take_agent_update_notices() {
                Ok(names) if !names.is_empty() => self.publish_notification(
                    crate::ui::notifications::Category::Assistant,
                    mochi_i18n::text("app.agent_updates.available_title"),
                    &mochi_i18n::message(
                        "app.agent_updates.available_detail",
                        &[("count", names.len().to_string())],
                    ),
                ),
                Err(error) => {
                    self.agent.error = Some(mochi_i18n::message(
                        "app.agent_updates.record_notice_failed",
                        &[("error", error.to_string())],
                    ))
                }
                _ => {}
            }
        }
    }

    pub(super) fn open_agent_update(&mut self, index: usize) {
        let Some(update) = self.agent.updates.get(index).cloned() else {
            return;
        };
        // 重新读取列表：列表打开期间，另一个编辑器可能已经保存了文件。
        let Some(root) = self.shell.workspace().map(|ws| ws.root.clone()) else {
            return;
        };
        let result = AgentConfigService::new(root)
            .agent_updates(true)
            .and_then(|updates| {
                let update = updates
                    .into_iter()
                    .find(|u| u.relative_path == update.relative_path)
                    .ok_or_else(|| {
                        anyhow::anyhow!("{}", mochi_i18n::text("app.agent_updates.changed_refresh"))
                    })?;
                Ok((update.diff()?, update))
            });
        match result {
            Ok((diff, update)) => {
                self.park_agent_source();
                self.agent.update_review = Some(update);
                self.agent.update_diff = diff;
                self.agent.update_upstream = false;
                self.agent.scroll = 0.0;
                self.agent.error = None;
                self.focus = Focus::Main;
            }
            Err(error) => {
                self.agent.error = Some(mochi_i18n::message(
                    "app.agent_updates.read_diff_failed",
                    &[("error", error.to_string())],
                ))
            }
        }
        self.invalidate_main();
    }

    pub(super) fn on_agent_update_action(&mut self, hit: agent_config::Hit) {
        use agent_config::Hit;
        let Some(review) = self.agent.update_review.clone() else {
            return;
        };
        let Some(root) = self.shell.workspace().map(|ws| ws.root.clone()) else {
            return;
        };
        let service = AgentConfigService::new(root);
        match hit {
            Hit::UpdateBack => {
                self.agent.update_review = None;
                self.agent.scroll = 0.0;
                self.reload_agent_config();
            }
            Hit::UpdatePrevious | Hit::UpdateNext => {
                let len = self.agent.updates.len();
                if len > 0 {
                    let current = self
                        .agent
                        .updates
                        .iter()
                        .position(|u| u.relative_path == review.relative_path)
                        .unwrap_or(0);
                    let next = if hit == Hit::UpdateNext {
                        (current + 1) % len
                    } else {
                        (current + len - 1) % len
                    };
                    self.open_agent_update(next);
                }
            }
            Hit::UpdateDiffMode => {
                let upstream = !self.agent.update_upstream && review.baseline.is_some();
                let result = if upstream {
                    review.upstream_diff().map(|s| s.unwrap_or_default())
                } else {
                    review.diff()
                };
                match result {
                    Ok(diff) => {
                        self.agent.update_diff = diff;
                        self.agent.update_upstream = upstream;
                        self.agent.scroll = 0.0;
                    }
                    Err(error) => {
                        self.agent.error = Some(mochi_i18n::message(
                            "app.agent_updates.read_diff_failed",
                            &[("error", error.to_string())],
                        ))
                    }
                }
            }
            Hit::UpdateApply if self.agent.update_upstream => {
                self.on_agent_update_action(Hit::UpdateDiffMode);
            }
            Hit::UpdateApply | Hit::UpdateSkip => {
                if hit == Hit::UpdateApply
                    && self
                        .agent
                        .source_drafts
                        .get(&review.source_path)
                        .is_some_and(|e| e.dirty)
                {
                    self.agent.error =
                        Some(mochi_i18n::text("app.agent_updates.save_edits_first").into());
                    self.agent.scroll = 0.0;
                    self.invalidate_main();
                    return;
                }
                let result = if hit == Hit::UpdateApply {
                    service.apply_agent_update(&review).map(|backup| {
                        mochi_i18n::message(
                            "app.agent_updates.applied",
                            &[("backup", backup.display().to_string())],
                        )
                    })
                } else {
                    service
                        .skip_agent_update(&review)
                        .map(|_| mochi_i18n::text("app.agent_updates.skipped").to_owned())
                };
                match result {
                    Ok(message) => {
                        self.agent.update_review = None;
                        self.agent.scroll = 0.0;
                        self.state.status_text = message;
                        self.reload_agent_config();
                        self.reload_ai_agents();
                    }
                    Err(error) => {
                        self.agent.error = Some(mochi_i18n::message(
                            "app.agent_updates.apply_failed",
                            &[("error", error.to_string())],
                        ));
                        self.agent.scroll = 0.0;
                    }
                }
            }
            _ => {}
        }
        self.invalidate_main();
    }
}
