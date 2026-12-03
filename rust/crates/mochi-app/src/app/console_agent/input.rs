//! 通过应用内部事件处理模拟输入，不向操作系统或其他窗口发送键鼠事件。
use super::*;
fn rect_value(r: Rect) -> Value {
    json!({"left":r.left,"top":r.top,"right":r.right,"bottom":r.bottom})
}
impl App {
    pub(super) fn console_visual_state(&self) -> Value {
        use crate::ui::draw::DrawCmd;
        let viewport = self.renderer.viewport();
        let readable = self.active_file_path().is_none_or(|p| {
            self.ai
                .permissions
                .as_ref()
                .is_some_and(|s| s.is_path_visible(&p.to_string_lossy()))
        });
        let labels = if readable {
            self.list.cmds().iter().filter_map(|cmd| match cmd {
            DrawCmd::ScaledText { rect, text, .. } | DrawCmd::Text { rect, text, .. } if !viewport.intersect(rect).is_empty() => Some(json!({"text":mochi_core::text_util::truncate_chars(text, 180),"rect":rect_value(*rect)})),
            _ => None,
        }).take(180).collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        json!({"viewport":rect_value(viewport),"coordinateUnit":"DIP","labels":labels,"navigation":self.nav_layout.entries.iter().map(|(r,h)| json!({"target":format!("{h:?}"),"rect":rect_value(*r)})).collect::<Vec<_>>()})
    }
    pub(super) fn console_input(&mut self, hwnd: HWND, action: &str, a: &Value) -> CResult<Value> {
        use mochi_core::ai::permission::AiToolAction;
        let d = data(a);
        if !matches!(action, "move" | "wheel") {
            if !self.console_automatic() {
                self.capture_script_input_context();
                return Err(ApprovalRequired.into());
            }
            let permissions = self.ai.permissions.as_ref().context("权限服务不可用")?;
            // 自由界面操作可能触发菜单中的任意文件动作。存在受限路径时必须使用
            // 能逐项核对目标路径的结构工具，不能通过点击绕过只读/禁止规则。
            for rule in permissions.load_permissions() {
                for action in [
                    AiToolAction::ReadFile,
                    AiToolAction::WriteFile,
                    AiToolAction::DeleteFile,
                ] {
                    permissions
                        .assert_tool_action_allowed(action, Some(&rule.path))
                        .map_err(|e| anyhow::anyhow!(e.message))?;
                }
                ensure!(
                    !permissions.path_requires_proposal(&rule.path) || self.console_is_reviewing(),
                    "受限路径存在时请使用按路径审批的结构工具"
                );
            }
        }
        if matches!(action, "text" | "key")
            && matches!(self.focus, Focus::AiInput | Focus::AiMessageQuery)
        {
            // 发起请求的可能是侧栏，但输入的文本和按键应发送到当前聚焦的界面。
            self.ai_activate_surface(self.ai_surfaces.focused);
        }
        match action {
            "text" => {
                let input = d["text"].as_str().context("缺少 text")?;
                ensure!(
                    input.len() <= 64 * 1024
                        && !input
                            .chars()
                            .any(|ch| ch.is_control() && !matches!(ch, '\n' | '\r' | '\t')),
                    "文本输入无效或超过 64 KiB"
                );
                ensure!(
                    self.focus != Focus::Main || !self.stream_preview_active(),
                    "流式预览期间不能输入原文"
                );
                ensure!(
                    self.insert_clipboard_content(input, true),
                    "当前焦点没有可编辑文本；请先点击目标输入区"
                );
            }
            "key" => {
                let key = d["key"]
                    .as_u64()
                    .filter(|k| (1..=255).contains(k))
                    .context("key 需要 Win32 虚拟键码（1–255）")? as u16;
                let ctrl = d["ctrl"].as_bool().unwrap_or(false);
                let shift = d["shift"].as_bool().unwrap_or(false);
                ensure!(
                    !(ctrl && matches!(key, 0x4f | 0x4e)),
                    "此组合可能打开系统窗口，请使用控制台导航工具"
                );
                self.dispatch_key_action(hwnd, key, shift, ctrl, false);
            }
            _ => {
                let x = d["x"].as_f64().context("缺少 x")? as f32;
                let y = d["y"].as_f64().context("缺少 y")? as f32;
                ensure!(
                    x.is_finite() && y.is_finite() && self.renderer.viewport().contains(x, y),
                    "坐标必须在当前 Inkcove 窗口内"
                );
                ensure!(
                    !self.hit_is_titlebar_button(x, y),
                    "窗口系统按钮请由用户操作"
                );
                match action {
                    "move" => {
                        self.on_mouse_move(x, y);
                    }
                    "wheel" => {
                        let delta = d["delta"]
                            .as_i64()
                            .filter(|v| (-1200..=1200).contains(v))
                            .context("delta 需要 -1200–1200")?;
                        self.on_wheel(x, y, delta as i16);
                    }
                    "press" | "long_press" => self.on_click(x, y),
                    "release" => self.console_release_pointer(x, y),
                    "click" | "touch" => {
                        self.on_click(x, y);
                        self.console_release_pointer(x, y);
                    }
                    "right_click" => self.on_right_click(x, y),
                    _ => bail!("未知界面输入动作"),
                }
            }
        }
        Ok(
            json!({"accepted":true,"holdMs":if action=="long_press" {350} else {0},"state":self.console_snapshot(),"note":"界面会在本次消息处理后重绘；长按保留按下状态，350ms后读取状态，再移动或释放。"}),
        )
    }
    fn console_release_pointer(&mut self, x: f32, y: f32) {
        self.on_control_pointer_up();
        self.on_base_pointer_up();
        self.on_schedule_pointer_up();
        if !self.release_command_review(x, y) && self.is_dragging() {
            self.end_drag_at(x, y);
        }
    }
}
