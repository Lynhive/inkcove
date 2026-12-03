use super::{CodexModel, CodexStatus};
use crate::ai::cli_common::RpcDialect;
pub(super) use crate::ai::cli_common::{CliRpcPeer as RpcPeer, CliTransport as Transport};
use crate::ai::models::AiError;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;

const CODEX_DIALECT: RpcDialect = RpcDialect {
    provider_name: "Codex",
    rpc_error_code: "CODEX_RPC_ERROR",
    protocol_error_code: "CODEX_PROTOCOL_ERROR",
    include_jsonrpc_version: false,
};

pub(super) fn new_peer<T: Transport>(transport: T) -> RpcPeer<T> {
    RpcPeer::new(transport, CODEX_DIALECT)
}

pub(super) fn initialize<T: Transport>(
    peer: &mut RpcPeer<T>,
    cancellation: &Arc<AtomicBool>,
    timeout: Duration,
) -> Result<(), AiError> {
    peer.request_with(
        "initialize",
        json!({
            "clientInfo": {
                "name": "inkcove",
                "title": "Inkcove AI",
                "version": env!("CARGO_PKG_VERSION")
            },
            "capabilities": {"experimentalApi": true}
        }),
        cancellation,
        timeout,
        reject_unsolicited,
    )?;
    peer.notify("initialized", json!({}))
}

pub(super) fn read_status<T: Transport>(
    peer: &mut RpcPeer<T>,
    cancellation: &Arc<AtomicBool>,
    timeout: Duration,
) -> Result<CodexStatus, AiError> {
    let account = peer.request_with(
        "account/read",
        json!({"refreshToken": false}),
        cancellation,
        timeout,
        reject_unsolicited,
    )?;
    let account = account.get("account");
    let logged_in = account
        .and_then(|account| account.get("type"))
        .and_then(Value::as_str)
        == Some("chatgpt");
    let plan_type = account
        .and_then(|account| account.get("planType"))
        .and_then(Value::as_str)
        .map(str::to_owned);

    let models = if logged_in {
        list_models(peer, cancellation, timeout)?
    } else {
        Vec::new()
    };

    Ok(CodexStatus {
        logged_in,
        plan_type,
        models,
    })
}

pub(super) fn list_models<T: Transport>(
    peer: &mut RpcPeer<T>,
    cancellation: &Arc<AtomicBool>,
    timeout: Duration,
) -> Result<Vec<CodexModel>, AiError> {
    let mut models = Vec::new();
    let mut cursor: Option<String> = None;
    let mut seen_cursors = HashSet::new();

    for _ in 0..256 {
        let mut params = json!({"limit": 100, "includeHidden": false});
        if let Some(value) = cursor.as_deref() {
            params["cursor"] = json!(value);
        }
        let page = peer.request_with(
            "model/list",
            params,
            cancellation,
            timeout,
            reject_unsolicited,
        )?;
        let (mut page_models, next_cursor) = parse_model_page(&page)?;
        models.append(&mut page_models);

        let Some(next_cursor) = next_cursor else {
            return Ok(models);
        };
        if next_cursor.trim().is_empty() || !seen_cursors.insert(next_cursor.clone()) {
            return Err(AiError::new(
                "Codex 模型列表分页游标重复",
                "CODEX_PROTOCOL_ERROR",
            ));
        }
        cursor = Some(next_cursor);
    }

    Err(AiError::new(
        "Codex 模型列表分页超过安全上限",
        "CODEX_PROTOCOL_ERROR",
    ))
}

fn parse_model_page(page: &Value) -> Result<(Vec<CodexModel>, Option<String>), AiError> {
    let entries = page
        .get("data")
        .and_then(Value::as_array)
        .ok_or_else(|| AiError::new("Codex model/list 响应缺少模型目录", "CODEX_PROTOCOL_ERROR"))?;

    let models = entries.iter().filter_map(parse_model).collect::<Vec<_>>();
    let next_cursor = page
        .get("nextCursor")
        .and_then(Value::as_str)
        .map(str::to_owned);
    Ok((models, next_cursor))
}

fn parse_model(value: &Value) -> Option<CodexModel> {
    if value.get("hidden").and_then(Value::as_bool) == Some(true) {
        return None;
    }
    let id = value.get("id")?.as_str()?.trim();
    if id.is_empty() {
        return None;
    }

    // A model that explicitly lacks text input cannot serve Inkcove chat.
    if let Some(modalities) = value.get("inputModalities").and_then(Value::as_array) {
        if !modalities
            .iter()
            .any(|modality| modality.as_str() == Some("text"))
        {
            return None;
        }
    }

    let display_name = value
        .get("displayName")
        .and_then(Value::as_str)
        .filter(|name| !name.trim().is_empty())
        .unwrap_or(id)
        .to_owned();
    let default_reasoning_effort = value
        .get("defaultReasoningEffort")
        .and_then(Value::as_str)?
        .to_owned();
    let supported_reasoning_efforts = value
        .get("supportedReasoningEfforts")
        .and_then(Value::as_array)?
        .iter()
        .filter_map(|option| option.get("reasoningEffort")?.as_str())
        .map(str::to_owned)
        .collect::<Vec<_>>();

    let mut supported_service_tiers = value
        .get("serviceTiers")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|tier| tier.get("id")?.as_str())
        .map(str::to_owned)
        .collect::<Vec<_>>();
    if supported_service_tiers.is_empty() {
        // Older CLI catalogs exposed this deprecated string list.
        supported_service_tiers = value
            .get("additionalSpeedTiers")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect();
    }

    Some(CodexModel {
        id: id.to_owned(),
        display_name,
        default_reasoning_effort,
        supported_reasoning_efforts,
        supported_service_tiers,
        is_default: value
            .get("isDefault")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    })
}

/// Reject any app-server initiated request other than a dynamic tool callback.
/// Callers provide that callback separately, then use this for all other
/// methods. No request is allowed to widen Inkcove's tool permissions.
pub(super) fn reject_unsolicited<T: Transport>(
    peer: &mut RpcPeer<T>,
    message: Value,
) -> Result<(), AiError> {
    let Some(id) = message.get("id").filter(|id| !id.is_null()).cloned() else {
        return Ok(());
    };
    let Some(method) = message.get("method").and_then(Value::as_str) else {
        // A response not matching the outstanding request is harmlessly
        // ignored; never answer a JSON-RPC response with another response.
        return Ok(());
    };
    match method {
        "item/commandExecution/requestApproval" | "execCommandApproval" => {
            peer.respond(id, json!({"decision": "cancel"}))
        }
        "item/fileChange/requestApproval" | "applyPatchApproval" => {
            peer.respond(id, json!({"decision": "cancel"}))
        }
        "item/permissions/requestApproval" => peer.respond(
            id,
            json!({
                "permissions": {
                    "fileSystem": {"entries": []},
                    "network": {"enabled": false}
                }
            }),
        ),
        "mcpServer/elicitation/request" => {
            peer.respond(id, json!({"action": "decline", "content": null}))
        }
        "item/tool/requestUserInput" => peer.respond(id, json!({"answers": {}})),
        _ => peer.respond_error(id, -32601, "Request is disabled by Inkcove"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use std::time::Instant;

    #[test]
    fn model_parser_uses_catalog_effort_tiers_defaults_and_hides_ineligible_models() {
        let page = json!({
            "data": [
                {
                    "id": "gpt-demo",
                    "displayName": "GPT Demo",
                    "hidden": false,
                    "defaultReasoningEffort": "medium",
                    "supportedReasoningEfforts": [
                        {"reasoningEffort": "low", "description": "Fast"},
                        {"reasoningEffort": "medium", "description": "Balanced"}
                    ],
                    "serviceTiers": [
                        {"id": "standard", "name": "Standard", "description": "Default"},
                        {"id": "fast", "name": "Fast", "description": "Faster"}
                    ],
                    "inputModalities": ["text", "image"],
                    "isDefault": true
                },
                {
                    "id": "hidden-demo",
                    "hidden": true,
                    "defaultReasoningEffort": "low",
                    "supportedReasoningEfforts": [],
                    "isDefault": false
                },
                {
                    "id": "audio-only",
                    "hidden": false,
                    "defaultReasoningEffort": "low",
                    "supportedReasoningEfforts": [],
                    "inputModalities": ["audio"],
                    "isDefault": false
                }
            ],
            "nextCursor": "page-2"
        });

        let (models, cursor) = parse_model_page(&page).unwrap();
        assert_eq!(cursor.as_deref(), Some("page-2"));
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].id, "gpt-demo");
        assert_eq!(models[0].display_name, "GPT Demo");
        assert_eq!(models[0].default_reasoning_effort, "medium");
        assert_eq!(models[0].supported_reasoning_efforts, ["low", "medium"]);
        assert_eq!(models[0].supported_service_tiers, ["standard", "fast"]);
        assert!(models[0].is_default);
    }

    struct FakeTransport {
        incoming: std::collections::VecDeque<Value>,
        sent: Vec<Value>,
    }

    impl Transport for FakeTransport {
        fn send(&mut self, message: &Value) -> Result<(), AiError> {
            self.sent.push(message.clone());
            Ok(())
        }

        fn receive(
            &mut self,
            cancellation: &AtomicBool,
            _deadline: Instant,
        ) -> Result<Value, AiError> {
            if cancellation.load(std::sync::atomic::Ordering::Relaxed) {
                return Err(AiError::new("请求已取消", "CANCELLED"));
            }
            self.incoming
                .pop_front()
                .ok_or_else(|| AiError::new("fake transport exhausted", "TEST_ERROR"))
        }
    }

    #[test]
    fn rpc_keeps_interleaved_notifications_and_responds_to_server_requests() {
        let transport = FakeTransport {
            incoming: [
                json!({"method": "item/agentMessage/delta", "params": {"delta": "hi"}}),
                json!({"id": 1, "method": "item/fileChange/requestApproval", "params": {}}),
                json!({"id": 1, "result": {"ok": true}}),
            ]
            .into(),
            sent: Vec::new(),
        };
        let mut peer = new_peer(transport);
        let cancellation = Arc::new(AtomicBool::new(false));
        let mut unsolicited = Vec::new();
        let result = peer
            .request_with(
                "initialize",
                json!({}),
                &cancellation,
                Duration::from_secs(1),
                |peer, message| {
                    if message.get("id").is_some() {
                        reject_unsolicited(peer, message)
                    } else {
                        unsolicited.push(message);
                        Ok(())
                    }
                },
            )
            .unwrap();

        assert_eq!(result, json!({"ok": true}));
        assert_eq!(unsolicited.len(), 1);
        assert_eq!(peer.transport().sent[0]["method"], "initialize");
        assert_eq!(peer.transport().sent[1]["result"]["decision"], "cancel");
        assert_eq!(peer.transport().sent[1]["id"], 1);
    }

    #[test]
    fn cancelled_rpc_returns_cancelled_without_waiting_for_a_response() {
        let transport = FakeTransport {
            incoming: VecDeque::new(),
            sent: Vec::new(),
        };
        let mut peer = new_peer(transport);
        let cancellation = Arc::new(AtomicBool::new(true));
        let error = peer
            .request_with(
                "account/read",
                json!({}),
                &cancellation,
                Duration::from_secs(1),
                reject_unsolicited,
            )
            .unwrap_err();
        assert_eq!(error.code, "CANCELLED");
    }
}
