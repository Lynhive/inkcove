//! `.inkcove-plugin` 包格式、签名、依赖检查、版本备份与回滚、私有插件仓库。
//!
//! # 包格式
//!
//! `.inkcove-plugin` 是一个 ZIP：
//!
//! ```text
//! manifest.json            插件清单（包根目录）
//! main.js …                插件文件
//! META-INF/checksums.json  { "format": 1, "files": { "<相对路径>": "<sha256>" } }，覆盖除 META-INF 外的全部文件
//! META-INF/signature.json  可选：{ "publisher", "publicKey", "signature" }（Ed25519，签名对象是 checksums.json 的原始字节）
//! ```
//!
//! 安装时逐个核对校验和（多出或缺少文件都拒绝），有签名则验证签名；用户可以要求只安装来自
//! 受信发布者的签名包。
use super::{read_manifest, safe_join, validate, Installed, Manifest, PluginService};
use anyhow::{bail, ensure, Context, Result};
use base64::Engine as _;
use ed25519_dalek::{Signer, SigningKey, Verifier, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
};

pub const EXTENSION: &str = "inkcove-plugin";
const CHECKSUMS: &str = "META-INF/checksums.json";
const SIGNATURE: &str = "META-INF/signature.json";
const MAX_PACKAGE_BYTES: u64 = 64 * 1024 * 1024;
const MAX_UNCOMPRESSED_BYTES: u64 = 128 * 1024 * 1024;
const MAX_ENTRY_BYTES: u64 = 32 * 1024 * 1024;
const MAX_ENTRIES: usize = 5000;
/// 每个插件保留的旧版本数。
const KEEP_BACKUPS: usize = 3;

fn b64() -> base64::engine::GeneralPurpose {
    base64::engine::general_purpose::STANDARD
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Checksums {
    pub format: u32,
    pub files: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Signature {
    pub publisher: String,
    pub public_key: String,
    pub signature: String,
}

/// 发布者签名密钥（`inkcove-plugin keygen` 生成，自行妥善保管）。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PublisherKey {
    pub publisher: String,
    pub public_key: String,
    pub secret_key: String,
}

impl PublisherKey {
    pub fn generate(publisher: &str) -> Result<Self> {
        ensure!(
            !publisher.trim().is_empty() && publisher.len() <= 80,
            "发布者名称不能为空且不超过 80 个字符"
        );
        let key = SigningKey::generate(&mut rand_core::OsRng);
        Ok(Self {
            publisher: publisher.trim().to_owned(),
            public_key: b64().encode(key.verifying_key().to_bytes()),
            secret_key: b64().encode(key.to_bytes()),
        })
    }

    fn signing_key(&self) -> Result<SigningKey> {
        let bytes: [u8; 32] = b64()
            .decode(&self.secret_key)
            .context("私钥不是有效的 Base64")?
            .try_into()
            .map_err(|_| anyhow::anyhow!("私钥长度应为 32 字节"))?;
        let key = SigningKey::from_bytes(&bytes);
        ensure!(
            b64().encode(key.verifying_key().to_bytes()) == self.public_key,
            "公钥与私钥不匹配"
        );
        Ok(key)
    }
}

fn verifying_key(public_key: &str) -> Result<VerifyingKey> {
    let bytes: [u8; 32] = b64()
        .decode(public_key)
        .context("公钥不是有效的 Base64")?
        .try_into()
        .map_err(|_| anyhow::anyhow!("公钥长度应为 32 字节"))?;
    VerifyingKey::from_bytes(&bytes).context("无效的 Ed25519 公钥")
}

/// 包的签名状态。
#[derive(Debug, Clone, PartialEq)]
pub enum SignatureState {
    Unsigned,
    /// 签名有效；`trusted` 表示公钥在用户的受信发布者列表中。
    Signed {
        publisher: String,
        public_key: String,
        trusted: bool,
    },
}

/// 安装策略：受信发布者（名称 → 公钥）与是否要求签名。
#[derive(Debug, Clone, Default)]
pub struct InstallPolicy {
    pub trusted_publishers: BTreeMap<String, String>,
    pub require_signature: bool,
    /// 允许把已安装的插件替换为更低的版本（回滚或显式降级）。
    pub allow_downgrade: bool,
}

/// 检查通过的包。
#[derive(Debug, Clone)]
pub struct Inspected {
    pub manifest: Manifest,
    pub signature: SignatureState,
    pub files: usize,
    pub sha256: String,
}

/// 把插件工程打成 `.inkcove-plugin`；给出密钥时同时签名。
pub fn pack(directory: &Path, destination: &Path, key: Option<&PublisherKey>) -> Result<Inspected> {
    let manifest = read_manifest(directory)?;
    let mut files = Vec::new();
    collect_files(directory, directory, &mut files)?;
    files.sort();
    let mut checksums = Checksums {
        format: 1,
        files: BTreeMap::new(),
    };
    for (relative, path) in &files {
        let bytes = fs::read(path)?;
        let json = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
        if json.trim_ascii_start().starts_with(b"{")
            && serde_json::from_slice::<PublisherKey>(json).is_ok()
        {
            bail!("请将发布者私钥移出插件工程后再打包：{relative}");
        }
        checksums.files.insert(relative.clone(), sha256_hex(&bytes));
    }
    let checksum_bytes = serde_json::to_vec_pretty(&checksums)?;
    if let Some(parent) = destination.parent() {
        fs::create_dir_all(parent)?;
    }
    let file = fs::File::create(destination)?;
    let mut zip = zip::ZipWriter::new(file);
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    for (relative, path) in &files {
        let bytes = fs::read(path)?;
        ensure!(
            sha256_hex(&bytes) == checksums.files[relative],
            "打包期间文件已更改：{relative}"
        );
        zip.start_file(relative.as_str(), options)?;
        zip.write_all(&bytes)?;
    }
    zip.start_file(CHECKSUMS, options)?;
    zip.write_all(&checksum_bytes)?;
    if let Some(key) = key {
        let signing = key.signing_key()?;
        let signature = Signature {
            publisher: key.publisher.clone(),
            public_key: key.public_key.clone(),
            signature: b64().encode(signing.sign(&checksum_bytes).to_bytes()),
        };
        zip.start_file(SIGNATURE, options)?;
        zip.write_all(&serde_json::to_vec_pretty(&signature)?)?;
    }
    zip.finish()?;
    let _ = manifest;
    inspect(destination, &InstallPolicy::default())
}

fn collect_files(root: &Path, dir: &Path, out: &mut Vec<(String, PathBuf)>) -> Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let path = entry.path();
        if ty.is_symlink() {
            bail!("插件工程不能包含符号链接：{}", path.display());
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        // 打包时忽略版本库、依赖目录与旧的打包产物。
        if matches!(
            name.as_str(),
            ".git" | "node_modules" | "META-INF" | ".DS_Store"
        ) || (name.ends_with(".inkcove-plugin") || name.ends_with(".mochi-plugin"))
        {
            continue;
        }
        if ty.is_dir() {
            collect_files(root, &path, out)?;
        } else if ty.is_file() {
            let relative = crate::paths::forward_slash_path(
                path.strip_prefix(root).context("文件不在工程目录中")?,
            );
            out.push((relative, path));
        }
    }
    Ok(())
}

/// 读取包内全部条目（限制数量与大小，拒绝越界路径）。
fn read_entries(path: &Path) -> Result<BTreeMap<String, Vec<u8>>> {
    let size = fs::metadata(path)?.len();
    ensure!(size <= MAX_PACKAGE_BYTES, "插件包超过 64 MiB");
    let mut zip = zip::ZipArchive::new(fs::File::open(path)?).context("不是有效的插件包")?;
    ensure!(zip.len() <= MAX_ENTRIES, "插件包文件过多");
    let mut entries = BTreeMap::new();
    let mut total_uncompressed: u64 = 0;
    for index in 0..zip.len() {
        let mut file = zip.by_index(index)?;
        if file.is_dir() {
            continue;
        }
        let name = crate::paths::to_forward_slashes(file.name());
        super::validate_relative(&name)?;
        ensure!(file.size() <= MAX_ENTRY_BYTES, "包内文件过大：{name}");
        let remaining = MAX_UNCOMPRESSED_BYTES.saturating_sub(total_uncompressed);
        let entry_limit = MAX_ENTRY_BYTES.min(remaining);
        let mut bytes = Vec::with_capacity((file.size() as usize).min(64 * 1024));
        (&mut file).take(entry_limit + 1).read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() as u64 <= MAX_ENTRY_BYTES,
            "包内文件过大：{name}"
        );
        total_uncompressed = total_uncompressed
            .checked_add(bytes.len() as u64)
            .context("插件包解压大小溢出")?;
        ensure!(
            total_uncompressed <= MAX_UNCOMPRESSED_BYTES,
            "插件包解压总大小超过上限"
        );
        ensure!(
            entries.insert(name.clone(), bytes).is_none(),
            "包内文件重复：{name}"
        );
    }
    Ok(entries)
}

fn verify_entries(
    entries: &BTreeMap<String, Vec<u8>>,
    policy: &InstallPolicy,
) -> Result<(Manifest, SignatureState)> {
    let checksum_bytes = entries.get(CHECKSUMS).context(
        "缺少 META-INF/checksums.json：这不是 .inkcove-plugin 包（旧版 ZIP 请用“导入 ZIP”）",
    )?;
    let checksums: Checksums = serde_json::from_slice(checksum_bytes).context("校验和清单无效")?;
    ensure!(
        checksums.format == 1,
        "不支持的包格式版本 {}",
        checksums.format
    );
    for (name, bytes) in entries {
        if name.starts_with("META-INF/") {
            continue;
        }
        let expected = checksums
            .files
            .get(name)
            .with_context(|| format!("文件 {name} 不在校验和清单中"))?;
        ensure!(
            sha256_hex(bytes) == *expected,
            "文件 {name} 的校验和不匹配，包可能被篡改"
        );
    }
    for name in checksums.files.keys() {
        ensure!(entries.contains_key(name), "包中缺少文件 {name}");
    }
    let signature = match entries.get(SIGNATURE) {
        None => SignatureState::Unsigned,
        Some(bytes) => {
            let signature: Signature = serde_json::from_slice(bytes).context("签名文件无效")?;
            let key = verifying_key(&signature.public_key)?;
            let raw: [u8; 64] = b64()
                .decode(&signature.signature)
                .context("签名不是有效的 Base64")?
                .try_into()
                .map_err(|_| anyhow::anyhow!("签名长度应为 64 字节"))?;
            key.verify(checksum_bytes, &ed25519_dalek::Signature::from_bytes(&raw))
                .map_err(|_| anyhow::anyhow!("签名验证失败：包可能被篡改或签名伪造"))?;
            let trusted = policy
                .trusted_publishers
                .values()
                .any(|known| *known == signature.public_key);
            if let Some(known) = policy.trusted_publishers.get(&signature.publisher) {
                ensure!(
                    *known == signature.public_key,
                    "发布者 {} 的公钥与受信记录不一致，拒绝安装",
                    signature.publisher
                );
            }
            SignatureState::Signed {
                publisher: signature.publisher,
                public_key: signature.public_key,
                trusted,
            }
        }
    };
    if policy.require_signature
        && !matches!(signature, SignatureState::Signed { trusted: true, .. })
    {
        bail!("当前设置只允许安装受信发布者签名的插件包");
    }
    let manifest_bytes = entries
        .get("manifest.json")
        .context("包根目录缺少 manifest.json")?;
    let text = String::from_utf8_lossy(manifest_bytes);
    let manifest: Manifest = serde_json::from_str(text.trim_start_matches('\u{feff}'))?;
    validate(&manifest)?;
    Ok((manifest, signature))
}

/// 检查包而不安装：校验和、签名、清单与兼容性。
pub fn inspect(path: &Path, policy: &InstallPolicy) -> Result<Inspected> {
    let entries = read_entries(path)?;
    let (manifest, signature) = verify_entries(&entries, policy)?;
    Ok(Inspected {
        manifest,
        signature,
        files: entries
            .keys()
            .filter(|k| !k.starts_with("META-INF/"))
            .count(),
        sha256: sha256_hex(&fs::read(path)?),
    })
}

/// 依赖检查：新插件的依赖都已安装且版本满足；替换已安装插件时，不能破坏依赖它的插件。
pub fn check_dependencies(manifest: &Manifest, installed: &[Installed]) -> Result<()> {
    let mut problems = Vec::new();
    for (dependency, requirement) in &manifest.dependencies {
        match installed.iter().find(|p| p.manifest.id == *dependency) {
            None => problems.push(format!("缺少依赖 {dependency}（需要 {requirement}）")),
            Some(found) if !super::version_satisfies(&found.manifest.version, requirement) => {
                problems.push(format!(
                    "依赖 {dependency} 的版本 {} 不满足 {requirement}",
                    found.manifest.version
                ))
            }
            _ => {}
        }
    }
    for dependent in installed {
        if let Some(requirement) = dependent.manifest.dependencies.get(&manifest.id) {
            if !super::version_satisfies(&manifest.version, requirement) {
                problems.push(format!(
                    "冲突：{} 依赖 {} {requirement}，安装 {} 会破坏它",
                    dependent.manifest.id, manifest.id, manifest.version
                ));
            }
        }
    }
    if problems.is_empty() {
        Ok(())
    } else {
        bail!("{}", problems.join("；"))
    }
}

/// 比较语义化版本（只看数字部分）。
pub fn compare_versions(a: &str, b: &str) -> std::cmp::Ordering {
    let parse = |v: &str| -> Vec<u64> {
        v.trim()
            .trim_start_matches('v')
            .split(['.', '-', '+'])
            .take(3)
            .map(|p| p.parse().unwrap_or(0))
            .collect()
    };
    let (mut x, mut y) = (parse(a), parse(b));
    x.resize(3, 0);
    y.resize(3, 0);
    x.cmp(&y)
}

impl PluginService {
    /// 安装 `.inkcove-plugin`：验证 → 依赖检查 → 备份旧版本 → 原子替换。
    pub fn install_package(
        &self,
        path: &Path,
        policy: &InstallPolicy,
    ) -> Result<(Installed, Inspected)> {
        let entries = read_entries(path)?;
        let (manifest, signature) = verify_entries(&entries, policy)?;
        let installed = self.list()?;
        let others: Vec<Installed> = installed
            .iter()
            .filter(|p| p.manifest.id != manifest.id)
            .cloned()
            .collect();
        if let Some(current) = installed.iter().find(|p| p.manifest.id == manifest.id) {
            if !policy.allow_downgrade
                && compare_versions(&manifest.version, &current.manifest.version)
                    == std::cmp::Ordering::Less
            {
                bail!(
                    "已安装 {} {}，不能安装更旧的 {}（如需回退请使用回滚）",
                    manifest.id,
                    current.manifest.version,
                    manifest.version
                );
            }
        }
        check_dependencies(&manifest, &others)?;
        fs::create_dir_all(self.root())?;
        let staging = self.root().join(format!(".install-{}", manifest.id));
        if staging.exists() {
            fs::remove_dir_all(&staging)?;
        }
        fs::create_dir(&staging)?;
        for (name, bytes) in &entries {
            if name.starts_with("META-INF/") {
                continue;
            }
            let target = safe_join(&staging, name)?;
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::write(target, bytes)?;
        }
        // 保留签名信息，供设置页显示发布者。
        if let Some(signature) = entries.get(SIGNATURE) {
            fs::create_dir_all(staging.join(".mochi-package"))?;
            fs::write(
                staging.join(".mochi-package").join("signature.json"),
                signature,
            )?;
        }
        let checked = read_manifest(&staging)?;
        self.replace_with(&checked.id, &staging)?;
        let directory = self.root().join(&checked.id);
        Ok((
            Installed {
                manifest: checked.clone(),
                directory,
                enabled: true,
            },
            Inspected {
                manifest: checked,
                signature,
                files: entries
                    .keys()
                    .filter(|k| !k.starts_with("META-INF/"))
                    .count(),
                sha256: sha256_hex(&fs::read(path)?),
            },
        ))
    }

    /// 用已准备好的目录替换插件；旧版本移入备份目录。
    pub(super) fn replace_with(&self, id: &str, staging: &Path) -> Result<()> {
        super::validate_id(id)?;
        let target = self.root().join(id);
        if target.exists() {
            let old = read_manifest(&target)
                .ok()
                .map(|m| m.version)
                .filter(|v| super::validate_version(v).is_ok())
                .unwrap_or_else(|| "unknown".into());
            let backup_root = self.root().join(".backup").join(id);
            fs::create_dir_all(&backup_root)?;
            let mut backup =
                backup_root.join(format!("{}-{}", old, crate::paths::random_base36(6)));
            if backup.exists() {
                backup = backup_root.join(format!("{}-{}", old, crate::paths::random_base36(10)));
            }
            fs::rename(&target, &backup)?;
            self.prune_backups(id)?;
        }
        fs::rename(staging, &target)?;
        Ok(())
    }

    fn prune_backups(&self, id: &str) -> Result<()> {
        let mut backups = self.backups(id)?;
        while backups.len() > KEEP_BACKUPS {
            let oldest = backups.remove(0);
            let _ = fs::remove_dir_all(oldest.1);
        }
        Ok(())
    }

    /// 已备份的旧版本 `(版本, 目录)`，从旧到新。
    pub fn backups(&self, id: &str) -> Result<Vec<(String, PathBuf)>> {
        super::validate_id(id)?;
        let dir = self.root().join(".backup").join(id);
        let mut out = Vec::new();
        if dir.exists() {
            for entry in fs::read_dir(&dir)? {
                let entry = entry?;
                if !entry.file_type()?.is_dir() {
                    continue;
                }
                let modified = entry.metadata()?.modified()?;
                let version = read_manifest(&entry.path())
                    .map(|m| m.version)
                    .unwrap_or_default();
                out.push((modified, version, entry.path()));
            }
        }
        out.sort_by_key(|(modified, _, _)| *modified);
        Ok(out.into_iter().map(|(_, v, p)| (v, p)).collect())
    }

    /// 回滚到最近的备份版本；当前版本也会被备份，可以再次回滚回来。
    pub fn rollback(&self, id: &str) -> Result<Manifest> {
        let (_, latest) = self
            .backups(id)?
            .pop()
            .with_context(|| format!("{id} 没有可回滚的旧版本"))?;
        let manifest = read_manifest(&latest)?;
        let installed: Vec<Installed> = self
            .list()?
            .into_iter()
            .filter(|p| p.manifest.id != id)
            .collect();
        check_dependencies(&manifest, &installed)?;
        let staging = self.root().join(format!(".install-{id}"));
        if staging.exists() {
            fs::remove_dir_all(&staging)?;
        }
        fs::rename(&latest, &staging)?;
        self.replace_with(id, &staging)?;
        Ok(manifest)
    }

    /// 已安装插件包的签名信息（从 `.inkcove-plugin` 安装时保存）。
    pub fn installed_signature(&self, id: &str) -> Option<Signature> {
        let path = self
            .root()
            .join(id)
            .join(".mochi-package")
            .join("signature.json");
        serde_json::from_slice(&fs::read(path).ok()?).ok()
    }
}

// ---------------------------------------------------------------- 私有插件仓库

/// 插件仓库索引（`index.json`）。可以放在 HTTPS 服务器、共享盘或 Git 仓库里。
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct RegistryIndex {
    pub schema_version: u32,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub plugins: Vec<RegistryEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RegistryEntry {
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub author: String,
    /// 包地址：相对索引的路径或 HTTPS URL。
    pub package: String,
    pub sha256: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub publisher: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub public_key: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub engines: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub permissions: Vec<String>,
}

/// 一个仓库来源：HTTPS 地址（指向 index.json）或本地目录 / 文件。
#[derive(Debug, Clone)]
pub struct Registry {
    pub source: String,
    pub index: RegistryIndex,
}

fn is_remote(source: &str) -> bool {
    source.starts_with("https://") || source.starts_with("http://")
}

fn local_index_path(source: &str) -> PathBuf {
    let path = PathBuf::from(source);
    if path.extension().is_some_and(|e| e == "json") {
        path
    } else {
        path.join("index.json")
    }
}

fn http_get(url: &str, limit: u64) -> Result<Vec<u8>> {
    ensure!(url.starts_with("https://"), "插件仓库只允许 HTTPS：{url}");
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(std::time::Duration::from_secs(60)))
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .provider(ureq::tls::TlsProvider::NativeTls)
                .build(),
        )
        .build()
        .into();
    let mut response = agent
        .get(url)
        .call()
        .with_context(|| format!("无法访问 {url}"))?;
    let mut bytes = Vec::new();
    response
        .body_mut()
        .as_reader()
        .take(limit + 1)
        .read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= limit, "下载内容过大：{url}");
    Ok(bytes)
}

impl Registry {
    pub fn load(source: &str) -> Result<Self> {
        let bytes = if is_remote(source) {
            http_get(source, 8 * 1024 * 1024)?
        } else {
            fs::read(local_index_path(source))
                .with_context(|| format!("无法读取插件仓库 {source}"))?
        };
        let index: RegistryIndex = serde_json::from_slice(&bytes).context("插件仓库索引无效")?;
        ensure!(
            index.schema_version == 1,
            "不支持的仓库索引版本 {}",
            index.schema_version
        );
        ensure!(index.plugins.len() <= 10_000, "仓库条目过多");
        for entry in &index.plugins {
            super::validate_id(&entry.id)?;
            super::validate_version(&entry.version)?;
            ensure!(
                entry.sha256.len() == 64 && entry.sha256.bytes().all(|b| b.is_ascii_hexdigit()),
                "仓库条目 {} 的 sha256 无效",
                entry.id
            );
            ensure!(
                is_remote(&entry.package) || super::validate_relative(&entry.package).is_ok(),
                "仓库条目 {} 的包地址无效",
                entry.id
            );
        }
        Ok(Self {
            source: source.to_owned(),
            index,
        })
    }

    /// 每个插件的最新条目。
    pub fn latest(&self) -> Vec<&RegistryEntry> {
        let mut best: BTreeMap<&str, &RegistryEntry> = BTreeMap::new();
        for entry in &self.index.plugins {
            match best.get(entry.id.as_str()) {
                Some(current)
                    if compare_versions(&current.version, &entry.version)
                        != std::cmp::Ordering::Less => {}
                _ => {
                    best.insert(&entry.id, entry);
                }
            }
        }
        best.into_values().collect()
    }

    /// 下载并核对 sha256，返回临时包路径。
    pub fn fetch(&self, entry: &RegistryEntry, temp_dir: &Path) -> Result<PathBuf> {
        super::validate_id(&entry.id)?;
        super::validate_version(&entry.version)?;
        let bytes = if is_remote(&entry.package) {
            http_get(&entry.package, MAX_PACKAGE_BYTES)?
        } else if is_remote(&self.source) {
            let base = url::Url::parse(&self.source)?;
            http_get(base.join(&entry.package)?.as_str(), MAX_PACKAGE_BYTES)?
        } else {
            let base = local_index_path(&self.source);
            let dir = base.parent().unwrap_or(Path::new("."));
            fs::read(dir.join(&entry.package))
                .with_context(|| format!("无法读取包 {}", entry.package))?
        };
        ensure!(
            sha256_hex(&bytes) == entry.sha256.to_ascii_lowercase(),
            "{} 的包校验和与仓库索引不一致",
            entry.id
        );
        fs::create_dir_all(temp_dir)?;
        let path = temp_dir.join(format!("{}-{}.{EXTENSION}", entry.id, entry.version));
        fs::write(&path, bytes)?;
        Ok(path)
    }
}

/// 把包发布到本地（或共享盘、Git 工作副本中的）仓库目录：复制包并更新 index.json。
pub fn publish(package: &Path, registry_dir: &Path, registry_name: &str) -> Result<RegistryEntry> {
    let inspected = inspect(package, &InstallPolicy::default())?;
    let m = &inspected.manifest;
    super::validate_id(&m.id)?;
    super::validate_version(&m.version)?;
    fs::create_dir_all(registry_dir.join("packages"))?;
    let file_name = format!("{}-{}.{EXTENSION}", m.id, m.version);
    let relative = format!("packages/{file_name}");
    fs::copy(package, registry_dir.join(&relative))?;
    let index_path = registry_dir.join("index.json");
    let mut index = if index_path.exists() {
        serde_json::from_slice::<RegistryIndex>(&fs::read(&index_path)?)?
    } else {
        RegistryIndex {
            schema_version: 1,
            name: registry_name.to_owned(),
            plugins: Vec::new(),
        }
    };
    let (publisher, public_key) = match &inspected.signature {
        SignatureState::Signed {
            publisher,
            public_key,
            ..
        } => (publisher.clone(), public_key.clone()),
        SignatureState::Unsigned => (String::new(), String::new()),
    };
    let entry = RegistryEntry {
        id: m.id.clone(),
        name: m.name.clone(),
        version: m.version.clone(),
        description: m.description.clone(),
        author: m.author.clone(),
        package: relative,
        sha256: inspected.sha256.clone(),
        publisher,
        public_key,
        engines: m
            .engines
            .as_ref()
            .map(|e| e.mochi.clone())
            .unwrap_or_default(),
        permissions: m.permissions.iter().map(|p| p.wire().to_owned()).collect(),
    };
    index
        .plugins
        .retain(|e| !(e.id == entry.id && e.version == entry.version));
    index.plugins.push(entry.clone());
    index.plugins.sort_by(|a, b| {
        a.id.cmp(&b.id)
            .then(compare_versions(&a.version, &b.version))
    });
    mochi_platform::fs_atomic::write_atomic(&index_path, &serde_json::to_vec_pretty(&index)?)?;
    Ok(entry)
}

/// 已安装插件中有新版本的：`(已安装, 仓库条目, 仓库)`。
pub fn available_updates<'a>(
    installed: &[Installed],
    registries: &'a [Registry],
) -> Vec<(Installed, &'a RegistryEntry, &'a Registry)> {
    let mut out = Vec::new();
    for plugin in installed {
        let mut best: Option<(&RegistryEntry, &Registry)> = None;
        for registry in registries {
            for entry in registry.latest() {
                if entry.id != plugin.manifest.id
                    || compare_versions(&entry.version, &plugin.manifest.version)
                        != std::cmp::Ordering::Greater
                {
                    continue;
                }
                if !entry.engines.is_empty()
                    && !super::version_satisfies(super::HOST_VERSION, &entry.engines)
                {
                    continue;
                }
                if best.is_none_or(|(b, _)| {
                    compare_versions(&entry.version, &b.version) == std::cmp::Ordering::Greater
                }) {
                    best = Some((entry, registry));
                }
            }
        }
        if let Some((entry, registry)) = best {
            out.push((plugin.clone(), entry, registry));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugins::PluginService;

    fn project(root: &Path, id: &str, version: &str, deps: serde_json::Value) -> PathBuf {
        let dir = root.join(format!("src-{id}-{version}"));
        fs::create_dir_all(dir.join("lib")).unwrap();
        fs::write(
            dir.join("manifest.json"),
            serde_json::to_vec(&serde_json::json!({
                "manifestVersion": 3, "id": id, "name": id, "version": version,
                "main": "main.js", "dependencies": deps
            }))
            .unwrap(),
        )
        .unwrap();
        fs::write(
            dir.join("main.js"),
            format!("// {version}\nexports.activate = () => {{}};"),
        )
        .unwrap();
        fs::write(dir.join("lib/util.js"), "module.exports = 1;").unwrap();
        dir
    }

    fn temp() -> crate::test_support::TempWorkspace {
        crate::test_support::TempWorkspace::new("mochi-pkg-")
    }

    #[test]
    fn signed_packages_verify_and_tampering_is_rejected() {
        let root = temp();
        let key = PublisherKey::generate("Example Inc.").unwrap();
        let src = project(&root, "demo.signed", "1.0.0", serde_json::json!({}));
        let out = root.join("demo.mochi-plugin");
        let misplaced_key = src.join("renamed.json");
        fs::write(&misplaced_key, serde_json::to_vec(&key).unwrap()).unwrap();
        assert!(pack(&src, &out, None)
            .unwrap_err()
            .to_string()
            .contains("renamed.json"));
        assert!(!out.exists());
        fs::remove_file(misplaced_key).unwrap();
        let packed = pack(&src, &out, Some(&key)).unwrap();
        assert!(matches!(
            packed.signature,
            SignatureState::Signed { trusted: false, .. }
        ));
        assert_eq!(packed.files, 3);

        let mut policy = InstallPolicy::default();
        policy
            .trusted_publishers
            .insert("Example Inc.".into(), key.public_key.clone());
        assert!(matches!(
            inspect(&out, &policy).unwrap().signature,
            SignatureState::Signed { trusted: true, .. }
        ));
        // 冒用受信发布者名称但公钥不同 → 拒绝。
        let other = PublisherKey {
            publisher: "Example Inc.".into(),
            ..PublisherKey::generate("x").unwrap()
        };
        let forged = root.join("forged.mochi-plugin");
        pack(&src, &forged, Some(&other)).unwrap();
        assert!(inspect(&forged, &policy).is_err());
        // 要求签名时拒绝未签名包。
        let unsigned = root.join("unsigned.mochi-plugin");
        pack(&src, &unsigned, None).unwrap();
        policy.require_signature = true;
        assert!(inspect(&unsigned, &policy).is_err());
        assert!(inspect(&out, &policy).is_ok());

        // 篡改：替换 main.js 内容但保留校验和清单 → 拒绝。
        let tampered = root.join("tampered.mochi-plugin");
        let entries = read_entries(&out).unwrap();
        let mut zip = zip::ZipWriter::new(fs::File::create(&tampered).unwrap());
        for (name, bytes) in &entries {
            zip.start_file(name.as_str(), zip::write::SimpleFileOptions::default())
                .unwrap();
            if name == "main.js" {
                zip.write_all(b"exports.activate = () => { steal(); };")
                    .unwrap();
            } else {
                zip.write_all(bytes).unwrap();
            }
        }
        zip.finish().unwrap();
        let err = inspect(&tampered, &InstallPolicy::default())
            .unwrap_err()
            .to_string();
        assert!(err.contains("校验和不匹配"), "{err}");
    }

    #[test]
    fn install_update_rollback_and_dependency_conflicts() {
        let root = temp();
        let workspace = root.join("ws");
        fs::create_dir_all(&workspace).unwrap();
        let service = PluginService::new(&workspace);
        let policy = InstallPolicy::default();
        let pkg = |id: &str, version: &str, deps: serde_json::Value| {
            let src = project(&root, id, version, deps);
            let out = root.join(format!("{id}-{version}.mochi-plugin"));
            pack(&src, &out, None).unwrap();
            out
        };
        // 缺少依赖 → 拒绝。
        let app_v1 = pkg(
            "demo.app",
            "1.0.0",
            serde_json::json!({"demo.core": "^1.0.0"}),
        );
        assert!(service
            .install_package(&app_v1, &policy)
            .unwrap_err()
            .to_string()
            .contains("缺少依赖"));
        service
            .install_package(&pkg("demo.core", "1.2.0", serde_json::json!({})), &policy)
            .unwrap();
        service.install_package(&app_v1, &policy).unwrap();
        // 升级 core 到 2.0 会破坏 demo.app → 冲突。
        let core_v2 = pkg("demo.core", "2.0.0", serde_json::json!({}));
        let err = service
            .install_package(&core_v2, &policy)
            .unwrap_err()
            .to_string();
        assert!(err.contains("冲突"), "{err}");
        // 兼容升级 → 旧版本进入备份；回滚恢复旧版本，再回滚回到新版本。
        service
            .install_package(&pkg("demo.core", "1.3.0", serde_json::json!({})), &policy)
            .unwrap();
        assert_eq!(service.backups("demo.core").unwrap().len(), 1);
        assert_eq!(service.rollback("demo.core").unwrap().version, "1.2.0");
        assert_eq!(
            read_manifest(&service.root().join("demo.core"))
                .unwrap()
                .version,
            "1.2.0"
        );
        assert_eq!(service.rollback("demo.core").unwrap().version, "1.3.0");
        // 降级需要显式允许。
        let old = pkg("demo.core", "1.1.0", serde_json::json!({}));
        assert!(service.install_package(&old, &policy).is_err());

        // 私有仓库：发布 → 读取 → 发现更新 → 下载校验 → 安装。
        let registry_dir = root.join("registry");
        publish(
            &pkg("demo.core", "1.4.0", serde_json::json!({})),
            &registry_dir,
            "团队仓库",
        )
        .unwrap();
        publish(&old, &registry_dir, "团队仓库").unwrap();
        let registry = Registry::load(registry_dir.to_str().unwrap()).unwrap();
        assert_eq!(registry.index.name, "团队仓库");
        assert_eq!(registry.latest()[0].version, "1.4.0");
        let registries = vec![registry];
        let updates = available_updates(&service.list().unwrap(), &registries);
        assert_eq!(updates.len(), 1);
        assert_eq!(updates[0].1.version, "1.4.0");
        let downloaded = updates[0].2.fetch(updates[0].1, &root.join("tmp")).unwrap();
        service.install_package(&downloaded, &policy).unwrap();
        assert_eq!(
            read_manifest(&service.root().join("demo.core"))
                .unwrap()
                .version,
            "1.4.0"
        );
    }

    #[test]
    fn registry_rejects_traversal_version_in_load_and_fetch() {
        let root = temp();
        let registry_dir = root.join("bad-registry");
        fs::create_dir_all(registry_dir.join("packages")).unwrap();
        let dummy = b"not-a-real-package";
        let sha = sha256_hex(dummy);
        fs::write(registry_dir.join("packages/demo.pkg"), dummy).unwrap();
        let evil_entry = RegistryEntry {
            id: "demo.evil".into(),
            name: "Evil".into(),
            version: "../../evil".into(),
            description: String::new(),
            author: String::new(),
            package: "packages/demo.pkg".into(),
            sha256: sha,
            publisher: String::new(),
            public_key: String::new(),
            engines: String::new(),
            permissions: Vec::new(),
        };
        let index = RegistryIndex {
            schema_version: 1,
            name: "Bad".into(),
            plugins: vec![evil_entry.clone()],
        };
        fs::write(
            registry_dir.join("index.json"),
            serde_json::to_vec_pretty(&index).unwrap(),
        )
        .unwrap();
        assert!(Registry::load(registry_dir.to_str().unwrap()).is_err());

        // 即使直接构造 Registry 并调用 fetch，也必须拒绝 ../../evil 版本号。
        let registry = Registry {
            source: registry_dir.to_str().unwrap().to_owned(),
            index,
        };
        let temp_dir = root.join("dl");
        assert!(registry.fetch(&evil_entry, &temp_dir).is_err());
        assert!(!root.join("evil.inkcove-plugin").exists());
    }
}
