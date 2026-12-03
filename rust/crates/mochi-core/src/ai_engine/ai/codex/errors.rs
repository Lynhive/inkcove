use crate::ai::models::AiError;
use serde_json::Value;

/// Converts the structured error attached to an app-server turn into a safe,
/// actionable message. The server's free-form message can contain prompt text
/// or local paths, so it is deliberately never copied into Inkcove's error.
pub(super) fn turn_error(error: &Value) -> AiError {
    let Some(info) = error.get("codexErrorInfo") else {
        return unknown_turn_error();
    };

    match info {
        Value::String(kind) => string_error(kind),
        Value::Object(variants) if variants.len() == 1 => {
            let Some((kind, details)) = variants.iter().next() else {
                return unknown_turn_error();
            };
            object_error(kind, details)
        }
        _ => unknown_turn_error(),
    }
}

fn string_error(kind: &str) -> AiError {
    match kind {
        "contextWindowExceeded" => AiError::new(
            mochi_i18n::text("core.ai.codex.error.context_overflow"),
            "CONTEXT_OVERFLOW",
        ),
        "sessionBudgetExceeded" => AiError::new(
            mochi_i18n::text("core.ai.codex.error.session_budget"),
            "CODEX_SESSION_BUDGET_EXCEEDED",
        ),
        "usageLimitExceeded" => AiError::new(
            mochi_i18n::text("core.ai.codex.error.usage_limit"),
            "CODEX_USAGE_LIMIT_EXCEEDED",
        ),
        "rateLimitExceeded" => AiError::new(
            mochi_i18n::text("core.ai.codex.error.rate_limit"),
            "RATE_LIMIT",
        ),
        "flexUnavailable" => AiError::new(
            mochi_i18n::text("core.ai.codex.error.flex_unavailable"),
            "CODEX_FLEX_UNAVAILABLE",
        ),
        "serverOverloaded" => AiError::new(
            mochi_i18n::text("core.ai.codex.error.server_overloaded"),
            "CODEX_SERVER_OVERLOADED",
        ),
        "cyberPolicy" | "misalignmentPolicyViolation" => AiError::new(
            mochi_i18n::text("core.ai.codex.error.policy_rejected"),
            "CODEX_POLICY_REJECTED",
        ),
        "tooManyDenials" => AiError::new(
            mochi_i18n::text("core.ai.codex.error.too_many_denials"),
            "CODEX_TOO_MANY_DENIALS",
        ),
        "internalServerError" => AiError::new(
            mochi_i18n::text("core.ai.codex.error.internal"),
            "CODEX_INTERNAL_ERROR",
        ),
        "unauthorized" => AiError::new(
            mochi_i18n::text("core.ai.codex.error.auth_required"),
            "AUTH_REQUIRED",
        ),
        "badRequest" => AiError::new(
            mochi_i18n::text("core.ai.codex.error.bad_request"),
            "CODEX_BAD_REQUEST",
        ),
        "threadRollbackFailed" => AiError::new(
            mochi_i18n::text("core.ai.codex.error.rollback_failed"),
            "CODEX_THREAD_ROLLBACK_FAILED",
        ),
        "sandboxError" => AiError::new(
            mochi_i18n::text("core.ai.codex.error.sandbox_failed"),
            "CODEX_SANDBOX_ERROR",
        ),
        "other" => unknown_turn_error(),
        _ => unknown_turn_error(),
    }
}

fn object_error(kind: &str, details: &Value) -> AiError {
    match kind {
        "httpConnectionFailed" => http_failure(
            details,
            mochi_i18n::text("core.ai.codex.operation.connect_service"),
        ),
        "responseStreamConnectionFailed" => http_failure(
            details,
            mochi_i18n::text("core.ai.codex.operation.connect_stream"),
        ),
        "responseStreamDisconnected" => http_failure(
            details,
            mochi_i18n::text("core.ai.codex.operation.receive_stream"),
        ),
        "responseTooManyFailedAttempts" => http_failure(
            details,
            mochi_i18n::text("core.ai.codex.operation.receive_after_retries"),
        ),
        "activeTurnNotSteerable" => AiError::new(
            mochi_i18n::text("core.ai.codex.error.turn_not_steerable"),
            "CODEX_TURN_NOT_STEERABLE",
        ),
        _ => unknown_turn_error(),
    }
}

fn http_failure(details: &Value, operation: &str) -> AiError {
    let status = details
        .get("httpStatusCode")
        .and_then(Value::as_u64)
        .and_then(|value| u16::try_from(value).ok());

    let (message, code) = match status {
        Some(401 | 403) => (
            mochi_i18n::text("core.ai.codex.error.auth_required").to_owned(),
            "AUTH_REQUIRED",
        ),
        Some(429) => (
            mochi_i18n::text("core.ai.codex.error.rate_limit_detail").to_owned(),
            "RATE_LIMIT",
        ),
        Some(status @ 500..=599) => (
            mochi_i18n::message(
                "core.ai.codex.error.http_server",
                &[
                    ("operation", operation.to_owned()),
                    ("status", status.to_string()),
                ],
            ),
            "NETWORK_ERROR",
        ),
        Some(status) => (
            mochi_i18n::message(
                "core.ai.codex.error.http_rejected",
                &[
                    ("operation", operation.to_owned()),
                    ("status", status.to_string()),
                ],
            ),
            "CODEX_HTTP_ERROR",
        ),
        None => (
            mochi_i18n::message(
                "core.ai.codex.error.network",
                &[("operation", operation.to_owned())],
            ),
            "NETWORK_ERROR",
        ),
    };

    AiError {
        message,
        code: code.into(),
        status_code: status,
    }
}

fn unknown_turn_error() -> AiError {
    AiError::new(
        mochi_i18n::text("core.ai.codex.error.generic"),
        "CODEX_TURN_FAILED",
    )
}

#[cfg(test)]
mod tests {
    use super::turn_error;
    use serde_json::json;

    #[test]
    fn maps_usage_limit_without_echoing_server_message() {
        let error = turn_error(&json!({
            "message": "private prompt and local path",
            "codexErrorInfo": "usageLimitExceeded"
        }));

        assert_eq!(error.code, "CODEX_USAGE_LIMIT_EXCEEDED");
        assert!(error.message.contains("用量"));
        assert!(!error.message.contains("private prompt"));
        assert!(!error.message.contains("local path"));
    }

    #[test]
    fn maps_context_window_limit_to_existing_context_error_code() {
        let error = turn_error(&json!({
            "codexErrorInfo": "contextWindowExceeded"
        }));

        assert_eq!(error.code, "CONTEXT_OVERFLOW");
        assert!(error.message.contains("新建对话"));
    }

    #[test]
    fn maps_http_connection_object_and_preserves_only_status_code() {
        let error = turn_error(&json!({
            "message": "sensitive request content",
            "codexErrorInfo": {
                "httpConnectionFailed": { "httpStatusCode": 503 }
            }
        }));

        assert_eq!(error.code, "NETWORK_ERROR");
        assert_eq!(error.status_code, Some(503));
        assert!(error.message.contains("HTTP 503"));
        assert!(!error.message.contains("sensitive request content"));
    }

    #[test]
    fn maps_http_auth_and_rate_limit_statuses_actionably() {
        let unauthorized = turn_error(&json!({
            "codexErrorInfo": {
                "httpConnectionFailed": { "httpStatusCode": 401 }
            }
        }));
        assert_eq!(unauthorized.code, "AUTH_REQUIRED");
        assert!(unauthorized.message.contains("codex login"));

        let limited = turn_error(&json!({
            "codexErrorInfo": {
                "responseStreamDisconnected": { "httpStatusCode": 429 }
            }
        }));
        assert_eq!(limited.code, "RATE_LIMIT");
        assert_eq!(limited.status_code, Some(429));
    }

    #[test]
    fn unknown_or_malformed_error_info_uses_safe_fallback() {
        for error in [
            json!({"message": "do not echo", "codexErrorInfo": "newFutureVariant"}),
            json!({"message": "do not echo", "codexErrorInfo": {"unknown": {}}}),
            json!({"message": "do not echo", "codexErrorInfo": ["malformed"]}),
            json!({"message": "do not echo"}),
        ] {
            let mapped = turn_error(&error);
            assert_eq!(mapped.code, "CODEX_TURN_FAILED");
            assert!(!mapped.message.contains("do not echo"));
        }
    }
}
