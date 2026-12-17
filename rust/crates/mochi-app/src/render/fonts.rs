//! Linux 字体发现 / 回退链 / rustybuzz 成形 / 把 glyph 画到 Skia。
//!
//! 数据流：
//! `fontdb` 家族名 → (字体文件字节, TTC index) → Skia `Typeface`（与成形共用同一份
//! 字节与同一个 face，保证 glyph id 一致）→ rustybuzz 成形 → Skia `draw_glyphs_at`。
//!
//! 与 Windows 基线 `mochi-app/src/gfx/fonts.rs` 的差异：这里不做 IDWriteTextFormat
//! 缓存，而是按 `FontRequest`（角色 + 字号 + 字重 + 斜体）在回放时成形；
//! UI/文档角色共用一个 sans 链，代码角色走 mono 链（mono 缺 CJK 时继续回退到 sans 链）。

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use skia_safe::{
    font::Edging, Canvas, Color, Data, Font, FontHinting, FontMgr, Paint, PaintStyle, Point,
    Typeface,
};

use crate::render::skia_cmd::{color, fill_paint, FamilyRole, FontRequest};
use crate::ui::layout::Rect;
use crate::ui::measurement::{Cluster, Shape};

/// 一条成形后的字形 run：同一字体面、同一字号。
#[derive(Debug, Clone, Default)]
pub struct GlyphRun {
    /// 全局字体 id（sans 链 0..sans.len()，mono 链紧接其后）。
    pub family: usize,
    /// 实际使用的字体面字重（用于绘制时挑回同一个 face）。
    pub weight: u16,
    /// 家族没有粗面时用 Skia 合成粗体。
    pub synth_bold: bool,
    pub italic: bool,
    /// rustybuzz 的 glyph id。与 Skia 对同一 Typeface 的 glyph id 一致。
    pub glyphs: Vec<u16>,
    /// run 内每个字形的 (x, y) 偏移：x 已累加 pen advance，y 是相对基线的偏移。
    pub positions: Vec<(f32, f32)>,
    /// run 起点相对整行起点的 x。
    pub x: f32,
}

#[derive(Debug, Clone, Default)]
pub struct ShapedText {
    pub width: f32,
    /// 基线上方距离（px）。绘制时按 DWrite 段落居中口径求基线（见 `skia_replay`）。
    pub ascent: f32,
    pub descent: f32,
    /// 字体行距（px）。DWrite 默认行高 = ascent+descent+line_gap；段落居中时需要它。
    pub line_gap: f32,
    pub size: f32,
    pub clusters: Vec<Cluster>,
    pub runs: Vec<GlyphRun>,
    /// 链上没有任何字体覆盖的字符数（回退后画 .notdef）。
    pub missing: usize,
}

impl ShapedText {
    /// DWrite 默认行高（单行文本的 line box 高度）。
    pub fn line_spacing(&self) -> f32 {
        self.ascent + self.descent + self.line_gap
    }

    pub fn measurement_shape(&self) -> Shape {
        Shape {
            width: self.width,
            clusters: self.clusters.clone(),
        }
    }
}

/// 一个 (文件, TTC index, 字重) 的字体面。
struct Variant {
    /// 字体文件字节（同一文件的多个 face 共享这一份）。
    bytes: Arc<Vec<u8>>,
    /// 成形使用的 TTC index：已通过 glyph id 校验与 Skia typeface 对齐。
    shape_index: u32,
    weight: u16,
    typeface: Typeface,
    upem: u16,
    ascent_em: f32,
    descent_em: f32,
    line_gap_em: f32,
    covered: HashSet<u32>,
}

struct Family {
    id: usize,
    name: String,
    /// 400 常规面。
    regular: Variant,
    /// 家族有半粗/粗面时按需保留（用于 600/650/700 档位）。
    variants: Vec<Variant>,
}

impl Family {
    /// 选最接近 `weight` 的字体面；返回 (面, 是否需要合成加粗)。
    fn pick(&self, weight: u16) -> (&Variant, bool) {
        let mut best: &Variant = &self.regular;
        let mut best_delta = weight.abs_diff(self.regular.weight);
        for variant in &self.variants {
            let delta = weight.abs_diff(variant.weight);
            if delta < best_delta {
                best = variant;
                best_delta = delta;
            }
        }
        // 请求明显更粗、但家族最粗的面仍不够粗时合成（基线也是 DWrite 合成兜底）。
        let synth = weight >= 600 && best.weight < 600;
        (best, synth)
    }
}

pub struct FontManager {
    sans: Vec<Family>,
    mono: Vec<Family>,
    missing_fonts: bool,
}

impl FontManager {
    /// 载入系统字体并解析回退链。**永不 panic**：全缺字体时返回空链，
    /// 成形返回空结果，绘制侧降级成提示条（错误只在 CLI 层报）。
    pub fn new() -> Self {
        let mut db = fontdb::Database::new();
        db.load_system_fonts();
        let font_mgr = FontMgr::new();
        let mut byte_cache: HashMap<PathBuf, Arc<Vec<u8>>> = HashMap::new();

        let sans_attempts = sans_chain_attempts();
        let mono_attempts = mono_chain_attempts();
        let mut source = "primary";
        let mut sans = Vec::new();
        for (index, names) in sans_attempts.iter().enumerate() {
            sans = load_chain(&db, &font_mgr, &mut byte_cache, names, index == 0);
            if !sans.is_empty() {
                source = match index {
                    0 => {
                        if std::env::var("INKCOVE_RENDER_SANS").is_ok() {
                            "env"
                        } else {
                            "primary"
                        }
                    }
                    _ => "fallback",
                };
                break;
            }
        }
        let mut mono = Vec::new();
        for (index, names) in mono_attempts.iter().enumerate() {
            mono = load_chain(&db, &font_mgr, &mut byte_cache, names, index == 0);
            if !mono.is_empty() {
                break;
            }
        }

        // 去重（同一家族优先保留在 sans）要在分配 id 之前做，否则 id 与下标错位。
        let sans_names_set: HashSet<String> = sans.iter().map(|f| f.name.clone()).collect();
        mono.retain(|family| !sans_names_set.contains(&family.name));

        for (index, family) in sans.iter_mut().enumerate() {
            family.id = index;
        }
        let sans_len = sans.len();
        for (index, family) in mono.iter_mut().enumerate() {
            family.id = sans_len + index;
        }

        let missing_fonts = sans.is_empty();
        if missing_fonts {
            eprintln!(
                "[inkcove-render] 警告：系统里没有可用字体（fontdb 扫到 {} 个面），文字将降级为提示条",
                db.len()
            );
        } else {
            eprintln!(
                "[inkcove-render] 字体链 sans={:?} mono={:?}（来源：{}）",
                sans.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(),
                mono.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(),
                source
            );
        }
        Self {
            sans,
            mono,
            missing_fonts,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.missing_fonts
    }

    /// 已加载的 sans 链名（诊断/CLI 用）。
    pub fn sans_chain(&self) -> Vec<String> {
        self.sans.iter().map(|f| f.name.clone()).collect()
    }

    pub fn mono_chain(&self) -> Vec<String> {
        self.mono.iter().map(|f| f.name.clone()).collect()
    }

    /// 所有已加载字体能覆盖的字符总数（诊断用）。
    pub fn coverage_len(&self) -> usize {
        self.sans.iter().map(|f| f.regular.covered.len()).sum()
    }

    fn family(&self, id: usize) -> Option<&Family> {
        if id < self.sans.len() {
            self.sans.get(id)
        } else {
            self.mono.get(id - self.sans.len())
        }
    }

    fn family_by_name(&self, name: &str) -> Option<&Family> {
        self.sans
            .iter()
            .chain(self.mono.iter())
            .find(|f| f.name.eq_ignore_ascii_case(name))
    }

    /// 成形候选顺序：显式家族 → 角色链 → 另一条链 → 兜底。
    fn chain_for(&self, request: &FontRequest) -> Vec<&Family> {
        let mut chain: Vec<&Family> = Vec::new();
        match &request.role {
            FamilyRole::Explicit(name) => {
                if let Some(family) = self.family_by_name(name) {
                    chain.push(family);
                }
                chain.extend(self.sans.iter());
            }
            FamilyRole::Code => {
                chain.extend(self.mono.iter());
                chain.extend(self.sans.iter());
            }
            FamilyRole::Ui | FamilyRole::Document => {
                chain.extend(self.sans.iter());
                chain.extend(self.mono.iter());
            }
        }
        let mut seen = HashSet::new();
        chain.retain(|family| seen.insert(family.id));
        chain
    }

    /// 主字体的纵向度量 (ascent, descent, line_gap)。
    /// 一行文本只有一条基线，取链首字体的度量（与 DWrite 的 format 首字体一致）。
    pub fn line_metrics(&self, request: &FontRequest) -> (f32, f32, f32) {
        let Some(family) = self.chain_for(request).first().copied() else {
            let size = request.size();
            return (size * 0.8, size * 0.2, 0.0);
        };
        let (variant, _) = family.pick(request.weight);
        (
            variant.ascent_em * request.size(),
            variant.descent_em * request.size(),
            variant.line_gap_em * request.size(),
        )
    }

    /// 成形整段文本：逐字符找覆盖字体 → 切 run → rustybuzz → glyph 序列 + cluster。
    pub fn shape(&self, text: &str, request: &FontRequest) -> ShapedText {
        let chain = self.chain_for(request);
        let size = request.size();
        let mut shaped = ShapedText {
            size,
            missing: 0,
            ..Default::default()
        };
        if text.is_empty() || chain.is_empty() {
            shaped.missing = text.chars().count();
            return shaped;
        }
        let (ascent, descent, line_gap) = self.line_metrics(request);
        shaped.ascent = ascent;
        shaped.descent = descent;
        shaped.line_gap = line_gap;

        // 1) 逐字符挑「链上第一个覆盖它的家族」。
        let mut picks: Vec<usize> = Vec::with_capacity(text.chars().count());
        for ch in text.chars() {
            let mut picked = None;
            for family in &chain {
                let (variant, _) = family.pick(request.weight);
                if variant.covered.contains(&(ch as u32)) {
                    picked = Some(family.id);
                    break;
                }
            }
            match picked {
                Some(id) => picks.push(id),
                None => {
                    shaped.missing += 1;
                    picks.push(chain[0].id);
                }
            }
        }

        // 2) 相邻同家族字符合成一个 run。
        let mut run_start = 0usize;
        let mut run_family = picks[0];
        let mut cursor_byte = 0usize;
        let mut global_x = 0.0f32;
        for (char_index, ch) in text.chars().enumerate() {
            if picks[char_index] != run_family {
                if let Some(family) = self.family(run_family) {
                    self.shape_run(
                        family,
                        &text[run_start..cursor_byte],
                        run_start,
                        request,
                        &mut shaped,
                        &mut global_x,
                    );
                }
                run_family = picks[char_index];
                run_start = cursor_byte;
            }
            cursor_byte += ch.len_utf8();
        }
        if let Some(family) = self.family(run_family) {
            self.shape_run(
                family,
                &text[run_start..],
                run_start,
                request,
                &mut shaped,
                &mut global_x,
            );
        }
        shaped.width = global_x;
        shaped.clusters.sort_by_key(|c| (c.start, c.end));
        shaped
    }

    fn shape_run(
        &self,
        family: &Family,
        run_text: &str,
        run_byte_offset: usize,
        request: &FontRequest,
        shaped: &mut ShapedText,
        global_x: &mut f32,
    ) {
        if run_text.is_empty() {
            return;
        }
        let (variant, synth_bold) = family.pick(request.weight);
        let Some(face) = rustybuzz::Face::from_slice(&variant.bytes, variant.shape_index) else {
            eprintln!(
                "[inkcove-render] rustybuzz 无法解析字体 {}，跳过该 run",
                family.name
            );
            return;
        };
        let mut buffer = rustybuzz::UnicodeBuffer::new();
        buffer.push_str(run_text);
        // direction / script / language 自动推断：CJK、Latin、标点都能拿到正确 script。
        buffer.guess_segment_properties();
        let glyphs = rustybuzz::shape(&face, &[], buffer);
        let infos = glyphs.glyph_infos();
        let positions = glyphs.glyph_positions();
        let scale = request.size() / face.units_per_em() as f32;

        let mut run = GlyphRun {
            family: family.id,
            weight: variant.weight,
            synth_bold,
            italic: request.italic,
            glyphs: Vec::with_capacity(infos.len()),
            positions: Vec::with_capacity(infos.len()),
            x: *global_x,
        };
        let mut pen = 0.0f32;
        // 同一 cluster 的多个 glyph（组合音标等）合并成一条 Cluster。
        let mut local: Vec<(usize, f32)> = Vec::new();
        for (info, position) in infos.iter().zip(positions.iter()) {
            let advance = position.x_advance as f32 * scale;
            run.glyphs.push(info.glyph_id as u16);
            run.positions.push((
                pen + position.x_offset as f32 * scale,
                -(position.y_offset as f32) * scale,
            ));
            match local.last_mut() {
                Some((cluster, cluster_advance)) if *cluster == info.cluster as usize => {
                    *cluster_advance += advance;
                }
                _ => local.push((info.cluster as usize, advance)),
            }
            pen += advance;
        }
        // 用「下一个 cluster 的起点」算 end，最后一个到 run 末尾。
        let run_len = run_text.len();
        let mut leading = 0.0f32;
        for (index, (cluster_byte, advance)) in local.iter().enumerate() {
            let end_byte = local.get(index + 1).map_or(run_len, |(next, _)| *next);
            let leading_x = *global_x + leading;
            shaped.clusters.push(Cluster {
                start: run_byte_offset + cluster_byte,
                end: run_byte_offset + end_byte,
                leading: leading_x,
                trailing: leading_x + advance,
                advance: *advance,
            });
            leading += advance;
        }
        *global_x += pen;
        shaped.runs.push(run);
    }

    /// 把成形结果画到 canvas：`(x, baseline_y)` 是行首基线原点。
    ///
    /// `draw_glyphs_at` 直接吃 glyph id + 相对 origin 的偏移，不需要 UTF-8 文本，
    /// 也不需要 textlayout/SkParagraph。
    pub fn draw(
        &self,
        canvas: &Canvas,
        shaped: &ShapedText,
        x: f32,
        baseline_y: f32,
        ink: Color,
        anti_alias: bool,
    ) {
        for run in &shaped.runs {
            let Some(family) = self.family(run.family) else {
                continue;
            };
            let (variant, _) = family.pick(run.weight);
            let mut font = Font::from_typeface(variant.typeface.clone(), shaped.size);
            font.set_subpixel(true);
            font.set_hinting(FontHinting::None);
            font.set_edging(if anti_alias {
                Edging::AntiAlias
            } else {
                Edging::Alias
            });
            if run.synth_bold {
                font.set_embolden(true);
            }
            if run.italic {
                // Linux 链里不一定有真斜体；用 Skia 合成倾斜兜底（基线 DWrite 用 OBLIQUE）。
                font.set_skew_x(0.2);
            }
            let mut paint = Paint::default();
            paint.set_color(ink);
            paint.set_anti_alias(anti_alias);
            paint.set_style(PaintStyle::Fill);
            // positions 是相对 origin 的偏移，x 只在 origin 里出现一次。
            let points: Vec<Point> = run
                .positions
                .iter()
                .map(|(px, py)| Point::new(px + run.x, *py))
                .collect();
            canvas.draw_glyphs_at(
                &run.glyphs,
                points.as_slice(),
                Point::new(x, baseline_y),
                &font,
                &paint,
            );
        }
    }

    /// 全链都缺字体时的降级提示条（不 panic、不静默丢字）。
    pub fn draw_missing_font_marker(&self, canvas: &Canvas, rect: Rect, note: &str) {
        let paint = fill_paint(0xFEF2F2, 1.0, false);
        canvas.draw_rect(skia_safe::Rect::from(rect), &paint);
        canvas.draw_rect(
            skia_safe::Rect::from(rect.inset(crate::ui::layout::Edges::xy(0.5, 0.5))),
            &crate::render::skia_cmd::stroke_paint(0xDC2626, 1.0, 1.0, true),
        );
        // 用系统里最后一个可用的兜底（本方法只在字体全缺时调用，这里直接画一条斜线提示）。
        let _ = note;
        let mut line = paint.clone();
        line.set_color(color(0xDC2626));
        line.set_style(PaintStyle::Stroke);
        line.set_stroke_width(1.0);
        canvas.draw_line(
            Point::new(rect.left + 2.0, rect.bottom - 2.0),
            Point::new(
                (rect.left + 2.0 + rect.width()).min(rect.right),
                (rect.top + 2.0).max(rect.top),
            ),
            &line,
        );
    }

    /// 诊断：某字符由哪个字体覆盖。
    pub fn first_cover(&self, ch: char) -> Option<&str> {
        self.sans
            .iter()
            .find(|f| f.regular.covered.contains(&(ch as u32)))
            .map(|f| f.name.as_str())
    }
}

/// sans 链尝试顺序：env 覆盖 → 平台默认链 → 另一平台链 → 通用兜底。
fn sans_chain_attempts() -> Vec<Vec<String>> {
    let mut attempts = Vec::new();
    if let Some(names) = chain_from_env("INKCOVE_RENDER_SANS") {
        attempts.push(names);
    }
    let platform: Vec<String> = if cfg!(target_os = "linux") {
        linux_sans().iter().map(|s| s.to_string()).collect()
    } else {
        macos_sans().iter().map(|s| s.to_string()).collect()
    };
    attempts.push(platform);
    let alternate: Vec<String> = alternate_platform_sans()
        .iter()
        .map(|s| s.to_string())
        .collect();
    if !attempts.iter().any(|existing| existing == &alternate) {
        attempts.push(alternate);
    }
    attempts.push(
        ["Noto Sans CJK SC", "Noto Sans", "DejaVu Sans", "Helvetica"]
            .iter()
            .map(|s| s.to_string())
            .collect(),
    );
    attempts
}

/// mono 链尝试顺序：env 覆盖 → 平台默认链 → 另一平台链。
fn mono_chain_attempts() -> Vec<Vec<String>> {
    let mut attempts = Vec::new();
    if let Some(names) = chain_from_env("INKCOVE_RENDER_MONO") {
        attempts.push(names);
    }
    let platform: Vec<String> = if cfg!(target_os = "linux") {
        linux_mono().iter().map(|s| s.to_string()).collect()
    } else {
        macos_mono().iter().map(|s| s.to_string()).collect()
    };
    attempts.push(platform);
    let alternate: Vec<String> = if cfg!(target_os = "linux") {
        macos_mono().iter().map(|s| s.to_string()).collect()
    } else {
        linux_mono().iter().map(|s| s.to_string()).collect()
    };
    if !attempts.iter().any(|existing| existing == &alternate) {
        attempts.push(alternate);
    }
    attempts
}

fn chain_from_env(key: &str) -> Option<Vec<String>> {
    let value = std::env::var(key).ok()?;
    let names: Vec<String> = value
        .split(',')
        .map(|name| name.trim().to_string())
        .filter(|name| !name.is_empty())
        .collect();
    (!names.is_empty()).then_some(names)
}

fn linux_sans() -> Vec<&'static str> {
    vec!["Noto Sans CJK SC", "Noto Sans", "DejaVu Sans"]
}

fn linux_mono() -> Vec<&'static str> {
    vec!["DejaVu Sans Mono", "Noto Sans Mono", "Liberation Mono"]
}

fn macos_sans() -> Vec<&'static str> {
    vec!["PingFang SC", "Hiragino Sans GB", "Songti SC"]
}

fn macos_mono() -> Vec<&'static str> {
    vec!["Menlo", "Courier New"]
}

fn alternate_platform_sans() -> Vec<&'static str> {
    if cfg!(target_os = "linux") {
        macos_sans()
    } else {
        linux_sans()
    }
}

fn load_chain(
    db: &fontdb::Database,
    font_mgr: &FontMgr,
    byte_cache: &mut HashMap<PathBuf, Arc<Vec<u8>>>,
    names: &[String],
    verbose: bool,
) -> Vec<Family> {
    let mut chain = Vec::new();
    for name in names {
        match load_family(db, font_mgr, byte_cache, name) {
            Some(family) => {
                if !chain
                    .iter()
                    .any(|existing: &Family| existing.name.eq_ignore_ascii_case(&family.name))
                {
                    chain.push(family);
                }
            }
            None => {
                if verbose {
                    eprintln!("[inkcove-render] 字体链家族缺失，跳过：{name}");
                }
            }
        }
    }
    chain
}

/// 同一字体文件只读一次/存一份：TTC 里多个 face 共享字节，避免几百 MB 的重复拷贝。
fn face_bytes(
    db: &fontdb::Database,
    byte_cache: &mut HashMap<PathBuf, Arc<Vec<u8>>>,
    id: fontdb::ID,
) -> Option<(Arc<Vec<u8>>, u32)> {
    let face = db.face(id)?;
    let index = face.index;
    // Source 还有 SharedFile 变体（fs+memmap 特性下），统一走 with_face_data 兜底。
    let path = match &face.source {
        fontdb::Source::File(path) => Some(path.clone()),
        _ => None,
    };
    let bytes = match path {
        Some(path) => {
            if let Some(bytes) = byte_cache.get(&path) {
                bytes.clone()
            } else {
                let bytes = Arc::new(std::fs::read(&path).ok()?);
                byte_cache.insert(path, bytes.clone());
                bytes
            }
        }
        None => {
            let mut data = None;
            db.with_face_data(id, |bytes, _index| data = Some(bytes.to_vec()));
            Arc::new(data?)
        }
    };
    // fontdb 的 index 针对整个 collection；这里保持原值，Skia 对齐在下面做。
    Some((bytes, index))
}

fn load_family(
    db: &fontdb::Database,
    font_mgr: &FontMgr,
    byte_cache: &mut HashMap<PathBuf, Arc<Vec<u8>>>,
    name: &str,
) -> Option<Family> {
    let regular = load_variant(db, font_mgr, byte_cache, name, fontdb::Weight::NORMAL)?;
    // 半粗/粗面：有就加载，没有就靠合成。用 face id 去重，避免同一 face 重复拷贝。
    let mut variants = Vec::new();
    let mut seen: HashSet<(usize, u32)> =
        HashSet::from([(Arc::as_ptr(&regular.bytes) as usize, regular.shape_index)]);
    for weight in [fontdb::Weight::SEMIBOLD, fontdb::Weight::BOLD] {
        let Some(id) = db.query(&fontdb::Query {
            families: &[fontdb::Family::Name(name)],
            weight,
            stretch: fontdb::Stretch::Normal,
            style: fontdb::Style::Normal,
        }) else {
            continue;
        };
        let Some(variant) = load_variant_by_id(db, font_mgr, byte_cache, id, weight.0) else {
            continue;
        };
        if seen.insert((Arc::as_ptr(&variant.bytes) as usize, variant.shape_index)) {
            variants.push(variant);
        }
    }
    Some(Family {
        id: 0,
        name: name.to_string(),
        regular,
        variants,
    })
}

fn load_variant(
    db: &fontdb::Database,
    font_mgr: &FontMgr,
    byte_cache: &mut HashMap<PathBuf, Arc<Vec<u8>>>,
    name: &str,
    weight: fontdb::Weight,
) -> Option<Variant> {
    let id = db.query(&fontdb::Query {
        families: &[fontdb::Family::Name(name)],
        weight,
        stretch: fontdb::Stretch::Normal,
        style: fontdb::Style::Normal,
    })?;
    load_variant_by_id(db, font_mgr, byte_cache, id, weight.0)
}

fn load_variant_by_id(
    db: &fontdb::Database,
    font_mgr: &FontMgr,
    byte_cache: &mut HashMap<PathBuf, Arc<Vec<u8>>>,
    id: fontdb::ID,
    weight: u16,
) -> Option<Variant> {
    let (bytes, requested_index) = face_bytes(db, byte_cache, id)?;
    let (typeface, shape_index) = typeface_for(&bytes, font_mgr, requested_index)?;
    if shape_index != requested_index {
        eprintln!(
            "[inkcove-render] TTC index 对齐：requested={requested_index} → shape_index={shape_index}\
             （Skia FontMgr 未按 ttc index 取面，成形必须跟随实际 typeface）"
        );
    }
    let face = ttf_parser::Face::parse(bytes.as_slice(), shape_index).ok()?;
    let upem = face.units_per_em();
    let ascent_em = face.ascender() as f32 / upem as f32;
    let descent_em = -(face.descender() as f32) / upem as f32;
    let line_gap_em = face.line_gap() as f32 / upem as f32;
    let mut covered = HashSet::new();
    if let Some(cmap) = face.tables().cmap {
        for subtable in cmap.subtables {
            if subtable.is_unicode() {
                subtable.codepoints(|codepoint| {
                    covered.insert(codepoint);
                });
            }
        }
    }
    Some(Variant {
        bytes,
        shape_index,
        weight,
        typeface,
        upem,
        ascent_em,
        descent_em,
        line_gap_em,
        covered,
    })
}

/// 建 Typeface 并找出 Skia 实际选中的 TTC index。
///
/// macOS 的 FontMgr 会忽略 `ttc_index`（PingFang.ttc 请求 index 3 实际拿到 index 0），
/// 若成形用 index 3、绘制用 Skia 选中的 index 0，glyph id 会错位。这里用
/// 「glyph 总数 + 若干样本字符的 glyph id」与 ttf-parser 各候选 index 对照，
/// 找到 Skia 实际选中 face 的 index，成形与绘制都用它。
fn typeface_for(bytes: &[u8], font_mgr: &FontMgr, requested_index: u32) -> Option<(Typeface, u32)> {
    let typeface = font_mgr
        .new_from_data(Data::new_copy(bytes), Some(requested_index))
        .or_else(|| font_mgr.new_from_data(Data::new_copy(bytes), None))?;
    if index_matches(bytes, requested_index, &typeface) {
        return Some((typeface, requested_index));
    }
    let faces = ttf_parser::fonts_in_collection(bytes).unwrap_or(1).min(64);
    for index in 0..faces {
        if index != requested_index && index_matches(bytes, index, &typeface) {
            return Some((typeface, index));
        }
    }
    eprintln!(
        "[inkcove-render] 警告：typeface 与任何 ttc index 都对不齐（requested={requested_index}, family={:?}），字形可能错位",
        typeface.family_name()
    );
    Some((typeface, requested_index))
}

fn index_matches(bytes: &[u8], index: u32, typeface: &Typeface) -> bool {
    let Ok(face) = ttf_parser::Face::parse(bytes, index) else {
        return false;
    };
    if face.number_of_glyphs() as usize != typeface.count_glyphs() {
        return false;
    }
    ['A', 'a', '0', '中', '，'].into_iter().all(|ch| {
        let expected = face.glyph_index(ch).map_or(0, |g| g.0);
        typeface.unichar_to_glyph(ch as i32) == expected
    })
}
