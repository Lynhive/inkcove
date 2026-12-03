//! 校验并安装社区市场下载的资源包，同时维护本地已安装台账与实时状态巡检。
use super::*;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    io::{Cursor, Read},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering as AtomicOrdering},
        LazyLock, Mutex,
    },
};

const LEDGER_REL_PATH: &str = ".mochi/marketplace/installed.json";
const CACHE_REL_DIR: &str = ".mochi/marketplace/.cache";
const MARKET_CONTENT_DIR: &str = "社区市场";

static LEDGER_GATE: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));
static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

fn next_unique_suffix() -> String {
    let seq = TEMP_SEQ.fetch_add(1, AtomicOrdering::Relaxed);
    format!(
        "{}-{}-{seq}",
        std::process::id(),
        crate::jstime::now_millis()
    )
}

fn ledger_path(workspace: &Path) -> PathBuf {
    workspace.join(LEDGER_REL_PATH)
}

pub fn load_installed_ledger(workspace: &Path) -> BTreeMap<String, InstalledRecord> {
    let path = ledger_path(workspace);
    let Ok(raw) = fs::read_to_string(path) else {
        return BTreeMap::new();
    };
    serde_json::from_str(raw.trim_start_matches('\u{feff}')).unwrap_or_default()
}

fn save_installed_record(workspace: &Path, record: &InstalledRecord) -> Result<()> {
    let _guard = LEDGER_GATE.lock().unwrap_or_else(|e| e.into_inner());
    let mut ledger = load_installed_ledger(workspace);
    ledger.insert(package_key(&record.kind, &record.id), record.clone());
    let serialized = format!("{}\n", serde_json::to_string_pretty(&ledger)?);
    crate::files::FileService::new().write_file_safe(ledger_path(workspace), &serialized)?;
    Ok(())
}

/// 巡检工作区中各市场包的真实安装状态（结合本地台账与工作区实时目录/数据库状态）。
pub fn inspect_workspace_status(
    workspace: &Path,
    packages: &[Package],
) -> HashMap<String, PackageStatus> {
    let ledger = load_installed_ledger(workspace);
    let live_plugins: HashMap<String, crate::plugins::Installed> =
        if workspace.join(".mochi/plugins").is_dir() {
            crate::plugins::PluginService::new(workspace)
                .list()
                .unwrap_or_default()
                .into_iter()
                .map(|p| (p.manifest.id.clone(), p))
                .collect()
        } else {
            HashMap::new()
        };
    let templates_root = crate::templates::TemplateService::new(workspace)
        .root()
        .to_path_buf();
    let workflows_dir_exists = workspace.join(".mochi/workflows").is_dir();
    let mut workflow_store: Option<Option<crate::workflows::Store>> = None;

    let mut statuses = HashMap::with_capacity(packages.len());
    for pkg in packages {
        let key = pkg.key();
        let ledger_entry = ledger.get(&key);
        let resolved: Option<InstalledRecord> = match pkg.kind.as_str() {
            "plugin" => live_plugins.get(&pkg.id).map(|live| InstalledRecord {
                id: pkg.id.clone(),
                kind: pkg.kind.clone(),
                version: live.manifest.version.clone(),
                installed_at_ms: ledger_entry.map(|e| e.installed_at_ms).unwrap_or(0),
                target_path: live.directory.clone(),
                record_id: None,
            }),
            "theme" => {
                if let Some(live) = live_plugins.get(&pkg.id) {
                    Some(InstalledRecord {
                        id: pkg.id.clone(),
                        kind: pkg.kind.clone(),
                        version: live.manifest.version.clone(),
                        installed_at_ms: ledger_entry.map(|e| e.installed_at_ms).unwrap_or(0),
                        target_path: live.directory.clone(),
                        record_id: None,
                    })
                } else {
                    ledger_entry
                        .filter(|entry| {
                            !entry
                                .target_path
                                .starts_with(workspace.join(".mochi/plugins"))
                                && entry.target_path.exists()
                        })
                        .cloned()
                }
            }
            "template" => {
                let dir = templates_root.join(&pkg.id);
                if dir.is_dir() {
                    Some(InstalledRecord {
                        id: pkg.id.clone(),
                        kind: pkg.kind.clone(),
                        version: ledger_entry
                            .map(|e| e.version.clone())
                            .unwrap_or_else(|| pkg.version.clone()),
                        installed_at_ms: ledger_entry.map(|e| e.installed_at_ms).unwrap_or(0),
                        target_path: dir,
                        record_id: None,
                    })
                } else {
                    None
                }
            }
            "workflow" => match ledger_entry {
                Some(entry) => {
                    if let Some(rid) = &entry.record_id {
                        if !workflows_dir_exists {
                            None
                        } else {
                            let store = workflow_store.get_or_insert_with(|| {
                                crate::workflows::Store::open(workspace).ok()
                            });
                            if store.as_ref().is_some_and(|s| s.get(rid).is_ok()) {
                                Some(entry.clone())
                            } else {
                                None
                            }
                        }
                    } else if entry.target_path.exists() {
                        Some(entry.clone())
                    } else {
                        None
                    }
                }
                None => None,
            },
            _ => ledger_entry
                .filter(|entry| entry.target_path.exists())
                .cloned(),
        };

        let status = match resolved {
            None => PackageStatus::NotInstalled,
            Some(record) => {
                if compare_versions(&pkg.version, &record.version) == Ordering::Greater {
                    PackageStatus::UpdateAvailable {
                        installed: record,
                        latest_version: pkg.version.clone(),
                    }
                } else {
                    PackageStatus::Installed(record)
                }
            }
        };
        statuses.insert(key, status);
    }
    statuses
}

/// 写任何东西之前先校验所有路径。压缩包绝不会执行安装脚本。
pub fn install_archive(package: &Package, archive: &Path, workspace: &Path) -> Result<PathBuf> {
    install_or_update_archive(package, archive, workspace, false).map(|record| record.target_path)
}

/// 校验并安装或原地更新市场资源包，成功后记录到 `.mochi/marketplace/installed.json`。
pub fn install_or_update_archive(
    package: &Package,
    archive: &Path,
    workspace: &Path,
    allow_update: bool,
) -> Result<InstalledRecord> {
    ensure!(
        workspace.is_dir(),
        "{}",
        mochi_i18n::pick("工作区目录不存在", "Workspace directory does not exist")
    );
    ensure!(
        fs::metadata(archive)?.len() <= MAX_ARCHIVE_BYTES,
        "{}",
        mochi_i18n::pick("ZIP 超出大小限制", "ZIP archive exceeds size limit")
    );
    let bytes = fs::read(archive)?;
    verify_archive(package, &bytes)?;
    let mut zip = validate_zip_bytes(bytes)?;

    let has_plugin_manifest = zip.by_name("manifest.json").is_ok();
    let has_portable_manifest = zip.by_name(crate::transfer::MANIFEST).is_ok();

    let (target_path, record_id) = match package.kind.as_str() {
        "plugin" => (
            install_plugin_zip(package, archive, workspace, &mut zip, allow_update)?,
            None,
        ),
        "theme" if has_plugin_manifest => (
            install_plugin_zip(package, archive, workspace, &mut zip, allow_update)?,
            None,
        ),
        "workflow" => {
            let mut text = String::new();
            zip.by_name("workflow.json")?
                .take(524289)
                .read_to_string(&mut text)?;
            ensure!(
                text.len() <= 524288,
                "{}",
                mochi_i18n::pick(
                    "工作流定义超过 512 KiB 限制",
                    "Workflow definition exceeds 512 KiB limit"
                )
            );
            let store = crate::workflows::Store::open(workspace).map_err(anyhow::Error::msg)?;
            let saved = store.import(&text).map_err(anyhow::Error::msg)?;
            // 不自动启用市场导入工作流的定时执行，等待用户审核后手动开启/批准。
            (workspace.join(".mochi"), Some(saved.definition.id))
        }
        "template" => (
            install_template_zip(package, workspace, &mut zip, allow_update)?,
            None,
        ),
        _ if has_portable_manifest => {
            let portable = inspect_portable_archive(archive, &mut zip)?;
            let target = portable_target_path(workspace, portable.kind);
            portable.install(workspace)?;
            (target, None)
        }
        "document" | "base" | "canvas" | "knowledge-base" | "theme" => (
            extract_content_archive(package, workspace, &mut zip, allow_update)?,
            None,
        ),
        _ => bail!(
            "{}",
            mochi_i18n::pick(
                "此类别暂仅支持下载后导入",
                "This category currently supports manual download and import only"
            )
        ),
    };

    let record = InstalledRecord {
        id: package.id.clone(),
        kind: package.kind.clone(),
        version: package.version.clone(),
        installed_at_ms: crate::jstime::now_millis(),
        target_path,
        record_id,
    };
    save_installed_record(workspace, &record)?;
    Ok(record)
}

/// 下载市场包到 `.mochi/marketplace/.cache` 唯一临时文件，校验并安装/更新后清理临时文件。
pub fn download_and_install(
    package: &Package,
    workspace: &Path,
    allow_update: bool,
) -> Result<InstalledRecord> {
    ensure!(
        workspace.is_dir(),
        "{}",
        mochi_i18n::pick("工作区目录不存在", "Workspace directory does not exist")
    );
    let cache_dir = workspace.join(CACHE_REL_DIR);
    fs::create_dir_all(&cache_dir)?;
    let temp_path = cache_dir.join(format!(
        "{}.{}.{}.part",
        package.asset,
        std::process::id(),
        TEMP_SEQ.fetch_add(1, AtomicOrdering::Relaxed)
            ^ (crate::jstime::now_millis().max(0) as u64)
    ));
    let outcome = (|| -> Result<InstalledRecord> {
        download(package, &temp_path)?;
        install_or_update_archive(package, &temp_path, workspace, allow_update)
    })();
    let _ = fs::remove_file(&temp_path);
    outcome
}

fn validate_zip_bytes(bytes: Vec<u8>) -> Result<zip::ZipArchive<Cursor<Vec<u8>>>> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes))?;
    ensure!(
        zip.len() <= 10000,
        "{}",
        mochi_i18n::pick("ZIP 文件数量过多", "ZIP archive contains too many files")
    );
    let mut names = HashSet::new();
    let mut total = 0u64;
    for i in 0..zip.len() {
        let file = zip.by_index(i)?;
        let name = file.name().trim_end_matches('/');
        ensure!(
            !name.is_empty() && !name.contains(['\\', ':']) && !name.starts_with('/'),
            "{}",
            mochi_i18n::pick("ZIP 路径不安全", "Unsafe path in ZIP archive")
        );
        for part in name.split('/') {
            ensure!(
                !part.is_empty() && part != "." && part != ".." && !part.ends_with(['.', ' ']),
                "{}",
                mochi_i18n::pick("ZIP 路径不安全", "Unsafe path in ZIP archive")
            );
            let stem = part.split('.').next().unwrap_or("").to_ascii_lowercase();
            ensure!(
                ![
                    "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6",
                    "com7", "com8", "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7",
                    "lpt8", "lpt9"
                ]
                .contains(&stem.as_str()),
                "{}",
                mochi_i18n::pick(
                    "ZIP 包含系统保留路径",
                    "ZIP archive contains reserved system path"
                )
            );
        }
        ensure!(
            file.unix_mode()
                .is_none_or(|mode| mode & 0o170000 != 0o120000),
            "{}",
            mochi_i18n::pick(
                "ZIP 不允许符号链接",
                "Symlinks are not allowed in ZIP archives"
            )
        );
        ensure!(
            names.insert(name.to_lowercase()),
            "{}",
            mochi_i18n::pick("ZIP 包含重复路径", "ZIP archive contains duplicate paths")
        );
        total = total
            .checked_add(file.size())
            .context(mochi_i18n::pick("ZIP 大小溢出", "ZIP size overflow"))?;
        ensure!(
            total <= MAX_ARCHIVE_BYTES * 2,
            "{}",
            mochi_i18n::pick("ZIP 解压大小超出限制", "Extracted ZIP size exceeds limit")
        );
    }
    Ok(zip)
}

const MAX_EXTRACTED_BYTES: u64 = MAX_ARCHIVE_BYTES * 2;
const MAX_MANIFEST_BYTES: u64 = 1024 * 1024;

fn copy_entry_bounded(
    entry: &mut impl Read,
    target: &Path,
    total_written: &mut u64,
    max_total: u64,
) -> Result<()> {
    let remaining = max_total.saturating_sub(*total_written);
    let mut output = fs::File::create(target)?;
    let copied = std::io::copy(&mut entry.take(remaining.saturating_add(1)), &mut output)?;
    *total_written = total_written
        .checked_add(copied)
        .context(mochi_i18n::pick("ZIP 大小溢出", "ZIP size overflow"))?;
    ensure!(
        *total_written <= max_total,
        "{}",
        mochi_i18n::pick("ZIP 解压大小超出限制", "Extracted ZIP size exceeds limit")
    );
    Ok(())
}

fn install_plugin_zip(
    package: &Package,
    archive: &Path,
    workspace: &Path,
    zip: &mut zip::ZipArchive<Cursor<Vec<u8>>>,
    allow_update: bool,
) -> Result<PathBuf> {
    let mut manifest_bytes = Vec::new();
    zip.by_name("manifest.json")?
        .take(MAX_MANIFEST_BYTES + 1)
        .read_to_end(&mut manifest_bytes)?;
    ensure!(
        manifest_bytes.len() as u64 <= MAX_MANIFEST_BYTES,
        "{}",
        mochi_i18n::pick("插件清单过大", "Plugin manifest is too large")
    );
    let manifest: crate::plugins::Manifest = serde_json::from_slice(&manifest_bytes)?;
    ensure!(
        manifest.id == package.id && manifest.version == package.version,
        "{}",
        mochi_i18n::pick(
            "插件与市场索引不匹配",
            "Plugin package does not match marketplace index"
        )
    );
    let service = crate::plugins::PluginService::new(workspace);
    if !allow_update {
        ensure!(
            !service.root().join(&manifest.id).exists(),
            "{}", mochi_i18n::pick("插件已安装，请先在插件设置中卸载旧版", "Plugin is already installed; uninstall the existing version in Plugin Settings first")
        );
    }
    let installed = service.install_zip(archive)?;
    let _ = service.set_enabled(&manifest.id, true);
    Ok(installed.directory)
}

fn install_template_zip(
    package: &Package,
    workspace: &Path,
    zip: &mut zip::ZipArchive<Cursor<Vec<u8>>>,
    allow_update: bool,
) -> Result<PathBuf> {
    let root = crate::templates::TemplateService::new(workspace)
        .root()
        .to_path_buf();
    fs::create_dir_all(&root)?;
    let destination = root.join(&package.id);
    if !allow_update {
        ensure!(
            !destination.exists(),
            "{}",
            mochi_i18n::pick(
                "模版已安装，请先移除旧版",
                "Template is already installed; remove the existing version first"
            )
        );
    }
    let suffix = next_unique_suffix();
    let staging = root.join(format!(".market-{}-{suffix}", package.id));
    fs::create_dir(&staging).context(mochi_i18n::pick(
        "此模版安装任务已存在",
        "Template installation is already in progress",
    ))?;
    let result = (|| -> Result<()> {
        let mut count = 0;
        let mut total_written: u64 = 0;
        for i in 0..zip.len() {
            let mut entry = zip.by_index(i)?;
            let name = entry.name().to_owned();
            if entry.is_dir() || name == "marketplace.json" {
                continue;
            }
            // TemplateService 只读一层分组；资源文件可以嵌套。
            if !name.contains('/')
                && matches!(
                    Path::new(&name).extension().and_then(|s| s.to_str()),
                    Some("md" | "mc" | "txt")
                )
            {
                count += 1;
            }
            let target = staging.join(&name);
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)?;
            }
            copy_entry_bounded(&mut entry, &target, &mut total_written, MAX_EXTRACTED_BYTES)?;
        }
        ensure!(
            count > 0,
            "{}",
            mochi_i18n::pick(
                "模版 ZIP 根目录没有 md、mc 或 txt 文件",
                "Template ZIP root contains no .md, .mc, or .txt files"
            )
        );
        commit_staged_dir(
            &root,
            &package.id,
            &suffix,
            &staging,
            &destination,
            allow_update,
        )
    })();
    if result.is_err() {
        let _ = fs::remove_dir_all(&staging);
    }
    result?;
    Ok(destination)
}

fn commit_staged_dir(
    parent_root: &Path,
    id: &str,
    suffix: &str,
    staging: &Path,
    destination: &Path,
    allow_update: bool,
) -> Result<()> {
    if destination.exists() {
        ensure!(
            allow_update,
            "{}",
            mochi_i18n::pick("目标目录已存在", "Target directory already exists")
        );
        let backup = parent_root.join(format!(".market-bak-{id}-{suffix}"));
        if backup.exists() {
            let _ = fs::remove_dir_all(&backup);
        }
        fs::rename(destination, &backup)?;
        if let Err(error) = fs::rename(staging, destination) {
            let _ = fs::rename(&backup, destination);
            return Err(error.into());
        }
        let _ = fs::remove_dir_all(&backup);
    } else {
        fs::rename(staging, destination)?;
    }
    Ok(())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PortableManifestWire {
    format: String,
    version: u32,
    kind: crate::transfer::Kind,
    name: String,
    entry: String,
}

fn inspect_portable_archive(
    archive: &Path,
    zip: &mut zip::ZipArchive<Cursor<Vec<u8>>>,
) -> Result<crate::transfer::Package> {
    if let Some(pkg) = crate::transfer::inspect(archive)? {
        return Ok(pkg);
    }
    let mut manifest_raw = String::new();
    zip.by_name(crate::transfer::MANIFEST)?
        .take(4097)
        .read_to_string(&mut manifest_raw)?;
    ensure!(
        manifest_raw.len() <= 4096,
        "{}",
        mochi_i18n::pick(
            "Inkcove 包清单过大",
            "Inkcove package manifest is too large"
        )
    );
    let manifest: PortableManifestWire =
        serde_json::from_str(&manifest_raw).context(mochi_i18n::pick(
            "Inkcove 包清单格式不支持",
            "Unsupported Inkcove package manifest format",
        ))?;
    ensure!(
        manifest.format == "mochi-package" && manifest.version == 1,
        "{}",
        mochi_i18n::pick(
            "不支持的 Inkcove 包格式或版本",
            "Unsupported Inkcove package format or version"
        )
    );
    let expected_entry = match manifest.kind {
        crate::transfer::Kind::Workflow => "workflow.json",
        crate::transfer::Kind::Agent => "agent.md",
        crate::transfer::Kind::DesktopCards => "desktop-cards.json",
    };
    ensure!(
        manifest.entry == expected_entry,
        "{}",
        mochi_i18n::pick(
            "包类型与内容文件不匹配",
            "Package type does not match content entry"
        )
    );
    let mut content = String::new();
    zip.by_name(&manifest.entry)?
        .take(512 * 1024 + 1)
        .read_to_string(&mut content)?;
    ensure!(
        content.len() <= 512 * 1024,
        "{}",
        mochi_i18n::pick(
            "包解压内容超过限制",
            "Extracted package content exceeds size limit"
        )
    );
    let pkg = crate::transfer::Package {
        kind: manifest.kind,
        name: manifest.name,
        content,
    };
    pkg.validate()?;
    Ok(pkg)
}

fn portable_target_path(workspace: &Path, kind: crate::transfer::Kind) -> PathBuf {
    match kind {
        crate::transfer::Kind::DesktopCards => workspace
            .join(".mochi")
            .join(crate::desktop_cards::DESKTOP_CARDS_FILE_NAME),
        crate::transfer::Kind::Agent => crate::ai::agent_config::AgentConfigService::new(workspace)
            .root()
            .join("Agents"),
        crate::transfer::Kind::Workflow => workspace.join(".mochi"),
    }
}

fn safe_content_dir_name(title: &str, fallback_id: &str) -> String {
    let cleaned: String = title
        .trim()
        .chars()
        .map(|c| {
            if c.is_control() || "<>:\"/\\|?*".contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    let trimmed = cleaned.trim_matches([' ', '.']);
    let truncated: String = crate::text_util::truncate_chars(trimmed, 60).to_owned();
    let candidate = truncated.trim_matches([' ', '.']);
    let lower = candidate.to_ascii_lowercase();
    if candidate.is_empty()
        || matches!(
            lower.as_str(),
            "con"
                | "prn"
                | "aux"
                | "nul"
                | "com1"
                | "com2"
                | "com3"
                | "com4"
                | "com5"
                | "com6"
                | "com7"
                | "com8"
                | "com9"
                | "lpt1"
                | "lpt2"
                | "lpt3"
                | "lpt4"
                | "lpt5"
                | "lpt6"
                | "lpt7"
                | "lpt8"
                | "lpt9"
        )
    {
        fallback_id.to_owned()
    } else {
        candidate.to_owned()
    }
}

fn extract_content_archive(
    package: &Package,
    workspace: &Path,
    zip: &mut zip::ZipArchive<Cursor<Vec<u8>>>,
    allow_update: bool,
) -> Result<PathBuf> {
    let market_root = workspace.join(MARKET_CONTENT_DIR);
    fs::create_dir_all(&market_root)?;
    let base_name = safe_content_dir_name(&package.title, &package.id);
    let destination = if allow_update {
        load_installed_ledger(workspace)
            .get(&package.key())
            .and_then(|entry| {
                let rel = entry.target_path.strip_prefix(&market_root).ok()?;
                let top = rel.components().next()?;
                Some(market_root.join(top))
            })
            .unwrap_or_else(|| market_root.join(&base_name))
    } else {
        let mut candidate = market_root.join(&base_name);
        let mut idx = 2usize;
        while candidate.exists() {
            candidate = market_root.join(format!("{base_name}-{idx}"));
            idx += 1;
        }
        candidate
    };

    let suffix = next_unique_suffix();
    let staging = market_root.join(format!(".market-content-{}-{suffix}", package.id));
    fs::create_dir(&staging).context(mochi_i18n::pick(
        "内容包安装暂存目录已存在",
        "Content package staging directory already exists",
    ))?;
    let mut extracted_files = Vec::new();
    let result = (|| -> Result<()> {
        let mut total_written: u64 = 0;
        for i in 0..zip.len() {
            let mut entry = zip.by_index(i)?;
            let name = entry.name().to_owned();
            if entry.is_dir() || name == "marketplace.json" {
                continue;
            }
            let rel_path = PathBuf::from(&name);
            let target = staging.join(&rel_path);
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)?;
            }
            copy_entry_bounded(&mut entry, &target, &mut total_written, MAX_EXTRACTED_BYTES)?;
            extracted_files.push(rel_path);
        }
        ensure!(
            !extracted_files.is_empty(),
            "{}",
            mochi_i18n::pick(
                "资源包中没有可提取的内容文件",
                "Resource package contains no extractable content files"
            )
        );
        commit_staged_dir(
            &market_root,
            &package.id,
            &suffix,
            &staging,
            &destination,
            allow_update,
        )
    })();
    if result.is_err() {
        let _ = fs::remove_dir_all(&staging);
    }
    result?;

    if extracted_files.len() == 1 {
        Ok(destination.join(&extracted_files[0]))
    } else {
        Ok(destination)
    }
}
