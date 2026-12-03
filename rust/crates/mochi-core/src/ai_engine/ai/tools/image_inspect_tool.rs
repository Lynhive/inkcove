//! `image_inspect` 多模态工具与笔记内嵌插图感知辅助。

use std::path::Path;

use serde_json::{json, Value};

use super::host::{resolve_workspace_path, ResolveOptions, ToolHost};
use super::{ToolArgs, ToolOutcome};
use crate::ai::models::{AiToolDefinition, AiToolFunctionDef};
use crate::image_ocr::{extract_note_images, workspace_rel_key, ImageOcrStore};

pub const VISION_IMAGES_FIELD: &str = "_visionImages";

pub fn definition() -> AiToolDefinition {
    AiToolDefinition {
        kind: "function".into(),
        function: AiToolFunctionDef {
            name: "image_inspect".into(),
            description: "读取并透视工作区内的本地图片（如笔记中的手绘草图、架构框图、白板照或报错截图），生成高清缩略图注入多模态视觉上下文，并附带图片分辨率与 OCR 识别文字。既可直接传图片 path，也可传 notePath + imageIndex（从 1 开始，省略 notePath 时使用当前打开的笔记）。".into(),
            parameters: json!({
                "type": "object",
                "properties": {
                    "path": {
                        "type": "string",
                        "description": "图片文件在工作区内的路径（如 \"笔记/assets/17315.png\"）；若改用 notePath + imageIndex 可省略。"
                    },
                    "notePath": {
                        "type": "string",
                        "description": "包含插图的 .md / .mc 笔记路径；省略且未传 path 时默认取当前活动笔记。"
                    },
                    "imageIndex": {
                        "type": "integer",
                        "minimum": 1,
                        "description": "要查看笔记中的第几张本地插图（从 1 开始，默认 1）。"
                    },
                    "maxEdge": {
                        "type": "integer",
                        "minimum": 256,
                        "maximum": 2048,
                        "description": "视觉缩略图最长边像素上限（默认 1280）。"
                    }
                },
                "additionalProperties": false
            }),
        },
    }
}

/// 当 `file_read` 或 `current_document_get` 读取含本地插图的笔记时，自动附上插图清单与 OCR 摘要。
pub fn enrich_document_read_with_images(
    result: &mut Value,
    workspace_root: &Path,
    doc_path: &str,
    markdown: &str,
) {
    let lower = doc_path.to_ascii_lowercase();
    if !(lower.ends_with(".md") || lower.ends_with(".markdown") || lower.ends_with(".mc")) {
        return;
    }
    let refs = extract_note_images(Path::new(doc_path), workspace_root, markdown);
    if refs.is_empty() {
        return;
    }
    let store = ImageOcrStore::open_if_exists(workspace_root);
    let mut items = Vec::with_capacity(refs.len());
    for img in &refs {
        let ocr_text = store
            .as_ref()
            .and_then(|s| s.get(&img.rel_key))
            .map(|e| e.payload.text)
            .filter(|t| !t.trim().is_empty());
        let mut obj = json!({
            "index": img.ordinal,
            "src": img.raw_src,
            "resolvedPath": crate::paths::to_forward_slashes(&img.resolved_path.to_string_lossy()),
            "line": img.line,
        });
        if !img.alt.is_empty() {
            obj["alt"] = json!(img.alt);
        }
        if let Some(text) = ocr_text {
            obj["ocrText"] = json!(text);
        }
        items.push(obj);
    }
    result["embeddedImages"] = json!(items);
    result["visionHint"] = json!(format!(
        "该文档包含 {} 张本地插图；如需观察图中的手绘草图、架构框图、公式或截图细节，请调用 image_inspect 工具传入对应 resolvedPath（或 notePath + imageIndex）。",
        refs.len()
    ));
}

/// 解析 `image_inspect` 要访问的目标图片路径（同时供权限检查与实际执行复用）。
pub fn resolve_target_image_path(
    host: &dyn ToolHost,
    args: &ToolArgs,
) -> Result<(String, Option<(String, u32)>), String> {
    if let Some(explicit_path) = args.str_opt("path").filter(|s| !s.trim().is_empty()) {
        let resolved =
            resolve_workspace_path(host, Some(explicit_path), ResolveOptions::default())?;
        return Ok((resolved, None));
    }

    let note_path = if let Some(np) = args.str_opt("notePath").filter(|s| !s.trim().is_empty()) {
        resolve_workspace_path(host, Some(np), ResolveOptions::default())?
    } else if let Some(active) = host.active_document() {
        resolve_workspace_path(host, Some(&active.path), ResolveOptions::default())?
    } else {
        return Err("请提供图片 path，或提供 notePath（当前没有打开的活动文档）".into());
    };

    let image_index = match args.get("imageIndex").and_then(Value::as_i64) {
        Some(n) if n >= 1 => n as u32,
        Some(_) => return Err("imageIndex 必须是从 1 开始的正整数".into()),
        None => 1,
    };

    let markdown = host
        .read_document_text(&note_path)
        .map_err(|e| format!("读取笔记失败: {e}"))?;
    let refs = extract_note_images(Path::new(&note_path), host.workspace_root(), &markdown);
    if refs.is_empty() {
        return Err(format!("笔记 {note_path} 中未找到任何本地插图"));
    }
    let chosen = refs
        .iter()
        .find(|r| r.ordinal == image_index)
        .ok_or_else(|| {
            format!(
                "笔记共有 {} 张本地插图，未找到第 {} 张插图",
                refs.len(),
                image_index
            )
        })?;
    let resolved_img = resolve_workspace_path(
        host,
        Some(&chosen.resolved_path.to_string_lossy()),
        ResolveOptions::default(),
    )?;
    Ok((resolved_img, Some((note_path, image_index))))
}

pub fn execute(host: &dyn ToolHost, args: &ToolArgs) -> ToolOutcome {
    let (target_path, note_origin) = resolve_target_image_path(host, args)?;
    let max_edge = args
        .get("maxEdge")
        .and_then(Value::as_i64)
        .unwrap_or(1280)
        .clamp(256, 2048) as u32;

    let inspected = host.inspect_workspace_image(Path::new(&target_path), max_edge)?;
    let rel_key = workspace_rel_key(host.workspace_root(), Path::new(&target_path))
        .unwrap_or_else(|| target_path.clone());

    let mut out = json!({
        "path": target_path,
        "relativePath": rel_key,
        "width": inspected.width,
        "height": inspected.height,
        "ocrText": inspected.ocr_text.unwrap_or_default(),
        "visionAttached": true,
        VISION_IMAGES_FIELD: [inspected.data_url],
    });
    if let Some((note_path, idx)) = note_origin {
        out["notePath"] = json!(note_path);
        out["imageIndex"] = json!(idx);
    }
    Ok(out)
}
