//! Reusable DirectWrite layouts. Keys borrow the command's text until a miss.
use super::fonts::{self, Formats};
use super::text_cache::{fingerprint, Lru};
use crate::ui::{
    draw::{Align, TextStyle},
    text::Emphasis,
};
use std::rc::Rc;
use windows::Win32::Graphics::DirectWrite::{IDWriteFactory, IDWriteTextLayout};

const MAX_ENTRIES: usize = 1024;
const MAX_BYTES: usize = 8 * 1024 * 1024;

// No-wrap layouts only shift alignment by at most 1/512 DIP. Build with the
// same canonical dimensions used in the key, so hits never use different bounds.
fn layout_dimension(value: f32) -> Option<f32> {
    if !value.is_finite() || value <= 0.0 {
        return None;
    }
    let rounded = ((f64::from(value) * 256.0).round() / 256.0) as f32;
    // Keep sub-grid positive bounds legal rather than rounding them to zero.
    Some(if rounded > 0.0 { rounded } else { value })
}

#[derive(Clone, Copy, Hash)]
pub(super) enum Font<'a> {
    Standard(TextStyle, Align, Emphasis),
    Preview(&'a str, u32, Align),
}

impl<'a> Font<'a> {
    pub(super) fn standard(style: TextStyle, align: Align, emphasis: Emphasis) -> Self {
        let emphasis = emphasis.font_emphasis();
        let style = if emphasis.base() == Emphasis::Code && style == TextStyle::Body {
            TextStyle::Mono
        } else {
            style
        };
        Self::Standard(style, align, emphasis)
    }

    pub(super) fn preview(family: &'a str, size: f32, align: Align) -> Self {
        Self::Preview(family, fonts::preview_size(size).to_bits(), align)
    }

    fn owned(self) -> OwnedFont {
        match self {
            Self::Standard(style, align, emphasis) => OwnedFont::Standard(style, align, emphasis),
            Self::Preview(family, size, align) => {
                OwnedFont::Preview(family.to_owned(), size, align)
            }
        }
    }

    fn matches(self, owned: &OwnedFont) -> bool {
        match (self, owned) {
            (Self::Standard(s, a, e), OwnedFont::Standard(os, oa, oe)) => {
                (s, a, e) == (*os, *oa, *oe)
            }
            (Self::Preview(f, s, a), OwnedFont::Preview(of, os, oa)) => {
                f == of && s == *os && a == *oa
            }
            _ => false,
        }
    }
}

enum OwnedFont {
    Standard(TextStyle, Align, Emphasis),
    Preview(String, u32, Align),
}

struct Key {
    text: String,
    font: OwnedFont,
    width: u32,
    height: u32,
    scale: u32,
}

pub(super) struct Layouts {
    factory: IDWriteFactory,
    formats: Rc<Formats>,
    cache: Lru<Key, IDWriteTextLayout>,
    dpi: Option<(u32, u32)>,
    #[cfg(test)]
    builds: usize,
}

impl Layouts {
    pub(super) fn new(factory: IDWriteFactory, formats: Rc<Formats>) -> Self {
        Self {
            factory,
            formats,
            cache: Lru::new(MAX_ENTRIES, MAX_BYTES),
            dpi: None,
            #[cfg(test)]
            builds: 0,
        }
    }

    pub(super) fn clear(&mut self) {
        self.cache.clear();
    }

    pub(super) fn set_dpi(&mut self, x: f32, y: f32) {
        let dpi = (x.to_bits(), y.to_bits());
        if self.dpi != Some(dpi) {
            self.clear();
            self.dpi = Some(dpi);
        }
    }

    pub(super) fn get(
        &mut self,
        text: &str,
        font: Font<'_>,
        width: f32,
        height: f32,
        scale: f32,
    ) -> Option<IDWriteTextLayout> {
        if text.is_empty() {
            return None;
        }
        let (width, height) = (layout_dimension(width)?, layout_dimension(height)?);
        let (width_bits, height_bits, scale_bits) =
            (width.to_bits(), height.to_bits(), scale.to_bits());
        let hash = fingerprint((text, font, width_bits, height_bits, scale_bits));
        if let Some(layout) = self.cache.get(hash, |key| {
            key.text == text
                && font.matches(&key.font)
                && key.width == width_bits
                && key.height == height_bits
                && key.scale == scale_bits
        }) {
            return Some(layout.clone());
        }
        let format = match font {
            Font::Standard(style, align, emphasis) => self.formats.get(&(style, align, emphasis)),
            Font::Preview(family, size, align) => {
                self.formats.preview(family, f32::from_bits(size), align)
            }
        }?;
        let units: Vec<u16> = text.encode_utf16().collect();
        // SAFETY: UTF-16 and the factory's immutable format live through creation.
        let layout = unsafe {
            self.factory
                .CreateTextLayout(&units, &format, width, height)
        }
        .ok()?;
        #[cfg(test)]
        {
            self.builds += 1;
        }
        // DirectWrite owns its internal glyph data. Account conservatively per UTF-16
        // unit as well as owned UTF-8 keys; the independent entry cap bounds COM objects.
        let font_bytes = match font {
            Font::Preview(family, ..) => family.len(),
            _ => 0,
        };
        let bytes = text
            .len()
            .saturating_add(units.len().saturating_mul(64))
            .saturating_add(font_bytes)
            .saturating_add(1024);
        if bytes <= MAX_BYTES {
            self.cache.insert(
                hash,
                Key {
                    text: text.to_owned(),
                    font: font.owned(),
                    width: width_bits,
                    height: height_bits,
                    scale: scale_bits,
                },
                layout.clone(),
                bytes,
            );
        }
        Some(layout)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gfx::Renderer;
    use windows::core::Interface;
    use windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_METRICS;

    #[test]
    fn layouts_reuse_com_objects_and_key_all_shaping_inputs() {
        let mut renderer = Renderer::new().unwrap();
        assert_eq!(renderer.formats.len(), 0);
        let font = Font::standard(TextStyle::Body, Align::Leading, Emphasis::None);
        let layouts = &mut renderer.text_layouts;
        let first = layouts
            .get("中文 e\u{301} 😀", font, 240.0, 24.0, 1.0)
            .unwrap();
        let built = layouts.builds;
        let again = layouts
            .get("中文 e\u{301} 😀", font, 240.0, 24.0, 1.0)
            .unwrap();
        assert_eq!(first.as_raw(), again.as_raw());
        assert_eq!(layouts.builds, built);
        let nearby = layouts
            .get("中文 e\u{301} 😀", font, 240.0004, 24.0004, 1.0)
            .unwrap();
        assert_eq!(first.as_raw(), nearby.as_raw());
        assert_eq!(layouts.builds, built);
        for (width, height, scale) in [(241.0, 24.0, 1.0), (240.0, 25.0, 1.0), (240.0, 24.0, 2.0)] {
            let other = layouts
                .get("中文 e\u{301} 😀", font, width, height, scale)
                .unwrap();
            assert_ne!(first.as_raw(), other.as_raw());
        }
        for font in [
            Font::standard(TextStyle::Body, Align::Center, Emphasis::None),
            Font::standard(TextStyle::Body, Align::Leading, Emphasis::Bold),
            Font::standard(TextStyle::Title, Align::Leading, Emphasis::None),
            Font::preview("Segoe UI", 14.01, Align::Leading),
            Font::preview("Segoe UI", 14.02, Align::Leading),
            Font::preview("Consolas", 14.01, Align::Leading),
        ] {
            let other = layouts
                .get("中文 e\u{301} 😀", font, 240.0, 24.0, 1.0)
                .unwrap();
            assert_ne!(first.as_raw(), other.as_raw());
        }
        assert_eq!(renderer.formats.len(), 7);
    }

    #[test]
    fn inline_code_keeps_bold_and_italic_when_color_and_underline_are_present() {
        use windows::Win32::Graphics::DirectWrite::{
            DWRITE_FONT_STYLE_OBLIQUE, DWRITE_FONT_WEIGHT_BOLD,
        };
        let renderer = Renderer::new().unwrap();
        let marks = Emphasis::Styled {
            fg: Some(0xdf2a3f),
            bg: None,
            flags: 1 | 2 | 4 | 16,
        };
        let Font::Standard(style, align, font) =
            Font::standard(TextStyle::Document, Align::Leading, marks)
        else {
            unreachable!()
        };
        assert_eq!(font.base(), Emphasis::Code);
        let format = renderer.formats.get(&(style, align, font)).unwrap();
        // SAFETY: these getters only query this live DirectWrite text format.
        unsafe {
            assert_eq!(format.GetFontWeight(), DWRITE_FONT_WEIGHT_BOLD);
            assert_eq!(format.GetFontStyle(), DWRITE_FONT_STYLE_OBLIQUE);
        }
    }

    #[test]
    fn layout_dimension_quantization_preserves_legal_tiny_and_large_bounds() {
        assert_eq!(layout_dimension(240.0004), Some(240.0));
        assert_eq!(layout_dimension(240.003), Some(240.00390625));
        assert_eq!(layout_dimension(0.0001), Some(0.0001));
        assert_eq!(layout_dimension(f32::MAX), Some(f32::MAX));
        for bad in [0.0, -1.0, f32::INFINITY, f32::NAN] {
            assert_eq!(layout_dimension(bad), None);
        }
    }

    #[test]
    fn layout_metrics_match_directwrite_and_refresh_and_dpi_release_cached_layouts() {
        let mut renderer = Renderer::new().unwrap();
        let font = Font::standard(TextStyle::Document, Align::Trailing, Emphasis::Italic);
        let text = "AVATAR office 中文 e\u{301} 😀";
        let first = renderer
            .text_layouts
            .get(text, font, 320.0, 45.0, 1.0)
            .unwrap();
        let format = renderer
            .formats
            .get(&(TextStyle::Document, Align::Trailing, Emphasis::Italic))
            .unwrap();
        let units: Vec<_> = text.encode_utf16().collect();
        // SAFETY: The reference uses the same live factory and immutable format.
        let reference = unsafe {
            renderer
                .dwrite
                .CreateTextLayout(&units, &format, 320.0, 45.0)
        }
        .unwrap();
        let (mut actual, mut expected) = (
            DWRITE_TEXT_METRICS::default(),
            DWRITE_TEXT_METRICS::default(),
        );
        // SAFETY: Both output structures and layouts remain live during these queries.
        unsafe {
            first.GetMetrics(&mut actual).unwrap();
            reference.GetMetrics(&mut expected).unwrap();
        }
        assert_eq!(
            (actual.width, actual.left, actual.top, actual.height),
            (expected.width, expected.left, expected.top, expected.height)
        );
        renderer.text_layouts.set_dpi(144.0, 144.0);
        assert_eq!(renderer.text_layouts.cache.len(), 0);
        renderer
            .text_layouts
            .get(text, font, 320.0, 45.0, 1.0)
            .unwrap();
        renderer.text_layouts.set_dpi(144.0, 144.0);
        assert_eq!(renderer.text_layouts.cache.len(), 1);
        renderer.refresh_text_formats().unwrap();
        assert_eq!(renderer.formats.len(), 0);
        assert_eq!(renderer.text_layouts.cache.len(), 0);
        let refreshed = renderer
            .text_layouts
            .get(text, font, 320.0, 45.0, 1.0)
            .unwrap();
        assert_ne!(first.as_raw(), refreshed.as_raw());
    }

    #[test]
    fn layout_lru_preserves_hot_entries_and_obeys_both_budgets() {
        let mut renderer = Renderer::new().unwrap();
        let font = Font::standard(TextStyle::Body, Align::Leading, Emphasis::None);
        let hot = renderer
            .text_layouts
            .get("hot", font, 240.0, 24.0, 1.0)
            .unwrap();
        for n in 0..MAX_ENTRIES + 20 {
            renderer
                .text_layouts
                .get(&format!("entry {n}"), font, 240.0, 24.0, 1.0)
                .unwrap();
            let again = renderer
                .text_layouts
                .get("hot", font, 240.0, 24.0, 1.0)
                .unwrap();
            assert_eq!(hot.as_raw(), again.as_raw());
        }
        assert!(renderer.text_layouts.cache.len() <= MAX_ENTRIES);
        assert!(renderer.text_layouts.cache.bytes() <= MAX_BYTES);
        let before = renderer.text_layouts.cache.len();
        renderer
            .text_layouts
            .get(&"x".repeat(MAX_BYTES / 32), font, 240.0, 24.0, 1.0)
            .unwrap();
        assert_eq!(renderer.text_layouts.cache.len(), before);
    }

    #[test]
    #[ignore = "manual DirectWrite layout benchmark; run in release with --ignored --nocapture"]
    fn benchmark_directwrite_layout_hits_and_misses() {
        use std::{hint::black_box, time::Instant};
        let mut renderer = Renderer::new().unwrap();
        let font = Font::standard(TextStyle::Document, Align::Leading, Emphasis::None);
        let text = "DirectWrite layout 中文 e\u{301} 😀 office";
        renderer
            .text_layouts
            .get(text, font, 420.0, 32.0, 1.0)
            .unwrap();
        let builds = renderer.text_layouts.builds;
        let start = Instant::now();
        for _ in 0..100_000 {
            black_box(
                renderer
                    .text_layouts
                    .get(black_box(text), font, 420.0, 32.0, 1.0),
            );
        }
        let hits = start.elapsed();
        assert_eq!(renderer.text_layouts.builds, builds);
        let start = Instant::now();
        for n in 0..10_000 {
            black_box(
                renderer
                    .text_layouts
                    .get(text, font, 420.0 + n as f32, 32.0, 1.0),
            );
        }
        eprintln!(
            "layout: 100000 warm hits {hits:?}; 10000 cold dimensions {:?}",
            start.elapsed()
        );
    }
}
