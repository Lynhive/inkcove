//! 在执行结构化写入前解析并刷写目标 `.mcb` 多维表格。
use super::*;

impl App {
    pub(super) fn console_base_target_for_write(&mut self, args: &Value) -> CResult<PathBuf> {
        use mochi_core::ai::tools::host::{resolve_workspace_path, ResolveOptions};
        let path = args["path"]
            .as_str()
            .map(str::to_owned)
            .or_else(|| {
                self.active_file_path()
                    .map(|path| path.to_string_lossy().into_owned())
            })
            .context("缺少目标 path")?;
        let host = self.ai.host.as_ref().context("Agent 宿主不可用")?;
        let path = resolve_workspace_path(
            host.as_ref(),
            Some(&path),
            ResolveOptions {
                fallback_to_selection: false,
                allow_mochi_dir: true,
            },
        )
        .map_err(anyhow::Error::msg)?;
        ensure!(
            Path::new(&path)
                .extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("mcb")),
            "需要 .mcb 文件"
        );
        let perms = self.ai.permissions.as_ref().context("权限服务不可用")?;
        perms
            .assert_tool_action_allowed(
                mochi_core::ai::permission::AiToolAction::WriteFile,
                Some(&path),
            )
            .map_err(|error| anyhow::anyhow!(error.message))?;
        if perms.path_requires_proposal(&path) && !self.console_automatic() {
            return Err(ApprovalRequired.into());
        }
        let path = PathBuf::from(path);
        ensure!(
            !self
                .overlays
                .dialog
                .as_ref()
                .is_some_and(|dialog| dialog.buttons.iter().any(|button| {
                    matches!(
                        &button.action,
                        DialogAction::BaseEdit { path: edit_path, .. }
                            if mochi_core::paths::paths_equal(edit_path, &path)
                    )
                })),
            "表格单元格仍在编辑，请先提交或关闭表单"
        );

        // Saving through Shell refreshes an identical disk baseline and preserves
        // genuine conflicts. The structured operation then reads the latest file.
        for index in 0..self.shell.tabs().len() {
            if !self.shell.tabs()[index]
                .path()
                .is_some_and(|open| mochi_core::paths::paths_equal(open, &path))
            {
                continue;
            }
            if self.shell.tabs()[index]
                .buffer()
                .is_some_and(|buffer| buffer.composition().is_some())
            {
                anyhow::bail!("目标文档正在输入法编辑，请提交输入后重试");
            }
            if !matches!(
                &self.shell.tabs()[index].kind,
                TabKind::Viewer {
                    content: viewer::Content::Base(_),
                    ..
                }
            ) {
                anyhow::ensure!(
                    !self.shell.tabs()[index].dirty(),
                    "目标文档存在未保存编辑，请先保存"
                );
                continue;
            }
            if !self.shell.save_tab(index) {
                anyhow::bail!("表格保存失败，结构写入已取消：{}", self.shell.status());
            }
        }
        Ok(path)
    }
}
