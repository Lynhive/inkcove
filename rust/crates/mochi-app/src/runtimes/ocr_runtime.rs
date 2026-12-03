//! 工作区图片与扫描版 PDF 后台 OCR 运行时（EcoQoS `Windows.Media.Ocr` + WIC 缩略图管线）。
//!
//! 设计要点：
//! 1. 按需拉起后台工作线程 `mochi-ocr-eco`，队列排空后释放 WinRT `OcrEngine` 与数据库连接并退出线程；
//! 2. 后台线程启用 `THREAD_PRIORITY_BELOW_NORMAL` 与 `ThreadPowerThrottling`（`EXECUTION_SPEED`），降低对前台渲染与输入的调度干扰；
//! 3. 还原 CJK 词间间距，修正 `Windows.Media.Ocr` 在中文字符间插入空格的问题，并对齐词级归一化边界框。

use anyhow::{ensure, Context, Result};
use mochi_core::ai::tools::host::InspectedImage;
use mochi_core::image_ocr::{
    self, ImageOcrStore, OcrDocumentPayload, OcrLineRecord, OcrNormBox, OcrWordBox,
};
use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use windows::core::HSTRING;
use windows::Data::Pdf::{PdfDocument, PdfPageRenderOptions};
use windows::Graphics::Imaging::{BitmapDecoder, BitmapPixelFormat, SoftwareBitmap};
mod engine;
#[cfg(test)]
pub use engine::is_language_supported;
pub use engine::Engine as OcrEngine;
use windows::Storage::StorageFile;
use windows::Storage::Streams::{DataReader, DataWriter, InMemoryRandomAccessStream};
use windows::Win32::Foundation::HGLOBAL;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::{
    CoCreateInstance,
    StructuredStorage::{CreateStreamOnHGlobal, GetHGlobalFromStream},
    CLSCTX_INPROC_SERVER, STATFLAG_NONAME, STATSTG,
};
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Threading::{
    GetCurrentThread, SetThreadInformation, SetThreadPriority, ThreadPowerThrottling,
    THREAD_POWER_THROTTLING_CURRENT_VERSION, THREAD_POWER_THROTTLING_EXECUTION_SPEED,
    THREAD_POWER_THROTTLING_STATE, THREAD_PRIORITY_BELOW_NORMAL,
};
use windows::Win32::UI::Shell::SHCreateMemStream;

const MAX_IMAGE_FILE_BYTES: u64 = 16 * 1024 * 1024;
const MAX_WIC_PNG_BYTES: usize = 12 * 1024 * 1024;
const MAX_AUTO_PDF_PAGES: u32 = 32;
const PDF_OCR_TARGET_WIDTH: u32 = 1200;

#[derive(Debug, Clone)]
enum OcrJob {
    ImageFile {
        workspace_root: PathBuf,
        image_path: PathBuf,
    },
    PdfPagePng {
        workspace_root: PathBuf,
        pdf_path: PathBuf,
        page_zero_based: u32,
        png_bytes: Vec<u8>,
    },
    PdfDocumentSweep {
        workspace_root: PathBuf,
        pdf_path: PathBuf,
        max_pages: u32,
    },
    WorkspaceSweep {
        workspace_root: PathBuf,
    },
}

#[derive(Default)]
struct DispatcherState {
    queue: VecDeque<OcrJob>,
    worker_running: bool,
}

static DISPATCHER: OnceLock<Mutex<DispatcherState>> = OnceLock::new();

fn dispatcher() -> &'static Mutex<DispatcherState> {
    DISPATCHER.get_or_init(|| Mutex::new(DispatcherState::default()))
}

/// 将单张新落盘的工作区图片送入后台 EcoQoS OCR 队列。
pub fn enqueue_image_file(workspace_root: &Path, image_path: &Path) {
    if !image_ocr::is_indexable_raster_image(image_path) {
        return;
    }
    push_job(OcrJob::ImageFile {
        workspace_root: workspace_root.to_path_buf(),
        image_path: image_path.to_path_buf(),
    });
}

/// 将刚渲染出的 PDF 页面位图送入后台 EcoQoS OCR 队列。
pub fn enqueue_pdf_page_png(
    workspace_root: &Path,
    pdf_path: &Path,
    page_zero_based: u32,
    png_bytes: Vec<u8>,
) {
    if png_bytes.is_empty() || image_ocr::workspace_rel_key(workspace_root, pdf_path).is_none() {
        return;
    }
    push_job(OcrJob::PdfPagePng {
        workspace_root: workspace_root.to_path_buf(),
        pdf_path: pdf_path.to_path_buf(),
        page_zero_based,
        png_bytes,
    });
}

/// 打开工作区内的扫描版 PDF 时，按需在后台低优先级补齐前若干页的 OCR 侧车索引。
pub fn enqueue_pdf_document_sweep(workspace_root: &Path, pdf_path: &Path, page_count: usize) {
    if page_count == 0 || image_ocr::workspace_rel_key(workspace_root, pdf_path).is_none() {
        return;
    }
    push_job(OcrJob::PdfDocumentSweep {
        workspace_root: workspace_root.to_path_buf(),
        pdf_path: pdf_path.to_path_buf(),
        max_pages: (page_count as u32).min(MAX_AUTO_PDF_PAGES),
    });
}

/// 工作区打开或外部批量导入资产后，按需增量扫描尚未索引的本地图片。
pub fn enqueue_workspace_sweep(workspace_root: &Path) {
    push_job(OcrJob::WorkspaceSweep {
        workspace_root: workspace_root.to_path_buf(),
    });
}

fn push_job(job: OcrJob) {
    let mut guard = dispatcher().lock().unwrap_or_else(|e| e.into_inner());
    // 合并重复的整库巡检请求，避免短时间内重复排队
    if let OcrJob::WorkspaceSweep { workspace_root } = &job {
        if guard.queue.iter().any(|existing| {
            matches!(
                existing,
                OcrJob::WorkspaceSweep { workspace_root: r } if r == workspace_root
            )
        }) {
            return;
        }
    }
    guard.queue.push_back(job);
    if !guard.worker_running {
        guard.worker_running = true;
        if std::thread::Builder::new()
            .name("mochi-ocr-eco".into())
            .spawn(worker_loop)
            .is_err()
        {
            guard.worker_running = false;
        }
    }
}

fn worker_loop() {
    // Each engine owns its worker's WinRT apartment and shared runtime.
    apply_eco_qos_to_current_thread();

    let mut engine: Option<OcrEngine> = None;

    loop {
        let next_job = {
            let mut guard = dispatcher().lock().unwrap_or_else(|e| e.into_inner());
            match guard.queue.pop_front() {
                Some(job) => job,
                None => {
                    guard.worker_running = false;
                    break;
                }
            }
        };

        if engine.is_none() {
            engine = create_ocr_engine().ok();
        }
        let Some(ocr_engine) = engine.as_ref() else {
            // 当前系统无可用 OCR 语言包时清空队列并退出，不驻留空转线程
            let mut guard = dispatcher().lock().unwrap_or_else(|e| e.into_inner());
            guard.queue.clear();
            guard.worker_running = false;
            break;
        };

        match next_job {
            OcrJob::ImageFile {
                workspace_root,
                image_path,
            } => {
                let _ = index_single_image_with_engine(&workspace_root, &image_path, ocr_engine);
            }
            OcrJob::PdfPagePng {
                workspace_root,
                pdf_path,
                page_zero_based,
                png_bytes,
            } => {
                let _ = index_pdf_page_bytes_with_engine(
                    &workspace_root,
                    &pdf_path,
                    page_zero_based,
                    &png_bytes,
                    ocr_engine,
                );
            }
            OcrJob::PdfDocumentSweep {
                workspace_root,
                pdf_path,
                max_pages,
            } => {
                let _ = sweep_pdf_document_with_engine(
                    &workspace_root,
                    &pdf_path,
                    max_pages,
                    ocr_engine,
                );
            }
            OcrJob::WorkspaceSweep { workspace_root } => {
                let _ = sweep_workspace_images_with_engine(&workspace_root, ocr_engine);
            }
        }

        std::thread::yield_now();
    }
    // `engine` 在此随栈帧自动析构，WinRT OcrEngine 与解码缓存归零。
}

/// 将当前后台线程降为低优先级并开启 Windows EcoQoS 能效节流。
pub fn apply_eco_qos_to_current_thread() {
    // SAFETY: `GetCurrentThread` 返回当前线程伪句柄；`state` 按 `THREAD_POWER_THROTTLING_STATE` 对齐与精确字节长度传入。
    unsafe {
        let thread = GetCurrentThread();
        let _ = SetThreadPriority(thread, THREAD_PRIORITY_BELOW_NORMAL);
        let state = THREAD_POWER_THROTTLING_STATE {
            Version: THREAD_POWER_THROTTLING_CURRENT_VERSION,
            ControlMask: THREAD_POWER_THROTTLING_EXECUTION_SPEED,
            StateMask: THREAD_POWER_THROTTLING_EXECUTION_SPEED,
        };
        let _ = SetThreadInformation(
            thread,
            ThreadPowerThrottling,
            (&state as *const THREAD_POWER_THROTTLING_STATE).cast(),
            std::mem::size_of::<THREAD_POWER_THROTTLING_STATE>() as u32,
        );
    }
}

/// 创建 Windows 原生内置 `OcrEngine`（优先跟随系统用户语言配置，回退简体中文与英文）。
pub fn create_ocr_engine() -> Result<OcrEngine> {
    OcrEngine::create()
}

/// 在独立 MTA 线程同步识别图像字节（安全兼容 UI STA 线程或测试线程直接调用）。
pub fn recognize_image_bytes(bytes: &[u8]) -> Result<OcrDocumentPayload> {
    let owned = bytes.to_vec();
    std::thread::Builder::new()
        .name("mochi-ocr-oneshot".into())
        .spawn(move || {
            let engine = create_ocr_engine()?;
            recognize_image_bytes_with_engine(&owned, &engine)
        })
        .context(mochi_i18n::pick(
            "启动 OCR 识别线程失败",
            "Failed to start OCR recognition thread",
        ))?
        .join()
        .map_err(|_| {
            anyhow::anyhow!(
                "{}",
                mochi_i18n::pick(
                    "OCR 识别线程异常终止",
                    "OCR recognition thread terminated unexpectedly"
                )
            )
        })?
}

/// 同步为指定工作区执行一次完整本地图片 OCR 索引（供确定性集成测试或即时刷新调用）。
pub fn index_workspace_images_now(workspace_root: &Path) -> Result<usize> {
    let root = workspace_root.to_path_buf();
    std::thread::Builder::new()
        .name("mochi-ocr-sync".into())
        .spawn(move || {
            apply_eco_qos_to_current_thread();
            let engine = create_ocr_engine()?;
            sweep_workspace_images_with_engine(&root, &engine)
        })
        .context(mochi_i18n::pick(
            "启动同步 OCR 索引线程失败",
            "Failed to start synchronous OCR indexing thread",
        ))?
        .join()
        .map_err(|_| {
            anyhow::anyhow!(
                "{}",
                mochi_i18n::pick(
                    "同步 OCR 索引线程异常终止",
                    "Synchronous OCR indexing thread terminated unexpectedly"
                )
            )
        })?
}

fn recognize_image_bytes_with_engine(
    bytes: &[u8],
    engine: &OcrEngine,
) -> Result<OcrDocumentPayload> {
    ensure!(
        !bytes.is_empty(),
        "{}",
        mochi_i18n::pick("图片字节为空", "Image bytes are empty")
    );
    let max_dim = engine.max_image_dimension().unwrap_or(4096).max(512);
    let (decode_cow, orig_w_hint, orig_h_hint) =
        match mochi_core::ai::tools::host::probe_raster_header(bytes) {
            Some((_, w, h)) if w > max_dim || h > max_dim => {
                let (scaled_png, orig_w, orig_h) = thumbnail_png_bytes_and_size(bytes, max_dim)?;
                (
                    std::borrow::Cow::Owned(scaled_png),
                    Some(orig_w),
                    Some(orig_h),
                )
            }
            _ => (std::borrow::Cow::Borrowed(bytes), None, None),
        };

    let stream = InMemoryRandomAccessStream::new()?;
    let out = stream.GetOutputStreamAt(0)?;
    let writer = DataWriter::CreateDataWriter(&out)?;
    writer.WriteBytes(&decode_cow)?;
    writer.StoreAsync()?.join()?;
    writer.FlushAsync()?.join()?;
    let _ = writer.DetachStream();
    drop(writer);
    drop(out);
    stream.Seek(0)?;

    let decoder = BitmapDecoder::CreateAsync(&stream)?.join()?;
    let bmp_w = decoder.OrientedPixelWidth()?.max(1);
    let bmp_h = decoder.OrientedPixelHeight()?.max(1);
    if bmp_w > max_dim || bmp_h > max_dim {
        drop(decoder);
        drop(stream);
        let (scaled_png, orig_w, orig_h) = thumbnail_png_bytes_and_size(bytes, max_dim)?;
        let mut payload = recognize_image_bytes_with_engine(&scaled_png, engine)?;
        payload.width = orig_w;
        payload.height = orig_h;
        return Ok(payload);
    }

    let raw_bitmap = decoder.GetSoftwareBitmapAsync()?.join()?;
    let bitmap = if raw_bitmap.BitmapPixelFormat()? == BitmapPixelFormat::Bgra8 {
        raw_bitmap
    } else {
        SoftwareBitmap::Convert(&raw_bitmap, BitmapPixelFormat::Bgra8)?
    };

    let ocr_result = engine.recognize(&bitmap)?;
    let winrt_lines = ocr_result.Lines()?;
    let line_count = winrt_lines.Size()?;

    let inv_w = 1.0_f32 / (bmp_w as f32);
    let inv_h = 1.0_f32 / (bmp_h as f32);

    let mut lines = Vec::with_capacity(line_count as usize);
    let mut full_text = String::new();

    for i in 0..line_count {
        let line = winrt_lines.GetAt(i)?;
        let winrt_words = line.Words()?;
        let word_count = winrt_words.Size()?;

        let mut words = Vec::with_capacity(word_count as usize);
        let mut line_text = String::new();
        let mut union_rect: Option<(f32, f32, f32, f32)> = None;
        let mut prev_token: Option<(String, windows::Foundation::Rect)> = None;

        for j in 0..word_count {
            let w = winrt_words.GetAt(j)?;
            let token = w.Text()?.to_string();
            let trimmed = token.trim();
            if trimmed.is_empty() {
                continue;
            }
            let r = w.BoundingRect()?;
            if let Some((ref prev_str, prev_r)) = prev_token {
                if should_insert_space_between_words(prev_str, prev_r, trimmed, r) {
                    line_text.push(' ');
                }
            }
            line_text.push_str(trimmed);

            let nx0 = (r.X * inv_w).clamp(0.0, 1.0);
            let ny0 = (r.Y * inv_h).clamp(0.0, 1.0);
            let nx1 = ((r.X + r.Width) * inv_w).clamp(nx0, 1.0);
            let ny1 = ((r.Y + r.Height) * inv_h).clamp(ny0, 1.0);
            union_rect = Some(match union_rect {
                None => (nx0, ny0, nx1, ny1),
                Some((x0, y0, x1, y1)) => (x0.min(nx0), y0.min(ny0), x1.max(nx1), y1.max(ny1)),
            });

            words.push(OcrWordBox {
                text: trimmed.to_owned(),
                rect: OcrNormBox {
                    x: nx0,
                    y: ny0,
                    w: (nx1 - nx0).max(0.004),
                    h: (ny1 - ny0).max(0.004),
                }
                .clamped(),
            });
            prev_token = Some((trimmed.to_owned(), r));
        }

        if line_text.is_empty() {
            let fallback = line.Text()?.to_string();
            let fallback = fallback.trim();
            if fallback.is_empty() {
                continue;
            }
            line_text.push_str(fallback);
        }

        let line_rect = match union_rect {
            Some((x0, y0, x1, y1)) => OcrNormBox {
                x: x0,
                y: y0,
                w: (x1 - x0).max(0.008),
                h: (y1 - y0).max(0.008),
            }
            .clamped(),
            None => OcrNormBox {
                x: 0.05,
                y: ((i as f32) / (line_count.max(1) as f32)).clamp(0.0, 0.95),
                w: 0.9,
                h: (1.0 / (line_count.max(1) as f32)).clamp(0.02, 0.25),
            }
            .clamped(),
        };

        if !full_text.is_empty() {
            full_text.push('\n');
        }
        full_text.push_str(&line_text);
        lines.push(OcrLineRecord {
            text: line_text,
            words,
            rect: line_rect,
        });
    }

    Ok(OcrDocumentPayload {
        width: orig_w_hint.unwrap_or(bmp_w),
        height: orig_h_hint.unwrap_or(bmp_h),
        text: full_text,
        lines,
    })
}

fn should_insert_space_between_words(
    prev: &str,
    prev_rect: windows::Foundation::Rect,
    curr: &str,
    curr_rect: windows::Foundation::Rect,
) -> bool {
    let Some(prev_last) = prev.chars().last() else {
        return false;
    };
    let Some(curr_first) = curr.chars().next() else {
        return false;
    };
    // CJK 字词与全角标点之间不插入空格（避免 Windows.Media.Ocr 将连续中文词拆散）
    if is_cjk_or_fullwidth(prev_last) && is_cjk_or_fullwidth(curr_first) {
        return false;
    }
    if matches!(
        prev_last,
        '(' | '[' | '{' | '/' | '\\' | '-' | '“' | '‘' | '《' | '（' | '【'
    ) || matches!(
        curr_first,
        ')' | ']'
            | '}'
            | ','
            | '.'
            | ':'
            | ';'
            | '!'
            | '?'
            | '/'
            | '\\'
            | '-'
            | '”'
            | '’'
            | '》'
            | '）'
            | '】'
            | '，'
            | '。'
            | '：'
            | '；'
            | '！'
            | '？'
    ) {
        return false;
    }
    if is_cjk_or_fullwidth(prev_last) || is_cjk_or_fullwidth(curr_first) {
        let gap = curr_rect.X - (prev_rect.X + prev_rect.Width);
        let ref_h = prev_rect.Height.max(curr_rect.Height).max(1.0);
        return gap > ref_h * 0.28;
    }
    true
}

fn is_cjk_or_fullwidth(ch: char) -> bool {
    matches!(
        ch as u32,
        0x2E80..=0x9FFF
            | 0xAC00..=0xD7AF
            | 0xF900..=0xFAFF
            | 0xFE30..=0xFE4F
            | 0xFF00..=0xFFEF
            | 0x20000..=0x2FA1F
    )
}

fn file_size_and_mtime(path: &Path) -> Option<(u64, i64)> {
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_IMAGE_FILE_BYTES {
        return None;
    }
    let mtime_ms = meta
        .modified()
        .ok()
        .and_then(mochi_core::jstime::system_time_millis)
        .unwrap_or(0);
    Some((meta.len(), mtime_ms))
}

fn index_single_image_with_engine(
    workspace_root: &Path,
    image_path: &Path,
    engine: &OcrEngine,
) -> Result<bool> {
    let Some(rel_key) = image_ocr::workspace_rel_key(workspace_root, image_path) else {
        return Ok(false);
    };
    let Some((size_bytes, mtime_ms)) = file_size_and_mtime(image_path) else {
        return Ok(false);
    };
    let store = ImageOcrStore::open(workspace_root)?;
    if !store.needs_indexing(&rel_key, size_bytes, mtime_ms) {
        return Ok(false);
    }
    let bytes = fs::read(image_path)?;
    let payload = recognize_image_bytes_with_engine(&bytes, engine)?;
    store.upsert(&rel_key, size_bytes, mtime_ms, &payload)?;
    Ok(true)
}

fn index_pdf_page_bytes_with_engine(
    workspace_root: &Path,
    pdf_path: &Path,
    page_zero_based: u32,
    png_bytes: &[u8],
    engine: &OcrEngine,
) -> Result<bool> {
    let Some(rel_key) = image_ocr::pdf_page_rel_key(workspace_root, pdf_path, page_zero_based)
    else {
        return Ok(false);
    };
    let meta = fs::metadata(pdf_path).ok();
    let size_bytes = meta
        .as_ref()
        .map(|m| m.len())
        .unwrap_or(png_bytes.len() as u64);
    let mtime_ms = meta
        .and_then(|m| m.modified().ok())
        .and_then(mochi_core::jstime::system_time_millis)
        .unwrap_or(0);
    let store = ImageOcrStore::open(workspace_root)?;
    if !store.needs_indexing(&rel_key, size_bytes, mtime_ms) {
        return Ok(false);
    }
    let payload = recognize_image_bytes_with_engine(png_bytes, engine)?;
    store.upsert(&rel_key, size_bytes, mtime_ms, &payload)?;
    Ok(true)
}

fn sweep_pdf_document_with_engine(
    workspace_root: &Path,
    pdf_path: &Path,
    max_pages: u32,
    engine: &OcrEngine,
) -> Result<usize> {
    let meta = match fs::metadata(pdf_path) {
        Ok(m) if m.is_file() => m,
        _ => return Ok(0),
    };
    let size_bytes = meta.len();
    let mtime_ms = meta
        .modified()
        .ok()
        .and_then(mochi_core::jstime::system_time_millis)
        .unwrap_or(0);

    let store = ImageOcrStore::open(workspace_root)?;
    let mut missing_pages = Vec::new();
    for p in 0..max_pages {
        if let Some(rel_key) = image_ocr::pdf_page_rel_key(workspace_root, pdf_path, p) {
            if store.needs_indexing(&rel_key, size_bytes, mtime_ms) {
                missing_pages.push((p, rel_key));
            }
        }
    }
    if missing_pages.is_empty() {
        return Ok(0);
    }

    let normalized = pdf_path.to_string_lossy().replace('/', "\\");
    let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(normalized.as_str()))?.join()?;
    let doc = PdfDocument::LoadFromFileAsync(&file)?.join()?;
    let page_count = doc.PageCount().unwrap_or(0);
    let mut indexed = 0usize;

    for (page_idx, rel_key) in missing_pages {
        if page_idx >= page_count {
            break;
        }
        let page = doc.GetPage(page_idx)?;
        let size = page.Size()?;
        let dst_w = PDF_OCR_TARGET_WIDTH;
        let dst_h = ((size.Height / size.Width.max(1.0)) * (dst_w as f32))
            .round()
            .max(1.0) as u32;
        let options = PdfPageRenderOptions::new()?;
        options.SetDestinationWidth(dst_w)?;
        options.SetDestinationHeight(dst_h)?;
        let stream = InMemoryRandomAccessStream::new()?;
        page.RenderWithOptionsToStreamAsync(&stream, &options)?
            .join()?;
        let len = stream.Size()? as u32;
        let reader = DataReader::CreateDataReader(&stream.GetInputStreamAt(0)?)?;
        reader.LoadAsync(len)?.join()?;
        let mut png_bytes = vec![0u8; len as usize];
        reader.ReadBytes(&mut png_bytes)?;
        drop(reader);
        drop(stream);

        let payload = recognize_image_bytes_with_engine(&png_bytes, engine)?;
        store.upsert(&rel_key, size_bytes, mtime_ms, &payload)?;
        indexed += 1;
        std::thread::yield_now();
    }
    Ok(indexed)
}

fn sweep_workspace_images_with_engine(workspace_root: &Path, engine: &OcrEngine) -> Result<usize> {
    let mut candidates = Vec::new();
    collect_workspace_images(workspace_root, &mut candidates);
    if candidates.is_empty() {
        return Ok(0);
    }
    let store = ImageOcrStore::open(workspace_root)?;
    let mut indexed = 0usize;
    for path in candidates {
        let Some(rel_key) = image_ocr::workspace_rel_key(workspace_root, &path) else {
            continue;
        };
        let Some((size_bytes, mtime_ms)) = file_size_and_mtime(&path) else {
            continue;
        };
        if !store.needs_indexing(&rel_key, size_bytes, mtime_ms) {
            continue;
        }
        if let Ok(bytes) = fs::read(&path) {
            if let Ok(payload) = recognize_image_bytes_with_engine(&bytes, engine) {
                if store
                    .upsert(&rel_key, size_bytes, mtime_ms, &payload)
                    .is_ok()
                {
                    indexed += 1;
                }
            }
        }
        std::thread::yield_now();
    }
    Ok(indexed)
}

fn collect_workspace_images(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if name_str.starts_with('.')
            || matches!(name_str.as_ref(), "node_modules" | "target" | "__pycache__")
        {
            continue;
        }
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_dir() {
            collect_workspace_images(&path, out);
        } else if ft.is_file() && image_ocr::is_indexable_raster_image(&path) {
            out.push(path);
        }
    }
}

/// 使用 WIC 将任意光栅图（PNG / JPEG / WebP / GIF / BMP）按需等比缩放到 `<= max_edge`
/// 并编码为紧凑 PNG 字节，同时返回原图像素宽高 `(png_bytes, orig_width, orig_height)`。
pub fn thumbnail_png_bytes_and_size(bytes: &[u8], max_edge: u32) -> Result<(Vec<u8>, u32, u32)> {
    let max_edge = max_edge.clamp(128, 4096);
    if let Some(("image/png", w, h)) = mochi_core::ai::tools::host::probe_raster_header(bytes) {
        if w <= max_edge && h <= max_edge && bytes.len() <= 512 * 1024 {
            return Ok((bytes.to_vec(), w, h));
        }
    }

    let _com = mochi_platform::com::ComGuard::current_or_sta()?;
    // SAFETY: COM 套间在当前线程已就绪；`SHCreateMemStream` 会立即复制 `bytes`，输出 `HGLOBAL` 流由 `output` 持有并在 `LockedHGlobal` 解锁后随流释放。
    unsafe {
        let wic: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let input = SHCreateMemStream(Some(bytes)).ok_or_else(|| {
            anyhow::anyhow!(
                "{}",
                mochi_i18n::pick(
                    "创建图片输入内存流失败",
                    "Failed to create in-memory image input stream"
                )
            )
        })?;
        let decoder =
            wic.CreateDecoderFromStream(&input, std::ptr::null(), WICDecodeMetadataCacheOnDemand)?;
        let source = decoder.GetFrame(0)?;
        let (mut orig_w, mut orig_h) = (0u32, 0u32);
        source.GetSize(&mut orig_w, &mut orig_h)?;
        ensure!(
            orig_w > 0 && orig_h > 0 && u64::from(orig_w) * u64::from(orig_h) <= 67_108_864,
            "{}",
            mochi_i18n::pick(
                "图片像素尺寸超出安全上限",
                "Image pixel dimensions exceed safety limit"
            )
        );

        let bgra_converter = wic.CreateFormatConverter()?;
        bgra_converter.Initialize(
            &source,
            &GUID_WICPixelFormat32bppBGRA,
            WICBitmapDitherTypeNone,
            None,
            0.0,
            WICBitmapPaletteTypeCustom,
        )?;
        // 先物化为内存 IWICBitmap，确保 Fant 高质量下采样器可随机/多遍扫描而不触发流式解码器报错
        let cached_bitmap = wic.CreateBitmapFromSource(&bgra_converter, WICBitmapCacheOnLoad)?;

        let (dst_w, dst_h) = if orig_w > max_edge || orig_h > max_edge {
            let scale = (max_edge as f64) / (orig_w.max(orig_h) as f64);
            (
                ((orig_w as f64 * scale).round() as u32).max(1),
                ((orig_h as f64 * scale).round() as u32).max(1),
            )
        } else {
            (orig_w, orig_h)
        };

        let output = CreateStreamOnHGlobal(HGLOBAL::default(), true)?;
        let encoder = wic.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
        encoder.Initialize(&output, WICBitmapEncoderNoCache)?;
        let mut frame = None;
        encoder.CreateNewFrame(&mut frame, std::ptr::null_mut())?;
        let frame = frame.ok_or_else(|| {
            anyhow::anyhow!(
                "{}",
                mochi_i18n::pick("创建 PNG 编码帧失败", "Failed to create PNG encoder frame")
            )
        })?;
        frame.Initialize(None)?;
        frame.SetSize(dst_w, dst_h)?;
        let mut format = GUID_WICPixelFormat32bppBGRA;
        frame.SetPixelFormat(&mut format)?;

        if dst_w != orig_w || dst_h != orig_h {
            let scaler = wic.CreateBitmapScaler()?;
            scaler.Initialize(&cached_bitmap, dst_w, dst_h, WICBitmapInterpolationModeFant)?;
            if format != GUID_WICPixelFormat32bppBGRA {
                let out_conv = wic.CreateFormatConverter()?;
                out_conv.Initialize(
                    &scaler,
                    &format,
                    WICBitmapDitherTypeNone,
                    None,
                    0.0,
                    WICBitmapPaletteTypeCustom,
                )?;
                frame.WriteSource(&out_conv, std::ptr::null())?;
            } else {
                frame.WriteSource(&scaler, std::ptr::null())?;
            }
        } else if format != GUID_WICPixelFormat32bppBGRA {
            let out_conv = wic.CreateFormatConverter()?;
            out_conv.Initialize(
                &cached_bitmap,
                &format,
                WICBitmapDitherTypeNone,
                None,
                0.0,
                WICBitmapPaletteTypeCustom,
            )?;
            frame.WriteSource(&out_conv, std::ptr::null())?;
        } else {
            frame.WriteSource(&cached_bitmap, std::ptr::null())?;
        }
        frame.Commit()?;
        encoder.Commit()?;

        let mut stat = STATSTG::default();
        output.Stat(&mut stat, STATFLAG_NONAME)?;
        ensure!(
            stat.cbSize > 0 && stat.cbSize <= MAX_WIC_PNG_BYTES as u64,
            "{}",
            mochi_i18n::pick(
                "编码后的缩略图超出大小上限",
                "Encoded thumbnail exceeds size limit"
            )
        );
        let handle = GetHGlobalFromStream(&output)?;
        let locked = LockedHGlobal::new(handle)?;
        ensure!(
            (stat.cbSize as usize) <= locked.len,
            "{}",
            mochi_i18n::pick("PNG 内存流长度非法", "Invalid PNG memory stream length")
        );
        Ok((
            locked.bytes()[..stat.cbSize as usize].to_vec(),
            orig_w,
            orig_h,
        ))
    }
}

/// 生成 `data:image/png;base64,...` 视觉缩略图 Data URL。
pub fn thumbnail_data_url_for_file(image_path: &Path, max_edge: u32) -> Result<(String, u32, u32)> {
    let meta = fs::metadata(image_path).with_context(|| {
        if mochi_i18n::is_english() {
            format!("Failed to read image: {}", image_path.display())
        } else {
            format!("读取图片失败: {}", image_path.display())
        }
    })?;
    ensure!(
        meta.is_file(),
        "{}",
        mochi_i18n::pick("目标路径不是文件", "Target path is not a file")
    );
    ensure!(
        meta.len() <= MAX_IMAGE_FILE_BYTES,
        "{}",
        mochi_i18n::pick("图片超过 16 MiB 限制", "Image exceeds 16 MiB limit")
    );
    let bytes = fs::read(image_path)?;
    let (png, orig_w, orig_h) = thumbnail_png_bytes_and_size(&bytes, max_edge)?;
    Ok((
        format!("data:image/png;base64,{}", encode_base64(&png)),
        orig_w,
        orig_h,
    ))
}

/// 供 `AppHost::inspect_workspace_image` 与笔记插图自动视觉感知复用：
/// 生成 WIC 缩略图 Data URL，并优先读取 `.mochi/image_ocr.db`（若尚未索引则即时调用 `Windows.Media.Ocr` 补建索引）。
pub fn inspect_image_with_wic_and_ocr(
    workspace_root: &Path,
    image_path: &Path,
    max_edge: u32,
) -> std::result::Result<InspectedImage, String> {
    let meta = fs::metadata(image_path).map_err(|e| {
        if mochi_i18n::is_english() {
            format!("Failed to read image: {e}")
        } else {
            format!("读取图片失败: {e}")
        }
    })?;
    if !meta.is_file() {
        return Err(mochi_i18n::pick("目标不是图片文件", "Target is not an image file").into());
    }
    if meta.len() > MAX_IMAGE_FILE_BYTES {
        return Err(mochi_i18n::pick("图片超过 16 MiB 限制", "Image exceeds 16 MiB limit").into());
    }
    let bytes = fs::read(image_path).map_err(|e| {
        if mochi_i18n::is_english() {
            format!("Failed to read image bytes: {e}")
        } else {
            format!("读取图片字节失败: {e}")
        }
    })?;
    let (png, width, height) = thumbnail_png_bytes_and_size(&bytes, max_edge).map_err(|e| {
        if mochi_i18n::is_english() {
            format!("Failed to decode or resize image: {e}")
        } else {
            format!("解码或缩放图片失败: {e}")
        }
    })?;
    let data_url = format!("data:image/png;base64,{}", encode_base64(&png));

    let ocr_text =
        resolve_or_run_ocr(workspace_root, image_path, &bytes).filter(|t| !t.trim().is_empty());

    Ok(InspectedImage {
        width,
        height,
        data_url,
        ocr_text,
    })
}

/// 读取缓存的 OCR 文本；若该图片尚未索引则同步执行一次 `Windows.Media.Ocr` 并写入侧车库。
pub fn resolve_or_run_ocr(
    workspace_root: &Path,
    image_path: &Path,
    bytes: &[u8],
) -> Option<String> {
    let rel_key = image_ocr::workspace_rel_key(workspace_root, image_path);
    if let Some(ref rk) = rel_key {
        if let Some((size_bytes, mtime_ms)) = file_size_and_mtime(image_path) {
            if let Some(store) = ImageOcrStore::open_if_exists(workspace_root) {
                if !store.needs_indexing(rk, size_bytes, mtime_ms) {
                    return store.get(rk).map(|e| e.payload.text);
                }
            }
            if let Ok(payload) = recognize_image_bytes(bytes) {
                let text = payload.text.clone();
                if let Ok(store) = ImageOcrStore::open(workspace_root) {
                    let _ = store.upsert(rk, size_bytes, mtime_ms, &payload);
                }
                return Some(text);
            }
        }
    }
    recognize_image_bytes(bytes).ok().map(|p| p.text)
}

struct LockedHGlobal {
    handle: HGLOBAL,
    pointer: *const u8,
    len: usize,
}

impl LockedHGlobal {
    /// # Safety
    /// `handle` 必须是有效的可移动/全局内存块句柄，且在返回的 `LockedHGlobal` 存活期间保持未释放。
    unsafe fn new(handle: HGLOBAL) -> Result<Self> {
        // SAFETY: 调用方保证 `handle` 为 `GetHGlobalFromStream` 返回的有效 `HGLOBAL`。
        let len = unsafe { GlobalSize(handle) };
        ensure!(
            len > 0 && len <= MAX_WIC_PNG_BYTES,
            "{}",
            mochi_i18n::pick(
                "空的或超限的图片内存块",
                "Empty or oversized image memory block"
            )
        );
        // SAFETY: `handle` 有效且非空大小已校验，返回值在下方做非空检查。
        let pointer = unsafe { GlobalLock(handle) }.cast::<u8>();
        ensure!(
            !pointer.is_null(),
            "{}",
            mochi_i18n::pick("锁定图片内存块失败", "Failed to lock image memory block")
        );
        Ok(Self {
            handle,
            pointer,
            len,
        })
    }

    fn bytes(&self) -> &[u8] {
        // SAFETY: `self.pointer` 由 `GlobalLock` 锁定且非空，已初始化长度至少覆盖流写入区间，上限受 `self.len`（`GlobalSize`）约束。
        unsafe { std::slice::from_raw_parts(self.pointer, self.len) }
    }
}

impl Drop for LockedHGlobal {
    fn drop(&mut self) {
        // SAFETY: `self.handle` 在 `LockedHGlobal::new` 中成功 `GlobalLock` 一次，此处配对解锁一次。
        unsafe {
            let _ = GlobalUnlock(self.handle);
        }
    }
}

pub fn encode_base64(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    let mut chunks = data.chunks_exact(3);
    for c in &mut chunks {
        let n = ((c[0] as u32) << 16) | ((c[1] as u32) << 8) | (c[2] as u32);
        out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 6) & 0x3f) as usize] as char);
        out.push(TABLE[(n & 0x3f) as usize] as char);
    }
    let rem = chunks.remainder();
    if rem.len() == 1 {
        let n = (rem[0] as u32) << 16;
        out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        out.push('=');
        out.push('=');
    } else if rem.len() == 2 {
        let n = ((rem[0] as u32) << 16) | ((rem[1] as u32) << 8);
        out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 6) & 0x3f) as usize] as char);
        out.push('=');
    }
    out
}
