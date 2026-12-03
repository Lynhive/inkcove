use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use mochi_blocks::markdown_lite::{
    atx_heading_prefix, frontmatter_boundary, is_code_fence_close, parse_code_fence_open,
    trim_up_to_three_spaces, CodeFence, FrontmatterBoundary, FrontmatterPolicy,
};
use mochi_blocks::retrieval::{
    BlockRecord, BlockRetriever, OpenAiCompatibleEmbeddings, RetrievalConfig, SearchOptions,
    SearchResult,
};
use mochi_core::ai::models::AiProvider;
use mochi_core::ai::permission::AiPermissionService;
use mochi_core::ai::service::endpoint_base_url;
use mochi_core::domain::Library;
use mochi_core::settings::SettingsService;

const FTS_FALLBACK_DIMS: usize = 1;
const FTS_FALLBACK_MODEL: &str = "mochi-fts-bm25";
const MAX_SCAN_DEPTH: usize = 12;
const MAX_INDEXED_FILES: usize = 10_000;
const MAX_BLOCK_CHARS: usize = 900;
const MAX_FENCED_BLOCK_CHARS: usize = 1600;
const EMBED_BATCH_SIZE: usize = 16;
const PROBE_TIMEOUT: Duration = Duration::from_millis(2500);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(6);
const UNAVAILABLE_COOLDOWN: Duration = Duration::from_secs(90);
const RECENT_WRITE_WINDOW: Duration = Duration::from_secs(3);

#[derive(Debug, Clone)]
pub struct RetrievalHit {
    pub rel_path: String,
    pub abs_path: PathBuf,
    pub title: String,
    pub line: usize,
    pub snippet: String,
    pub score: f64,
}

#[derive(Debug, Clone)]
pub struct SemanticNeighbor {
    pub abs_path: PathBuf,
    pub title: String,
    pub score: f64,
}

#[derive(Default)]
struct WorkspaceSyncMeta {
    lock: Arc<Mutex<()>>,
    known_library_paths: Vec<PathBuf>,
}

#[derive(Clone)]
enum CachedEndpointProbe {
    Ready {
        endpoint: String,
        model: String,
        dimensions: usize,
    },
    Unavailable {
        until: Instant,
    },
}

static WORKSPACE_META: LazyLock<Mutex<HashMap<PathBuf, WorkspaceSyncMeta>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

static PROBE_CACHE: LazyLock<Mutex<HashMap<String, CachedEndpointProbe>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn fts_fallback_config() -> RetrievalConfig {
    RetrievalConfig {
        dimensions: FTS_FALLBACK_DIMS,
        model_version: FTS_FALLBACK_MODEL.to_owned(),
    }
}

pub fn db_path(root: &Path) -> PathBuf {
    root.join(".mochi").join("retrieval.db")
}

/// 保存和监听路径会调用这个预留钩子。实际的变更检查在下次检索时遍历目录并比较文件元数据。
pub fn invalidate_workspace_retrieval(_root: &Path) {}

/// 用户修改 AI Provider 配置后清空 Embedding 探测负缓存，使新端点立即生效。
pub fn invalidate_embedding_probe_cache() {
    if let Ok(mut cache) = PROBE_CACHE.lock() {
        cache.clear();
    }
}

pub fn sync_workspace_retrieval(
    root: &Path,
    libraries: &[Library],
    permissions: &AiPermissionService,
) -> anyhow::Result<usize> {
    sync_workspace_retrieval_with_settings(root, libraries, permissions, None)
}

pub fn sync_workspace_retrieval_with_settings(
    root: &Path,
    libraries: &[Library],
    permissions: &AiPermissionService,
    settings: Option<&SettingsService>,
) -> anyhow::Result<usize> {
    let (workspace_lock, remembered_libs) = {
        let mut guard = WORKSPACE_META
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let entry = guard
            .entry(root.to_path_buf())
            .or_insert_with(|| WorkspaceSyncMeta {
                lock: Arc::new(Mutex::new(())),
                known_library_paths: Vec::new(),
            });
        if !libraries.is_empty() {
            entry.known_library_paths = libraries
                .iter()
                .map(|lib| PathBuf::from(&lib.path))
                .collect();
        }
        (Arc::clone(&entry.lock), entry.known_library_paths.clone())
    };
    let _sync_guard = workspace_lock
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());

    let path = db_path(root);
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }

    let mut active_backend = resolve_embedding_backend(settings);
    let retriever = if let Some(ref backend) = active_backend {
        let cfg = RetrievalConfig::new(
            mochi_blocks::retrieval::EmbeddingProvider::dimensions(backend),
            mochi_blocks::retrieval::EmbeddingProvider::model_version(backend),
        )?;
        BlockRetriever::open(&path, cfg)?
    } else {
        BlockRetriever::open_preserving_vectors(&path, fts_fallback_config())?
    };

    let existing = retriever.document_states().unwrap_or_default();
    let mut files = Vec::new();
    let scan_roots: Vec<PathBuf> = if !libraries.is_empty() {
        libraries
            .iter()
            .map(|lib| PathBuf::from(&lib.path))
            .collect()
    } else if !remembered_libs.is_empty() {
        remembered_libs
    } else {
        Vec::new()
    };
    for lib_root in &scan_roots {
        collect_markdown_files(lib_root, 0, &mut files);
    }
    if files.is_empty() {
        collect_markdown_files(root, 0, &mut files);
    }

    let now = SystemTime::now();
    let mut seen_visible_rels = HashSet::with_capacity(files.len());
    let mut visible_docs = 0usize;

    for (file, meta) in files {
        let abs_str = file.to_string_lossy().into_owned();
        let rel = relative_doc_key(root, &file, &abs_str);

        if !permissions.is_path_visible(&abs_str) {
            if existing.contains_key(&rel) {
                let _ = retriever.delete_document(&rel);
            }
            continue;
        }
        if !seen_visible_rels.insert(rel.clone()) {
            continue;
        }
        visible_docs += 1;

        let (nanos, len, modified_recently) = metadata_stamp(&meta, now);
        let prev = existing.get(&rel);
        let needs_vectors =
            active_backend.is_some() && !prev.is_some_and(|s| s.all_vectors_current);

        if let Some(prev_state) = prev {
            let (old_nanos, old_len, old_hash) =
                parse_stored_revision(&prev_state.content_revision);
            if !needs_vectors
                && !modified_recently
                && old_nanos == Some(nanos)
                && old_len == Some(len)
            {
                continue;
            }
            let Ok(content) = std::fs::read_to_string(&file) else {
                continue;
            };
            let hash = fnv1a_64(content.as_bytes());
            if !needs_vectors && old_hash == Some(hash) {
                continue;
            }
            let rev = format!("{nanos}:{len}:{hash:016x}");
            index_single_document(&retriever, &mut active_backend, &rel, &content, &rev);
        } else {
            let Ok(content) = std::fs::read_to_string(&file) else {
                continue;
            };
            let hash = fnv1a_64(content.as_bytes());
            let rev = format!("{nanos}:{len}:{hash:016x}");
            index_single_document(&retriever, &mut active_backend, &rel, &content, &rev);
        }
    }

    // 清理磁盘上已删除、重命名或被移出知识库的残留索引记录
    for old_rel in existing.keys() {
        if !seen_visible_rels.contains(old_rel) {
            let _ = retriever.delete_document(old_rel);
        }
    }

    Ok(visible_docs)
}

fn index_single_document(
    retriever: &BlockRetriever,
    active_backend: &mut Option<OpenAiCompatibleEmbeddings>,
    rel: &str,
    content: &str,
    rev: &str,
) {
    let blocks = split_into_blocks(rel, content, rev);
    if blocks.is_empty() {
        let _ = retriever.delete_document(rel);
        return;
    }
    if let Some(provider) = active_backend.as_ref() {
        let mut all_vectors = Vec::with_capacity(blocks.len());
        let mut failed = false;
        for chunk in blocks.chunks(EMBED_BATCH_SIZE) {
            let texts: Vec<&str> = chunk.iter().map(|b| b.text.as_str()).collect();
            match provider.embed_batch(&texts) {
                Ok(mut vecs) => all_vectors.append(&mut vecs),
                Err(_) => {
                    failed = true;
                    break;
                }
            }
        }
        if !failed && all_vectors.len() == blocks.len() {
            if retriever
                .replace_document(rel, &blocks, &all_vectors)
                .is_ok()
            {
                return;
            }
        } else {
            mark_backend_unavailable(provider);
            *active_backend = None;
        }
    }
    let _ = retriever.replace_document_text_only(rel, &blocks);
}

pub fn query_workspace_retrieval(
    root: &Path,
    permissions: &AiPermissionService,
    query: &str,
    limit: usize,
) -> Vec<RetrievalHit> {
    query_workspace_retrieval_with_settings(root, permissions, None, query, limit)
}

pub fn query_workspace_retrieval_with_settings(
    root: &Path,
    permissions: &AiPermissionService,
    settings: Option<&SettingsService>,
    query: &str,
    limit: usize,
) -> Vec<RetrievalHit> {
    if query.trim().is_empty() || limit == 0 {
        return Vec::new();
    }
    let _ = sync_workspace_retrieval_with_settings(root, &[], permissions, settings);

    let path = db_path(root);
    let options = SearchOptions {
        limit: (limit * 3).max(6),
        ..Default::default()
    };

    let results: Vec<SearchResult> = if let Some(backend) = resolve_embedding_backend(settings) {
        let cfg = match RetrievalConfig::new(
            mochi_blocks::retrieval::EmbeddingProvider::dimensions(&backend),
            mochi_blocks::retrieval::EmbeddingProvider::model_version(&backend),
        ) {
            Ok(cfg) => cfg,
            Err(_) => return Vec::new(),
        };
        let Ok(retriever) = BlockRetriever::open(&path, cfg) else {
            return Vec::new();
        };
        match retriever.hybrid_search_with_provider(query, &backend, options) {
            Ok(hits) => hits,
            Err(_) => {
                mark_backend_unavailable(&backend);
                retriever.text_search(query, options).unwrap_or_default()
            }
        }
    } else {
        let Ok(retriever) = BlockRetriever::open_preserving_vectors(&path, fts_fallback_config())
        else {
            return Vec::new();
        };
        retriever.text_search(query, options).unwrap_or_default()
    };

    let mut out = Vec::new();
    for res in results {
        let abs = resolve_doc_abs_path(root, &res.document_path);
        let abs_str = abs.to_string_lossy().into_owned();
        if !permissions.is_path_visible(&abs_str) {
            continue;
        }
        let line = res
            .block_id
            .strip_prefix('L')
            .and_then(|n| n.parse::<usize>().ok())
            .unwrap_or(1);
        let title = abs
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| res.document_path.clone());
        let snippet = mochi_core::text_util::truncate_chars(&res.text, 180).to_owned();
        out.push(RetrievalHit {
            rel_path: res.document_path,
            abs_path: abs,
            title,
            line,
            snippet,
            score: res.score,
        });
        if out.len() >= limit {
            break;
        }
    }
    out
}

pub fn semantic_neighbors(
    root: &Path,
    libraries: &[Library],
    permissions: &AiPermissionService,
    active_path: &Path,
    already_linked: &[PathBuf],
    limit: usize,
) -> Vec<SemanticNeighbor> {
    semantic_neighbors_with_settings(
        root,
        libraries,
        permissions,
        None,
        active_path,
        already_linked,
        limit,
    )
}

pub fn semantic_neighbors_with_settings(
    root: &Path,
    libraries: &[Library],
    permissions: &AiPermissionService,
    settings: Option<&SettingsService>,
    active_path: &Path,
    already_linked: &[PathBuf],
    limit: usize,
) -> Vec<SemanticNeighbor> {
    let abs_str = active_path.to_string_lossy().into_owned();
    if !permissions.is_path_visible(&abs_str) || limit == 0 {
        return Vec::new();
    }
    let _ = sync_workspace_retrieval_with_settings(root, libraries, permissions, settings);
    let title = active_path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let excerpt = std::fs::read_to_string(active_path)
        .map(|s| mochi_core::text_util::truncate_chars(&s, 500).to_owned())
        .unwrap_or_default();
    let query = format!("{title} {excerpt}");
    let hits =
        query_workspace_retrieval_with_settings(root, permissions, settings, &query, limit * 4);

    let mut seen = Vec::new();
    let mut out = Vec::new();
    for hit in hits {
        if hit.abs_path == active_path
            || already_linked.iter().any(|p| p == &hit.abs_path)
            || seen.iter().any(|p| p == &hit.abs_path)
        {
            continue;
        }
        seen.push(hit.abs_path.clone());
        out.push(SemanticNeighbor {
            abs_path: hit.abs_path,
            title: hit.title,
            score: hit.score,
        });
        if out.len() >= limit {
            break;
        }
    }
    out
}

// ---------- Embedding 自动复用与断网熔断 ----------

#[derive(Clone)]
struct EmbeddingCandidate {
    base_url: String,
    api_key: String,
    models: Vec<String>,
    explicit_dimensions: Option<usize>,
}

fn resolve_embedding_backend(
    settings: Option<&SettingsService>,
) -> Option<OpenAiCompatibleEmbeddings> {
    let settings = settings?;
    let candidates = collect_embedding_candidates(settings);
    for candidate in candidates {
        if let Some(backend) = probe_or_get_cached_backend(&candidate) {
            return Some(backend);
        }
    }
    None
}

fn collect_embedding_candidates(settings: &SettingsService) -> Vec<EmbeddingCandidate> {
    let mut out = Vec::new();

    // 1. 显式配置的独立 Embedding 接口优先（若用户配置了 ai.embedding.baseUrl）
    if let Some(raw_url) = settings
        .get("ai.embedding.baseUrl")
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
    {
        if let Some(base_url) = normalize_provider_embedding_base(&raw_url) {
            let api_key = settings
                .get_secret("ai.embedding.apiKey")
                .or_else(|| settings.get("ai.embedding.apiKey"))
                .unwrap_or_default();
            let model = settings
                .get("ai.embedding.model")
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty());
            let explicit_dimensions = settings
                .get("ai.embedding.dimensions")
                .and_then(|s| s.trim().parse::<usize>().ok())
                .filter(|&d| d > 0);
            let models = match model {
                Some(m) => vec![m],
                None => infer_embedding_models(&base_url, "", &api_key),
            };
            if !models.is_empty() {
                out.push(EmbeddingCandidate {
                    base_url,
                    api_key,
                    models,
                    explicit_dimensions,
                });
            }
        }
    }

    // 2. 自动复用用户已配置的 OpenAI 兼容 / Ollama 服务商（当前选中优先，其余兜底）
    let mut providers: Vec<AiProvider> = Vec::new();
    if let Some(selected) = crate::ai_runtime::load_provider(settings) {
        providers.push(selected);
    }
    for item in mochi_core::ai::providers::list(settings) {
        if !providers
            .iter()
            .any(|p| p.id == item.id && p.base_url == item.base_url)
        {
            providers.push(item);
        }
    }

    for provider in providers {
        if provider.is_cli_backend() || provider.is_anthropic_messages() {
            continue;
        }
        let Some(base_url) = normalize_provider_embedding_base(&provider.base_url) else {
            continue;
        };
        if is_known_non_embedding_host(&base_url) {
            continue;
        }
        let models = infer_embedding_models(&base_url, &provider.model, &provider.api_key);
        if models.is_empty() {
            continue;
        }
        if !out
            .iter()
            .any(|c| c.base_url == base_url && c.models == models)
        {
            out.push(EmbeddingCandidate {
                base_url,
                api_key: provider.api_key,
                models,
                explicit_dimensions: None,
            });
        }
    }

    out
}

fn normalize_provider_embedding_base(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if !(trimmed.starts_with("http://") || trimmed.starts_with("https://")) {
        return None;
    }
    let mut base = endpoint_base_url(trimmed);
    for ollama_suffix in [
        "/api/chat",
        "/api/generate",
        "/api/embed",
        "/api/embeddings",
        "/api",
    ] {
        if let Some(stripped) = base.strip_suffix(ollama_suffix) {
            base = stripped.trim_end_matches('/').to_owned();
            break;
        }
    }
    let lower = base.to_ascii_lowercase();
    let is_ollama_root = (lower.contains(":11434") || lower.contains("ollama"))
        && !lower.ends_with("/v1")
        && !lower.ends_with("/embeddings");
    if is_ollama_root {
        base.push_str("/v1");
    }
    Some(base)
}

fn is_known_non_embedding_host(base_url: &str) -> bool {
    let lower = base_url.to_ascii_lowercase();
    // DeepSeek 官方 API 仅提供补全接口，不提供 /embeddings
    lower.contains("://api.deepseek.com")
}

fn looks_like_embedding_model(model: &str) -> bool {
    let lower = model.trim().to_ascii_lowercase();
    !lower.is_empty()
        && [
            "embed", "bge", "gte", "e5-", "e5_", "jina", "mxbai", "voyage", "text-004",
        ]
        .iter()
        .any(|kw| lower.contains(kw))
}

fn infer_embedding_models(base_url: &str, configured_model: &str, api_key: &str) -> Vec<String> {
    let configured = configured_model.trim();
    if looks_like_embedding_model(configured) {
        return vec![configured.to_owned()];
    }

    let lower = base_url.to_ascii_lowercase();
    if lower.contains("api.openai.com") {
        return vec!["text-embedding-3-small".to_owned()];
    }
    if lower.contains("dashscope.aliyuncs.com") {
        return vec!["text-embedding-v3".to_owned()];
    }
    if lower.contains("siliconflow.") {
        return vec!["BAAI/bge-m3".to_owned()];
    }
    if lower.contains("open.bigmodel.cn") {
        return vec!["embedding-3".to_owned()];
    }
    if lower.contains("generativelanguage.googleapis.com") {
        return vec!["text-embedding-004".to_owned()];
    }
    if lower.contains("api.jina.ai") {
        return vec!["jina-embeddings-v3".to_owned()];
    }

    let mut candidates = Vec::new();
    // 对本地 Ollama 或自建 OpenAI 兼容网关，先快速查询一次 /models 优先挑选已安装的 embedding 模型
    if let Some(discovered) = discover_embedding_model_from_gateway(base_url, api_key) {
        candidates.push(discovered);
    }
    if lower.contains(":11434") || lower.contains("ollama") {
        for fallback in ["bge-m3", "nomic-embed-text", "mxbai-embed-large"] {
            if !candidates.iter().any(|m| m == fallback) {
                candidates.push(fallback.to_owned());
            }
        }
    } else {
        if !configured.is_empty() && !candidates.iter().any(|m| m == configured) {
            candidates.push(configured.to_owned());
        }
        let default_oai = "text-embedding-3-small";
        if !candidates.iter().any(|m| m == default_oai) {
            candidates.push(default_oai.to_owned());
        }
    }
    candidates
}

fn discover_embedding_model_from_gateway(base_url: &str, api_key: &str) -> Option<String> {
    let cache_key = format!(
        "models_list::{base_url}::{:016x}",
        fnv1a_64(api_key.trim().as_bytes())
    );
    if let Ok(cache) = PROBE_CACHE.lock() {
        if let Some(entry) = cache.get(&cache_key) {
            return match entry {
                CachedEndpointProbe::Ready { model, .. } => Some(model.clone()),
                CachedEndpointProbe::Unavailable { until } if Instant::now() < *until => None,
                CachedEndpointProbe::Unavailable { .. } => None,
            };
        }
    }

    let found = OpenAiCompatibleEmbeddings::list_models(
        base_url,
        Some(api_key),
        Duration::from_millis(1500),
    )
    .ok()
    .and_then(|ids| ids.into_iter().find(|id| looks_like_embedding_model(id)));

    if let Ok(mut cache) = PROBE_CACHE.lock() {
        if let Some(ref model) = found {
            cache.insert(
                cache_key,
                CachedEndpointProbe::Ready {
                    endpoint: base_url.to_owned(),
                    model: model.clone(),
                    dimensions: 0,
                },
            );
        } else {
            cache.insert(
                cache_key,
                CachedEndpointProbe::Unavailable {
                    until: Instant::now() + UNAVAILABLE_COOLDOWN,
                },
            );
        }
    }
    found
}

fn backend_cache_key(endpoint: &str, model: &str, api_key: &str) -> String {
    let endpoint_norm = if endpoint.ends_with("/embeddings") {
        endpoint.to_owned()
    } else {
        format!("{}/embeddings", endpoint.trim_end_matches('/'))
    };
    format!(
        "embed::{endpoint_norm}::{model}::{:016x}",
        fnv1a_64(api_key.trim().as_bytes())
    )
}

fn mark_backend_unavailable(provider: &OpenAiCompatibleEmbeddings) {
    let prefix = format!(
        "embed::{}::{}::",
        provider.endpoint(),
        mochi_blocks::retrieval::EmbeddingProvider::model_version(provider)
    );
    if let Ok(mut cache) = PROBE_CACHE.lock() {
        let until = Instant::now() + UNAVAILABLE_COOLDOWN;
        let keys: Vec<String> = cache
            .keys()
            .filter(|k| k.starts_with(&prefix))
            .cloned()
            .collect();
        if keys.is_empty() {
            cache.insert(
                format!("{prefix}*"),
                CachedEndpointProbe::Unavailable { until },
            );
        } else {
            for key in keys {
                cache.insert(key, CachedEndpointProbe::Unavailable { until });
            }
        }
    }
}

fn probe_or_get_cached_backend(
    candidate: &EmbeddingCandidate,
) -> Option<OpenAiCompatibleEmbeddings> {
    let now = Instant::now();
    for model in &candidate.models {
        let key = backend_cache_key(&candidate.base_url, model, &candidate.api_key);
        let wildcard_key = format!(
            "embed::{}::{model}::*",
            if candidate.base_url.ends_with("/embeddings") {
                candidate.base_url.clone()
            } else {
                format!("{}/embeddings", candidate.base_url.trim_end_matches('/'))
            }
        );

        if let Ok(cache) = PROBE_CACHE.lock() {
            if let Some(CachedEndpointProbe::Unavailable { until }) = cache.get(&wildcard_key) {
                if now < *until {
                    continue;
                }
            }
            if let Some(cached) = cache.get(&key) {
                match cached {
                    CachedEndpointProbe::Ready {
                        endpoint,
                        model,
                        dimensions,
                    } => {
                        if let Ok(client) = OpenAiCompatibleEmbeddings::new(
                            endpoint.clone(),
                            model.clone(),
                            *dimensions,
                        ) {
                            return Some(
                                client
                                    .with_api_key(candidate.api_key.trim())
                                    .with_timeout(REQUEST_TIMEOUT),
                            );
                        }
                    }
                    CachedEndpointProbe::Unavailable { until } if now < *until => {
                        continue;
                    }
                    CachedEndpointProbe::Unavailable { .. } => {}
                }
            }
        }

        if let Some(dims) = candidate.explicit_dimensions {
            if let Ok(probed) = OpenAiCompatibleEmbeddings::probe(
                candidate.base_url.clone(),
                model.clone(),
                Some(candidate.api_key.trim()),
                PROBE_TIMEOUT,
            ) {
                let actual_dims = mochi_blocks::retrieval::EmbeddingProvider::dimensions(&probed);
                let final_dims = if actual_dims > 0 { actual_dims } else { dims };
                if let Ok(mut cache) = PROBE_CACHE.lock() {
                    cache.insert(
                        key,
                        CachedEndpointProbe::Ready {
                            endpoint: probed.endpoint().to_owned(),
                            model: model.clone(),
                            dimensions: final_dims,
                        },
                    );
                }
                return OpenAiCompatibleEmbeddings::new(
                    probed.endpoint().to_owned(),
                    model.clone(),
                    final_dims,
                )
                .ok()
                .map(|c| {
                    c.with_api_key(candidate.api_key.trim())
                        .with_timeout(REQUEST_TIMEOUT)
                });
            }
        } else if let Ok(probed) = OpenAiCompatibleEmbeddings::probe(
            candidate.base_url.clone(),
            model.clone(),
            Some(candidate.api_key.trim()),
            PROBE_TIMEOUT,
        ) {
            let dims = mochi_blocks::retrieval::EmbeddingProvider::dimensions(&probed);
            if let Ok(mut cache) = PROBE_CACHE.lock() {
                cache.insert(
                    key,
                    CachedEndpointProbe::Ready {
                        endpoint: probed.endpoint().to_owned(),
                        model: model.clone(),
                        dimensions: dims,
                    },
                );
            }
            return Some(probed.with_timeout(REQUEST_TIMEOUT));
        }

        if let Ok(mut cache) = PROBE_CACHE.lock() {
            cache.insert(
                key,
                CachedEndpointProbe::Unavailable {
                    until: Instant::now() + UNAVAILABLE_COOLDOWN,
                },
            );
        }
    }
    None
}

// ---------- 章节标题栈感知切块 ----------

fn split_into_blocks(rel_path: &str, content: &str, rev: &str) -> Vec<BlockRecord> {
    let lines: Vec<&str> = content.lines().collect();
    if lines.is_empty() {
        return Vec::new();
    }

    let frontmatter_end = detect_yaml_frontmatter_end(content);
    let mut blocks = Vec::new();
    let mut heading_stack: Vec<(usize, String)> = Vec::new();
    // 记录尚未产出任何正文块的最新标题行号与层级，确保纯提纲型空章节也不会漏索引
    let mut pending_heading: Option<(usize, usize)> = None;
    let mut in_fence: Option<CodeFence> = None;
    let mut current = String::new();
    let mut current_chars = 0usize;
    let mut start_line = 1usize;

    let flush_body = |blocks: &mut Vec<BlockRecord>,
                      current: &mut String,
                      current_chars: &mut usize,
                      start_line: usize,
                      heading_stack: &[(usize, String)],
                      pending_heading: &mut Option<(usize, usize)>| {
        let trimmed = current.trim();
        if trimmed.is_empty() {
            current.clear();
            *current_chars = 0;
            return;
        }
        *pending_heading = None;
        let text = format_with_heading_prefix(heading_stack, trimmed);
        blocks.push(BlockRecord {
            document_path: rel_path.to_owned(),
            block_id: format!("L{start_line}"),
            text,
            content_revision: rev.to_owned(),
        });
        current.clear();
        *current_chars = 0;
    };

    for (idx, &line) in lines.iter().enumerate() {
        let line_no = idx + 1;
        if idx < frontmatter_end {
            start_line = line_no + 1;
            continue;
        }

        // 处理代码块围栏（``` 或 ~~~），围栏内绝不将 `#` 误判为 Markdown 标题
        if let Some(fence) = in_fence {
            if current.is_empty() {
                start_line = line_no;
            } else {
                current.push('\n');
            }
            current.push_str(line);
            current_chars += line.chars().count() + 1;
            if is_code_fence_close(trim_up_to_three_spaces(line), fence) {
                in_fence = None;
            } else if current_chars >= MAX_FENCED_BLOCK_CHARS {
                flush_body(
                    &mut blocks,
                    &mut current,
                    &mut current_chars,
                    start_line,
                    &heading_stack,
                    &mut pending_heading,
                );
            }
            continue;
        }

        if let Some(fence) = parse_code_fence_open(trim_up_to_three_spaces(line)) {
            in_fence = Some(fence);
            if current.is_empty() {
                start_line = line_no;
            } else {
                current.push('\n');
            }
            current.push_str(line);
            current_chars += line.chars().count() + 1;
            continue;
        }

        // ATX 标题行：先冲刷上一段正文，再维护各级标题栈 `[H1 > H2 > ...]`
        if let Some((level, title)) = parse_atx_heading(line) {
            flush_body(
                &mut blocks,
                &mut current,
                &mut current_chars,
                start_line,
                &heading_stack,
                &mut pending_heading,
            );
            if let Some((prev_line, prev_level)) = pending_heading.take() {
                if level <= prev_level && !heading_stack.is_empty() {
                    blocks.push(BlockRecord {
                        document_path: rel_path.to_owned(),
                        block_id: format!("L{prev_line}"),
                        text: format!("[{}]", join_heading_stack(&heading_stack)),
                        content_revision: rev.to_owned(),
                    });
                }
            }
            heading_stack.retain(|(lvl, _)| *lvl < level);
            heading_stack.push((level, title));
            pending_heading = Some((line_no, level));
            start_line = line_no + 1;
            continue;
        }

        if line.trim().is_empty() {
            flush_body(
                &mut blocks,
                &mut current,
                &mut current_chars,
                start_line,
                &heading_stack,
                &mut pending_heading,
            );
            start_line = line_no + 1;
        } else {
            if current.is_empty() {
                start_line = line_no;
            } else {
                current.push('\n');
            }
            current.push_str(line);
            current_chars += line.chars().count() + 1;
            if current_chars >= MAX_BLOCK_CHARS {
                flush_body(
                    &mut blocks,
                    &mut current,
                    &mut current_chars,
                    start_line,
                    &heading_stack,
                    &mut pending_heading,
                );
            }
        }
    }

    flush_body(
        &mut blocks,
        &mut current,
        &mut current_chars,
        start_line,
        &heading_stack,
        &mut pending_heading,
    );
    if let Some((prev_line, _)) = pending_heading {
        if !heading_stack.is_empty() {
            blocks.push(BlockRecord {
                document_path: rel_path.to_owned(),
                block_id: format!("L{prev_line}"),
                text: format!("[{}]", join_heading_stack(&heading_stack)),
                content_revision: rev.to_owned(),
            });
        }
    }
    blocks
}

fn detect_yaml_frontmatter_end(source: &str) -> usize {
    match frontmatter_boundary(
        source,
        FrontmatterPolicy {
            trim_opening: true,
            trim_closing: true,
            max_lines_after_opening: Some(40),
            require_opening_newline: false,
            ..FrontmatterPolicy::markdown()
        },
    ) {
        FrontmatterBoundary::Closed { line_count, .. } => line_count,
        FrontmatterBoundary::Absent | FrontmatterBoundary::Unclosed { .. } => 0,
    }
}

fn parse_atx_heading(line: &str) -> Option<(usize, String)> {
    let prefix = atx_heading_prefix(line)?;
    let hashes = prefix.level;
    let after = prefix.after_hashes;
    if !after.is_empty() && !after.starts_with([' ', '\t']) {
        return None;
    }
    let raw_title = after.trim().trim_end_matches('#').trim();
    if raw_title.is_empty() {
        return None;
    }
    let cleaned = raw_title.replace(['`', '*'], "");
    let title = cleaned.trim();
    if title.is_empty() {
        None
    } else {
        Some((hashes, title.to_owned()))
    }
}

fn join_heading_stack(stack: &[(usize, String)]) -> String {
    stack
        .iter()
        .map(|(_, title)| title.as_str())
        .collect::<Vec<_>>()
        .join(" > ")
}

fn format_with_heading_prefix(stack: &[(usize, String)], body: &str) -> String {
    if stack.is_empty() {
        body.to_owned()
    } else {
        format!("[{}]\n{body}", join_heading_stack(stack))
    }
}

// ---------- 文件扫描与修订指纹 ----------

fn collect_markdown_files(dir: &Path, depth: usize, out: &mut Vec<(PathBuf, std::fs::Metadata)>) {
    if depth > MAX_SCAN_DEPTH || out.len() >= MAX_INDEXED_FILES {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if out.len() >= MAX_INDEXED_FILES {
            break;
        }
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if name_str.starts_with('.')
            || name_str.eq_ignore_ascii_case("node_modules")
            || name_str.eq_ignore_ascii_case("target")
        {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let path = entry.path();
        if meta.is_dir() {
            collect_markdown_files(&path, depth + 1, out);
        } else if meta.is_file()
            && path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("md") || e.eq_ignore_ascii_case("mc"))
        {
            out.push((path, meta));
        }
    }
}

fn relative_doc_key(root: &Path, file: &Path, abs_str: &str) -> String {
    file.strip_prefix(root)
        .map(mochi_core::paths::forward_slash_path)
        .unwrap_or_else(|_| mochi_core::paths::to_forward_slashes(abs_str))
}

fn resolve_doc_abs_path(root: &Path, doc_path: &str) -> PathBuf {
    let candidate = Path::new(doc_path);
    if candidate.is_absolute() {
        candidate.to_path_buf()
    } else {
        root.join(doc_path)
    }
}

fn metadata_stamp(meta: &std::fs::Metadata, now: SystemTime) -> (u128, u64, bool) {
    let len = meta.len();
    let modified = meta.modified().ok();
    let nanos = modified
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let recent = modified
        .map(|m| match now.duration_since(m) {
            Ok(age) => age < RECENT_WRITE_WINDOW,
            Err(_) => true,
        })
        .unwrap_or(true);
    (nanos, len, recent)
}

fn parse_stored_revision(rev: &str) -> (Option<u128>, Option<u64>, Option<u64>) {
    let mut parts = rev.split(':');
    let nanos = parts.next().and_then(|s| s.parse::<u128>().ok());
    let len = parts.next().and_then(|s| s.parse::<u64>().ok());
    let hash = parts.next().and_then(|s| u64::from_str_radix(s, 16).ok());
    (nanos, len, hash)
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf29ce484222325u64;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

#[cfg(test)]
mod tests;
