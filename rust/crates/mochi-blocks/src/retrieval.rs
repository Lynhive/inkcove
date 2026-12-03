//! 向量查询使用 sqlite-vec 的 vec0，不退回 Rust 距离计算。
//! 其 C 入口实际接受三个参数；register_sqlite_vec 负责 ABI 转换，建表前校验 vec_version()。

use std::collections::HashMap;
use std::ffi::{c_char, c_void, CStr};
use std::fmt;
use std::path::Path;
use std::sync::OnceLock;
use std::time::Duration;

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::Value;
use sqlite_vec::sqlite3_vec_init;

/// 选用的 sqlite-vec 版本：发布包包含完整源码，也能在项目使用的 Windows/MSVC 工具链下编译。
///
/// 不选 `0.1.10-alpha.4`：它发布的 `sqlite-vec.c` 引用了包内缺失的源码文件。
/// 稳定版 `0.1.9` 的发布包则是完整的。
pub const SQLITE_VEC_CRATE_VERSION: &str = "0.1.9";

// 版本 2 保存分词后的 FTS 文本。原文仍在 `mochi_block_records.text` 中，
// 因此打开旧索引时可以重建 FTS 文本，不会丢失原文。
const SCHEMA_VERSION: &str = "2";
const META_SCHEMA_VERSION: &str = "schema_version";
const META_DIMENSIONS: &str = "dimensions";
const META_MODEL_VERSION: &str = "model_version";
const DEFAULT_RRF_K: f64 = 60.0;
const DEFAULT_CANDIDATE_LIMIT: usize = 64;

/// 块的稳定标识，以及生成向量时对应的内容版本。
///
/// `document_path` 按调用方提供的 UTF-8 路径原样保存。使用 `PathBuf` 的调用方
/// 应先将路径转换为稳定、跨平台的形式。`(document_path, block_id)` 是持久主键；
/// 文本一旦变化，`content_revision` 也必须变化，避免悄悄复用旧向量。
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BlockRecord {
    pub document_path: String,
    pub block_id: String,
    pub text: String,
    pub content_revision: String,
}

impl BlockRecord {
    pub fn new(
        document_path: impl Into<String>,
        block_id: impl Into<String>,
        text: impl Into<String>,
        content_revision: impl Into<String>,
    ) -> Self {
        Self {
            document_path: document_path.into(),
            block_id: block_id.into(),
            text: text.into(),
            content_revision: content_revision.into(),
        }
    }
}

/// 索引使用的模型约束。存储和查询的向量都必须符合这里的维度和模型版本。
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RetrievalConfig {
    pub dimensions: usize,
    pub model_version: String,
}

impl RetrievalConfig {
    pub fn new(dimensions: usize, model_version: impl Into<String>) -> Result<Self> {
        let config = Self {
            dimensions,
            model_version: model_version.into(),
        };
        config.validate()?;
        Ok(config)
    }

    fn validate(&self) -> Result<()> {
        if self.dimensions == 0 {
            return Err(RetrievalError::InvalidInput(
                "embedding dimensions must be greater than zero".into(),
            ));
        }
        if self.model_version.trim().is_empty() {
            return Err(RetrievalError::InvalidInput(
                "embedding model version must not be empty".into(),
            ));
        }
        validate_no_nul("model version", &self.model_version)
    }
}

/// 混合查询的候选数量上限和最终返回的块数。默认会让两路排序列表各自多取一些结果，
/// 使 RRF 也能找回只出现在其中一路的块。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SearchOptions {
    pub limit: usize,
    pub text_candidates: usize,
    pub vector_candidates: usize,
    pub rrf_k: f64,
}

impl Default for SearchOptions {
    fn default() -> Self {
        Self {
            limit: 10,
            text_candidates: DEFAULT_CANDIDATE_LIMIT,
            vector_candidates: DEFAULT_CANDIDATE_LIMIT,
            rrf_k: DEFAULT_RRF_K,
        }
    }
}

impl SearchOptions {
    pub fn new(limit: usize) -> Self {
        Self {
            limit,
            ..Self::default()
        }
    }

    fn validate(self) -> Result<Self> {
        if !self.rrf_k.is_finite() || self.rrf_k <= 0.0 {
            return Err(RetrievalError::InvalidInput(
                "RRF k must be a finite positive number".into(),
            ));
        }
        Ok(self)
    }
}

/// [`BlockRetriever::hybrid_search`] 返回的一条结果。
///
/// `score` 是各路倒数排名得分之和。分别保留排名和距离，方便调用方判断结果来自
/// FTS、向量检索，还是两者都有；这些值不能用来衡量模型质量。
#[derive(Clone, Debug, PartialEq)]
pub struct SearchResult {
    pub document_path: String,
    pub block_id: String,
    pub text: String,
    pub content_revision: String,
    pub score: f64,
    pub text_rank: Option<usize>,
    pub vector_rank: Option<usize>,
    pub vector_distance: Option<f64>,
}

/// 单个文档在持久化检索库中的同步指纹状态，用于增量对比跳过未变化文档。
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DocumentIndexState {
    pub content_revision: String,
    pub all_vectors_current: bool,
}

/// 检索存储层或向量服务校验时产生的错误。
#[derive(Debug)]
pub enum RetrievalError {
    Sqlite(rusqlite::Error),
    InvalidInput(String),
    InvalidVector { index: usize, value: f32 },
    DimensionMismatch { expected: usize, actual: usize },
    ModelMismatch { expected: String, actual: String },
    ExtensionRegistration(String),
    ExtensionUnavailable(String),
    MetadataCorrupt(String),
    Embedding(String),
}

impl fmt::Display for RetrievalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Sqlite(error) => write!(f, "SQLite error: {error}"),
            Self::InvalidInput(message) => write!(f, "invalid retrieval input: {message}"),
            Self::InvalidVector { index, value } => {
                write!(f, "embedding element {index} is not finite: {value:?}")
            }
            Self::DimensionMismatch { expected, actual } => {
                write!(
                    f,
                    "embedding dimension mismatch: expected {expected}, got {actual}"
                )
            }
            Self::ModelMismatch { expected, actual } => {
                write!(
                    f,
                    "embedding model mismatch: expected {expected}, got {actual}"
                )
            }
            Self::ExtensionRegistration(message) => {
                write!(f, "sqlite-vec registration failed: {message}")
            }
            Self::ExtensionUnavailable(message) => {
                write!(f, "sqlite-vec is unavailable: {message}")
            }
            Self::MetadataCorrupt(message) => write!(f, "retrieval metadata is corrupt: {message}"),
            Self::Embedding(message) => write!(f, "embedding provider error: {message}"),
        }
    }
}

impl std::error::Error for RetrievalError {}

impl From<rusqlite::Error> for RetrievalError {
    fn from(error: rusqlite::Error) -> Self {
        Self::Sqlite(error)
    }
}

/// 本模块使用的结果类型。
pub type Result<T> = std::result::Result<T, RetrievalError>;

/// 向量服务由调用方显式配置。创建服务实例不会发起网络请求；只有 `embed` 可能访问远端。
///
/// 使用向量服务建立索引并查询的最简流程：
///
/// ```no_run
/// # use mochi_blocks::retrieval::{
/// #     BlockRecord, BlockRetriever, OpenAiCompatibleEmbeddings, RetrievalConfig,
/// #     SearchOptions,
/// # };
/// # fn run() -> mochi_blocks::retrieval::Result<()> {
/// let config = RetrievalConfig::new(1536, "text-embedding-3-small")?;
/// let index = BlockRetriever::open("blocks.sqlite3", config)?;
/// let provider = OpenAiCompatibleEmbeddings::new(
///     "https://api.openai.com/v1/embeddings",
///     "text-embedding-3-small",
///     1536,
/// )?;
/// index.upsert_with_provider(
///     &BlockRecord::new(
///         "notes/today.md",
///         "block_00000000-0000-4000-8000-000000000001",
///         "A note",
///         "revision-1",
///     ),
///     &provider,
/// )?;
/// let hits = index.hybrid_search_with_provider("note", &provider, SearchOptions::new(8))?;
/// # let _ = hits;
/// # Ok(())
/// # }
/// ```
///
/// 示例没有提供密钥，因此单独运行时无法完成授权。调用方取得令牌后，
/// 可以通过 `with_api_key` 将其传给向量服务。
pub trait EmbeddingProvider {
    fn model_version(&self) -> &str;
    fn dimensions(&self) -> usize;
    fn embed(&self, input: &str) -> std::result::Result<Vec<f32>, EmbeddingError>;
}

/// [`EmbeddingProvider`] 返回的错误。
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EmbeddingError(pub String);

impl fmt::Display for EmbeddingError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for EmbeddingError {}

impl From<EmbeddingError> for RetrievalError {
    fn from(error: EmbeddingError) -> Self {
        Self::Embedding(error.0)
    }
}

mod embeddings;
pub use embeddings::*;
fn validate_no_nul(name: &str, value: &str) -> Result<()> {
    if value.contains('\0') {
        return Err(RetrievalError::InvalidInput(format!("{name} contains NUL")));
    }
    Ok(())
}

fn validate_no_nul_embedding(name: &str, value: &str) -> std::result::Result<(), EmbeddingError> {
    if value.contains('\0') {
        return Err(EmbeddingError(format!("{name} contains NUL")));
    }
    Ok(())
}

fn validate_record(record: &BlockRecord) -> Result<()> {
    if record.document_path.trim().is_empty() {
        return Err(RetrievalError::InvalidInput(
            "document path must not be empty".into(),
        ));
    }
    if record.block_id.trim().is_empty() {
        return Err(RetrievalError::InvalidInput(
            "block id must not be empty".into(),
        ));
    }
    if record.content_revision.trim().is_empty() {
        return Err(RetrievalError::InvalidInput(
            "content revision must not be empty".into(),
        ));
    }
    validate_no_nul("document path", &record.document_path)?;
    validate_no_nul("block id", &record.block_id)?;
    validate_no_nul("text", &record.text)?;
    validate_no_nul("content revision", &record.content_revision)
}

fn validate_vector(values: &[f32], dimensions: usize) -> Result<()> {
    if values.len() != dimensions {
        return Err(RetrievalError::DimensionMismatch {
            expected: dimensions,
            actual: values.len(),
        });
    }
    for (index, value) in values.iter().copied().enumerate() {
        if !value.is_finite() {
            return Err(RetrievalError::InvalidVector { index, value });
        }
    }
    Ok(())
}

/// 将向量编码为 sqlite-vec 使用的紧凑 float32 格式。扩展的 Rust 示例直接传入
/// 本机字节序；项目支持的 Windows 目标为小端序，这里显式指定小端序，
/// 让持久化索引的字节表示保持一致。
fn vector_bytes(values: &[f32]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(std::mem::size_of_val(values));
    for value in values {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes
}

static SQLITE_VEC_REGISTERED: OnceLock<std::result::Result<(), String>> = OnceLock::new();

/// 为之后打开的 SQLite 连接注册静态链接的 sqlite-vec 入口。
pub fn register_sqlite_vec() -> Result<()> {
    let result = SQLITE_VEC_REGISTERED.get_or_init(|| {
        // 绑定库将 sqlite_vec::sqlite3_vec_init 声明为 extern "C" fn()，
        // 但 C 符号实际上使用 SQLite 扩展入口的三个参数。这里按 sqlite-vec
        // 官方 rusqlite 示例转换 ABI，与 rusqlite 0.40 的 RawAutoExtension 匹配。
        // SAFETY: `sqlite3_vec_init` 的真实 C 签名为 `extern "C" fn(*mut sqlite3, *mut *mut c_char, *const sqlite3_api_routines) -> c_int`，
        // 与 `RawAutoExtension` 完全一致，且静态链接符号在整个进程生命周期内有效。
        unsafe {
            let raw: rusqlite::auto_extension::RawAutoExtension =
                std::mem::transmute(sqlite3_vec_init as *const ());
            rusqlite::auto_extension::register_auto_extension(raw)
                .map_err(|error| error.to_string())
        }
    });
    result
        .clone()
        .map_err(RetrievalError::ExtensionRegistration)
}

fn connection_has_sqlite_vec(connection: &Connection) -> bool {
    connection
        .query_row::<String, _, _>("SELECT vec_version()", [], |row| row.get(0))
        .is_ok()
}

/// 在全局自动注册之前打开的连接上初始化 sqlite-vec。`from_connection` 需要这样处理；
/// 普通构造函数会先注册，再走 SQLite 的自动扩展流程。
fn initialize_connection_sqlite_vec(connection: &Connection) -> Result<()> {
    if connection_has_sqlite_vec(connection) {
        return Ok(());
    }
    register_sqlite_vec()?;
    if connection_has_sqlite_vec(connection) {
        return Ok(());
    }

    let mut error_message: *mut c_char = std::ptr::null_mut();
    // SAFETY: `sqlite3_vec_init` 的真实 C ABI 与 `RawAutoExtension` 三参数扩展入口一致。
    let raw: rusqlite::auto_extension::RawAutoExtension =
        unsafe { std::mem::transmute(sqlite3_vec_init as *const ()) };
    // SAFETY: `connection.handle()` 在 `connection` 借用期内有效；`sqlite_vec` 以 `SQLITE_CORE` 模式编译，允许 `pApi` 为空；`error_message` 为栈上可写指针。
    let rc = unsafe { raw(connection.handle(), &mut error_message, std::ptr::null()) };
    if rc != rusqlite::ffi::SQLITE_OK {
        let message = if error_message.is_null() {
            format!("extension entry point returned SQLite code {rc}")
        } else {
            // SAFETY: 非空的 `error_message` 由 SQLite 扩展入口通过 `sqlite3_malloc` 分配并以 NUL 结尾。
            let message = unsafe { CStr::from_ptr(error_message) }
                .to_string_lossy()
                .into_owned();
            // SAFETY: 拷贝完错误字符串后，使用配对的 `sqlite3_free` 释放 `error_message` 仅此一次。
            unsafe { rusqlite::ffi::sqlite3_free(error_message.cast::<c_void>()) };
            message
        };
        return Err(RetrievalError::ExtensionUnavailable(message));
    }
    if connection_has_sqlite_vec(connection) {
        Ok(())
    } else {
        Err(RetrievalError::ExtensionUnavailable(
            "entry point returned success but vec_version() is missing".into(),
        ))
    }
}

/// 基于 SQLite 的块索引。此结构持有连接；返回实例前会确保数据库结构和向量扩展均已就绪。
pub struct BlockRetriever {
    connection: Connection,
    config: RetrievalConfig,
}

impl fmt::Debug for BlockRetriever {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BlockRetriever")
            .field("config", &self.config)
            .finish_non_exhaustive()
    }
}

impl BlockRetriever {
    /// 注册静态链接的扩展后，打开内存索引。
    pub fn open_in_memory(config: RetrievalConfig) -> Result<Self> {
        config.validate()?;
        register_sqlite_vec()?;
        let connection = Connection::open_in_memory()?;
        initialize_connection_sqlite_vec(&connection)?;
        Self::from_initialized_connection(connection, config)
    }

    /// 注册静态链接的扩展后，打开持久化索引。如果配置的维度或模型版本变化，
    /// 已有向量会自动失效。
    pub fn open(path: impl AsRef<Path>, config: RetrievalConfig) -> Result<Self> {
        config.validate()?;
        register_sqlite_vec()?;
        let connection = Connection::open(path)?;
        initialize_connection_sqlite_vec(&connection)?;
        Self::from_initialized_connection(connection, config)
    }

    /// 以只读/纯文本降级模式打开索引：若磁盘数据库已记录合法模型与维度，沿用既有配置
    /// 以免离线降级期间误删 `mochi_block_embeddings` 中已缓存的真实语义向量。
    pub fn open_preserving_vectors(
        path: impl AsRef<Path>,
        fallback: RetrievalConfig,
    ) -> Result<Self> {
        fallback.validate()?;
        register_sqlite_vec()?;
        let connection = Connection::open(path)?;
        initialize_connection_sqlite_vec(&connection)?;
        let effective = read_stored_config(&connection).unwrap_or(fallback);
        Self::from_initialized_connection(connection, effective)
    }

    /// 接管调用方提供的连接。如果连接创建于全局注册之前，先检查 `vec_version()`，
    /// 再直接在此连接上初始化扩展入口。
    pub fn from_connection(connection: Connection, config: RetrievalConfig) -> Result<Self> {
        config.validate()?;
        initialize_connection_sqlite_vec(&connection)?;
        Self::from_initialized_connection(connection, config)
    }

    fn from_initialized_connection(
        connection: Connection,
        config: RetrievalConfig,
    ) -> Result<Self> {
        if !connection_has_sqlite_vec(&connection) {
            return Err(RetrievalError::ExtensionUnavailable(
                "vec_version() is not available".into(),
            ));
        }
        let retriever = Self { connection, config };
        retriever.initialize_schema()?;
        Ok(retriever)
    }

    pub fn config(&self) -> &RetrievalConfig {
        &self.config
    }

    /// 已加载的 sqlite-vec 版本，也可用来快速确认向量扩展已启用。
    pub fn sqlite_vec_version(&self) -> Result<String> {
        Ok(self
            .connection
            .query_row("SELECT vec_version()", [], |row| row.get(0))?)
    }

    /// 在同一事务中插入或替换块及其向量。替换时会一并删除旧的 FTS 和向量记录，
    /// 避免 `content_revision` 变化后仍留下过期向量。
    pub fn upsert(&self, record: &BlockRecord, embedding: &[f32]) -> Result<()> {
        validate_record(record)?;
        validate_vector(embedding, self.config.dimensions)?;
        let bytes = vector_bytes(embedding);
        let transaction = self.connection.unchecked_transaction()?;

        let existing_id: Option<i64> = transaction
            .query_row(
                "SELECT id FROM mochi_block_records WHERE document_path = ?1 AND block_id = ?2",
                params![record.document_path, record.block_id],
                |row| row.get(0),
            )
            .optional()?;
        let id = if let Some(id) = existing_id {
            transaction.execute(
                "UPDATE mochi_block_records
                 SET text = ?1, content_revision = ?2, embedding_model_version = ?3,
                     embedding_dimensions = ?4
                 WHERE id = ?5",
                params![
                    record.text,
                    record.content_revision,
                    self.config.model_version,
                    self.config.dimensions as i64,
                    id,
                ],
            )?;
            id
        } else {
            transaction.execute(
                "INSERT INTO mochi_block_records
                 (document_path, block_id, text, content_revision,
                  embedding_model_version, embedding_dimensions)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    record.document_path,
                    record.block_id,
                    record.text,
                    record.content_revision,
                    self.config.model_version,
                    self.config.dimensions as i64,
                ],
            )?;
            transaction.last_insert_rowid()
        };

        transaction.execute("DELETE FROM mochi_block_fts WHERE rowid = ?1", params![id])?;
        transaction.execute(
            "INSERT INTO mochi_block_fts
             (rowid, text, document_path, block_id, content_revision)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                id,
                fts_text_projection(&record.text),
                record.document_path,
                record.block_id,
                record.content_revision,
            ],
        )?;
        transaction.execute(
            "DELETE FROM mochi_block_embeddings WHERE rowid = ?1",
            params![id],
        )?;
        transaction.execute(
            "INSERT INTO mochi_block_embeddings (rowid, embedding) VALUES (?1, ?2)",
            params![id, bytes.as_slice()],
        )?;
        transaction.commit()?;
        Ok(())
    }

    /// 使用调用方指定的向量服务生成向量并写入块。发起网络请求前会先检查模型和维度。
    pub fn upsert_with_provider(
        &self,
        record: &BlockRecord,
        provider: &dyn EmbeddingProvider,
    ) -> Result<()> {
        self.validate_provider(provider)?;
        let embedding = provider.embed(&record.text)?;
        self.upsert(record, &embedding)
    }

    fn validate_provider(&self, provider: &dyn EmbeddingProvider) -> Result<()> {
        if provider.dimensions() != self.config.dimensions {
            return Err(RetrievalError::DimensionMismatch {
                expected: self.config.dimensions,
                actual: provider.dimensions(),
            });
        }
        if provider.model_version() != self.config.model_version {
            return Err(RetrievalError::ModelMismatch {
                expected: self.config.model_version.clone(),
                actual: provider.model_version().to_owned(),
            });
        }
        Ok(())
    }

    /// 删除一个块及其所有检索记录，并返回该块原先是否存在。
    pub fn delete(&self, document_path: &str, block_id: &str) -> Result<bool> {
        validate_no_nul("document path", document_path)?;
        validate_no_nul("block id", block_id)?;
        let transaction = self.connection.unchecked_transaction()?;
        let id: Option<i64> = transaction
            .query_row(
                "SELECT id FROM mochi_block_records WHERE document_path = ?1 AND block_id = ?2",
                params![document_path, block_id],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(id) = id {
            transaction.execute("DELETE FROM mochi_block_fts WHERE rowid = ?1", params![id])?;
            transaction.execute(
                "DELETE FROM mochi_block_embeddings WHERE rowid = ?1",
                params![id],
            )?;
            transaction.execute("DELETE FROM mochi_block_records WHERE id = ?1", params![id])?;
        }
        transaction.commit()?;
        Ok(id.is_some())
    }

    pub fn delete_document(&self, document_path: &str) -> Result<usize> {
        validate_no_nul("document path", document_path)?;
        let transaction = self.connection.unchecked_transaction()?;
        let ids = {
            let mut statement = transaction
                .prepare("SELECT id FROM mochi_block_records WHERE document_path = ?1")?;
            let rows = statement
                .query_map(params![document_path], |row| row.get::<_, i64>(0))?
                .collect::<std::result::Result<Vec<_>, _>>()?;
            rows
        };
        for id in &ids {
            transaction.execute("DELETE FROM mochi_block_fts WHERE rowid = ?1", params![id])?;
            transaction.execute(
                "DELETE FROM mochi_block_embeddings WHERE rowid = ?1",
                params![id],
            )?;
        }
        let deleted = transaction.execute(
            "DELETE FROM mochi_block_records WHERE document_path = ?1",
            params![document_path],
        )?;
        transaction.commit()?;
        Ok(deleted)
    }

    /// 一次性查询库内所有文档的修订号与向量就绪状态，供增量同步快速对比。
    pub fn document_states(&self) -> Result<HashMap<String, DocumentIndexState>> {
        let mut statement = self.connection.prepare(
            "SELECT document_path,
                    MIN(content_revision),
                    MAX(content_revision),
                    MIN(CASE
                        WHEN embedding_model_version = ?1 AND embedding_dimensions = ?2 THEN 1
                        ELSE 0
                    END)
             FROM mochi_block_records
             GROUP BY document_path",
        )?;
        let rows = statement.query_map(
            params![self.config.model_version, self.config.dimensions as i64],
            |row| {
                let doc: String = row.get(0)?;
                let min_rev: String = row.get(1)?;
                let max_rev: String = row.get(2)?;
                let all_current: i64 = row.get(3)?;
                let content_revision = if min_rev == max_rev {
                    min_rev
                } else {
                    String::new()
                };
                Ok((
                    doc,
                    DocumentIndexState {
                        content_revision,
                        all_vectors_current: all_current == 1,
                    },
                ))
            },
        )?;
        let mut out = HashMap::new();
        for row in rows {
            let (doc, state) = row?;
            out.insert(doc, state);
        }
        Ok(out)
    }

    /// 仅写入原文与 CJK FTS5 索引（不写入伪向量），用于离线或未配置 Embedding 接口的场景。
    pub fn upsert_text_only(&self, record: &BlockRecord) -> Result<()> {
        validate_record(record)?;
        let transaction = self.connection.unchecked_transaction()?;
        upsert_record_in_tx(&transaction, record, "", 0, None)?;
        transaction.commit()?;
        Ok(())
    }

    /// 在单个事务中原子替换整篇文档的所有块及其语义向量。
    pub fn replace_document(
        &self,
        document_path: &str,
        records: &[BlockRecord],
        embeddings: &[Vec<f32>],
    ) -> Result<()> {
        validate_no_nul("document path", document_path)?;
        if records.len() != embeddings.len() {
            return Err(RetrievalError::InvalidInput(format!(
                "records count ({}) != embeddings count ({})",
                records.len(),
                embeddings.len()
            )));
        }
        let mut encoded = Vec::with_capacity(records.len());
        for (record, embedding) in records.iter().zip(embeddings.iter()) {
            validate_record(record)?;
            if record.document_path != document_path {
                return Err(RetrievalError::InvalidInput(
                    "block record document_path mismatch in replace_document".into(),
                ));
            }
            validate_vector(embedding, self.config.dimensions)?;
            encoded.push(vector_bytes(embedding));
        }
        let transaction = self.connection.unchecked_transaction()?;
        delete_document_in_tx(&transaction, document_path)?;
        for (record, bytes) in records.iter().zip(encoded.iter()) {
            upsert_record_in_tx(
                &transaction,
                record,
                &self.config.model_version,
                self.config.dimensions as i64,
                Some(bytes.as_slice()),
            )?;
        }
        transaction.commit()?;
        Ok(())
    }

    /// 在单个事务中原子替换整篇文档的原文与 FTS5 索引（无向量模式）。
    pub fn replace_document_text_only(
        &self,
        document_path: &str,
        records: &[BlockRecord],
    ) -> Result<()> {
        validate_no_nul("document path", document_path)?;
        for record in records {
            validate_record(record)?;
            if record.document_path != document_path {
                return Err(RetrievalError::InvalidInput(
                    "block record document_path mismatch in replace_document_text_only".into(),
                ));
            }
        }
        let transaction = self.connection.unchecked_transaction()?;
        delete_document_in_tx(&transaction, document_path)?;
        for record in records {
            upsert_record_in_tx(&transaction, record, "", 0, None)?;
        }
        transaction.commit()?;
        Ok(())
    }

    /// 纯 CJK FTS5 BM25 检索，供未配置向量模型或断网回退时直接调用。
    pub fn text_search(
        &self,
        text_query: &str,
        options: SearchOptions,
    ) -> Result<Vec<SearchResult>> {
        validate_no_nul("text query", text_query)?;
        let options = options.validate()?;
        if options.limit == 0 || options.text_candidates == 0 {
            return Ok(Vec::new());
        }
        let Some(fts_q) = fts_query(text_query) else {
            return Ok(Vec::new());
        };
        let mut statement = self.connection.prepare(
            "SELECT rowid
             FROM mochi_block_fts
             WHERE mochi_block_fts MATCH ?1
             ORDER BY bm25(mochi_block_fts) ASC, rowid ASC
             LIMIT ?2",
        )?;
        let ids = statement
            .query_map(
                params![
                    fts_q,
                    bound_limit(options.text_candidates.max(options.limit))
                ],
                |row| row.get::<_, i64>(0),
            )?
            .collect::<std::result::Result<Vec<_>, _>>()?;

        let mut results = Vec::with_capacity(ids.len().min(options.limit));
        for (idx, id) in ids.into_iter().enumerate() {
            let row = self
                .connection
                .query_row(
                    "SELECT document_path, block_id, text, content_revision
                     FROM mochi_block_records WHERE id = ?1",
                    params![id],
                    |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, String>(2)?,
                            row.get::<_, String>(3)?,
                        ))
                    },
                )
                .optional()?;
            let Some((document_path, block_id, text, content_revision)) = row else {
                continue;
            };
            let rank = idx + 1;
            results.push(SearchResult {
                document_path,
                block_id,
                text,
                content_revision,
                score: 1.0 / (options.rrf_k + rank as f64),
                text_rank: Some(rank),
                vector_rank: None,
                vector_distance: None,
            });
            if results.len() >= options.limit {
                break;
            }
        }
        Ok(results)
    }

    /// 清除全部向量记录，保留现有 FTS 和文本记录。下次成功写入时会重新生成向量记录。
    /// 更换向量服务或模型时，可用此方法显式使向量缓存失效。
    pub fn invalidate_vector_cache(&self) -> Result<()> {
        let transaction = self.connection.unchecked_transaction()?;
        transaction.execute("DELETE FROM mochi_block_embeddings", [])?;
        transaction.execute(
            "UPDATE mochi_block_records
             SET embedding_model_version = '', embedding_dimensions = 0",
            [],
        )?;
        transaction.commit()?;
        Ok(())
    }

    /// 分别搜索 FTS5 和 sqlite-vec 的近邻候选，再用标准倒数排名融合合并两路结果。
    /// 向量候选通过 sqlite-vec 的 `MATCH` 运算符获取；这里不会退回到 Rust
    /// 实现的余弦相似度或点积计算。
    pub fn hybrid_search(
        &self,
        text_query: &str,
        query_embedding: &[f32],
        options: SearchOptions,
    ) -> Result<Vec<SearchResult>> {
        validate_no_nul("text query", text_query)?;
        validate_vector(query_embedding, self.config.dimensions)?;
        let options = options.validate()?;
        if options.limit == 0 {
            return Ok(Vec::new());
        }

        #[derive(Default)]
        struct Candidate {
            text_rank: Option<usize>,
            vector_rank: Option<usize>,
            vector_distance: Option<f64>,
        }

        let mut candidates: HashMap<i64, Candidate> = HashMap::new();
        if options.text_candidates > 0 {
            if let Some(fts_query) = fts_query(text_query) {
                let mut statement = self.connection.prepare(
                    "SELECT rowid
                     FROM mochi_block_fts
                     WHERE mochi_block_fts MATCH ?1
                     ORDER BY bm25(mochi_block_fts) ASC, rowid ASC
                     LIMIT ?2",
                )?;
                let rows = statement.query_map(
                    params![fts_query, bound_limit(options.text_candidates)],
                    |row| row.get::<_, i64>(0),
                )?;
                for (rank, row) in rows.enumerate() {
                    let id = row?;
                    candidates.entry(id).or_default().text_rank = Some(rank + 1);
                }
            }
        }

        if options.vector_candidates > 0 {
            let bytes = vector_bytes(query_embedding);
            let mut statement = self.connection.prepare(
                "SELECT rowid, distance
                 FROM mochi_block_embeddings
                 WHERE embedding MATCH ?1
                 ORDER BY distance ASC
                 LIMIT ?2",
            )?;
            let rows = statement.query_map(
                params![bytes.as_slice(), bound_limit(options.vector_candidates)],
                |row| Ok((row.get::<_, i64>(0)?, row.get::<_, f64>(1)?)),
            )?;
            for (rank, row) in rows.enumerate() {
                let (id, distance) = row?;
                let candidate = candidates.entry(id).or_default();
                candidate.vector_rank = Some(rank + 1);
                candidate.vector_distance = Some(distance);
            }
        }

        let mut results = Vec::with_capacity(candidates.len());
        for (id, candidate) in candidates {
            let row = self
                .connection
                .query_row(
                    "SELECT document_path, block_id, text, content_revision,
                            embedding_model_version, embedding_dimensions
                     FROM mochi_block_records WHERE id = ?1",
                    params![id],
                    |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, String>(1)?,
                            row.get::<_, String>(2)?,
                            row.get::<_, String>(3)?,
                            row.get::<_, String>(4)?,
                            row.get::<_, i64>(5)?,
                        ))
                    },
                )
                .optional()?;
            let Some((
                document_path,
                block_id,
                text,
                content_revision,
                embedding_model_version,
                embedding_dimensions,
            )) = row
            else {
                continue;
            };
            // 过期或损坏的向量记录不能参与向量排序。重建期间，FTS 仍可返回对应的文本记录。
            let vector_is_current = embedding_model_version == self.config.model_version
                && embedding_dimensions == self.config.dimensions as i64;
            let vector_rank = candidate.vector_rank.filter(|_| vector_is_current);
            let vector_distance = candidate.vector_distance.filter(|_| vector_is_current);
            if candidate.text_rank.is_none() && vector_rank.is_none() {
                continue;
            }
            let score = candidate
                .text_rank
                .map(|rank| 1.0 / (options.rrf_k + rank as f64))
                .unwrap_or(0.0)
                + vector_rank
                    .map(|rank| 1.0 / (options.rrf_k + rank as f64))
                    .unwrap_or(0.0);
            results.push(SearchResult {
                document_path,
                block_id,
                text,
                content_revision,
                score,
                text_rank: candidate.text_rank,
                vector_rank,
                vector_distance,
            });
        }
        results.sort_by(|left, right| {
            right
                .score
                .total_cmp(&left.score)
                .then_with(|| left.document_path.cmp(&right.document_path))
                .then_with(|| left.block_id.cmp(&right.block_id))
        });
        results.truncate(options.limit);
        Ok(results)
    }

    /// 使用配置的向量服务生成查询向量，再执行混合查询。
    pub fn hybrid_search_with_provider(
        &self,
        text_query: &str,
        provider: &dyn EmbeddingProvider,
        options: SearchOptions,
    ) -> Result<Vec<SearchResult>> {
        self.validate_provider(provider)?;
        let embedding = provider.embed(text_query)?;
        self.hybrid_search(text_query, &embedding, options)
    }

    /// 当前存储的块数，主要用于集成验证中的更新和删除检查。
    pub fn len(&self) -> Result<usize> {
        let count: i64 =
            self.connection
                .query_row("SELECT COUNT(*) FROM mochi_block_records", [], |row| {
                    row.get(0)
                })?;
        Ok(count as usize)
    }

    pub fn is_empty(&self) -> Result<bool> {
        Ok(self.len()? == 0)
    }

    fn initialize_schema(&self) -> Result<()> {
        self.connection.execute_batch(
            "CREATE TABLE IF NOT EXISTS mochi_block_records (
                 id INTEGER PRIMARY KEY,
                 document_path TEXT NOT NULL,
                 block_id TEXT NOT NULL,
                 text TEXT NOT NULL,
                 content_revision TEXT NOT NULL,
                 embedding_model_version TEXT NOT NULL,
                 embedding_dimensions INTEGER NOT NULL,
                 UNIQUE(document_path, block_id)
             );
             CREATE VIRTUAL TABLE IF NOT EXISTS mochi_block_fts USING fts5(
                 text,
                 document_path UNINDEXED,
                 block_id UNINDEXED,
                 content_revision UNINDEXED
             );
             CREATE TABLE IF NOT EXISTS mochi_retrieval_meta (
                 key TEXT PRIMARY KEY,
                 value TEXT NOT NULL
             );",
        )?;

        let stored_schema: Option<String> = self
            .connection
            .query_row(
                "SELECT value FROM mochi_retrieval_meta WHERE key = ?1",
                params![META_SCHEMA_VERSION],
                |row| row.get(0),
            )
            .optional()?;
        let stored_dimensions: Option<String> = self
            .connection
            .query_row(
                "SELECT value FROM mochi_retrieval_meta WHERE key = ?1",
                params![META_DIMENSIONS],
                |row| row.get(0),
            )
            .optional()?;
        let stored_model: Option<String> = self
            .connection
            .query_row(
                "SELECT value FROM mochi_retrieval_meta WHERE key = ?1",
                params![META_MODEL_VERSION],
                |row| row.get(0),
            )
            .optional()?;
        let stored_dimensions = match stored_dimensions {
            Some(value) => Some(value.parse::<usize>().map_err(|_| {
                RetrievalError::MetadataCorrupt(format!("invalid dimensions value {value:?}"))
            })?),
            None => None,
        };
        let needs_fts_rebuild = stored_schema.as_deref() != Some(SCHEMA_VERSION);
        let needs_vector_reset = needs_fts_rebuild
            || stored_dimensions != Some(self.config.dimensions)
            || stored_model.as_deref() != Some(self.config.model_version.as_str());
        if needs_vector_reset {
            // 更换向量模型后，FTS 和文本仍可使用。这里只删除 vec0 表，
            // 一次性使旧向量全部失效，再创建固定新维度的表。
            self.connection
                .execute_batch("DROP TABLE IF EXISTS mochi_block_embeddings;")?;
        }
        let create_vectors = format!(
            "CREATE VIRTUAL TABLE IF NOT EXISTS mochi_block_embeddings USING vec0(embedding float[{}]);",
            self.config.dimensions
        );
        self.connection.execute_batch(&create_vectors)?;
        if needs_fts_rebuild {
            // v1 直接索引原文。发布 v2 数据库结构前，先根据记录表重建索引；
            // 若迁移中断，元数据仍保留旧版本，下次可以重试。
            rebuild_fts_projection(&self.connection)?;
        }
        self.connection.execute(
            "INSERT INTO mochi_retrieval_meta(key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![META_SCHEMA_VERSION, SCHEMA_VERSION],
        )?;
        self.connection.execute(
            "INSERT INTO mochi_retrieval_meta(key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![META_DIMENSIONS, self.config.dimensions.to_string()],
        )?;
        self.connection.execute(
            "INSERT INTO mochi_retrieval_meta(key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![META_MODEL_VERSION, self.config.model_version],
        )?;
        Ok(())
    }
}

fn read_stored_config(connection: &Connection) -> Option<RetrievalConfig> {
    let has_meta: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'mochi_retrieval_meta'",
            [],
            |row| row.get(0),
        )
        .ok()?;
    if has_meta == 0 {
        return None;
    }
    let dims: usize = connection
        .query_row(
            "SELECT value FROM mochi_retrieval_meta WHERE key = ?1",
            params![META_DIMENSIONS],
            |row| row.get::<_, String>(0),
        )
        .ok()?
        .parse()
        .ok()?;
    let model: String = connection
        .query_row(
            "SELECT value FROM mochi_retrieval_meta WHERE key = ?1",
            params![META_MODEL_VERSION],
            |row| row.get(0),
        )
        .ok()?;
    RetrievalConfig::new(dims, model).ok()
}

fn delete_document_in_tx(
    transaction: &rusqlite::Transaction<'_>,
    document_path: &str,
) -> Result<usize> {
    let ids = {
        let mut statement =
            transaction.prepare("SELECT id FROM mochi_block_records WHERE document_path = ?1")?;
        let rows = statement
            .query_map(params![document_path], |row| row.get::<_, i64>(0))?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        rows
    };
    for id in &ids {
        transaction.execute("DELETE FROM mochi_block_fts WHERE rowid = ?1", params![id])?;
        transaction.execute(
            "DELETE FROM mochi_block_embeddings WHERE rowid = ?1",
            params![id],
        )?;
    }
    Ok(transaction.execute(
        "DELETE FROM mochi_block_records WHERE document_path = ?1",
        params![document_path],
    )?)
}

fn upsert_record_in_tx(
    transaction: &rusqlite::Transaction<'_>,
    record: &BlockRecord,
    model_version: &str,
    dimensions: i64,
    vector_bytes: Option<&[u8]>,
) -> Result<()> {
    let existing_id: Option<i64> = transaction
        .query_row(
            "SELECT id FROM mochi_block_records WHERE document_path = ?1 AND block_id = ?2",
            params![record.document_path, record.block_id],
            |row| row.get(0),
        )
        .optional()?;
    let id = if let Some(id) = existing_id {
        transaction.execute(
            "UPDATE mochi_block_records
             SET text = ?1, content_revision = ?2, embedding_model_version = ?3,
                 embedding_dimensions = ?4
             WHERE id = ?5",
            params![
                record.text,
                record.content_revision,
                model_version,
                dimensions,
                id,
            ],
        )?;
        id
    } else {
        transaction.execute(
            "INSERT INTO mochi_block_records
             (document_path, block_id, text, content_revision,
              embedding_model_version, embedding_dimensions)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                record.document_path,
                record.block_id,
                record.text,
                record.content_revision,
                model_version,
                dimensions,
            ],
        )?;
        transaction.last_insert_rowid()
    };

    transaction.execute("DELETE FROM mochi_block_fts WHERE rowid = ?1", params![id])?;
    transaction.execute(
        "INSERT INTO mochi_block_fts
         (rowid, text, document_path, block_id, content_revision)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![
            id,
            fts_text_projection(&record.text),
            record.document_path,
            record.block_id,
            record.content_revision,
        ],
    )?;
    transaction.execute(
        "DELETE FROM mochi_block_embeddings WHERE rowid = ?1",
        params![id],
    )?;
    if let Some(bytes) = vector_bytes {
        transaction.execute(
            "INSERT INTO mochi_block_embeddings (rowid, embedding) VALUES (?1, ?2)",
            params![id, bytes],
        )?;
    }
    Ok(())
}

fn bound_limit(limit: usize) -> i64 {
    limit.min(i64::MAX as usize) as i64
}

/// SQLite 的 `unicode61` 分词器会把连续的汉字当成一个词元，因此搜索较短的中文词时，
/// 无法命中 `数据库迁移方案` 这样的长文本。拉丁文字仍按 unicode61 的常规方式处理；
/// 建立索引时，在每个汉字两侧加空格。查询也做同样转换，并作为短语搜索，
/// 这样 `数据库迁移` 及其中的 `数据`、`迁移` 都能匹配对应的连续汉字。
fn fts_text_projection(text: &str) -> String {
    let mut projection = String::with_capacity(text.len() + text.chars().count());
    for character in text.chars() {
        if is_han(character) {
            if projection
                .chars()
                .last()
                .map(|last| !last.is_whitespace())
                .unwrap_or(true)
            {
                projection.push(' ');
            }
            projection.push(character);
            projection.push(' ');
        } else {
            projection.push(character);
        }
    }
    projection
}

/// 覆盖中文常用的汉字区段，包括扩展 B 区和兼容汉字。匹配范围保持保守：
/// 标点、假名等仍交由 FTS5 按常规方式处理。
fn is_han(character: char) -> bool {
    matches!(
        character,
        '\u{3400}'..='\u{4DBF}'
            | '\u{4E00}'..='\u{9FFF}'
            | '\u{F900}'..='\u{FAFF}'
            | '\u{20000}'..='\u{2FA1F}'
    )
}

/// 在同一事务中，根据原始记录重建 FTS 检索文本。打开 v1 索引时会用到此方法；
/// v1 的 FTS `text` 列保存的是未经分词的原文。
fn rebuild_fts_projection(connection: &Connection) -> Result<()> {
    let transaction = connection.unchecked_transaction()?;
    transaction.execute("DELETE FROM mochi_block_fts", [])?;
    let records = {
        let mut statement = transaction.prepare(
            "SELECT id, text, document_path, block_id, content_revision
             FROM mochi_block_records ORDER BY id ASC",
        )?;
        let rows = statement.query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
            ))
        })?;
        rows.collect::<std::result::Result<Vec<_>, _>>()?
    };
    {
        let mut statement = transaction.prepare(
            "INSERT INTO mochi_block_fts
             (rowid, text, document_path, block_id, content_revision)
             VALUES (?1, ?2, ?3, ?4, ?5)",
        )?;
        for (id, text, document_path, block_id, content_revision) in records {
            statement.execute(params![
                id,
                fts_text_projection(&text),
                document_path,
                block_id,
                content_revision,
            ])?;
        }
    }
    transaction.commit()?;
    Ok(())
}

fn fts_query(query: &str) -> Option<String> {
    const MAX_FTS_TERMS: usize = 32;
    let mut raw_phrases = Vec::new();

    // 将中英文混排或无空格长句切分为连续汉字串与连续字母数字串，
    // 对 >=3 字的连续汉字串同时保留完整短语与滑动双字（2-gram），
    // 兼顾精确词组高权重与自然中文问句（「请问Rust异步的取消安全要注意什么」）的离线召回。
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum RunKind {
        None,
        Han,
        Word,
    }
    let mut kind = RunKind::None;
    let mut buf = String::new();
    let flush_run = |kind: RunKind, buf: &mut String, out: &mut Vec<String>| {
        if buf.is_empty() {
            return;
        }
        match kind {
            RunKind::Han => {
                let chars: Vec<char> = buf.chars().collect();
                out.push(fts_text_projection(buf).trim().to_owned());
                if chars.len() >= 3 {
                    for pair in chars.windows(2) {
                        out.push(format!("{} {}", pair[0], pair[1]));
                    }
                }
            }
            RunKind::Word => {
                let projected = fts_text_projection(buf);
                let trimmed = projected.trim();
                if !trimmed.is_empty() {
                    out.push(trimmed.to_owned());
                }
            }
            RunKind::None => {}
        }
        buf.clear();
    };

    for ch in query.chars() {
        let next_kind = if is_han(ch) {
            RunKind::Han
        } else if ch.is_alphanumeric() || ch == '_' {
            RunKind::Word
        } else {
            RunKind::None
        };
        if next_kind != kind {
            flush_run(kind, &mut buf, &mut raw_phrases);
            kind = next_kind;
        }
        if next_kind != RunKind::None {
            buf.push(ch);
        }
    }
    flush_run(kind, &mut buf, &mut raw_phrases);

    let mut seen = Vec::new();
    let mut terms = Vec::new();
    for phrase in raw_phrases {
        if phrase.is_empty() {
            continue;
        }
        let key = phrase.to_ascii_lowercase();
        if seen.contains(&key) {
            continue;
        }
        seen.push(key);
        terms.push(format!("\"{}\"", phrase.replace('"', "\"\"")));
        if terms.len() >= MAX_FTS_TERMS {
            break;
        }
    }
    if terms.is_empty() {
        None
    } else {
        Some(terms.join(" OR "))
    }
}

fn truncate_for_error(value: &str) -> String {
    const MAX: usize = 512;
    if value.len() <= MAX {
        value.to_owned()
    } else {
        let mut end = MAX;
        // 按 UTF-8 字符边界截断，避免切开多字节字符。
        while !value.is_char_boundary(end) {
            end -= 1;
        }
        format!("{}…", &value[..end])
    }
}

#[cfg(test)]
#[path = "retrieval_tests.rs"]
mod tests;
