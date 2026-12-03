//! AI 读取或修改文档后，按用户启用的规则把文档自动挂载到对应的回复或会话。
use super::*;
use mochi_core::ai::auto_attach::{self, AttachmentType};
use mochi_core::ai::document_mounts::{AiDocumentMountService, CreateMountInput, MountScope};

impl App {
    fn ai_auto_attach_enabled() -> Vec<AttachmentType> {
        let mut enabled = Vec::new();
        if crate::ui::settings_values::boolean("ai.autoAttachReferences", false) {
            enabled.push(AttachmentType::Reference);
        }
        if crate::ui::settings_values::boolean("ai.autoAttachModifications", false) {
            enabled.push(AttachmentType::Modification);
        }
        enabled
    }

    /// 一次运行结束后：从工具往返中找出引用 / 修改过的文档并挂载到这条回复。
    pub(super) fn ai_auto_attach_run(
        &mut self,
        transcript: &[mochi_core::ai::models::AiMessage],
        reply_index: usize,
    ) {
        let enabled = Self::ai_auto_attach_enabled();
        if enabled.is_empty() {
            return;
        }
        let Some(root) = self.shell.workspace().map(|ws| ws.root.clone()) else {
            return;
        };
        let documents = auto_attach::collect(transcript, &root, &enabled);
        let message_id = self
            .ai
            .panel
            .active
            .as_ref()
            .and_then(|c| c.messages.get(reply_index))
            .and_then(|m| m.id().map(str::to_owned));
        self.ai_auto_attach(message_id, documents);
    }

    /// 经用户确认并写入的编辑提案同样记为「修改」。
    pub(super) fn ai_auto_attach_modified(&mut self, message_id: Option<String>, path: &Path) {
        if !Self::ai_auto_attach_enabled().contains(&AttachmentType::Modification) {
            return;
        }
        let Some(root) = self.shell.workspace().map(|ws| ws.root.clone()) else {
            return;
        };
        let Some(path) = auto_attach::resolve_document(&root, &path.to_string_lossy()) else {
            return;
        };
        self.ai_auto_attach(message_id, vec![(path, AttachmentType::Modification)]);
    }

    fn ai_auto_attach(
        &mut self,
        message_id: Option<String>,
        documents: Vec<(PathBuf, AttachmentType)>,
    ) {
        if documents.is_empty() {
            return;
        }
        let Some(root) = self.shell.workspace().map(|ws| ws.root.clone()) else {
            return;
        };
        let Some(session) = self.ai.panel.active.as_ref() else {
            return;
        };
        let session_level = crate::ui::settings_values::text("ai.autoAttachTarget", "message")
            == "session"
            || message_id.is_none();
        let inputs = documents
            .into_iter()
            .map(|(path, kind)| {
                (
                    CreateMountInput {
                        session_id: session.id.clone(),
                        scope: if session_level {
                            MountScope::Session
                        } else {
                            MountScope::Message
                        },
                        message_id: if session_level {
                            None
                        } else {
                            message_id.clone()
                        },
                        user_message_id: None,
                        document_path: path
                            .to_string_lossy()
                            .replace(std::path::MAIN_SEPARATOR, "/"),
                        session_title: session.title.clone(),
                        snippet: String::new(),
                        created_at: None,
                    },
                    kind,
                )
            })
            .collect::<Vec<_>>();
        match AiDocumentMountService::new(&root).add_typed_mounts(inputs) {
            Ok(changed) if !changed.is_empty() => {
                self.refresh_right_panel();
                self.state.status_text = mochi_i18n::message(
                    "app.ai.auto_attached",
                    &[("count", changed.len().to_string())],
                );
            }
            Ok(_) => {}
            Err(error) => {
                self.show_global_error_in(
                    crate::ui::notifications::Category::Assistant,
                    mochi_i18n::message(
                        "app.ai.auto_attach_failed",
                        &[("error", error.to_string())],
                    ),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai_runtime::{RunEvent, RunHandle};
    use mochi_core::ai::models::{AiMessage, AiToolCall, AiToolFunction};
    use mochi_core::app_settings::SettingValue;

    fn call(id: &str, name: &str, path: &str) -> AiMessage {
        let mut message = AiMessage::new("assistant", "");
        message.tool_calls = Some(vec![AiToolCall {
            id: id.into(),
            function: AiToolFunction {
                name: name.into(),
                arguments: serde_json::json!({ "path": path }).to_string(),
            },
            ..Default::default()
        }]);
        message
    }
    fn result(id: &str) -> AiMessage {
        let mut message = AiMessage::new("tool", r#"{"ok":true}"#);
        message.tool_call_id = Some(id.into());
        message
    }

    fn run(app: &mut App, transcript: Vec<AiMessage>) {
        app.ai.panel.streaming = Some(crate::ui::assistant::Streaming::default());
        let (tx, rx) = std::sync::mpsc::channel();
        app.ai.run = Some(RunHandle {
            rx,
            cancel: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        });
        tx.send(RunEvent::Done {
            content: "完成".into(),
            transcript,
            trace: Vec::new(),
            // An error finish avoids starting network title jobs in the test.
            finish_reason: "error".into(),
            usage: serde_json::json!({}),
            usage_source: "provider".into(),
        })
        .unwrap();
        app.take_ai_events();
    }

    #[test]
    fn enabled_rules_attach_referenced_and_modified_documents_to_the_reply() {
        // SAFETY: 为当前线程幂等初始化 COM 套间，传入空保留指针符合 Win32 契约。
        let _com = mochi_platform::com::ComGuard::sta().ok();
        let root_dir = tempfile::tempdir().unwrap();
        let root = root_dir.path().to_path_buf();
        {
            let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
                root.join("settings.json"),
            ))))
            .unwrap();
            app.shell.open_workspace(&root, || {}).unwrap();
            app.ai_session_service().unwrap().initialize().unwrap();
            app.ai_new_session();
            app.ai
                .panel
                .active
                .as_mut()
                .unwrap()
                .messages
                .push(AiStoredMessage::new("user", "整理笔记"));
            assert!(app.ai_persist_active());
            for name in ["read.md", "edit.md"] {
                std::fs::write(root.join(name), "x").unwrap();
            }
            let transcript = vec![
                call("1", "file_read", "read.md"),
                result("1"),
                call("2", "file_write", "edit.md"),
                result("2"),
            ];
            let service = AiDocumentMountService::new(&root);

            // Rules are off by default: nothing is attached.
            run(&mut app, transcript.clone());
            assert!(service.load().mounts.is_empty());

            crate::ui::settings_values::override_for_preview(&[
                ("ai.autoAttachReferences", SettingValue::Bool(true)),
                ("ai.autoAttachModifications", SettingValue::Bool(true)),
            ]);
            run(&mut app, transcript.clone());
            let mounts = service.load().mounts;
            let reply = app
                .ai
                .panel
                .active
                .as_ref()
                .unwrap()
                .messages
                .iter()
                .rev()
                .find(|m| m.role() == "assistant" && !m.is_hidden())
                .and_then(|m| m.id().map(str::to_owned))
                .unwrap();
            assert_eq!(mounts.len(), 2);
            for (name, kind) in [
                ("read.md", AttachmentType::Reference),
                ("edit.md", AttachmentType::Modification),
            ] {
                let mount = mounts
                    .iter()
                    .find(|m| m.document_relative_path().ends_with(name))
                    .unwrap();
                assert_eq!(mount.attachment_type(), Some(kind));
                assert_eq!(mount.scope(), MountScope::Message);
                assert_eq!(mount.message_id(), Some(reply.as_str()));
            }

            // Session target attaches once per session, never duplicating.
            crate::ui::settings_values::override_for_preview(&[(
                "ai.autoAttachTarget",
                SettingValue::Text("session".into()),
            )]);
            run(&mut app, transcript.clone());
            run(&mut app, transcript);
            let session_mounts = service
                .load()
                .mounts
                .into_iter()
                .filter(|m| m.scope() == MountScope::Session)
                .count();
            assert_eq!(session_mounts, 2);
            crate::ui::settings_values::reset();
        }
    }
}
