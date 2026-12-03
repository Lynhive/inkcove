use anyhow::{ensure, Result};

use super::xml::{is_valid_xml_char, Content, Element, MindMapDocument};

/// Explicit side assignment used by FreeMind and Freeplane nodes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NodePosition {
    Left,
    Right,
}

impl NodePosition {
    fn as_str(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Right => "right",
        }
    }

    fn parse(value: &str) -> Option<Self> {
        match value {
            "left" => Some(Self::Left),
            "right" => Some(Self::Right),
            _ => None,
        }
    }
}

impl MindMapDocument {
    /// Resolves a tree path. The empty path is the map's one top-level `<node>`;
    /// each following index counts only direct `<node>` children in document order.
    pub fn node_at(&self, path: &[usize]) -> Option<&Element> {
        let mut node = self.top_node()?;
        for &index in path {
            node = direct_node(node, index)?;
        }
        Some(node)
    }

    pub fn node_at_mut(&mut self, path: &[usize]) -> Option<&mut Element> {
        let mut node = self.top_node_mut()?;
        for &index in path {
            node = direct_node_mut(node, index)?;
        }
        Some(node)
    }

    /// Returns the display text, preferring Freeplane's rich node title over `TEXT`.
    pub fn node_title(&self, path: &[usize]) -> Option<String> {
        let node = self.node_at(path)?;
        rich_node_title(node).or_else(|| node.attribute("TEXT").map(str::to_owned))
    }

    /// Returns direct child paths in document order. An invalid node path returns `None`.
    pub fn node_children(&self, path: &[usize]) -> Option<Vec<Vec<usize>>> {
        let node = self.node_at(path)?;
        Some(
            node.child_elements_named("node")
                .enumerate()
                .map(|(index, _)| {
                    let mut child_path = path.to_vec();
                    child_path.push(index);
                    child_path
                })
                .collect(),
        )
    }

    pub fn node_id(&self, path: &[usize]) -> Option<&str> {
        self.node_at(path)?.attribute("ID")
    }

    pub fn node_attribute(&self, path: &[usize], name: &str) -> Option<&str> {
        self.node_at(path)?.attribute(name)
    }

    pub fn set_node_attribute(
        &mut self,
        path: &[usize],
        name: &str,
        value: Option<&str>,
    ) -> Result<()> {
        if let Some(val) = value {
            validate_xml_text(val, "node attribute")?;
        }
        let node = self
            .node_at_mut(path)
            .ok_or_else(|| anyhow::anyhow!("node path does not exist"))?;
        if let Some(val) = value {
            node.set_attribute(name, val);
        } else {
            node.remove_attribute(name);
        }
        Ok(())
    }

    /// Returns false for a valid node without a true `FOLDED` attribute.
    pub fn node_folded(&self, path: &[usize]) -> Option<bool> {
        Some(
            self.node_at(path)?
                .attribute("FOLDED")
                .is_some_and(|value| value.eq_ignore_ascii_case("true")),
        )
    }

    /// Returns the explicit FreeMind side, or `None` if absent or unrecognized.
    pub fn node_position(&self, path: &[usize]) -> Option<NodePosition> {
        NodePosition::parse(self.node_at(path)?.attribute("POSITION")?)
    }

    /// Returns the trimmed `LINK` attribute on the node when non-empty.
    pub fn node_link(&self, path: &[usize]) -> Option<&str> {
        self.node_at(path)?
            .attribute("LINK")
            .map(str::trim)
            .filter(|value| !value.is_empty())
    }

    /// Sets or clears the FreeMind/Freeplane `LINK` attribute (supports `inkcove://` and web URLs).
    pub fn set_link(&mut self, path: &[usize], link: Option<&str>) -> Result<()> {
        let trimmed = link.map(str::trim).filter(|value| !value.is_empty());
        if let Some(url) = trimmed {
            validate_xml_text(url, "node link")?;
        }
        let node = self
            .node_at_mut(path)
            .ok_or_else(|| anyhow::anyhow!("node path does not exist"))?;
        if let Some(url) = trimmed {
            node.set_attribute("LINK", url);
        } else {
            node.remove_attribute("LINK");
        }
        Ok(())
    }

    /// Moves a subtree under `target_parent_path` (or flips root branch side) and returns its new path.
    pub fn reparent_node(
        &mut self,
        source_path: &[usize],
        target_parent_path: &[usize],
        new_side: Option<NodePosition>,
    ) -> Result<Vec<usize>> {
        let (&selected_index, source_parent) = source_path
            .split_last()
            .ok_or_else(|| anyhow::anyhow!("the map root node cannot be reparented"))?;
        ensure!(
            !target_parent_path.starts_with(source_path),
            "cannot reparent a node onto itself or its descendant"
        );
        ensure!(
            self.node_at(source_path).is_some(),
            "source node path does not exist"
        );
        ensure!(
            self.node_at(target_parent_path).is_some(),
            "target parent node path does not exist"
        );
        ensure!(
            !(self.node_attribute(source_path, "MOCHI_KIND") == Some("heading")
                && self.node_attribute(target_parent_path, "MOCHI_KIND") == Some("list")),
            "cannot reparent a heading node under a list node"
        );

        if source_parent == target_parent_path {
            if target_parent_path.is_empty() {
                let desired = new_side
                    .or_else(|| self.node_position(source_path))
                    .unwrap_or(NodePosition::Right);
                if self.node_position(source_path) != Some(desired) {
                    if let Some(node) = self.node_at_mut(source_path) {
                        set_subtree_position(node, desired);
                    }
                }
            }
            return Ok(source_path.to_vec());
        }

        let mut adjusted_target = target_parent_path.to_vec();
        if adjusted_target.len() > source_parent.len()
            && adjusted_target[..source_parent.len()] == *source_parent
            && adjusted_target[source_parent.len()] > selected_index
        {
            adjusted_target[source_parent.len()] -= 1;
        }

        let moved_content = {
            let parent = self
                .node_at_mut(source_parent)
                .ok_or_else(|| anyhow::anyhow!("source parent node path does not exist"))?;
            let content_index = direct_node_content_index(parent, selected_index)
                .ok_or_else(|| anyhow::anyhow!("source node path does not exist"))?;
            parent.content.remove(content_index)
        };
        let Content::Element(mut moved_node) = moved_content else {
            anyhow::bail!("removed mindmap content was not a node element");
        };

        let effective_side = if adjusted_target.is_empty() {
            new_side.unwrap_or_else(|| self.balanced_root_position())
        } else {
            self.inherited_position(&adjusted_target)
        };
        set_subtree_position(&mut moved_node, effective_side);

        let target = self
            .node_at_mut(&adjusted_target)
            .ok_or_else(|| anyhow::anyhow!("adjusted target parent path does not exist"))?;
        target.remove_attribute("FOLDED");
        let index = direct_node_count(target);
        target.push_content(Content::Element(moved_node));
        adjusted_target.push(index);
        Ok(adjusted_target)
    }

    /// Moves a subtree immediately before (`after == false`) or after (`after == true`) `target_path`.
    pub fn move_node_relative(
        &mut self,
        source_path: &[usize],
        target_path: &[usize],
        after: bool,
    ) -> Result<Vec<usize>> {
        let (&source_index, source_parent) = source_path
            .split_last()
            .ok_or_else(|| anyhow::anyhow!("the map root node cannot be moved"))?;
        let (&target_index, target_parent) = target_path
            .split_last()
            .ok_or_else(|| anyhow::anyhow!("cannot insert before or after the map root node"))?;
        ensure!(
            source_path != target_path && !target_path.starts_with(source_path),
            "cannot move a node relative to itself or its descendant"
        );
        ensure!(
            self.node_at(source_path).is_some(),
            "source node path does not exist"
        );
        ensure!(
            self.node_at(target_path).is_some(),
            "target node path does not exist"
        );
        ensure!(
            !(self.node_attribute(source_path, "MOCHI_KIND") == Some("heading")
                && self.node_attribute(target_parent, "MOCHI_KIND") == Some("list")),
            "cannot move a heading node under a list node"
        );

        let target_side = if target_parent.is_empty() {
            self.node_position(target_path)
                .unwrap_or(NodePosition::Right)
        } else {
            self.inherited_position(target_parent)
        };

        let mut adjusted_parent = target_parent.to_vec();
        let mut adjusted_target_index = target_index;
        if source_parent == target_parent {
            if source_index < target_index {
                adjusted_target_index -= 1;
            }
        } else if adjusted_parent.len() > source_parent.len()
            && adjusted_parent[..source_parent.len()] == *source_parent
            && adjusted_parent[source_parent.len()] > source_index
        {
            adjusted_parent[source_parent.len()] -= 1;
        }

        let moved_content = {
            let parent = self
                .node_at_mut(source_parent)
                .ok_or_else(|| anyhow::anyhow!("source parent node path does not exist"))?;
            let content_index = direct_node_content_index(parent, source_index)
                .ok_or_else(|| anyhow::anyhow!("source node path does not exist"))?;
            parent.content.remove(content_index)
        };
        let Content::Element(mut moved_node) = moved_content else {
            anyhow::bail!("removed mindmap content was not a node element");
        };
        set_subtree_position(&mut moved_node, target_side);

        let insert_node_index = if after {
            adjusted_target_index + 1
        } else {
            adjusted_target_index
        };
        let parent = self
            .node_at_mut(&adjusted_parent)
            .ok_or_else(|| anyhow::anyhow!("adjusted parent node path does not exist"))?;
        let count = direct_node_count(parent);
        if insert_node_index >= count {
            parent.push_content(Content::Element(moved_node));
        } else {
            let content_pos = direct_node_content_index(parent, insert_node_index)
                .ok_or_else(|| anyhow::anyhow!("insert position does not exist"))?;
            parent
                .content
                .insert(content_pos, Content::Element(moved_node));
        }
        adjusted_parent.push(insert_node_index.min(count));
        Ok(adjusted_parent)
    }

    /// Reorders `path` up (`delta < 0`) or down (`delta > 0`) among siblings on the same visual side.
    pub fn move_sibling_by(&mut self, path: &[usize], delta: isize) -> Result<Vec<usize>> {
        let (_, parent_path) = path
            .split_last()
            .ok_or_else(|| anyhow::anyhow!("the map root node cannot have siblings"))?;
        if delta == 0 {
            return Ok(path.to_vec());
        }
        let my_side = self.node_position(path).unwrap_or(NodePosition::Right);
        let siblings: Vec<Vec<usize>> = self
            .node_children(parent_path)
            .unwrap_or_default()
            .into_iter()
            .filter(|sib| {
                if parent_path.is_empty() {
                    self.node_position(sib).unwrap_or(NodePosition::Right) == my_side
                } else {
                    true
                }
            })
            .collect();
        let Some(pos) = siblings.iter().position(|sib| sib.as_slice() == path) else {
            return Ok(path.to_vec());
        };
        let Some(target_pos) = pos
            .checked_add_signed(delta)
            .filter(|&i| i < siblings.len())
        else {
            return Ok(path.to_vec());
        };
        self.move_node_relative(path, &siblings[target_pos], delta > 0)
    }

    /// Appends a child node with a caller-specified ID and optional position.
    pub fn add_child_with_id(
        &mut self,
        parent_path: &[usize],
        title: &str,
        id: &str,
        side: Option<NodePosition>,
    ) -> Result<Vec<usize>> {
        validate_title(title)?;
        validate_xml_text(id, "node id")?;
        let position = side.unwrap_or_else(|| {
            if parent_path.is_empty() {
                self.balanced_root_position()
            } else {
                self.inherited_position(parent_path)
            }
        });
        let parent = self
            .node_at_mut(parent_path)
            .ok_or_else(|| anyhow::anyhow!("parent node path does not exist"))?;
        let index = direct_node_count(parent);
        let mut child = new_node(title, id);
        child.set_attribute("POSITION", position.as_str());
        parent.push_content(Content::Element(child));
        let mut new_path = parent_path.to_vec();
        new_path.push(index);
        Ok(new_path)
    }

    /// Appends a child node and returns its new path.
    pub fn add_child(&mut self, parent_path: &[usize], title: &str) -> Result<Vec<usize>> {
        validate_title(title)?;
        let id = self.next_node_id();
        let position = if parent_path.is_empty() {
            self.balanced_root_position()
        } else {
            self.inherited_position(parent_path)
        };
        let parent = self
            .node_at_mut(parent_path)
            .ok_or_else(|| anyhow::anyhow!("parent node path does not exist"))?;
        let index = direct_node_count(parent);
        let mut child = new_node(title, &id);
        child.set_attribute("POSITION", position.as_str());
        parent.push_content(Content::Element(child));
        let mut new_path = parent_path.to_vec();
        new_path.push(index);
        Ok(new_path)
    }

    /// Inserts a sibling immediately after the selected node and returns its new path.
    pub fn add_sibling(&mut self, path: &[usize], title: &str) -> Result<Vec<usize>> {
        validate_title(title)?;
        let (&selected_index, parent_path) = path
            .split_last()
            .ok_or_else(|| anyhow::anyhow!("the map root node cannot have a sibling"))?;
        let position = self.node_position(path);
        let mochi_kind = self.node_attribute(path, "MOCHI_KIND").map(str::to_owned);
        let mochi_slot = self.node_attribute(path, "MOCHI_SLOT").map(str::to_owned);
        let mochi_marker = self
            .node_attribute(path, "MOCHI_MARKER")
            .map(next_sibling_list_marker);
        let id = self.next_node_id();
        let parent = self
            .node_at_mut(parent_path)
            .ok_or_else(|| anyhow::anyhow!("parent node path does not exist"))?;
        let insert_after = direct_node_content_index(parent, selected_index)
            .ok_or_else(|| anyhow::anyhow!("selected node path does not exist"))?;
        let mut sibling = new_node(title, &id);
        if let Some(position) = position {
            sibling.set_attribute("POSITION", position.as_str());
        }
        if let Some(kind) = mochi_kind.as_deref() {
            if matches!(kind, "heading" | "list") {
                sibling.set_attribute("MOCHI_KIND", kind);
            }
        }
        if let Some(slot) = mochi_slot.as_deref() {
            sibling.set_attribute("MOCHI_SLOT", slot);
        }
        if let Some(marker) = mochi_marker.as_deref() {
            sibling.set_attribute("MOCHI_MARKER", marker);
        }
        parent
            .content
            .insert(insert_after + 1, Content::Element(sibling));
        let mut new_path = parent_path.to_vec();
        new_path.push(selected_index + 1);
        Ok(new_path)
    }

    /// Removes a node. The map's top-level node is required and cannot be removed.
    pub fn remove_node(&mut self, path: &[usize]) -> Result<()> {
        let (&selected_index, parent_path) = path
            .split_last()
            .ok_or_else(|| anyhow::anyhow!("the map root node cannot be removed"))?;
        let parent = self
            .node_at_mut(parent_path)
            .ok_or_else(|| anyhow::anyhow!("parent node path does not exist"))?;
        let content_index = direct_node_content_index(parent, selected_index)
            .ok_or_else(|| anyhow::anyhow!("selected node path does not exist"))?;
        parent.content.remove(content_index);
        Ok(())
    }

    /// Updates both `TEXT` and rich node content so an old rich title cannot shadow it.
    pub fn set_title(&mut self, path: &[usize], title: &str) -> Result<()> {
        validate_title(title)?;
        let node = self
            .node_at_mut(path)
            .ok_or_else(|| anyhow::anyhow!("node path does not exist"))?;
        node.set_attribute("TEXT", title);
        node.content.retain(|item| {
            !matches!(
                item,
                Content::Element(element)
                    if local_name(&element.name) == "richcontent"
                        && element.attribute("TYPE") == Some("NODE")
            )
        });
        Ok(())
    }

    pub fn set_folded(&mut self, path: &[usize], folded: bool) -> Result<()> {
        let node = self
            .node_at_mut(path)
            .ok_or_else(|| anyhow::anyhow!("node path does not exist"))?;
        if folded {
            node.set_attribute("FOLDED", "true");
        } else {
            node.remove_attribute("FOLDED");
        }
        Ok(())
    }

    pub fn set_position(&mut self, path: &[usize], position: Option<NodePosition>) -> Result<()> {
        let node = self
            .node_at_mut(path)
            .ok_or_else(|| anyhow::anyhow!("node path does not exist"))?;
        if let Some(position) = position {
            node.set_attribute("POSITION", position.as_str());
        } else {
            node.remove_attribute("POSITION");
        }
        Ok(())
    }

    fn next_node_id(&self) -> String {
        let mut next = 1u64;
        loop {
            let candidate = format!("ID_{next}");
            if !element_has_id(&self.root, &candidate) {
                return candidate;
            }
            next = next.checked_add(1).unwrap_or(1);
        }
    }

    fn balanced_root_position(&self) -> NodePosition {
        let (mut left, mut right) = (0usize, 0usize);
        for child_path in self.node_children(&[]).into_iter().flatten() {
            match self
                .node_position(&child_path)
                .unwrap_or(NodePosition::Right)
            {
                NodePosition::Left => left += 1,
                NodePosition::Right => right += 1,
            }
        }
        if left < right {
            NodePosition::Left
        } else {
            NodePosition::Right
        }
    }

    fn inherited_position(&self, node_path: &[usize]) -> NodePosition {
        (1..=node_path.len())
            .rev()
            .find_map(|length| self.node_position(&node_path[..length]))
            .unwrap_or(NodePosition::Right)
    }
}

fn new_node(title: &str, id: &str) -> Element {
    let mut node = Element::new("node");
    node.set_attribute("TEXT", title);
    node.set_attribute("ID", id);
    node
}

fn next_sibling_list_marker(marker: &str) -> String {
    if matches!(marker, "- [x] " | "- [X] ") {
        return "- [ ] ".to_owned();
    }
    let digits = marker.chars().take_while(|c| c.is_ascii_digit()).count();
    if digits > 0 {
        if let Ok(num) = marker[..digits].parse::<u64>() {
            return format!("{}{}", num.saturating_add(1), &marker[digits..]);
        }
    }
    marker.to_owned()
}

fn validate_title(title: &str) -> Result<()> {
    validate_xml_text(title, "node title")
}

fn validate_xml_text(text: &str, label: &str) -> Result<()> {
    ensure!(
        text.chars().all(is_valid_xml_char),
        "{label} contains a character forbidden by XML 1.0"
    );
    Ok(())
}

fn set_subtree_position(node: &mut Element, position: NodePosition) {
    node.set_attribute("POSITION", position.as_str());
    for item in &mut node.content {
        if let Content::Element(child) = item {
            if child.name == "node" {
                set_subtree_position(child, position);
            }
        }
    }
}

fn direct_node(element: &Element, index: usize) -> Option<&Element> {
    element.child_elements_named("node").nth(index)
}

fn direct_node_mut(element: &mut Element, index: usize) -> Option<&mut Element> {
    element
        .content
        .iter_mut()
        .filter_map(|item| match item {
            Content::Element(child) if child.name == "node" => Some(child),
            _ => None,
        })
        .nth(index)
}

fn direct_node_count(element: &Element) -> usize {
    element.child_elements_named("node").count()
}

fn direct_node_content_index(element: &Element, index: usize) -> Option<usize> {
    element
        .content
        .iter()
        .enumerate()
        .filter_map(|(content_index, item)| match item {
            Content::Element(child) if child.name == "node" => Some(content_index),
            _ => None,
        })
        .nth(index)
}

fn rich_node_title(node: &Element) -> Option<String> {
    let richcontent = node.child_elements().find(|element| {
        local_name(&element.name) == "richcontent" && element.attribute("TYPE") == Some("NODE")
    })?;
    let body = find_element(richcontent, "body").unwrap_or(richcontent);
    let mut output = String::new();
    collect_rendered_text(body, &mut output);
    let output = output.trim().to_owned();
    (!output.is_empty()).then_some(output)
}

fn find_element<'a>(element: &'a Element, name: &str) -> Option<&'a Element> {
    if local_name(&element.name) == name {
        return Some(element);
    }
    element
        .child_elements()
        .find_map(|child| find_element(child, name))
}

fn collect_rendered_text(element: &Element, output: &mut String) {
    let tag = local_name(&element.name);
    if matches!(tag, "head" | "style" | "script") {
        return;
    }
    if tag == "br" {
        push_line_break(output);
        return;
    }

    let is_block = matches!(
        tag,
        "p" | "div" | "li" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6"
    );
    if is_block && !output.is_empty() {
        push_line_break(output);
    }
    for item in &element.content {
        match item {
            Content::Text(text) | Content::CData(text) => append_collapsed_text(output, text),
            Content::Element(child) => collect_rendered_text(child, output),
            Content::Comment(_) | Content::ProcessingInstruction(_) => {}
        }
    }
    if is_block {
        push_line_break(output);
    }
}

fn append_collapsed_text(output: &mut String, text: &str) {
    for character in text.chars() {
        if character.is_whitespace() {
            if !output.is_empty() && !output.ends_with(' ') && !output.ends_with('\n') {
                output.push(' ');
            }
        } else {
            output.push(character);
        }
    }
}

fn push_line_break(output: &mut String) {
    while output.ends_with(' ') {
        output.pop();
    }
    if !output.is_empty() && !output.ends_with('\n') {
        output.push('\n');
    }
}

fn local_name(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

fn element_has_id(element: &Element, wanted: &str) -> bool {
    if element.attribute("ID") == Some(wanted) {
        return true;
    }
    element
        .child_elements()
        .any(|child| element_has_id(child, wanted))
}

#[cfg(test)]
mod operation_tests {
    use super::*;

    #[test]
    fn folded_false_removes_the_attribute_and_position_updates_in_place() {
        let mut document = MindMapDocument::new("Root");
        let child = document.add_child(&[], "Child").unwrap();
        document.set_folded(&child, true).unwrap();
        assert_eq!(document.node_folded(&child), Some(true));
        document.set_folded(&child, false).unwrap();
        assert_eq!(document.node_folded(&child), Some(false));
        document
            .set_position(&child, Some(NodePosition::Left))
            .unwrap();
        assert_eq!(document.node_position(&child), Some(NodePosition::Left));
    }

    #[test]
    fn title_edit_drops_only_rich_node_content() {
        let source = r#"<map version="1.0.1"><node TEXT="old" ID="ID_1"><richcontent TYPE="NODE"><html><body><p>old title</p></body></html></richcontent><richcontent TYPE="NOTE"><html><body>keep note</body></html></richcontent><future x="y"/></node></map>"#;
        let mut document = super::super::xml::parse(source).unwrap();
        document.set_title(&[], "新标题 & plain").unwrap();
        assert_eq!(document.node_title(&[]).as_deref(), Some("新标题 & plain"));
        let node = document.node_at(&[]).unwrap();
        assert_eq!(node.child_elements_named("richcontent").count(), 1);
        assert!(node.child_elements_named("future").next().is_some());
    }

    #[test]
    fn move_node_relative_and_sibling_offset_reorder_cleanly() {
        let mut doc = MindMapDocument::new("Root");
        let a = doc
            .add_child_with_id(&[], "一、引言", "S1", Some(NodePosition::Right))
            .unwrap();
        let b = doc
            .add_child_with_id(&[], "二、架构", "S2", Some(NodePosition::Right))
            .unwrap();
        let c = doc
            .add_child_with_id(&[], "三、实验", "S3", Some(NodePosition::Right))
            .unwrap();
        assert_eq!(
            (a.as_slice(), b.as_slice(), c.as_slice()),
            (&[0][..], &[1][..], &[2][..])
        );

        // Move "三、实验" ([2]) before "一、引言" ([0])
        let new_c = doc.move_node_relative(&[2], &[0], false).unwrap();
        assert_eq!(new_c, vec![0]);
        assert_eq!(doc.node_title(&[0]).as_deref(), Some("三、实验"));
        assert_eq!(doc.node_title(&[1]).as_deref(), Some("一、引言"));
        assert_eq!(doc.node_title(&[2]).as_deref(), Some("二、架构"));

        // Move "三、实验" ([0]) down by +1 sibling
        let down_c = doc.move_sibling_by(&[0], 1).unwrap();
        assert_eq!(down_c, vec![1]);
        assert_eq!(doc.node_title(&[0]).as_deref(), Some("一、引言"));
        assert_eq!(doc.node_title(&[1]).as_deref(), Some("三、实验"));
        assert_eq!(doc.node_title(&[2]).as_deref(), Some("二、架构"));
    }
}
