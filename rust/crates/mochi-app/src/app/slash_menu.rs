//! `/` 斜杠命令菜单：默认开启、仅在行首或空白字符后触发，支持实时中英/拼音过滤与静默回退。
use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SlashAiKind {
    Continue,
    Summarize,
    Brainstorm,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct SlashSyncKey {
    buffer_id: u64,
    path: PathBuf,
    line_start: usize,
    slash_offset: usize,
    query: String,
}

thread_local! {
    static LAST_SLASH_SYNC: std::cell::RefCell<Option<SlashSyncKey>> =
        const { std::cell::RefCell::new(None) };
}

struct SlashEntry {
    label: String,
    keywords: &'static str,
    icon: Icon,
    action: MenuAction,
}

/// 判断在 `source` 的字节位置 `slash_offset` 处输入 `/` 是否应唤起斜杠菜单。
///
/// 规则：
/// - 必须不在未闭合代码块围栏内，也不在当前行未闭合行内反引号内；
/// - 仅当 `slash_offset` 位于行首，或紧邻空格（ASCII 空格、Tab、全角空格）之后才触发；
/// - 因此输入网址 `https://`、日期 `2026/11/14`、路径 `a/b` 或普通紧贴文字后 `/` 均不会误触。
pub(super) fn should_trigger_slash(source: &str, slash_offset: usize) -> bool {
    if slash_offset > source.len() || !source.is_char_boundary(slash_offset) {
        return false;
    }
    let line_start = source[..slash_offset]
        .rfind('\n')
        .map(|at| at + 1)
        .unwrap_or(0);
    if active_code_fence(&source[..line_start]) {
        return false;
    }
    let before_on_line = &source[line_start..slash_offset];
    if unclosed_inline_code(before_on_line) {
        return false;
    }
    match before_on_line.chars().next_back() {
        None => true,
        Some(' ' | '\t' | '\u{3000}') => true,
        Some(_) => false,
    }
}

fn active_code_fence(before: &str) -> bool {
    let mut open: Option<(char, usize)> = None;
    for line in before.lines() {
        let trimmed = line.trim();
        if let Some((marker, count)) = open {
            let n = trimmed.chars().take_while(|c| *c == marker).count();
            if n >= count && trimmed[n..].trim().is_empty() {
                open = None;
            }
        } else if let Some((marker, count, _)) = crate::ui::document::fence_open(trimmed) {
            open = Some((marker, count));
        }
    }
    open.is_some()
}

fn unclosed_inline_code(line_prefix: &str) -> bool {
    let mut backticks = 0usize;
    for ch in line_prefix.chars() {
        if ch == '`' {
            backticks += 1;
        }
    }
    backticks % 2 == 1
}

impl App {
    pub(super) fn slash_menu_enabled(&self) -> bool {
        if let Some(raw) = self.settings.get("app.editor.slashMenuEnabled") {
            return raw != "false";
        }
        crate::ui::editor_preferences::current().slash_menu_enabled
    }

    pub(super) fn slash_query_is_empty(&self) -> bool {
        let Some((path, offset)) = self.overlays.slash_trigger.as_ref() else {
            return true;
        };
        if self.active_file_path().as_ref() != Some(path) {
            return true;
        }
        let Some(buffer) = self.shell.active().and_then(|t| t.buffer()) else {
            return true;
        };
        let cursor = buffer.cursor();
        cursor <= offset + 1
    }

    fn slash_catalog() -> Vec<SlashEntry> {
        let has_ai = crate::ui::settings_values::installed_packs()
            .supports(mochi_core::official_packs::OfficialPackId::MochiAi);
        let mut entries = vec![
            SlashEntry {
                label: mochi_i18n::text("app.editor_formatting.format.table").into(),
                keywords: "表格 table grid bg biaoge",
                icon: Icon::TABLE,
                action: MenuAction::Format(Format::Table),
            },
            SlashEntry {
                label: mochi_i18n::text("app.editor_blocks.insert.math").into(),
                keywords: "数学公式 公式 math latex tex katex gs gongshi shuxuegongshi",
                icon: Icon::CODE,
                action: MenuAction::InsertMath,
            },
            SlashEntry {
                label: mochi_i18n::text("app.editor_formatting.format.progress").into(),
                keywords: "进度条 进度 progress slider jindu jdt",
                icon: Icon::SLIDERS_HORIZONTAL,
                action: MenuAction::Format(Format::Progress),
            },
            SlashEntry {
                label: mochi_i18n::text("ui.slash.mermaid").into(),
                keywords: "流程图 mermaid diagram flowchart graph sequence state lct liuchengtu",
                icon: Icon::GIT_BRANCH,
                action: MenuAction::InsertMermaid,
            },
            SlashEntry {
                label: mochi_i18n::text("ui.slash.ai.continue").into(),
                keywords: "AI 续写 ai continue write xx xuxie aixuxie",
                icon: Icon::SPARKLES,
                action: MenuAction::SlashAi(SlashAiKind::Continue),
            },
            SlashEntry {
                label: mochi_i18n::text("ui.slash.ai.summarize").into(),
                keywords: "AI 总结 摘要 ai summarize summary zj zongjie aizongjie",
                icon: Icon::SPARKLES,
                action: MenuAction::SlashAi(SlashAiKind::Summarize),
            },
            SlashEntry {
                label: mochi_i18n::text("ui.slash.ai.brainstorm").into(),
                keywords: "AI 头脑风暴 脑暴 灵感 ai brainstorm ideas nb naobao tounaofengbao",
                icon: Icon::SPARKLES,
                action: MenuAction::SlashAi(SlashAiKind::Brainstorm),
            },
            SlashEntry {
                label: mochi_i18n::text("app.editor_formatting.format.code_block").into(),
                keywords: "代码块 code block fence dmk daimakuai",
                icon: Icon::CODE2,
                action: MenuAction::Format(Format::CodeBlock),
            },
            SlashEntry {
                label: mochi_i18n::text("app.editor_blocks.insert.highlight_block").into(),
                keywords: "高亮块 提示块 callout highlight tips glk gaoliangkuai",
                icon: Icon::PENCIL_LINE,
                action: MenuAction::Format(Format::HighlightBlock),
            },
            SlashEntry {
                label: mochi_i18n::text("app.editor_blocks.insert.details").into(),
                keywords: "折叠块 详情 details toggle collapse zdk zhediekuai",
                icon: Icon::CHEVRON_RIGHT,
                action: MenuAction::Format(Format::Details),
            },
            SlashEntry {
                label: mochi_i18n::text("app.editor_formatting.format.task_list").into(),
                keywords: "待办列表 任务 todo task checkbox dblb daiban",
                icon: Icon::CHECK_SQUARE,
                action: MenuAction::Format(Format::TaskList),
            },
            SlashEntry {
                label: mochi_i18n::text("ui.toolbar.heading.level_1").into(),
                keywords: "一级标题 标题1 heading1 h1 bt1 yijibiaoti",
                icon: Icon::HEADING1,
                action: MenuAction::Format(Format::Heading(1)),
            },
            SlashEntry {
                label: mochi_i18n::text("ui.toolbar.heading.level_2").into(),
                keywords: "二级标题 标题2 heading2 h2 bt2 erjibiaoti",
                icon: Icon::HEADING2,
                action: MenuAction::Format(Format::Heading(2)),
            },
            SlashEntry {
                label: mochi_i18n::text("ui.toolbar.heading.level_3").into(),
                keywords: "三级标题 标题3 heading3 h3 bt3 sanjibiaoti",
                icon: Icon::HEADING3,
                action: MenuAction::Format(Format::Heading(3)),
            },
            SlashEntry {
                label: mochi_i18n::text("app.editor_formatting.format.unordered_list").into(),
                keywords: "无序列表 列表 list bullet ul wxlb liebiao",
                icon: Icon::LIST,
                action: MenuAction::Format(Format::BulletList),
            },
            SlashEntry {
                label: mochi_i18n::text("app.editor_formatting.format.ordered_list").into(),
                keywords: "有序列表 编号 ordered ol yxlb",
                icon: Icon::LIST_ORDERED,
                action: MenuAction::Format(Format::OrderedList),
            },
            SlashEntry {
                label: mochi_i18n::text("app.editor_formatting.format.quote").into(),
                keywords: "引用 quote blockquote yy yinyong",
                icon: Icon::QUOTE,
                action: MenuAction::Format(Format::Quote),
            },
            SlashEntry {
                label: mochi_i18n::text("app.editor_formatting.format.divider").into(),
                keywords: "分割线 分隔线 divider hr rule fgx fengexian",
                icon: Icon::MINUS,
                action: MenuAction::Format(Format::Rule),
            },
            SlashEntry {
                label: mochi_i18n::text("app.editor_formatting.format.image").into(),
                keywords: "图片 image picture photo img tp tupian",
                icon: Icon::IMAGE,
                action: MenuAction::Format(Format::Image),
            },
            SlashEntry {
                label: mochi_i18n::text("app.editor_formatting.format.link").into(),
                keywords: "链接 link url href lj lianjie",
                icon: Icon::LINK,
                action: MenuAction::Format(Format::Link),
            },
            SlashEntry {
                label: mochi_i18n::text("app.editor_blocks.insert.object").into(),
                keywords: "插入对象 双链 引用文档 object embed mention dx duixiang",
                icon: Icon::LINK2,
                action: MenuAction::InsertObject,
            },
            SlashEntry {
                label: mochi_i18n::text("app.document.html_demo").into(),
                keywords: "互动演示 HTML demo widget hdys",
                icon: Icon::PLAY,
                action: MenuAction::InsertHtmlDemo,
            },
            SlashEntry {
                label: mochi_i18n::text("app.editor_blocks.insert.script_button").into(),
                keywords: "脚本按钮 script button jban",
                icon: Icon::CODE2,
                action: MenuAction::InsertScriptButton,
            },
        ];
        if !has_ai {
            entries.retain(|entry| !matches!(entry.action, MenuAction::SlashAi(..)));
        }
        entries
    }

    pub(super) fn slash_catalog_items() -> Vec<MenuItem<MenuAction>> {
        let mut items = Self::slash_catalog()
            .into_iter()
            .enumerate()
            .map(|(index, entry)| {
                let item = MenuItem::new(entry.label, entry.action).icon(entry.icon);
                let key = if index < 9 {
                    Some((index + 1).to_string())
                } else if index == 9 {
                    Some("0".to_owned())
                } else {
                    None
                };
                match key {
                    Some(k) => item.shortcut(k),
                    None => item,
                }
            })
            .collect::<Vec<_>>();
        items.push(
            MenuItem::new(
                mochi_i18n::text("app.editor_blocks.exit_escape"),
                MenuAction::Format(Format::ClearFormat),
            )
            .separated()
            .hint(),
        );
        items
    }

    pub(super) fn record_slash_sync(
        &self,
        buffer_id: u64,
        path: &Path,
        slash_offset: usize,
        line_start: usize,
        query: &str,
    ) {
        let key = SlashSyncKey {
            buffer_id,
            path: path.to_path_buf(),
            line_start,
            slash_offset,
            query: query.to_owned(),
        };
        LAST_SLASH_SYNC.with(|cell| {
            *cell.borrow_mut() = Some(key);
        });
    }

    pub(super) fn clear_slash_sync() {
        LAST_SLASH_SYNC.with(|cell| {
            *cell.borrow_mut() = None;
        });
    }

    pub(super) fn slash_filtered_items(query: &str) -> Vec<MenuItem<MenuAction>> {
        let q = query.trim();
        if q.is_empty() {
            return Self::slash_catalog_items();
        }
        let mut matched: Vec<MenuItem<MenuAction>> = Self::slash_catalog()
            .into_iter()
            .filter(|entry| {
                crate::ui::pinyin::matches_pinyin(&entry.label, q)
                    || crate::ui::pinyin::matches_pinyin(entry.keywords, q)
            })
            .map(|entry| MenuItem::new(entry.label, entry.action).icon(entry.icon))
            .collect();
        if matched.is_empty() {
            return Vec::new();
        }
        matched.push(
            MenuItem::new(
                mochi_i18n::text("app.editor_blocks.exit_escape"),
                MenuAction::Format(Format::ClearFormat),
            )
            .separated()
            .hint(),
        );
        matched
    }

    /// 根据当前文档缓冲区实时更新 `/` 斜杠过滤菜单；若输入不再匹配任何项或越出触发范围，
    /// 则静默关闭弹窗并完整保留已输入的普通文本。
    pub(super) fn sync_slash_menu_from_buffer(&mut self) {
        let Some((path, offset)) = self.overlays.slash_trigger.clone() else {
            return;
        };
        if self.active_file_path().as_ref() != Some(&path)
            || self.content() != MainContent::Document
            || !self.editor_engaged
        {
            self.dismiss_slash_menu_silently();
            return;
        }
        let Some(buffer) = self.shell.active().and_then(|t| t.buffer()) else {
            self.dismiss_slash_menu_silently();
            return;
        };
        let text = buffer.text();
        let cursor = buffer.cursor();
        if buffer.has_selection()
            || cursor <= offset
            || cursor > text.len()
            || text.as_bytes().get(offset) != Some(&b'/')
            || !text.is_char_boundary(offset + 1)
            || !text.is_char_boundary(cursor)
        {
            self.dismiss_slash_menu_silently();
            return;
        }
        let query = &text[offset + 1..cursor];
        if query.chars().any(char::is_whitespace) || query.chars().count() > 24 {
            self.dismiss_slash_menu_silently();
            return;
        }
        let line_start = text[..offset].rfind('\n').map_or(0, |at| at + 1);
        let sync_key = SlashSyncKey {
            buffer_id: buffer.identity(),
            path: path.clone(),
            line_start,
            slash_offset: offset,
            query: query.to_owned(),
        };
        if self.overlays.menu.is_some()
            && LAST_SLASH_SYNC.with(|cell| cell.borrow().as_ref() == Some(&sync_key))
        {
            return;
        }
        let items = Self::slash_filtered_items(query);
        if items.is_empty() {
            self.dismiss_slash_menu_silently();
            return;
        }
        let anchor = self
            .doc
            .caret_rect(self.editor_area, buffer, self.shell.active_scroll())
            .map(|caret| (caret.left, caret.bottom + 6.0))
            .or_else(|| {
                self.overlays
                    .menu
                    .as_ref()
                    .map(|m| (m.rect.left, m.rect.top))
            })
            .unwrap_or((self.editor_area.left + 24.0, self.editor_area.top + 8.0));
        let mut menu = Menu::open_at(items, anchor.0, anchor.1, self.renderer.viewport());
        menu.hover = Some(0);
        self.overlays.menu = Some(menu);
        LAST_SLASH_SYNC.with(|cell| {
            *cell.borrow_mut() = Some(sync_key);
        });
    }

    pub(super) fn dismiss_slash_menu_silently(&mut self) {
        Self::clear_slash_sync();
        self.overlays.menu = None;
        self.overlays.slash_trigger = None;
        self.toolbar_menu = None;
    }

    pub(super) fn insert_mermaid_block(&mut self) {
        let Some(buffer) = self.shell.active_buffer_mut() else {
            return;
        };
        let newline = if buffer.text().contains("\r\n") {
            "\r\n"
        } else {
            "\n"
        };
        let cursor = buffer.cursor();
        let at_line_start = cursor == 0
            || matches!(
                buffer.text().as_bytes().get(cursor - 1),
                Some(b'\n' | b'\r')
            );
        let prefix = if at_line_start { "" } else { newline };
        let (start_label, process_label, done_label) = if mochi_i18n::is_english() {
            ("Start", "Process", "Done")
        } else {
            ("开始", "处理", "完成")
        };
        let template = format!(
            "{prefix}```mermaid{newline}flowchart LR{newline}    A[\"{start_label}\"] --> B[\"{process_label}\"]{newline}    B --> C[\"{done_label}\"]{newline}```{newline}"
        );
        let body_offset = prefix.len() + "```mermaid".len() + newline.len();
        buffer.replace_range_select(cursor..cursor, &template, body_offset..body_offset);
        self.focus = Focus::Main;
        self.editor_engaged = true;
        self.after_doc_edit(true);
    }

    pub(super) fn run_slash_ai(&mut self, kind: SlashAiKind) {
        if !self.has_mochi_ai() {
            self.notify_pack_required(mochi_core::official_packs::OfficialPackId::MochiAi);
            return;
        }
        let context_text = self
            .shell
            .active()
            .and_then(|t| t.buffer())
            .map(|b| {
                let selected = b.selected_text().trim();
                if !selected.is_empty() {
                    selected.to_owned()
                } else {
                    let prefix = &b.text()[..b.cursor()];
                    let chars: Vec<char> = prefix.chars().collect();
                    let start = chars.len().saturating_sub(1200);
                    chars[start..].iter().collect::<String>()
                }
            })
            .unwrap_or_default();

        // 根据命令生成提示词并填入 AI 输入框。
        let prompt = match kind {
            SlashAiKind::Continue => format!(
                "{}\n\n{}",
                mochi_i18n::pick(
                    "请基于以下上文自然续写下一段内容（保持原有语气与 Markdown 排版）：",
                    "Continue writing the next paragraph naturally based on the context below (preserve tone and Markdown formatting):",
                ),
                context_text.trim()
            ),
            SlashAiKind::Summarize => format!(
                "{}\n\n{}",
                mochi_i18n::pick(
                    "请提炼并总结以下文档内容的核心要点（使用清晰的列表）：",
                    "Summarize the key takeaways from the document below using a clear bullet list:",
                ),
                context_text.trim()
            ),
            SlashAiKind::Brainstorm => format!(
                "{}\n\n{}",
                mochi_i18n::pick(
                    "请围绕以下主题展开头脑风暴，给出 5 个有深度的延伸方向与结构化建议：",
                    "Brainstorm around the topic below and provide 5 thoughtful directions with structured suggestions:",
                ),
                context_text.trim()
            ),
        };
        if !context_text.trim().is_empty() && kind == SlashAiKind::Continue {
            self.start_inline_prediction(true);
        }
        self.ai_focus_surface(ai_surfaces::Surface::Companion);
        self.state.ai_panel_open = true;
        self.set_right_panel(RightPanel::Assistant);
        self.ai.panel.input.set_text(&prompt);
        self.focus = Focus::AiInput;
        self.invalidate_main();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_slash_query_exposes_full_catalog_and_arrows_scroll_without_reset() {
        let catalog_len = App::slash_catalog().len();
        assert_eq!(catalog_len, 23);
        let items = App::slash_filtered_items("");
        assert_eq!(items.len(), catalog_len + 1);
        assert!(items
            .iter()
            .any(|i| i.action == MenuAction::Format(Format::Heading(1))));
        assert!(items
            .iter()
            .any(|i| i.action == MenuAction::Format(Format::BulletList)));
        assert!(items
            .iter()
            .any(|i| i.action == MenuAction::SlashAi(SlashAiKind::Continue)));
        assert!(App::slash_filtered_items("progress")
            .iter()
            .any(|i| i.action == MenuAction::Format(Format::Progress)));

        // SAFETY: 为当前线程幂等初始化 COM 套间，传入空保留指针符合 Win32 契约。
        let _com = mochi_platform::com::ComGuard::sta().ok();
        let root_dir = tempfile::tempdir().unwrap();
        let root = root_dir.path().to_path_buf();
        {
            let mut app = App::with_settings(Arc::new(SettingsService::new(Some(
                root.join("settings.json"),
            ))))
            .unwrap();
            app.shell.open_workspace(&root, || {}).unwrap();
            let path = root.join("slash-scroll.md");
            std::fs::write(&path, "").unwrap();
            assert!(app.shell.open_file(&path));
            app.state.view = WorkspaceView::Editor;
            app.sync_state();
            app.renderer.prepare_snapshot(1280, 800, 96.0).unwrap();
            app.paint(HWND::default()).unwrap();
            app.focus = Focus::Main;
            app.editor_engaged = true;

            assert!(app.on_char('/'));
            assert_eq!(app.overlays.menu.as_ref().and_then(|m| m.hover), Some(0));
            assert_eq!(
                app.overlays.menu.as_ref().map(|m| m.items.len()),
                Some(items.len())
            );

            for step in 1..=18 {
                assert!(app.on_key_down(HWND::default(), 0x28, false, false, false));
                assert_eq!(
                    app.overlays.menu.as_ref().and_then(|m| m.hover),
                    Some(step),
                    "VK_DOWN 第 {step} 次后选中项不应被重置回 0"
                );
            }
            let scroll = app.overlays.menu.as_ref().unwrap().scroll_offset();
            assert!(
                scroll > 0.0,
                "移动到第 18 项后斜杠菜单应发生纵向滚动, scroll={scroll}"
            );

            assert!(app.on_key_down(HWND::default(), 0x26, false, false, false));
            assert_eq!(app.overlays.menu.as_ref().and_then(|m| m.hover), Some(17));
            assert!(app.overlays.menu.as_ref().unwrap().scroll_offset() > 0.0);
        }
    }
}
