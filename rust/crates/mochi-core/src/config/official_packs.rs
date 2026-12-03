//! 官方插件安装状态与应用能力查询。
//!
//! AI、日程随主程序提供；自动化、番茄钟、桌面卡片按需安装，伙伴保留历史身份。
//! [`InstalledPacks::is_installed`] 只查询插件安装状态，
//! [`InstalledPacks::supports`] 同时包含主程序能力。卸载插件保留工作区业务数据。

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{self, Read, Seek};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::settings::SettingsService;

pub const INSTALLED_PACKS_KEY: &str = "app.officialPacks.installed";

static TEST_ASSUME_ALL_WHEN_UNSET: AtomicBool = AtomicBool::new(false);

/// 仅供测试套间开启兼容回退：当测试未显式写入 [`INSTALLED_PACKS_KEY`] 时视为全模块可用；
/// 一旦测试写入 `"[]"` 或任意列表，则严格按显式配置生效。生产二进制永不置位该开关。
pub fn set_test_assume_all_when_unset(enabled: bool) {
    if cfg!(debug_assertions) {
        TEST_ASSUME_ALL_WHEN_UNSET.store(enabled, Ordering::Relaxed);
    }
}

/// 保留主线功能的历史 ID，同时标识可独立安装的官方插件。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum OfficialPackId {
    MochiAi,
    Peers,
    Agenda,
    DesktopCards,
    Automations,
    Pomodoro,
}

impl OfficialPackId {
    /// Known identities include packs kept for compatibility with existing workspace data.
    pub const ALL: [Self; 6] = [
        Self::MochiAi,
        Self::Peers,
        Self::Agenda,
        Self::DesktopCards,
        Self::Automations,
        Self::Pomodoro,
    ];

    /// 官方插件身份；伙伴保留到后续版本开放。
    pub const PLUGINS: [Self; 4] = [
        Self::Automations,
        Self::Pomodoro,
        Self::DesktopCards,
        Self::Peers,
    ];

    /// Packs offered and enabled by this application release.
    pub const AVAILABLE: [Self; 3] = [Self::Automations, Self::Pomodoro, Self::DesktopCards];

    pub const fn is_available(self) -> bool {
        matches!(
            self,
            Self::Automations | Self::Pomodoro | Self::DesktopCards
        )
    }

    pub const fn is_mainline(self) -> bool {
        matches!(self, Self::MochiAi | Self::Agenda)
    }

    pub const fn bit(self) -> u8 {
        match self {
            Self::MochiAi => 1 << 0,
            Self::Peers => 1 << 1,
            Self::Agenda => 1 << 2,
            Self::DesktopCards => 1 << 3,
            Self::Automations => 1 << 4,
            Self::Pomodoro => 1 << 5,
        }
    }

    pub const fn id(self) -> &'static str {
        match self {
            Self::MochiAi => "mochi-ai",
            Self::Peers => "peers",
            Self::Agenda => "agenda",
            Self::DesktopCards => "desktop-cards",
            Self::Automations => "automations",
            Self::Pomodoro => "pomodoro",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        match id.trim() {
            "mochi-ai" | "inkcove-ai" | "ai" => Some(Self::MochiAi),
            "peers" | "companion" => Some(Self::Peers),
            "agenda" | "schedule" => Some(Self::Agenda),
            "desktop-cards" | "desktop" => Some(Self::DesktopCards),
            "automations" | "workflows" => Some(Self::Automations),
            "pomodoro" => Some(Self::Pomodoro),
            _ => None,
        }
    }

    pub const fn title_key(self) -> &'static str {
        match self {
            Self::MochiAi => "settings.official_packs.mochi_ai.title",
            Self::Peers => "settings.official_packs.peers.title",
            Self::Agenda => "settings.official_packs.agenda.title",
            Self::DesktopCards => "settings.official_packs.desktop_cards.title",
            Self::Automations => "settings.official_packs.automations.title",
            Self::Pomodoro => "settings.official_packs.pomodoro.title",
        }
    }

    pub const fn summary_key(self) -> &'static str {
        match self {
            Self::MochiAi => "settings.official_packs.mochi_ai.summary",
            Self::Peers => "settings.official_packs.peers.summary",
            Self::Agenda => "settings.official_packs.agenda.summary",
            Self::DesktopCards => "settings.official_packs.desktop_cards.summary",
            Self::Automations => "settings.official_packs.automations.summary",
            Self::Pomodoro => "settings.official_packs.pomodoro.summary",
        }
    }

    pub const fn icon_name(self) -> &'static str {
        match self {
            Self::MochiAi => "Bot",
            Self::Peers => "MessageSquare",
            Self::Agenda => "CalendarDays",
            Self::DesktopCards => "LayoutGrid",
            Self::Automations => "GitBranch",
            Self::Pomodoro => "Timer",
        }
    }

    pub const fn companion_binaries(self) -> &'static [&'static str] {
        match self {
            Self::MochiAi => &["inkcove-mcp.exe"],
            Self::Automations => &["inkcove-workflow.exe"],
            Self::Peers | Self::Agenda | Self::DesktopCards | Self::Pomodoro => &[],
        }
    }

    pub const fn payload_binaries(self) -> &'static [&'static str] {
        match self {
            Self::Automations => &["inkcove-workflow.exe"],
            Self::MochiAi | Self::Peers | Self::Agenda | Self::DesktopCards | Self::Pomodoro => &[],
        }
    }

    pub fn archive_file_name(self) -> String {
        format!("inkcove-pack-{}.zip", self.id())
    }
}

/// 1 字节位集表示当前已安装的官方功能模块集合。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct InstalledPacks(u8);

impl InstalledPacks {
    pub const EMPTY: Self = Self(0);
    pub const ALL: Self = Self(
        OfficialPackId::DesktopCards.bit()
            | OfficialPackId::Automations.bit()
            | OfficialPackId::Pomodoro.bit(),
    );

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// 兼容旧入口的能力查询；插件管理应使用 [`Self::is_installed`]。
    pub const fn contains(self, pack: OfficialPackId) -> bool {
        self.supports(pack)
    }

    /// 可用业务能力；主线功能无需插件安装记录。
    pub const fn supports(self, pack: OfficialPackId) -> bool {
        pack.is_mainline() || self.is_installed(pack)
    }

    /// 严格查询插件成员，主线功能和暂缓的伙伴始终返回 false。
    pub const fn is_installed(self, pack: OfficialPackId) -> bool {
        pack.is_available() && (self.0 & pack.bit()) != 0
    }

    pub fn insert(&mut self, pack: OfficialPackId) {
        if pack.is_available() {
            self.0 |= pack.bit();
        }
    }

    pub fn remove(&mut self, pack: OfficialPackId) {
        self.0 &= !pack.bit();
    }

    /// 主线 AI 始终允许配置模型提供商。
    pub const fn needs_llm_providers(self) -> bool {
        self.supports(OfficialPackId::MochiAi)
    }

    pub fn ids(self) -> Vec<&'static str> {
        OfficialPackId::AVAILABLE
            .into_iter()
            .filter(|p| self.is_installed(*p))
            .map(OfficialPackId::id)
            .collect()
    }
}

/// 解析插件安装设置；历史主线 ID 和暂缓插件不成为已安装插件。
pub fn parse_installed_packs(raw: Option<&str>) -> InstalledPacks {
    let Some(raw) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return InstalledPacks::EMPTY;
    };
    let Ok(items) = serde_json::from_str::<Vec<String>>(raw) else {
        return InstalledPacks::EMPTY;
    };
    let mut out = InstalledPacks::EMPTY;
    for id in items {
        if let Some(pack) = OfficialPackId::from_id(&id) {
            out.insert(pack);
        }
    }
    out
}

/// 读取当前应用的已安装官方扩展集合。
///
/// 未配置时返回 [`InstalledPacks::EMPTY`]；AI 和日程仍由能力查询提供。
/// 验证失败只隐藏运行能力，保留已选设置以供启动修复或显式重新安装。
pub fn read_installed_packs(settings: &SettingsService) -> InstalledPacks {
    let raw = settings.get(INSTALLED_PACKS_KEY);
    let requested = parse_installed_packs(raw.as_deref());
    let mut verified = InstalledPacks::EMPTY;
    for pack in OfficialPackId::AVAILABLE {
        if requested.is_installed(pack) && validate_pack_installation(pack).is_ok() {
            verified.insert(pack);
        }
    }
    verified
}

/// 启动时一次性修复已选插件的版本升级，运行期查询不负责解包。
/// 旧 receipt 与清单只证明此前的安装选择；执行内容始终来自当前受信目录清单与 ZIP。
pub fn reconcile_official_pack_installations(settings: &SettingsService) -> Result<InstalledPacks> {
    let selected = parse_installed_packs(settings.get(INSTALLED_PACKS_KEY).as_deref());
    if selected.is_empty() || builtin_pack_mode() {
        return Ok(read_installed_packs(settings));
    }
    let mut errors = Vec::new();
    for pack in OfficialPackId::AVAILABLE {
        if !selected.is_installed(pack) || validate_pack_installation(pack).is_ok() {
            continue;
        }
        let repair = (|| -> Result<()> {
            let entry = trusted_catalog_entry(pack)?;
            validate_upgrade_selection(pack, &pack_install_dir(pack), &entry)?;
            let archive = locate_local_pack_archive(pack).context("升级所需的功能包文件缺失")?;
            let _transaction = acquire_pack_transaction()?;
            extract_pack_archive_locked(pack, &archive)?;
            validate_pack_installation(pack)
        })();
        if let Err(error) = repair {
            errors.push(format!("{}: {error:#}", pack.id()));
        }
    }
    let installed = read_installed_packs(settings);
    ensure!(errors.is_empty(), "功能包升级未完成：{}", errors.join("；"));
    Ok(installed)
}

fn release_version(value: &str) -> Option<[u32; 3]> {
    let parts: Vec<_> = value.split('.').collect();
    if parts.len() != 3
        || parts.iter().any(|part| {
            part.is_empty()
                || (part.len() > 1 && part.starts_with('0'))
                || !part.bytes().all(|byte| byte.is_ascii_digit())
        })
    {
        return None;
    }
    Some([
        parts[0].parse().ok()?,
        parts[1].parse().ok()?,
        parts[2].parse().ok()?,
    ])
}

fn validate_upgrade_selection(
    pack: OfficialPackId,
    directory: &Path,
    current: &CatalogEntry,
) -> Result<()> {
    ensure_no_links(directory)?;
    let receipt_path = directory.join("installed.json");
    let manifest_path = directory.join("manifest.json");
    for path in [&receipt_path, &manifest_path] {
        ensure_no_links(path)?;
        ensure!(fs::metadata(path)?.len() <= 64 * 1024, "旧安装记录过大");
    }
    let receipt: InstallReceipt = serde_json::from_slice(&fs::read(receipt_path)?)?;
    let manifest: PackManifest = serde_json::from_slice(strip_utf8_bom(&fs::read(manifest_path)?))?;
    ensure!(
        receipt.id == pack.id()
            && manifest.id == receipt.id
            && manifest.version == receipt.version
            && valid_hash(&receipt.archive_sha256)
            && receipt.archive_sha256.bytes().any(|byte| byte != b'0'),
        "旧安装记录身份、版本或校验值无效"
    );
    let previous_version = release_version(&receipt.version).context("旧安装版本无效")?;
    let current_version = release_version(&current.version).context("当前功能包版本无效")?;
    let binaries: Vec<&str> = manifest.binaries.iter().map(String::as_str).collect();
    let legacy_cards =
        pack == OfficialPackId::DesktopCards && binaries == ["inkcove_surface_pack.dll"];
    ensure!(
        (previous_version < current_version
            || (previous_version == current_version && legacy_cards))
            && !receipt.archive_sha256.eq_ignore_ascii_case(&current.sha256)
            && (legacy_cards || binaries == pack.payload_binaries()),
        "此安装不符合功能包升级条件"
    );
    let mut actual = BTreeSet::new();
    directory_files(directory, directory, &mut actual)?;
    let mut expected = BTreeSet::from(["manifest.json".to_owned(), "installed.json".to_owned()]);
    for binary in binaries {
        expected.insert(binary.to_owned());
        ensure!(
            fs::metadata(directory.join(binary))?.len() > 0,
            "旧功能包组件为空"
        );
    }
    ensure!(actual == expected, "旧功能包文件集合无效");
    Ok(())
}

/// 供应用与工具注册表使用的运行期读取入口：
/// - 生产环境未配置时返回 [`InstalledPacks::EMPTY`]，主线能力仍可用；
/// - 显式写入 `"[]"` 或具体扩展列表时，无论生产还是测试均严格按配置裁剪；
/// - 仅在历史单元测试未显式配置 [`INSTALLED_PACKS_KEY`] 时回退为全量，以兼容存量功能测试。
pub fn read_installed_packs_for_runtime(settings: &SettingsService) -> InstalledPacks {
    if cfg!(test) || (cfg!(debug_assertions) && TEST_ASSUME_ALL_WHEN_UNSET.load(Ordering::Relaxed))
    {
        return settings
            .get(INSTALLED_PACKS_KEY)
            .map(|raw| parse_installed_packs(Some(&raw)))
            .unwrap_or(InstalledPacks::ALL);
    }
    if cfg!(debug_assertions)
        && settings.get(INSTALLED_PACKS_KEY).is_none()
        && std::env::var_os("INKCOVE_ASSUME_ALL_PACKS_FOR_TESTS").is_some()
    {
        return InstalledPacks::ALL;
    }
    read_installed_packs(settings)
}

/// 持久化更新已安装的官方扩展集合。
pub fn write_installed_packs(settings: &SettingsService, packs: InstalledPacks) {
    let json = serde_json::to_string(&packs.ids()).unwrap_or_else(|_| "[]".to_owned());
    settings.set(INSTALLED_PACKS_KEY, &json);
    let _ = settings.flush();
}

/// 返回官方扩展运行时文件的根目录。支持通过 `INKCOVE_EXTENSIONS_DIR` 在测试中重定向。
pub fn extensions_root() -> PathBuf {
    #[cfg(debug_assertions)]
    if let Some((_, root)) = DEVELOPMENT_DIRECTORIES.with(|value| value.borrow().clone()) {
        return root;
    }
    if let Some(override_dir) = std::env::var_os("INKCOVE_EXTENSIONS_DIR") {
        return PathBuf::from(override_dir);
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        return PathBuf::from(local).join("Inkcove").join("extensions");
    }
    std::env::temp_dir().join("Inkcove").join("extensions")
}

pub fn pack_install_dir(pack: OfficialPackId) -> PathBuf {
    extensions_root().join(pack.id())
}

/// 查找某个官方扩展附带的伴生二进制（如 `inkcove-workflow.exe` 或 `inkcove-mcp.exe`）。
pub fn resolve_companion_binary(pack: OfficialPackId, binary_name: &str) -> Option<PathBuf> {
    if pack == OfficialPackId::MochiAi {
        return resolve_mainline_companion_binary(binary_name);
    }
    if !pack.companion_binaries().contains(&binary_name) {
        return None;
    }
    if builtin_pack_mode() {
        return builtin_companion(binary_name);
    }
    validate_pack_installation(pack).ok()?;
    let installed = pack_install_dir(pack).join(binary_name);
    installed.canonicalize().ok()
}

/// 主线 MCP 只从应用安装目录解析，不能使用工作区或旧插件目录中的同名文件。
pub fn resolve_mainline_companion_binary(binary_name: &str) -> Option<PathBuf> {
    if binary_name != "inkcove-mcp.exe" {
        return None;
    }
    builtin_companion(binary_name)
}

/// 查找本地缓存或随发行包附带的官方扩展包归档（`inkcove-pack-<id>.zip`）。
pub fn locate_local_pack_archive(pack: OfficialPackId) -> Option<PathBuf> {
    if !pack.is_available() {
        return None;
    }
    let file_name = pack.archive_file_name();
    #[cfg(debug_assertions)]
    if let Some((catalog, _)) = DEVELOPMENT_DIRECTORIES.with(|value| value.borrow().clone()) {
        let candidate = catalog.join(&file_name);
        return candidate.is_file().then_some(candidate);
    }
    if let Some(cache_dir) = std::env::var_os("INKCOVE_PACK_CACHE_DIR") {
        let candidate = PathBuf::from(cache_dir).join(&file_name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            for candidate in [
                parent.join("official-packs").join(&file_name),
                parent.join(&file_name),
            ] {
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let cached = PathBuf::from(local)
            .join("Inkcove")
            .join("pack-cache")
            .join(&file_name);
        if cached.is_file() {
            return Some(cached);
        }
    }
    None
}

fn validate_relative_zip_path(raw: &str) -> Result<PathBuf> {
    ensure!(
        raw.len() <= 1024
            && raw.split('/').count() <= 32
            && !raw.contains(['\\', ':'])
            && !raw.starts_with('/'),
        "扩展包路径无效：{raw}"
    );
    let path = Path::new(raw);
    ensure!(!path.is_absolute(), "拒绝解压绝对路径条目：{raw}");
    let mut clean = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::Normal(part) => clean.push(part),
            Component::CurDir => {}
            _ => bail!("拒绝越界压缩包路径：{raw}"),
        }
    }
    ensure!(!clean.as_os_str().is_empty(), "压缩包条目路径为空");
    Ok(clean)
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CatalogEntry {
    id: String,
    version: String,
    archive: String,
    size_bytes: u64,
    sha256: String,
    files: BTreeMap<String, String>,
}

#[derive(Deserialize)]
struct PackCatalog {
    version: String,
    packs: Vec<CatalogEntry>,
}

#[derive(Deserialize)]
struct PackManifest {
    id: String,
    version: String,
    binaries: Vec<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct InstallReceipt {
    id: String,
    version: String,
    archive_sha256: String,
}

#[cfg(debug_assertions)]
thread_local! {
    static DEVELOPMENT_DIRECTORIES: std::cell::RefCell<Option<(PathBuf, PathBuf)>> = const { std::cell::RefCell::new(None) };
}

/// Explicit, thread-scoped development/test sources. Release builds cannot redirect the trust root.
#[cfg(debug_assertions)]
pub struct DevelopmentPackDirectories {
    previous: Option<(PathBuf, PathBuf)>,
    _thread: std::marker::PhantomData<std::rc::Rc<()>>,
}

#[cfg(debug_assertions)]
impl Drop for DevelopmentPackDirectories {
    fn drop(&mut self) {
        DEVELOPMENT_DIRECTORIES.with(|value| *value.borrow_mut() = self.previous.take());
    }
}

#[cfg(debug_assertions)]
pub fn use_development_pack_directories(
    catalog_directory: PathBuf,
    install_root: PathBuf,
) -> DevelopmentPackDirectories {
    let previous = DEVELOPMENT_DIRECTORIES.with(|value| {
        value
            .borrow_mut()
            .replace((catalog_directory, install_root))
    });
    DevelopmentPackDirectories {
        previous,
        _thread: std::marker::PhantomData,
    }
}

fn builtin_pack_mode() -> bool {
    crate::distribution::is_store()
        || (cfg!(debug_assertions)
            && std::env::var("INKCOVE_DEV_BUILTIN_PACKS").as_deref() == Ok("1"))
}

fn builtin_companion(name: &str) -> Option<PathBuf> {
    companion_next_to_executable(&std::env::current_exe().ok()?, name)
}

fn companion_next_to_executable(executable: &Path, name: &str) -> Option<PathBuf> {
    let path = executable.parent()?.join(name);
    ensure_no_links(&path).ok()?;
    fs::metadata(&path)
        .ok()
        .filter(|meta| meta.is_file() && meta.len() > 0)?;
    path.canonicalize().ok()
}

fn trusted_catalog_entry(pack: OfficialPackId) -> Result<CatalogEntry> {
    ensure!(pack.is_available(), "当前版本未提供此功能包");
    #[cfg(debug_assertions)]
    let development = DEVELOPMENT_DIRECTORIES.with(|value| value.borrow().clone());
    #[cfg(debug_assertions)]
    let directory = development
        .map(|(catalog, _)| catalog)
        .or_else(|| std::env::var_os("INKCOVE_PACK_CACHE_DIR").map(PathBuf::from));
    #[cfg(not(debug_assertions))]
    let directory: Option<PathBuf> = None;
    let directory = match directory {
        Some(directory) => directory,
        None => std::env::current_exe()?
            .parent()
            .context("找不到应用安装目录")?
            .join("official-packs"),
    };
    let path = directory.join("packs-manifest.json");
    ensure_no_links(&path)?;
    ensure!(
        fs::metadata(&path)
            .context("功能包目录清单缺失，请重新安装当前版本应用")?
            .len()
            <= 2 * 1024 * 1024,
        "功能包目录清单过大"
    );
    let bytes = fs::read(&path).context("功能包目录清单缺失，请重新安装当前版本应用")?;
    let catalog: PackCatalog = serde_json::from_slice(strip_utf8_bom(&bytes))?;
    ensure!(
        catalog.version == env!("CARGO_PKG_VERSION"),
        "功能包与应用版本不一致，请重新安装当前版本应用"
    );
    let mut entries = catalog
        .packs
        .into_iter()
        .filter(|entry| entry.id == pack.id());
    let entry = entries.next().context("功能包不在当前版本目录清单中")?;
    ensure!(entries.next().is_none(), "功能包目录清单包含重复条目");
    ensure!(
        entry.version == catalog.version && entry.archive == pack.archive_file_name(),
        "功能包目录清单版本或文件名无效"
    );
    ensure!(
        valid_hash(&entry.sha256) && entry.size_bytes > 0 && entry.size_bytes <= 1024 * 1024 * 1024,
        "功能包目录清单校验值无效"
    );
    ensure!(
        entry.files.contains_key("manifest.json") && entry.files.len() <= 10_000,
        "功能包文件清单无效"
    );
    let mut names = BTreeSet::new();
    for (path, hash) in &entry.files {
        validate_relative_zip_path(path)?;
        ensure!(
            !path.eq_ignore_ascii_case("installed.json")
                && !path
                    .rsplit('/')
                    .next()
                    .is_some_and(|name| name.eq_ignore_ascii_case("inkcove_surface_pack.dll"))
                && valid_hash(hash)
                && names.insert(path.to_ascii_lowercase()),
            "功能包文件清单包含保留或重复路径"
        );
    }
    for binary in pack.payload_binaries() {
        ensure!(
            entry.files.contains_key(*binary),
            "功能包缺少必要文件：{binary}"
        );
    }
    if pack.payload_binaries().is_empty() {
        ensure!(entry.files.len() == 1, "此功能包只接受清单文件");
    }
    Ok(entry)
}

fn strip_utf8_bom(bytes: &[u8]) -> &[u8] {
    bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes)
}

fn valid_hash(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn file_hash(path: &Path) -> Result<String> {
    hash_reader(&mut File::open(path)?)
}

fn hash_reader(reader: &mut impl Read) -> Result<String> {
    let mut hash = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let size = reader.read(&mut buffer)?;
        if size == 0 {
            break;
        }
        hash.update(&buffer[..size]);
    }
    Ok(format!("{:x}", hash.finalize()))
}

pub fn native_surface_file_sha256(path: &Path) -> Result<String> {
    ensure_no_links(path)?;
    file_hash(path)
}

fn ensure_no_links(path: &Path) -> Result<()> {
    for ancestor in path.ancestors() {
        if ancestor.as_os_str().is_empty() {
            continue;
        }
        let metadata = match fs::symlink_metadata(ancestor) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error).context("无法检查功能包路径"),
        };
        ensure!(
            !crate::paths::is_link_or_junction(&metadata),
            "功能包路径不能包含链接或重解析点：{}",
            ancestor.display()
        );
    }
    Ok(())
}

fn directory_files(directory: &Path, base: &Path, found: &mut BTreeSet<String>) -> Result<()> {
    ensure_no_links(directory)?;
    ensure!(
        directory.strip_prefix(base)?.components().count() <= 32,
        "功能包目录层级过深"
    );
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let path = entry.path();
        ensure_no_links(&path)?;
        if entry.file_type()?.is_dir() {
            directory_files(&path, base, found)?;
        } else {
            ensure!(entry.file_type()?.is_file(), "功能包包含特殊文件");
            let relative = crate::paths::to_forward_slashes(
                path.strip_prefix(base)?
                    .to_str()
                    .context("功能包文件名无效")?,
            );
            found.insert(relative);
            ensure!(found.len() <= 10_001, "功能包文件过多");
        }
    }
    Ok(())
}

fn validate_payload(
    pack: OfficialPackId,
    directory: &Path,
    entry: &CatalogEntry,
    receipt: bool,
) -> Result<()> {
    ensure_no_links(directory)?;
    let mut actual = BTreeSet::new();
    directory_files(directory, directory, &mut actual)?;
    let mut expected: BTreeSet<String> = entry.files.keys().cloned().collect();
    if receipt {
        expected.insert("installed.json".to_owned());
    }
    ensure!(
        actual == expected,
        "功能包文件不完整或包含额外文件，请重新安装此功能包"
    );
    for (relative, expected_hash) in &entry.files {
        let path = directory.join(validate_relative_zip_path(relative)?);
        ensure!(
            file_hash(&path)?.eq_ignore_ascii_case(expected_hash),
            "功能包文件校验失败：{relative}"
        );
    }
    let manifest: PackManifest =
        serde_json::from_slice(strip_utf8_bom(&fs::read(directory.join("manifest.json"))?))?;
    ensure!(
        manifest.id == pack.id() && manifest.version == entry.version,
        "功能包身份或版本不匹配"
    );
    let binaries: Vec<&str> = manifest.binaries.iter().map(String::as_str).collect();
    ensure!(binaries == pack.payload_binaries(), "功能包必需组件不匹配");
    for binary in pack.payload_binaries() {
        ensure!(
            fs::metadata(directory.join(binary))?.len() > 0,
            "功能包组件为空：{binary}"
        );
    }
    if receipt {
        let record: InstallReceipt =
            serde_json::from_slice(&fs::read(directory.join("installed.json"))?)?;
        ensure!(
            record.id == pack.id()
                && record.version == entry.version
                && record.archive_sha256.eq_ignore_ascii_case(&entry.sha256),
            "功能包安装记录无效，请重新安装此功能包"
        );
    }
    Ok(())
}

/// Checks actual installed payload against the catalog shipped with this application version.
pub fn validate_pack_installation(pack: OfficialPackId) -> Result<()> {
    ensure!(pack.is_available(), "当前版本未提供此功能包");
    if builtin_pack_mode() {
        for name in pack.companion_binaries() {
            ensure!(
                builtin_companion(name).is_some(),
                "应用组件缺失：{name}，请重新安装当前版本应用"
            );
        }
        return Ok(());
    }
    let entry = trusted_catalog_entry(pack)?;
    validate_payload(pack, &pack_install_dir(pack), &entry, true)
}

/// 当前官方插件均不包含原生动态库；保留入口以拒绝历史配置中的 DLL。
pub fn validated_native_pack_paths(_settings: &SettingsService) -> Vec<PathBuf> {
    Vec::new()
}

pub fn validate_installed_native_surface_dll(
    settings: &SettingsService,
    path: &Path,
) -> Result<()> {
    ensure!(!builtin_pack_mode(), "当前分发渠道不允许加载原生扩展");
    ensure_no_links(path)?;
    let path = path.canonicalize()?;
    ensure!(
        validated_native_pack_paths(settings).contains(&path),
        "原生扩展未启用或未通过官方功能包校验"
    );
    Ok(())
}

static NEXT_STAGE: AtomicU64 = AtomicU64::new(0);

struct PackStage {
    path: PathBuf,
    cleanup: bool,
}
impl Drop for PackStage {
    fn drop(&mut self) {
        if self.cleanup {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}

/// Validate a trusted archive completely before replacing the live installation.
pub fn extract_pack_archive(pack: OfficialPackId, archive_path: &Path) -> Result<PathBuf> {
    ensure!(pack.is_available(), "当前版本未提供此功能包");
    let _transaction = acquire_pack_transaction()?;
    extract_pack_archive_locked(pack, archive_path)
}

fn acquire_pack_transaction() -> Result<crate::settings::file::Lock> {
    let root = extensions_root();
    ensure_no_links(&root)?;
    fs::create_dir_all(&root)?;
    let transaction = root.join(".official-packs.transaction");
    ensure_no_links(&root.join(".official-packs.transaction.lock"))?;
    crate::settings::file::Lock::acquire(&transaction)
        .context("另一个进程正在修改功能包，请稍后重试")
}

fn extract_pack_archive_locked(pack: OfficialPackId, archive_path: &Path) -> Result<PathBuf> {
    ensure!(pack.is_available(), "当前版本未提供此功能包");
    ensure!(!builtin_pack_mode(), "当前渠道使用随应用内置的功能组件");
    let entry = trusted_catalog_entry(pack)?;
    ensure_no_links(archive_path)?;
    let mut archive_options = File::options();
    archive_options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        archive_options.share_mode(1); // FILE_SHARE_READ: keep verified bytes stable through extraction.
    }
    let mut archive = archive_options.open(archive_path)?;
    ensure!(
        archive.metadata()?.len() == entry.size_bytes
            && hash_reader(&mut archive)?.eq_ignore_ascii_case(&entry.sha256),
        "功能包归档校验失败，请重新安装当前版本应用"
    );
    archive.rewind()?;
    let mut zip = zip::ZipArchive::new(archive)?;
    ensure!(zip.len() <= 10_000, "功能包文件过多");
    let root = extensions_root();
    ensure_no_links(&root)?;
    fs::create_dir_all(&root)?;
    let stage_path = root.join(format!(
        ".{}.install-{}-{}",
        pack.id(),
        std::process::id(),
        NEXT_STAGE.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&stage_path)?;
    let mut stage = PackStage {
        path: stage_path,
        cleanup: true,
    };
    let mut names = BTreeSet::new();
    let mut total = 0u64;
    for index in 0..zip.len() {
        let mut file = zip.by_index(index)?;
        let relative = validate_relative_zip_path(file.name())?;
        ensure!(
            file.unix_mode()
                .is_none_or(|mode| mode & 0o170000 != 0o120000),
            "功能包不能包含符号链接"
        );
        if file.is_dir() {
            continue;
        }
        let name = crate::paths::to_forward_slashes(relative.to_str().context("功能包文件名无效")?);
        ensure!(
            entry.files.contains_key(&name) && names.insert(name.to_ascii_lowercase()),
            "功能包包含重复或未声明文件：{name}"
        );
        total = total.checked_add(file.size()).context("功能包大小无效")?;
        ensure!(total <= 2 * 1024 * 1024 * 1024, "功能包解压大小超过限制");
        let target = stage.path.join(relative);
        fs::create_dir_all(target.parent().context("功能包路径无效")?)?;
        let mut output = File::options().write(true).create_new(true).open(&target)?;
        io::copy(&mut file, &mut output)?;
        output.sync_all()?;
    }
    validate_payload(pack, &stage.path, &entry, false)?;
    let receipt = InstallReceipt {
        id: pack.id().to_owned(),
        version: entry.version.clone(),
        archive_sha256: entry.sha256.clone(),
    };
    fs::write(
        stage.path.join("installed.json"),
        serde_json::to_vec(&receipt)?,
    )?;
    let target = pack_install_dir(pack);
    let backup = root.join(format!(".{}.previous", pack.id()));
    ensure_no_links(&target)?;
    ensure_no_links(&backup)?;
    if backup.exists() {
        if !target.exists() {
            fs::rename(&backup, &target)?;
        } else {
            fs::remove_dir_all(&backup).context("上一次安装备份仍被占用，请关闭相关功能后重试")?;
        }
    }
    let replaced = target.exists();
    if replaced {
        fs::rename(&target, &backup).context("功能包正在使用，请关闭相关功能后重试")?;
    }
    if let Err(error) = fs::rename(&stage.path, &target) {
        if replaced {
            let _ = fs::rename(&backup, &target);
        }
        return Err(error).context("功能包安装未完成，请重试");
    }
    stage.cleanup = false;
    if replaced {
        let _ = fs::remove_dir_all(&backup);
    }
    Ok(target)
}

/// Persist enabled state only after a real, validated installation exists.
pub fn install_official_pack(
    settings: &SettingsService,
    pack: OfficialPackId,
) -> Result<InstalledPacks> {
    ensure!(pack.is_available(), "当前版本未提供此功能包");
    let _transaction;
    if !builtin_pack_mode() {
        let archive =
            locate_local_pack_archive(pack).context("功能包文件缺失，请重新安装当前版本应用")?;
        _transaction = Some(acquire_pack_transaction()?);
        extract_pack_archive_locked(pack, &archive)?;
    } else {
        _transaction = None;
    }
    validate_pack_installation(pack)?;
    let mut packs = parse_installed_packs(settings.get(INSTALLED_PACKS_KEY).as_deref());
    packs.insert(pack);
    let previous = settings.get(INSTALLED_PACKS_KEY);
    settings.set(INSTALLED_PACKS_KEY, &serde_json::to_string(&packs.ids())?);
    if let Err(error) = settings.flush() {
        match previous {
            Some(raw) => settings.set(INSTALLED_PACKS_KEY, &raw),
            None => settings.remove(INSTALLED_PACKS_KEY),
        }
        return Err(error).context("功能包已解压，但安装状态保存失败，请重试");
    }
    Ok(read_installed_packs(settings))
}

/// Remove the enabled state and the private pack payload, preserving workspace data.
pub fn uninstall_official_pack(
    settings: &SettingsService,
    pack: OfficialPackId,
) -> Result<InstalledPacks> {
    ensure!(pack.is_available(), "此功能不支持插件卸载");
    let _transaction = if builtin_pack_mode() {
        None
    } else {
        Some(acquire_pack_transaction()?)
    };
    let mut packs = parse_installed_packs(settings.get(INSTALLED_PACKS_KEY).as_deref());
    packs.remove(pack);
    let previous = settings.get(INSTALLED_PACKS_KEY);
    settings.set(INSTALLED_PACKS_KEY, &serde_json::to_string(&packs.ids())?);
    if let Err(error) = settings.flush() {
        match previous {
            Some(raw) => settings.set(INSTALLED_PACKS_KEY, &raw),
            None => settings.remove(INSTALLED_PACKS_KEY),
        }
        return Err(error).context("功能包卸载状态保存失败，请重试");
    }
    if !builtin_pack_mode() {
        let directory = pack_install_dir(pack);
        ensure_no_links(&directory)?;
        match fs::remove_dir_all(directory) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(error).context("功能包已停用，但文件仍被占用，请关闭相关功能后重试卸载")
            }
        }
    }
    Ok(read_installed_packs(settings))
}

#[cfg(all(test, debug_assertions))]
mod tests;
