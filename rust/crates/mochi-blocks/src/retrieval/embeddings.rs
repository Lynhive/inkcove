use super::*;

/// 兼容 OpenAI `/embeddings` 接口的客户端。
///
/// `endpoint` 可以是完整的 `/embeddings` 地址，也可以是
/// `https://example.test/v1` 这样的 API 基础地址；后一种会自动补上
/// `/embeddings`。客户端不会默认读取环境变量中的密钥。调用方取得密钥后，
/// 可通过 [`OpenAiCompatibleEmbeddings::with_api_key`] 传入。
#[derive(Clone)]
pub struct OpenAiCompatibleEmbeddings {
    endpoint: String,
    model: String,
    dimensions: usize,
    api_key: Option<String>,
    agent: ureq::Agent,
}

impl fmt::Debug for OpenAiCompatibleEmbeddings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OpenAiCompatibleEmbeddings")
            .field("endpoint", &self.endpoint)
            .field("model", &self.model)
            .field("dimensions", &self.dimensions)
            .field("api_key", &self.api_key.as_ref().map(|_| "<redacted>"))
            .finish()
    }
}

impl OpenAiCompatibleEmbeddings {
    pub fn new(
        endpoint: impl Into<String>,
        model: impl Into<String>,
        dimensions: usize,
    ) -> std::result::Result<Self, EmbeddingError> {
        let endpoint = normalize_embeddings_endpoint(&endpoint.into())?;
        let model = model.into();
        if model.trim().is_empty() {
            return Err(EmbeddingError("embedding model must not be empty".into()));
        }
        if dimensions == 0 {
            return Err(EmbeddingError(
                "embedding dimensions must be greater than zero".into(),
            ));
        }
        validate_no_nul_embedding("model", &model)?;
        Ok(Self {
            endpoint,
            model,
            dimensions,
            api_key: None,
            agent: embeddings_agent(Duration::from_secs(30)),
        })
    }

    /// 设置调用方提供的 Bearer 令牌。`Debug` 输出和错误信息不会包含该令牌。
    pub fn with_api_key(mut self, api_key: impl Into<String>) -> Self {
        let key = api_key.into();
        if key.trim().is_empty() {
            self.api_key = None;
        } else {
            self.api_key = Some(key);
        }
        self
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.agent = embeddings_agent(timeout);
        self
    }

    pub fn endpoint(&self) -> &str {
        &self.endpoint
    }

    /// 枚举 OpenAI 兼容网关或本地 Ollama `/v1/models` 返回的模型标识列表。
    pub fn list_models(
        endpoint: impl Into<String>,
        api_key: Option<&str>,
        timeout: Duration,
    ) -> std::result::Result<Vec<String>, EmbeddingError> {
        let normalized = normalize_embeddings_endpoint(&endpoint.into())?;
        let models_url = format!(
            "{}/models",
            normalized
                .strip_suffix("/embeddings")
                .unwrap_or(&normalized)
                .trim_end_matches('/')
        );
        let agent = embeddings_agent(timeout);
        let mut request = agent.get(&models_url).header("Accept", "application/json");
        let authorization;
        if let Some(key) = api_key.map(str::trim).filter(|k| !k.is_empty()) {
            authorization = format!("Bearer {key}");
            request = request.header("Authorization", &authorization);
        }
        let mut response = request
            .call()
            .map_err(|error| EmbeddingError(format!("HTTP request failed: {error}")))?;
        if !response.status().is_success() {
            return Err(EmbeddingError(format!(
                "models endpoint returned HTTP {}",
                response.status().as_u16()
            )));
        }
        let body: Value = response
            .body_mut()
            .read_json()
            .map_err(|error| EmbeddingError(format!("reading models response failed: {error}")))?;
        let ids = body
            .get("data")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| item.get("id").and_then(Value::as_str))
                    .map(ToOwned::to_owned)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        Ok(ids)
    }

    /// 发送单条轻量探测文本以校验端点连通性并自动获知真实向量维度。
    pub fn probe(
        endpoint: impl Into<String>,
        model: impl Into<String>,
        api_key: Option<&str>,
        timeout: Duration,
    ) -> std::result::Result<Self, EmbeddingError> {
        let endpoint = normalize_embeddings_endpoint(&endpoint.into())?;
        let model = model.into();
        if model.trim().is_empty() {
            return Err(EmbeddingError("embedding model must not be empty".into()));
        }
        validate_no_nul_embedding("model", &model)?;
        let agent = embeddings_agent(timeout);
        let api_key = api_key
            .map(str::trim)
            .filter(|k| !k.is_empty())
            .map(ToOwned::to_owned);
        let payload = serde_json::json!({
            "input": "mochi",
            "model": model,
        });
        let body = send_embedding_request(&agent, &endpoint, api_key.as_deref(), &payload)?;
        let vec = parse_openai_embedding_response(&body, &model, None)?;
        Ok(Self {
            endpoint,
            model,
            dimensions: vec.len(),
            api_key,
            agent,
        })
    }

    /// 批量请求向量。若网关不支持数组 `input`（返回 400/422），自动退回逐条请求。
    pub fn embed_batch(
        &self,
        inputs: &[&str],
    ) -> std::result::Result<Vec<Vec<f32>>, EmbeddingError> {
        if inputs.is_empty() {
            return Ok(Vec::new());
        }
        if inputs.len() == 1 {
            return Ok(vec![self.embed(inputs[0])?]);
        }
        for input in inputs {
            if input.contains('\0') {
                return Err(EmbeddingError("embedding input contains NUL".into()));
            }
        }
        let payload = serde_json::json!({
            "input": inputs,
            "model": self.model,
        });
        let mut request = self
            .agent
            .post(&self.endpoint)
            .header("Content-Type", "application/json");
        let authorization;
        if let Some(api_key) = self.api_key.as_deref() {
            authorization = format!("Bearer {api_key}");
            request = request.header("Authorization", &authorization);
        }
        let mut response = request
            .send_json(&payload)
            .map_err(|error| EmbeddingError(format!("HTTP request failed: {error}")))?;
        let status = response.status();
        let body = response.body_mut().read_to_string().map_err(|error| {
            EmbeddingError(format!("reading embedding response failed: {error}"))
        })?;
        if matches!(status.as_u16(), 400 | 422) {
            let mut out = Vec::with_capacity(inputs.len());
            for input in inputs {
                out.push(self.embed(input)?);
            }
            return Ok(out);
        }
        if !status.is_success() {
            return Err(EmbeddingError(format!(
                "embedding endpoint returned HTTP {}: {}",
                status.as_u16(),
                truncate_for_error(&body),
            )));
        }
        parse_openai_embedding_batch_response(&body, &self.model, self.dimensions, inputs.len())
    }
}

impl EmbeddingProvider for OpenAiCompatibleEmbeddings {
    fn model_version(&self) -> &str {
        &self.model
    }

    fn dimensions(&self) -> usize {
        self.dimensions
    }

    fn embed(&self, input: &str) -> std::result::Result<Vec<f32>, EmbeddingError> {
        if input.contains('\0') {
            return Err(EmbeddingError("embedding input contains NUL".into()));
        }
        let payload = serde_json::json!({
            "input": input,
            "model": self.model,
        });
        let body = send_embedding_request(
            &self.agent,
            &self.endpoint,
            self.api_key.as_deref(),
            &payload,
        )?;
        parse_openai_embedding_response(&body, &self.model, Some(self.dimensions))
    }
}

pub(super) fn send_embedding_request(
    agent: &ureq::Agent,
    endpoint: &str,
    api_key: Option<&str>,
    payload: &Value,
) -> std::result::Result<String, EmbeddingError> {
    let mut request = agent
        .post(endpoint)
        .header("Content-Type", "application/json");
    let authorization;
    if let Some(api_key) = api_key {
        authorization = format!("Bearer {api_key}");
        request = request.header("Authorization", &authorization);
    }
    let mut response = request
        .send_json(payload)
        .map_err(|error| EmbeddingError(format!("HTTP request failed: {error}")))?;
    let status = response.status();
    let body = response
        .body_mut()
        .read_to_string()
        .map_err(|error| EmbeddingError(format!("reading embedding response failed: {error}")))?;
    if !status.is_success() {
        return Err(EmbeddingError(format!(
            "embedding endpoint returned HTTP {}: {}",
            status.as_u16(),
            truncate_for_error(&body),
        )));
    }
    Ok(body)
}

pub(super) fn embeddings_agent(timeout: Duration) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        // 保留一段响应正文，方便生成有用且长度受限的错误信息。
        .http_status_as_error(false)
        .build()
        .into()
}

pub(super) fn normalize_embeddings_endpoint(
    endpoint: &str,
) -> std::result::Result<String, EmbeddingError> {
    let endpoint = endpoint.trim().trim_end_matches('/');
    if endpoint.is_empty() {
        return Err(EmbeddingError(
            "embedding endpoint must not be empty".into(),
        ));
    }
    validate_no_nul_embedding("endpoint", endpoint)?;
    let lower = endpoint.to_ascii_lowercase();
    if !(lower.starts_with("https://") || lower.starts_with("http://")) {
        return Err(EmbeddingError(
            "embedding endpoint must use http:// or https://".into(),
        ));
    }
    // 不接受藏在 URL 中的凭据。认证信息应放在显式的 Bearer 令牌字段里，
    // 避免 URL 被记录时泄露凭据。
    let authority = endpoint
        .split_once("://")
        .map(|(_, rest)| rest.split('/').next().unwrap_or(rest))
        .unwrap_or_default();
    if authority.contains('@') {
        return Err(EmbeddingError(
            "embedding endpoint must not contain URL credentials".into(),
        ));
    }
    if lower.ends_with("/embeddings") {
        Ok(endpoint.to_owned())
    } else {
        Ok(format!("{endpoint}/embeddings"))
    }
}

pub(super) fn models_compatible(expected: &str, actual: &str) -> bool {
    let expected = expected.trim();
    let actual = actual.trim();
    if actual.is_empty() || expected.eq_ignore_ascii_case(actual) {
        return true;
    }
    fn strip_tag(s: &str) -> &str {
        s.strip_suffix(":latest").unwrap_or(s)
    }
    let exp = strip_tag(expected).to_ascii_lowercase();
    let act = strip_tag(actual).to_ascii_lowercase();
    if exp == act {
        return true;
    }
    let exp_leaf = exp.rsplit('/').next().unwrap_or(&exp);
    let act_leaf = act.rsplit('/').next().unwrap_or(&act);
    if exp_leaf == act_leaf {
        return true;
    }
    act_leaf
        .strip_prefix(exp_leaf)
        .is_some_and(|rest| rest.starts_with('-') || rest.starts_with(':'))
}

pub(super) fn parse_embedding_array(
    embedding: &[Value],
    expected_dimensions: Option<usize>,
) -> std::result::Result<Vec<f32>, EmbeddingError> {
    if embedding.is_empty() {
        return Err(EmbeddingError(
            "embedding response returned empty vector".into(),
        ));
    }
    if let Some(expected_dimensions) = expected_dimensions {
        if embedding.len() != expected_dimensions {
            return Err(EmbeddingError(format!(
                "embedding response dimension mismatch: expected {expected_dimensions}, got {}",
                embedding.len()
            )));
        }
    }
    let mut values = Vec::with_capacity(embedding.len());
    for (index, value) in embedding.iter().enumerate() {
        let number = value
            .as_f64()
            .ok_or_else(|| EmbeddingError(format!("embedding element {index} is not a number")))?;
        let number = number as f32;
        if !number.is_finite() {
            return Err(EmbeddingError(format!(
                "embedding element {index} is not finite"
            )));
        }
        values.push(number);
    }
    Ok(values)
}

pub(super) fn parse_openai_embedding_response(
    body: &str,
    expected_model: &str,
    expected_dimensions: Option<usize>,
) -> std::result::Result<Vec<f32>, EmbeddingError> {
    let value: Value = serde_json::from_str(body)
        .map_err(|error| EmbeddingError(format!("invalid embedding JSON: {error}")))?;
    if let Some(model) = value.get("model").and_then(Value::as_str) {
        if !models_compatible(expected_model, model) {
            return Err(EmbeddingError(format!(
                "embedding response model mismatch: expected {expected_model}, got {model}"
            )));
        }
    }
    let embedding = value
        .get("data")
        .and_then(Value::as_array)
        .and_then(|data| data.first())
        .and_then(|item| item.get("embedding"))
        .and_then(Value::as_array)
        .ok_or_else(|| EmbeddingError("embedding response has no data[0].embedding".into()))?;
    parse_embedding_array(embedding, expected_dimensions)
}

pub(super) fn parse_openai_embedding_batch_response(
    body: &str,
    expected_model: &str,
    expected_dimensions: usize,
    expected_count: usize,
) -> std::result::Result<Vec<Vec<f32>>, EmbeddingError> {
    let value: Value = serde_json::from_str(body)
        .map_err(|error| EmbeddingError(format!("invalid embedding JSON: {error}")))?;
    if let Some(model) = value.get("model").and_then(Value::as_str) {
        if !models_compatible(expected_model, model) {
            return Err(EmbeddingError(format!(
                "embedding response model mismatch: expected {expected_model}, got {model}"
            )));
        }
    }
    let data = value
        .get("data")
        .and_then(Value::as_array)
        .ok_or_else(|| EmbeddingError("embedding response has no data array".into()))?;
    if data.len() != expected_count {
        return Err(EmbeddingError(format!(
            "embedding batch count mismatch: expected {expected_count}, got {}",
            data.len()
        )));
    }
    let mut indexed = Vec::with_capacity(data.len());
    for (pos, item) in data.iter().enumerate() {
        let idx = item
            .get("index")
            .and_then(Value::as_u64)
            .map(|n| n as usize)
            .unwrap_or(pos);
        let arr = item
            .get("embedding")
            .and_then(Value::as_array)
            .ok_or_else(|| {
                EmbeddingError(format!("embedding response item {pos} missing vector"))
            })?;
        indexed.push((idx, parse_embedding_array(arr, Some(expected_dimensions))?));
    }
    indexed.sort_by_key(|(idx, _)| *idx);
    Ok(indexed.into_iter().map(|(_, vec)| vec).collect())
}
