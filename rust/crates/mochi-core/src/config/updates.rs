//! 检查只读取 Pages 静态清单；用户确认后才下载固定版本的安装包。
//! 清单和安装包均禁止重定向，安装前校验大小、SHA-256 和已配置的 Ed25519 签名。

use base64::Engine as _;
use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

pub const RELEASES_REPOSITORY: &str = "Lynhive/inkcove";
pub const RELEASES_URL: &str = "https://github.com/Lynhive/inkcove";
pub const UPDATE_MANIFEST_URL: &str = "https://inkcove.org/updates/latest.json";
const INSTALLER_ORIGIN: &str = "https://download.inkcove.org";
/// 标准 Base64 编码的 32 字节 Ed25519 公钥。配置后，清单必须携带有效签名。
pub const UPDATE_PUBLIC_KEY_ENV: &str = "INKCOVE_UPDATE_PUBLIC_KEY";
const COMPILED_UPDATE_PUBLIC_KEY: Option<&str> = option_env!("INKCOVE_UPDATE_PUBLIC_KEY");
const SIGNATURE_DOMAIN: &str = "inkcove-release-v1";
const MAX_MANIFEST_BYTES: u64 = 64 * 1024;
const MAX_INSTALLER_BYTES: u64 = 512 * 1024 * 1024;
const UPDATE_CHECK_TIMEOUT: Duration = Duration::from_secs(8);
const UPDATE_CHECK_CACHE_TTL: Duration = Duration::from_secs(60);
const UPDATE_DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(10 * 60);

pub fn update_public_key() -> Option<String> {
    compiled_update_public_key().map(str::to_owned).or_else(|| {
        std::env::var(UPDATE_PUBLIC_KEY_ENV)
            .ok()
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty())
    })
}

/// 构建产物报告使用实际编译进程序的公钥，不受运行时环境变量影响。
pub fn compiled_update_public_key() -> Option<&'static str> {
    COMPILED_UPDATE_PUBLIC_KEY
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

/// 保持既有签名载荷和 Base64 独立签名格式，签名直接存放在清单中。
pub fn signed_release_payload(installer_name: &str, sha256_hex: &str) -> Vec<u8> {
    format!(
        "{SIGNATURE_DOMAIN}\n{installer_name}\n{}\n",
        sha256_hex.trim().to_ascii_lowercase()
    )
    .into_bytes()
}

pub fn verify_installer_signature(
    installer_name: &str,
    sha256_hex: &str,
    signature_text: &str,
    public_key_b64: &str,
) -> Result<(), String> {
    let key_bytes: [u8; 32] = base64::engine::general_purpose::STANDARD
        .decode(public_key_b64.trim())
        .ok()
        .and_then(|bytes| bytes.try_into().ok())
        .ok_or_else(|| mochi_i18n::text("core.updates.public_key_invalid").to_owned())?;
    let verifying_key = VerifyingKey::from_bytes(&key_bytes)
        .map_err(|_| mochi_i18n::text("core.updates.public_key_invalid").to_owned())?;
    let sig_b64 = signature_text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty() && !line.starts_with('#'))
        .ok_or_else(|| mochi_i18n::text("core.updates.signature_invalid").to_owned())?;
    let sig_bytes: [u8; 64] = base64::engine::general_purpose::STANDARD
        .decode(sig_b64)
        .ok()
        .and_then(|bytes| bytes.try_into().ok())
        .ok_or_else(|| mochi_i18n::text("core.updates.signature_invalid").to_owned())?;
    let signature = Signature::from_bytes(&sig_bytes);
    verifying_key
        .verify(
            &signed_release_payload(installer_name, sha256_hex),
            &signature,
        )
        .map_err(|_| mochi_i18n::text("core.updates.signature_mismatch").to_owned())
}

/// 详情链接固定指向公开项目，不接受环境变量覆盖更新源。
pub fn releases_repository() -> String {
    RELEASES_REPOSITORY.into()
}

pub fn latest_release_url() -> String {
    UPDATE_MANIFEST_URL.into()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateInfo {
    pub latest_version: String,
    pub release_name: String,
    pub notes: String,
    pub url: String,
    pub published_at: Option<String>,
    pub installer_name: String,
    pub installer_url: String,
    pub installer_size: u64,
    pub installer_sha256: Option<String>,
    /// 既有 Base64 Ed25519 独立签名文本，不再额外下载 `.sig` 文件。
    pub installer_signature: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct UpdateManifest {
    schema_version: u32,
    version: String,
    #[serde(default)]
    notes: String,
    installer: ManifestInstaller,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ManifestInstaller {
    url: String,
    size: u64,
    sha256: String,
    #[serde(default, deserialize_with = "deserialize_signature")]
    signature: Option<String>,
}

fn deserialize_signature<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<String>, D::Error> {
    String::deserialize(deserializer).map(Some)
}

struct ManifestResponse {
    status: u16,
    body: String,
}

#[derive(Default)]
struct CheckCache {
    entry: Option<CachedCheck>,
}

struct CachedCheck {
    current_version: String,
    public_key: Option<String>,
    checked_at: Instant,
    result: Result<Option<UpdateInfo>, String>,
}

/// 并发检查合并为同一请求，60 秒内复用结果（包括失败），只 GET 固定 Pages 地址。
pub fn check_latest_release(current_version: &str) -> Result<Option<UpdateInfo>, String> {
    crate::distribution::require_standalone_updater()?;
    static CACHE: OnceLock<Mutex<CheckCache>> = OnceLock::new();
    let mut cache = CACHE
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    check_with_cache(
        &mut cache,
        current_version,
        update_public_key().as_deref(),
        Instant::now(),
        fetch_manifest,
    )
}

fn check_with_cache(
    cache: &mut CheckCache,
    current_version: &str,
    public_key: Option<&str>,
    now: Instant,
    fetch: impl FnOnce(&str) -> Result<ManifestResponse, String>,
) -> Result<Option<UpdateInfo>, String> {
    if let Some(entry) = &cache.entry {
        if entry.current_version == current_version
            && entry.public_key.as_deref() == public_key
            && now.saturating_duration_since(entry.checked_at) < UPDATE_CHECK_CACHE_TTL
        {
            return entry.result.clone();
        }
    }
    let result = check_manifest(current_version, public_key, fetch);
    cache.entry = Some(CachedCheck {
        current_version: current_version.into(),
        public_key: public_key.map(str::to_owned),
        checked_at: now,
        result: result.clone(),
    });
    result
}

fn check_manifest(
    current_version: &str,
    public_key: Option<&str>,
    fetch: impl FnOnce(&str) -> Result<ManifestResponse, String>,
) -> Result<Option<UpdateInfo>, String> {
    let response = fetch(UPDATE_MANIFEST_URL)?;
    if response.status != 200 {
        return Err(mochi_i18n::message(
            "core.updates.release_check_failed",
            &[("status", response.status.to_string())],
        ));
    }
    if response.body.len() as u64 > MAX_MANIFEST_BYTES {
        return Err(mochi_i18n::text("core.updates.manifest_invalid").into());
    }
    let manifest: UpdateManifest = serde_json::from_str(&response.body).map_err(|error| {
        mochi_i18n::message(
            "core.updates.release_parse_failed",
            &[("error", error.to_string())],
        )
    })?;
    parse_manifest(manifest, current_version, public_key)
}

fn fetch_manifest(url: &str) -> Result<ManifestResponse, String> {
    debug_assert_eq!(url, UPDATE_MANIFEST_URL);
    let mut response = trusted_agent(UPDATE_CHECK_TIMEOUT)
        .get(url)
        .header("Accept", "application/json")
        .header("User-Agent", "Inkcove-Update-Checker")
        .call()
        .map_err(|error| {
            mochi_i18n::message(
                "core.updates.release_check_failed_detail",
                &[
                    (
                        "status",
                        mochi_i18n::text("core.updates.network_error").into(),
                    ),
                    ("details", error.to_string()),
                ],
            )
        })?;
    let status = response.status().as_u16();
    // 3xx 不跟随 Location；检查不会触及安装包、R2 或 GitHub。
    let body = if status == 200 {
        response
            .body_mut()
            .with_config()
            .limit(MAX_MANIFEST_BYTES)
            .read_to_string()
            .map_err(|error| {
                mochi_i18n::message(
                    "core.updates.release_parse_failed",
                    &[("error", error.to_string())],
                )
            })?
    } else {
        String::new()
    };
    Ok(ManifestResponse { status, body })
}

fn parse_manifest(
    manifest: UpdateManifest,
    current_version: &str,
    public_key: Option<&str>,
) -> Result<Option<UpdateInfo>, String> {
    if manifest.schema_version != 1 || stable_version_parts(&manifest.version).is_none() {
        return Err(mochi_i18n::text("core.updates.manifest_invalid").into());
    }
    if !is_newer_version(current_version, &manifest.version) {
        return Ok(None);
    }
    let update = UpdateInfo {
        installer_name: installer_name(&manifest.version),
        latest_version: manifest.version,
        release_name: String::new(),
        notes: manifest.notes,
        url: RELEASES_URL.into(),
        published_at: None,
        installer_url: manifest.installer.url,
        installer_size: manifest.installer.size,
        installer_sha256: Some(manifest.installer.sha256),
        installer_signature: manifest.installer.signature,
    };
    validate_download(&update, current_version, public_key)?;
    Ok(Some(update))
}

fn installer_name(version: &str) -> String {
    format!("Inkcove-{version}-x64-Setup.exe")
}

fn installer_url(version: &str) -> String {
    format!(
        "{INSTALLER_ORIGIN}/releases/{version}/{}",
        installer_name(version)
    )
}

/// 下载前重复检查版本、路径和签名，不能借用 UpdateInfo 下载任意文件或旧版本。
fn validate_download(
    update: &UpdateInfo,
    current_version: &str,
    public_key: Option<&str>,
) -> Result<String, String> {
    if stable_version_parts(&update.latest_version).is_none()
        || !is_newer_version(current_version, &update.latest_version)
    {
        return Err(mochi_i18n::text("core.updates.version_not_newer").into());
    }
    if update.installer_name != installer_name(&update.latest_version)
        || update.installer_url != installer_url(&update.latest_version)
    {
        return Err(mochi_i18n::text("core.updates.installer_url_unsupported").into());
    }
    if update.installer_size == 0 || update.installer_size > MAX_INSTALLER_BYTES {
        return Err(mochi_i18n::text("core.updates.installer_size_invalid").into());
    }
    let digest = update
        .installer_sha256
        .as_deref()
        .and_then(parse_sha256)
        .ok_or_else(|| mochi_i18n::text("core.updates.checksum_invalid").to_owned())?;
    if let Some(public_key) = public_key {
        let signature = update
            .installer_signature
            .as_deref()
            .ok_or_else(|| mochi_i18n::text("core.updates.signature_missing").to_owned())?;
        verify_installer_signature(&update.installer_name, &digest, signature, public_key)?;
    }
    Ok(digest)
}

/// 只在明确下载操作后调用；返回通过大小、SHA-256 和签名校验的本地安装包。
pub fn download_installer(update: &UpdateInfo) -> Result<PathBuf, String> {
    crate::distribution::require_standalone_updater()?;
    let expected = validate_download(
        update,
        env!("CARGO_PKG_VERSION"),
        update_public_key().as_deref(),
    )?;
    let updates_dir = std::env::temp_dir().join("Inkcove Updates");
    fs::create_dir_all(&updates_dir).map_err(|error| {
        mochi_i18n::message(
            "core.updates.directory_create_failed",
            &[("error", error.to_string())],
        )
    })?;
    let installer_path = updates_dir.join(&update.installer_name);
    if installer_path.is_file()
        && installer_path
            .metadata()
            .is_ok_and(|meta| meta.len() == update.installer_size)
        && file_sha256(&installer_path)? == expected
    {
        return Ok(installer_path);
    }
    let mut staged = crate::fs_atomic::StagedFile::new(&installer_path).map_err(|error| {
        mochi_i18n::message(
            "core.updates.installer_create_failed",
            &[("error", error.to_string())],
        )
    })?;
    download_trusted_file(
        &update.installer_url,
        staged.file_mut(),
        update.installer_size,
    )?;
    if file_sha256(staged.path())? != expected {
        return Err(mochi_i18n::text("core.updates.checksum_mismatch").into());
    }
    staged.commit(&installer_path).map_err(|error| {
        mochi_i18n::message(
            "core.updates.installer_finalize_failed",
            &[("error", error.to_string())],
        )
    })?;
    Ok(installer_path)
}

fn parse_sha256(value: &str) -> Option<String> {
    (value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .then(|| value.to_ascii_lowercase())
}

fn file_sha256(path: &Path) -> Result<String, String> {
    let mut file = File::open(path).map_err(|error| {
        mochi_i18n::message(
            "core.updates.installer_read_failed",
            &[("error", error.to_string())],
        )
    })?;
    let mut hasher = Sha256::new();
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let count = file.read(&mut buffer).map_err(|error| {
            mochi_i18n::message(
                "core.updates.installer_hash_failed",
                &[("error", error.to_string())],
            )
        })?;
        if count == 0 {
            break;
        }
        hasher.update(&buffer[..count]);
    }
    let digest = hasher.finalize();
    let mut text = String::with_capacity(digest.len() * 2);
    for byte in digest.as_slice() {
        use std::fmt::Write as _;
        let _ = write!(&mut text, "{byte:02x}");
    }
    Ok(text)
}

fn trusted_agent(timeout: Duration) -> ureq::Agent {
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .provider(ureq::tls::TlsProvider::NativeTls)
                .build(),
        )
        .proxy(ureq::Proxy::try_from_env())
        .max_redirects(0)
        .http_status_as_error(false)
        .build();
    ureq::Agent::new_with_config(config)
}

fn download_trusted_file(url: &str, output: &mut File, expected_size: u64) -> Result<(), String> {
    let mut response = trusted_agent(UPDATE_DOWNLOAD_TIMEOUT)
        .get(url)
        .header("Accept", "application/octet-stream")
        .header("User-Agent", "Inkcove-Updater")
        .call()
        .map_err(|error| {
            mochi_i18n::message(
                "core.updates.installer_download_failed",
                &[("error", error.to_string())],
            )
        })?;
    if response.status().as_u16() != 200 {
        return Err(mochi_i18n::message(
            "core.updates.installer_download_http_failed",
            &[("status", response.status().to_string())],
        ));
    }
    let mut reader = response
        .body_mut()
        .with_config()
        .limit(expected_size + 1)
        .reader();
    let written = std::io::copy(&mut reader, output).map_err(|error| {
        mochi_i18n::message(
            "core.updates.installer_write_failed",
            &[("error", error.to_string())],
        )
    })?;
    output.flush().map_err(|error| {
        mochi_i18n::message(
            "core.updates.installer_flush_failed",
            &[("error", error.to_string())],
        )
    })?;
    if written != expected_size {
        return Err(mochi_i18n::message(
            "core.updates.installer_size_mismatch",
            &[
                ("expected", expected_size.to_string()),
                ("actual", written.to_string()),
            ],
        ));
    }
    Ok(())
}

fn stable_version_parts(raw: &str) -> Option<[u64; 3]> {
    let mut parts = raw.split('.');
    let mut values = [0; 3];
    for value in &mut values {
        let part = parts.next()?;
        if part.is_empty()
            || !part.bytes().all(|byte| byte.is_ascii_digit())
            || (part.len() > 1 && part.starts_with('0'))
        {
            return None;
        }
        *value = part.parse().ok()?;
    }
    parts.next().is_none().then_some(values)
}

pub fn is_newer_version(current: &str, latest: &str) -> bool {
    let parse = |raw: &str| stable_version_parts(raw.strip_prefix(['v', 'V']).unwrap_or(raw));
    match (parse(current), parse(latest)) {
        (Some(current), Some(latest)) => latest > current,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest(version: &str) -> serde_json::Value {
        serde_json::json!({
            "schemaVersion": 1,
            "version": version,
            "notes": "- 更快的启动\n- 修复设置页",
            "installer": {
                "url": installer_url(version),
                "size": 1024,
                "sha256": "a".repeat(64),
            }
        })
    }

    fn check(value: serde_json::Value, current: &str) -> Result<Option<UpdateInfo>, String> {
        check_manifest(current, None, |url| {
            assert_eq!(url, UPDATE_MANIFEST_URL);
            Ok(ManifestResponse {
                status: 200,
                body: value.to_string(),
            })
        })
    }

    #[test]
    fn compares_only_stable_versions() {
        assert!(is_newer_version("1.5.0", "v1.5.1"));
        assert!(is_newer_version("1.5.9", "1.6.0"));
        for latest in [
            "1.5.0",
            "1.4.9",
            "1.6.0-beta.1",
            "1.6.0+build",
            "1.6",
            "01.6.0",
            "nightly",
        ] {
            assert!(!is_newer_version("1.5.0", latest), "{latest}");
        }
        assert!(!is_newer_version("invalid", "1.6.0"));
    }

    #[test]
    fn check_requests_only_pages_and_preserves_notes_and_digest() {
        let mut urls = Vec::new();
        let info = check_manifest("1.4.0", None, |url| {
            urls.push(url.to_owned());
            Ok(ManifestResponse {
                status: 200,
                body: manifest("1.5.0").to_string(),
            })
        })
        .unwrap()
        .unwrap();
        assert_eq!(urls, [UPDATE_MANIFEST_URL]);
        assert_eq!(info.latest_version, "1.5.0");
        assert_eq!(info.url, RELEASES_URL);
        assert_eq!(info.installer_name, "Inkcove-1.5.0-x64-Setup.exe");
        assert_eq!(
            info.installer_url,
            "https://download.inkcove.org/releases/1.5.0/Inkcove-1.5.0-x64-Setup.exe"
        );
        assert_eq!(info.installer_sha256, Some("a".repeat(64)));
        assert!(info.notes.contains("设置页"));
    }

    #[test]
    fn current_and_older_versions_never_offer_downloads() {
        for version in ["1.5.0", "1.4.9"] {
            assert_eq!(check(manifest(version), "1.5.0").unwrap(), None);
        }
        assert!(check(manifest("1.6.0-beta.1"), "1.5.0").is_err());
    }

    #[test]
    fn accepts_only_the_exact_immutable_installer_url() {
        for url in [
            "http://download.inkcove.org/releases/1.6.0/Inkcove-1.6.0-x64-Setup.exe",
            "https://download.inkcove.org.evil.test/releases/1.6.0/Inkcove-1.6.0-x64-Setup.exe",
            "https://download.inkcove.org@evil.test/releases/1.6.0/Inkcove-1.6.0-x64-Setup.exe",
            "https://download.inkcove.org:443/releases/1.6.0/Inkcove-1.6.0-x64-Setup.exe",
            "https://download.inkcove.org/releases/latest/Inkcove-1.6.0-x64-Setup.exe",
            "https://download.inkcove.org/releases/1.5.0/Inkcove-1.6.0-x64-Setup.exe",
            "https://download.inkcove.org/releases/1.6.0/../1.6.0/Inkcove-1.6.0-x64-Setup.exe",
            "https://download.inkcove.org/releases/1.6.0/Inkcove-1.6.0-x64-Setup.exe?download=1",
            "https://download.inkcove.org/releases/1.6.0/Inkcove-1.6.0-x64-Setup.exe#fragment",
            "https://github.com/Lynhive/inkcove/releases/download/v1.6.0/Inkcove-1.6.0-x64-Setup.exe",
        ] {
            let mut value = manifest("1.6.0");
            value["installer"]["url"] = url.into();
            assert!(check(value, "1.5.0").is_err(), "{url}");
        }
    }

    #[test]
    fn validates_manifest_schema_size_and_sha256_without_fallback_requests() {
        let mut invalid = Vec::new();
        for version in [serde_json::json!(2), serde_json::json!("1")] {
            let mut value = manifest("1.6.0");
            value["schemaVersion"] = version;
            invalid.push(value);
        }
        for size in [
            serde_json::json!(0),
            serde_json::json!(-1),
            serde_json::json!(1.5),
            serde_json::json!(MAX_INSTALLER_BYTES + 1),
        ] {
            let mut value = manifest("1.6.0");
            value["installer"]["size"] = size;
            invalid.push(value);
        }
        for digest in [
            "a".repeat(63),
            "g".repeat(64),
            format!("sha256:{}", "a".repeat(64)),
        ] {
            let mut value = manifest("1.6.0");
            value["installer"]["sha256"] = digest.into();
            invalid.push(value);
        }
        for field in ["schemaVersion", "version", "installer"] {
            let mut value = manifest("1.6.0");
            value.as_object_mut().unwrap().remove(field);
            invalid.push(value);
        }
        let mut unknown = manifest("1.6.0");
        unknown["checksumUrl"] = "https://example.com/checksum".into();
        invalid.push(unknown);
        let mut null_signature = manifest("1.6.0");
        null_signature["installer"]["signature"] = serde_json::Value::Null;
        invalid.push(null_signature);
        for value in invalid {
            assert!(check(value.clone(), "1.5.0").is_err(), "{value}");
        }
        let mut optional_notes = manifest("1.6.0");
        optional_notes.as_object_mut().unwrap().remove("notes");
        assert_eq!(check(optional_notes, "1.5.0").unwrap().unwrap().notes, "");
        let mut uppercase_digest = manifest("1.6.0");
        uppercase_digest["installer"]["sha256"] = "A".repeat(64).into();
        let update = check(uppercase_digest, "1.5.0").unwrap().unwrap();
        assert_eq!(
            validate_download(&update, "1.5.0", None).unwrap(),
            "a".repeat(64)
        );
    }

    #[test]
    fn missing_manifest_redirects_and_failures_report_an_error_without_fallback() {
        for status in [301, 302, 307, 403, 404, 429, 500] {
            let mut calls = 0;
            assert!(check_manifest("1.5.0", None, |url| {
                calls += 1;
                assert_eq!(url, UPDATE_MANIFEST_URL);
                Ok(ManifestResponse {
                    status,
                    body: String::new(),
                })
            })
            .is_err());
            assert_eq!(calls, 1);
        }
        assert!(check_manifest("1.5.0", None, |_| Err("offline".into())).is_err());
        assert!(check_manifest("1.5.0", None, |_| Ok(ManifestResponse {
            status: 200,
            body: " ".repeat(MAX_MANIFEST_BYTES as usize + 1)
        }))
        .is_err());
    }

    #[test]
    fn repeated_checks_cache_success_and_failure_until_the_interval_expires() {
        for failed in [false, true] {
            let mut cache = CheckCache::default();
            let now = Instant::now();
            let mut calls = 0;
            for elapsed in [0, 1, 59, 60] {
                let result = check_with_cache(
                    &mut cache,
                    "1.5.0",
                    None,
                    now + Duration::from_secs(elapsed),
                    |_| {
                        calls += 1;
                        if failed {
                            Err("offline".into())
                        } else {
                            Ok(ManifestResponse {
                                status: 200,
                                body: manifest("1.6.0").to_string(),
                            })
                        }
                    },
                );
                assert_eq!(result.is_err(), failed);
                assert_eq!(calls, if elapsed < 60 { 1 } else { 2 });
            }
        }
    }

    #[test]
    fn download_revalidates_version_and_mutated_metadata_before_network_access() {
        let update = check(manifest("1.6.0"), "1.5.0").unwrap().unwrap();
        assert!(validate_download(&update, "1.5.0", None).is_ok());
        assert!(validate_download(&update, "1.6.0", None).is_err());
        assert!(validate_download(&update, "1.7.0", None).is_err());
        let mut changed = update.clone();
        changed.installer_name = "../setup.exe".into();
        assert!(validate_download(&changed, "1.5.0", None).is_err());
        changed = update.clone();
        changed.installer_url = "https://example.com/setup.exe".into();
        assert!(validate_download(&changed, "1.5.0", None).is_err());
        changed = update.clone();
        changed.installer_sha256 = None;
        assert!(validate_download(&changed, "1.5.0", None).is_err());
        changed = update;
        changed.latest_version = "1.6.0-beta.1".into();
        assert!(validate_download(&changed, "1.5.0", None).is_err());
    }

    #[test]
    fn verifies_existing_ed25519_format_and_requires_signature_when_key_is_configured() {
        use ed25519_dalek::{Signer, SigningKey};
        let signing = SigningKey::from_bytes(&[7u8; 32]);
        let public_b64 =
            base64::engine::general_purpose::STANDARD.encode(signing.verifying_key().to_bytes());
        let name = "Inkcove-1.6.0-x64-Setup.exe";
        let digest = "a".repeat(64);
        let signature = base64::engine::general_purpose::STANDARD.encode(
            signing
                .sign(&signed_release_payload(name, &digest))
                .to_bytes(),
        );
        let signature_text = format!("# existing detached signature\n{signature}\n");
        verify_installer_signature(name, &digest, &signature_text, &public_b64).unwrap();
        assert!(
            verify_installer_signature(name, &"b".repeat(64), &signature, &public_b64).is_err()
        );
        assert!(verify_installer_signature(
            "Inkcove-1.6.1-x64-Setup.exe",
            &digest,
            &signature,
            &public_b64
        )
        .is_err());
        assert!(verify_installer_signature(name, &digest, &signature, "invalid").is_err());
        let mut value = manifest("1.6.0");
        let parse = |value: serde_json::Value, key: &str| {
            parse_manifest(serde_json::from_value(value).unwrap(), "1.5.0", Some(key))
        };
        assert!(parse(value.clone(), &public_b64).is_err());
        value["installer"]["signature"] = signature_text.into();
        let update = parse(value.clone(), &public_b64).unwrap().unwrap();
        assert!(validate_download(&update, "1.5.0", Some(&public_b64)).is_ok());
        assert!(parse(value.clone(), "invalid").is_err());
        let other = SigningKey::from_bytes(&[9u8; 32]);
        let other_b64 =
            base64::engine::general_purpose::STANDARD.encode(other.verifying_key().to_bytes());
        assert!(parse(value.clone(), &other_b64).is_err());
        value["installer"]["sha256"] = "b".repeat(64).into();
        assert!(parse(value, &public_b64).is_err());
    }

    #[test]
    fn public_links_are_fixed() {
        assert_eq!(latest_release_url(), UPDATE_MANIFEST_URL);
        assert_eq!(releases_repository(), "Lynhive/inkcove");
    }
}
