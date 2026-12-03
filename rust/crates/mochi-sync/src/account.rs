//! 工作区与同步服务端连接及保险库密钥建立（`DESIGN.md` §6.4）。
//!
//! 落盘保存的私钥始终经由平台提供的 [`SecretStore`] 保护（Windows DPAPI / macOS Keychain）。
//! 每次运行从服务端的当前设备槽位解封保险库密钥环。重新读取时会采用更新后的槽位。
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use anyhow::{ensure, Context, Result};
use base64::Engine;
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use crate::crypto;
use crate::keys::{self, DeviceKeys, DevicePublic, Keyring, RecoveryKey, VaultId};
use crate::protocol::{api_code, Client, DeviceInfo, KeyringWrite, PairingInfo};
use crate::state::State;

/// OS-backed protection for secrets at rest.
pub trait SecretStore: Send + Sync {
    fn protect(&self, plain: &[u8]) -> Result<Vec<u8>>;
    fn unprotect(&self, sealed: &[u8]) -> Result<Zeroizing<Vec<u8>>>;
}

/// The recovery key or passphrase does not open any vault of the account.
#[derive(Debug, Clone, Copy)]
pub struct NoMatchingVault;

impl std::fmt::Display for NoMatchingVault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the recovery key or passphrase does not open any vault of this account")
    }
}

impl std::error::Error for NoMatchingVault {}

/// This device's registration with a server.
#[derive(Clone)]
pub struct Account {
    pub server_url: String,
    pub device_id: String,
    pub account_id: String,
    pub device_name: String,
    pub keys: Arc<DeviceKeys>,
}

impl Account {
    pub fn client(&self) -> Result<Client> {
        Client::new(&self.server_url)?.with_device(&self.device_id, self.keys.clone())
    }
}

pub fn device_slot(device_id: &str) -> String {
    format!("device:{device_id}")
}

/// Normalizes an enrollment token as typed or pasted by the user.
pub fn parse_token(text: &str) -> Result<String> {
    let token: String = text
        .split_whitespace()
        .collect::<String>()
        .to_ascii_lowercase();
    ensure!(
        token.len() == 64 && token.bytes().all(|b| b.is_ascii_hexdigit()),
        "an enrollment token has 64 hexadecimal characters"
    );
    Ok(token)
}

pub fn load(state: &State, secrets: &dyn SecretStore) -> Result<Option<Account>> {
    let (Some(server_url), Some(device_id), Some(sealed)) = (
        state.get("server_url")?,
        state.get("device_id")?,
        state.get("device_secret")?,
    ) else {
        return Ok(None);
    };
    let sealed = base64::engine::general_purpose::STANDARD
        .decode(sealed)
        .context("corrupt device secret")?;
    let secret = secrets
        .unprotect(&sealed)
        .context("cannot unlock this device's sync keys with the current system user")?;
    Ok(Some(Account {
        server_url,
        device_id,
        account_id: state.get("account_id")?.unwrap_or_default(),
        device_name: state.get("device_name")?.unwrap_or_default(),
        keys: Arc::new(DeviceKeys::from_secret_bytes(&secret)?),
    }))
}

#[derive(serde::Serialize, serde::Deserialize)]
struct PendingIdentity {
    device_name: String,
    device_secret: String,
}

fn pending_identity(
    state: &mut State,
    secrets: &dyn SecretStore,
    server_url: &str,
    token: &str,
    device_name: &str,
) -> Result<(DeviceKeys, PendingIdentity)> {
    let mut digest = Sha256::new();
    digest.update(b"mochi-sync enrollment v1\0");
    digest.update(server_url.as_bytes());
    digest.update(b"\0");
    digest.update(token.as_bytes());
    let key = format!("pending_enrollment:{}", crypto::hex(&digest.finalize()));
    let saved = match state.get(&key)? {
        Some(saved) => saved,
        None => {
            let keys = DeviceKeys::generate();
            let pending = PendingIdentity {
                device_name: device_name.to_owned(),
                device_secret: base64::engine::general_purpose::STANDARD
                    .encode(secrets.protect(&*keys.to_secret_bytes())?),
            };
            // Another connection may have inserted an identity since our read.
            state.get_or_insert(&key, &serde_json::to_string(&pending)?)?
        }
    };
    let pending: PendingIdentity =
        serde_json::from_str(&saved).context("corrupt pending device identity")?;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(&pending.device_secret)
        .context("corrupt pending device secret")?;
    let secret = secrets
        .unprotect(&bytes)
        .context("cannot unlock this device's pending sync keys with the current system user")?;
    Ok((DeviceKeys::from_secret_bytes(&secret)?, pending))
}

/// Registers this device with the server using a one-time enrollment token.
pub fn enroll(
    state: &mut State,
    secrets: &dyn SecretStore,
    server_url: &str,
    token: &str,
    device_name: &str,
) -> Result<Account> {
    let token = parse_token(token)?;
    let name = device_name.trim();
    ensure!(
        !name.is_empty() && name.chars().count() <= 100 && !name.chars().any(char::is_control),
        "the device name must have 1–100 characters"
    );
    let client = Client::new(server_url)?;
    // Persist before the first request: a lost enrollment response must remain
    // retryable after another click or a process restart with the same token.
    let (keys, pending) = pending_identity(state, secrets, client.base_url(), &token, name)?;
    client.info().context("cannot reach the sync server")?;
    let (device_id, account_id) = client.enroll(&token, &pending.device_name, &keys)?;
    state.finish_enrollment(
        client.base_url(),
        &device_id,
        &account_id,
        &pending.device_name,
        &pending.device_secret,
    )?;
    Ok(Account {
        server_url: client.base_url().to_owned(),
        device_id,
        account_id,
        device_name: pending.device_name,
        keys: Arc::new(keys),
    })
}

pub fn vault_id(state: &State) -> Result<Option<VaultId>> {
    state
        .get("vault_id")?
        .map(|v| VaultId::parse(&v))
        .transpose()
}

/// Unwraps the vault keyring from this device's slot. `Ok(None)` if this
/// device has not been granted access.
pub fn keyring(account: &Account, client: &Client, vault: &VaultId) -> Result<Option<Keyring>> {
    let Some(slot) = client.keyring(&vault.hex(), &device_slot(&account.device_id))? else {
        return Ok(None);
    };
    keys::unwrap_for_device(&account.keys, vault, &slot.blob)
        .map(Some)
        .context("this device's vault key could not be decrypted")
}

fn generation(client: &Client, vault: &VaultId, slot: &str) -> Result<i64> {
    Ok(client
        .keyring_slots(&vault.hex())?
        .into_iter()
        .find(|s| s.slot == slot)
        .map(|s| s.generation)
        .unwrap_or(0))
}

fn device_public(info: &DeviceInfo) -> Result<DevicePublic> {
    Ok(DevicePublic {
        signing: crypto::from_hex(&info.signing_key).context("invalid device signing key")?,
        agreement: crypto::from_hex(&info.agreement_key).context("invalid device agreement key")?,
    })
}

fn bootstrap_self_if_legacy(account: &Account, vault: &VaultId, keyring: &mut Keyring) {
    if !keyring.has_members() {
        keyring.upsert_member(
            vault,
            &account.device_id,
            account.keys.public(),
            &account.keys,
        );
    }
}

/// Returns whether a server device entry matches a cryptographically verified
/// member record inside the E2EE vault keyring.
pub fn device_verified(
    keyring: Option<&Keyring>,
    vault: Option<&VaultId>,
    device: &DeviceInfo,
) -> bool {
    let (Some(kr), Some(vault)) = (keyring, vault) else {
        return false;
    };
    let Some(expected) = kr.verified_member(vault, &device.id) else {
        return false;
    };
    device_public(device).is_ok_and(|actual| actual == expected)
}

fn publish_keyring_slots_with_self(
    account: Option<&Account>,
    client: &Client,
    vault: &VaultId,
    keyring: &Keyring,
    extra_deletes: &[&str],
) -> Result<()> {
    let vault_hex = vault.hex();
    let devices = client.devices()?;
    for attempt in 0..3 {
        let slots: HashMap<String, i64> = client
            .keyring_slots(&vault_hex)?
            .into_iter()
            .map(|s| (s.slot, s.generation))
            .collect();
        let mut writes = Vec::new();
        let mut seen = HashSet::new();

        for dev in &devices.devices {
            if dev.revoked {
                continue;
            }
            let recipient = if keyring.has_members() {
                let Some(verified) = keyring.verified_member(vault, &dev.id) else {
                    continue;
                };
                if device_public(dev).ok() != Some(verified) {
                    continue;
                }
                verified
            } else if let Some(acc) = account {
                if dev.id != acc.device_id || device_public(dev).ok() != Some(acc.keys.public()) {
                    continue;
                }
                acc.keys.public()
            } else {
                continue;
            };
            let slot = device_slot(&dev.id);
            if !seen.insert(slot.clone()) {
                continue;
            }
            writes.push(KeyringWrite {
                expected: slots.get(&slot).copied().unwrap_or(0),
                blob: Some(keys::wrap_for_device(keyring, vault, &recipient)?),
                slot,
            });
        }

        if extra_deletes.contains(&"recovery") {
            let expected = slots.get("recovery").copied().unwrap_or(0);
            if expected > 0 {
                writes.push(KeyringWrite {
                    slot: "recovery".into(),
                    blob: None,
                    expected,
                });
            }
        } else if let Some(rec_pub) = keyring.recovery_public() {
            writes.push(KeyringWrite {
                slot: "recovery".into(),
                blob: Some(keys::wrap_for_recovery_public(keyring, vault, rec_pub)?),
                expected: slots.get("recovery").copied().unwrap_or(0),
            });
        }

        if extra_deletes.contains(&"passphrase") {
            let expected = slots.get("passphrase").copied().unwrap_or(0);
            if expected > 0 {
                writes.push(KeyringWrite {
                    slot: "passphrase".into(),
                    blob: None,
                    expected,
                });
            }
        } else if let Some(pp_meta) = keyring.passphrase_meta() {
            writes.push(KeyringWrite {
                slot: "passphrase".into(),
                blob: Some(keys::wrap_for_passphrase_public(keyring, vault, pp_meta)?),
                expected: slots.get("passphrase").copied().unwrap_or(0),
            });
        }

        if writes.is_empty() {
            return Ok(());
        }
        ensure!(
            writes.len() <= 80,
            "too many keyring slots to update atomically"
        );
        match client.write_keyrings(&vault_hex, &writes) {
            Ok(()) => return Ok(()),
            Err(error) if api_code(&error) == Some("generation_mismatch") && attempt < 2 => {
                continue;
            }
            Err(error) => return Err(error),
        }
    }
    unreachable!()
}

/// Creates a new vault for this workspace. Returns the 24-word recovery key,
/// which must be shown to the user once; it is not stored anywhere.
pub fn create_vault(
    account: &Account,
    client: &Client,
    state: &mut State,
) -> Result<Zeroizing<String>> {
    let vault = VaultId::random();
    client.create_vault(&vault.hex())?;
    let mut keyring = Keyring::generate();
    let recovery = RecoveryKey::generate();
    keyring.set_recovery_public(recovery.public_key());
    keyring.upsert_member(
        &vault,
        &account.device_id,
        account.keys.public(),
        &account.keys,
    );
    publish_keyring_slots_with_self(Some(account), client, &vault, &keyring, &[])?;
    state.reset_vault()?;
    state.set("vault_id", &vault.hex())?;
    Ok(recovery.words())
}

/// Joins an existing vault of the account with its recovery key (24 words)
/// or passphrase, and grants this device its own key slot.
pub fn join(account: &Account, client: &Client, state: &mut State, secret: &str) -> Result<()> {
    let secret = Zeroizing::new(secret.trim().to_owned());
    ensure!(!secret.is_empty(), "enter the recovery key or passphrase");
    let recovery = if secret.split_whitespace().count() == 24 {
        Some(RecoveryKey::from_words(&secret)?)
    } else {
        None
    };
    let vaults = client.vaults()?;
    ensure!(
        !vaults.is_empty(),
        "this account has no vault yet; create one instead"
    );
    for info in vaults {
        let vault = VaultId::parse(&info.id).context("the server returned an invalid vault id")?;
        let keyring = match &recovery {
            Some(recovery) => client
                .keyring(&info.id, "recovery")?
                .and_then(|slot| recovery.unwrap(&vault, &slot.blob).ok()),
            None => client
                .keyring(&info.id, "passphrase")?
                .and_then(|slot| keys::unwrap_with_passphrase(&vault, &secret, &slot.blob).ok()),
        };
        let Some(mut keyring) = keyring else {
            continue;
        };
        if let Some(rec) = &recovery {
            if keyring.recovery_public().is_none() {
                keyring.set_recovery_public(rec.public_key());
            }
        } else if keyring.passphrase_meta().is_none() {
            if let Ok(meta) = keys::derive_passphrase_public(&secret, Default::default()) {
                keyring.set_passphrase_meta(Some(meta));
            }
        }
        keyring.upsert_member(
            &vault,
            &account.device_id,
            account.keys.public(),
            &account.keys,
        );
        publish_keyring_slots_with_self(Some(account), client, &vault, &keyring, &[])?;
        state.reset_vault()?;
        state.set("vault_id", &info.id)?;
        return Ok(());
    }
    Err(NoMatchingVault.into())
}

/// Replaces the recovery key. The old one stops working.
pub fn regenerate_recovery(
    client: &Client,
    vault: &VaultId,
    keyring: &Keyring,
) -> Result<Zeroizing<String>> {
    let recovery = RecoveryKey::generate();
    let mut updated = keyring.clone();
    updated.set_recovery_public(recovery.public_key());
    if updated.has_members() {
        publish_keyring_slots_with_self(None, client, vault, &updated, &[])?;
    } else {
        client.write_keyrings(
            &vault.hex(),
            &[KeyringWrite {
                slot: "recovery".into(),
                blob: Some(recovery.wrap(&updated, vault)),
                expected: generation(client, vault, "recovery")?,
            }],
        )?;
    }
    Ok(recovery.words())
}

/// Sets or replaces the optional passphrase (Argon2id-protected key slot).
pub fn set_passphrase(
    client: &Client,
    vault: &VaultId,
    keyring: &Keyring,
    passphrase: &str,
) -> Result<()> {
    let meta = keys::derive_passphrase_public(passphrase, Default::default())?;
    let mut updated = keyring.clone();
    updated.set_passphrase_meta(Some(meta.clone()));
    if updated.has_members() {
        publish_keyring_slots_with_self(None, client, vault, &updated, &[])
    } else {
        let blob = keys::wrap_for_passphrase_public(&updated, vault, &meta)?;
        client.write_keyrings(
            &vault.hex(),
            &[KeyringWrite {
                slot: "passphrase".into(),
                blob: Some(blob),
                expected: generation(client, vault, "passphrase")?,
            }],
        )
    }
}

pub fn remove_passphrase(client: &Client, vault: &VaultId) -> Result<()> {
    let expected = generation(client, vault, "passphrase")?;
    if expected == 0 {
        return Ok(());
    }
    client.write_keyrings(
        &vault.hex(),
        &[KeyringWrite {
            slot: "passphrase".into(),
            blob: None,
            expected,
        }],
    )
}

pub fn remove_passphrase_and_sync_keyring(
    account: &Account,
    client: &Client,
    vault: &VaultId,
    keyring: &Keyring,
) -> Result<()> {
    let mut updated = keyring.clone();
    bootstrap_self_if_legacy(account, vault, &mut updated);
    updated.set_passphrase_meta(None);
    publish_keyring_slots_with_self(Some(account), client, vault, &updated, &["passphrase"])
}

/// Revokes `target_device_id` on the server and rotates the vault keyring to a
/// new epoch for all remaining verified devices, recovery key, and passphrase.
/// Returns `Ok(true)` when a rotation was published.
pub fn revoke_and_rotate(
    account: &Account,
    client: &Client,
    vault: Option<&VaultId>,
    target_device_id: &str,
) -> Result<bool> {
    let mut loaded = match vault {
        Some(v) if target_device_id != account.device_id => keyring(account, client, v)?,
        _ => None,
    };
    client.revoke_device(target_device_id)?;
    let (Some(vault), Some(mut kr)) = (vault, loaded.take()) else {
        return Ok(false);
    };
    bootstrap_self_if_legacy(account, vault, &mut kr);
    kr.remove_member(vault, target_device_id, &account.keys);
    kr.rotate();
    publish_keyring_slots_with_self(Some(account), client, vault, &kr, &[])?;
    Ok(true)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PairingPoll {
    Waiting { sas: Option<String> },
    Approved,
    Rejected,
}

/// Starts a pairing request from a newly enrolled device (`NeedsVault` stage).
pub fn start_pairing(client: &Client) -> Result<(VaultId, PairingInfo)> {
    let vaults = client.vaults()?;
    let first = vaults
        .first()
        .context("this account has no vault yet; create one instead")?;
    let vault = VaultId::parse(&first.id).context("the server returned an invalid vault id")?;
    let info = client.create_pairing(&vault.hex())?;
    Ok((vault, info))
}

/// Polls an outgoing pairing request; once approved, unwraps the device slot
/// and records `vault_id` locally.
pub fn poll_pairing(
    account: &Account,
    client: &Client,
    state: &mut State,
    vault: &VaultId,
    pairing_id: &str,
) -> Result<PairingPoll> {
    let info = match client.get_pairing(&vault.hex(), pairing_id) {
        Ok(info) => info,
        Err(error) if api_code(&error) == Some("not_found") => return Ok(PairingPoll::Rejected),
        Err(error) => return Err(error),
    };
    match info.state.as_str() {
        "pending" => Ok(PairingPoll::Waiting { sas: None }),
        "claimed" => {
            let sas = info
                .approver
                .as_ref()
                .and_then(|approver| device_public(approver).ok())
                .map(|ap| keys::pairing_code(vault, &ap, &account.keys.public()));
            Ok(PairingPoll::Waiting { sas })
        }
        "approved" => {
            ensure!(
                keyring(account, client, vault)?.is_some(),
                "pairing was approved, but the device key slot could not be read"
            );
            state.reset_vault()?;
            state.set("vault_id", &vault.hex())?;
            Ok(PairingPoll::Approved)
        }
        _ => Ok(PairingPoll::Rejected),
    }
}

/// Claims a pending pairing request on an active device and computes the 6-digit
/// short authentication string both screens must display identically.
pub fn claim_pairing(
    account: &Account,
    client: &Client,
    vault: &VaultId,
    pairing_id: &str,
) -> Result<(PairingInfo, String)> {
    client.advance_pairing(&vault.hex(), pairing_id, "claim")?;
    let info = client.get_pairing(&vault.hex(), pairing_id)?;
    let requester = device_public(&info.device)?;
    let sas = keys::pairing_code(vault, &account.keys.public(), &requester);
    Ok((info, sas))
}

/// Approves a claimed pairing request by endorsing the requester into the E2EE
/// keyring, wrapping its device slot, and advancing the pairing state.
pub fn approve_pairing(
    account: &Account,
    client: &Client,
    vault: &VaultId,
    pairing_id: &str,
) -> Result<()> {
    let info = client.get_pairing(&vault.hex(), pairing_id)?;
    ensure!(
        info.state == "claimed",
        "the pairing request must be claimed before it can be approved"
    );
    ensure!(
        info.approver
            .as_ref()
            .is_some_and(|a| a.id == account.device_id),
        "this pairing request was claimed by another device"
    );
    let requester = device_public(&info.device)?;
    let mut kr =
        keyring(account, client, vault)?.context("this device does not hold the vault key")?;
    bootstrap_self_if_legacy(account, vault, &mut kr);
    kr.upsert_member(vault, &info.device.id, requester, &account.keys);
    publish_keyring_slots_with_self(Some(account), client, vault, &kr, &[])?;
    client.advance_pairing(&vault.hex(), pairing_id, "approve")
}

pub fn reject_pairing(client: &Client, vault: &VaultId, pairing_id: &str) -> Result<()> {
    client.advance_pairing(&vault.hex(), pairing_id, "reject")
}

/// Computes the 6-digit SAS code for an incoming claimed pairing when claimed by `account`.
pub fn pairing_sas_for_approver(
    account: &Account,
    vault: &VaultId,
    pairing: &PairingInfo,
) -> Option<String> {
    if pairing.state != "claimed"
        || pairing
            .approver
            .as_ref()
            .is_none_or(|a| a.id != account.device_id)
    {
        return None;
    }
    let requester = device_public(&pairing.device).ok()?;
    Some(keys::pairing_code(
        vault,
        &account.keys.public(),
        &requester,
    ))
}

/// Signs this device out: revokes it on the server (best effort) and forgets
/// the local sync state. Local files are never touched.
pub fn disconnect(account: Option<&Account>, state: &mut State) -> Result<()> {
    if let Some(account) = account {
        if let Ok(client) = account.client() {
            if let Err(error) = client.revoke_device(&account.device_id) {
                // Already revoked or unknown is fine; anything else is reported
                // after the local state is cleared.
                if !matches!(
                    api_code(&error),
                    Some("revoked" | "unauthorized" | "not_found")
                ) {
                    state.reset_all()?;
                    return Err(
                        error.context("signed out locally, but the server could not be told")
                    );
                }
            }
        }
    }
    state.reset_all()
}

/// Short, stable fingerprint of a device key for display ("a1b2 c3d4").
pub fn key_fingerprint(signing_key_hex: &str) -> String {
    let digest = crypto::sha256(signing_key_hex.as_bytes());
    let hex = crypto::hex(&digest[..4]);
    format!("{} {}", &hex[..4], &hex[4..])
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::path::Path;
    use std::time::{Duration, Instant};

    struct TestSecrets;

    impl SecretStore for TestSecrets {
        fn protect(&self, plain: &[u8]) -> Result<Vec<u8>> {
            Ok(crypto::seal(&[7; 32], plain, b"device"))
        }

        fn unprotect(&self, sealed: &[u8]) -> Result<Zeroizing<Vec<u8>>> {
            crypto::open(&[7; 32], sealed, b"device")
        }
    }

    #[test]
    fn pending_identities_are_isolated_by_normalized_server_and_token() {
        let mut state = State::open_file(Path::new(":memory:")).unwrap();
        let token = parse_token(&"a".repeat(64)).unwrap();
        let first_server = Client::new(" https://SYNC.example.com:443/ ").unwrap();
        let (first, _) = pending_identity(
            &mut state,
            &TestSecrets,
            first_server.base_url(),
            &token,
            "First name",
        )
        .unwrap();
        let second_token = parse_token(&"b".repeat(64)).unwrap();
        let (other_token, _) = pending_identity(
            &mut state,
            &TestSecrets,
            first_server.base_url(),
            &second_token,
            "Other token",
        )
        .unwrap();
        let (other_server, _) = pending_identity(
            &mut state,
            &TestSecrets,
            "https://other.example.com",
            &token,
            "Other server",
        )
        .unwrap();
        let same_server = Client::new("https://sync.example.com").unwrap();
        let pasted_token =
            parse_token(&format!(" {}\n{} ", "A".repeat(32), "A".repeat(32))).unwrap();
        let (retried, pending) = pending_identity(
            &mut state,
            &TestSecrets,
            same_server.base_url(),
            &pasted_token,
            "Changed name",
        )
        .unwrap();
        assert_eq!(first.public(), retried.public());
        assert_eq!(pending.device_name, "First name");
        assert_ne!(first.public(), other_token.public());
        assert_ne!(first.public(), other_server.public());
    }

    #[test]
    fn enrollment_reuses_identity_after_exhausted_retries_and_restart() {
        let dir = tempfile::Builder::new()
            .prefix("mochi-enrollment-test-")
            .tempdir()
            .unwrap();
        let db_path = dir.path().join("state.sqlite3");
        let mut state = State::open_file(&db_path).unwrap();
        let old_keys = DeviceKeys::generate();
        let old_secret = base64::engine::general_purpose::STANDARD
            .encode(TestSecrets.protect(&*old_keys.to_secret_bytes()).unwrap());
        state
            .finish_enrollment(
                "https://old.example.com",
                "old-device",
                "old-account",
                "Old",
                &old_secret,
            )
            .unwrap();
        state.set("vault_id", &"1".repeat(32)).unwrap();
        state.set("checkpoint", "42").unwrap();

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        listener.set_nonblocking(true).unwrap();
        let server_db = db_path.clone();
        let server = std::thread::spawn(move || {
            let mut identities = Vec::new();
            for attempt in 0..8 {
                let deadline = Instant::now() + Duration::from_secs(10);
                let mut stream = loop {
                    match listener.accept() {
                        Ok((stream, _)) => break stream,
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                            assert!(Instant::now() < deadline, "enrollment request timed out");
                            std::thread::sleep(Duration::from_millis(5));
                        }
                        Err(error) => panic!("{error}"),
                    }
                };
                stream.set_nonblocking(false).unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut reader = BufReader::new(&mut stream);
                let mut request = String::new();
                reader.read_line(&mut request).unwrap();
                let mut length = 0;
                loop {
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    if line == "\r\n" {
                        break;
                    }
                    if let Some((name, value)) = line.split_once(':') {
                        if name.eq_ignore_ascii_case("content-length") {
                            length = value.trim().parse::<usize>().unwrap();
                        }
                    }
                }
                let mut body = vec![0; length];
                reader.read_exact(&mut body).unwrap();
                let (status, body) = if attempt == 0 || attempt == 6 {
                    assert!(request.starts_with("GET /v1/info "));
                    let conn = rusqlite::Connection::open(&server_db).unwrap();
                    let pending: i64 = conn
                        .query_row(
                            "SELECT COUNT(*) FROM meta WHERE key LIKE 'pending_enrollment:%'",
                            [],
                            |row| row.get(0),
                        )
                        .unwrap();
                    assert_eq!(
                        pending, 1,
                        "identity must be durable before the first request"
                    );
                    (
                        200,
                        serde_json::json!({
                            "name": "test", "version": "1", "protocols": [1], "server_time": 0,
                            "limits": {"max_chunk_bytes": 1, "max_pack_bytes": 1,
                                "max_commit_bytes": 1, "max_commit_entries": 1,
                                "max_revision_bytes": 1, "max_chunk_refs": 1,
                                "max_batch_ids": 1, "max_page_changes": 1, "max_keyring_bytes": 1}
                        })
                        .to_string(),
                    )
                } else {
                    assert!(request.starts_with("POST /v1/enroll "));
                    let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
                    assert_eq!(body["name"], "New");
                    identities.push((body["signing_key"].clone(), body["agreement_key"].clone()));
                    if attempt == 7 {
                        (200, serde_json::json!({"device_id": "2".repeat(32), "account_id": "3".repeat(32)}).to_string())
                    } else {
                        // The server accepted the first request, but all response
                        // attempts fail until the user retries after restarting.
                        (503, r#"{"error":{"code":"unavailable"}}"#.to_owned())
                    }
                };
                write!(stream, "HTTP/1.1 {status} Test\r\nContent-Length: {}\r\nRetry-After: 0\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
            }
            identities
        });

        let token = "a".repeat(64);
        assert!(enroll(&mut state, &TestSecrets, &url, &token, "New").is_err());
        let old_account = load(&state, &TestSecrets).unwrap().unwrap();
        assert_eq!(old_account.keys.public(), old_keys.public());
        assert_eq!(old_account.device_id, "old-device");
        assert_eq!(state.checkpoint().unwrap(), 42);
        drop(state);
        let mut state = State::open_file(&db_path).unwrap();
        let account = enroll(
            &mut state,
            &TestSecrets,
            &format!(" {url}/ "),
            &token.to_uppercase(),
            "Renamed after restarting",
        )
        .unwrap();
        let identities = server.join().unwrap();
        assert_eq!(identities.len(), 6);
        assert_eq!(account.device_name, "New");
        assert!(identities.iter().all(|identity| identity == &identities[0]));
        assert_eq!(identities[0].0, crypto::hex(&account.keys.public().signing));
        assert_eq!(
            identities[0].1,
            crypto::hex(&account.keys.public().agreement)
        );
        let loaded = load(&state, &TestSecrets).unwrap().unwrap();
        assert_eq!(loaded.device_id, "2".repeat(32));
        assert_eq!(loaded.device_name, "New");
        assert_eq!(state.checkpoint().unwrap(), 0);
        assert!(state.get("vault_id").unwrap().is_none());
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM meta", [], |row| row.get(0))
            .unwrap();
        assert_eq!(count, 5, "only the complete active identity remains");
    }
}
