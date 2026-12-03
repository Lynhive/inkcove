//! 排版只读取图片头；完整解码留给 gfx。不支持的格式返回 None。

use std::fs::File;
use std::io::Read;
use std::path::Path;

pub(crate) const MAX_IMAGE_SOURCE_BYTES: usize = 16 * 1024 * 1024;

/// Dimensions of an already resolved image source. Remote sources are measured
/// after download; inline sources use the same bytes as the renderer.
pub fn source_dimensions(source: &str) -> Option<(u32, u32)> {
    let scheme = source.get(..5).unwrap_or(source);
    if scheme.eq_ignore_ascii_case("data:") {
        return dimensions_from_bytes(&decode_data_uri(source)?);
    }
    if source
        .get(..7)
        .is_some_and(|s| s.eq_ignore_ascii_case("http://"))
        || source
            .get(..8)
            .is_some_and(|s| s.eq_ignore_ascii_case("https://"))
    {
        return None;
    }
    dimensions(Path::new(source))
}

/// Decode an image data URI without allowing its decoded payload to grow past
/// the same limit as a downloaded image. A literal '+' remains a '+'.
pub(crate) fn decode_data_uri(source: &str) -> Option<Vec<u8>> {
    use base64::engine::{general_purpose, DecodePaddingMode, GeneralPurposeConfig};
    use base64::Engine;

    if !source.get(..5)?.eq_ignore_ascii_case("data:") {
        return None;
    }
    let (metadata, payload) = source[5..].split_once(',')?;
    let mut parts = metadata.split(';');
    let media_type = parts.next()?;
    if !media_type.is_empty()
        && !media_type
            .get(..6)
            .is_some_and(|s| s.eq_ignore_ascii_case("image/"))
    {
        return None;
    }
    let is_base64 = parts.any(|part| part.eq_ignore_ascii_case("base64"));
    if !is_base64 {
        return percent_decode(payload, MAX_IMAGE_SOURCE_BYTES);
    }
    let encoded_limit = MAX_IMAGE_SOURCE_BYTES.div_ceil(3) * 4;
    let encoded = percent_decode(payload, encoded_limit)?;
    let config =
        GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent);
    let engine = general_purpose::GeneralPurpose::new(&base64::alphabet::STANDARD, config);
    let decoded = engine.decode(encoded).ok()?;
    (decoded.len() <= MAX_IMAGE_SOURCE_BYTES).then_some(decoded)
}

fn percent_decode(payload: &str, limit: usize) -> Option<Vec<u8>> {
    let mut output = Vec::with_capacity(payload.len().min(limit));
    let bytes = payload.as_bytes();
    let mut cursor = 0;
    while cursor < bytes.len() {
        if output.len() == limit {
            return None;
        }
        let byte = if bytes[cursor] == b'%' {
            let hex = bytes.get(cursor + 1..cursor + 3)?;
            let digit = |b: u8| match b {
                b'0'..=b'9' => Some(b - b'0'),
                b'a'..=b'f' => Some(b - b'a' + 10),
                b'A'..=b'F' => Some(b - b'A' + 10),
                _ => None,
            };
            cursor += 3;
            digit(hex[0])? * 16 + digit(hex[1])?
        } else {
            let byte = bytes[cursor];
            cursor += 1;
            byte
        };
        output.push(byte);
    }
    Some(output)
}

/// 图片的 (宽, 高) 像素。读不出来（格式不认识、文件损坏、不存在）返回 `None`。
pub fn dimensions(path: &Path) -> Option<(u32, u32)> {
    let file = File::open(path).ok()?;
    // 大多数文件的尺寸在前 64 KB 内。单次 read 可能读不满，用 take 读到上限。
    let mut buf = Vec::with_capacity(64 * 1024);
    file.take(64 * 1024).read_to_end(&mut buf).ok()?;
    if let Some(size) = dimensions_from_bytes(&buf) {
        return Some(size);
    }
    // 手机照片的 EXIF/MPF 段（含内嵌缩略图）可能远超 64 KB，SOF 在其后；
    // 这时逐段扫描整个文件（有上限）。
    if buf.starts_with(&[0xFF, 0xD8]) {
        let file = File::open(path).ok()?;
        let mut all = Vec::new();
        file.take(MAX_JPEG_SCAN).read_to_end(&mut all).ok()?;
        return jpeg(&all);
    }
    None
}

const MAX_JPEG_SCAN: u64 = 64 * 1024 * 1024;

pub fn dimensions_from_bytes(b: &[u8]) -> Option<(u32, u32)> {
    if b.starts_with(b"\x89PNG\r\n\x1a\n") {
        return png(b);
    }
    if b.starts_with(&[0xFF, 0xD8]) {
        return jpeg(b);
    }
    if b.starts_with(b"GIF87a") || b.starts_with(b"GIF89a") {
        return gif(b);
    }
    if b.starts_with(b"BM") {
        return bmp(b);
    }
    if b.starts_with(&[0, 0, 1, 0]) {
        return ico(b);
    }
    if looks_like_webp(b) {
        return webp(b);
    }
    if let Some(size) = svg(b) {
        return Some(size);
    }
    None
}

fn be32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

fn le32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

fn le16(b: &[u8], at: usize) -> Option<u32> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?) as u32)
}

fn be16(b: &[u8], at: usize) -> Option<u32> {
    Some(u16::from_be_bytes(b.get(at..at + 2)?.try_into().ok()?) as u32)
}

/// IHDR 紧跟 8 字节签名：长度(4) + "IHDR"(4) + 宽(4) + 高(4)。
fn png(b: &[u8]) -> Option<(u32, u32)> {
    if b.get(12..16)? != b"IHDR" {
        return None;
    }
    Some((be32(b, 16)?, be32(b, 20)?))
}

/// 逻辑屏幕尺寸，小端 16 位。
fn gif(b: &[u8]) -> Option<(u32, u32)> {
    Some((le16(b, 6)?, le16(b, 8)?))
}

/// BITMAPINFOHEADER：宽在 18，高在 22（高可能为负表示自上而下）。
fn bmp(b: &[u8]) -> Option<(u32, u32)> {
    let w = le32(b, 18)? as i32;
    let h = le32(b, 22)? as i32;
    Some((w.unsigned_abs(), h.unsigned_abs()))
}

/// WIC decodes the first icon directory entry. A zero dimension means 256.
fn ico(b: &[u8]) -> Option<(u32, u32)> {
    if le16(b, 4)? == 0 || b.len() < 22 {
        return None;
    }
    let dimension = |value: u8| if value == 0 { 256 } else { u32::from(value) };
    Some((dimension(b[6]), dimension(b[7])))
}

/// 逐段扫到 SOF（C0..CF，除 C4/C8/CC）：段内 高(2) 宽(2) 在偏移 5。
fn jpeg(b: &[u8]) -> Option<(u32, u32)> {
    let mut i = 2;
    while i + 4 <= b.len() {
        if b[i] != 0xFF {
            i += 1;
            continue;
        }
        let marker = b[i + 1];
        // 填充字节
        if marker == 0xFF {
            i += 1;
            continue;
        }
        // 无长度的独立标记
        if (0xD0..=0xD9).contains(&marker) || marker == 0x01 {
            i += 2;
            continue;
        }
        let len = be16(b, i + 2)? as usize;
        let is_sof = (0xC0..=0xCF).contains(&marker) && !matches!(marker, 0xC4 | 0xC8 | 0xCC);
        if is_sof {
            let h = be16(b, i + 5)?;
            let w = be16(b, i + 7)?;
            return Some((w, h));
        }
        i += 2 + len;
    }
    None
}

/// VP8（有损）：帧头后 14 位宽高；VP8L（无损）：14 位 + 14 位打包；VP8X：24 位减一。
pub(crate) fn looks_like_webp(b: &[u8]) -> bool {
    b.starts_with(b"RIFF") && b.get(8..12) == Some(b"WEBP")
}

fn webp(b: &[u8]) -> Option<(u32, u32)> {
    let chunk = b.get(12..16)?;
    match chunk {
        b"VP8 " => {
            // 3 字节帧标签 + 3 字节起始码 (9d 01 2a) + 宽(2) 高(2)，各取低 14 位
            let w = le16(b, 26)? & 0x3FFF;
            let h = le16(b, 28)? & 0x3FFF;
            Some((w, h))
        }
        b"VP8L" => {
            let bits = le32(b, 21)?;
            let w = (bits & 0x3FFF) + 1;
            let h = ((bits >> 14) & 0x3FFF) + 1;
            Some((w, h))
        }
        b"VP8X" => {
            let le24 = |at: usize| -> Option<u32> {
                let s = b.get(at..at + 3)?;
                Some(s[0] as u32 | (s[1] as u32) << 8 | (s[2] as u32) << 16)
            };
            Some((le24(24)? + 1, le24(27)? + 1))
        }
        _ => None,
    }
}

/// 从 `<svg ...>` 根标签提取 `width`/`height` 或 `viewBox` 尺寸（单位换算成 96 DPI 像素）。
pub(crate) fn looks_like_svg(b: &[u8]) -> bool {
    let trimmed = b.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(b);
    let Ok(text) = std::str::from_utf8(trimmed) else {
        return false;
    };
    let start = text.trim_start();
    if !(start.starts_with("<svg")
        || start.starts_with("<?xml")
        || start.starts_with("<!--")
        || start.starts_with("<!DOCTYPE"))
    {
        return false;
    }
    find_svg_open_tag(start).is_some()
}

fn find_svg_open_tag(text: &str) -> Option<&str> {
    let lower = text.to_ascii_lowercase();
    let mut cursor = 0;
    while let Some(rel) = lower[cursor..].find("<svg") {
        let start = cursor + rel;
        let next = lower.as_bytes().get(start + 4).copied();
        if matches!(next, Some(b' ' | b'\t' | b'\r' | b'\n' | b'>' | b'/')) {
            let end = text[start..].find('>')?;
            return Some(&text[start..=start + end]);
        }
        cursor = start + 4;
    }
    None
}

fn parse_svg_length(raw: &str) -> Option<f32> {
    let s = raw.trim();
    if s.is_empty() || s.ends_with('%') {
        return None;
    }
    let (num, scale) = if let Some(v) = s.strip_suffix("px") {
        (v, 1.0)
    } else if let Some(v) = s.strip_suffix("pt") {
        (v, 96.0 / 72.0)
    } else if let Some(v) = s.strip_suffix("pc") {
        (v, 16.0)
    } else if let Some(v) = s.strip_suffix("in") {
        (v, 96.0)
    } else if let Some(v) = s.strip_suffix("cm") {
        (v, 96.0 / 2.54)
    } else if let Some(v) = s.strip_suffix("mm") {
        (v, 96.0 / 25.4)
    } else {
        (s, 1.0)
    };
    let value = num.trim().parse::<f32>().ok()?;
    (value.is_finite() && value > 0.0).then_some(value * scale)
}

fn parse_svg_viewbox(raw: &str) -> Option<(f32, f32)> {
    let nums: Vec<f32> = raw
        .split(|c: char| c.is_ascii_whitespace() || c == ',')
        .filter(|s| !s.is_empty())
        .map(|s| s.parse::<f32>().ok())
        .collect::<Option<Vec<_>>>()?;
    if nums.len() != 4 {
        return None;
    }
    let (w, h) = (nums[2], nums[3]);
    (w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0).then_some((w, h))
}

fn svg(b: &[u8]) -> Option<(u32, u32)> {
    let trimmed = b.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(b);
    let text = std::str::from_utf8(trimmed).ok()?;
    let start = text.trim_start();
    if !(start.starts_with("<svg")
        || start.starts_with("<?xml")
        || start.starts_with("<!--")
        || start.starts_with("<!DOCTYPE"))
    {
        return None;
    }
    let tag = find_svg_open_tag(start)?;
    let w = super::containers::attribute(tag, "width").and_then(|v| parse_svg_length(&v));
    let h = super::containers::attribute(tag, "height").and_then(|v| parse_svg_length(&v));
    let vb = super::containers::attribute(tag, "viewBox").and_then(|v| parse_svg_viewbox(&v));
    let (w, h) = match (w, h, vb) {
        (Some(w), Some(h), _) => (w, h),
        (Some(w), None, Some((vw, vh))) => (w, w * vh / vw),
        (None, Some(h), Some((vw, vh))) => (h * vw / vh, h),
        (None, None, Some((vw, vh))) => (vw, vh),
        _ => return None,
    };
    let w = w.round().clamp(1.0, 16384.0) as u32;
    let h = h.round().clamp(1.0, 16384.0) as u32;
    Some((w, h))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn png_dimensions_come_from_ihdr() {
        let mut b = b"\x89PNG\r\n\x1a\n".to_vec();
        b.extend_from_slice(&13u32.to_be_bytes());
        b.extend_from_slice(b"IHDR");
        b.extend_from_slice(&640u32.to_be_bytes());
        b.extend_from_slice(&480u32.to_be_bytes());
        assert_eq!(dimensions_from_bytes(&b), Some((640, 480)));
    }

    #[test]
    fn jpeg_dimensions_come_from_the_first_sof_after_app_segments() {
        let mut b = vec![0xFF, 0xD8];
        // APP0 段，长度 16
        b.extend_from_slice(&[0xFF, 0xE0, 0x00, 0x10]);
        b.extend_from_slice(&[0u8; 14]);
        // DHT（C4）要跳过，不是 SOF
        b.extend_from_slice(&[0xFF, 0xC4, 0x00, 0x04, 0, 0]);
        // SOF0：长度 17，精度 8，高 300，宽 500
        b.extend_from_slice(&[0xFF, 0xC0, 0x00, 0x11, 0x08]);
        b.extend_from_slice(&300u16.to_be_bytes());
        b.extend_from_slice(&500u16.to_be_bytes());
        b.extend_from_slice(&[0u8; 10]);
        assert_eq!(dimensions_from_bytes(&b), Some((500, 300)));
    }

    #[test]
    fn jpeg_sof_after_large_exif_segments_is_found_on_disk() {
        let mut b = vec![0xFF, 0xD8];
        // 三个接近上限的 APP1/APP2 段，SOF 落在 64 KB 之后。
        for marker in [0xE1, 0xE2, 0xE2] {
            b.extend_from_slice(&[0xFF, marker, 0xFF, 0xFF]);
            b.extend_from_slice(&[0u8; 0xFFFD]);
        }
        b.extend_from_slice(&[0xFF, 0xC2, 0x00, 0x11, 0x08]);
        b.extend_from_slice(&3024u16.to_be_bytes());
        b.extend_from_slice(&4032u16.to_be_bytes());
        b.extend_from_slice(&[0u8; 10]);
        assert!(b.len() > 64 * 1024 * 2);
        let path_dir = tempfile::tempdir().unwrap();
        let path = path_dir.path().join("fixture.jpg");
        std::fs::write(&path, &b).unwrap();
        assert_eq!(dimensions(&path), Some((4032, 3024)));
    }

    #[test]
    fn gif_bmp_and_webp_headers_are_read_little_endian() {
        let mut gif = b"GIF89a".to_vec();
        gif.extend_from_slice(&120u16.to_le_bytes());
        gif.extend_from_slice(&80u16.to_le_bytes());
        assert_eq!(dimensions_from_bytes(&gif), Some((120, 80)));

        let svg_explicit = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 512 512" width="64" height="64"></svg>"#;
        assert_eq!(dimensions_from_bytes(svg_explicit), Some((64, 64)));
        let svg_viewbox = br#"<?xml version="1.0"?><svg viewBox="0 0 320 180"></svg>"#;
        assert_eq!(dimensions_from_bytes(svg_viewbox), Some((320, 180)));
        let svg_percent = br#"<svg width="100%" height="100%" viewBox="0, 0, 200, 100"></svg>"#;
        assert_eq!(dimensions_from_bytes(svg_percent), Some((200, 100)));

        let mut bmp = vec![0u8; 26];
        bmp[0] = b'B';
        bmp[1] = b'M';
        bmp[18..22].copy_from_slice(&64i32.to_le_bytes());
        bmp[22..26].copy_from_slice(&(-32i32).to_le_bytes());
        assert_eq!(
            dimensions_from_bytes(&bmp),
            Some((64, 32)),
            "负高度表示自上而下，取绝对值"
        );

        let mut webp = b"RIFF\0\0\0\0WEBPVP8L".to_vec();
        webp.extend_from_slice(&0u32.to_le_bytes()); // 数据块大小
        webp.push(0x2f); // 签名
        let bits: u32 = (99u32) | (49u32 << 14); // 宽 100，高 50（各减一存）
        webp.extend_from_slice(&bits.to_le_bytes());
        assert_eq!(dimensions_from_bytes(&webp), Some((100, 50)));
    }

    #[test]
    fn unknown_or_truncated_input_yields_none() {
        assert_eq!(dimensions_from_bytes(b"hello"), None);
        assert_eq!(dimensions_from_bytes(b"\x89PNG\r\n\x1a\n\0\0"), None);
        assert_eq!(dimensions(Path::new("Z:/does/not/exist.png")), None);
    }
}
