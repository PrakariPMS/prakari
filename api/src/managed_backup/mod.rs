pub mod bucket;
pub mod images;
pub mod keys;
pub mod recovery_pdf;
pub mod snapshot;

use std::fmt::Write as _;

use chrono::{DateTime, FixedOffset};
use prakari::ids::fill_random_bytes;
use sha2::{Digest, Sha256};

const CROCKFORD_ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
const ULID_LENGTH: usize = 26;
const ULID_BITS_PER_CHAR: usize = 5;
const ULID_CHAR_MASK: u128 = 0b1_1111;
const ULID_TIMESTAMP_BITS: u32 = 48;
const ULID_RANDOM_BITS: u32 = 80;
const ULID_RANDOM_BYTES: usize = 10;
const HMAC_BLOCK_SIZE: usize = 64;
const HMAC_IPAD: u8 = 0x36;
const HMAC_OPAD: u8 = 0x5c;
const MAX_PRACTICE_ID_LEN: usize = 128;

pub(crate) fn hex_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

pub(crate) fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
    let mut key_block = [0u8; HMAC_BLOCK_SIZE];
    if key.len() > HMAC_BLOCK_SIZE {
        let hashed = Sha256::digest(key);
        key_block[..32].copy_from_slice(&hashed);
    } else {
        key_block[..key.len()].copy_from_slice(key);
    }
    let mut inner_pad = [0u8; HMAC_BLOCK_SIZE];
    let mut outer_pad = [0u8; HMAC_BLOCK_SIZE];
    for index in 0..HMAC_BLOCK_SIZE {
        inner_pad[index] = key_block[index] ^ HMAC_IPAD;
        outer_pad[index] = key_block[index] ^ HMAC_OPAD;
    }
    let mut inner = Sha256::new();
    inner.update(inner_pad);
    inner.update(data);
    let inner_digest = inner.finalize();

    let mut outer = Sha256::new();
    outer.update(outer_pad);
    outer.update(inner_digest);
    let outer_digest = outer.finalize();

    let mut out = [0u8; 32];
    out.copy_from_slice(&outer_digest);
    out
}

pub(crate) fn ulid_at(now: DateTime<FixedOffset>) -> Result<String, String> {
    let millis = now.timestamp_millis();
    let timestamp = u128::try_from(millis)
        .ok()
        .filter(|value| *value < 1 << ULID_TIMESTAMP_BITS)
        .ok_or_else(|| format!("timestamp out of ULID range: {millis}"))?;
    let mut random_bytes = [0u8; ULID_RANDOM_BYTES];
    fill_random_bytes(&mut random_bytes)
        .map_err(|failure| format!("cannot generate random ULID bytes: {failure}"))?;
    let randomness = random_bytes
        .iter()
        .fold(0u128, |bits, byte| (bits << 8) | u128::from(*byte));
    let combined = (timestamp << ULID_RANDOM_BITS) | randomness;
    Ok((0..ULID_LENGTH)
        .rev()
        .map(|position| {
            let index = (combined >> (position * ULID_BITS_PER_CHAR)) & ULID_CHAR_MASK;
            char::from(CROCKFORD_ALPHABET[index as usize])
        })
        .collect())
}

pub(crate) fn utc_stamp(now: DateTime<FixedOffset>) -> String {
    now.naive_utc().format("%Y%m%dT%H%M%SZ").to_string()
}

pub(crate) fn iso_utc(now: DateTime<FixedOffset>) -> String {
    now.naive_utc().format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

pub(crate) fn validate_practice_id(practice_id: &str) -> Result<(), String> {
    if practice_id.is_empty() || practice_id.len() > MAX_PRACTICE_ID_LEN {
        return Err(format!("invalid practice_id {practice_id:?}"));
    }
    if !practice_id
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
    {
        return Err(format!(
            "practice_id {practice_id:?} must contain only ASCII letters, digits, '-' or '_'"
        ));
    }
    Ok(())
}
