//! 保险库密钥环、派生子密钥、设备身份与密钥封装（`DESIGN.md` §6.3–6.4）。
//!
//! 密钥环从不以明文形式离开设备：分别针对各已注册设备的 X25519 公钥、恢复密钥
//! 以及可选的口令派生密钥进行封装。认证签名密钥（Ed25519）与所有加密密钥严格分离。
use std::collections::BTreeMap;

use anyhow::{bail, ensure, Context, Result};
use ed25519_dalek::{Signer, SigningKey, Verifier, VerifyingKey};
use serde::{Deserialize, Serialize};
use x25519_dalek::{PublicKey, StaticSecret};
use zeroize::{Zeroize, Zeroizing};

use crate::crypto::{self, SecretKey, KEY_LEN};

/// Identifier of a vault, chosen by the creating device and bound into every
/// associated-data string so objects cannot be replayed into another vault.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct VaultId(pub [u8; 16]);

impl VaultId {
    pub fn random() -> Self {
        Self(crypto::random_bytes())
    }
    pub fn hex(&self) -> String {
        crypto::hex(&self.0)
    }
    pub fn parse(text: &str) -> Result<Self> {
        Ok(Self(crypto::from_hex(text)?))
    }
}

/// Authenticated record of a device permitted in a vault's keyring.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemberRecord {
    pub public: DevicePublic,
    #[serde(with = "hex32")]
    pub endorsed_by: [u8; 32],
    #[serde(with = "hex64")]
    pub signature: [u8; 64],
}

/// Public X25519 wrapping metadata derived from a vault passphrase.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PassphrasePublic {
    pub params: PassphraseParams,
    #[serde(with = "hex16")]
    pub salt: [u8; 16],
    #[serde(with = "hex32")]
    pub public: [u8; 32],
}

/// All key epochs of a vault. New data uses `current`; old epochs stay readable.
#[derive(Clone)]
pub struct Keyring {
    epochs: BTreeMap<u32, SecretKey>,
    current: u32,
    members: BTreeMap<String, MemberRecord>,
    recovery_public: Option<[u8; 32]>,
    passphrase_meta: Option<PassphrasePublic>,
}

#[derive(Serialize, Deserialize)]
struct KeyringWire {
    version: u8,
    current: u32,
    epochs: BTreeMap<u32, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    members: BTreeMap<String, MemberRecord>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    recovery_public: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    passphrase_meta: Option<PassphrasePublic>,
}

/// Per-purpose keys derived from the keyring.
pub struct SubKeys {
    pub epoch: u32,
    pub chunk: SecretKey,
    pub meta: SecretKey,
}

/// Keys that must stay constant across rotations so content identifiers and
/// file keys remain stable (dedup and per-file history depend on them).
pub struct StableKeys {
    pub chunk_id: SecretKey,
    pub file_key: SecretKey,
    pub digest: SecretKey,
}

impl Keyring {
    pub fn generate() -> Self {
        Self {
            epochs: BTreeMap::from([(1, crypto::random_key())]),
            current: 1,
            members: BTreeMap::new(),
            recovery_public: None,
            passphrase_meta: None,
        }
    }

    pub fn current_epoch(&self) -> u32 {
        self.current
    }

    pub fn epochs(&self) -> impl Iterator<Item = u32> + '_ {
        self.epochs.keys().copied()
    }

    /// Adds a fresh epoch and makes it current (rotation, revocation).
    pub fn rotate(&mut self) -> u32 {
        let next = self.current + 1;
        self.epochs.insert(next, crypto::random_key());
        self.current = next;
        next
    }

    pub fn has_members(&self) -> bool {
        !self.members.is_empty()
    }

    pub fn recovery_public(&self) -> Option<&[u8; 32]> {
        self.recovery_public.as_ref()
    }

    pub fn set_recovery_public(&mut self, public: [u8; 32]) {
        self.recovery_public = Some(public);
    }

    pub fn passphrase_meta(&self) -> Option<&PassphrasePublic> {
        self.passphrase_meta.as_ref()
    }

    pub fn set_passphrase_meta(&mut self, meta: Option<PassphrasePublic>) {
        self.passphrase_meta = meta;
    }

    pub fn upsert_member(
        &mut self,
        vault: &VaultId,
        device_id: &str,
        public: DevicePublic,
        signer: &DeviceKeys,
    ) {
        let msg = member_message(vault, device_id, &public);
        let signature = signer.sign(&msg);
        self.members.insert(
            device_id.to_owned(),
            MemberRecord {
                public,
                endorsed_by: signer.public().signing,
                signature,
            },
        );
    }

    /// Removes a device from the authenticated membership set and re-endorses any
    /// remaining members whose previous endorsement came from the removed device.
    pub fn remove_member(&mut self, vault: &VaultId, device_id: &str, actor: &DeviceKeys) {
        let removed_signing = self.members.remove(device_id).map(|m| m.public.signing);
        if let Some(revoked_key) = removed_signing {
            let actor_pub = actor.public().signing;
            for (id, rec) in &mut self.members {
                if rec.endorsed_by == revoked_key {
                    let msg = member_message(vault, id, &rec.public);
                    rec.endorsed_by = actor_pub;
                    rec.signature = actor.sign(&msg);
                }
            }
        }
    }

    /// Returns the verified public keys of `device_id` if its membership signature
    /// is valid and its endorser is either self or an active member.
    pub fn verified_member(&self, vault: &VaultId, device_id: &str) -> Option<DevicePublic> {
        let rec = self.members.get(device_id)?;
        let msg = member_message(vault, device_id, &rec.public);
        verify_signature(&rec.endorsed_by, &msg, &rec.signature).ok()?;
        let known_endorser = rec.endorsed_by == rec.public.signing
            || self
                .members
                .values()
                .any(|m| m.public.signing == rec.endorsed_by);
        known_endorser.then_some(rec.public)
    }

    pub fn subkeys(&self, epoch: u32) -> Result<SubKeys> {
        let key = self
            .epochs
            .get(&epoch)
            .with_context(|| format!("key epoch {epoch} is not available on this device"))?;
        Ok(SubKeys {
            epoch,
            chunk: crypto::hkdf(key.as_ref(), b"", b"mochi-sync chunk v1"),
            meta: crypto::hkdf(key.as_ref(), b"", b"mochi-sync meta v1"),
        })
    }

    pub fn current_subkeys(&self) -> SubKeys {
        self.subkeys(self.current)
            .expect("the current epoch is always present")
    }

    pub fn stable(&self) -> StableKeys {
        let first = self
            .epochs
            .values()
            .next()
            .expect("a keyring always has an epoch");
        StableKeys {
            chunk_id: crypto::hkdf(first.as_ref(), b"", b"mochi-sync chunk-id v1"),
            file_key: crypto::hkdf(first.as_ref(), b"", b"mochi-sync file-key v1"),
            digest: crypto::hkdf(first.as_ref(), b"", b"mochi-sync digest v1"),
        }
    }

    pub fn to_bytes(&self) -> Zeroizing<Vec<u8>> {
        let wire = KeyringWire {
            version: 1,
            current: self.current,
            epochs: self
                .epochs
                .iter()
                .map(|(epoch, key)| (*epoch, crypto::hex(key.as_ref())))
                .collect(),
            members: self.members.clone(),
            recovery_public: self.recovery_public.map(|k| crypto::hex(&k)),
            passphrase_meta: self.passphrase_meta.clone(),
        };
        let bytes = serde_json::to_vec(&wire).expect("keyring serializes");
        let mut wire = wire;
        for value in wire.epochs.values_mut() {
            value.zeroize();
        }
        Zeroizing::new(bytes)
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
        let mut wire: KeyringWire = serde_json::from_slice(bytes).context("invalid keyring")?;
        ensure!(wire.version == 1, "unsupported keyring version");
        let mut epochs = BTreeMap::new();
        for (epoch, value) in &mut wire.epochs {
            epochs.insert(*epoch, Zeroizing::new(crypto::from_hex::<KEY_LEN>(value)?));
            value.zeroize();
        }
        ensure!(
            !epochs.is_empty() && epochs.contains_key(&wire.current),
            "keyring has no current epoch"
        );
        let recovery_public = wire
            .recovery_public
            .as_deref()
            .map(crypto::from_hex::<32>)
            .transpose()
            .context("invalid recovery public key in keyring")?;
        Ok(Self {
            epochs,
            current: wire.current,
            members: wire.members,
            recovery_public,
            passphrase_meta: wire.passphrase_meta,
        })
    }
}

fn member_message(vault: &VaultId, device_id: &str, public: &DevicePublic) -> Vec<u8> {
    let mut msg = b"mochi-sync member v1\0".to_vec();
    msg.extend_from_slice(&vault.0);
    msg.extend_from_slice(device_id.as_bytes());
    msg.push(0);
    msg.extend_from_slice(&public.signing);
    msg.extend_from_slice(&public.agreement);
    msg
}

/// Public half of a device identity, published to the server and other devices.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DevicePublic {
    #[serde(with = "hex32")]
    pub signing: [u8; 32],
    #[serde(with = "hex32")]
    pub agreement: [u8; 32],
}

/// A device's private keys. Persist only through an OS-protected store.
pub struct DeviceKeys {
    signing: SigningKey,
    agreement: StaticSecret,
}

impl DeviceKeys {
    pub fn generate() -> Self {
        Self {
            signing: SigningKey::generate(&mut rand_core::OsRng),
            agreement: StaticSecret::random_from_rng(rand_core::OsRng),
        }
    }

    pub fn public(&self) -> DevicePublic {
        DevicePublic {
            signing: self.signing.verifying_key().to_bytes(),
            agreement: PublicKey::from(&self.agreement).to_bytes(),
        }
    }

    pub fn sign(&self, message: &[u8]) -> [u8; 64] {
        self.signing.sign(message).to_bytes()
    }

    /// 64 secret bytes for an OS-protected store (signing seed || agreement secret).
    pub fn to_secret_bytes(&self) -> Zeroizing<[u8; 64]> {
        let mut out = Zeroizing::new([0u8; 64]);
        out[..32].copy_from_slice(&self.signing.to_bytes());
        out[32..].copy_from_slice(&self.agreement.to_bytes());
        out
    }

    pub fn from_secret_bytes(bytes: &[u8]) -> Result<Self> {
        ensure!(bytes.len() == 64, "device secret must be 64 bytes");
        let mut seed = Zeroizing::new([0u8; 32]);
        seed.copy_from_slice(&bytes[..32]);
        let mut agreement = Zeroizing::new([0u8; 32]);
        agreement.copy_from_slice(&bytes[32..]);
        Ok(Self {
            signing: SigningKey::from_bytes(&seed),
            agreement: StaticSecret::from(*agreement),
        })
    }
}

pub fn verify_signature(public: &[u8; 32], message: &[u8], signature: &[u8; 64]) -> Result<()> {
    let key = VerifyingKey::from_bytes(public).context("invalid device signing key")?;
    key.verify(message, &ed25519_dalek::Signature::from_bytes(signature))
        .context("signature verification failed")
}

fn wrap_context(vault: &VaultId, slot: &str) -> Vec<u8> {
    let mut aad = b"mochi-sync keyring v1\0".to_vec();
    aad.extend_from_slice(&vault.0);
    aad.extend_from_slice(slot.as_bytes());
    aad
}

/// Wraps the keyring to a recipient device (ephemeral X25519 + HKDF + AEAD).
/// Output: `ephemeral_public(32) || sealed`.
pub fn wrap_for_device(
    keyring: &Keyring,
    vault: &VaultId,
    recipient: &DevicePublic,
) -> Result<Vec<u8>> {
    let ephemeral = StaticSecret::random_from_rng(rand_core::OsRng);
    let ephemeral_public = PublicKey::from(&ephemeral).to_bytes();
    let shared = ephemeral.diffie_hellman(&PublicKey::from(recipient.agreement));
    ensure!(
        shared.was_contributory(),
        "recipient key is a low-order point"
    );
    let mut salt = ephemeral_public.to_vec();
    salt.extend_from_slice(&recipient.agreement);
    let key = crypto::hkdf(shared.as_bytes(), &salt, b"mochi-sync device wrap v1");
    let slot = format!("device:{}", crypto::hex(&recipient.signing));
    let mut out = ephemeral_public.to_vec();
    out.extend(crypto::seal(
        &key,
        &keyring.to_bytes(),
        &wrap_context(vault, &slot),
    ));
    Ok(out)
}

pub fn unwrap_for_device(device: &DeviceKeys, vault: &VaultId, wrapped: &[u8]) -> Result<Keyring> {
    ensure!(wrapped.len() > 32, "wrapped keyring is too short");
    let mut ephemeral_public = [0u8; 32];
    ephemeral_public.copy_from_slice(&wrapped[..32]);
    let shared = device
        .agreement
        .diffie_hellman(&PublicKey::from(ephemeral_public));
    ensure!(shared.was_contributory(), "invalid ephemeral key");
    let public = device.public();
    let mut salt = ephemeral_public.to_vec();
    salt.extend_from_slice(&public.agreement);
    let key = crypto::hkdf(shared.as_bytes(), &salt, b"mochi-sync device wrap v1");
    let slot = format!("device:{}", crypto::hex(&public.signing));
    let plain = crypto::open(&key, &wrapped[32..], &wrap_context(vault, &slot))?;
    Keyring::from_bytes(&plain)
}

const RECOVERY_V2_MAGIC: &[u8; 4] = b"MSR2";

/// 256-bit recovery secret shown to the user as 24 BIP-39 words.
pub struct RecoveryKey(SecretKey);

impl RecoveryKey {
    pub fn generate() -> Self {
        Self(crypto::random_key())
    }

    pub fn words(&self) -> Zeroizing<String> {
        let mnemonic = bip39::Mnemonic::from_entropy(self.0.as_ref())
            .expect("32 bytes is valid BIP-39 entropy");
        Zeroizing::new(mnemonic.to_string())
    }

    pub fn from_words(words: &str) -> Result<Self> {
        let normalized = words
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase();
        let mnemonic = bip39::Mnemonic::parse_normalized(&normalized)
            .context("the recovery key is not a valid 24-word phrase")?;
        let entropy = Zeroizing::new(mnemonic.to_entropy());
        ensure!(entropy.len() == KEY_LEN, "a recovery key has 24 words");
        let mut key = Zeroizing::new([0u8; KEY_LEN]);
        key.copy_from_slice(&entropy);
        Ok(Self(key))
    }

    fn wrapping_key(&self) -> SecretKey {
        crypto::hkdf(self.0.as_ref(), b"", b"mochi-sync recovery wrap v1")
    }

    fn x25519_secret(&self) -> StaticSecret {
        let bytes = crypto::hkdf(self.0.as_ref(), b"", b"mochi-sync recovery x25519 v1");
        StaticSecret::from(*bytes)
    }

    /// Public X25519 key stored inside the vault keyring so any active member
    /// can asymmetrically re-wrap new epochs for the recovery slot during rotation.
    pub fn public_key(&self) -> [u8; 32] {
        PublicKey::from(&self.x25519_secret()).to_bytes()
    }

    pub fn wrap(&self, keyring: &Keyring, vault: &VaultId) -> Vec<u8> {
        wrap_for_recovery_public(keyring, vault, &self.public_key())
            .expect("generated recovery public key is contributory")
    }

    pub fn unwrap(&self, vault: &VaultId, wrapped: &[u8]) -> Result<Keyring> {
        let plain = if wrapped.starts_with(RECOVERY_V2_MAGIC) {
            ensure!(wrapped.len() > 36, "wrapped recovery keyring is too short");
            let mut ephemeral_public = [0u8; 32];
            ephemeral_public.copy_from_slice(&wrapped[4..36]);
            let secret = self.x25519_secret();
            let shared = secret.diffie_hellman(&PublicKey::from(ephemeral_public));
            ensure!(shared.was_contributory(), "invalid ephemeral recovery key");
            let recipient_pub = PublicKey::from(&secret).to_bytes();
            let mut salt = ephemeral_public.to_vec();
            salt.extend_from_slice(&recipient_pub);
            let key = crypto::hkdf(shared.as_bytes(), &salt, b"mochi-sync recovery wrap v2");
            crypto::open(&key, &wrapped[36..], &wrap_context(vault, "recovery"))
                .context("the recovery key does not match this vault")?
        } else {
            crypto::open(
                &self.wrapping_key(),
                wrapped,
                &wrap_context(vault, "recovery"),
            )
            .context("the recovery key does not match this vault")?
        };
        Keyring::from_bytes(&plain)
    }
}

/// Wraps `keyring` asymmetrically for a recovery key's X25519 public key (`MSR2`).
pub fn wrap_for_recovery_public(
    keyring: &Keyring,
    vault: &VaultId,
    recovery_public: &[u8; 32],
) -> Result<Vec<u8>> {
    let ephemeral = StaticSecret::random_from_rng(rand_core::OsRng);
    let ephemeral_public = PublicKey::from(&ephemeral).to_bytes();
    let shared = ephemeral.diffie_hellman(&PublicKey::from(*recovery_public));
    ensure!(
        shared.was_contributory(),
        "recovery public key is a low-order point"
    );
    let mut salt = ephemeral_public.to_vec();
    salt.extend_from_slice(recovery_public);
    let key = crypto::hkdf(shared.as_bytes(), &salt, b"mochi-sync recovery wrap v2");
    let mut out = Vec::with_capacity(36 + 128);
    out.extend_from_slice(RECOVERY_V2_MAGIC);
    out.extend_from_slice(&ephemeral_public);
    out.extend(crypto::seal(
        &key,
        &keyring.to_bytes(),
        &wrap_context(vault, "recovery"),
    ));
    Ok(out)
}

pub const MAX_PASSPHRASE_MEMORY_KIB: u32 = 512 * 1024;
pub const MAX_PASSPHRASE_ITERATIONS: u32 = 16;
pub const MAX_PASSPHRASE_PARALLELISM: u32 = 8;

/// Argon2id parameters stored with each passphrase-wrapped keyring so they can
/// be raised later without breaking existing wraps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PassphraseParams {
    pub memory_kib: u32,
    pub iterations: u32,
    pub parallelism: u32,
}

impl Default for PassphraseParams {
    fn default() -> Self {
        Self {
            memory_kib: 64 * 1024,
            iterations: 3,
            parallelism: 1,
        }
    }
}

#[derive(Serialize, Deserialize)]
struct PassphraseWrap {
    version: u8,
    params: PassphraseParams,
    #[serde(with = "hex16")]
    salt: [u8; 16],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ephemeral: Option<String>,
    sealed: String,
}

fn passphrase_key(
    passphrase: &str,
    salt: &[u8; 16],
    params: PassphraseParams,
) -> Result<SecretKey> {
    ensure!(
        params.memory_kib >= 19 * 1024
            && params.memory_kib <= MAX_PASSPHRASE_MEMORY_KIB
            && params.iterations >= 2
            && params.iterations <= MAX_PASSPHRASE_ITERATIONS
            && params.parallelism >= 1
            && params.parallelism <= MAX_PASSPHRASE_PARALLELISM,
        "passphrase parameters are out of range"
    );
    let argon = argon2::Argon2::new(
        argon2::Algorithm::Argon2id,
        argon2::Version::V0x13,
        argon2::Params::new(
            params.memory_kib,
            params.iterations,
            params.parallelism,
            Some(KEY_LEN),
        )
        .map_err(|error| anyhow::anyhow!("invalid Argon2 parameters: {error}"))?,
    );
    let mut key = Zeroizing::new([0u8; KEY_LEN]);
    argon
        .hash_password_into(passphrase.as_bytes(), salt, key.as_mut())
        .map_err(|error| anyhow::anyhow!("passphrase derivation failed: {error}"))?;
    Ok(key)
}

fn passphrase_x25519_secret(raw: &SecretKey) -> StaticSecret {
    let bytes = crypto::hkdf(raw.as_ref(), b"", b"mochi-sync passphrase x25519 v2");
    StaticSecret::from(*bytes)
}

pub const MIN_PASSPHRASE_CHARS: usize = 12;

/// Derives asymmetric public wrapping metadata from a user passphrase so
/// later key rotations can re-wrap the passphrase slot without prompting again.
pub fn derive_passphrase_public(
    passphrase: &str,
    params: PassphraseParams,
) -> Result<PassphrasePublic> {
    if passphrase.chars().count() < MIN_PASSPHRASE_CHARS {
        bail!("use a passphrase of at least {MIN_PASSPHRASE_CHARS} characters");
    }
    let salt = crypto::random_bytes::<16>();
    let raw = passphrase_key(passphrase, &salt, params)?;
    let secret = passphrase_x25519_secret(&raw);
    Ok(PassphrasePublic {
        params,
        salt,
        public: PublicKey::from(&secret).to_bytes(),
    })
}

pub fn wrap_for_passphrase_public(
    keyring: &Keyring,
    vault: &VaultId,
    meta: &PassphrasePublic,
) -> Result<Vec<u8>> {
    ensure!(
        meta.params.memory_kib >= 19 * 1024
            && meta.params.memory_kib <= MAX_PASSPHRASE_MEMORY_KIB
            && meta.params.iterations >= 2
            && meta.params.iterations <= MAX_PASSPHRASE_ITERATIONS
            && meta.params.parallelism >= 1
            && meta.params.parallelism <= MAX_PASSPHRASE_PARALLELISM,
        "passphrase parameters are out of range"
    );
    let ephemeral = StaticSecret::random_from_rng(rand_core::OsRng);
    let ephemeral_public = PublicKey::from(&ephemeral).to_bytes();
    let shared = ephemeral.diffie_hellman(&PublicKey::from(meta.public));
    ensure!(
        shared.was_contributory(),
        "passphrase public key is a low-order point"
    );
    let mut salt = ephemeral_public.to_vec();
    salt.extend_from_slice(&meta.public);
    let key = crypto::hkdf(shared.as_bytes(), &salt, b"mochi-sync passphrase wrap v2");
    let sealed = crypto::seal(
        &key,
        &keyring.to_bytes(),
        &wrap_context(vault, "passphrase"),
    );
    Ok(serde_json::to_vec(&PassphraseWrap {
        version: 2,
        params: meta.params,
        salt: meta.salt,
        ephemeral: Some(crypto::hex(&ephemeral_public)),
        sealed: crypto::hex(&sealed),
    })?)
}

pub fn wrap_with_passphrase(
    keyring: &Keyring,
    vault: &VaultId,
    passphrase: &str,
    params: PassphraseParams,
) -> Result<Vec<u8>> {
    let meta = derive_passphrase_public(passphrase, params)?;
    wrap_for_passphrase_public(keyring, vault, &meta)
}

pub fn unwrap_with_passphrase(
    vault: &VaultId,
    passphrase: &str,
    wrapped: &[u8],
) -> Result<Keyring> {
    let wrap: PassphraseWrap =
        serde_json::from_slice(wrapped).context("invalid passphrase wrap")?;
    ensure!(
        matches!(wrap.version, 1 | 2),
        "unsupported passphrase wrap version"
    );
    let raw = passphrase_key(passphrase, &wrap.salt, wrap.params)?;
    let sealed = crypto::from_hex_vec(&wrap.sealed)?;
    let plain = if wrap.version == 2 {
        let eph_hex = wrap
            .ephemeral
            .as_deref()
            .context("passphrase wrap v2 is missing ephemeral key")?;
        let ephemeral_public = crypto::from_hex::<32>(eph_hex)?;
        let secret = passphrase_x25519_secret(&raw);
        let shared = secret.diffie_hellman(&PublicKey::from(ephemeral_public));
        ensure!(
            shared.was_contributory(),
            "invalid ephemeral passphrase key"
        );
        let recipient_pub = PublicKey::from(&secret).to_bytes();
        let mut salt = ephemeral_public.to_vec();
        salt.extend_from_slice(&recipient_pub);
        let key = crypto::hkdf(shared.as_bytes(), &salt, b"mochi-sync passphrase wrap v2");
        crypto::open(&key, &sealed, &wrap_context(vault, "passphrase"))
            .context("wrong passphrase")?
    } else {
        crypto::open(&raw, &sealed, &wrap_context(vault, "passphrase"))
            .context("wrong passphrase")?
    };
    Keyring::from_bytes(&plain)
}

/// Six-digit short authentication string both devices display during pairing.
/// It commits to both devices' public keys, so a server substituting either key
/// changes the code the user compares.
pub fn pairing_code(vault: &VaultId, existing: &DevicePublic, new: &DevicePublic) -> String {
    let mut message = b"mochi-sync pairing v1".to_vec();
    message.extend_from_slice(&vault.0);
    for key in [existing, new] {
        message.extend_from_slice(&key.signing);
        message.extend_from_slice(&key.agreement);
    }
    let digest = crypto::sha256(&message);
    let value = u32::from_be_bytes([digest[0], digest[1], digest[2], digest[3]]) % 1_000_000;
    format!("{value:06}")
}

mod hex32 {
    use serde::{Deserialize, Deserializer, Serializer};
    pub fn serialize<S: Serializer>(bytes: &[u8; 32], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&crate::crypto::hex(bytes))
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<[u8; 32], D::Error> {
        let text = String::deserialize(d)?;
        crate::crypto::from_hex(&text).map_err(serde::de::Error::custom)
    }
}

mod hex16 {
    use serde::{Deserialize, Deserializer, Serializer};
    pub fn serialize<S: Serializer>(bytes: &[u8; 16], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&crate::crypto::hex(bytes))
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<[u8; 16], D::Error> {
        let text = String::deserialize(d)?;
        crate::crypto::from_hex(&text).map_err(serde::de::Error::custom)
    }
}

mod hex64 {
    use serde::{Deserialize, Deserializer, Serializer};
    pub fn serialize<S: Serializer>(bytes: &[u8; 64], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&crate::crypto::hex(bytes))
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<[u8; 64], D::Error> {
        let text = String::deserialize(d)?;
        crate::crypto::from_hex(&text).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fast_params() -> PassphraseParams {
        PassphraseParams {
            memory_kib: 19 * 1024,
            iterations: 2,
            parallelism: 1,
        }
    }

    #[test]
    fn keyring_round_trips_rotates_and_keeps_stable_keys() {
        let mut keyring = Keyring::generate();
        let stable = keyring.stable().chunk_id;
        let first = keyring.current_subkeys().chunk;
        assert_eq!(keyring.rotate(), 2);
        assert_ne!(*keyring.current_subkeys().chunk, *first);
        assert_eq!(*keyring.subkeys(1).unwrap().chunk, *first);
        assert_eq!(
            *keyring.stable().chunk_id,
            *stable,
            "dedup ids survive rotation"
        );
        let restored = Keyring::from_bytes(&keyring.to_bytes()).unwrap();
        assert_eq!(restored.current_epoch(), 2);
        assert_eq!(*restored.subkeys(1).unwrap().chunk, *first);
        assert!(keyring.subkeys(9).is_err());
        assert!(Keyring::from_bytes(b"{\"version\":1,\"current\":3,\"epochs\":{}}").is_err());
    }

    #[test]
    fn keyring_wraps_only_for_the_intended_device_and_vault() {
        let keyring = Keyring::generate();
        let vault = VaultId::random();
        let device = DeviceKeys::generate();
        let other = DeviceKeys::generate();
        let wrapped = wrap_for_device(&keyring, &vault, &device.public()).unwrap();
        let opened = unwrap_for_device(&device, &vault, &wrapped).unwrap();
        assert_eq!(
            *opened.current_subkeys().meta,
            *keyring.current_subkeys().meta
        );
        assert!(unwrap_for_device(&other, &vault, &wrapped).is_err());
        assert!(unwrap_for_device(&device, &VaultId::random(), &wrapped).is_err());
        let mut tampered = wrapped.clone();
        *tampered.last_mut().unwrap() ^= 1;
        assert!(unwrap_for_device(&device, &vault, &tampered).is_err());
        // Low-order recipient keys are refused.
        let mut bad = device.public();
        bad.agreement = [0; 32];
        assert!(wrap_for_device(&keyring, &vault, &bad).is_err());
    }

    #[test]
    fn device_secrets_round_trip_and_sign() {
        let device = DeviceKeys::generate();
        let restored = DeviceKeys::from_secret_bytes(&*device.to_secret_bytes()).unwrap();
        assert_eq!(restored.public(), device.public());
        let signature = restored.sign(b"request");
        verify_signature(&device.public().signing, b"request", &signature).unwrap();
        assert!(verify_signature(&device.public().signing, b"other", &signature).is_err());
    }

    #[test]
    fn recovery_key_uses_24_words_and_unwraps_only_its_vault() {
        let keyring = Keyring::generate();
        let vault = VaultId::random();
        let recovery = RecoveryKey::generate();
        let words = recovery.words();
        assert_eq!(words.split(' ').count(), 24);
        let wrapped = recovery.wrap(&keyring, &vault);
        let typed = format!("  {}  ", words.to_uppercase().replace(' ', "\n "));
        let restored = RecoveryKey::from_words(&typed).unwrap();
        assert!(restored.unwrap(&vault, &wrapped).is_ok());
        assert!(RecoveryKey::generate().unwrap(&vault, &wrapped).is_err());
        assert!(restored.unwrap(&VaultId::random(), &wrapped).is_err());
        let checksum_invalid = ["abandon"; 24].join(" ");
        assert!(
            RecoveryKey::from_words(&checksum_invalid).is_err(),
            "checksum rejects a 24-word phrase of valid English words"
        );
    }

    #[test]
    fn passphrase_wrap_enforces_length_and_detects_wrong_passphrases() {
        let keyring = Keyring::generate();
        let vault = VaultId::random();
        assert!(wrap_with_passphrase(&keyring, &vault, "short", fast_params()).is_err());
        let weak = PassphraseParams {
            memory_kib: 1024,
            ..fast_params()
        };
        assert!(wrap_with_passphrase(&keyring, &vault, "a long enough phrase", weak).is_err());
        let wrapped =
            wrap_with_passphrase(&keyring, &vault, "correct horse battery", fast_params()).unwrap();
        assert!(unwrap_with_passphrase(&vault, "correct horse battery", &wrapped).is_ok());
        assert!(unwrap_with_passphrase(&vault, "correct horse batterY", &wrapped).is_err());
        assert!(
            unwrap_with_passphrase(&VaultId::random(), "correct horse battery", &wrapped).is_err()
        );
    }

    #[test]
    fn pairing_code_commits_to_both_devices() {
        let vault = VaultId::random();
        let (a, b, c) = (
            DeviceKeys::generate().public(),
            DeviceKeys::generate().public(),
            DeviceKeys::generate().public(),
        );
        let code = pairing_code(&vault, &a, &b);
        assert_eq!(code.len(), 6);
        assert_eq!(code, pairing_code(&vault, &a, &b));
        assert_ne!(code, pairing_code(&vault, &a, &c));
    }

    #[test]
    fn passphrase_params_enforce_upper_bounds_before_allocating() {
        let vault = VaultId::random();
        let oversized = serde_json::json!({
            "version": 1,
            "params": { "memory_kib": 4 * 1024 * 1024, "iterations": 3, "parallelism": 1 },
            "salt": "000102030405060708090a0b0c0d0e0f",
            "sealed": "deadbeef"
        });
        let err = unwrap_with_passphrase(
            &vault,
            "correct horse battery",
            oversized.to_string().as_bytes(),
        )
        .err()
        .unwrap();
        assert!(format!("{err:#}").contains("out of range"), "{err:#}");

        let high_iter = PassphraseParams {
            memory_kib: 19 * 1024,
            iterations: MAX_PASSPHRASE_ITERATIONS + 1,
            parallelism: 1,
        };
        assert!(wrap_with_passphrase(
            &Keyring::generate(),
            &vault,
            "correct horse battery",
            high_iter
        )
        .is_err());
    }

    #[test]
    fn membership_and_asymmetric_recovery_passphrase_survive_rotation() {
        let vault = VaultId::random();
        let alice = DeviceKeys::generate();
        let bob = DeviceKeys::generate();
        let recovery = RecoveryKey::generate();
        let pp_meta = derive_passphrase_public("correct horse battery", fast_params()).unwrap();

        let mut keyring = Keyring::generate();
        keyring.set_recovery_public(recovery.public_key());
        keyring.set_passphrase_meta(Some(pp_meta.clone()));
        keyring.upsert_member(&vault, "alice", alice.public(), &alice);
        keyring.upsert_member(&vault, "bob", bob.public(), &alice);

        assert_eq!(
            keyring.verified_member(&vault, "alice"),
            Some(alice.public())
        );
        assert_eq!(keyring.verified_member(&vault, "bob"), Some(bob.public()));

        // Revoke Alice as Bob: Bob re-endorses himself and rotates epoch without
        // needing the 24 recovery words or user passphrase.
        keyring.remove_member(&vault, "alice", &bob);
        assert!(keyring.verified_member(&vault, "alice").is_none());
        assert_eq!(keyring.verified_member(&vault, "bob"), Some(bob.public()));
        let epoch2 = keyring.rotate();
        assert_eq!(epoch2, 2);

        let rec_blob =
            wrap_for_recovery_public(&keyring, &vault, keyring.recovery_public().unwrap()).unwrap();
        let opened_rec = recovery.unwrap(&vault, &rec_blob).unwrap();
        assert_eq!(opened_rec.current_epoch(), 2);

        let pp_blob =
            wrap_for_passphrase_public(&keyring, &vault, keyring.passphrase_meta().unwrap())
                .unwrap();
        let opened_pp = unwrap_with_passphrase(&vault, "correct horse battery", &pp_blob).unwrap();
        assert_eq!(opened_pp.current_epoch(), 2);

        // Legacy v1 recovery and v1 keyring JSON still deserialize & unwrap cleanly.
        let v1_keyring = Keyring::from_bytes(
            format!(
                r#"{{"version":1,"current":1,"epochs":{{"1":"{}"}}}}"#,
                crypto::hex(&[7u8; 32])
            )
            .as_bytes(),
        )
        .unwrap();
        let legacy_rec = crypto::seal(
            &recovery.wrapping_key(),
            &v1_keyring.to_bytes(),
            &wrap_context(&vault, "recovery"),
        );
        assert_eq!(
            recovery
                .unwrap(&vault, &legacy_rec)
                .unwrap()
                .current_epoch(),
            1
        );
    }
}
