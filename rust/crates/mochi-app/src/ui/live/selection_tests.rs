use super::*;
use crate::ui::draw::DrawCmd;

#[test]
fn selecting_inline_breaks_marks_each_preceding_row_including_empty_rows() {
    let source = "A<br><br>B";
    let live = layout(source, None, 600.0, &|_| None);
    let area = Rect::from_size(0.0, 0.0, 720.0, 300.0);
    let mut list = DrawList::new();
    paint_selection(
        &mut list,
        area,
        &live,
        1..9,
        0.0,
        theme::tokens().palette(false),
    );
    let bands = list
        .cmds()
        .iter()
        .filter_map(|command| match command {
            DrawCmd::RectAlpha { rect, .. } => Some(*rect),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(bands.len(), 2);
    for (band, line) in bands.iter().zip(&live.layout.lines) {
        assert_eq!(band.top, line.y);
        assert!((band.width() - line.style.font_size() * 0.4).abs() < 0.001);
    }
}

#[test]
fn image_selection_matches_the_bitmap_at_natural_and_explicit_sizes() {
    let area = Rect::from_size(20.0, 30.0, 720.0, 650.0);
    for source in [
        "![小图](photo.png)\n",
        "<img src=\"photo.png\" alt=\"放大\" width=\"400\">\n",
        "<img src=\"photo.png\" width=\"60%\">\n",
    ] {
        let live = layout(source, None, document::content_width(area), &|_| {
            Some((200, 100))
        });
        for scroll in [0.0, 14.0] {
            let mut content = DrawList::new();
            document::paint(
                &mut content,
                area,
                &live.layout,
                scroll,
                theme::tokens().palette(false),
            );
            let bitmap = content
                .cmds()
                .iter()
                .find_map(|command| match command {
                    DrawCmd::Image { rect, fill, .. } => {
                        assert!(*fill, "the renderer must honor the layout's explicit size");
                        Some(*rect)
                    }
                    _ => None,
                })
                .unwrap();
            let mut selection = DrawList::new();
            paint_selection(
                &mut selection,
                area,
                &live,
                0..source.len(),
                scroll,
                theme::tokens().palette(false),
            );
            let borders: Vec<_> = selection
                .cmds()
                .iter()
                .filter_map(|command| match command {
                    DrawCmd::RoundedBorder { rect, .. } => Some(*rect),
                    _ => None,
                })
                .collect();
            assert_eq!(
                borders,
                vec![bitmap],
                "selection must not surround the whole text row"
            );
            assert!((bitmap.width() / bitmap.height() - 2.0).abs() < 0.02);
        }
    }
}

#[test]
fn selected_divider_has_visible_feedback_without_affecting_other_blocks() {
    let source = "正文\n\n---\n\n后文\n";
    let area = Rect::from_size(0.0, 0.0, 720.0, 650.0);
    let live = layout(source, None, document::content_width(area), &|_| None);
    let divider = live
        .parsed
        .blocks
        .iter()
        .find(|block| matches!(block.block, Block::Divider))
        .unwrap();
    let mut list = DrawList::new();
    paint_selection(
        &mut list,
        area,
        &live,
        divider.start..divider.end + 1,
        0.0,
        theme::tokens().palette(false),
    );
    let bands: Vec<_> = list
        .cmds()
        .iter()
        .filter_map(|command| match command {
            DrawCmd::RectAlpha { rect, .. } => Some(*rect),
            _ => None,
        })
        .collect();
    assert_eq!(bands.len(), 1);
    assert_eq!(bands[0].width(), document::content_width(area));
    assert_eq!(bands[0].height(), 9.0);
}

#[test]
fn thin_images_keep_their_aspect_ratio_instead_of_stretching_to_a_minimum_height() {
    let live = layout("![细长图](line.png)", None, 600.0, &|_| Some((600, 6)));
    let image = live
        .layout
        .lines
        .iter()
        .find(|line| line.decoration == document::Decoration::Image)
        .unwrap();
    assert_eq!(image.height, 6.0);
    let area = Rect::from_size(0.0, 0.0, 350.0, 400.0);
    let frame = document::image_frame(image, area, 0.0);
    assert!((frame.width() / frame.height() - 100.0).abs() < 0.001);
}
