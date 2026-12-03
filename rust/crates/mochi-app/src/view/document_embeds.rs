//! 文档中的互动块：源码保持在文档中，运行时随可见性暂停和释放。
use super::*;
use crate::ui::ai_embeds::Key;
use std::{collections::HashSet, rc::Rc};

#[derive(Default)]
pub(super) struct Cache {
    version: Option<(PathBuf, usize, (bool, u64))>,
    blocks: HashMap<usize, Spec>,
}

struct Spec {
    key: Key,
    html: Rc<str>,
}

pub enum EmbedAction {
    Source(std::ops::Range<usize>),
    Select(std::ops::Range<usize>),
    Run(Key, Rc<str>),
}

impl DocPane {
    pub fn run_embed(&self, key: Key, html: &str) {
        self.embeds
            .activate(key, mochi_i18n::text("app.document.html_demo"), html);
    }

    pub fn refresh_embed_at(&mut self, start: usize) {
        if let Some(index) = self
            .live
            .parsed
            .blocks
            .iter()
            .position(|block| block.start == start)
        {
            if let Some(key) = self
                .embed_cache
                .borrow()
                .blocks
                .get(&index)
                .map(|spec| spec.key.clone())
            {
                self.embeds.retain(|existing| existing != &key);
            }
        }
        self.embed_cache.borrow_mut().version = None;
        self.invalidate();
    }

    pub fn embed_state_at(&self, start: usize) -> Option<crate::ui::interactive::State> {
        self.sync_embeds();
        let index = self
            .live
            .parsed
            .blocks
            .iter()
            .position(|block| block.start == start)?;
        self.embeds
            .get(&self.embed_cache.borrow().blocks.get(&index)?.key)
    }

    fn sync_embeds(&self) {
        let version = self
            .key
            .map(|(tab, _, _, generation, _)| (self.code_document.clone(), tab, generation));
        let mut cache = self.embed_cache.borrow_mut();
        if cache.version == version {
            return;
        }
        let mut copies = HashMap::<u64, usize>::new();
        let blocks: HashMap<_, _> = self
            .live
            .parsed
            .blocks
            .iter()
            .enumerate()
            .filter_map(|(i, block)| {
                let document::Block::Interactive(html) = &block.block else {
                    return None;
                };
                let hash = content_hash(html);
                let copy = copies.entry(hash).or_default();
                let key = Key {
                    session: Some(self.code_document.to_string_lossy().into_owned()),
                    message: format!("{hash:016x}"),
                    anchor: *copy,
                };
                *copy += 1;
                Some((
                    i,
                    Spec {
                        key,
                        html: Rc::from(html.as_str()),
                    },
                ))
            })
            .collect();
        let keys: HashSet<_> = blocks.values().map(|s| s.key.clone()).collect();
        self.embeds.retain(|key| keys.contains(key));
        cache.blocks = blocks;
        cache.version = version;
    }

    fn embed_rect(&self, line: &document::LaidOutLine, area: Rect, scroll: f32) -> Rect {
        Rect::from_size(
            area.left + crate::ui::editor_preferences::current().padding_left + line.x,
            area.top + line.y - scroll,
            (document::content_width(area) - line.x * 2.0).max(40.0),
            line.height,
        )
    }

    pub(super) fn paint_embeds(&self, list: &mut DrawList, area: Rect, scroll: f32, p: &Palette) {
        self.sync_embeds();
        let cache = self.embed_cache.borrow();
        list.push_clip(area);
        let first = self
            .live
            .layout
            .lines
            .partition_point(|line| line.y + line.height < scroll);
        let end = self
            .live
            .layout
            .lines
            .partition_point(|line| line.y <= scroll + area.height());
        for line in &self.live.layout.lines[first.min(end)..end] {
            if line.decoration != document::Decoration::Interactive {
                continue;
            }
            let rect = self.embed_rect(line, area, scroll);
            if rect.intersect(&area).is_empty() {
                continue;
            }
            let Some(spec) = cache.blocks.get(&line.block) else {
                continue;
            };
            let key = spec.key.clone();
            let html = spec.html.clone();
            // 自动呈现进入视口的演示，不因每次重绘重新启动用户主动停止的脚本。
            self.embeds.auto_activate(
                key.clone(),
                mochi_i18n::text("app.document.html_demo"),
                &html,
            );
            let header = Rect::new(rect.left, rect.top, rect.right, rect.top + 36.0);
            list.rect(header, p.surface_muted);
            if header.width() > 240.0 {
                list.text(
                    Rect::new(
                        header.left + 12.0,
                        header.top + 7.0,
                        header.right - 144.0,
                        header.bottom,
                    ),
                    mochi_i18n::text("app.document.html_demo"),
                    TextStyle::Caption,
                    p.muted,
                );
            }
            for (button, label) in [
                (source_button(rect), "app.document.html_source"),
                (select_button(rect), "app.document.html_select"),
            ] {
                list.text_aligned(
                    button,
                    mochi_i18n::text(label),
                    TextStyle::Caption,
                    p.accent,
                    crate::ui::draw::Align::Center,
                );
            }
            let body = Rect::new(rect.left, header.bottom, rect.right, rect.bottom);
            if self.embeds.is_active(&key) {
                self.embeds.paint(&key, list, body, area, p);
            } else {
                list.text_aligned(
                    body,
                    mochi_i18n::text("app.document.html_run"),
                    TextStyle::Body,
                    p.accent,
                    crate::ui::draw::Align::Center,
                );
            }
        }
        list.pop_clip();
    }

    pub fn embed_action(&self, area: Rect, scroll: f32, x: f32, y: f32) -> Option<EmbedAction> {
        if !area.contains(x, y) {
            return None;
        }
        self.sync_embeds();
        for line in &self.live.layout.lines {
            if line.decoration != document::Decoration::Interactive {
                continue;
            }
            let rect = self.embed_rect(line, area, scroll);
            if !rect.contains(x, y) {
                continue;
            }
            let block = &self.live.parsed.blocks[line.block];
            if source_button(rect).contains(x, y) {
                return Some(EmbedAction::Source(block.start..block.end));
            }
            if y < rect.top + 36.0 {
                return Some(EmbedAction::Select(block.start..block.end));
            }
            let cache = self.embed_cache.borrow();
            let spec = cache.blocks.get(&line.block)?;
            if y >= rect.top + 36.0 && !self.embeds.is_active(&spec.key) {
                return Some(EmbedAction::Run(spec.key.clone(), spec.html.clone()));
            }
        }
        None
    }
}

fn source_button(rect: Rect) -> Rect {
    let select = select_button(rect);
    Rect::new(
        select.left - 4.0 - select.width(),
        select.top,
        select.left - 4.0,
        select.bottom,
    )
}

fn select_button(rect: Rect) -> Rect {
    let width = ((rect.width() - 12.0) * 0.5).clamp(1.0, 66.0);
    Rect::new(
        rect.right - 4.0 - width,
        rect.top + 4.0,
        rect.right - 4.0,
        rect.top + 32.0,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::{draw::DrawCmd, interactive};

    const HTML: &str = r#"<html><head><meta name="mochi-interactive" content="height=240"><title>计数</title></head><body><p id="value">0</p><button id="step">+1</button><script>let n=0;document.getElementById('step').onclick=()=>{document.getElementById('value').textContent=String(++n);};</script></body></html>"#;

    fn source() -> String {
        format!("前文\n\n```mochi-interactive\n{HTML}\n```\n\n后文\n")
    }

    fn paint(pane: &mut DocPane, source: &str) -> (Rect, DrawList) {
        let area = Rect::from_size(0.0, 0.0, 760.0, 900.0);
        pane.ensure(area, Some(0), Some(source), None);
        let mut list = DrawList::new();
        pane.paint(&mut list, area, 0.0, theme::tokens().palette(false));
        pane.embeds.end_frame();
        (area, list)
    }

    #[test]
    fn document_html_renders_and_runs_without_exposing_source() {
        let mut pane = DocPane::default();
        let source = source();
        let (area, list) = paint(&mut pane, &source);
        assert_eq!(pane.embeds.len(), 1);
        assert!(!list
            .cmds()
            .iter()
            .any(|cmd| matches!(cmd, DrawCmd::Text { text, .. } if text.contains("<script>"))));
        let cache = pane.embed_cache.borrow();
        let spec = cache.blocks.values().next().unwrap();
        let state = pane.embeds.get(&spec.key).unwrap();
        drop(cache);
        assert!(state.started());
        assert!(state.errors().is_empty(), "{:?}", state.errors());
        let bounds = state.last_area().unwrap();
        assert_eq!(bounds.height(), 240.0);
        let button = state.element_by_id("step").unwrap();
        let (entries, _, _) = state.layout_entries(bounds);
        let rect = entries
            .into_iter()
            .find(|(_, hit)| {
                *hit == interactive::Hit::Element(button, interactive::Control::Button)
            })
            .unwrap()
            .0;
        let at = (
            (rect.left + rect.right) * 0.5,
            (rect.top + rect.bottom) * 0.5,
        );
        assert!(pane.embeds.press(at.0, at.1));
        pane.embeds.release(Some(at));
        assert_eq!(state.dom().text_content(), "1+1");

        let line = pane
            .live
            .layout
            .lines
            .iter()
            .find(|l| l.decoration == document::Decoration::Interactive)
            .unwrap();
        let card = pane.embed_rect(line, area, 0.0);
        assert!(matches!(
            pane.embed_action(area, 0.0, card.right - 100.0, card.top + 15.0),
            Some(EmbedAction::Source(_))
        ));
        assert!(matches!(
            pane.embed_action(area, 0.0, card.right - 35.0, card.top + 15.0),
            Some(EmbedAction::Select(_))
        ));
    }

    #[test]
    fn document_html_keeps_progress_on_text_edits_and_restarts_changed_source() {
        let mut pane = DocPane::default();
        let source = source();
        paint(&mut pane, &source);
        let key = pane
            .embed_cache
            .borrow()
            .blocks
            .values()
            .next()
            .unwrap()
            .key
            .clone();
        let original = pane.embeds.get(&key).unwrap();
        paint(&mut pane, &format!("新增说明\n\n{source}"));
        assert_eq!(pane.embeds.get(&key).unwrap(), original);
        paint(&mut pane, &source.replace(">0</p>", ">5</p>"));
        assert!(pane.embeds.get(&key).is_none());
        assert_eq!(pane.embeds.len(), 1);
        paint(&mut pane, "演示已删除");
        assert!(pane.embeds.is_empty());
    }

    #[test]
    fn document_html_stop_is_stable_and_offscreen_demos_do_not_start() {
        let mut pane = DocPane::default();
        let source = source();
        paint(&mut pane, &source);
        let key = pane
            .embed_cache
            .borrow()
            .blocks
            .values()
            .next()
            .unwrap()
            .key
            .clone();
        pane.embeds.stop(&key);
        paint(&mut pane, &source);
        assert!(pane.embeds.is_empty());

        let mut offscreen = DocPane::default();
        paint(
            &mut offscreen,
            &format!("{}{}", "很长的前文\n\n".repeat(100), source),
        );
        assert!(offscreen.embeds.is_empty());
    }

    #[test]
    fn document_html_is_atomic_and_copy_delete_undo_preserve_source() {
        let source = source();
        let mut buffer = TextBuffer::new(&source);
        let parsed = document::parse_ranged(&source);
        let block = parsed
            .blocks
            .iter()
            .find(|b| matches!(b.block, document::Block::Interactive(_)))
            .unwrap();
        buffer.set_cursor(block.start, false);
        buffer.set_cursor(block.end, true);
        assert_eq!(
            crate::ui::rich::selected_markdown(&buffer),
            source[block.start..block.end]
        );
        crate::ui::rich::insert(&mut buffer, "");
        assert!(!buffer.text().contains("<html>"));
        assert!(buffer.text().contains("前文"));
        assert!(buffer.text().contains("后文"));
        assert!(buffer.undo());
        assert_eq!(buffer.text(), source);
        buffer.set_cursor(block.end, false);
        crate::ui::rich::insert(&mut buffer, "补充");
        assert_eq!(
            &buffer.text()[block.start..block.end],
            &source[block.start..block.end]
        );
        assert!(buffer.undo());
        assert_eq!(buffer.text(), source);
        let mut pane = DocPane::default();
        paint(&mut pane, &source);
        buffer.set_cursor(block.start, false);
        buffer.set_cursor(block.end, true);
        assert!(pane.live.enter_after_selected_atomic(&mut buffer));
        assert!(buffer.text().contains(HTML));
        assert!(buffer.undo());
        assert_eq!(buffer.text(), source);
        buffer.set_cursor(block.end, false);
        crate::ui::rich::delete(&mut buffer, true, &parsed);
        assert!(!buffer.text().contains(HTML));
        assert!(buffer.undo());
        assert_eq!(buffer.text(), source);
    }

    #[test]
    fn only_complete_declared_html_is_a_document_demo() {
        for language in ["html", "mochi-interactive"] {
            let parsed = document::parse_ranged(&format!("```{language}\n{HTML}\n```\n"));
            assert!(matches!(
                parsed.blocks[0].block,
                document::Block::Interactive(_)
            ));
        }
        for source in [
            "```html\n<p>普通代码</p>\n```\n",
            "```mochi-interactive\n<html><body>未完成\n```\n",
            "```mochi-interactive\n<html><body></body></html>\n",
        ] {
            assert!(!document::parse_ranged(source)
                .blocks
                .iter()
                .any(|b| matches!(b.block, document::Block::Interactive(_))));
        }
    }
}
