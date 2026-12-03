//! 兼容原生 KaTeX 的公式布局。不使用 DOM、JavaScript 或网络。
//! 坐标以 em 为单位，因此字体或 DPI 变化后仍可复用缓存布局。
use ratex_layout::{layout, to_display_list, LayoutOptions};
use ratex_types::{
    color::Color,
    display_item::{DisplayItem, DisplayList},
    math_style::MathStyle,
    path_command::PathCommand,
};
use std::{cell::RefCell, collections::VecDeque, sync::Arc};

const MAX_INPUT: usize = 16 * 1024;
const MAX_ITEMS: usize = 8192;
const CACHE_BYTES: usize = 2 * 1024 * 1024;
const PIXEL_CACHE_BYTES: usize = 8 * 1024 * 1024;
const MAX_PIXELS: f32 = 4_000_000.0;
// The parser's explicit colors have alpha in 0..=1. Layout copies this internal
// marker verbatim, so explicit black and transparent colors remain distinct.
const INHERITED_COLOR: Color = Color::new(0.0, 0.0, 0.0, -1.0);
type Entry = (String, Option<Arc<Formula>>, usize, Option<u32>);
type PixelEntry = (String, Arc<PixelBitmap>, usize);
thread_local! {
    static CACHE: RefCell<VecDeque<Entry>> = const { RefCell::new(VecDeque::new()) };
    static PIXEL_CACHE: RefCell<VecDeque<PixelEntry>> = const { RefCell::new(VecDeque::new()) };
}

/// Tightly packed premultiplied BGRA, ready for a Direct2D bitmap upload.
#[derive(Debug)]
pub struct PixelBitmap {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

struct Formula {
    list: Arc<DisplayList>,
    inherited: Vec<usize>,
}

impl std::ops::Deref for Formula {
    type Target = DisplayList;
    fn deref(&self) -> &Self::Target {
        &self.list
    }
}

pub fn formula(tex: &str, color: u32) -> Option<Arc<DisplayList>> {
    let value = formula_with_wrap(tex, None)?;
    Some(with_color(&value, color))
}
fn formula_with_wrap(tex: &str, wrap: Option<f32>) -> Option<Arc<Formula>> {
    if wrap.is_some_and(|w| !w.is_finite() || w <= 0.0) {
        return None;
    }
    if tex.len() > MAX_INPUT {
        return None;
    }
    CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some(i) = cache
            .iter()
            .position(|(t, _, _, w)| t == tex && *w == wrap.map(f32::to_bits))
        {
            let entry = cache.remove(i).unwrap();
            let result = entry.1.clone();
            cache.push_back(entry);
            return result;
        }
        // 依赖库会限制输入和 AST 深度为 32，并限制宏展开次数为 1000。
        // 输出仅包含字形、路径、矩形和线条，不会执行 I/O。
        let value = ratex_parser::parser::parse(tex).ok().and_then(|ast| {
            // Electron 的 MathView 始终使用 displayMode:false，即使输入内容使用 $$。
            let options = LayoutOptions::default()
                .with_style(if wrap.is_some() {
                    MathStyle::Display
                } else {
                    MathStyle::Text
                })
                .with_color(INHERITED_COLOR);
            let root = layout(&ast, &options);
            let list = if let Some(width) = wrap {
                super::math_wrap::reflow(&ast, root, &options, f64::from(width))
            } else {
                to_display_list(&root)
            };
            (list.items.len() <= MAX_ITEMS
                && [list.width, list.height, list.depth]
                    .iter()
                    .all(|v| v.is_finite())
                && list.width >= 0.0
                && list.width <= 4096.0
                && list.total_height() >= 0.0
                && list.total_height() <= 512.0
                && list.height.abs() <= 512.0
                && list.depth.abs() <= 512.0)
                .then(|| {
                    let mut list = list;
                    let mut inherited = Vec::new();
                    for (index, item) in list.items.iter_mut().enumerate() {
                        let color = item_color(item);
                        if *color == INHERITED_COLOR {
                            inherited.push(index);
                            *color = Color::BLACK;
                        }
                    }
                    Arc::new(Formula {
                        list: Arc::new(list),
                        inherited,
                    })
                })
        });
        let source = tex.to_owned();
        let cost = std::mem::size_of::<Entry>()
            + source.capacity()
            + value.as_ref().map_or(0, |v| {
                std::mem::size_of::<Formula>()
                    + 2 * std::mem::size_of::<usize>()
                    + v.inherited.capacity() * std::mem::size_of::<usize>()
                    + display_list_bytes(v)
            });
        if cost <= CACHE_BYTES {
            while cache.len() >= 64 || cache.iter().map(|e| e.2).sum::<usize>() + cost > CACHE_BYTES
            {
                cache.pop_front();
            }
            cache.push_back((source, value.clone(), cost, wrap.map(f32::to_bits)));
        }
        value
    })
}

fn display_list_bytes(list: &DisplayList) -> usize {
    std::mem::size_of::<DisplayList>()
        + 2 * std::mem::size_of::<usize>() // Arc counters.
        + list.items.capacity() * std::mem::size_of::<DisplayItem>()
        + list
            .items
            .iter()
            .map(|item| match item {
                DisplayItem::GlyphPath { font, .. } => font.capacity(),
                DisplayItem::Path { commands, .. } => {
                    commands.capacity() * std::mem::size_of::<PathCommand>()
                }
                _ => 0,
            })
            .sum::<usize>()
}

fn item_color(item: &mut DisplayItem) -> &mut Color {
    match item {
        DisplayItem::GlyphPath { color, .. }
        | DisplayItem::Line { color, .. }
        | DisplayItem::Rect { color, .. }
        | DisplayItem::Path { color, .. } => color,
    }
}

fn with_color(formula: &Formula, color: u32) -> Arc<DisplayList> {
    if color & 0xffffff == 0 || formula.inherited.is_empty() {
        return formula.list.clone();
    }
    let color = Color::rgb(
        ((color >> 16) & 255) as f32 / 255.0,
        ((color >> 8) & 255) as f32 / 255.0,
        (color & 255) as f32 / 255.0,
    );
    let mut list = (*formula.list).clone();
    for &index in &formula.inherited {
        *item_color(&mut list.items[index]) = color;
    }
    Arc::new(list)
}

pub fn size(tex: &str, font_size: f32) -> Option<(f32, f32)> {
    let value = formula_with_wrap(tex, None)?;
    Some((
        value.width as f32 * font_size,
        value.total_height() as f32 * font_size,
    ))
}

pub fn bitmap_key(tex: &str, font_size: f32, color: u32, density: f32) -> String {
    bitmap_key_for(tex, font_size, color, density, None)
}
pub fn bitmap_key_for(
    tex: &str,
    font_size: f32,
    color: u32,
    density: f32,
    wrap: Option<f32>,
) -> String {
    // 缓存键包含完整源码，因此不同公式不会因哈希冲突而共用布局。
    format!(
        "math://{:08x}/{color:06x}/{:08x}/{:?}/{tex}",
        font_size.to_bits(),
        density.to_bits(),
        wrap.map(f32::to_bits)
    )
}

pub fn png(tex: &str, font_size: f32, color: u32, density: f32) -> Result<Vec<u8>, String> {
    png_for(tex, font_size, color, density, None)
}
pub fn size_wrapped(tex: &str, font_size: f32, width: f32) -> Option<(f32, f32)> {
    if !font_size.is_finite() || font_size <= 0.0 || !width.is_finite() || width <= 0.0 {
        return None;
    }
    let list = formula_with_wrap(tex, Some(width / font_size))?;
    Some((
        list.width as f32 * font_size,
        list.total_height() as f32 * font_size,
    ))
}
pub fn png_for(
    tex: &str,
    font_size: f32,
    color: u32,
    density: f32,
    wrap: Option<f32>,
) -> Result<Vec<u8>, String> {
    let (value, options) = raster_inputs(tex, font_size, color, density, wrap)?;
    ratex_render::render_to_png(&value, &options)
}

/// CPU pixels survive viewport eviction and device loss without PNG/WIC work.
pub fn pixels_for(
    tex: &str,
    font_size: f32,
    color: u32,
    density: f32,
    wrap: Option<f32>,
) -> Result<Arc<PixelBitmap>, String> {
    // Validate before normalizing the key, including nonfinite caller input.
    if !font_size.is_finite() || font_size <= 0.0 || !density.is_finite() {
        return Err(mochi_i18n::text("surfaces.math.invalid_size").into());
    }
    let key = bitmap_key_for(tex, font_size, color, density.clamp(1.0, 4.0), wrap);
    PIXEL_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some(index) = cache.iter().position(|entry| entry.0 == key) {
            let entry = cache.remove(index).unwrap();
            let value = entry.1.clone();
            cache.push_back(entry);
            return Ok(value);
        }
        let (value, options) = raster_inputs(tex, font_size, color, density, wrap)?;
        let mut image = ratex_render::render_to_rgba(&value, &options)?;
        for pixel in image.pixels.chunks_exact_mut(4) {
            pixel.swap(0, 2);
        }
        let value = Arc::new(PixelBitmap {
            width: image.width,
            height: image.height,
            pixels: image.pixels,
        });
        let cost = std::mem::size_of::<PixelEntry>()
            + key.capacity()
            + std::mem::size_of::<PixelBitmap>()
            + 2 * std::mem::size_of::<usize>()
            + value.pixels.capacity();
        if cost <= PIXEL_CACHE_BYTES {
            while cache.len() >= 64
                || cache.iter().map(|entry| entry.2).sum::<usize>() + cost > PIXEL_CACHE_BYTES
            {
                cache.pop_front();
            }
            cache.push_back((key, value.clone(), cost));
        }
        Ok(value)
    })
}

fn raster_inputs(
    tex: &str,
    font_size: f32,
    color: u32,
    density: f32,
    wrap: Option<f32>,
) -> Result<(Arc<DisplayList>, ratex_render::RenderOptions), String> {
    if !font_size.is_finite() || font_size <= 0.0 || !density.is_finite() {
        return Err(mochi_i18n::text("surfaces.math.invalid_size").into());
    }
    let value = formula_with_wrap(tex, wrap.map(|width| width / font_size))
        .ok_or_else(|| mochi_i18n::text("surfaces.math.layout_failed"))?;
    let density = density.clamp(1.0, 4.0);
    let width = (value.width as f32 * font_size * density).ceil().max(1.0);
    let height = (value.total_height() as f32 * font_size * density)
        .ceil()
        .max(1.0);
    if width > 8192.0 || height > 8192.0 || width * height > MAX_PIXELS {
        return Err(mochi_i18n::text("surfaces.math.image_too_large").into());
    }
    Ok((
        with_color(&value, color),
        ratex_render::RenderOptions {
            font_size,
            padding: 0.0,
            device_pixel_ratio: density,
            background_color: Color::new(0.0, 0.0, 0.0, 0.0),
            ..Default::default()
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn theme_colors_share_one_layout_and_keep_explicit_colors() {
        for tex in [
            r"\frac{1}{2}+\sqrt{x}",
            r"\color{black}x+\textcolor{red}{y}",
            r"x+\textcolor{transparent}{y}+\colorbox{black}{z}",
            r"\fcolorbox{blue}{yellow}{x}+\phantom{z}+y",
            r"\color{red}a+b+c+d+e+f",
        ] {
            for wrap in [None, Some(3.0)] {
                let neutral = formula_with_wrap(tex, wrap).unwrap();
                for color in [0, 0xeeeeee, 0x3c5a78] {
                    let actual = with_color(&neutral, color);
                    let ast = ratex_parser::parser::parse(tex).unwrap();
                    let options = LayoutOptions::default()
                        .with_style(if wrap.is_some() {
                            MathStyle::Display
                        } else {
                            MathStyle::Text
                        })
                        .with_color(Color::rgb(
                            ((color >> 16) & 255) as f32 / 255.0,
                            ((color >> 8) & 255) as f32 / 255.0,
                            (color & 255) as f32 / 255.0,
                        ));
                    let root = layout(&ast, &options);
                    let reference = if let Some(width) = wrap {
                        super::super::math_wrap::reflow(&ast, root, &options, f64::from(width))
                    } else {
                        to_display_list(&root)
                    };
                    assert_eq!(actual.items, reference.items, "{tex}, {color:x}");
                    assert_eq!(actual.width, reference.width);
                    assert_eq!(actual.total_height(), reference.total_height());
                    assert!(Arc::ptr_eq(
                        &neutral,
                        &formula_with_wrap(tex, wrap).unwrap()
                    ));
                }
            }
        }
    }

    #[test]
    fn raw_pixels_are_cached_with_size_color_density_and_wrap() {
        let tex = r"\textcolor{red}{x}+\frac{1}{2}";
        let first = pixels_for(tex, 20.0, 0x3c5a78, 2.0, None).unwrap();
        assert!(Arc::ptr_eq(
            &first,
            &pixels_for(tex, 20.0, 0x3c5a78, 2.0, None).unwrap()
        ));
        assert_eq!(
            first.pixels.len(),
            first.width as usize * first.height as usize * 4
        );
        assert!(first.pixels.chunks_exact(4).any(|pixel| pixel[3] == 0));
        assert!(first.pixels.chunks_exact(4).any(|pixel| pixel[3] > 0));
        assert!(first
            .pixels
            .chunks_exact(4)
            .all(|pixel| { pixel[0] <= pixel[3] && pixel[1] <= pixel[3] && pixel[2] <= pixel[3] }));
        for (size, color, density, wrap) in [
            (21.0, 0x3c5a78, 2.0, None),
            (20.0, 0xeeeeee, 2.0, None),
            (20.0, 0x3c5a78, 3.0, None),
            (20.0, 0x3c5a78, 2.0, Some(100.0)),
        ] {
            assert!(!Arc::ptr_eq(
                &first,
                &pixels_for(tex, size, color, density, wrap).unwrap()
            ));
        }
        assert!(pixels_for(tex, f32::NAN, 0, 2.0, None).is_err());
        assert!(pixels_for(tex, 20.0, 0, f32::NAN, None).is_err());
        assert!(pixels_for(tex, 20.0, 0, 2.0, Some(f32::NAN)).is_err());
    }

    #[test]
    fn layout_and_pixel_caches_enforce_allocation_budgets() {
        CACHE.with(|cache| cache.borrow_mut().clear());
        PIXEL_CACHE.with(|cache| cache.borrow_mut().clear());
        let first = pixels_for("x_{old}", 80.0, 0, 2.0, None).unwrap();
        for index in 0..80 {
            let tex = format!(r"\sqrt{{x_{{{index}}}}}+\frac{{1}}{{2}}");
            pixels_for(&tex, 80.0, 0, 2.0, None).unwrap();
        }
        assert!(!Arc::ptr_eq(
            &first,
            &pixels_for("x_{old}", 80.0, 0, 2.0, None).unwrap()
        ));
        CACHE.with(|cache| {
            let cache = cache.borrow();
            assert!(cache.len() <= 64);
            assert!(cache.iter().map(|entry| entry.2).sum::<usize>() <= CACHE_BYTES);
        });
        PIXEL_CACHE.with(|cache| {
            let cache = cache.borrow();
            assert!(
                cache.len() < 64,
                "pixel allocation, not compressed PNG size, bounds this cache"
            );
            assert!(cache.iter().map(|entry| entry.2).sum::<usize>() <= PIXEL_CACHE_BYTES);
        });
    }

    /// Run explicitly with `--ignored --nocapture`; timings are diagnostic.
    #[test]
    #[ignore]
    fn benchmark_math_pixels_cold_warm_theme_and_png_export() {
        use std::{hint::black_box, time::Instant};
        let tex = r"\frac{-b\pm\sqrt{b^2-4ac}}{2a}+\sum_{i=1}^{n}\frac{1}{i^2}";
        let start = Instant::now();
        let first = pixels_for(tex, 29.04, 0, 2.0, None).unwrap();
        let cold = start.elapsed();
        let start = Instant::now();
        for _ in 0..1000 {
            black_box(pixels_for(tex, 29.04, 0, 2.0, None).unwrap());
        }
        let warm = start.elapsed();
        let start = Instant::now();
        black_box(pixels_for(tex, 29.04, 0xeeeeee, 2.0, None).unwrap());
        let theme = start.elapsed();
        let start = Instant::now();
        for _ in 0..10 {
            black_box(png(tex, 29.04, 0, 2.0).unwrap());
        }
        eprintln!(
            "math pixels {}x{}, {} bytes: cold={cold:?}, warm/1000={warm:?}, theme={theme:?}, png/10={:?}",
            first.width, first.height, first.pixels.len(), start.elapsed()
        );
    }

    #[test]
    fn wrapping_width_is_in_metrics_and_bitmap_cache_keys() {
        let source = "a+b+c+d+e+f+g+h+i+j";
        let wide = size_wrapped(source, 16.0, 500.0).unwrap();
        let small = size_wrapped(source, 16.0, 60.0).unwrap();
        assert!(small.1 > wide.1);
        assert_ne!(
            bitmap_key_for(source, 16.0, 0, 2.0, Some(60.0)),
            bitmap_key_for(source, 16.0, 0, 2.0, Some(500.0))
        );
        let png = png_for(source, 16.0, 0, 2.0, Some(60.0)).unwrap();
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert!(size_wrapped(source, 0.0, 60.0).is_none());
        assert!(size_wrapped(source, 16.0, f32::NAN).is_none());
    }
    #[test]
    fn full_math_constructs_produce_native_display_lists() {
        for tex in [
            r"\frac{-b\pm\sqrt{b^2-4ac}}{2a}",
            r"\int_0^\infty e^{-x^2}\,dx",
            r"\begin{pmatrix}a&b\\c&d\end{pmatrix}",
            r"\begin{cases}x^2&x>0\\0&x\le0\end{cases}",
            r"\sum_{i=1}^{n}\frac{1}{i^2}",
        ] {
            let list = formula(tex, 0).unwrap_or_else(|| panic!("{tex}"));
            assert!(list.width > 0.0 && list.total_height() > 0.0 && !list.items.is_empty());
        }
    }
    #[test]
    fn fractions_are_stacked_and_cached_metrics_scale_without_reparse() {
        let a = formula(r"\frac{1}{2}", 0).unwrap();
        let b = formula(r"\frac{1}{2}", 0).unwrap();
        assert!(Arc::ptr_eq(&a, &b));
        assert!(a
            .items
            .iter()
            .any(|i| matches!(i, ratex_types::display_item::DisplayItem::Line { .. })));
        let small = size(r"\frac{1}{2}", 20.0).unwrap();
        let large = size(r"\frac{1}{2}", 40.0).unwrap();
        assert_eq!(large, (small.0 * 2.0, small.1 * 2.0));
    }
    #[test]
    fn malformed_recursive_and_oversized_inputs_fail_safely() {
        assert!(formula(r"\notARealCommand", 0).is_none());
        assert!(formula(r"\def\a{\a}\a", 0).is_none());
        assert!(formula(&"{".repeat(200), 0).is_none());
        assert!(formula(&"x".repeat(MAX_INPUT + 1), 0).is_none());
        assert!(png("x", 1e6, 0, 4.0).is_err());
    }
    #[test]
    fn bundled_fonts_render_offline_with_transparent_png_output() {
        let png = png(r"\frac{1}{2}+\sqrt{x}", 29.04, 0xeeeeee, 2.0).unwrap();
        assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
    }
}
