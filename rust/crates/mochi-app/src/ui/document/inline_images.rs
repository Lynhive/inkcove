//! Image atoms share text wrapping, painting and hit geometry.
use super::*;

#[derive(Debug, Clone, PartialEq)]
pub struct InlineImageLayout {
    pub run: usize,
    pub image: text::InlineImage,
}

pub(super) struct InlineWrappedLine {
    pub runs: Vec<Run>,
    pub visible_start: usize,
    pub height: f32,
    pub inline_images: Vec<InlineImageLayout>,
}

fn image_size(image: &text::InlineImage, available: f32, images: ImageSizer) -> (u16, u16) {
    let available = available.max(1.0).min(u16::MAX as f32);
    let requested_width = image
        .width
        .as_deref()
        .and_then(|value| crate::ui::editor_images::parse_width(value, available));
    let requested_height = image
        .height
        .as_deref()
        .and_then(|value| crate::ui::editor_images::parse_width(value, available));
    let natural = images(&image.src)
        .filter(|&(width, height)| width > 0 && height > 0)
        .map(|(width, height)| (width as f32, height as f32))
        .unwrap_or((96.0, 64.0));
    let (width, height) = match (requested_width, requested_height) {
        (Some(width), Some(height)) => (width, height),
        (Some(width), None) => (width, width * natural.1 / natural.0),
        (None, Some(height)) => (height * natural.0 / natural.1, height),
        (None, None) => natural,
    };
    let scale = (available / width.max(1.0))
        .min(1.0)
        .min(u16::MAX as f32 / height.max(1.0));
    (
        (width * scale).round().clamp(1.0, available) as u16,
        (height * scale).round().clamp(1.0, u16::MAX as f32) as u16,
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) fn wrap_inline_images(
    source: &str,
    style: TextStyle,
    width: f32,
    images: ImageSizer,
    references: &text::ReferenceContext,
    source_origin: usize,
    bold: bool,
    cell: bool,
) -> Vec<InlineWrappedLine> {
    let parsed = text::parse_inline_document_with_references(source, references);
    let mut descriptors = parsed.images.into_iter();
    let mut sized_images = Vec::new();
    let mut runs = parsed
        .spans
        .into_iter()
        .map(|span| span.run)
        .collect::<Vec<_>>();
    for run in &mut runs {
        if matches!(run.emphasis, Emphasis::Image { .. }) {
            if let Some(mut image) = descriptors.next() {
                let (width, height) = image_size(&image, width, images);
                run.emphasis = Emphasis::Image { width, height };
                image.source = image.source.start + source_origin..image.source.end + source_origin;
                sized_images.push(image);
            }
        } else if bold {
            run.emphasis = match run.emphasis {
                Emphasis::None => Emphasis::Bold,
                Emphasis::Italic => Emphasis::BoldItalic,
                Emphasis::Link => Emphasis::Styled {
                    fg: None,
                    bg: None,
                    flags: 33,
                },
                Emphasis::Styled { fg, bg, flags } => Emphasis::Styled {
                    fg,
                    bg,
                    flags: flags | 1,
                },
                other => other,
            };
        }
    }
    let wrapped = if cell {
        crate::ui::math_runs::wrap_cell_mapped(&runs, style, width)
    } else {
        crate::ui::math_runs::wrap_mapped(&runs, style, width)
    };
    let mut descriptors = sized_images.into_iter();
    wrapped
        .into_iter()
        .map(|(runs, visible_start)| {
            let inline_images = runs
                .iter()
                .enumerate()
                .filter(|(_, run)| matches!(run.emphasis, Emphasis::Image { .. }))
                .filter_map(|(run, _)| {
                    descriptors
                        .next()
                        .map(|image| InlineImageLayout { run, image })
                })
                .collect();
            InlineWrappedLine {
                height: text::runs_height(&runs, style),
                runs,
                visible_start,
                inline_images,
            }
        })
        .collect()
}

/// The exact bitmap rectangle inside a visual line, in the caller's coordinate system.
pub fn inline_image_run_frame(
    runs: &[Run],
    style: TextStyle,
    run: usize,
    line: Rect,
) -> Option<Rect> {
    let Emphasis::Image { width, height } = runs.get(run)?.emphasis else {
        return None;
    };
    let x = line.left + text::measure_runs(runs.get(..run)?, style);
    Some(Rect::from_size(
        x,
        line.top + (line.height() - f32::from(height)) / 2.0,
        f32::from(width),
        f32::from(height),
    ))
}

pub fn inline_image_frames<'a>(
    line: &'a LaidOutLine,
    area: Rect,
    scroll: f32,
) -> Vec<(Rect, &'a text::InlineImage)> {
    let row = Rect::from_size(
        area.left + padding_x() + line.x,
        area.top + line.y - scroll,
        content_width(area),
        line.height,
    );
    line.inline_images
        .iter()
        .filter_map(|image| {
            inline_image_run_frame(&line.runs, line.style, image.run, row)
                .map(|frame| (frame, &image.image))
        })
        .collect()
}
