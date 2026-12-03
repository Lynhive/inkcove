//! `inkcove-plugin`: Inkcove plugin development CLI (SDK).
//!
//! ```text
//! Create & Develop
//!   inkcove-plugin new      <dir> [--template basic|view|ai-agent|service|theme] [--id <id>] [--name <name>]
//!   inkcove-plugin dev      <plugin-dir> [--workspace <dir>] [--trace]     # Headless hot-reload runner
//!   inkcove-plugin run      <plugin-dir> [--workspace <dir>] [--command <id> [--args <json-array>]]
//!                         [--event <name> [--payload <json>]] [--filter <name> --payload <json>]
//!                         [--tool <name> --payload <json>] [--view <id>] [--wait <ms>] [--trace]
//!   inkcove-plugin test     <plugin-dir> [--json]                          # Run test/*.test.json
//!   inkcove-plugin profile  <plugin-dir> [--command <id> | --filter <name> --payload <json>] [--iterations <n>]
//!   inkcove-plugin validate <plugin-dir>
//!   inkcove-plugin doctor   <plugin-dir>                                   # Compatibility, deprecations & permissions
//!   inkcove-plugin migrate  <plugin-dir> [--write]                         # Rewrite deprecated APIs
//!
//! Package & Publish
//!   inkcove-plugin keygen   <publisher> [output.json]                      # Generate Ed25519 publisher key
//!   inkcove-plugin pack     <plugin-dir> [output.inkcove-plugin] [--key <key.json>]
//!   inkcove-plugin verify   <pkg.inkcove-plugin> [--trust <publisher>=<pubkey>]...
//!   inkcove-plugin publish  <pkg.inkcove-plugin> <registry-dir> [--name <registry-name>]
//!   inkcove-plugin package  <plugin-dir> [output.zip]                      # Legacy ZIP bundle
//!
//! Reference
//!   inkcove-plugin audit    <workspace> <plugin-id> [--limit <n>]          # Permission audit log
//!   inkcove-plugin hooks | types | api | completions <bash|powershell>
//! ```
use mochi_plugin_host::{catalog, devtools, PluginHost};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::Duration;

const COMMANDS: &[&str] = &[
    "new",
    "dev",
    "run",
    "test",
    "profile",
    "validate",
    "doctor",
    "migrate",
    "keygen",
    "pack",
    "verify",
    "publish",
    "package",
    "audit",
    "hooks",
    "types",
    "api",
    "completions",
];

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = match run(&args) {
        Ok(code) => code,
        Err(error) => {
            eprintln!("error: {error:#}");
            1
        }
    };
    std::process::exit(code);
}

fn flag(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1).cloned())
}

fn flags(args: &[String], name: &str) -> Vec<String> {
    args.windows(2)
        .filter(|w| w[0] == name)
        .map(|w| w[1].clone())
        .collect()
}

fn has(args: &[String], name: &str) -> bool {
    args.iter().any(|a| a == name)
}

fn positional(args: &[String], index: usize, what: &str) -> anyhow::Result<PathBuf> {
    args.get(index)
        .filter(|a| !a.starts_with("--"))
        .map(PathBuf::from)
        .ok_or_else(|| anyhow::anyhow!("missing {what}"))
}

fn run(args: &[String]) -> anyhow::Result<i32> {
    if args.first().map(String::as_str) == Some("--version") {
        println!("inkcove-plugin {}", env!("CARGO_PKG_VERSION"));
        return Ok(0);
    }
    match args.first().map(String::as_str) {
        Some("new") => {
            let dir = positional(args, 1, "plugin directory")?;
            let template = flag(args, "--template").unwrap_or_else(|| "basic".into());
            let folder = dir
                .file_name()
                .map(|n| n.to_string_lossy().to_ascii_lowercase())
                .unwrap_or_else(|| "my-plugin".into());
            let id = flag(args, "--id").unwrap_or_else(|| format!("local.{folder}"));
            let name = flag(args, "--name").unwrap_or_else(|| folder.clone());
            let files = devtools::scaffold(&dir, &template, &id, &name)?;
            println!("Created {} (template: {template}):", dir.display());
            for file in files {
                println!("  {}", file.strip_prefix(&dir).unwrap_or(&file).display());
            }
            println!(
                "\nNext steps:\n  inkcove-plugin test {0}\n  inkcove-plugin dev {0}",
                dir.display()
            );
            Ok(0)
        }
        Some("validate") => validate(&positional(args, 1, "plugin directory")?).map(|_| 0),
        Some("doctor") => {
            let findings = devtools::doctor(&positional(args, 1, "plugin directory")?);
            let mut errors = 0;
            for f in &findings {
                let mark = match f.level {
                    "error" => {
                        errors += 1;
                        "✗"
                    }
                    "warning" => "⚠",
                    _ => "·",
                };
                println!("{mark} {}", f.message);
            }
            Ok(if errors > 0 { 1 } else { 0 })
        }
        Some("migrate") => {
            let dir = positional(args, 1, "plugin directory")?;
            let write = has(args, "--write");
            let changes = devtools::migrate(&dir, write)?;
            if changes.is_empty() {
                println!("No deprecated API usages found.");
            }
            for (file, count) in changes {
                println!(
                    "{}{file}: {count} occurrence(s)",
                    if write {
                        "updated "
                    } else {
                        "needs migration: "
                    }
                );
            }
            if !write {
                println!("Re-run with --write to apply changes.");
            }
            Ok(0)
        }
        Some("test") => {
            let dir = positional(args, 1, "plugin directory")?;
            let report = devtools::run_tests(&dir)?;
            if has(args, "--json") {
                println!("{}", serde_json::to_string_pretty(&report)?);
            } else {
                for case in &report.cases {
                    println!(
                        "{} {} › {} ({} ms){}",
                        if case.ok { "✓" } else { "✗" },
                        case.file,
                        case.name,
                        case.ms,
                        if case.ok {
                            String::new()
                        } else {
                            format!("\n    {}", case.detail)
                        }
                    );
                }
                let failed = report.cases.iter().filter(|c| !c.ok).count();
                println!("\n{} passed, {failed} failed", report.cases.len() - failed);
                if failed > 0 {
                    for line in &report.logs {
                        println!("  {line}");
                    }
                }
            }
            Ok(if report.passed() { 0 } else { 1 })
        }
        Some("profile") => {
            let dir = positional(args, 1, "plugin directory")?;
            let iterations = flag(args, "--iterations")
                .and_then(|n| n.parse().ok())
                .unwrap_or(50);
            let payload = parse_json(flag(args, "--payload"), json!({}))?;
            let filter = flag(args, "--filter");
            let profile = devtools::profile(
                &dir,
                flag(args, "--command").as_deref(),
                filter.as_deref().map(|f| (f, payload)),
                iterations,
            )?;
            println!("{}", serde_json::to_string_pretty(&profile)?);
            Ok(0)
        }
        Some("package") => {
            let dir = positional(args, 1, "plugin directory")?;
            let manifest = mochi_core::plugins::read_manifest_dir(&dir)?;
            let out = args.get(2).map(PathBuf::from).unwrap_or_else(|| {
                PathBuf::from(format!("{}-{}.zip", manifest.id, manifest.version))
            });
            let scratch = std::env::temp_dir().join("inkcove-plugin-package");
            mochi_core::plugins::PluginService::new(&scratch).package_dir(&dir, &out)?;
            println!("Packaged {}", out.display());
            Ok(0)
        }
        Some("keygen") => {
            let publisher = args
                .get(1)
                .ok_or_else(|| anyhow::anyhow!("missing publisher name"))?;
            let key = mochi_core::plugins::package::PublisherKey::generate(publisher)?;
            let out = args
                .get(2)
                .filter(|a| !a.starts_with("--"))
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(format!("{publisher}.publisher.json")));
            if out.exists() {
                anyhow::bail!(
                    "{} already exists; refusing to overwrite key",
                    out.display()
                );
            }
            std::fs::write(&out, serde_json::to_string_pretty(&key)?)?;
            println!(
                "Generated publisher key {} (keep it secret; never commit to Git)",
                out.display()
            );
            println!("Public key: {}", key.public_key);
            Ok(0)
        }
        Some("pack") => {
            let dir = positional(args, 1, "plugin directory")?;
            let manifest = mochi_core::plugins::read_manifest_dir(&dir)?;
            let out = args
                .get(2)
                .filter(|a| !a.starts_with("--"))
                .map(PathBuf::from)
                .unwrap_or_else(|| {
                    PathBuf::from(format!(
                        "{}-{}.inkcove-plugin",
                        manifest.id, manifest.version
                    ))
                });
            let key = match flag(args, "--key") {
                Some(path) => Some(serde_json::from_str::<
                    mochi_core::plugins::package::PublisherKey,
                >(&std::fs::read_to_string(&path)?)?),
                None => None,
            };
            let inspected = mochi_core::plugins::package::pack(&dir, &out, key.as_ref())?;
            println!(
                "Packed {}: {} file(s), sha256 {}",
                out.display(),
                inspected.files,
                inspected.sha256
            );
            print_signature(&inspected.signature);
            Ok(0)
        }
        Some("verify") => {
            let file = positional(args, 1, "package file")?;
            let mut policy = mochi_core::plugins::package::InstallPolicy::default();
            for entry in flags(args, "--trust") {
                let (publisher, key) = entry
                    .split_once('=')
                    .ok_or_else(|| anyhow::anyhow!("--trust must use <publisher>=<publicKey>"))?;
                policy
                    .trusted_publishers
                    .insert(publisher.into(), key.into());
            }
            let inspected = mochi_core::plugins::package::inspect(&file, &policy)?;
            let m = &inspected.manifest;
            println!(
                "✓ {} {} ({}) checksums valid, {} file(s)",
                m.id, m.version, m.name, inspected.files
            );
            print_signature(&inspected.signature);
            println!(
                "  Permissions: {}",
                if m.permissions.is_empty() {
                    "none".to_owned()
                } else {
                    m.permissions
                        .iter()
                        .map(|p| p.wire())
                        .collect::<Vec<_>>()
                        .join(", ")
                }
            );
            Ok(0)
        }
        Some("publish") => {
            let file = positional(args, 1, "package file")?;
            let registry = positional(args, 2, "registry directory")?;
            let name = flag(args, "--name").unwrap_or_else(|| "Local Plugin Registry".into());
            let entry = mochi_core::plugins::package::publish(&file, &registry, &name)?;
            println!(
                "Published {} {} to {} (index.json updated)",
                entry.id,
                entry.version,
                registry.display()
            );
            Ok(0)
        }
        Some("run") => run_plugin(&positional(args, 1, "plugin directory")?, &args[2..]).map(|_| 0),
        Some("dev") => dev(&positional(args, 1, "plugin directory")?, &args[2..]).map(|_| 0),
        Some("audit") => {
            let workspace = positional(args, 1, "workspace directory")?;
            let id = args
                .get(2)
                .ok_or_else(|| anyhow::anyhow!("missing plugin id"))?;
            let limit = flag(args, "--limit")
                .and_then(|n| n.parse().ok())
                .unwrap_or(100usize);
            let path = mochi_plugin_host::storage::data_dir(&workspace, id).join("audit.jsonl");
            let text = std::fs::read_to_string(&path).unwrap_or_default();
            let lines: Vec<&str> = text.lines().collect();
            if lines.is_empty() {
                println!("No audit entries found for {id}");
            }
            for line in lines.iter().skip(lines.len().saturating_sub(limit)) {
                let entry: Value = serde_json::from_str(line).unwrap_or(Value::Null);
                println!(
                    "{} {} {} {}{}",
                    entry["at"],
                    if entry["ok"] == true { "✓" } else { "✗" },
                    entry["action"].as_str().unwrap_or("?"),
                    entry["detail"],
                    entry["error"]
                        .as_str()
                        .map(|e| format!(" — {e}"))
                        .unwrap_or_default()
                );
            }
            Ok(0)
        }
        Some("hooks") => {
            print!("{}", hooks_markdown());
            Ok(0)
        }
        Some("api") => {
            print!("{}", api_markdown());
            Ok(0)
        }
        Some("types") => {
            print!("{}", mochi_plugin_host::TYPESCRIPT_DECLARATIONS);
            Ok(0)
        }
        Some("completions") => {
            match args.get(1).map(String::as_str) {
                Some("powershell") => println!(
                    "Register-ArgumentCompleter -Native -CommandName inkcove-plugin -ScriptBlock {{\n  param($word, $ast, $cursor)\n  @({}) | Where-Object {{ $_ -like \"$word*\" }} | ForEach-Object {{ [System.Management.Automation.CompletionResult]::new($_, $_, 'ParameterValue', $_) }}\n}}",
                    COMMANDS.iter().map(|c| format!("'{c}'")).collect::<Vec<_>>().join(", ")
                ),
                _ => println!(
                    "complete -W \"{}\" inkcove-plugin",
                    COMMANDS.join(" ")
                ),
            }
            Ok(0)
        }
        _ => {
            println!(
                "Usage: inkcove-plugin <{}> ...\nRun `inkcove-plugin hooks`, `inkcove-plugin api`, or `inkcove-plugin types` for SDK reference.",
                COMMANDS.join("|")
            );
            Ok(0)
        }
    }
}

fn print_signature(state: &mochi_core::plugins::package::SignatureState) {
    match state {
        mochi_core::plugins::package::SignatureState::Unsigned => println!("  Signature: unsigned"),
        mochi_core::plugins::package::SignatureState::Signed {
            publisher,
            public_key,
            trusted,
        } => println!(
            "  Signature: {publisher} (key: {public_key}) — {}",
            if *trusted {
                "trusted"
            } else {
                "not in trusted publishers list"
            }
        ),
    }
}

fn validate(dir: &Path) -> anyhow::Result<()> {
    let manifest = mochi_core::plugins::read_manifest_dir(dir)?;
    println!(
        "✓ manifest.json: {} {} (manifestVersion {})",
        manifest.id, manifest.version, manifest.manifest_version
    );
    if !manifest.is_code() {
        println!("  Declarative plugin; no runtime script to activate.");
        return Ok(());
    }
    let workspace = std::env::temp_dir().join(format!(
        "inkcove-plugin-validate-{}",
        mochi_core::paths::random_base36(8)
    ));
    std::fs::create_dir_all(&workspace)?;
    let host = devtools::headless_host(&workspace, dir, false);
    let id = manifest.id.clone();
    if let Err(error) = devtools::activate_and_wait(&host, &id) {
        print_logs(&host, &id);
        return Err(error);
    }
    println!("✓ Activation succeeded");
    let mut warnings = 0;
    host.with_registry(|r| {
        for command in r.commands.iter().filter(|c| c.plugin == id && !c.dynamic) {
            if !command.registered {
                println!(
                    "  ⚠ Command {} declared in manifest but not registered via inkcove.commands.register",
                    command.id
                );
                warnings += 1;
            }
        }
        for tool in r.ai_tools.iter().filter(|t| t.plugin == id) {
            if !tool.registered {
                println!(
                    "  ⚠ AI tool {} declared in manifest but not registered via inkcove.ai.registerTool",
                    tool.contribution.name
                );
                warnings += 1;
            }
        }
        for service in r.services.iter().filter(|s| s.plugin == id) {
            if !service.registered {
                println!(
                    "  ⚠ Service {}/{} declared in manifest but not registered during activate()",
                    service.service, service.id
                );
                warnings += 1;
            }
        }
    });
    print_logs(&host, &id);
    host.shutdown();
    let _ = std::fs::remove_dir_all(&workspace);
    if warnings == 0 {
        println!("✓ Validation passed");
    } else {
        println!("Validation completed with {warnings} warning(s)");
    }
    Ok(())
}

fn print_logs(host: &PluginHost, id: &str) {
    for line in host.logs(id) {
        println!("  [{:?}] {}", line.level, line.text);
    }
}

fn parse_json(raw: Option<String>, fallback: Value) -> anyhow::Result<Value> {
    match raw {
        Some(raw) => Ok(serde_json::from_str(&raw)?),
        None => Ok(fallback),
    }
}

fn workspace_for(args: &[String], id: &str, purpose: &str) -> anyhow::Result<PathBuf> {
    let workspace = match flag(args, "--workspace") {
        Some(ws) => PathBuf::from(ws),
        None => {
            let ws = std::env::temp_dir().join(format!("inkcove-plugin-{purpose}-{id}"));
            std::fs::create_dir_all(&ws)?;
            ws
        }
    };
    Ok(workspace.canonicalize().unwrap_or(workspace))
}

/// Development server: headless host + file-watching hot reload. Press Ctrl+C to exit.
fn dev(dir: &Path, args: &[String]) -> anyhow::Result<()> {
    let manifest = mochi_core::plugins::read_manifest_dir(dir)?;
    let workspace = workspace_for(args, &manifest.id, "dev")?;
    let host = devtools::headless_host(&workspace, dir, true);
    host.set_trace(has(args, "--trace"));
    if manifest.is_code() {
        if let Err(error) = devtools::activate_and_wait(&host, &manifest.id) {
            println!("✗ {error}");
        } else {
            println!(
                "✓ {} activated; watching files for hot reload (Ctrl+C to stop)",
                manifest.id
            );
        }
    }
    println!("Workspace: {}", workspace.display());
    let mut seen = 0usize;
    let mut revision = 0u64;
    loop {
        std::thread::sleep(Duration::from_millis(200));
        let logs = host.logs(&manifest.id);
        if logs.len() < seen {
            seen = 0;
        }
        for line in logs.iter().skip(seen) {
            println!("[{:?}] {}", line.level, line.text);
        }
        seen = logs.len();
        for line in host.logs("host").iter().rev().take(3).rev() {
            if line.level == mochi_plugin_host::LogLevel::Error {
                println!("[host] {}", line.text);
            }
        }
        for request in host.drain_requests() {
            println!("UI request: {}", serde_json::to_string(&request)?);
        }
        let current = host.revision();
        if current != revision {
            revision = current;
            let state = host.with_registry(|r| r.state(&manifest.id));
            if matches!(state, Some(mochi_plugin_host::PluginState::Inactive)) && manifest.is_code()
            {
                let _ = host.activate(&manifest.id);
            }
        }
    }
}

fn run_plugin(dir: &Path, args: &[String]) -> anyhow::Result<()> {
    let manifest = mochi_core::plugins::read_manifest_dir(dir)?;
    let workspace = workspace_for(args, &manifest.id, "run")?;
    let host = devtools::headless_host(&workspace, dir, false);
    host.set_trace(has(args, "--trace"));
    if let Err(error) = devtools::activate_and_wait(&host, &manifest.id) {
        print_logs(&host, &manifest.id);
        return Err(error);
    }
    let payload = parse_json(flag(args, "--payload"), json!({}))?;
    if let Some(command) = flag(args, "--command") {
        let list = match parse_json(flag(args, "--args"), json!([]))? {
            Value::Array(items) => items,
            other => vec![other],
        };
        match host.execute_command_wait(&command, list, "cli") {
            Ok(value) => println!("Command result: {value}"),
            Err(error) => println!("Command error: {error}"),
        }
    }
    if let Some(event) = flag(args, "--event") {
        host.emit(&event, payload.clone());
        println!("Emitted event: {event}");
    }
    if let Some(filter) = flag(args, "--filter") {
        let outcome = host.filter(&filter, payload.clone());
        println!("Filter result: {}", outcome.payload);
        if let Some((plugin, reason)) = outcome.cancelled {
            println!("Cancelled by {plugin}: {reason}");
        }
        for conflict in outcome.conflicts {
            println!("Field conflict: {conflict}");
        }
    }
    if let Some(tool) = flag(args, "--tool") {
        let full = mochi_core::plugins::ai_tool_name(&manifest.id, &tool);
        match host.call_ai_tool(&full, payload.clone()) {
            Ok(value) => println!("AI tool result: {value}"),
            Err(error) => println!("AI tool error: {error}"),
        }
    }
    if let Some(view) = flag(args, "--view") {
        host.request_view(&manifest.id, &view);
    }
    let wait = flag(args, "--wait")
        .and_then(|w| w.parse().ok())
        .unwrap_or(800);
    std::thread::sleep(Duration::from_millis(wait));
    for request in host.drain_requests() {
        println!("UI request: {}", serde_json::to_string(&request)?);
    }
    host.with_registry(|r| {
        for item in r.status.iter().filter(|s| s.plugin == manifest.id) {
            println!("Status bar: [{}] {}", item.id, item.text);
        }
        for view in r.views.iter().filter(|v| v.plugin == manifest.id) {
            if let Some(tree) = &view.tree {
                println!("View {}: {}", view.contribution.id, tree);
            }
        }
    });
    print_logs(&host, &manifest.id);
    host.shutdown();
    Ok(())
}

fn hooks_markdown() -> String {
    let mut out = String::from(
        "| Hook | Kind | Permission | Cancellable | Stability | Payload | Description |\n| --- | --- | --- | --- | --- | --- | --- |\n",
    );
    for hook in catalog::HOOKS {
        out.push_str(&format!(
            "| `{}` | {} | {} | {} | {} | `{}` | {} |\n",
            hook.name,
            hook.kind.wire(),
            hook.permission.as_ref().map(|p| p.wire()).unwrap_or("—"),
            if hook.cancellable { "yes" } else { "no" },
            hook.stability.label(),
            hook.payload.replace('|', r"\|"),
            hook.description
        ));
    }
    out.push_str(
        "\n| Host Operation | Permission | Allowed in Filter | Stability | Description |\n| --- | --- | --- | --- | --- |\n",
    );
    for op in catalog::OPS {
        out.push_str(&format!(
            "| `{}` | {} | {} | {} | {} |\n",
            op.op,
            op.permission.as_ref().map(|p| p.wire()).unwrap_or("—"),
            if op.blocked_in_filter { "no" } else { "yes" },
            match op.stability {
                catalog::Stability::Proposed(p) => format!("Proposed ({p})"),
                other => other.label().to_owned(),
            },
            op.description
        ));
    }
    out.push_str("\n| Service | Manifest Contribution | Signature | Description |\n| --- | --- | --- | --- |\n");
    for service in catalog::SERVICES {
        out.push_str(&format!(
            "| `{}` | `{}` | `{}` | {} |\n",
            service.name,
            service.contribution,
            service.signature.replace('|', r"\|"),
            service.description
        ));
    }
    out
}

fn api_markdown() -> String {
    use mochi_core::plugins::api;
    let mut out = format!(
        "Plugin API version: {}\n\nExperimental proposals (enabledApiProposals):\n",
        api::API_VERSION
    );
    for p in api::PROPOSALS {
        out.push_str(&format!("- `{}`: {}\n", p.name, p.description));
    }
    out.push_str("\nDeprecations:\n");
    for d in api::DEPRECATIONS {
        out.push_str(&format!(
            "- `{}` → `{}` (deprecated since {}, removed in {}): {}\n",
            d.api, d.replacement, d.since, d.removal, d.note
        ));
    }
    out
}
