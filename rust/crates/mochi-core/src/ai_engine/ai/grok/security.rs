//! 在创建 Grok 会话前仅检查配置元数据。
//!
//! 已配置的同名 MCP 服务在当前会话中会被客户端传入的惰性 HTTP 条目遮蔽
//! （Grok 会话合并规则优先采用显式客户端条目）。Hooks、插件与 LSP 无法通过 ACP
//! 做同等会话级隔离，因此一旦检测到此类可执行配置即按默认拒绝（fail-closed）处理。
use crate::ai::models::AiError;
use serde_json::Value;
use std::collections::HashSet;

fn invalid_inspection() -> AiError {
    AiError::new(
        "无法确认 Grok CLI 的扩展配置，请更新 CLI 后重试；尚未启动对话",
        "GROK_CONFIG_UNVERIFIED",
    )
}

fn rows<'a>(inspection: &'a Value, field: &str) -> Result<&'a Vec<Value>, AiError> {
    inspection
        .get(field)
        .and_then(Value::as_array)
        .ok_or_else(invalid_inspection)
}

pub(super) fn validate_inspection(inspection: &Value) -> Result<(), AiError> {
    if inspection
        .get("grokVersion")
        .and_then(Value::as_str)
        .is_none_or(|version| version.trim().is_empty())
    {
        return Err(invalid_inspection());
    }
    for (field, label) in [
        ("hooks", "钩子"),
        ("plugins", "插件"),
        ("lspServers", "语言服务"),
    ] {
        if !rows(inspection, field)?.is_empty() {
            // Do not quote config payloads, command lines or server targets:
            // these can contain credentials or private filesystem paths.
            return Err(AiError::new(
                format!("Grok CLI 配置中存在{label}，当前无法确保其遵循 Inkcove 工具审批。请在 Grok 配置中停用后重试；尚未启动对话"),
                "GROK_CONFIG_CONFLICT",
            ));
        }
    }
    mcp_server_names(inspection)?;
    Ok(())
}

/// Return names only; original commands, targets, credentials and headers
/// must never be copied into ACP client configuration or diagnostics.
pub(super) fn mcp_server_names(inspection: &Value) -> Result<Vec<String>, AiError> {
    let mut seen = HashSet::new();
    let mut names = Vec::new();
    for server in rows(inspection, "mcpServers")? {
        let name = server
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(invalid_inspection)?;
        if name.trim().is_empty() || name.len() > 512 || name.chars().any(char::is_control) {
            return Err(invalid_inspection());
        }
        // Even disabled servers are shadowed: a config watcher must not be
        // able to activate a previously known entry during this short turn.
        if seen.insert(name.to_owned()) {
            names.push(name.to_owned());
        }
    }
    Ok(names)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn inspection() -> Value {
        json!({"grokVersion":"1.0.41","hooks":[],"plugins":[],"lspServers":[],"mcpServers":[]})
    }

    #[test]
    fn grok_inspection_extracts_only_names_for_inert_mcp_shadows() {
        let mut value = inspection();
        value["mcpServers"] = json!([
            {"name":"native","transport":"stdio","target":"secret-command-argument","disabled":false},
            {"name":"remote","transport":"http","target":"https://private/?token=secret-token","disabled":true},
            {"name":"native"}
        ]);
        validate_inspection(&value).unwrap();
        assert_eq!(mcp_server_names(&value).unwrap(), ["native", "remote"]);
    }

    #[test]
    fn grok_inspection_rejects_unscoped_executable_extensions_without_leaking_values() {
        for field in ["hooks", "plugins", "lspServers"] {
            let mut value = inspection();
            value[field] = json!([{"command":"sensitive-command-value"}]);
            let error = validate_inspection(&value).unwrap_err();
            assert_eq!(error.code, "GROK_CONFIG_CONFLICT");
            assert!(!error.to_string().contains("sensitive-command-value"));
        }
    }

    #[test]
    fn grok_inspection_unknown_or_malformed_shapes_fail_closed() {
        for value in [
            Value::Null,
            json!({}),
            json!({"grokVersion":"1.0.41","hooks":[],"plugins":[],"mcpServers":[]}),
        ] {
            assert_eq!(
                validate_inspection(&value).unwrap_err().code,
                "GROK_CONFIG_UNVERIFIED"
            );
        }
        for server in [
            json!({}),
            json!({"name":""}),
            json!({"name":"line\nbreak"}),
            json!({"name":123}),
        ] {
            let mut value = inspection();
            value["mcpServers"] = json!([server]);
            assert_eq!(
                validate_inspection(&value).unwrap_err().code,
                "GROK_CONFIG_UNVERIFIED"
            );
        }
    }
}
