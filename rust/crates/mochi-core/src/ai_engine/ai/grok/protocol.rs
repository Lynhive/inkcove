use crate::ai::cli_common::RpcDialect;
pub(super) use crate::ai::cli_common::{CliRpcPeer as RpcPeer, CliTransport as Transport};
use crate::ai::models::AiError;
use serde_json::{json, Value};

pub(super) const MOCHI_MCP_REQUEST: &str = "inkcove/mcp/request";

const GROK_DIALECT: RpcDialect = RpcDialect {
    provider_name: "Grok",
    rpc_error_code: "GROK_RPC_ERROR",
    protocol_error_code: "GROK_PROTOCOL_ERROR",
    include_jsonrpc_version: true,
};

pub(super) fn new_peer<T: Transport>(transport: T) -> RpcPeer<T> {
    RpcPeer::new(transport, GROK_DIALECT)
}

pub(super) fn reject_unsolicited<T: Transport>(
    peer: &mut RpcPeer<T>,
    message: Value,
) -> Result<(), AiError> {
    if let Some(id) = message.get("id").filter(|id| !id.is_null()).cloned() {
        let method = message
            .get("method")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if method == "session/request_permission" {
            peer.respond(id, json!({"outcome":{"outcome":"cancelled"}}))?;
        } else {
            peer.respond_error(id, -32601, "Inkcove does not support this ACP request")?;
        }
    }
    Ok(())
}
