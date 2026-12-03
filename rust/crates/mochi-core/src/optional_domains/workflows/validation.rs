//! 校验工作流 ID、节点关系、参数和输入数据。
use super::*;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashSet};

pub fn safe_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 80
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c))
}
pub fn fingerprint(flow: &Workflow) -> String {
    let mut executable = flow.clone();
    for n in &mut executable.nodes {
        n.position = Position::default();
        n.label.clear();
    }
    executable.name.clear();
    executable.description.clear();
    Sha256::digest(serde_json::to_vec(&executable).unwrap_or_default())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
pub fn validate(flow: &Workflow) -> Result<Vec<String>> {
    if flow.format != "mochi.workflow" || flow.schema_version != 1 {
        return Err(mochi_i18n::text("core.workflow.validation.format").into());
    }
    if !safe_id(&flow.id) || flow.name.trim().is_empty() || flow.name.len() > 300 {
        return Err(mochi_i18n::text("core.workflow.validation.name").into());
    }
    if flow.nodes.len() < 2
        || flow.nodes.len() > 100
        || flow.edges.len() > 300
        || serde_json::to_vec(flow).map_err(|e| e.to_string())?.len() > 524288
    {
        return Err(mochi_i18n::text("core.workflow.validation.size").into());
    }
    super::scheduler::validate_trigger(&flow.trigger)?;
    if !flow.defaults.is_object() || !flow.input_schema.is_object() {
        return Err(mochi_i18n::text("core.workflow.validation.defaults").into());
    }
    let nodes: BTreeMap<_, _> = flow.nodes.iter().map(|n| (n.id.as_str(), n)).collect();
    if nodes.len() != flow.nodes.len() {
        return Err(mochi_i18n::text("core.workflow.validation.duplicate_node_id").into());
    }
    if flow.nodes.iter().filter(|n| n.kind == "start").count() != 1
        || !flow.nodes.iter().any(|n| n.kind == "end")
    {
        return Err(mochi_i18n::text("core.workflow.validation.start_end_nodes").into());
    }
    for n in &flow.nodes {
        if !safe_id(&n.id) || !catalog::KINDS.contains(&n.kind.as_str()) {
            return Err(mochi_i18n::message(
                "core.workflow.validation.node_kind_or_id",
                &[("id", n.id.clone())],
            ));
        }
        if n.label.len() > 240
            || n.position.x.abs() > 100000.
            || n.position.y.abs() > 100000.
            || !n.position.x.is_finite()
            || !n.position.y.is_finite()
            || !n.inputs.is_object()
            || !n.config.is_object()
        {
            return Err(mochi_i18n::message(
                "core.workflow.validation.node_config",
                &[("id", n.id.clone())],
            ));
        }
        if !["stop", "continue"].contains(&n.on_error.as_str())
            || n.retries > 3
            || !(1000..=300_000).contains(&n.timeout_ms)
        {
            return Err(mochi_i18n::message(
                "core.workflow.validation.node_error_policy",
                &[("id", n.id.clone())],
            ));
        }
        if n.mutates() && n.retries > 0 {
            return Err(mochi_i18n::message(
                "core.workflow.validation.mutating_retry",
                &[("label", n.label.clone())],
            ));
        }
        if ["start", "end", "condition"].contains(&n.kind.as_str()) && n.for_each.is_some() {
            return Err(mochi_i18n::text("core.workflow.validation.for_each_kind").into());
        }
        if ["start", "end"].contains(&n.kind.as_str()) && !n.enabled {
            return Err(mochi_i18n::text("core.workflow.validation.start_end_enabled").into());
        }
        if n.kind == "http"
            && n.config["method"].as_str().is_some_and(|m| m != "GET")
            && n.retries > 0
        {
            return Err(mochi_i18n::text("core.workflow.validation.non_get_retry").into());
        }
        if n.kind == "script"
            && n.config["code"].as_str().is_some_and(|code| {
                code.contains("{{ $") || code.starts_with("$nodes.") || code.starts_with("$input.")
            })
        {
            return Err(mochi_i18n::text("core.workflow.validation.script_variables").into());
        }
    }
    let mut ids = HashSet::new();
    for e in &flow.edges {
        if !safe_id(&e.id)
            || !ids.insert(&e.id)
            || !nodes.contains_key(e.source.as_str())
            || !nodes.contains_key(e.target.as_str())
            || e.source == e.target
        {
            return Err(mochi_i18n::message(
                "core.workflow.validation.edge",
                &[("id", e.id.clone())],
            ));
        }
        if nodes[e.target.as_str()].kind == "start" || nodes[e.source.as_str()].kind == "end" {
            return Err(mochi_i18n::text("core.workflow.validation.start_end_edges").into());
        }
        if nodes[e.source.as_str()].kind == "condition" {
            if !matches!(e.source_handle.as_deref(), Some("true" | "false")) {
                return Err(mochi_i18n::text("core.workflow.validation.condition_branch").into());
            }
        } else if e.source_handle.is_some() {
            return Err(mochi_i18n::text("core.workflow.validation.branch_kind").into());
        }
    }
    let mut order = Vec::new();
    let mut seen = HashSet::new();
    while order.len() < nodes.len() {
        let next = flow.nodes.iter().find(|n| {
            !seen.contains(&n.id)
                && flow
                    .edges
                    .iter()
                    .filter(|e| e.target == n.id)
                    .all(|e| seen.contains(&e.source))
        });
        let n = next.ok_or(mochi_i18n::text("core.workflow.validation.cycle"))?;
        if n.kind != "start" && !flow.edges.iter().any(|e| e.target == n.id) {
            return Err(mochi_i18n::message(
                "core.workflow.validation.node_unreachable",
                &[("label", n.label.clone())],
            ));
        }
        let mut ancestors = HashSet::new();
        fn collect(id: &str, edges: &[Edge], out: &mut HashSet<String>) {
            for e in edges.iter().filter(|e| e.target == id) {
                if out.insert(e.source.clone()) {
                    collect(&e.source, edges, out);
                }
            }
        }
        collect(&n.id, &flow.edges, &mut ancestors);
        let mut refs = references::expressions(&n.inputs);
        if let Some(expr) = &n.for_each {
            refs.push(expr.clone());
        }
        for expr in refs {
            let p: Vec<_> = expr.split('.').collect();
            match p[0] {
                "$input" | "$run" => {}
                "$item" if n.for_each.is_some() => {}
                "$nodes" if p.len() >= 3 && ancestors.contains(p[1]) && p[2] == "output" => {}
                _ => {
                    return Err(mochi_i18n::message(
                        "core.workflow.validation.invalid_reference",
                        &[("label", n.label.clone()), ("expression", expr)],
                    ))
                }
            }
        }
        seen.insert(n.id.clone());
        order.push(n.id.clone());
    }
    Ok(order)
}

pub fn validate_input(value: &Value, schema: &Value) -> Result<()> {
    if let Some(kind) = schema["type"].as_str() {
        let ok = match kind {
            "object" => value.is_object(),
            "array" => value.is_array(),
            "string" => value.is_string(),
            "boolean" => value.is_boolean(),
            "number" => value.is_number(),
            "integer" => value.is_i64() || value.is_u64(),
            "null" => value.is_null(),
            _ => false,
        };
        if !ok {
            return Err(mochi_i18n::message(
                "core.workflow.validation.input_type",
                &[("kind", kind.to_owned())],
            ));
        }
    }
    if let Some(required) = schema["required"].as_array() {
        for key in required {
            if value
                .get(
                    key.as_str()
                        .ok_or(mochi_i18n::text("core.workflow.validation.required_schema"))?,
                )
                .is_none()
            {
                return Err(mochi_i18n::message(
                    "core.workflow.validation.required_input",
                    &[("key", key.to_string())],
                ));
            }
        }
    }
    if let Some(props) = schema["properties"].as_object() {
        for (k, s) in props {
            if let Some(v) = value.get(k) {
                validate_input(v, s).map_err(|error| {
                    mochi_i18n::message(
                        "core.workflow.validation.property_input",
                        &[("key", k.clone()), ("error", error.to_string())],
                    )
                })?;
            }
        }
    }
    if let Some(items) = value.as_array() {
        if schema.get("items").is_some() {
            for v in items {
                validate_input(v, &schema["items"])?;
            }
        }
    }
    Ok(())
}
