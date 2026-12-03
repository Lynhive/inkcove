//! 内容定义分块（CDC）与分块加密（`DESIGN.md` §4.2）。
//!
//! FastCDC 分块边界仅取决于字节内容：在大文件头部附近插入文本只会改变编辑点周边的分块，
//! 其余分块保持不变，以此支撑增量传输与跨文件去重。
use std::io::{Read, Write};

use anyhow::{ensure, Context, Result};
use flate2::{read::DeflateDecoder, write::DeflateEncoder, Compression};

use crate::crypto;
use crate::keys::{Keyring, VaultId};

pub const MIN_CHUNK: u32 = 16 * 1024;
pub const AVG_CHUNK: u32 = 64 * 1024;
pub const MAX_CHUNK: u32 = 256 * 1024;
/// Upper bound of an encoded chunk: header + nonce + tag + incompressible payload.
pub const MAX_ENCODED_CHUNK: usize = MAX_CHUNK as usize + 64;

const FORMAT_VERSION: u8 = 1;
const FLAG_DEFLATE: u8 = 1;
const HEADER_LEN: usize = 6;

pub type ChunkId = [u8; 32];

/// Splits a byte buffer into content-defined chunks.
pub fn split(data: &[u8]) -> Vec<&[u8]> {
    if data.is_empty() {
        return Vec::new();
    }
    fastcdc::v2020::FastCDC::new(data, MIN_CHUNK, AVG_CHUNK, MAX_CHUNK)
        .map(|chunk| &data[chunk.offset..chunk.offset + chunk.length])
        .collect()
}

/// Streams content-defined chunks from a reader without loading the whole file.
pub fn split_reader<R: Read>(reader: R) -> impl Iterator<Item = Result<Vec<u8>>> {
    fastcdc::v2020::StreamCDC::new(reader, MIN_CHUNK, AVG_CHUNK, MAX_CHUNK).map(|chunk| {
        chunk
            .map(|chunk| chunk.data)
            .context("failed to read file while chunking")
    })
}

pub fn chunk_id(keyring: &Keyring, plaintext: &[u8]) -> ChunkId {
    crypto::hmac(keyring.stable().chunk_id.as_ref(), &[b"chunk\0", plaintext])
}

fn associated_data(vault: &VaultId, id: &ChunkId, flags: u8, epoch: u32) -> Vec<u8> {
    let mut aad = b"mochi-sync chunk v1\0".to_vec();
    aad.extend_from_slice(&vault.0);
    aad.extend_from_slice(id);
    aad.push(flags);
    aad.extend_from_slice(&epoch.to_be_bytes());
    aad
}

/// Encrypts one chunk. Returns its keyed id and the blob to upload.
pub fn encode(keyring: &Keyring, vault: &VaultId, plaintext: &[u8]) -> Result<(ChunkId, Vec<u8>)> {
    ensure!(
        plaintext.len() <= MAX_CHUNK as usize,
        "chunk exceeds the maximum size"
    );
    let id = chunk_id(keyring, plaintext);
    let compressed = {
        let mut encoder = DeflateEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(plaintext)?;
        encoder.finish()?
    };
    // Compress only when it saves at least 5 %; otherwise skip the CPU on decode.
    let (flags, payload) = if compressed.len() * 100 <= plaintext.len() * 95 {
        (FLAG_DEFLATE, compressed.as_slice())
    } else {
        (0, plaintext)
    };
    let keys = keyring.current_subkeys();
    let mut blob = Vec::with_capacity(HEADER_LEN + payload.len() + 40);
    blob.push(FORMAT_VERSION);
    blob.push(flags);
    blob.extend_from_slice(&keys.epoch.to_be_bytes());
    blob.extend(crypto::seal(
        &keys.chunk,
        payload,
        &associated_data(vault, &id, flags, keys.epoch),
    ));
    Ok((id, blob))
}

/// Decrypts a downloaded chunk and verifies it is the content `id` names.
pub fn decode(keyring: &Keyring, vault: &VaultId, id: &ChunkId, blob: &[u8]) -> Result<Vec<u8>> {
    ensure!(
        blob.len() > HEADER_LEN && blob.len() <= MAX_ENCODED_CHUNK,
        "chunk has an invalid size"
    );
    ensure!(blob[0] == FORMAT_VERSION, "unsupported chunk format");
    let flags = blob[1];
    ensure!(flags & !FLAG_DEFLATE == 0, "unknown chunk flags");
    let epoch = u32::from_be_bytes([blob[2], blob[3], blob[4], blob[5]]);
    let keys = keyring.subkeys(epoch)?;
    let payload = crypto::open(
        &keys.chunk,
        &blob[HEADER_LEN..],
        &associated_data(vault, id, flags, epoch),
    )
    .context("chunk failed authentication")?;
    let plaintext = if flags & FLAG_DEFLATE != 0 {
        // Bound the output so a malicious stream cannot exhaust memory.
        let mut out = Vec::new();
        DeflateDecoder::new(payload.as_slice())
            .take(MAX_CHUNK as u64 + 1)
            .read_to_end(&mut out)
            .context("chunk failed to decompress")?;
        ensure!(
            out.len() <= MAX_CHUNK as usize,
            "chunk expands beyond the size limit"
        );
        out
    } else {
        payload.to_vec()
    };
    ensure!(
        crypto::ct_eq(&chunk_id(keyring, &plaintext), id),
        "chunk content does not match its id"
    );
    Ok(plaintext)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pseudo_random(len: usize, seed: u64) -> Vec<u8> {
        let mut state = seed;
        (0..len)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                (state >> 24) as u8
            })
            .collect()
    }

    #[test]
    fn insertion_near_the_start_reuses_most_chunks() {
        let original = pseudo_random(2 * 1024 * 1024, 7);
        let mut edited = original.clone();
        edited.splice(1000..1000, b"inserted paragraph".iter().copied());
        let keyring = Keyring::generate();
        let ids = |data: &[u8]| {
            split(data)
                .into_iter()
                .map(|c| chunk_id(&keyring, c))
                .collect::<std::collections::HashSet<_>>()
        };
        let (before, after) = (ids(&original), ids(&edited));
        let new = after.difference(&before).count();
        assert!(new <= 2, "only chunks near the edit change, got {new}");
        assert!(before.len() >= 16);
        let chunks = split(&original);
        assert_eq!(chunks.concat(), original);
        assert!(chunks.iter().all(|c| c.len() <= MAX_CHUNK as usize));
        let streamed = split_reader(original.as_slice())
            .collect::<Result<Vec<_>>>()
            .unwrap();
        assert_eq!(streamed.concat(), original);
        assert_eq!(streamed.len(), chunks.len());
    }

    #[test]
    fn chunks_round_trip_compress_when_useful_and_detect_tampering() {
        let keyring = Keyring::generate();
        let vault = VaultId::random();
        let text = "Mochi 笔记 ".repeat(5000).into_bytes();
        let text = &text[..text.len().min(MAX_CHUNK as usize)];
        let (id, blob) = encode(&keyring, &vault, text).unwrap();
        assert!(blob.len() < text.len() / 4, "repetitive text is compressed");
        assert_eq!(decode(&keyring, &vault, &id, &blob).unwrap(), text);

        let noise = pseudo_random(100_000, 3);
        let (noise_id, noise_blob) = encode(&keyring, &vault, &noise).unwrap();
        assert_eq!(noise_blob[1], 0, "incompressible data is stored raw");
        assert_eq!(
            decode(&keyring, &vault, &noise_id, &noise_blob).unwrap(),
            noise
        );

        let mut tampered = blob.clone();
        tampered[20] ^= 1;
        assert!(decode(&keyring, &vault, &id, &tampered).is_err());
        assert!(
            decode(&keyring, &vault, &noise_id, &blob).is_err(),
            "ids are bound"
        );
        assert!(decode(&keyring, &VaultId::random(), &id, &blob).is_err());
        assert!(decode(&Keyring::generate(), &vault, &id, &blob).is_err());
        let mut wrong_flag = blob.clone();
        wrong_flag[1] = 0;
        assert!(decode(&keyring, &vault, &id, &wrong_flag).is_err());
    }

    #[test]
    fn identical_content_has_identical_ids_after_rotation() {
        let mut keyring = Keyring::generate();
        let vault = VaultId::random();
        let (before, old_blob) = encode(&keyring, &vault, b"same content").unwrap();
        keyring.rotate();
        let (after, new_blob) = encode(&keyring, &vault, b"same content").unwrap();
        assert_eq!(before, after, "dedup survives key rotation");
        assert_eq!(new_blob[2..6], 2u32.to_be_bytes());
        assert_eq!(
            decode(&keyring, &vault, &before, &old_blob).unwrap(),
            b"same content"
        );
    }
}
