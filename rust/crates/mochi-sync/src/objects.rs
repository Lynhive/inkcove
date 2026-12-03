//! 加密文件修订版本及其服务端可见信封结构（`DESIGN.md` §4.2）。
use std::collections::BTreeSet;

use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::chunker::ChunkId;
use crate::crypto;
use crate::keys::{Keyring, VaultId};
use crate::paths;

/// Random id of a file or folder, stable across renames and moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct FileId(#[serde(with = "hex16")] pub [u8; 16]);

impl FileId {
    /// The workspace root; never has a revision of its own.
    pub const ROOT: Self = Self([0; 16]);

    pub fn random() -> Self {
        loop {
            let id = Self(crypto::random_bytes());
            if id != Self::ROOT {
                return id;
            }
        }
    }
    pub fn hex(&self) -> String {
        crypto::hex(&self.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    File,
    Folder,
}

/// Plaintext of one revision. Unknown fields written by newer clients are kept
/// in `extra` and written back unchanged.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RevisionData {
    pub format: u8,
    pub file_id: FileId,
    pub parent_id: FileId,
    pub name: String,
    pub kind: Kind,
    #[serde(default)]
    pub deleted: bool,
    #[serde(default)]
    pub size: u64,
    /// Keyed digest of the whole content (hex); empty for folders and tombstones.
    #[serde(default)]
    pub digest: String,
    #[serde(default)]
    pub chunks: Vec<String>,
    #[serde(default)]
    pub mtime_ms: i64,
    pub author_device: String,
    pub created_ms: i64,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

pub const REVISION_FORMAT: u8 = 1;
pub const MAX_CHUNKS_PER_FILE: usize = 64 * 1024;

impl RevisionData {
    pub fn validate(&self) -> Result<()> {
        ensure!(self.format >= 1, "invalid revision format");
        ensure!(self.file_id != FileId::ROOT, "the root has no revisions");
        ensure!(
            self.file_id != self.parent_id,
            "an entry cannot be its own parent"
        );
        ensure!(
            paths::validate_name(&self.name)? == self.name,
            "revision names must be NFC-normalized"
        );
        ensure!(self.chunks.len() <= MAX_CHUNKS_PER_FILE, "too many chunks");
        if self.kind == Kind::Folder || self.deleted {
            ensure!(
                self.chunks.is_empty() && self.size == 0,
                "folders and tombstones have no content"
            );
        }
        for chunk in &self.chunks {
            crypto::from_hex::<32>(chunk)?;
        }
        Ok(())
    }

    pub fn chunk_ids(&self) -> Result<Vec<ChunkId>> {
        self.chunks.iter().map(|c| crypto::from_hex(c)).collect()
    }
}

/// Keyed, opaque per-file identifier the server uses for compare-and-swap.
pub fn file_key(keyring: &Keyring, id: &FileId) -> [u8; 32] {
    crypto::hmac(keyring.stable().file_key.as_ref(), &[b"file\0", &id.0])
}

/// Keyed digest of complete file content; equal content ⇒ equal digest.
pub fn content_digest(keyring: &Keyring, chunks: &[ChunkId]) -> [u8; 32] {
    let mut parts: Vec<&[u8]> = vec![b"content\0"];
    parts.extend(chunks.iter().map(|c| c.as_slice()));
    crypto::hmac(keyring.stable().digest.as_ref(), &parts)
}

/// What the server stores and indexes for a revision. Field names follow the
/// server protocol (snake_case), unlike the encrypted payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Envelope {
    #[serde(with = "hex32")]
    pub file_key: [u8; 32],
    #[serde(with = "hex32")]
    pub rev_id: [u8; 32],
    /// `""` on the wire when the file is being created.
    #[serde(default, with = "opt_hex32")]
    pub parent_rev: Option<[u8; 32]>,
    pub chunk_refs: Vec<String>,
    /// Encrypted [`RevisionData`] (standard base64 on the wire).
    #[serde(with = "base64_bytes")]
    pub blob: Vec<u8>,
}

fn associated_data(
    vault: &VaultId,
    key: &[u8; 32],
    parent: Option<&[u8; 32]>,
    epoch: u32,
) -> Vec<u8> {
    let mut aad = b"mochi-sync revision v1\0".to_vec();
    aad.extend_from_slice(&vault.0);
    aad.extend_from_slice(key);
    aad.extend_from_slice(parent.unwrap_or(&[0; 32]));
    aad.extend_from_slice(&epoch.to_be_bytes());
    aad
}

pub fn seal_revision(
    keyring: &Keyring,
    vault: &VaultId,
    parent_rev: Option<[u8; 32]>,
    data: &RevisionData,
) -> Result<Envelope> {
    data.validate()?;
    let key = file_key(keyring, &data.file_id);
    let keys = keyring.current_subkeys();
    let plain = serde_json::to_vec(data)?;
    let mut blob = keys.epoch.to_be_bytes().to_vec();
    blob.extend(crypto::seal(
        &keys.meta,
        &plain,
        &associated_data(vault, &key, parent_rev.as_ref(), keys.epoch),
    ));
    let mut chunk_refs = data.chunks.clone();
    chunk_refs.sort();
    chunk_refs.dedup();
    Ok(Envelope {
        file_key: key,
        rev_id: crypto::sha256(&blob),
        parent_rev,
        chunk_refs,
        blob,
    })
}

/// Opens an envelope from the server and checks every binding the server could
/// have tampered with: content address, vault, file key, parent link and the
/// declared chunk references.
pub fn open_revision(
    keyring: &Keyring,
    vault: &VaultId,
    envelope: &Envelope,
) -> Result<RevisionData> {
    ensure!(
        crypto::sha256(&envelope.blob) == envelope.rev_id,
        "revision does not match its id"
    );
    ensure!(envelope.blob.len() > 4, "revision blob is too short");
    let epoch = u32::from_be_bytes([
        envelope.blob[0],
        envelope.blob[1],
        envelope.blob[2],
        envelope.blob[3],
    ]);
    let keys = keyring.subkeys(epoch)?;
    let plain = crypto::open(
        &keys.meta,
        &envelope.blob[4..],
        &associated_data(
            vault,
            &envelope.file_key,
            envelope.parent_rev.as_ref(),
            epoch,
        ),
    )
    .context("revision failed authentication")?;
    let data: RevisionData = serde_json::from_slice(&plain).context("invalid revision")?;
    data.validate()?;
    ensure!(
        crypto::ct_eq(&file_key(keyring, &data.file_id), &envelope.file_key),
        "revision belongs to a different file"
    );
    let declared: BTreeSet<&String> = envelope.chunk_refs.iter().collect();
    let actual: BTreeSet<&String> = data.chunks.iter().collect();
    ensure!(declared == actual, "revision chunk references do not match");
    Ok(data)
}

mod hex16 {
    use serde::{Deserialize, Deserializer, Serializer};
    pub fn serialize<S: Serializer>(bytes: &[u8; 16], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&crate::crypto::hex(bytes))
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<[u8; 16], D::Error> {
        crate::crypto::from_hex(&String::deserialize(d)?).map_err(serde::de::Error::custom)
    }
}

mod hex32 {
    use serde::{Deserialize, Deserializer, Serializer};
    pub fn serialize<S: Serializer>(bytes: &[u8; 32], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&crate::crypto::hex(bytes))
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<[u8; 32], D::Error> {
        crate::crypto::from_hex(&String::deserialize(d)?).map_err(serde::de::Error::custom)
    }
}

mod opt_hex32 {
    use serde::{Deserialize, Deserializer, Serializer};
    pub fn serialize<S: Serializer>(bytes: &Option<[u8; 32]>, s: S) -> Result<S::Ok, S::Error> {
        match bytes {
            Some(bytes) => s.serialize_str(&crate::crypto::hex(bytes)),
            None => s.serialize_str(""),
        }
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<[u8; 32]>, D::Error> {
        Option::<String>::deserialize(d)?
            .filter(|text| !text.is_empty())
            .map(|text| crate::crypto::from_hex(&text).map_err(serde::de::Error::custom))
            .transpose()
    }
}

pub(crate) mod base64_bytes {
    use base64::Engine;
    use serde::{Deserialize, Deserializer, Serializer};
    pub fn serialize<S: Serializer>(bytes: &[u8], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&base64::engine::general_purpose::STANDARD.encode(bytes))
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
        base64::engine::general_purpose::STANDARD
            .decode(String::deserialize(d)?)
            .map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(keyring: &Keyring) -> RevisionData {
        let chunk = crate::chunker::chunk_id(keyring, b"hello");
        RevisionData {
            format: REVISION_FORMAT,
            file_id: FileId::random(),
            parent_id: FileId::ROOT,
            name: "笔记.md".into(),
            kind: Kind::File,
            deleted: false,
            size: 5,
            digest: crypto::hex(&content_digest(keyring, &[chunk])),
            chunks: vec![crypto::hex(&chunk)],
            mtime_ms: 1,
            author_device: "device".into(),
            created_ms: 2,
            extra: Map::new(),
        }
    }

    #[test]
    fn revisions_round_trip_and_preserve_unknown_fields() {
        let keyring = Keyring::generate();
        let vault = VaultId::random();
        let mut data = sample(&keyring);
        data.extra
            .insert("futureField".into(), serde_json::json!({"x": 1}));
        let envelope = seal_revision(&keyring, &vault, None, &data).unwrap();
        assert_eq!(envelope.chunk_refs, data.chunks);
        let wire = serde_json::to_string(&envelope).unwrap();
        assert!(
            !wire.contains("笔记") && !wire.contains("futureField"),
            "no plaintext on the wire"
        );
        let parsed: Envelope = serde_json::from_str(&wire).unwrap();
        assert_eq!(open_revision(&keyring, &vault, &parsed).unwrap(), data);
    }

    #[test]
    fn envelope_json_matches_the_server_protocol() {
        // sync-server/docs/PROTOCOL.md: hex ids, "" for no parent, base64 blob.
        let keyring = Keyring::generate();
        let vault = VaultId::random();
        let created = seal_revision(&keyring, &vault, None, &sample(&keyring)).unwrap();
        let json: serde_json::Value = serde_json::to_value(&created).unwrap();
        assert_eq!(json["parent_rev"], "");
        assert_eq!(json["rev_id"].as_str().unwrap().len(), 64);
        let blob = json["blob"].as_str().unwrap();
        assert_eq!(
            blob.len(),
            created.blob.len().div_ceil(3) * 4,
            "padded base64"
        );
        let child =
            seal_revision(&keyring, &vault, Some(created.rev_id), &sample(&keyring)).unwrap();
        let json = serde_json::to_value(&child).unwrap();
        assert_eq!(json["parent_rev"], crate::crypto::hex(&created.rev_id));
        // Feed entries carry extra fields and may omit parent_rev for creations.
        let mut feed = serde_json::to_value(&created).unwrap();
        let object = feed.as_object_mut().unwrap();
        object.remove("parent_rev");
        object.insert("seq".into(), 7.into());
        let parsed: Envelope = serde_json::from_value(feed).unwrap();
        assert_eq!(parsed.parent_rev, None);
        assert_eq!(parsed.blob, created.blob);
    }

    #[test]
    fn server_tampering_is_detected() {
        let keyring = Keyring::generate();
        let vault = VaultId::random();
        let data = sample(&keyring);
        let parent = Some(crypto::random_bytes());
        let envelope = seal_revision(&keyring, &vault, parent, &data).unwrap();
        let other = seal_revision(&keyring, &vault, None, &sample(&keyring)).unwrap();

        let mut moved = envelope.clone();
        moved.file_key = other.file_key;
        assert!(
            open_revision(&keyring, &vault, &moved).is_err(),
            "moved to another file"
        );
        let mut reparented = envelope.clone();
        reparented.parent_rev = None;
        assert!(
            open_revision(&keyring, &vault, &reparented).is_err(),
            "history rewritten"
        );
        let mut flipped = envelope.clone();
        *flipped.blob.last_mut().unwrap() ^= 1;
        flipped.rev_id = crypto::sha256(&flipped.blob);
        assert!(
            open_revision(&keyring, &vault, &flipped).is_err(),
            "ciphertext changed"
        );
        let mut renamed = envelope.clone();
        renamed.rev_id = crypto::random_bytes();
        assert!(
            open_revision(&keyring, &vault, &renamed).is_err(),
            "wrong address"
        );
        let mut refs = envelope.clone();
        refs.chunk_refs.clear();
        assert!(
            open_revision(&keyring, &vault, &refs).is_err(),
            "refs must match content"
        );
        assert!(
            open_revision(&keyring, &VaultId::random(), &envelope).is_err(),
            "other vault"
        );
    }

    #[test]
    fn invalid_revisions_are_refused() {
        let keyring = Keyring::generate();
        let mut data = sample(&keyring);
        data.name = "../escape".into();
        assert!(data.validate().is_err());
        let mut folder = sample(&keyring);
        folder.kind = Kind::Folder;
        assert!(folder.validate().is_err(), "folders carry no chunks");
        let mut root = sample(&keyring);
        root.file_id = FileId::ROOT;
        assert!(root.validate().is_err());
    }
}
