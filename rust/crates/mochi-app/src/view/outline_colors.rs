//! 将文档 Sidecar 中的标题颜色按文本锚点应用到大纲。
use super::*;

impl DocPane {
    pub fn load_outline_colors(&mut self, path: Option<&Path>) -> anyhow::Result<()> {
        let same_document = self.outline_color_document.as_deref() == path;
        if same_document
            && self
                .outline_color_retry_at
                .is_none_or(|attempt| attempt.elapsed() < std::time::Duration::from_secs(2))
        {
            return Ok(());
        }
        self.outline_colors.clear();
        self.outline_color_starts.clear();
        self.outline_color_headings.clear();
        self.outline_color_generation = None;
        self.outline_color_document = path.map(Path::to_path_buf);
        if let Some(path) = path {
            match mochi_core::sidecars::load_outline_colors(&path.to_string_lossy()) {
                Ok(file) => self.outline_colors = file.headings,
                Err(error) => {
                    // Retry transient failures on later paints; report once per
                    // document instead of adding a notification every frame.
                    let reported = same_document && self.outline_color_retry_at.is_some();
                    self.outline_color_retry_at = Some(std::time::Instant::now());
                    return if reported { Ok(()) } else { Err(error) };
                }
            }
        }
        self.outline_color_retry_at = None;
        Ok(())
    }

    pub fn update_outline_colors_for(
        &mut self,
        path: &Path,
        colors: &[mochi_core::sidecars::HeadingColor],
    ) {
        if self.outline_color_document.as_deref() == Some(path) {
            self.outline_color_retry_at = None;
            self.update_outline_colors(colors.to_vec());
        }
    }

    pub fn update_outline_colors(&mut self, colors: Vec<mochi_core::sidecars::HeadingColor>) {
        self.outline_colors = colors;
        self.outline_color_generation = None;
        self.apply_outline_colors();
    }

    pub fn apply_outline_colors(&mut self) {
        let generation = self.key.map(|(_, _, _, generation, _)| generation);
        if self.outline_color_generation != generation {
            self.outline_color_starts.clear();
            self.outline_color_headings = self
                .live
                .parsed
                .blocks
                .iter()
                .filter_map(|block| {
                    matches!(
                        block.block,
                        document::Block::Heading { .. }
                            | document::Block::Aligned { level: 1..=6, .. }
                    )
                    .then_some(block.start)
                })
                .collect();
            for resolved in crate::ui::heading_colors::resolve(
                self.live.source(),
                &self.live.parsed,
                &self.outline_colors,
            ) {
                let entry = &mut self.outline_colors[resolved.index];
                entry.anchor = resolved.anchor;
                self.outline_color_starts
                    .insert(resolved.start, entry.color);
            }
            self.outline_color_generation = generation;
        }
        let starts = &self.outline_color_headings;
        let apply = |headings: &mut [document::Heading], first: usize| {
            for (heading, start) in headings.iter_mut().zip(starts.iter().skip(first)) {
                heading.color = self.outline_color_starts.get(start).copied();
            }
        };
        let first = starts.partition_point(|&start| {
            self.live
                .parsed
                .blocks
                .get(self.layout_blocks.start)
                .is_some_and(|block| start < block.start)
        });
        apply(&mut self.live.layout.headings, first);
        if let Some(plan) = &mut self.chunk_plan {
            apply(&mut plan.headings, 0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mochi_core::sidecars::HeadingColor;

    #[test]
    fn cached_panes_update_only_the_matching_document_and_follow_new_offsets() {
        let source = "# 初始\n\n## 目标\n\n正文\n";
        let colors = vec![HeadingColor {
            anchor: crate::ui::heading_colors::create(source, 1).unwrap(),
            color: 0x2878c7,
        }];
        let path = Path::new("shared.mc");
        let area = Rect::new(0.0, 0.0, 900.0, 600.0);
        let mut panes = [DocPane::default(), DocPane::default(), DocPane::default()];
        for (index, pane) in panes.iter_mut().enumerate() {
            let document = if index == 2 {
                Path::new("other.mc")
            } else {
                path
            };
            pane.set_code_document(document);
            pane.outline_color_document = Some(document.to_path_buf());
            pane.ensure(area, Some(index), Some(source), None);
            pane.update_outline_colors_for(path, &colors);
        }
        for pane in &panes[..2] {
            assert_eq!(pane.headings()[1].color, Some(0x2878c7));
        }
        assert_eq!(panes[2].headings()[1].color, None);
        let changed = format!("# 新增😀\n\n{source}");
        panes[1].ensure(area, Some(1), Some(&changed), None);
        panes[1].apply_outline_colors();
        assert_eq!(panes[1].headings()[2].color, Some(0x2878c7));
        assert_eq!(panes[1].headings()[1].color, None);
        for pane in &mut panes {
            pane.update_outline_colors_for(path, &[]);
        }
        assert!(panes.iter().all(|pane| pane
            .headings()
            .iter()
            .all(|heading| heading.color.is_none())));
    }

    #[test]
    fn a_failed_load_can_retry_the_same_path_after_metadata_is_repaired() {
        let root_dir = tempfile::tempdir().unwrap();
        let root = root_dir.path().to_path_buf();
        let path = root.join("note.mc");
        let sidecar = PathBuf::from(mochi_core::sidecars::outline_color_sidecar_path(
            &path.to_string_lossy(),
        ));
        let directory = sidecar.parent().unwrap();
        std::fs::create_dir(directory).unwrap();
        std::fs::write(&sidecar, "{broken").unwrap();
        let mut pane = DocPane::default();
        assert!(pane.load_outline_colors(Some(&path)).is_err());
        let source = "# 目标\n";
        let colors = vec![HeadingColor {
            anchor: crate::ui::heading_colors::create(source, 0).unwrap(),
            color: 0x2878c7,
        }];
        let file = mochi_core::sidecars::OutlineColorFile {
            version: 1,
            source_path: path.to_string_lossy().into_owned(),
            headings: colors.clone(),
        };
        std::fs::write(&sidecar, serde_json::to_vec(&file).unwrap()).unwrap();
        pane.outline_color_retry_at =
            Some(std::time::Instant::now() - std::time::Duration::from_secs(3));
        pane.load_outline_colors(Some(&path)).unwrap();
        assert_eq!(pane.outline_colors, colors);
        assert!(pane.outline_color_retry_at.is_none());
        std::fs::remove_file(&sidecar).unwrap();
        std::fs::remove_dir(directory).unwrap();
        std::fs::remove_dir(root).unwrap();
    }
}
