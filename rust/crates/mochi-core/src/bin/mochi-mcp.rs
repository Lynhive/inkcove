//! Inkcove MCP Server 命令行入口（基于 stdio 的 JSON-RPC 2.0）。
use std::path::PathBuf;

fn main() -> anyhow::Result<()> {
    if std::env::args().nth(1).as_deref() == Some("--version") {
        println!("inkcove-mcp {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    let mut args = std::env::args().skip(1);
    let mut workspace = std::env::var_os("INKCOVE_WORKSPACE")
        .or_else(|| std::env::var_os("MOCHI_WORKSPACE"))
        .map(PathBuf::from);
    while let Some(arg) = args.next() {
        if arg == "--workspace" {
            if let Some(val) = args.next() {
                workspace = Some(PathBuf::from(val));
            }
        }
    }
    let workspace = workspace.unwrap_or_else(|| std::env::current_dir().unwrap_or_default());
    mochi_core::mcp_server::serve_stdio(&workspace)
}
