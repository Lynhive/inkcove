//! 实时联网表情包搜图与本地缓存引擎：
//! 支持 AI 角色与用户按情绪/梗词实时从公开图源检索真实表情包图片，自动校验图片魔数并缓存入库。

use std::io::Read;
use std::time::Duration;

use anyhow::{anyhow, Result};

use crate::shell::{self, HttpRequestOptions};

use super::models::StickerItem;
use super::store::PeerStore;

const USER_AGENT: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36";

/// 根据关键词实时联网检索表情包图片并落盘写入 `PeerStore`（自动去重），返回可直接投递的 `StickerItem` 列表。
pub fn search_and_cache_web_stickers(
    store: &PeerStore,
    raw_query: &str,
    max_items: usize,
    now_ms: i64,
) -> Result<Vec<StickerItem>> {
    let trimmed = raw_query.trim();
    if trimmed.is_empty() {
        return Err(anyhow!("表情搜索词不能为空"));
    }
    let full_query = if trimmed.contains("表情") || trimmed.to_lowercase().contains("meme") {
        trimmed.to_owned()
    } else {
        format!("{trimmed} 表情包")
    };
    let encoded: String = url::form_urlencoded::byte_serialize(full_query.as_bytes()).collect();

    let mut candidates: Vec<(String, String)> = Vec::new();
    for endpoint in [
        format!("https://cn.bing.com/images/async?q={encoded}&first=0&count=16&mmasync=1"),
        format!("https://www.bing.com/images/async?q={encoded}&first=0&count=16&mmasync=1"),
    ] {
        let resp = shell::http_request(&HttpRequestOptions {
            url: endpoint,
            method: Some("GET".into()),
            headers: vec![
                ("User-Agent".into(), USER_AGENT.into()),
                ("Accept-Language".into(), "zh-CN,zh;q=0.9,en;q=0.7".into()),
            ],
            body: None,
            timeout_ms: Some(7_000),
            use_system_proxy: true,
        });
        if resp.ok {
            if let Some(html) = resp.body {
                candidates = extract_bing_image_thumbnails(&html, trimmed);
                if !candidates.is_empty() {
                    break;
                }
            }
        }
    }

    if candidates.is_empty() {
        return Err(anyhow!("未搜到匹配的联网表情包"));
    }

    let limit = max_items.clamp(1, 8);
    let mut saved = Vec::new();
    for (thumb_url, caption) in candidates {
        if saved.len() >= limit {
            break;
        }
        if let Some(bytes) = download_trusted_thumbnail_bytes(&thumb_url) {
            if is_supported_image_magic(&bytes) {
                let tags = format!("{trimmed},联网表情,{caption}");
                if let Ok(item) = store.ingest_web_sticker_bytes(&bytes, &caption, &tags, now_ms) {
                    if !saved.iter().any(|s: &StickerItem| s.id == item.id) {
                        saved.push(item);
                    }
                }
            }
        }
    }

    if saved.is_empty() {
        Err(anyhow!("表情包图片下载失败，请检查网络连接"))
    } else {
        Ok(saved)
    }
}

/// 严格校验缩略图 URL：仅允许无凭据的 HTTPS Bing 缩略图 CDN，路径以 `/th` 开头。
pub fn is_trusted_bing_thumbnail_url(raw: &str) -> bool {
    let Ok(url) = url::Url::parse(raw) else {
        return false;
    };
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port_or_known_default() != Some(443)
    {
        return false;
    }
    let Some(host) = url.host_str() else {
        return false;
    };
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    let trusted_host =
        host == "bing.com" || host.ends_with(".bing.net") || host.ends_with(".bing.com");
    let trusted_path = url.path() == "/th" || url.path().starts_with("/th/");
    trusted_host && trusted_path
}

fn utf8_prefix_bytes(text: &str, max_bytes: usize) -> &str {
    let mut end = text.len().min(max_bytes);
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// 从 Bing 异步图片流 HTML 中提取可信缩略图地址 `turl` 与标题 `t`。
pub fn extract_bing_image_thumbnails(html: &str, fallback_title: &str) -> Vec<(String, String)> {
    let decoded = html
        .replace("&quot;", "\"")
        .replace("&amp;", "&")
        .replace("&#39;", "'");

    let mut out = Vec::new();
    let mut rest = decoded.as_str();
    while let Some(pos) = rest.find("\"turl\":\"") {
        rest = &rest[pos + 8..];
        let Some(end_url) = rest.find('"') else {
            break;
        };
        let raw_url = rest[..end_url].replace("\\/", "/");
        rest = &rest[end_url + 1..];

        // 只接受通过 Bing 缩略图 CDN 地址校验的图片链接。
        if !is_trusted_bing_thumbnail_url(&raw_url) {
            continue;
        }

        let mut title = fallback_title.to_owned();
        let window = utf8_prefix_bytes(rest, 360);
        if let Some(tpos) = window.find("\"t\":\"") {
            let after = &window[tpos + 5..];
            if let Some(tend) = after.find('"') {
                let clean_t = after[..tend]
                    .replace(['\u{e000}', '\u{e001}'], "")
                    .replace("表情包", "")
                    .replace("图片", "")
                    .trim()
                    .to_owned();
                let clean_t = crate::text_util::truncate_chars(&clean_t, 14).to_owned();
                if !clean_t.is_empty() {
                    title = clean_t;
                }
            }
        }

        if !out.iter().any(|(u, _)| u == &raw_url) {
            out.push((raw_url, title));
        }
        if out.len() >= 14 {
            break;
        }
    }
    out
}

fn download_trusted_thumbnail_bytes(url: &str) -> Option<Vec<u8>> {
    if !is_trusted_bing_thumbnail_url(url) {
        return None;
    }
    let mut cfg_builder = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(6)))
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .provider(ureq::tls::TlsProvider::NativeTls)
                .build(),
        )
        .max_redirects(0)
        .http_status_as_error(true);
    if let Some(proxy) = ureq::Proxy::try_from_env() {
        cfg_builder = cfg_builder.proxy(Some(proxy));
    }
    let agent = ureq::Agent::with_parts(
        cfg_builder.build(),
        ureq::unversioned::transport::DefaultConnector::default(),
        crate::shell::PublicInternetResolver::default(),
    );

    let resp = agent
        .get(url)
        .header("User-Agent", USER_AGENT)
        .header("Accept", "image/webp,image/png,image/jpeg,image/*;q=0.8")
        .call()
        .ok()?;

    let mut reader = resp.into_body().into_reader().take(1_500_000);
    let mut buf = Vec::with_capacity(24 * 1024);
    reader.read_to_end(&mut buf).ok()?;
    if buf.len() < 400 {
        return None;
    }
    Some(buf)
}

pub fn detect_image_extension(bytes: &[u8]) -> Option<&'static str> {
    if bytes.len() < 12 {
        return None;
    }
    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        Some("png")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("jpg")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("gif")
    } else if &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("webp")
    } else {
        None
    }
}

pub fn is_supported_image_magic(bytes: &[u8]) -> bool {
    detect_image_extension(bytes).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bing_thumbnail_url_rejects_ssrf_bypasses_and_allows_trusted_hosts() {
        assert!(is_trusted_bing_thumbnail_url(
            "https://tse1.mm.bing.net/th?id=OIP.abc"
        ));
        assert!(is_trusted_bing_thumbnail_url(
            "https://www.bing.com/th/id/OIP.abc"
        ));
        assert!(is_trusted_bing_thumbnail_url("https://bing.com/th?id=1"));

        for bad in [
            "http://tse1.mm.bing.net/th?id=OIP.abc",
            "https://evil.com/?.bing.net/th",
            "https://evil.com/bing.com/th",
            "https://notbing.com/th?id=1",
            "https://127.0.0.1/th?a=.bing.net/th",
            "https://user@tse1.mm.bing.net/th?id=1",
            "https://tse1.mm.bing.net:8443/th?id=1",
            "https://tse1.mm.bing.net/other?id=1",
            "https://tse1.mm.bing.net/th_evil?id=1",
        ] {
            assert!(
                !is_trusted_bing_thumbnail_url(bad),
                "should reject untrusted URL: {bad}"
            );
        }
    }

    #[test]
    fn extract_thumbnails_preserves_chinese_title_across_utf8_boundaries() {
        // 构造超过 360 字节且第 360 字节落在中文 UTF-8 字符中间的 HTML 片段
        let pad = "猫".repeat(125); // 375 bytes, 360 is divisible by 3; add 1 ascii byte to split a char at 360
        let html = format!(
            r#"{{"turl":"https:\/\/tse1.mm.bing.net\/th?id=OIP.1","t":"开心猫猫","extra":"x{pad}"}}"#
        );
        let items = extract_bing_image_thumbnails(&html, "fallback");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].1, "开心猫猫");

        // 构造不足 360 字节的尾部 HTML 也能正确提取标题
        let short_html = r#"{"turl":"https:\/\/www.bing.com\/th?id=2","t":"短尾表情包"}"#;
        let short_items = extract_bing_image_thumbnails(short_html, "fallback");
        assert_eq!(short_items.len(), 1);
        assert_eq!(short_items[0].1, "短尾");
    }
}
