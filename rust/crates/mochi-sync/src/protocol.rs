//! 同步协议 v1 的 HTTP 客户端实现，字段定义严格遵循规范文档 `sync-server/docs/PROTOCOL.md`。
//!
//! 除 `/v1/info` 外的所有请求均使用设备 Ed25519 私钥签名。
//! 瞬时故障（网络错误、429、503 及 5xx）采用带抖动的指数退避重试；
//! 所有变更类接口均具备幂等性或受 CAS 条件保护，可安全重试。
use std::fmt;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{bail, ensure, Context, Result};
use rand_core::{OsRng, RngCore};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::crypto;
use crate::keys::DeviceKeys;
use crate::objects::{base64_bytes, Envelope};

pub const PROTOCOL_VERSION: u32 = 1;
const MAX_ATTEMPTS: u32 = 5;
const MAX_RESPONSE_BYTES: u64 = 64 * 1024 * 1024;
const MISSING_RECORD: u32 = u32::MAX;

/// Validates a server address and returns it without a trailing slash.
///
/// Only `https://` is accepted, except `http://` to the local machine (for a
/// server on the same computer or in development). Paths, credentials, queries
/// and fragments are refused: a path prefix would change the signed request
/// path behind a reverse proxy, and credentials in URLs leak into logs.
pub fn normalize_server_url(text: &str) -> Result<String> {
    let url = url::Url::parse(text.trim()).context("the server address is not a valid URL")?;
    let loopback = match url.host() {
        Some(url::Host::Domain(host)) => host.eq_ignore_ascii_case("localhost"),
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        None => bail!("the server address has no host"),
    };
    match url.scheme() {
        "https" => {}
        "http" if loopback => {}
        "http" => bail!("the server must use https:// (http:// is allowed only for localhost)"),
        _ => bail!("the server address must start with https://"),
    }
    ensure!(
        url.username().is_empty() && url.password().is_none(),
        "the server address must not contain a user name or password"
    );
    ensure!(
        matches!(url.path(), "" | "/") && url.query().is_none() && url.fragment().is_none(),
        "the server address must not contain a path, query or fragment"
    );
    Ok(url.as_str().trim_end_matches('/').to_owned())
}

/// Error response from the server (PROTOCOL.md "Errors").
#[derive(Debug, Clone)]
pub struct ApiError {
    pub status: u16,
    pub code: String,
    pub message: String,
    /// The whole response body, for code-specific fields (`conflicts`, `missing`, …).
    pub body: Value,
}

impl ApiError {
    fn from_reply(status: u16, body: &[u8]) -> Self {
        let body: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
        let error = &body["error"];
        Self {
            status,
            code: error["code"].as_str().unwrap_or("http_error").to_owned(),
            message: error["message"]
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| format!("HTTP {status}")),
            body,
        }
    }

    fn retryable(&self) -> bool {
        matches!(self.status, 429 | 500 | 502 | 503 | 504) && self.code != "corrupt_blob"
    }

    pub fn conflicts(&self) -> Vec<CommitConflict> {
        serde_json::from_value(self.body["conflicts"].clone()).unwrap_or_default()
    }
}

impl fmt::Display for ApiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "server error {} ({}): {}",
            self.status, self.code, self.message
        )
    }
}

impl std::error::Error for ApiError {}

/// Returns the server error code if `error` came from the server.
pub fn api_code(error: &anyhow::Error) -> Option<&str> {
    error.downcast_ref::<ApiError>().map(|e| e.code.as_str())
}

/// The server could not be reached, or the connection broke mid-request.
#[derive(Debug, Clone)]
pub struct NetworkError(pub String);

impl fmt::Display for NetworkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "network error: {}", self.0)
    }
}

impl std::error::Error for NetworkError {}

/// The run was cancelled (pause, disconnect, shutdown).
#[derive(Debug, Clone, Copy)]
pub struct Cancelled;

impl fmt::Display for Cancelled {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("sync was cancelled")
    }
}

impl std::error::Error for Cancelled {}

#[derive(Debug, Clone, Deserialize)]
pub struct Limits {
    pub max_chunk_bytes: u64,
    pub max_pack_bytes: u64,
    pub max_commit_bytes: u64,
    pub max_commit_entries: usize,
    pub max_revision_bytes: u64,
    pub max_chunk_refs: usize,
    pub max_batch_ids: usize,
    pub max_page_changes: usize,
    pub max_keyring_bytes: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_chunk_bytes: 1 << 20,
            max_pack_bytes: 8 << 20,
            max_commit_bytes: 16 << 20,
            max_commit_entries: 1000,
            max_revision_bytes: 4 << 20,
            max_chunk_refs: 65536,
            max_batch_ids: 1000,
            max_page_changes: 1000,
            max_keyring_bytes: 64 << 10,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct ServerInfo {
    pub name: String,
    pub version: String,
    pub protocols: Vec<u32>,
    pub server_time: i64,
    pub limits: Limits,
}

#[derive(Debug, Clone, Deserialize)]
pub struct DeviceInfo {
    pub id: String,
    pub name: String,
    pub signing_key: String,
    pub agreement_key: String,
    pub created: i64,
    pub last_seen: i64,
    pub revoked: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct DeviceList {
    pub devices: Vec<DeviceInfo>,
    #[serde(rename = "self")]
    pub self_id: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct VaultInfo {
    pub id: String,
    pub created: i64,
    pub seq: i64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SlotInfo {
    pub slot: String,
    pub generation: i64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct KeyringSlot {
    pub slot: String,
    #[serde(with = "base64_bytes")]
    pub blob: Vec<u8>,
    pub generation: i64,
}

/// A downloaded chunk: id and encrypted data, or `None` if the vault lacks it.
pub type FetchedChunk = ([u8; 32], Option<Vec<u8>>);

/// One keyring write: `blob: None` deletes the slot. `expected` is the slot's
/// current generation (0 when it does not exist yet).
#[derive(Debug, Clone)]
pub struct KeyringWrite {
    pub slot: String,
    pub blob: Option<Vec<u8>>,
    pub expected: i64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Change {
    pub seq: i64,
    #[serde(flatten)]
    pub envelope: Envelope,
    pub device_id: String,
    pub created: i64,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Feed {
    pub changes: Vec<Change>,
    pub next: i64,
    pub more: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CommitResult {
    pub seq: i64,
    #[serde(default)]
    pub replayed: bool,
}

/// A file whose head moved since the client read it (`409 conflict`).
#[derive(Debug, Clone, Deserialize)]
pub struct CommitConflict {
    pub file_key: String,
    pub head: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PairingInfo {
    pub id: String,
    pub state: String,
    pub device: DeviceInfo,
    #[serde(default)]
    pub approver: Option<DeviceInfo>,
    pub created: i64,
    pub expires: i64,
}

#[derive(Clone)]
struct Identity {
    device_id: String,
    keys: Arc<DeviceKeys>,
}

enum Signer<'a> {
    None,
    Device,
    Enroll(&'a DeviceKeys),
}

struct Reply {
    status: u16,
    retry_after: Option<u64>,
    body: Vec<u8>,
}

/// A connection to one sync server, optionally authenticated as a device.
#[derive(Clone)]
pub struct Client {
    agent: ureq::Agent,
    base: String,
    identity: Option<Identity>,
    clock_offset: Arc<AtomicI64>,
    cancel: Arc<AtomicBool>,
}

impl Client {
    pub fn new(server_url: &str) -> Result<Self> {
        let mut builder = ureq::Agent::config_builder()
            .http_status_as_error(false)
            // A redirect would resend a signed request somewhere else.
            .max_redirects(0)
            .timeout_connect(Some(Duration::from_secs(15)))
            .timeout_recv_response(Some(Duration::from_secs(60)))
            .timeout_send_body(Some(Duration::from_secs(180)))
            .timeout_recv_body(Some(Duration::from_secs(180)))
            .user_agent(concat!("mochi-sync/", env!("CARGO_PKG_VERSION")));
        #[cfg(feature = "native-tls")]
        {
            builder = builder.tls_config(
                ureq::tls::TlsConfig::builder()
                    .provider(ureq::tls::TlsProvider::NativeTls)
                    .build(),
            );
        }
        #[cfg(all(not(feature = "native-tls"), feature = "rustls"))]
        {
            builder = builder.tls_config(
                ureq::tls::TlsConfig::builder()
                    .provider(ureq::tls::TlsProvider::Rustls)
                    .build(),
            );
        }
        let agent: ureq::Agent = builder.build().into();
        Ok(Self {
            agent,
            base: normalize_server_url(server_url)?,
            identity: None,
            clock_offset: Arc::new(AtomicI64::new(0)),
            cancel: Arc::new(AtomicBool::new(false)),
        })
    }

    pub fn with_device(mut self, device_id: &str, keys: Arc<DeviceKeys>) -> Result<Self> {
        crypto::from_hex::<16>(device_id).context("invalid device id")?;
        self.identity = Some(Identity {
            device_id: device_id.to_owned(),
            keys,
        });
        Ok(self)
    }

    /// Requests check this flag between attempts and while backing off.
    pub fn with_cancel(mut self, cancel: Arc<AtomicBool>) -> Self {
        self.cancel = cancel;
        self
    }

    pub fn base_url(&self) -> &str {
        &self.base
    }

    pub fn device_id(&self) -> Option<&str> {
        self.identity.as_ref().map(|id| id.device_id.as_str())
    }

    // ---- Endpoints ----

    pub fn info(&self) -> Result<ServerInfo> {
        let reply = self.request("GET", "/v1/info", "", None, Signer::None)?;
        let info: ServerInfo = parse(&reply)?;
        ensure!(
            info.protocols.contains(&PROTOCOL_VERSION),
            "the server does not support sync protocol {PROTOCOL_VERSION}; update Mochi or the server"
        );
        self.clock_offset
            .store(info.server_time - unix_now(), Ordering::Relaxed);
        Ok(info)
    }

    /// Redeems an enrollment token. Returns `(device_id, account_id)`.
    pub fn enroll(&self, token: &str, name: &str, keys: &DeviceKeys) -> Result<(String, String)> {
        #[derive(Deserialize)]
        struct Enrolled {
            device_id: String,
            account_id: String,
        }
        let public = keys.public();
        let body = serde_json::json!({
            "token": token,
            "name": name,
            "signing_key": crypto::hex(&public.signing),
            "agreement_key": crypto::hex(&public.agreement),
        });
        let reply = self.request(
            "POST",
            "/v1/enroll",
            "",
            Some(json(&body)),
            Signer::Enroll(keys),
        )?;
        let enrolled: Enrolled = parse(&reply)?;
        crypto::from_hex::<16>(&enrolled.device_id).context("server returned a bad device id")?;
        crypto::from_hex::<16>(&enrolled.account_id).context("server returned a bad account id")?;
        Ok((enrolled.device_id, enrolled.account_id))
    }

    pub fn devices(&self) -> Result<DeviceList> {
        parse(&self.request("GET", "/v1/devices", "", None, Signer::Device)?)
    }

    pub fn revoke_device(&self, device_id: &str) -> Result<()> {
        crypto::from_hex::<16>(device_id).context("invalid device id")?;
        self.request(
            "DELETE",
            &format!("/v1/devices/{device_id}"),
            "",
            None,
            Signer::Device,
        )?;
        Ok(())
    }

    /// Issues an enrollment token for another device of the same account.
    pub fn issue_token(&self, ttl_seconds: i64) -> Result<(String, i64)> {
        #[derive(Deserialize)]
        struct Issued {
            token: String,
            expires: i64,
        }
        let body = serde_json::json!({ "ttl_seconds": ttl_seconds });
        let issued: Issued = parse(&self.request(
            "POST",
            "/v1/devices/tokens",
            "",
            Some(json(&body)),
            Signer::Device,
        )?)?;
        Ok((issued.token, issued.expires))
    }

    pub fn create_vault(&self, vault_id: &str) -> Result<VaultInfo> {
        let body = serde_json::json!({ "vault_id": vault_id });
        parse(&self.request("POST", "/v1/vaults", "", Some(json(&body)), Signer::Device)?)
    }

    pub fn vaults(&self) -> Result<Vec<VaultInfo>> {
        #[derive(Deserialize)]
        struct List {
            vaults: Vec<VaultInfo>,
        }
        Ok(parse::<List>(&self.request("GET", "/v1/vaults", "", None, Signer::Device)?)?.vaults)
    }

    pub fn keyring_slots(&self, vault: &str) -> Result<Vec<SlotInfo>> {
        #[derive(Deserialize)]
        struct List {
            slots: Vec<SlotInfo>,
        }
        let path = format!("/v1/vaults/{}/keyrings", short(vault)?);
        Ok(parse::<List>(&self.request("GET", &path, "", None, Signer::Device)?)?.slots)
    }

    /// Reads one wrapped keyring. `Ok(None)` if the slot does not exist.
    pub fn keyring(&self, vault: &str, slot: &str) -> Result<Option<KeyringSlot>> {
        ensure!(
            slot.bytes().all(|b| b.is_ascii_alphanumeric() || b == b':'),
            "invalid keyring slot"
        );
        let path = format!("/v1/vaults/{}/keyrings/{slot}", short(vault)?);
        match self.request("GET", &path, "", None, Signer::Device) {
            Ok(reply) => Ok(Some(parse(&reply)?)),
            Err(error) if api_code(&error) == Some("not_found") => Ok(None),
            Err(error) => Err(error),
        }
    }

    pub fn write_keyrings(&self, vault: &str, writes: &[KeyringWrite]) -> Result<()> {
        #[derive(Serialize)]
        struct Write<'a> {
            slot: &'a str,
            blob: Option<String>,
            expected: i64,
        }
        use base64::Engine;
        let writes: Vec<Write> = writes
            .iter()
            .map(|w| Write {
                slot: &w.slot,
                blob: w
                    .blob
                    .as_ref()
                    .map(|b| base64::engine::general_purpose::STANDARD.encode(b)),
                expected: w.expected,
            })
            .collect();
        let path = format!("/v1/vaults/{}/keyrings", short(vault)?);
        let body = serde_json::json!({ "writes": writes });
        self.request("POST", &path, "", Some(json(&body)), Signer::Device)?;
        Ok(())
    }

    pub fn create_pairing(&self, vault: &str) -> Result<PairingInfo> {
        let path = format!("/v1/vaults/{}/pairings", short(vault)?);
        parse(&self.request("POST", &path, "", None, Signer::Device)?)
    }

    pub fn list_pairings(&self, vault: &str) -> Result<Vec<PairingInfo>> {
        #[derive(Deserialize)]
        struct List {
            #[serde(default)]
            pairings: Vec<PairingInfo>,
        }
        let path = format!("/v1/vaults/{}/pairings", short(vault)?);
        Ok(parse::<List>(&self.request("GET", &path, "", None, Signer::Device)?)?.pairings)
    }

    pub fn get_pairing(&self, vault: &str, id: &str) -> Result<PairingInfo> {
        let path = format!("/v1/vaults/{}/pairings/{}", short(vault)?, short(id)?);
        parse(&self.request("GET", &path, "", None, Signer::Device)?)
    }

    pub fn advance_pairing(&self, vault: &str, id: &str, action: &str) -> Result<()> {
        ensure!(
            matches!(action, "claim" | "approve" | "reject"),
            "invalid pairing action"
        );
        let path = format!(
            "/v1/vaults/{}/pairings/{}/{}",
            short(vault)?,
            short(id)?,
            action
        );
        self.request("POST", &path, "", None, Signer::Device)?;
        Ok(())
    }

    /// Returns the subset of `ids` the vault does not have yet.
    pub fn missing_chunks(&self, vault: &str, ids: &[String]) -> Result<Vec<String>> {
        #[derive(Deserialize)]
        struct Missing {
            missing: Vec<String>,
        }
        let path = format!("/v1/vaults/{}/chunks/missing", short(vault)?);
        let body = serde_json::json!({ "ids": ids });
        let missing: Missing =
            parse(&self.request("POST", &path, "", Some(json(&body)), Signer::Device)?)?;
        let asked: std::collections::HashSet<&String> = ids.iter().collect();
        ensure!(
            missing.missing.iter().all(|id| asked.contains(id)),
            "the server reported chunks that were not requested"
        );
        Ok(missing.missing)
    }

    /// Uploads several encrypted chunks in one request.
    pub fn upload_pack(&self, vault: &str, records: &[([u8; 32], Vec<u8>)]) -> Result<()> {
        let mut body = Vec::new();
        for (id, data) in records {
            body.extend_from_slice(id);
            body.extend_from_slice(&u32::try_from(data.len())?.to_be_bytes());
            body.extend_from_slice(data);
        }
        let path = format!("/v1/vaults/{}/chunks/pack", short(vault)?);
        self.request("POST", &path, "", Some(binary(body)), Signer::Device)?;
        Ok(())
    }

    /// Downloads chunks. The result may hold fewer records than requested
    /// (the server caps the response size); `None` marks a chunk the vault lacks.
    pub fn fetch_chunks(&self, vault: &str, ids: &[[u8; 32]]) -> Result<Vec<FetchedChunk>> {
        let hex: Vec<String> = ids.iter().map(|id| crypto::hex(id)).collect();
        let path = format!("/v1/vaults/{}/chunks/fetch", short(vault)?);
        let body = serde_json::json!({ "ids": hex });
        let reply = self.request("POST", &path, "", Some(json(&body)), Signer::Device)?;
        let asked: std::collections::HashSet<&[u8; 32]> = ids.iter().collect();
        let mut records = Vec::new();
        let mut rest = reply.body.as_slice();
        while !rest.is_empty() {
            ensure!(rest.len() >= 36, "truncated chunk pack");
            let mut id = [0u8; 32];
            id.copy_from_slice(&rest[..32]);
            ensure!(
                asked.contains(&id),
                "the server sent a chunk that was not requested"
            );
            let len = u32::from_be_bytes([rest[32], rest[33], rest[34], rest[35]]);
            rest = &rest[36..];
            if len == MISSING_RECORD {
                records.push((id, None));
                continue;
            }
            let len = len as usize;
            ensure!(rest.len() >= len, "truncated chunk pack");
            records.push((id, Some(rest[..len].to_vec())));
            rest = &rest[len..];
        }
        Ok(records)
    }

    /// Atomic compare-and-swap commit. A `409 conflict` comes back as an
    /// [`ApiError`] whose body lists the conflicting files.
    pub fn commit(
        &self,
        vault: &str,
        commit_id: &str,
        entries: &[Envelope],
    ) -> Result<CommitResult> {
        crypto::from_hex::<16>(commit_id).context("invalid commit id")?;
        let path = format!("/v1/vaults/{}/commits", short(vault)?);
        let body = serde_json::json!({ "commit_id": commit_id, "entries": entries });
        parse(&self.request("POST", &path, "", Some(json(&body)), Signer::Device)?)
    }

    pub fn changes(&self, vault: &str, since: i64, limit: usize) -> Result<Feed> {
        ensure!(since >= 0, "invalid checkpoint");
        let path = format!("/v1/vaults/{}/changes", short(vault)?);
        let query = format!("since={since}&limit={limit}");
        let feed: Feed = parse(&self.request("GET", &path, &query, None, Signer::Device)?)?;
        ensure!(
            feed.next >= since,
            "the server moved the change feed backwards"
        );
        let mut last = since;
        for change in &feed.changes {
            ensure!(
                change.seq > since && change.seq >= last && change.seq <= feed.next,
                "the change feed is out of order"
            );
            last = change.seq;
        }
        Ok(feed)
    }

    // ---- Transport ----

    fn request(
        &self,
        method: &'static str,
        path: &str,
        query: &str,
        body: Option<(Vec<u8>, &'static str)>,
        signer: Signer,
    ) -> Result<Reply> {
        let mut attempt = 0;
        let mut corrected_clock = false;
        loop {
            self.check_cancelled()?;
            let outcome = self.send_once(method, path, query, body.as_ref(), &signer);
            let wait = match outcome {
                Ok(reply) if (200..300).contains(&reply.status) => return Ok(reply),
                Ok(reply) => {
                    let error = ApiError::from_reply(reply.status, &reply.body);
                    if error.code == "clock_skew" && !corrected_clock {
                        if let Some(server_time) = error.body["server_time"].as_i64() {
                            self.clock_offset
                                .store(server_time - unix_now(), Ordering::Relaxed);
                            corrected_clock = true;
                            continue;
                        }
                    }
                    if !error.retryable() || attempt + 1 >= MAX_ATTEMPTS {
                        return Err(error.into());
                    }
                    backoff(attempt, reply.retry_after)
                }
                Err(error) => {
                    if attempt + 1 >= MAX_ATTEMPTS {
                        return Err(error);
                    }
                    backoff(attempt, None)
                }
            };
            attempt += 1;
            self.sleep(wait)?;
        }
    }

    fn send_once(
        &self,
        method: &'static str,
        path: &str,
        query: &str,
        body: Option<&(Vec<u8>, &'static str)>,
        signer: &Signer,
    ) -> Result<Reply> {
        let url = if query.is_empty() {
            format!("{}{path}", self.base)
        } else {
            format!("{}{path}?{query}", self.base)
        };
        let payload: &[u8] = body.map(|(bytes, _)| bytes.as_slice()).unwrap_or_default();
        let mut headers = vec![("Mochi-Sync-Protocol", PROTOCOL_VERSION.to_string())];
        let signing = match signer {
            Signer::None => None,
            Signer::Device => {
                let identity = self
                    .identity
                    .as_ref()
                    .context("this device is not enrolled with the server")?;
                Some((identity.device_id.as_str(), &*identity.keys))
            }
            Signer::Enroll(keys) => Some(("enroll", *keys)),
        };
        if let Some((device, keys)) = signing {
            let timestamp = (unix_now() + self.clock_offset.load(Ordering::Relaxed)).to_string();
            let nonce = crypto::hex(&crypto::random_bytes::<16>());
            let canonical =
                canonical_request(method, path, query, payload, &timestamp, &nonce, device);
            headers.push(("Mochi-Device", device.to_owned()));
            headers.push(("Mochi-Timestamp", timestamp));
            headers.push(("Mochi-Nonce", nonce));
            headers.push((
                "Mochi-Signature",
                crypto::hex(&keys.sign(canonical.as_bytes())),
            ));
        }
        let response = match (method, body) {
            ("GET", None) => {
                let mut request = self.agent.get(&url);
                for (name, value) in &headers {
                    request = request.header(*name, value);
                }
                request.call()
            }
            ("DELETE", None) => {
                let mut request = self.agent.delete(&url);
                for (name, value) in &headers {
                    request = request.header(*name, value);
                }
                request.call()
            }
            ("POST" | "PUT", body) => {
                let mut request = if method == "POST" {
                    self.agent.post(&url)
                } else {
                    self.agent.put(&url)
                };
                for (name, value) in &headers {
                    request = request.header(*name, value);
                }
                match body {
                    Some((bytes, content_type)) => request
                        .header("Content-Type", *content_type)
                        .send(bytes.as_slice()),
                    None => request.send_empty(),
                }
            }
            _ => bail!("unsupported request {method} with body"),
        };
        let mut response = response.map_err(|error| NetworkError(error.to_string()))?;
        let status = response.status().as_u16();
        let retry_after = response
            .headers()
            .get("Retry-After")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.trim().parse().ok());
        let body = response
            .body_mut()
            .with_config()
            .limit(MAX_RESPONSE_BYTES)
            .read_to_vec()
            .map_err(|error| NetworkError(format!("while reading the response: {error}")))?;
        Ok(Reply {
            status,
            retry_after,
            body,
        })
    }

    fn check_cancelled(&self) -> Result<()> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(Cancelled.into());
        }
        Ok(())
    }

    fn sleep(&self, total: Duration) -> Result<()> {
        let step = Duration::from_millis(100);
        let mut waited = Duration::ZERO;
        while waited < total {
            self.check_cancelled()?;
            std::thread::sleep(step.min(total - waited));
            waited += step;
        }
        self.check_cancelled()
    }
}

/// The string a device signs (PROTOCOL.md "Request signing").
pub fn canonical_request(
    method: &str,
    path: &str,
    query: &str,
    body: &[u8],
    timestamp: &str,
    nonce: &str,
    device: &str,
) -> String {
    format!(
        "mochi-sync request v1\n{method}\n{path}\n{query}\n{}\n{timestamp}\n{nonce}\n{device}",
        crypto::hex(&crypto::sha256(body))
    )
}

fn backoff(attempt: u32, retry_after: Option<u64>) -> Duration {
    if let Some(seconds) = retry_after {
        return Duration::from_secs(seconds.clamp(1, 60));
    }
    let base = 500u64 << attempt.min(6);
    let jitter = u64::from(OsRng.next_u32()) % (base / 2 + 1);
    Duration::from_millis(base + jitter)
}

fn unix_now() -> i64 {
    mochi_platform::time::unix_now_secs_i64()
}

fn short(id: &str) -> Result<&str> {
    crypto::from_hex::<16>(id).context("invalid vault id")?;
    Ok(id)
}

fn json(value: &Value) -> (Vec<u8>, &'static str) {
    (
        serde_json::to_vec(value).expect("JSON values serialize"),
        "application/json",
    )
}

fn binary(bytes: Vec<u8>) -> (Vec<u8>, &'static str) {
    (bytes, "application/octet-stream")
}

fn parse<T: serde::de::DeserializeOwned>(reply: &Reply) -> Result<T> {
    serde_json::from_slice(&reply.body).context("the server sent an invalid response")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_urls_require_tls_except_on_this_machine() {
        assert_eq!(
            normalize_server_url(" https://sync.example.com/ ").unwrap(),
            "https://sync.example.com"
        );
        assert_eq!(
            normalize_server_url("https://sync.example.com:8443").unwrap(),
            "https://sync.example.com:8443"
        );
        assert!(normalize_server_url("http://localhost:8080").is_ok());
        assert!(normalize_server_url("http://127.0.0.1:8080").is_ok());
        assert!(normalize_server_url("http://[::1]:8080").is_ok());
        for bad in [
            "http://sync.example.com",
            "ftp://sync.example.com",
            "https://user:pw@sync.example.com",
            "https://sync.example.com/prefix",
            "https://sync.example.com/?x=1",
            "https://sync.example.com/#x",
            "sync.example.com",
            "http://localhost.evil.com",
        ] {
            assert!(normalize_server_url(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn canonical_request_matches_the_protocol() {
        let text = canonical_request("GET", "/v1/vaults", "", b"", "1700000000", "ab", "dev");
        assert_eq!(
            text,
            "mochi-sync request v1\nGET\n/v1/vaults\n\n\
             e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855\n1700000000\nab\ndev"
        );
    }

    #[test]
    fn backoff_grows_and_honours_retry_after() {
        assert!(backoff(0, None) >= Duration::from_millis(500));
        assert!(backoff(0, None) <= Duration::from_millis(750));
        assert!(backoff(3, None) >= Duration::from_millis(4000));
        assert_eq!(backoff(9, Some(5)), Duration::from_secs(5));
        assert_eq!(backoff(0, Some(900)), Duration::from_secs(60));
    }

    #[test]
    fn errors_parse_codes_and_extra_fields() {
        let body = br#"{"error":{"code":"conflict","message":"head moved","request_id":"x"},"conflicts":[{"file_key":"a","head":""}]}"#;
        let error = ApiError::from_reply(409, body);
        assert_eq!(error.code, "conflict");
        assert_eq!(error.body["conflicts"][0]["head"], "");
        assert!(!error.retryable());
        assert!(ApiError::from_reply(503, b"not json").retryable());
        assert!(!ApiError::from_reply(500, br#"{"error":{"code":"corrupt_blob"}}"#).retryable());
    }
}
