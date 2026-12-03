mod renderer;

pub use renderer::{render_to_png, render_to_rgba, RasterImage, RenderOptions};

#[cfg(test)]
mod tests {
    use super::*;
    use ratex_types::{
        color::Color,
        display_item::{DisplayItem, DisplayList},
    };

    #[test]
    fn raw_pixels_are_premultiplied_rgba_and_match_png_output() {
        let list = DisplayList {
            items: vec![DisplayItem::Rect {
                x: 0.0,
                y: 0.0,
                width: 1.0,
                height: 1.0,
                color: Color::new(1.0, 0.0, 0.0, 0.5),
            }],
            width: 1.0,
            height: 1.0,
            depth: 0.0,
        };
        let options = RenderOptions {
            font_size: 8.0,
            padding: 1.0,
            background_color: Color::new(0.0, 0.0, 0.0, 0.0),
            ..Default::default()
        };
        let raw = render_to_rgba(&list, &options).unwrap();
        assert_eq!((raw.width, raw.height), (10, 10));
        assert_eq!(&raw.pixels[..4], &[0, 0, 0, 0]);
        assert_eq!(&raw.pixels[44..48], &[128, 0, 0, 128]);
        let png = render_to_png(&list, &options).unwrap();
        let decoded = tiny_skia::Pixmap::decode_png(&png).unwrap();
        assert_eq!(decoded.data(), raw.pixels);
    }
}
