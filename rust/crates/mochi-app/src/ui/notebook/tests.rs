use super::*;
use crate::ui::{
    document,
    draw::DrawCmd,
    editor::TextBuffer,
    editor_preferences::{self, Preferences},
    text::Emphasis,
    theme,
};

struct Restore(Preferences);
impl Drop for Restore {
    fn drop(&mut self) {
        editor_preferences::set(self.0.clone());
    }
}

fn is_rule(command: &DrawCmd, palette: &Palette) -> bool {
    matches!(command, DrawCmd::PatternedLine { color, alpha, .. }
        if *color == palette.muted && *alpha == 0.28)
}

#[test]
fn notebook_preserves_text_underlines_layout_and_export() {
    let _restore = Restore(editor_preferences::current());
    let mut prefs = Preferences::default();
    prefs.heading_underline[0] = true;
    editor_preferences::set(prefs.clone());
    let source = "# 带分隔线的标题\n\n普通文字 <u>原有下划线</u> 和 <span style=\"text-decoration:underline;color:#123456\">彩色下划线</span>，这段文字足够长，会在窄窗口自动换行。\n\n> 引用文字\n\n- [ ] 待办事项\n\n```text\n代码块\n```\n\n| 表头 |\n| --- |\n| 单元格 |\n";
    let parsed = document::parse_ranged(source);
    let area = Rect::new(0.0, 0.0, 340.0, 1600.0);
    let width = document::content_width(area);
    let original = document::layout_editor(&parsed.blocks, source, None, width, &|_| None);
    for dark in [false, true] {
        let palette = theme::tokens().palette(dark);
        prefs.notebook_mode = false;
        editor_preferences::set(prefs.clone());
        let mut before = DrawList::new();
        document::paint(&mut before, area, &original, 0.0, palette);
        assert!(before.cmds().iter().any(|command| matches!(command,
            DrawCmd::Text { emphasis: Emphasis::Styled { flags, .. }, .. } if flags & 4 != 0
        )));
        let mut export_before = DrawList::new();
        document::paint_export_in(&mut export_before, area, &original, 0.0, None, palette);
        for style in [
            NotebookLineStyle::Solid,
            NotebookLineStyle::Dashed,
            NotebookLineStyle::Dotted,
        ] {
            prefs.notebook_mode = true;
            prefs.notebook_line_style = style;
            editor_preferences::set(prefs.clone());
            let layout = document::layout_editor(&parsed.blocks, source, None, width, &|_| None);
            assert_eq!(layout.lines, original.lines, "辅助线不能改变布局与源码映射");
            let mut after = DrawList::new();
            document::paint(&mut after, area, &layout, 0.0, palette);
            let unchanged: Vec<_> = after
                .cmds()
                .iter()
                .filter(|c| !is_rule(c, palette))
                .cloned()
                .collect();
            assert_eq!(
                unchanged,
                before.cmds(),
                "原有文字、标题下划线和结构块必须完整保留"
            );
            let rule_count = after.cmds().iter().filter(|c| is_rule(c, palette)).count();
            assert!(
                rule_count > 0 && rule_count <= layout.lines.len(),
                "每行只提交一条绘制指令，点线不能按点创建画刷"
            );
            assert!(after.finish().is_ok());
            let mut export_after = DrawList::new();
            document::paint_export_in(&mut export_after, area, &layout, 0.0, None, palette);
            assert_eq!(export_after.cmds(), export_before.cmds());
        }
    }
}

#[test]
fn notebook_rules_follow_wrapped_and_empty_rows_after_scrolling() {
    let _restore = Restore(editor_preferences::current());
    let prefs = Preferences {
        notebook_mode: true,
        font_size: 21.0,
        line_height: 2.1,
        ..Default::default()
    };
    editor_preferences::set(prefs);
    let source = "很长的正文需要在窄窗口里自动换行，换行后的每一行都应有横线。\n\n\n末尾文字";
    let parsed = document::parse_ranged(source);
    let area = Rect::new(20.0, 10.0, 270.0, 170.0);
    let layout = document::layout_editor(
        &parsed.blocks,
        source,
        None,
        document::content_width(area),
        &|_| None,
    );
    assert!(layout.lines.iter().filter(|line| line.block == 0).count() > 1);
    assert!(layout
        .lines
        .iter()
        .any(|line| line.runs.iter().all(|run| run.text.is_empty())));
    let palette = theme::tokens().palette(false);
    for scroll in [0.0, 70.0, 160.0] {
        let mut list = DrawList::new();
        document::paint(&mut list, area, &layout, scroll, palette);
        let rules: Vec<_> = list
            .cmds()
            .iter()
            .filter_map(|command| match command {
                DrawCmd::PatternedLine { rect, .. } if is_rule(command, palette) => Some(*rect),
                _ => None,
            })
            .collect();
        let visible: Vec<_> = layout
            .lines
            .iter()
            .filter(|line| {
                let top = area.top + line.y - scroll;
                top + line.height >= area.top && top <= area.bottom
            })
            .collect();
        assert_eq!(rules.len(), visible.len(), "每个可视行恰好一条实线");
        for (rule, line) in rules.iter().zip(visible) {
            assert_eq!(rule.top, area.top + line.y - scroll + line.height - 1.0);
            assert_eq!(
                rule.left,
                area.left + editor_preferences::current().padding_left
            );
            assert_eq!(rule.right, rule.left + document::content_width(area));
        }
        assert!(list.finish().is_ok());
    }
}

#[test]
fn notebook_alignment_and_nested_container_bounds_survive_scrolling() {
    let _restore = Restore(editor_preferences::current());
    let prefs = Preferences {
        notebook_mode: true,
        ..Default::default()
    };
    let padding = prefs.padding_left;
    editor_preferences::set(prefs);
    let source = "<p style=\"text-align:center\">居中文字</p>\n<p style=\"text-align:right\">靠右文字</p>\n:::mochi-highlight title=\"外层\"\n<p style=\"text-align:center\">容器居中</p>\n<details open>\n<summary>内层</summary>\n<p style=\"text-align:right\">嵌套靠右</p>\n</details>\n:::\n末尾";
    let parsed = document::parse_ranged(source);
    let area = Rect::new(20.0, 10.0, 620.0, 610.0);
    let width = document::content_width(area);
    let layout = document::layout_editor(&parsed.blocks, source, None, width, &|_| None);
    let palette = theme::tokens().palette(false);
    let nested = layout
        .lines
        .iter()
        .find(|line| line.runs.iter().any(|run| run.text == "嵌套靠右"))
        .unwrap();
    for scroll in [0.0, nested.y] {
        let mut list = DrawList::new();
        document::paint(&mut list, area, &layout, scroll, palette);
        for (text, inset) in [
            ("居中文字", 0.0),
            ("靠右文字", 0.0),
            ("容器居中", 16.0),
            ("嵌套靠右", 32.0),
            ("末尾", 0.0),
        ] {
            let line = layout
                .lines
                .iter()
                .find(|line| line.runs.iter().any(|run| run.text == text))
                .unwrap();
            let bottom = area.top + line.y + line.height - scroll;
            if bottom < area.top {
                continue;
            }
            let rule = list
                .cmds()
                .iter()
                .find_map(|cmd| match cmd {
                    DrawCmd::PatternedLine { rect, .. } if rect.bottom == bottom => Some(rect),
                    _ => None,
                })
                .expect(text);
            assert_eq!(rule.left, area.left + padding + inset, "{text}");
            assert_eq!(rule.right, area.left + padding + width - inset, "{text}");
        }
        let headers = layout
            .lines
            .iter()
            .enumerate()
            .filter_map(|(i, line)| {
                matches!(line.decoration, document::Decoration::Container { .. }).then_some(i)
            })
            .collect::<Vec<_>>();
        let mut indexed = DrawList::new();
        document::paint_in_indexed(
            &mut indexed,
            area,
            &layout,
            scroll,
            None,
            palette,
            &headers,
            None,
        );
        assert_eq!(
            indexed.cmds(),
            list.cmds(),
            "视口上方的容器标题仍定义横线边界"
        );
    }
}

#[test]
fn notebook_source_lines_keep_ime_and_caret_above_rules() {
    let _restore = Restore(editor_preferences::current());
    let mut prefs = Preferences::default();
    editor_preferences::set(prefs.clone());
    let area = Rect::new(0.0, 0.0, 260.0, 500.0);
    let palette = theme::tokens().palette(false);
    let mut buffer = TextBuffer::new("源代码正文\n\n下一行");
    buffer.set_cursor(0, false);
    buffer.set_composition("正在输入中文正在输入中文", 12);
    let mut pane = crate::view::SourcePane::default();
    pane.ensure(area, 0, &buffer);
    let mut before = DrawList::new();
    pane.paint(&mut before, area, &buffer, 0.0, true, palette);
    prefs.notebook_mode = true;
    editor_preferences::set(prefs);
    let mut after = DrawList::new();
    pane.paint(&mut after, area, &buffer, 0.0, true, palette);
    // 源码模式单独包一层裁剪后画规则，其余指令应原样追加。
    assert!(after.cmds().ends_with(before.cmds()));
    assert!(after.cmds().iter().filter(|c| is_rule(c, palette)).count() >= 3);
    assert!(after.cmds().iter().any(|command| matches!(command,
        DrawCmd::Rect { rect, color } if *color == palette.accent && rect.height() == 1.0
    )));
    assert_eq!(buffer.text(), "源代码正文\n\n下一行");
    assert!(after.finish().is_ok());
}

#[test]
fn notebook_avoids_inline_and_heading_underlines_without_ghosting() {
    let _restore = Restore(editor_preferences::current());
    let mut prefs = Preferences {
        notebook_mode: true,
        line_height: 1.35,
        ..Default::default()
    };
    prefs.heading_underline[0] = true;
    editor_preferences::set(prefs);

    let source = "# 带底线标题\n\n前缀 <u>下划线词组</u> 中间 [外链](https://example.com) 后缀";
    let parsed = document::parse_ranged(source);
    let area = Rect::new(0.0, 0.0, 640.0, 400.0);
    let width = document::content_width(area);
    let layout = document::layout_editor(&parsed.blocks, source, None, width, &|_| None);
    let palette = theme::tokens().palette(false);
    let mut list = DrawList::new();
    document::paint(&mut list, area, &layout, 0.0, palette);

    let heading_line = &layout.lines[0];
    let heading_top = area.top + heading_line.y;
    let heading_bottom = heading_top + heading_line.height + 4.0;
    let heading_rules = list
        .cmds()
        .iter()
        .filter(|cmd| match cmd {
            DrawCmd::PatternedLine { rect, .. } if is_rule(cmd, palette) => {
                rect.top >= heading_top && rect.top <= heading_bottom
            }
            _ => false,
        })
        .count();
    assert_eq!(heading_rules, 0, "标题自带下划线时不应再叠加笔记本横线");

    let body_line = layout
        .lines
        .iter()
        .find(|l| l.runs.iter().any(|r| r.text.contains("下划线词组")))
        .expect("正文行存在");
    let body_top = area.top + body_line.y;
    let body_rules: Vec<Rect> = list
        .cmds()
        .iter()
        .filter_map(|cmd| match cmd {
            DrawCmd::PatternedLine { rect, .. }
                if is_rule(cmd, palette)
                    && rect.top >= body_top
                    && rect.top <= body_top + body_line.height + 4.0 =>
            {
                Some(*rect)
            }
            _ => None,
        })
        .collect();
    assert!(
        body_rules.len() >= 2,
        "行内带下划线和链接时应分段留白避让，避免双横线重影"
    );
    for pair in body_rules.windows(2) {
        assert!(pair[1].left > pair[0].right + 4.0, "下划线区间必须断开避让");
    }
}
