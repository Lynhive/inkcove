//! D2D 资源只在渲染线程创建；UI 通过 DrawList 提交绘制指令。

use std::collections::HashMap;
mod canvas;
mod local_images;
mod resource_cache;
mod resources;
use resources::*;
pub mod fonts;
mod icon;
mod math_bitmap;
mod pdf_export;
mod render_mode;
mod text_cache;
mod text_layout;
mod text_metrics;

pub use pdf_export::export_pdf;
pub use render_mode::low_memory_mode;

use icon::{build_geometry_with, CachedIcon};

use windows::core::{Interface, Result, HSTRING};
// D2D_POINT_2F 在 windows-rs 里就是 Vector2
use windows::Win32::Foundation::GENERIC_READ;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_BEZIER_SEGMENT, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_HOLLOW,
    D2D1_FIGURE_END_OPEN, D2D1_GRADIENT_STOP, D2D1_PIXEL_FORMAT, D2D_RECT_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Bitmap, ID2D1BitmapBrush, ID2D1Factory, ID2D1HwndRenderTarget,
    ID2D1LinearGradientBrush, ID2D1PathGeometry, ID2D1RadialGradientBrush, ID2D1RenderTarget,
    ID2D1SolidColorBrush, ID2D1StrokeStyle, D2D1_ANTIALIAS_MODE_ALIASED,
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_BITMAP_BRUSH_PROPERTIES,
    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, D2D1_CAP_STYLE_ROUND, D2D1_ELLIPSE,
    D2D1_EXTEND_MODE_CLAMP, D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1_GAMMA_2_2,
    D2D1_HWND_RENDER_TARGET_PROPERTIES, D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES,
    D2D1_LINE_JOIN_ROUND, D2D1_PRESENT_OPTIONS_NONE, D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES,
    D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_DEFAULT,
    D2D1_RENDER_TARGET_TYPE_SOFTWARE, D2D1_ROUNDED_RECT, D2D1_STROKE_STYLE_PROPERTIES,
    D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE,
};
use windows::Win32::Graphics::DirectWrite::{
    DWriteCreateFactory, IDWriteFactory, DWRITE_FACTORY_TYPE_SHARED,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat24bppRGB, GUID_WICPixelFormat32bppPBGRA,
    GUID_WICPixelFormat32bppRGBA, IWICBitmapSource, IWICImagingFactory, WICBitmapDitherTypeNone,
    WICBitmapPaletteTypeMedianCut, WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows::Win32::UI::WindowsAndMessaging::GetClientRect;
use windows_numerics::{Matrix3x2, Vector2};

use crate::ui::draw::{Align, DrawCmd, DrawList, TextStyle};
use crate::ui::icons::{self, Icon};
use crate::ui::layout::Rect;
use crate::ui::text::Emphasis;
use crate::ui::theme;

/// 图形层的诊断日志。仅在设置 `INKCOVE_GFX_LOG=<路径>` 时写入，
/// 用于记录设备丢失、位图解码失败等无法从画面直接定位的异常。
pub fn gfx_log(line: &str) {
    if let Some(path) =
        std::env::var_os("INKCOVE_GFX_LOG").or_else(|| std::env::var_os("MOCHI_GFX_LOG"))
    {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
        {
            let _ = writeln!(f, "{line}");
        }
    }
}

/// 品牌标志的资源。渐变画刷是渲染目标资源，随目标一起丢弃重建。
///
/// 形状与 `public/logo.svg`（「砚池凝墨」）严格对齐：512 视图盒里的玄青圆角砚底、
/// 墨池涟漪、凝墨笔锋水滴、墨浪丝带与右上角灵光星芒。绘制时用变换矩阵缩到目标盒。
struct LogoResources {
    bg: ID2D1LinearGradientBrush,
    aura: ID2D1RadialGradientBrush,
    rim: ID2D1LinearGradientBrush,
    well: ID2D1LinearGradientBrush,
    ripple: ID2D1LinearGradientBrush,
    pool: ID2D1RadialGradientBrush,
    drop: ID2D1LinearGradientBrush,
    wave: ID2D1LinearGradientBrush,
    spark: ID2D1LinearGradientBrush,
    droplet: ID2D1PathGeometry,
    ribbon: ID2D1PathGeometry,
    spark_shape: ID2D1PathGeometry,
    well_border: ID2D1SolidColorBrush,
    slit: ID2D1SolidColorBrush,
    ring: ID2D1SolidColorBrush,
}

/// 渲染器：持有工厂、渲染目标、画刷缓存和预建的文本格式。
pub struct Renderer {
    d2d: ID2D1Factory,
    /// 文本绘制、字簇测量与 PDF 文字层共用的 DirectWrite 工厂。
    dwrite: IDWriteFactory,
    target: Option<ID2D1RenderTarget>,
    brushes: Option<Brushes>,
    canvases: canvas::Cache,
    logo: Option<LogoResources>,
    /// Drawing and measurement lazily share each immutable format combination.
    formats: std::rc::Rc<fonts::Formats>,
    text_layouts: text_layout::Layouts,
    measurements: std::rc::Rc<text_metrics::Metrics>,
    /// 图标几何、路径样式与自身视图盒一起缓存。几何属于 D2D 工厂，
    /// 不随渲染目标丢失；绘制时等比缩放到目标盒。
    icon_geometry: HashMap<Icon, CachedIcon>,
    bezier_geometry: resource_cache::ResourceCache<CubicBezierKey, ID2D1PathGeometry>,
    /// lucide 的圆头圆角描边。
    icon_stroke: ID2D1StrokeStyle,
    /// 文档里的图片。位图属于渲染目标资源，随目标一同释放；
    /// 值为 `None` 表示此前解码失败，避免后续每帧重复尝试。
    bitmaps: resource_cache::ResourceCache<String, Option<ID2D1Bitmap>>,
    local_images: local_images::LocalImages,
    wallpaper_brushes: resource_cache::ResourceCache<(String, [u32; 4]), ID2D1BitmapBrush>,
    /// 内存里的图片字节（PDF 页面渲染结果等），键是 `mem://…`。目标丢失后从这里重建位图。
    byte_sources: HashMap<String, Vec<u8>>,
    /// Downloaded images have a separate bounded source cache. PDF pages keep
    /// their explicit owner lifetime so viewer `ready` never outlives its bytes.
    remote_byte_sources: resource_cache::ResourceCache<String, Vec<u8>>,
    wic: Option<IWICImagingFactory>,
    /// 已呈现的帧数（诊断日志用）。
    frames: u64,
    /// 窗口目标带预乘 alpha、清屏为全透明，让 DWM 模糊从未绘制的像素透出来。
    transparent: bool,
    // Drop after every Direct2D, DirectWrite and WIC interface, including on errors.
    _com: mochi_platform::com::ComGuard,
}

impl Renderer {
    /// 切换透明窗口目标。模式变了就丢掉目标，下一帧按新像素格式重建。
    pub fn set_transparent(&mut self, transparent: bool) {
        if self.transparent != transparent {
            self.transparent = transparent;
            self.reset_target();
        }
    }

    fn reset_target(&mut self) {
        self.canvases.clear();
        self.clear_bitmap_cache();
        self.brushes = None;
        self.logo = None;
        self.text_layouts.clear();
        self.target = None;
    }
    pub fn refresh_text_formats(&mut self) -> Result<()> {
        self.canvases.clear();
        self.formats.clear();
        self.text_layouts.clear();
        self.measurements.refresh();
        Ok(())
    }

    #[cfg(debug_assertions)]
    pub fn math_bitmap_stats(&self) -> (usize, u64) {
        let mut count = 0;
        let mut pixels = 0;
        for (key, value) in self.bitmaps.iter() {
            if key.starts_with("math://") {
                if let Some(bitmap) = value {
                    // SAFETY: `bitmap` 为当前渲染器持有的有效 `ID2D1Bitmap`。
                    let size = unsafe { bitmap.GetPixelSize() };
                    count += 1;
                    pixels += u64::from(size.width) * u64::from(size.height);
                }
            }
        }
        (count, pixels)
    }
    pub fn prepare_snapshot(&mut self, width: u32, height: u32, dpi: f32) -> Result<Snapshot> {
        use windows::Win32::Graphics::Imaging::WICBitmapCacheOnLoad;
        let com = mochi_platform::com::ComGuard::current_or_sta()?;
        // SAFETY: COM 套间已就绪，实例化进程内 WIC 图像工厂。
        let factory: IWICImagingFactory =
            unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)? };
        // SAFETY: 创建 32bpp 预乘 alpha 内存位图，由 `Snapshot` 接管生命周期。
        let bitmap = unsafe {
            factory.CreateBitmap(
                width,
                height,
                &GUID_WICPixelFormat32bppPBGRA,
                WICBitmapCacheOnLoad,
            )?
        };
        let props = D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
            dpiX: dpi,
            dpiY: dpi,
            ..Default::default()
        };
        // SAFETY: `bitmap` 像素格式与 D2D 软件渲染目标兼容，两者在同一线程使用。
        let target = unsafe { self.d2d.CreateWicBitmapRenderTarget(&bitmap, &props)? };
        self.reset_target();
        self.text_layouts.set_dpi(dpi, dpi);
        self.brushes = Some(Brushes::new(target.clone()));
        self.target = Some(target);
        self.wic = Some(factory);
        Ok(Snapshot { bitmap, _com: com })
    }
    pub fn save_snapshot(&self, snapshot: &Snapshot, path: &std::path::Path) -> Result<()> {
        use windows::Win32::{
            Foundation::GENERIC_WRITE,
            Graphics::Imaging::{
                GUID_ContainerFormatPng, IWICBitmapFrameEncode, WICBitmapEncoderNoCache,
            },
        };
        let factory = self
            .wic
            .as_ref()
            .ok_or_else(windows::core::Error::from_thread)?;
        // SAFETY: `factory` 与 `snapshot.bitmap` 在同一线程有效，`HSTRING` 文件路径以 NUL 结尾。
        unsafe {
            let stream = factory.CreateStream()?;
            stream.InitializeFromFilename(
                &HSTRING::from(path.to_string_lossy().as_ref()),
                GENERIC_WRITE.0,
            )?;
            let encoder = factory.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
            encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
            let mut frame: Option<IWICBitmapFrameEncode> = None;
            encoder.CreateNewFrame(&mut frame, std::ptr::null_mut())?;
            let frame = frame.ok_or_else(windows::core::Error::from_thread)?;
            frame.Initialize(None)?;
            let mut width = 0;
            let mut height = 0;
            snapshot.bitmap.GetSize(&mut width, &mut height)?;
            frame.SetSize(width, height)?;
            let mut format = GUID_WICPixelFormat32bppPBGRA;
            frame.SetPixelFormat(&mut format)?;
            frame.WriteSource(&snapshot.bitmap, std::ptr::null())?;
            frame.Commit()?;
            encoder.Commit()?;
        }
        Ok(())
    }
    pub fn new() -> Result<Self> {
        let com = mochi_platform::com::ComGuard::current_or_sta()?;
        // SAFETY: 在所属渲染线程创建单线程 `ID2D1Factory`，`Renderer` 不实现 `Send`/`Sync`。
        let d2d: ID2D1Factory =
            unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)? };
        // SAFETY: 创建进程级共享 `IDWriteFactory`。
        let dwrite: IDWriteFactory = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)? };
        let formats = fonts::Formats::new(dwrite.clone());
        // SAFETY: 实线圆头描边属性完整且不传自定义虚线数组。
        let icon_stroke = unsafe {
            d2d.CreateStrokeStyle(
                &D2D1_STROKE_STYLE_PROPERTIES {
                    startCap: D2D1_CAP_STYLE_ROUND,
                    endCap: D2D1_CAP_STYLE_ROUND,
                    dashCap: D2D1_CAP_STYLE_ROUND,
                    lineJoin: D2D1_LINE_JOIN_ROUND,
                    miterLimit: 10.0,
                    ..Default::default()
                },
                None,
            )?
        };
        let measurements = text_metrics::Metrics::new(dwrite.clone(), formats.clone());
        let text_layouts = text_layout::Layouts::new(dwrite.clone(), formats.clone());
        Ok(Self {
            d2d,
            dwrite,
            target: None,
            brushes: None,
            canvases: canvas::Cache::default(),
            logo: None,
            formats,
            text_layouts,
            measurements,
            icon_geometry: HashMap::new(),
            bezier_geometry: resource_cache::ResourceCache::new(BEZIER_CACHE_CAPACITY, u64::MAX),
            icon_stroke,
            bitmaps: resource_cache::ResourceCache::new(BITMAP_CACHE_CAPACITY, BITMAP_CACHE_BUDGET),
            local_images: local_images::LocalImages::default(),
            wallpaper_brushes: resource_cache::ResourceCache::new(
                WALLPAPER_BRUSH_CACHE_CAPACITY,
                u64::MAX,
            ),
            byte_sources: HashMap::new(),
            remote_byte_sources: resource_cache::ResourceCache::new(
                REMOTE_SOURCE_CAPACITY,
                REMOTE_SOURCE_BUDGET,
            ),
            wic: None,
            frames: 0,
            transparent: false,
            _com: com,
        })
    }

    /// 登记一段内存里的图片字节（PNG/JPEG…），之后用 `mem://<key>` 当 `src` 画它。
    /// 重复登记同一个键会替换旧位图（PDF 页按新倍率重渲染时用）。
    pub fn register_bytes(&mut self, key: &str, bytes: Vec<u8>) {
        if is_remote_source(key) {
            let weight = bytes.len() as u64;
            self.remote_byte_sources
                .insert(key.to_owned(), bytes, weight);
            let _ = self
                .remote_byte_sources
                .trim(&std::collections::HashSet::new());
        } else {
            self.byte_sources.insert(key.to_owned(), bytes);
        }
        self.bitmaps
            .retain(|cached, _| bitmap_source(cached) != key);
        self.wallpaper_brushes.retain(|(src, _), _| src != key);
        self.local_images.forget(key);
    }
    pub fn has_bytes(&mut self, key: &str) -> bool {
        self.byte_sources.contains_key(key) || self.remote_byte_sources.get(key).is_some()
    }
    pub fn has_cached_image(&mut self, key: &str) -> bool {
        self.has_bytes(key) || self.bitmaps.peek(key).is_some_and(Option::is_some)
    }
    pub fn image_bytes(&self, key: &str) -> Option<&[u8]> {
        self.byte_sources
            .get(key)
            .or_else(|| self.remote_byte_sources.peek(key))
            .map(Vec::as_slice)
    }

    pub fn forget_remote_images(&mut self) {
        self.remote_byte_sources.clear();
        self.bitmaps
            .retain(|key, _| !is_remote_source(bitmap_source(key)));
        self.wallpaper_brushes
            .retain(|(src, _), _| !is_remote_source(src));
    }

    /// 丢掉一个内存图片（关掉 PDF 标签时释放页面位图）。
    pub fn forget_bytes_with_prefix(&mut self, prefix: &str) {
        self.byte_sources.retain(|k, _| !k.starts_with(prefix));
        self.remote_byte_sources
            .retain(|k, _| !k.starts_with(prefix));
        self.bitmaps
            .retain(|k, _| !bitmap_source(k).starts_with(prefix));
        self.wallpaper_brushes
            .retain(|(src, _), _| !src.starts_with(prefix));
        self.local_images.forget_prefix(prefix);
    }
    pub fn forget_bytes(&mut self, key: &str) {
        self.byte_sources.remove(key);
        self.remote_byte_sources.remove(key);
        self.bitmaps
            .retain(|cached, _| bitmap_source(cached) != key);
        self.wallpaper_brushes.retain(|(src, _), _| src != key);
        self.local_images.forget(key);
    }

    /// Workspace watcher events invalidate all sizes and wallpaper mappings of
    /// a local file. Protocol resources retain their own explicit lifecycles.
    pub fn invalidate_local_image(&mut self, path: &std::path::Path, recursive: bool) {
        self.bitmaps
            .retain(|key, _| !local_images::matches_path(bitmap_source(key), path, recursive));
        self.wallpaper_brushes
            .retain(|(source, _), _| !local_images::matches_path(source, path, recursive));
        self.local_images.invalidate(path, recursive);
    }

    fn clear_bitmap_cache(&mut self) {
        self.wallpaper_brushes.clear();
        self.bitmaps.clear();
        self.local_images.clear();
    }

    fn trim_bitmap_cache(&mut self, visible: &std::collections::HashSet<String>) {
        for key in visible {
            let _ = self.bitmaps.get(key);
            let _ = self.remote_byte_sources.get(bitmap_source(key));
        }
        for key in self.bitmaps.trim(visible) {
            // A bitmap brush also holds its bitmap alive, so evict both owners.
            self.wallpaper_brushes.retain(|(src, _), _| src != &key);
            let source = bitmap_source(&key);
            if !visible
                .iter()
                .any(|visible| bitmap_source(visible) == source)
            {
                self.local_images.forget(source);
            }
        }
    }

    fn cache_bitmap(&mut self, key: String, bitmap: Option<ID2D1Bitmap>) {
        if bitmap.is_none() {
            self.local_images.mark_failed(bitmap_source(&key));
        }
        let weight = bitmap_bytes(&bitmap);
        self.bitmaps.insert(key, bitmap, weight);
    }

    /// 解码一张图片成当前渲染目标的位图。WIC 工厂懒建（没有图片的文档不该付这笔开销）。
    fn ensure_bitmap(&mut self, src: &str) {
        if self.bitmaps.contains_key(src) {
            return;
        }
        let Some(target) = self.target.clone() else {
            return;
        };
        if self.wic.is_none() {
            // SAFETY: 当前渲染线程已初始化 COM 套间，按需懒建 WIC 工厂。
            self.wic =
                unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }
                    .ok();
        }
        let decoded = self.wic.as_ref().map(|wic| match self.image_bytes(src) {
            Some(bytes) => decode_bitmap_from_bytes(&self.d2d, wic, &target, bytes),
            None => decode_bitmap(&self.d2d, wic, &target, src),
        });
        match &decoded {
            Some(Ok(b)) => {
                // SAFETY: `b` 为刚解码成功的有效 `ID2D1Bitmap`。
                let s = unsafe { b.GetSize() };
                gfx_log(&format!("位图解码成功 {src}: {}x{}", s.width, s.height));
            }
            Some(Err(e)) => gfx_log(&format!("位图解码失败 {src}: {e:?}")),
            None => gfx_log("WIC 工厂不可用"),
        }
        self.cache_bitmap(src.to_owned(), decoded.and_then(Result::ok));
    }
    fn ensure_thumbnail(&mut self, src: &str, edge: u32) {
        let key = thumbnail_key(src, edge);
        if self.bitmaps.contains_key(&key) {
            return;
        }
        let Some(target) = self.target.clone() else {
            return;
        };
        if self.wic.is_none() {
            // SAFETY: 当前渲染线程已初始化 COM 套间，按需懒建 WIC 工厂。
            self.wic =
                unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }
                    .ok();
        }
        let value = self
            .wic
            .as_ref()
            .and_then(|wic| match self.image_bytes(src) {
                Some(bytes) => {
                    decode_bitmap_from_bytes_scaled(&self.d2d, wic, &target, bytes, Some(edge)).ok()
                }
                None => decode_bitmap_scaled(&self.d2d, wic, &target, src, Some(edge)).ok(),
            });
        self.cache_bitmap(key, value);
    }

    /// 确保指定图标的几何已建好。未查到的图标缓存为空列表并跳过绘制，
    /// 以免中断窗口渲染；`icons::tests` 已保证所有登记常量均可查到。
    fn ensure_icon(&mut self, icon: Icon) {
        if !self.icon_geometry.contains_key(&icon) {
            let built = CachedIcon::build(&self.d2d, icon);
            self.icon_geometry.insert(icon, built);
        }
    }

    /// 按需建渲染目标。设备丢失后 [`Self::present`] 会把它清成 `None`，下一帧在这里重建。
    pub fn ensure_target(&mut self, hwnd: HWND) -> Result<()> {
        // D2D 把 dpiX/dpiY 为 0 当作「用默认值」。那个默认值是系统 DPI，
        // 可能与 GetDpiForWindow 报告的显示器 DPI 不一致
        //（比如系统 144、窗口 120）。渲染目标的 DIP 空间
        // 必须跟随 HWND 当前的 DPI。
        let window_dpi = (!hwnd.0.is_null()).then(|| crate::platform::dpi_for_window(hwnd) as f32);

        if let Some(target) = self.target.clone() {
            if let Some(dpi) = window_dpi {
                let mut target_dpi_x = 96.0_f32;
                let mut target_dpi_y = 96.0_f32;
                // SAFETY: `target` 有效，`target_dpi_x`/`y` 为栈上可变 `f32` 输出槽。
                unsafe {
                    target.GetDpi(&mut target_dpi_x, &mut target_dpi_y);
                }
                if (target_dpi_x - dpi).abs() > 0.5 || (target_dpi_y - dpi).abs() > 0.5 {
                    // SAFETY: 在 `BeginDraw` 之外同步渲染目标 DPI。
                    unsafe {
                        target.SetDpi(dpi, dpi);
                    }
                    gfx_log(&format!(
                        "同步渲染目标 DPI {target_dpi_x:.1}x{target_dpi_y:.1} -> {dpi:.1}x{dpi:.1}"
                    ));
                }
            }
            return Ok(());
        }
        let mut rc = RECT::default();
        // SAFETY: `rc` 为栈上有效 `RECT`；若 `hwnd` 无效则返回 `Err` 终止目标创建。
        unsafe { GetClientRect(hwnd, &mut rc)? };
        let dpi = window_dpi.unwrap_or(96.0);
        let props = D2D1_RENDER_TARGET_PROPERTIES {
            r#type: if low_memory_mode() {
                D2D1_RENDER_TARGET_TYPE_SOFTWARE
            } else {
                D2D1_RENDER_TARGET_TYPE_DEFAULT
            },
            dpiX: dpi,
            dpiY: dpi,
            pixelFormat: if self.transparent {
                D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                }
            } else {
                D2D1_PIXEL_FORMAT::default()
            },
            ..Default::default()
        };
        let hwnd_props = D2D1_HWND_RENDER_TARGET_PROPERTIES {
            hwnd,
            pixelSize: D2D_SIZE_U {
                width: (rc.right - rc.left).max(1) as u32,
                height: (rc.bottom - rc.top).max(1) as u32,
            },
            presentOptions: D2D1_PRESENT_OPTIONS_NONE,
        };
        // SAFETY: `hwnd` 已通过 `GetClientRect` 验证有效，`props` 与 `hwnd_props` 在调用期间存活。
        let target: ID2D1RenderTarget =
            unsafe { render_mode::create_hwnd_target(&self.d2d, props, &hwnd_props)? };
        if self.transparent {
            // ClearType 需要不透明底色；透明像素上改用灰度抗锯齿避免彩边。
            // SAFETY: `target` 刚创建完成，尚未进入 `BeginDraw`。
            unsafe { target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE) };
        }
        gfx_log(&format!(
            "建渲染目标 {}x{} 物理像素，DPI {:.1}x{:.1}",
            hwnd_props.pixelSize.width, hwnd_props.pixelSize.height, dpi, dpi
        ));
        self.brushes = Some(Brushes::new(target.clone()));
        self.target = Some(target);
        Ok(())
    }

    /// 立即把现有窗口目标切到 WM_DPICHANGED 携带的 DPI。
    ///
    /// `ensure_target` 在每帧之前也会做同样的对账；提供一个显式入口，
    /// 窗口过程才能在让 App 重建 DIP 布局之前先更新渲染目标。
    pub fn set_window_dpi(&mut self, dpi_x: u32, dpi_y: u32) {
        let dpi_x = dpi_x.max(96) as f32;
        let dpi_y = dpi_y.max(96) as f32;
        self.text_layouts.set_dpi(dpi_x, dpi_y);
        if let Some(target) = self.target.clone() {
            // SAFETY: `target` 在当前渲染线程有效且不处于 `BeginDraw` 会话内。
            unsafe {
                target.SetDpi(dpi_x, dpi_y);
            }
            gfx_log(&format!("窗口 DPI 更新为 {dpi_x:.1}x{dpi_y:.1}"));
        }
    }

    pub fn resize(&self, width: u32, height: u32) {
        if let Some(target) = &self.target {
            let size = D2D_SIZE_U {
                width: width.max(1),
                height: height.max(1),
            };
            if let Ok(window) = target.cast::<ID2D1HwndRenderTarget>() {
                // SAFETY: `size` 宽高均夹紧至 `>= 1`，`window` 在当前渲染线程有效。
                let _ = unsafe { window.Resize(&size) };
            }
        }
    }

    /// 当前渲染目标的尺寸（DIP）。无渲染目标时返回零矩形，此时布局仍可正常解算为空矩形。
    pub fn viewport(&self) -> Rect {
        match &self.target {
            Some(t) => {
                // SAFETY: `t` 为当前线程有效的 `ID2D1RenderTarget`。
                let s = unsafe { t.GetSize() };
                Rect::new(0.0, 0.0, s.width, s.height)
            }
            None => Rect::ZERO,
        }
    }

    /// 把指令列表回放成一帧。清屏色单独传入，
    /// 直接调用 `Clear` 比在指令列表中铺全屏矩形更高效。
    pub fn present(&mut self, hwnd: HWND, background: u32, list: &DrawList) -> Result<()> {
        self.ensure_target(hwnd)?;
        let Some(target) = self.target.clone() else {
            return Ok(());
        };

        // 渲染目标像素尺寸须与客户区一致。窗口隐藏期间调整尺寸时可能错过 WM_SIZE，
        // 若不同步会导致画面局部黑屏，因此每帧绘制前主动核对尺寸。
        // SAFETY: 在 `BeginDraw` 前对有效 `target` 与客户区物理像素尺寸做同步对账。
        unsafe {
            let mut rc = RECT::default();
            if GetClientRect(hwnd, &mut rc).is_ok() {
                let want = D2D_SIZE_U {
                    width: (rc.right - rc.left).max(1) as u32,
                    height: (rc.bottom - rc.top).max(1) as u32,
                };
                let have = target.GetPixelSize();
                if have.width != want.width || have.height != want.height {
                    gfx_log(&format!(
                        "目标尺寸 {}x{} 与客户区 {}x{} 不一致，重设",
                        have.width, have.height, want.width, want.height
                    ));
                    if let Ok(window) = target.cast::<ID2D1HwndRenderTarget>() {
                        let _ = window.Resize(&want);
                    }
                }
            }
        }

        self.frames += 1;
        if self.frames <= 3 || list.cmds().len() < 5 {
            // SAFETY: `target` 在当前线程有效，只读查询像素尺寸。
            let px = unsafe { target.GetPixelSize() };
            gfx_log(&format!(
                "第 {} 帧：{} 条指令，目标 {:?}",
                self.frames,
                list.cmds().len(),
                px
            ));
        }
        // SAFETY: `BeginDraw` 与 `EndDraw` 成对包围整帧回放；若 `EndDraw` 报错则立即清空目标相关缓存。
        unsafe {
            target.BeginDraw();
            if self.transparent {
                target.Clear(Some(&D2D1_COLOR_F::default()));
            } else {
                target.Clear(Some(&rgb(background)));
            }
            self.replay(&target, list);
            // D2DERR_RECREATE_TARGET 表示设备丢失，需清空目标以便下次重建。
            // 裁剪栈不平衡、非法几何等其他错误也会在此返回，debug 构建中需打印日志以便排查白屏问题。
            if let Err(e) = target.EndDraw(None, None) {
                #[cfg(debug_assertions)]
                eprintln!("EndDraw 失败: {e:?}");
                gfx_log(&format!("EndDraw 失败: {e:?}"));
                self.reset_target();
                return Err(e);
            }
        }
        Ok(())
    }

    /// 将 `DrawList` 回放到由 `prepare_snapshot` 准备好的离屏目标上。
    pub fn render_snapshot(&mut self, background: u32, list: &DrawList) -> Result<()> {
        let target = self
            .target
            .as_ref()
            .ok_or_else(|| windows::core::Error::from(windows::Win32::Foundation::E_FAIL))?
            .clone();
        // SAFETY: `target` 为有效的离屏 WIC 渲染目标，`BeginDraw` 与 `EndDraw` 成对调用。
        unsafe {
            target.BeginDraw();
            target.Clear(Some(&rgb(background)));
            self.replay(&target, list);
            if let Err(e) = target.EndDraw(None, None) {
                self.reset_target();
                return Err(e);
            }
        }
        Ok(())
    }

    #[allow(clippy::map_entry)] // 键尚未占用时，填充缓存需要调用本结构的其他 &mut self 方法。
    fn replay(&mut self, target: &ID2D1RenderTarget, list: &DrawList) {
        let (mut dpi_x, mut dpi_y) = (96.0_f32, 96.0_f32);
        // SAFETY: `target` 有效，读取当前目标 DPI 到栈上 `f32`。
        unsafe {
            target.GetDpi(&mut dpi_x, &mut dpi_y);
        }
        self.text_layouts.set_dpi(dpi_x, dpi_y);
        let math_density = (dpi_x / 96.0 * 1.5).clamp(2.0, 4.0);
        // SAFETY: `target` 有效，查询当前 DIP 视口尺寸。
        let size = unsafe { target.GetSize() };
        let resources = list.visible_resources(Rect::from_size(0.0, 0.0, size.width, size.height));
        let visible = resources
            .iter()
            .filter_map(|index| match &list.cmds()[*index] {
                DrawCmd::Image {
                    src,
                    rect,
                    thumbnail,
                    ..
                } => Some(if *thumbnail {
                    thumbnail_key(src, thumbnail_edge(*rect, dpi_x))
                } else {
                    src.clone()
                }),
                DrawCmd::WallpaperSurface { src, .. } => Some(src.clone()),
                DrawCmd::Math {
                    tex,
                    font_size,
                    color,
                    wrap,
                    ..
                } => Some(crate::ui::math_layout::bitmap_key_for(
                    tex,
                    *font_size,
                    *color,
                    math_density,
                    *wrap,
                )),
                _ => None,
            })
            .collect::<std::collections::HashSet<_>>();
        for source in self.local_images.refresh(&visible) {
            self.bitmaps.retain(|key, _| bitmap_source(key) != source);
            self.wallpaper_brushes
                .retain(|(cached, _), _| cached != &source);
        }
        // 先把这一帧要用的图标几何建齐。放在循环外是借用规则的要求：
        // 循环里同时拿着画刷缓存（&mut 一个字段）和几何缓存（另一个字段）
        for (index, cmd) in list.cmds().iter().enumerate() {
            match cmd {
                DrawCmd::Image {
                    src,
                    rect,
                    thumbnail,
                    ..
                } if resources.binary_search(&index).is_ok() => {
                    if *thumbnail {
                        self.ensure_thumbnail(src, thumbnail_edge(*rect, dpi_x));
                    } else {
                        self.ensure_bitmap(src);
                    }
                }
                DrawCmd::WallpaperSurface { src, .. }
                    if resources.binary_search(&index).is_ok() =>
                {
                    self.ensure_bitmap(src);
                }
                DrawCmd::Math {
                    tex,
                    font_size,
                    color,
                    wrap,
                    ..
                } => {
                    if resources.binary_search(&index).is_err() {
                        continue;
                    }
                    let key = crate::ui::math_layout::bitmap_key_for(
                        tex,
                        *font_size,
                        *color,
                        math_density,
                        *wrap,
                    );
                    if !self.bitmaps.contains_key(&key) {
                        let bitmap = crate::ui::math_layout::pixels_for(
                            tex,
                            *font_size,
                            *color,
                            math_density,
                            *wrap,
                        )
                        .ok()
                        .and_then(|image| math_bitmap::upload(target, &image).ok());
                        self.cache_bitmap(key, bitmap);
                    }
                }
                DrawCmd::Icon { icon, .. } => self.ensure_icon(*icon),
                DrawCmd::Logo { .. } if self.logo.is_none() => {
                    self.logo = build_logo(&self.d2d, target).ok();
                }
                _ => {}
            }
        }
        self.trim_bitmap_cache(&visible);
        let Some(brushes) = self.brushes.as_mut() else {
            return;
        };
        // Brush mappings survive frames and are discarded with their source bitmap or target.
        let wallpaper_brushes = &mut self.wallpaper_brushes;

        for (index, cmd) in list.cmds().iter().enumerate() {
            match cmd {
                DrawCmd::Math {
                    rect,
                    tex,
                    font_size,
                    color,
                    wrap,
                } => {
                    if resources.binary_search(&index).is_err() {
                        continue;
                    }
                    let key = if wrap.is_none() {
                        crate::ui::math_layout::bitmap_key(tex, *font_size, *color, math_density)
                    } else {
                        crate::ui::math_layout::bitmap_key_for(
                            tex,
                            *font_size,
                            *color,
                            math_density,
                            *wrap,
                        )
                    };
                    if let Some(Some(bitmap)) = self.bitmaps.peek(&key) {
                        // SAFETY: `bitmap` 与 `target` 处于同一设备上下文且在 `BeginDraw` 内有效。
                        unsafe {
                            target.DrawBitmap(
                                bitmap,
                                Some(&d2d_rect(rect)),
                                1.0,
                                D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                                None,
                            );
                        }
                    } else if let (Some(brush), Some(format)) = (
                        brushes.get(*color),
                        self.formats.get(&(
                            TextStyle::DocumentMono,
                            Align::Leading,
                            Emphasis::None,
                        )),
                    ) {
                        let text = mochi_core::text_util::truncate_chars(tex, 400)
                            .encode_utf16()
                            .collect::<Vec<_>>();
                        // SAFETY: `text`、`format` 与 `brush` 在同步 `DrawText` 期间均有效。
                        unsafe {
                            target.DrawText(
                                &text,
                                &format,
                                &d2d_rect(rect),
                                &brush,
                                Default::default(),
                                Default::default(),
                            );
                        }
                    }
                }
                DrawCmd::Caret { visible: false, .. } => {}
                DrawCmd::ScaledText {
                    rect,
                    text,
                    style,
                    color,
                    align,
                    scale,
                } => {
                    let Some(brush) = brushes.get(*color) else {
                        continue;
                    };
                    let scale = if scale.is_finite() {
                        scale.clamp(0.001, 64.)
                    } else {
                        1.0
                    };
                    let Some(layout) = self.text_layouts.get(
                        text,
                        text_layout::Font::standard(*style, *align, Emphasis::None),
                        rect.width() / scale,
                        rect.height() / scale,
                        scale,
                    ) else {
                        continue;
                    };
                    let transform = Matrix3x2 {
                        M11: scale,
                        M12: 0.,
                        M21: 0.,
                        M22: scale,
                        M31: rect.left,
                        M32: rect.top,
                    };
                    // SAFETY: Draw the immutable layout under the local transform, then restore it.
                    unsafe {
                        target.SetTransform(&transform);
                        target.DrawTextLayout(pt(0.0, 0.0), &layout, &brush, Default::default());
                        target.SetTransform(&Matrix3x2::identity());
                    }
                }
                DrawCmd::Polyline {
                    points,
                    color,
                    width,
                } => {
                    if let Some(brush) = brushes.get(*color) {
                        // SAFETY: `brush` 属于当前 `target`，逐段绘制折线。
                        unsafe {
                            target.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                            for pair in points.windows(2) {
                                target.DrawLine(
                                    pt(pair[0].0, pair[0].1),
                                    pt(pair[1].0, pair[1].1),
                                    &brush,
                                    *width,
                                    None,
                                );
                            }
                        }
                    }
                }
                DrawCmd::Line {
                    from,
                    to,
                    color,
                    width,
                } => {
                    if let Some(brush) = brushes.get(*color) {
                        // SAFETY: `brush` 属于当前 `target`。
                        unsafe {
                            target.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                            target.DrawLine(
                                pt(from.0, from.1),
                                pt(to.0, to.1),
                                &brush,
                                *width,
                                None,
                            );
                        }
                    }
                }
                DrawCmd::Circle {
                    center,
                    radius,
                    color,
                } => {
                    if let Some(brush) = brushes.get(*color) {
                        let shape = windows::Win32::Graphics::Direct2D::D2D1_ELLIPSE {
                            point: pt(center.0, center.1),
                            radiusX: *radius,
                            radiusY: *radius,
                        };
                        // SAFETY: `shape` 在栈上有效，`brush` 属于当前 `target`。
                        unsafe {
                            target.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                            target.FillEllipse(&shape, &brush);
                        }
                    }
                }
                DrawCmd::CubicBezier {
                    from,
                    control1,
                    control2,
                    to,
                    color,
                    width,
                } => {
                    let Some(brush) = brushes.get(*color) else {
                        continue;
                    };
                    let Some(key) = CubicBezierKey::new([*from, *control1, *control2, *to]) else {
                        continue;
                    };
                    let geometry = if let Some(geometry) = self.bezier_geometry.get(&key) {
                        geometry.clone()
                    } else {
                        let Ok(geometry) = key.build(&self.d2d) else {
                            continue;
                        };
                        self.bezier_geometry.insert_bounded(key, geometry.clone());
                        geometry
                    };
                    // SAFETY: The cached, closed geometry belongs to this renderer's factory.
                    unsafe {
                        target.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                        target.DrawGeometry(&geometry, &brush, *width, None);
                    }
                }
                DrawCmd::Rect { rect, color }
                | DrawCmd::Caret {
                    rect,
                    color,
                    visible: true,
                } => {
                    let Some(brush) = brushes.get(*color) else {
                        continue;
                    };
                    // 面板底色和 1px 分隔线关掉反锯齿，避免非整数边界模糊成两像素灰缝。
                    // SAFETY: 临时切换 `ALIASED` 填充矩形后立即恢复 `PER_PRIMITIVE`。
                    unsafe {
                        target.SetAntialiasMode(D2D1_ANTIALIAS_MODE_ALIASED);
                        target.FillRectangle(&d2d_rect(rect), &brush);
                        target.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                    }
                }
                DrawCmd::Text {
                    rect,
                    text,
                    style,
                    color,
                    align,
                    emphasis,
                } => {
                    if let Emphasis::Styled { bg: Some(bg), .. } = emphasis {
                        if let Some(fill) = brushes.get(*bg) {
                            // SAFETY: `fill` 属于当前 `target`。
                            unsafe {
                                target.FillRectangle(&d2d_rect(rect), &fill);
                            }
                        }
                    }
                    let color = match emphasis {
                        Emphasis::Styled { fg: Some(fg), .. } => *fg,
                        _ => *color,
                    };
                    let Some(brush) = brushes.get(color) else {
                        continue;
                    };
                    let Some(layout) = self.text_layouts.get(
                        text,
                        text_layout::Font::standard(*style, *align, *emphasis),
                        rect.width(),
                        rect.height(),
                        1.0,
                    ) else {
                        continue;
                    };
                    // SAFETY: The cached immutable layout and target brush remain live during drawing.
                    unsafe {
                        target.DrawTextLayout(
                            pt(rect.left, rect.top),
                            &layout,
                            &brush,
                            windows::Win32::Graphics::Direct2D::D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                        );
                        if let Emphasis::Styled { flags, .. } = emphasis {
                            if flags & 4 != 0 {
                                target.DrawLine(
                                    pt(rect.left, rect.bottom - 4.0),
                                    pt(rect.right, rect.bottom - 4.0),
                                    &brush,
                                    1.0,
                                    None,
                                );
                            }
                            if flags & 8 != 0 {
                                let y = (rect.top + rect.bottom) / 2.0;
                                target.DrawLine(
                                    pt(rect.left, y),
                                    pt(rect.right, y),
                                    &brush,
                                    1.0,
                                    None,
                                );
                            }
                        }
                    }
                }
                DrawCmd::FontText {
                    rect,
                    text,
                    family,
                    size,
                    color,
                    align,
                } => {
                    let Some(brush) = brushes.get(*color) else {
                        continue;
                    };
                    let Some(layout) = self.text_layouts.get(
                        text,
                        text_layout::Font::preview(family, *size, *align),
                        rect.width(),
                        rect.height(),
                        1.0,
                    ) else {
                        continue;
                    };
                    // SAFETY: The cached immutable layout and target brush remain live during drawing.
                    unsafe {
                        target.DrawTextLayout(
                            pt(rect.left, rect.top),
                            &layout,
                            &brush,
                            windows::Win32::Graphics::Direct2D::D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                        );
                    }
                }
                DrawCmd::PatternedLine {
                    rect,
                    color,
                    alpha,
                    dash,
                    gap,
                } => {
                    let Some(brush) = brushes.get(*color) else {
                        continue;
                    };
                    // SAFETY: 临时修改共享缓存画刷的不透明度并在退出前精确恢复原值。
                    unsafe {
                        let opacity = brush.GetOpacity();
                        brush.SetOpacity(*alpha);
                        target.SetAntialiasMode(D2D1_ANTIALIAS_MODE_ALIASED);
                        let mut x = rect.left;
                        while x < rect.right {
                            let segment =
                                Rect::new(x, rect.top, (x + dash).min(rect.right), rect.bottom);
                            target.FillRectangle(&d2d_rect(&segment), &brush);
                            x += dash + gap;
                        }
                        brush.SetOpacity(opacity);
                        target.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                    }
                }
                DrawCmd::RectAlpha { rect, color, alpha } => {
                    let Some(brush) = brushes.get_alpha(*color, *alpha) else {
                        continue;
                    };
                    // SAFETY: `brush` 属于当前 `target`，填充完毕后恢复默认反锯齿模式。
                    unsafe {
                        target.SetAntialiasMode(D2D1_ANTIALIAS_MODE_ALIASED);
                        target.FillRectangle(&d2d_rect(rect), &brush);
                        target.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                    }
                }
                DrawCmd::ShapeBorder {
                    rect,
                    ellipse,
                    width,
                    color,
                } => {
                    let Some(brush) = brushes.get(*color) else {
                        continue;
                    };
                    // SAFETY: 栈上几何结构与缓存画刷在当前 `BeginDraw` 会话内有效。
                    unsafe {
                        if *ellipse {
                            let shape = windows::Win32::Graphics::Direct2D::D2D1_ELLIPSE {
                                point: pt(
                                    (rect.left + rect.right) / 2.0,
                                    (rect.top + rect.bottom) / 2.0,
                                ),
                                radiusX: rect.width() / 2.0,
                                radiusY: rect.height() / 2.0,
                            };
                            target.DrawEllipse(&shape, &brush, *width, None);
                        } else {
                            target.DrawRectangle(&d2d_rect(rect), &brush, *width, None);
                        }
                    }
                }
                DrawCmd::RoundedRect {
                    rect,
                    radius,
                    color,
                }
                | DrawCmd::SolidButton {
                    rect,
                    radius,
                    color,
                }
                | DrawCmd::Surface {
                    rect,
                    radius,
                    color,
                } => {
                    let Some(brush) = brushes.get(*color) else {
                        continue;
                    };
                    let r = crate::ui::theme::effective_radius(*radius, *rect);
                    let rr = D2D1_ROUNDED_RECT {
                        rect: d2d_rect(rect),
                        radiusX: r,
                        radiusY: r,
                    };
                    // SAFETY: `rr` 与 `brush` 有效。
                    unsafe { target.FillRoundedRectangle(&rr, &brush) };
                }
                DrawCmd::WallpaperSurface {
                    rect,
                    radius,
                    color,
                    alpha,
                    src,
                    image_rect,
                } => {
                    if resources.binary_search(&index).is_err() {
                        continue;
                    }
                    let r = crate::ui::theme::effective_radius(*radius, *rect);
                    let rr = D2D1_ROUNDED_RECT {
                        rect: d2d_rect(rect),
                        radiusX: r,
                        radiusY: r,
                    };
                    let Some(base) = brushes.get(*color) else {
                        continue;
                    };
                    // 先铺不透明主题底色，防止透明 PNG 像素或壁纸缩放范围外的区域露出底层颜色。
                    // SAFETY: `base` 属于当前 `target`。
                    unsafe { target.FillRoundedRectangle(&rr, &base) };

                    let key = wallpaper_brush_key(src, image_rect);
                    let wallpaper_brush = if let Some(brush) = wallpaper_brushes.get(&key) {
                        Some(brush.clone())
                    } else if let Some(bitmap) = self.bitmaps.peek(src).cloned().flatten() {
                        // SAFETY: `bitmap` 属于当前 `target`。
                        let size = unsafe { bitmap.GetSize() };
                        wallpaper_brush_transform(*image_rect, size.width, size.height).and_then(
                            |transform| {
                                let properties = D2D1_BITMAP_BRUSH_PROPERTIES {
                                    extendModeX: D2D1_EXTEND_MODE_CLAMP,
                                    extendModeY: D2D1_EXTEND_MODE_CLAMP,
                                    interpolationMode: D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                                };
                                // SAFETY: `bitmap` 与 `target` 同源，`properties` 在栈上有效。
                                let brush = unsafe {
                                    target.CreateBitmapBrush(&bitmap, Some(&properties), None)
                                }
                                .ok()?;
                                // SAFETY: 对新建位图画刷写入有限值的仿射矩阵。
                                unsafe { brush.SetTransform(&transform) };
                                wallpaper_brushes.insert_bounded(key, brush.clone());
                                Some(brush)
                            },
                        )
                    } else {
                        None
                    };

                    if let Some(brush) = wallpaper_brush {
                        let image_clip = rect.intersect(image_rect);
                        if !image_clip.is_empty() {
                            // 将位图画刷限制在缩放后壁纸边界内，防止 `scale < 100` 时边缘像素被夹紧拉伸。
                            // SAFETY: `PushAxisAlignedClip` 与紧随其后的 `PopAxisAlignedClip` 成对平衡。
                            unsafe {
                                target.PushAxisAlignedClip(
                                    &d2d_rect(&image_clip),
                                    D2D1_ANTIALIAS_MODE_ALIASED,
                                );
                                target.FillRoundedRectangle(&rr, &brush);
                                target.PopAxisAlignedClip();
                            }
                        }
                        if let Some(tint) = brushes.get_alpha(*color, *alpha) {
                            // SAFETY: `tint` 属于当前 `target`。
                            unsafe { target.FillRoundedRectangle(&rr, &tint) };
                        }
                    }
                }
                DrawCmd::RoundedRectAlpha {
                    rect,
                    radius,
                    color,
                    alpha,
                } => {
                    let Some(brush) = brushes.get_alpha(*color, *alpha) else {
                        continue;
                    };
                    let r = crate::ui::theme::effective_radius(*radius, *rect);
                    let rr = D2D1_ROUNDED_RECT {
                        rect: d2d_rect(rect),
                        radiusX: r,
                        radiusY: r,
                    };
                    // SAFETY: `rr` 与刚创建的 `brush` 均有效。
                    unsafe {
                        target.FillRoundedRectangle(&rr, &brush);
                    }
                }
                DrawCmd::RoundedBorder {
                    rect,
                    radius,
                    color,
                } => {
                    let Some(brush) = brushes.get(*color) else {
                        continue;
                    };
                    // 描边以路径为中心，向内缩半像素才能落在盒子里且清晰
                    let inner = Rect::new(
                        rect.left + 0.5,
                        rect.top + 0.5,
                        rect.right - 0.5,
                        rect.bottom - 0.5,
                    );
                    let r = crate::ui::theme::effective_radius(*radius, *rect);
                    let stroke_r = if r > 0.0 { (r - 0.5).max(0.5) } else { 0.0 };
                    let rr = D2D1_ROUNDED_RECT {
                        rect: d2d_rect(&inner),
                        radiusX: stroke_r,
                        radiusY: stroke_r,
                    };
                    // SAFETY: `rr` 与 `brush` 有效。
                    unsafe { target.DrawRoundedRectangle(&rr, &brush, 1.0, None) };
                }
                DrawCmd::Icon { rect, icon, color } => {
                    if let Some(geometry) = self.icon_geometry.get(icon) {
                        geometry.draw(target, brushes, *rect, *color, &self.icon_stroke);
                    }
                }
                DrawCmd::Image {
                    rect,
                    src,
                    alt,
                    rotation,
                    fill,
                    thumbnail,
                } => {
                    if resources.binary_search(&index).is_err() {
                        continue;
                    }
                    let key = if *thumbnail {
                        thumbnail_key(src, thumbnail_edge(*rect, dpi_x))
                    } else {
                        src.clone()
                    };
                    match self.bitmaps.peek(&key).cloned().flatten() {
                        Some(bitmap) => {
                            // SAFETY: `bitmap` 属于当前 `target`。
                            let size = unsafe { bitmap.GetSize() };
                            // 查看器（已算好尺寸）填满矩形；文档里的图按宽度等比缩放、顶部左对齐
                            let dest = if *fill {
                                d2d_rect(rect)
                            } else {
                                let scale = if size.width > 0.0 {
                                    (rect.width() / size.width).min(1.0)
                                } else {
                                    1.0
                                };
                                let w = size.width * scale;
                                let h = (size.height * scale).min(rect.height());
                                D2D_RECT_F {
                                    left: rect.left,
                                    top: rect.top,
                                    right: rect.left + w,
                                    bottom: rect.top + h,
                                }
                            };
                            // SAFETY: `bitmap` 与 `target` 同源；旋转分支在绘制后立即恢复单位矩阵。
                            unsafe {
                                if *rotation != 0 {
                                    // 绕矩形中心旋转：目标矩形本身按旋转后的宽高给，这里把它转回图片的方向
                                    let cx = (rect.left + rect.right) / 2.0;
                                    let cy = (rect.top + rect.bottom) / 2.0;
                                    let angle = (*rotation as f32).to_radians();
                                    let (s, c) = angle.sin_cos();
                                    let rot = Matrix3x2 {
                                        M11: c,
                                        M12: s,
                                        M21: -s,
                                        M22: c,
                                        M31: cx - c * cx + s * cy,
                                        M32: cy - s * cx - c * cy,
                                    };
                                    target.SetTransform(&rot);
                                    // 目标矩形保持图片自己的长宽比（调用方按未旋转的尺寸给），旋转全交给变换
                                    target.DrawBitmap(
                                        &bitmap,
                                        Some(&dest),
                                        1.0,
                                        D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                                        None,
                                    );
                                    target.SetTransform(&Matrix3x2::identity());
                                } else {
                                    target.DrawBitmap(
                                        &bitmap,
                                        Some(&dest),
                                        1.0,
                                        D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                                        None,
                                    );
                                }
                            }
                        }
                        None => {
                            // 占位：虚线感的边框 + alt/路径文字，让人知道这里本该有图
                            let (Some(border), Some(muted)) = (
                                brushes.get(theme::tokens().palette(false).border),
                                brushes.get(theme::tokens().palette(false).muted),
                            ) else {
                                continue;
                            };
                            let placeholder = D2D_RECT_F {
                                left: rect.left,
                                top: rect.top,
                                right: rect.right,
                                bottom: (rect.top + 56.0).min(rect.bottom),
                            };
                            // SAFETY: `border` 属于当前 `target`。
                            unsafe {
                                target.DrawRectangle(&placeholder, &border, 1.0, None);
                            }
                            let label = if is_remote_source(src)
                                && !crate::app::remote_image_cache::global().is_failed(src)
                            {
                                if alt.is_empty() {
                                    "正在加载图片…".to_owned()
                                } else {
                                    format!("{alt}（加载中…）")
                                }
                            } else if alt.is_empty() {
                                format!("图片加载失败：{src}")
                            } else {
                                format!("{alt}（图片加载失败：{src}）")
                            };
                            if let Some(format) = self.formats.get(&(
                                TextStyle::Caption,
                                Align::Leading,
                                Emphasis::None,
                            )) {
                                let utf16: Vec<u16> = label.encode_utf16().collect();
                                let text_rect = D2D_RECT_F {
                                    left: (rect.left + 8.0).min(placeholder.right),
                                    top: (rect.top + 6.0).min(placeholder.bottom),
                                    right: (placeholder.right - 8.0).max(rect.left + 8.0),
                                    bottom: (placeholder.bottom - 6.0).max(rect.top + 6.0),
                                };
                                // SAFETY: `utf16`、`format` 与 `muted` 均在同步调用期间有效。
                                unsafe {
                                    target.DrawText(
                                        &utf16,
                                        &format,
                                        &text_rect,
                                        &muted,
                                        windows::Win32::Graphics::Direct2D::D2D1_DRAW_TEXT_OPTIONS_CLIP,
                                        Default::default(),
                                    );
                                }
                            }
                        }
                    }
                }
                DrawCmd::Logo { rect } => {
                    let Some(logo) = &self.logo else { continue };
                    let scale = rect.width().min(rect.height()) / 512.0;
                    let transform = Matrix3x2 {
                        M11: scale,
                        M12: 0.0,
                        M21: 0.0,
                        M22: scale,
                        M31: rect.left,
                        M32: rect.top,
                    };
                    // SAFETY: `logo` 资源与 `target` 同源，绘制完成后立即还原单位变换。
                    unsafe {
                        target.SetTransform(&transform);
                        draw_logo(target, logo, &self.icon_stroke);
                        target.SetTransform(&Matrix3x2::identity());
                    }
                }
                DrawCmd::Canvas {
                    rect,
                    size,
                    scene,
                    backdrop,
                    clear,
                } => self.canvases.draw(
                    target,
                    &self.d2d,
                    &self.formats,
                    brushes,
                    &canvas::Canvas {
                        rect: *rect,
                        size: *size,
                        scene,
                        backdrop: *backdrop,
                        clear: *clear,
                    },
                ),
                // SAFETY: 与 `DrawList` 中成对的 `PopClip` 平衡裁剪栈。
                DrawCmd::PushClip { rect } => unsafe {
                    target.PushAxisAlignedClip(&d2d_rect(rect), D2D1_ANTIALIAS_MODE_ALIASED);
                },
                // SAFETY: `DrawList` 构建方保证与前置 `PushClip` 一一对应。
                DrawCmd::PopClip => unsafe { target.PopAxisAlignedClip() },
                // SAFETY: D2D 1.0 支持传入 `None` 图层对象由运行时管理图层池，并与 `EndOpacity` 成对。
                DrawCmd::BeginOpacity { rect, opacity } => unsafe {
                    use windows::Win32::Graphics::Direct2D::{ID2D1Layer, D2D1_LAYER_PARAMETERS};
                    let parameters = D2D1_LAYER_PARAMETERS {
                        contentBounds: d2d_rect(rect),
                        maskTransform: Matrix3x2::identity(),
                        opacity: *opacity,
                        ..Default::default()
                    };
                    target.PushLayer(&parameters, None::<&ID2D1Layer>);
                },
                // SAFETY: `DrawList` 构建方保证与前置 `BeginOpacity` 一一对应。
                DrawCmd::EndOpacity => unsafe { target.PopLayer() },
            }
        }
    }
}

/// 离屏位图句柄，图形实现不泄漏到 App。
pub struct Snapshot {
    bitmap: windows::Win32::Graphics::Imaging::IWICBitmap,
    // A snapshot may outlive the Renderer that created it.
    _com: mochi_platform::com::ComGuard,
}

#[cfg(test)]
mod resource_tests;
#[cfg(test)]
mod tests;
