use super::*;

#[test]
fn error_text_truncation_preserves_utf8_boundaries() {
    for value in [
        "a".repeat(513),
        "中".repeat(172),
        "🦀".repeat(129),
        format!("{}中", "a".repeat(511)),
    ] {
        let truncated = truncate_for_error(&value);
        let prefix = truncated.strip_suffix('…').unwrap();
        assert!(prefix.len() <= 512);
        assert!(value.starts_with(prefix));
        assert!(prefix.len() + value[prefix.len()..].chars().next().unwrap().len_utf8() > 512);
    }
    assert_eq!(truncate_for_error(""), "");
    assert_eq!(truncate_for_error(&"a".repeat(512)), "a".repeat(512));
}

struct FixedProvider {
    model: String,
    values: Vec<f32>,
}

impl EmbeddingProvider for FixedProvider {
    fn model_version(&self) -> &str {
        &self.model
    }

    fn dimensions(&self) -> usize {
        self.values.len()
    }

    fn embed(&self, _input: &str) -> std::result::Result<Vec<f32>, EmbeddingError> {
        Ok(self.values.clone())
    }
}

fn record(path: &str, id: &str, text: &str, revision: &str) -> BlockRecord {
    BlockRecord::new(path, id, text, revision)
}

#[test]
fn sqlite_vec_is_loaded_and_real_knn_orders_fixed_vectors() -> Result<()> {
    let index = BlockRetriever::open_in_memory(RetrievalConfig::new(2, "fixed-v1")?)?;
    assert!(index.sqlite_vec_version()?.starts_with('v'));
    index.upsert(
        &record("notes/a.md", "a", "SQLite vector indexing", "r1"),
        &[1.0, 0.0],
    )?;
    index.upsert(
        &record("notes/b.md", "b", "Rust ownership", "r1"),
        &[0.0, 1.0],
    )?;
    index.upsert(
        &record("notes/c.md", "c", "SQLite FTS search", "r1"),
        &[-1.0, 0.0],
    )?;

    let results = index.hybrid_search(
        "unmatched-term",
        &[1.0, 0.0],
        SearchOptions {
            limit: 3,
            text_candidates: 0,
            vector_candidates: 3,
            rrf_k: 60.0,
        },
    )?;
    assert_eq!(results.len(), 3);
    assert_eq!(results[0].block_id, "a");
    assert_eq!(results[0].vector_rank, Some(1));
    assert_eq!(results[1].block_id, "b");
    assert_eq!(results[2].block_id, "c");
    Ok(())
}

#[test]
fn fts_and_vector_ranks_are_rrf_merged_with_stable_source() -> Result<()> {
    let index = BlockRetriever::open_in_memory(RetrievalConfig::new(2, "fixed-v1")?)?;
    index.upsert(
        &record("notes/a.md", "a", "SQLite retrieval and vectors", "r1"),
        &[1.0, 0.0],
    )?;
    index.upsert(
        &record("notes/b.md", "b", "SQLite text search", "r1"),
        &[0.0, 1.0],
    )?;
    let results = index.hybrid_search(
        "retrieval",
        &[1.0, 0.0],
        SearchOptions {
            limit: 2,
            text_candidates: 2,
            vector_candidates: 2,
            rrf_k: 60.0,
        },
    )?;
    assert_eq!(results.len(), 2);
    assert_eq!(results[0].block_id, "a");
    assert_eq!(results[0].text_rank, Some(1));
    assert_eq!(results[0].vector_rank, Some(1));
    assert_eq!(results[0].document_path, "notes/a.md");
    assert!(results[0].score > results[1].score);
    Ok(())
}

#[test]
fn revision_update_replaces_rows_and_invalidates_explicit_cache() -> Result<()> {
    let index = BlockRetriever::open_in_memory(RetrievalConfig::new(2, "fixed-v1")?)?;
    index.upsert(&record("notes/a.md", "a", "old text", "r1"), &[1.0, 0.0])?;
    index.upsert(&record("notes/a.md", "a", "new text", "r2"), &[0.0, 1.0])?;
    assert_eq!(index.len()?, 1);
    let updated = index.hybrid_search(
        "new",
        &[0.0, 1.0],
        SearchOptions {
            limit: 4,
            text_candidates: 4,
            vector_candidates: 4,
            rrf_k: 60.0,
        },
    )?;
    assert_eq!(updated[0].content_revision, "r2");
    assert_eq!(updated[0].text, "new text");

    index.invalidate_vector_cache()?;
    let fts_only = index.hybrid_search(
        "new",
        &[0.0, 1.0],
        SearchOptions {
            limit: 4,
            text_candidates: 4,
            vector_candidates: 4,
            rrf_k: 60.0,
        },
    )?;
    assert_eq!(fts_only.len(), 1);
    assert_eq!(fts_only[0].text_rank, Some(1));
    assert_eq!(fts_only[0].vector_rank, None);
    Ok(())
}

#[test]
fn failed_upsert_rolls_back_record_fts_and_vector_together() -> Result<()> {
    let index = BlockRetriever::open_in_memory(RetrievalConfig::new(2, "fixed-v1")?)?;
    index.upsert(&record("notes/a.md", "a", "old text", "r1"), &[1.0, 0.0])?;
    index.connection.execute_batch(
        "CREATE TRIGGER force_block_update_failure
         BEFORE UPDATE OF text ON mochi_block_records
         BEGIN SELECT RAISE(ABORT, 'forced retrieval transaction failure'); END;",
    )?;

    let failure = index.upsert(&record("notes/a.md", "a", "new text", "r2"), &[0.0, 1.0]);
    assert!(matches!(failure, Err(RetrievalError::Sqlite(_))));
    index
        .connection
        .execute_batch("DROP TRIGGER force_block_update_failure;")?;

    let results = index.hybrid_search(
        "old",
        &[1.0, 0.0],
        SearchOptions {
            limit: 4,
            text_candidates: 4,
            vector_candidates: 4,
            rrf_k: 60.0,
        },
    )?;
    assert_eq!(index.len()?, 1);
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].content_revision, "r1");
    assert_eq!(results[0].text, "old text");
    assert_eq!(results[0].vector_rank, Some(1));
    Ok(())
}

#[test]
fn rejects_nan_wrong_dimensions_and_provider_contract_mismatch() -> Result<()> {
    let index = BlockRetriever::open_in_memory(RetrievalConfig::new(2, "fixed-v1")?)?;
    let item = record("notes/a.md", "a", "text", "r1");
    assert!(matches!(
        index.upsert(&item, &[f32::NAN, 0.0]),
        Err(RetrievalError::InvalidVector { index: 0, .. })
    ));
    assert!(matches!(
        index.upsert(&item, &[1.0]),
        Err(RetrievalError::DimensionMismatch {
            expected: 2,
            actual: 1
        })
    ));
    assert_eq!(index.len()?, 0);
    let provider = FixedProvider {
        model: "other-v1".into(),
        values: vec![1.0, 0.0],
    };
    assert!(matches!(
        index.upsert_with_provider(&item, &provider),
        Err(RetrievalError::ModelMismatch { .. })
    ));
    Ok(())
}

#[test]
fn compatible_provider_is_lazy_and_endpoint_is_normalized() -> Result<()> {
    let provider = OpenAiCompatibleEmbeddings::new("https://example.test/v1", "fixed-v1", 2)
        .map_err(RetrievalError::from)?;
    assert_eq!(provider.endpoint(), "https://example.test/v1/embeddings");
    assert_eq!(provider.model_version(), "fixed-v1");
    assert_eq!(provider.dimensions(), 2);
    Ok(())
}

#[test]
fn persistent_model_change_drops_old_vectors_but_keeps_fts() -> Result<()> {
    let directory = tempfile::tempdir().map_err(|e| RetrievalError::InvalidInput(e.to_string()))?;
    let path = directory.path().join("blocks.sqlite3");
    {
        let index = BlockRetriever::open(&path, RetrievalConfig::new(2, "model-a")?)?;
        index.upsert(&record("notes/a.md", "a", "kept text", "r1"), &[1.0, 0.0])?;
    }
    let index = BlockRetriever::open(&path, RetrievalConfig::new(2, "model-b")?)?;
    let results = index.hybrid_search(
        "kept",
        &[1.0, 0.0],
        SearchOptions {
            limit: 4,
            text_candidates: 4,
            vector_candidates: 4,
            rrf_k: 60.0,
        },
    )?;
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].text_rank, Some(1));
    assert_eq!(results[0].vector_rank, None);
    Ok(())
}

#[test]
fn chinese_keyword_search_uses_substring_tokens_and_preserves_source_text() -> Result<()> {
    let index = BlockRetriever::open_in_memory(RetrievalConfig::new(2, "fixed-v1")?)?;
    let source = "数据库迁移方案";
    index.upsert(&record("notes/zh.md", "zh-1", source, "r1"), &[1.0, 0.0])?;

    for query in ["数据库迁移", "数据", "迁移"] {
        let results = index.hybrid_search(
            query,
            &[0.0, 1.0],
            SearchOptions {
                limit: 4,
                text_candidates: 4,
                vector_candidates: 0,
                rrf_k: 60.0,
            },
        )?;
        assert_eq!(results.len(), 1, "query {query:?}");
        assert_eq!(results[0].block_id, "zh-1");
        assert_eq!(results[0].text, source);
        assert_eq!(results[0].text_rank, Some(1));
        assert_eq!(results[0].vector_rank, None);
    }
    Ok(())
}

#[test]
fn v1_persistent_fts_rows_are_rebuilt_with_chinese_projection() -> Result<()> {
    let directory = tempfile::tempdir().map_err(|e| RetrievalError::InvalidInput(e.to_string()))?;
    let path = directory.path().join("blocks.sqlite3");
    let source = "数据库迁移方案";
    {
        let index = BlockRetriever::open(&path, RetrievalConfig::new(2, "fixed-v1")?)?;
        index.upsert(&record("notes/zh.md", "zh-1", source, "r1"), &[1.0, 0.0])?;
        let id: i64 = index.connection.query_row(
            "SELECT id FROM mochi_block_records WHERE document_path = ?1 AND block_id = ?2",
            params!["notes/zh.md", "zh-1"],
            |row| row.get(0),
        )?;
        // 模拟磁盘上的 v1 索引：FTS 记录直接保存原文，元数据仍标记为版本 1。
        index
            .connection
            .execute("DELETE FROM mochi_block_fts WHERE rowid = ?1", params![id])?;
        index.connection.execute(
            "INSERT INTO mochi_block_fts
             (rowid, text, document_path, block_id, content_revision)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![id, source, "notes/zh.md", "zh-1", "r1"],
        )?;
        index.connection.execute(
            "UPDATE mochi_retrieval_meta SET value = '1' WHERE key = ?1",
            params![META_SCHEMA_VERSION],
        )?;
    }

    let index = BlockRetriever::open(&path, RetrievalConfig::new(2, "fixed-v1")?)?;
    let results = index.hybrid_search(
        "数据",
        &[0.0, 1.0],
        SearchOptions {
            limit: 4,
            text_candidates: 4,
            vector_candidates: 0,
            rrf_k: 60.0,
        },
    )?;
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].text, source);
    assert_eq!(results[0].text_rank, Some(1));
    assert_eq!(results[0].vector_rank, None);
    let schema: String = index.connection.query_row(
        "SELECT value FROM mochi_retrieval_meta WHERE key = ?1",
        params![META_SCHEMA_VERSION],
        |row| row.get(0),
    )?;
    assert_eq!(schema, SCHEMA_VERSION);
    Ok(())
}

#[test]
fn open_preserving_vectors_keeps_existing_embeddings_across_offline_text_updates() -> Result<()> {
    let directory = tempfile::tempdir().map_err(|e| RetrievalError::InvalidInput(e.to_string()))?;
    let path = directory.path().join("blocks.sqlite3");
    {
        let online = BlockRetriever::open(&path, RetrievalConfig::new(3, "bge-m3")?)?;
        online.replace_document(
            "notes/online.md",
            &[record(
                "notes/online.md",
                "L1",
                "线上服务 OOM 排障指南",
                "rev-1",
            )],
            &[vec![1.0, 0.0, 0.0]],
        )?;
    }

    // 模拟断网降级打开：fallback 维度与磁盘已有维度不同，但必须保留既有 3 维向量表。
    {
        let offline = BlockRetriever::open_preserving_vectors(
            &path,
            RetrievalConfig::new(1, "fts-bm25-only")?,
        )?;
        assert_eq!(offline.config().dimensions, 3);
        assert_eq!(offline.config().model_version, "bge-m3");
        offline.replace_document_text_only(
            "notes/offline.md",
            &[record(
                "notes/offline.md",
                "L5",
                "[Rust异步 > 取消安全]\n当 select! 分支被丢弃时 Future 直接析构",
                "rev-2",
            )],
        )?;

        // 自然中文无空格问句离线走 CJK FTS5 BM25 依然精准命中
        let hits =
            offline.text_search("请问Rust异步的取消安全要注意什么？", SearchOptions::new(4))?;
        assert!(!hits.is_empty());
        assert_eq!(hits[0].document_path, "notes/offline.md");

        let states = offline.document_states()?;
        assert!(states["notes/online.md"].all_vectors_current);
        assert!(!states["notes/offline.md"].all_vectors_current);
    }

    // 恢复联网后，notes/online.md 原有向量仍可直接参与 KNN 召回，无需重算
    let back_online = BlockRetriever::open(&path, RetrievalConfig::new(3, "bge-m3")?)?;
    let knn = back_online.hybrid_search(
        "completely-unmatched-keyword",
        &[1.0, 0.0, 0.0],
        SearchOptions {
            limit: 2,
            text_candidates: 0,
            vector_candidates: 2,
            rrf_k: 60.0,
        },
    )?;
    assert_eq!(knn.len(), 1);
    assert_eq!(knn[0].document_path, "notes/online.md");
    assert_eq!(knn[0].vector_rank, Some(1));
    Ok(())
}

#[test]
fn ollama_and_openai_model_suffixes_are_accepted_while_foreign_models_fail() {
    assert!(models_compatible(
        "nomic-embed-text",
        "nomic-embed-text:latest"
    ));
    assert!(models_compatible(
        "text-embedding-3-small",
        "text-embedding-3-small-20240125"
    ));
    assert!(models_compatible("BAAI/bge-m3", "bge-m3:latest"));
    assert!(!models_compatible("fixed-v1", "other-v1"));
}
