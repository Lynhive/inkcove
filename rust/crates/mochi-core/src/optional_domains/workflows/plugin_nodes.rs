//! 插件贡献的工作流节点（`contributes.workflowNodes`）。
//!
//! 工作流引擎位于核心库，插件宿主位于应用层：应用启动插件宿主后为该工作区登记执行器，
//! `plugin` 节点通过该执行器调用插件的 `workflow.node` 服务；在未登记执行器的环境（如命令行、
//! 后台调度器）中会明确报错，禁止静默跳过。
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

/// `(节点 plugin:<插件 id>/<节点 id>, 输入, 节点配置, 运行 id)` → 输出。
pub type Runner = Arc<dyn Fn(&str, &Value, &Value, &str) -> Result<Value, String> + Send + Sync>;

static RUNNERS: RwLock<Vec<(PathBuf, Runner)>> = RwLock::new(Vec::new());

pub fn register(root: &Path, runner: Runner) {
    let mut runners = RUNNERS.write().unwrap_or_else(|e| e.into_inner());
    runners.retain(|(r, _)| r != root);
    runners.push((root.to_path_buf(), runner));
}

pub fn unregister(root: &Path) {
    RUNNERS
        .write()
        .unwrap_or_else(|e| e.into_inner())
        .retain(|(r, _)| r != root);
}

pub fn run(
    root: &Path,
    node: &str,
    input: &Value,
    config: &Value,
    run_id: &str,
) -> Result<Value, String> {
    if node.is_empty() {
        return Err("插件节点需要在配置中选择 node（plugin:<插件 id>/<节点 id>）".into());
    }
    let runner = RUNNERS
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .find(|(r, _)| r == root)
        .map(|(_, runner)| runner.clone())
        .ok_or("插件节点只能在打开该工作区的Inkcove应用中运行（插件宿主未启动）")?;
    runner(node, input, config, run_id)
}
