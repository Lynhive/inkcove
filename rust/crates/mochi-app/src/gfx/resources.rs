use super::*;

pub(super) const BRUSH_CACHE_CAPACITY: usize = 256;
pub(super) const ALPHA_BRUSH_CACHE_CAPACITY: usize = 512;
pub(super) const WALLPAPER_BRUSH_CACHE_CAPACITY: usize = 16;
pub(super) const BEZIER_CACHE_CAPACITY: usize = 512;
pub(super) const BITMAP_CACHE_BUDGET: u64 = 64 * 1024 * 1024;
// Failed decodes have no pixel weight but still need a finite residency limit.
pub(super) const BITMAP_CACHE_CAPACITY: usize = 1024;
pub(super) const REMOTE_SOURCE_BUDGET: u64 = 64 * 1024 * 1024;
pub(super) const REMOTE_SOURCE_CAPACITY: usize = 128;

pub(super) fn is_remote_source(key: &str) -> bool {
    key.starts_with("http://") || key.starts_with("https://")
}

pub(super) fn bitmap_source(key: &str) -> &str {
    key.strip_prefix("ai-thumbnail://")
        .and_then(|thumbnail| thumbnail.split_once('/'))
        .map_or(key, |(_, source)| source)
}

pub(super) fn alpha_key(alpha: f32) -> u8 {
    if alpha.is_finite() {
        (alpha.clamp(0.0, 1.0) * 255.0).round() as u8
    } else {
        0
    }
}

/// Brushes belong to a render target. Both caches have a hard entry limit;
/// animated opacity uses 8-bit alpha, matching the target's color precision.
pub(super) struct Brushes {
    target: ID2D1RenderTarget,
    pub(super) cache: resource_cache::ResourceCache<u32, ID2D1SolidColorBrush>,
    pub(super) alpha_cache: resource_cache::ResourceCache<(u32, u8), ID2D1SolidColorBrush>,
}

impl Brushes {
    pub(super) fn new(target: ID2D1RenderTarget) -> Self {
        Self {
            target,
            cache: resource_cache::ResourceCache::new(BRUSH_CACHE_CAPACITY, u64::MAX),
            alpha_cache: resource_cache::ResourceCache::new(ALPHA_BRUSH_CACHE_CAPACITY, u64::MAX),
        }
    }

    pub(super) fn get(&mut self, color: u32) -> Option<ID2D1SolidColorBrush> {
        if let Some(brush) = self.cache.get(&color) {
            return Some(brush.clone());
        }
        // SAFETY: The brush and render target are used on their owning thread.
        let brush = unsafe { self.target.CreateSolidColorBrush(&rgb(color), None) }.ok()?;
        self.cache.insert_bounded(color, brush.clone());
        Some(brush)
    }

    pub(super) fn get_alpha(&mut self, color: u32, alpha: f32) -> Option<ID2D1SolidColorBrush> {
        let alpha = alpha_key(alpha);
        if alpha == u8::MAX {
            return self.get(color);
        }
        let key = (color, alpha);
        if let Some(brush) = self.alpha_cache.get(&key) {
            return Some(brush.clone());
        }
        let mut value = rgb(color);
        value.a = f32::from(alpha) / 255.0;
        // SAFETY: Alpha is finite and normalized; the target is valid on this thread.
        let brush = unsafe { self.target.CreateSolidColorBrush(&value, None) }.ok()?;
        self.alpha_cache.insert_bounded(key, brush.clone());
        Some(brush)
    }
}

/// Factory-owned geometry is reusable after a render-target reset. Quantizing
/// to 1/64 DIP avoids float noise without changing visible connector positions.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) struct CubicBezierKey([i32; 8]);

impl CubicBezierKey {
    pub(super) fn new(points: [(f32, f32); 4]) -> Option<Self> {
        let mut coordinates = [0; 8];
        for (slot, value) in coordinates
            .iter_mut()
            .zip(points.into_iter().flat_map(|point| [point.0, point.1]))
        {
            let scaled = f64::from(value) * 64.0;
            if !scaled.is_finite() || scaled < i32::MIN as f64 || scaled > i32::MAX as f64 {
                return None;
            }
            *slot = scaled.round() as i32;
        }
        Some(Self(coordinates))
    }

    fn point(&self, index: usize) -> Vector2 {
        pt(
            self.0[index * 2] as f32 / 64.0,
            self.0[index * 2 + 1] as f32 / 64.0,
        )
    }

    pub(super) fn build(&self, d2d: &ID2D1Factory) -> Result<ID2D1PathGeometry> {
        // SAFETY: Geometry and its single writer belong to the current render thread.
        unsafe {
            let geometry = d2d.CreatePathGeometry()?;
            let sink = geometry.Open()?;
            sink.BeginFigure(self.point(0), D2D1_FIGURE_BEGIN_HOLLOW);
            sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                point1: self.point(1),
                point2: self.point(2),
                point3: self.point(3),
            });
            sink.EndFigure(D2D1_FIGURE_END_OPEN);
            sink.Close()?;
            Ok(geometry)
        }
    }
}

pub(super) fn bitmap_bytes(bitmap: &Option<ID2D1Bitmap>) -> u64 {
    bitmap.as_ref().map_or(0, |bitmap| {
        // SAFETY: The bitmap is owned by this renderer and queried on its thread.
        let size = unsafe { bitmap.GetPixelSize() };
        u64::from(size.width)
            .saturating_mul(u64::from(size.height))
            .saturating_mul(4)
    })
}

pub(super) fn pt(x: f32, y: f32) -> Vector2 {
    Vector2 { X: x, Y: y }
}

/// 内存字节 → WIC 流 → 位图。PDF 页面渲染结果走这里；SVG 字节也通过 Direct2D 栅格化。
pub(super) fn decode_bitmap_from_bytes(
    d2d: &ID2D1Factory,
    wic: &IWICImagingFactory,
    target: &ID2D1RenderTarget,
    bytes: &[u8],
) -> Result<ID2D1Bitmap> {
    decode_bitmap_from_bytes_scaled(d2d, wic, target, bytes, None)
}

pub(super) fn decode_bitmap_from_bytes_scaled(
    d2d: &ID2D1Factory,
    wic: &IWICImagingFactory,
    target: &ID2D1RenderTarget,
    bytes: &[u8],
    edge: Option<u32>,
) -> Result<ID2D1Bitmap> {
    if bytes.is_empty() || bytes.len() > crate::ui::imginfo::MAX_IMAGE_SOURCE_BYTES {
        return Err(windows::Win32::Foundation::E_INVALIDARG.into());
    }
    let frame = if crate::ui::imginfo::looks_like_svg(bytes) {
        decode_svg_bytes(d2d, wic, bytes)?
    } else if crate::ui::imginfo::looks_like_webp(bytes) {
        decode_webp_bytes(wic, bytes)?
    } else {
        // SAFETY: The stream copies the bytes; WIC retains the decoder's source
        // while scaling and creating the target bitmap on this thread.
        unsafe {
            let stream = SHCreateMemStream(Some(bytes)).ok_or_else(|| {
                windows::core::Error::from_hresult(windows::core::HRESULT(-2147024882))
            })?;
            let decoder = wic.CreateDecoderFromStream(
                &stream,
                std::ptr::null(),
                WICDecodeMetadataCacheOnDemand,
            )?;
            decoder.GetFrame(0)?.cast()?
        }
    };
    bitmap_from_source_scaled(wic, target, frame, edge, false)
}

/// Local paths and data URIs share the byte decoders used for downloaded images.
pub(super) fn decode_bitmap(
    d2d: &ID2D1Factory,
    wic: &IWICImagingFactory,
    target: &ID2D1RenderTarget,
    src: &str,
) -> Result<ID2D1Bitmap> {
    decode_bitmap_scaled(d2d, wic, target, src, None).or_else(|error| {
        // 超过 D2D 最大位图边长（常见于全景图）时整图创建会失败；按上限缩小后重试。
        // SAFETY: `target` 在当前线程有效，查询其支持的最大单边纹理像素数。
        let max = unsafe { target.GetMaximumBitmapSize() };
        if max == 0 {
            return Err(error);
        }
        decode_bitmap_scaled(d2d, wic, target, src, Some(max))
    })
}
pub(super) fn thumbnail_edge(rect: Rect, dpi: f32) -> u32 {
    (rect.width().max(rect.height()) * dpi / 96.0)
        .ceil()
        .clamp(1.0, 2048.0) as u32
}
pub(super) fn thumbnail_key(src: &str, edge: u32) -> String {
    format!("ai-thumbnail://{edge}/{src}")
}
pub(super) fn decode_bitmap_scaled(
    d2d: &ID2D1Factory,
    wic: &IWICImagingFactory,
    target: &ID2D1RenderTarget,
    src: &str,
    edge: Option<u32>,
) -> Result<ID2D1Bitmap> {
    if src
        .get(..5)
        .is_some_and(|s| s.eq_ignore_ascii_case("data:"))
    {
        let bytes = crate::ui::imginfo::decode_data_uri(src)
            .ok_or_else(|| windows::core::Error::from(windows::Win32::Foundation::E_INVALIDARG))?;
        return decode_bitmap_from_bytes_scaled(d2d, wic, target, &bytes, edge);
    }
    if src
        .get(..7)
        .is_some_and(|s| s.eq_ignore_ascii_case("http://"))
        || src
            .get(..8)
            .is_some_and(|s| s.eq_ignore_ascii_case("https://"))
    {
        return Err(windows::core::Error::from_hresult(windows::core::HRESULT(
            -2147024809,
        )));
    }
    // WIC handles raster formats by magic. SVG and WebP need their own byte
    // decoders even when a URL cache or local file has no useful extension.
    use std::io::Read;
    let file = std::fs::File::open(src)
        .map_err(|_| windows::core::Error::from(windows::Win32::Foundation::E_INVALIDARG))?;
    let mut header = Vec::with_capacity(64 * 1024);
    file.take(64 * 1024)
        .read_to_end(&mut header)
        .map_err(|_| windows::core::Error::from(windows::Win32::Foundation::E_INVALIDARG))?;
    let is_svg = crate::ui::imginfo::looks_like_svg(&header);
    let is_webp = crate::ui::imginfo::looks_like_webp(&header);
    let frame = if is_svg {
        decode_svg_source(d2d, wic, src)?
    } else if is_webp {
        decode_webp_source(wic, src)?
    } else {
        let path = HSTRING::from(src);
        // SAFETY: WIC reads a NUL-terminated local path on the render thread.
        unsafe {
            wic.CreateDecoderFromFilename(&path, None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)
                .and_then(|decoder| decoder.GetFrame(0))
                .and_then(|frame| frame.cast::<IWICBitmapSource>())
        }?
    };
    bitmap_from_source_scaled(wic, target, frame, edge, !is_svg && !is_webp)
}

fn bitmap_from_source_scaled(
    wic: &IWICImagingFactory,
    target: &ID2D1RenderTarget,
    frame: IWICBitmapSource,
    edge: Option<u32>,
    detach_file: bool,
) -> Result<ID2D1Bitmap> {
    // SAFETY: The WIC source is scaled and converted synchronously on the render thread.
    unsafe {
        let (mut width, mut height) = (0, 0);
        frame.GetSize(&mut width, &mut height)?;
        if width == 0 || height == 0 || u64::from(width) * u64::from(height) > 64_000_000 {
            return Err(windows::Win32::Foundation::E_INVALIDARG.into());
        }
        let converter = wic.CreateFormatConverter()?;
        let source: IWICBitmapSource = if let Some(edge) = edge {
            let scale = (f64::from(edge) / f64::from(width.max(height))).min(1.0);
            let scaler = wic.CreateBitmapScaler()?;
            scaler.Initialize(
                &frame,
                (f64::from(width) * scale).round().max(1.0) as u32,
                (f64::from(height) * scale).round().max(1.0) as u32,
                windows::Win32::Graphics::Imaging::WICBitmapInterpolationModeFant,
            )?;
            scaler.cast()?
        } else {
            frame
        };
        converter.Initialize(
            &source,
            &GUID_WICPixelFormat32bppPBGRA,
            WICBitmapDitherTypeNone,
            None,
            0.0,
            WICBitmapPaletteTypeMedianCut,
        )?;
        if detach_file {
            upload_local_bitmap(target, &converter.cast()?)
        } else {
            target.CreateBitmapFromWicBitmap(&converter, None)
        }
    }
}

const LOCAL_UPLOAD_BAND_BYTES: usize = 1024 * 1024;

thread_local! {
    static LOCAL_UPLOAD_BAND: std::cell::RefCell<Vec<u8>> = const {
        std::cell::RefCell::new(Vec::new())
    };
}

/// D2D's software bitmap can retain the WIC source and its open file. Upload
/// owned PBGRA rows instead, so a resident image never locks its source file.
/// The reusable band is bounded independently of the full image dimensions.
fn upload_local_bitmap(
    target: &ID2D1RenderTarget,
    source: &IWICBitmapSource,
) -> Result<ID2D1Bitmap> {
    use windows::Win32::Graphics::Direct2D::{Common::D2D_RECT_U, D2D1_BITMAP_PROPERTIES};
    use windows::Win32::Graphics::Imaging::WICRect;

    let invalid = || windows::core::Error::from(windows::Win32::Foundation::E_INVALIDARG);
    // SAFETY: The converted source belongs to the current render thread.
    let (width, height) = unsafe {
        let (mut width, mut height) = (0, 0);
        source.GetSize(&mut width, &mut height)?;
        (width, height)
    };
    let pitch = width.checked_mul(4).ok_or_else(invalid)?;
    if pitch == 0 || height == 0 || pitch as usize > LOCAL_UPLOAD_BAND_BYTES {
        return Err(invalid());
    }
    let row_width = i32::try_from(width).map_err(|_| invalid())?;
    let rows = (LOCAL_UPLOAD_BAND_BYTES / pitch as usize).min(height as usize) as u32;
    let band_bytes = pitch as usize * rows as usize;
    let properties = D2D1_BITMAP_PROPERTIES {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        },
        dpiX: 96.0,
        dpiY: 96.0,
    };
    // SAFETY: All pixels are filled synchronously before the bitmap is exposed.
    let bitmap =
        unsafe { target.CreateBitmap(D2D_SIZE_U { width, height }, None, 0, &properties)? };
    LOCAL_UPLOAD_BAND.with(|band| -> Result<()> {
        let mut band = band.borrow_mut();
        if band.capacity() < band_bytes {
            let additional = band_bytes.saturating_sub(band.len());
            band.try_reserve_exact(additional).map_err(|_| {
                windows::core::Error::from(windows::Win32::Foundation::E_OUTOFMEMORY)
            })?;
        }
        band.resize(band_bytes, 0);
        for top in (0..height).step_by(rows as usize) {
            let count = rows.min(height - top);
            let source_rect = WICRect {
                X: 0,
                Y: i32::try_from(top).map_err(|_| invalid())?,
                Width: row_width,
                Height: count as i32,
            };
            let destination = D2D_RECT_U {
                left: 0,
                top,
                right: width,
                bottom: top + count,
            };
            // SAFETY: Both rectangles cover exactly count rows. CopyFromMemory
            // copies this band before it is reused for the following rows.
            unsafe {
                source.CopyPixels(
                    &source_rect,
                    pitch,
                    &mut band[..pitch as usize * count as usize],
                )?;
                bitmap.CopyFromMemory(Some(&destination), band.as_ptr().cast(), pitch)?;
            }
        }
        Ok(())
    })?;
    Ok(bitmap)
}

// WIC needs the Windows WebP Image Extension on some systems.
pub(super) fn decode_webp_source(wic: &IWICImagingFactory, path: &str) -> Result<IWICBitmapSource> {
    decode_webp_bytes(wic, &read_image_source(path)?)
}

fn decode_webp_bytes(wic: &IWICImagingFactory, bytes: &[u8]) -> Result<IWICBitmapSource> {
    let invalid_image = || windows::core::Error::from_hresult(windows::core::HRESULT(-2147024809));
    if bytes.is_empty() || bytes.len() > crate::ui::imginfo::MAX_IMAGE_SOURCE_BYTES {
        return Err(invalid_image());
    }
    let mut decoder =
        image_webp::WebPDecoder::new(std::io::Cursor::new(bytes)).map_err(|_| invalid_image())?;
    let (width, height) = decoder.dimensions();
    if width == 0 || height == 0 || u64::from(width) * u64::from(height) > 64_000_000 {
        return Err(invalid_image());
    }
    decoder.set_memory_limit(256_000_000);
    let mut pixels = vec![0; decoder.output_buffer_size().ok_or_else(invalid_image)?];
    decoder
        .read_image(&mut pixels)
        .map_err(|_| invalid_image())?;
    let (format, bytes_per_pixel) = if decoder.has_alpha() {
        (GUID_WICPixelFormat32bppRGBA, 4)
    } else {
        (GUID_WICPixelFormat24bppRGB, 3)
    };
    // SAFETY: The buffer contains the validated RGB(A) dimensions and stride and WIC copies it.
    unsafe {
        wic.CreateBitmapFromMemory(width, height, &format, width * bytes_per_pixel, &pixels)?
            .cast()
    }
}

/// 通过 Direct2D (`ID2D1DeviceContext5::CreateSvgDocument`) 将本地 SVG 栅格化为 WIC 位图。
pub(super) fn decode_svg_source(
    d2d: &ID2D1Factory,
    wic: &IWICImagingFactory,
    path: &str,
) -> Result<IWICBitmapSource> {
    decode_svg_bytes(d2d, wic, &read_image_source(path)?)
}

fn read_image_source(path: &str) -> Result<Vec<u8>> {
    use std::io::Read;
    let invalid_image = || windows::core::Error::from_hresult(windows::core::HRESULT(-2147024809));
    let file = std::fs::File::open(path).map_err(|_| invalid_image())?;
    let mut bytes = Vec::new();
    file.take(crate::ui::imginfo::MAX_IMAGE_SOURCE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| invalid_image())?;
    if bytes.len() > crate::ui::imginfo::MAX_IMAGE_SOURCE_BYTES {
        return Err(invalid_image());
    }
    Ok(bytes)
}

pub(super) fn decode_svg_bytes(
    d2d: &ID2D1Factory,
    wic: &IWICImagingFactory,
    bytes: &[u8],
) -> Result<IWICBitmapSource> {
    use windows::Win32::Graphics::Direct2D::Common::D2D_SIZE_F;
    use windows::Win32::Graphics::Direct2D::ID2D1DeviceContext5;
    use windows::Win32::Graphics::Imaging::WICBitmapCacheOnLoad;

    let invalid_image = || windows::core::Error::from_hresult(windows::core::HRESULT(-2147024809));
    if bytes.is_empty() || bytes.len() > crate::ui::imginfo::MAX_IMAGE_SOURCE_BYTES {
        return Err(invalid_image());
    }
    let (raw_w, raw_h) = crate::ui::imginfo::dimensions_from_bytes(bytes).unwrap_or((512, 512));
    let max_edge = 2048.0f32;
    let scale = (max_edge / raw_w.max(raw_h).max(1) as f32).min(1.0);
    let width = (raw_w as f32 * scale).round().max(1.0) as u32;
    let height = (raw_h as f32 * scale).round().max(1.0) as u32;

    // SAFETY: 在当前渲染线程上创建离屏 WIC 位图与 D2D 渲染目标并同步绘制 SVG。
    unsafe {
        let bitmap = wic.CreateBitmap(
            width,
            height,
            &GUID_WICPixelFormat32bppPBGRA,
            WICBitmapCacheOnLoad,
        )?;
        let props = D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            ..Default::default()
        };
        let rt = d2d.CreateWicBitmapRenderTarget(&bitmap, &props)?;
        let dc5: ID2D1DeviceContext5 = rt.cast()?;
        let stream = SHCreateMemStream(Some(bytes)).ok_or_else(|| {
            windows::core::Error::from_hresult(windows::core::HRESULT(-2147024882))
        })?;
        let viewport = D2D_SIZE_F {
            width: width as f32,
            height: height as f32,
        };
        let svg_doc = dc5.CreateSvgDocument(&stream, viewport)?;
        dc5.BeginDraw();
        dc5.Clear(Some(&D2D1_COLOR_F {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: 0.0,
        }));
        if (scale - 1.0).abs() > f32::EPSILON {
            dc5.SetTransform(&Matrix3x2 {
                M11: scale,
                M12: 0.0,
                M21: 0.0,
                M22: scale,
                M31: 0.0,
                M32: 0.0,
            });
        }
        dc5.DrawSvgDocument(&svg_doc);
        dc5.EndDraw(None, None)?;
        bitmap.cast()
    }
}

pub(super) fn build_logo(d2d: &ID2D1Factory, target: &ID2D1RenderTarget) -> Result<LogoResources> {
    let rgba = |hex: u32, alpha: f32| {
        let mut color = rgb(hex);
        color.a = alpha;
        color
    };
    let linear = |stops_spec: &[(f32, u32, f32)],
                  start: Vector2,
                  end: Vector2|
     -> Result<ID2D1LinearGradientBrush> {
        let stops: Vec<D2D1_GRADIENT_STOP> = stops_spec
            .iter()
            .map(|&(position, hex, alpha)| D2D1_GRADIENT_STOP {
                position,
                color: rgba(hex, alpha),
            })
            .collect();
        // SAFETY: `stops` 非空且在当前 `target` 上同步创建线性渐变画刷。
        unsafe {
            let collection = target.CreateGradientStopCollection(
                &stops,
                D2D1_GAMMA_2_2,
                D2D1_EXTEND_MODE_CLAMP,
            )?;
            target.CreateLinearGradientBrush(
                &D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                    startPoint: start,
                    endPoint: end,
                },
                None,
                &collection,
            )
        }
    };
    let radial = |stops_spec: &[(f32, u32, f32)],
                  center: Vector2,
                  rx: f32,
                  ry: f32|
     -> Result<ID2D1RadialGradientBrush> {
        let stops: Vec<D2D1_GRADIENT_STOP> = stops_spec
            .iter()
            .map(|&(position, hex, alpha)| D2D1_GRADIENT_STOP {
                position,
                color: rgba(hex, alpha),
            })
            .collect();
        // SAFETY: `stops` 非空且在当前 `target` 上同步创建径向渐变画刷。
        unsafe {
            let collection = target.CreateGradientStopCollection(
                &stops,
                D2D1_GAMMA_2_2,
                D2D1_EXTEND_MODE_CLAMP,
            )?;
            target.CreateRadialGradientBrush(
                &D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
                    center,
                    gradientOriginOffset: pt(0.0, 0.0),
                    radiusX: rx,
                    radiusY: ry,
                },
                None,
                &collection,
            )
        }
    };
    let solid = |c: u32, alpha: f32| -> Result<ID2D1SolidColorBrush> {
        // SAFETY: 在有效 `target` 上创建纯色画刷。
        unsafe { target.CreateSolidColorBrush(&rgba(c, alpha), None) }
    };
    Ok(LogoResources {
        bg: linear(
            &[(0.0, 0x1E2536, 1.0), (0.55, 0x111622, 1.0), (1.0, 0x090D14, 1.0)],
            pt(24.0, 24.0),
            pt(488.0, 488.0),
        )?,
        aura: radial(
            &[(0.0, 0x3B82F6, 0.38), (0.60, 0x6366F1, 0.12), (1.0, 0x090D14, 0.0)],
            pt(256.0, 311.68),
            222.72,
            222.72,
        )?,
        rim: linear(
            &[(0.0, 0xFFFFFF, 0.26), (0.50, 0x94A3B8, 0.08), (1.0, 0x3B82F6, 0.22)],
            pt(26.0, 26.0),
            pt(486.0, 486.0),
        )?,
        well: linear(
            &[(0.0, 0x070A10, 1.0), (1.0, 0x131B2E, 1.0)],
            pt(256.0, 260.0),
            pt(256.0, 412.0),
        )?,
        ripple: linear(
            &[(0.0, 0x38BDF8, 0.25), (0.50, 0x60A5FA, 0.85), (1.0, 0x818CF8, 0.25)],
            pt(124.0, 338.0),
            pt(388.0, 338.0),
        )?,
        pool: radial(
            &[(0.0, 0x60A5FA, 0.75), (0.65, 0x2563EB, 0.35), (1.0, 0x1D4ED8, 0.0)],
            pt(256.0, 338.0),
            96.0,
            38.0,
        )?,
        drop: linear(
            &[(0.0, 0xFFFFFF, 1.0), (0.62, 0xE0F2FE, 1.0), (1.0, 0x93C5FD, 1.0)],
            pt(202.0, 96.0),
            pt(310.0, 360.0),
        )?,
        wave: linear(
            &[(0.0, 0x38BDF8, 1.0), (0.50, 0x3B82F6, 1.0), (1.0, 0x6366F1, 1.0)],
            pt(152.0, 353.0),
            pt(360.0, 353.0),
        )?,
        spark: linear(
            &[(0.0, 0xFEF08A, 1.0), (1.0, 0xF59E0B, 1.0)],
            pt(336.0, 106.0),
            pt(396.0, 166.0),
        )?,
        droplet: build_geometry_with(
            d2d,
            &icons::parse_path(
                "M 256 96 C 286 148, 346 212, 346 272 C 346 324, 306 360, 256 360 C 206 360, 166 324, 166 272 C 166 212, 226 148, 256 96 Z",
            ),
            true,
        )?,
        ribbon: build_geometry_with(
            d2d,
            &icons::parse_path(
                "M 152 324 C 192 368, 320 368, 360 324 C 332 382, 180 382, 152 324 Z",
            ),
            true,
        )?,
        spark_shape: build_geometry_with(
            d2d,
            &icons::parse_path(
                "M 366 106 Q 366 136 396 136 Q 366 136 366 166 Q 366 136 336 136 Q 366 136 366 106 Z",
            ),
            true,
        )?,
        well_border: solid(0x1E293B, 1.0)?,
        slit: solid(0x0F172A, 1.0)?,
        ring: solid(0x3B82F6, 1.0)?,
    })
}

/// 画标志。调用前已经 `SetTransform` 到 512 视图盒 → 目标盒。
///
/// # Safety
/// `target` 必须处于活动 `BeginDraw` 会话中，且 `l` 与 `round_stroke` 均属于与 `target` 同源的 D2D 工厂与渲染目标。
pub(super) unsafe fn draw_logo(
    target: &ID2D1RenderTarget,
    l: &LogoResources,
    round_stroke: &ID2D1StrokeStyle,
) {
    let rr = |x: f32, y: f32, w: f32, h: f32, r: f32| D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F {
            left: x,
            top: y,
            right: x + w,
            bottom: y + h,
        },
        radiusX: r,
        radiusY: r,
    };
    let ellipse = |cx: f32, cy: f32, rx: f32, ry: f32| D2D1_ELLIPSE {
        point: pt(cx, cy),
        radiusX: rx,
        radiusY: ry,
    };

    let base_rect = rr(24.0, 24.0, 464.0, 464.0, 108.0);
    target.FillRoundedRectangle(&base_rect, &l.bg);
    target.FillRoundedRectangle(&base_rect, &l.aura);
    target.DrawRoundedRectangle(&rr(26.0, 26.0, 460.0, 460.0, 106.0), &l.rim, 4.0, None);

    let well_ellipse = ellipse(256.0, 336.0, 164.0, 76.0);
    target.FillEllipse(&well_ellipse, &l.well);
    target.DrawEllipse(&well_ellipse, &l.well_border, 3.0, None);
    target.DrawEllipse(&ellipse(256.0, 338.0, 132.0, 54.0), &l.ripple, 5.0, None);
    target.FillEllipse(&ellipse(256.0, 338.0, 96.0, 38.0), &l.pool);

    target.FillGeometry(&l.droplet, &l.drop, None);
    target.DrawLine(
        pt(256.0, 102.0),
        pt(256.0, 226.0),
        &l.slit,
        11.0,
        Some(round_stroke),
    );
    let keyhole = ellipse(256.0, 236.0, 18.0, 18.0);
    target.FillEllipse(&keyhole, &l.slit);
    target.DrawEllipse(&keyhole, &l.ring, 4.0, None);

    target.FillGeometry(&l.ribbon, &l.wave, None);
    target.FillGeometry(&l.spark_shape, &l.spark, None);
}

pub(super) fn rgb(hex: u32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: ((hex >> 16) & 0xFF) as f32 / 255.0,
        g: ((hex >> 8) & 0xFF) as f32 / 255.0,
        b: (hex & 0xFF) as f32 / 255.0,
        a: 1.0,
    }
}

pub(super) fn wallpaper_brush_key(src: &str, image_rect: &Rect) -> (String, [u32; 4]) {
    (
        src.to_owned(),
        [
            image_rect.left.to_bits(),
            image_rect.top.to_bits(),
            image_rect.right.to_bits(),
            image_rect.bottom.to_bits(),
        ],
    )
}

pub(super) fn wallpaper_brush_transform(
    image_rect: Rect,
    bitmap_width: f32,
    bitmap_height: f32,
) -> Option<Matrix3x2> {
    if image_rect.is_empty()
        || ![
            image_rect.left,
            image_rect.top,
            image_rect.right,
            image_rect.bottom,
            bitmap_width,
            bitmap_height,
        ]
        .into_iter()
        .all(f32::is_finite)
        || bitmap_width <= 0.0
        || bitmap_height <= 0.0
    {
        return None;
    }
    Some(Matrix3x2 {
        M11: image_rect.width() / bitmap_width,
        M12: 0.0,
        M21: 0.0,
        M22: image_rect.height() / bitmap_height,
        M31: image_rect.left,
        M32: image_rect.top,
    })
}

pub(super) fn d2d_rect(r: &Rect) -> D2D_RECT_F {
    D2D_RECT_F {
        left: r.left,
        top: r.top,
        right: r.right,
        bottom: r.bottom,
    }
}
