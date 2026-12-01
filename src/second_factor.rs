use chrono::{Duration, NaiveDateTime};
use rusqlite::{OptionalExtension, params};

use crate::commands::{self, CommandError, CommandRequest};
use crate::credentials::{self, LOCKOUT_MINUTES, MAX_FAILED_ATTEMPTS};
use crate::dates::SqlInstant;
use crate::db::{Db, SYSTEM_USER_ID};
use crate::ids::{fill_random_bytes, new_ulid};
use crate::permissions::{Access, Permission, SECURITY_ADMIN};
use crate::users;

pub const STEP_SECONDS: i64 = 30;
pub const SECRET_BYTES: usize = 20;
pub const SECRET_CHARS: usize = 32;
pub const CODE_DIGITS: usize = 6;

const BASE32_ALPHABET: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
const ENROLL_SECOND_FACTOR: &str = "enroll_second_factor";
const VERIFY_SECOND_FACTOR: &str = "second_factor";
const CLEAR_SECOND_FACTOR: &str = "clear_second_factor";
const USER_TABLE: &str = "user";
const MANAGE_USERS: Access = Access {
    permission: Permission::UsersManage,
    office_id: None,
};

#[derive(Debug)]
pub enum SecondFactorError {
    CodeMismatch,
    Locked,
    Refused,
    NotEnrolled,
    NoPendingEnrollment,
    UnknownUser,
    SystemUser,
    RandomFailed(String),
    Database(rusqlite::Error),
}

impl From<rusqlite::Error> for SecondFactorError {
    fn from(failure: rusqlite::Error) -> Self {
        SecondFactorError::Database(failure)
    }
}

impl From<SecondFactorError> for CommandError {
    fn from(failure: SecondFactorError) -> Self {
        match failure {
            SecondFactorError::Database(failure) => CommandError::Database(failure),
            other => CommandError::SecondFactor(other),
        }
    }
}

pub mod office_network {
    use std::fmt;
    use std::net::IpAddr;

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Cidr {
        V4 { network: u32, prefix: u8 },
        V6 { network: u128, prefix: u8 },
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct CidrError(pub String);

    impl fmt::Display for CidrError {
        fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            formatter.write_str(&self.0)
        }
    }

    impl Cidr {
        pub fn parse(text: &str) -> Result<Self, CidrError> {
            let Some((addr_text, prefix_text)) = text.split_once('/') else {
                return Err(CidrError(text.to_string()));
            };
            if prefix_text.contains('/')
                || addr_text != addr_text.trim()
                || prefix_text != prefix_text.trim()
            {
                return Err(CidrError(text.to_string()));
            }
            let addr: IpAddr = addr_text.parse().map_err(|_| CidrError(text.to_string()))?;
            let prefix: u8 = prefix_text
                .parse()
                .map_err(|_| CidrError(text.to_string()))?;
            match addr {
                IpAddr::V4(v4) if prefix <= 32 => {
                    let mask = v4_mask(prefix);
                    Ok(Cidr::V4 {
                        network: u32::from(v4) & mask,
                        prefix,
                    })
                }
                IpAddr::V6(v6) if prefix <= 128 => {
                    let mask = v6_mask(prefix);
                    Ok(Cidr::V6 {
                        network: u128::from(v6) & mask,
                        prefix,
                    })
                }
                _ => Err(CidrError(text.to_string())),
            }
        }
    }

    pub fn defaults() -> Vec<Cidr> {
        [
            "127.0.0.0/8",
            "10.0.0.0/8",
            "172.16.0.0/12",
            "192.168.0.0/16",
            "::1/128",
            "fc00::/7",
        ]
        .into_iter()
        .map(|entry| Cidr::parse(entry).expect("default CIDR is valid"))
        .collect()
    }

    pub fn contains(networks: &[Cidr], address: IpAddr) -> bool {
        let canonical = address.to_canonical();
        for cidr in networks {
            match (cidr, canonical) {
                (Cidr::V4 { network, prefix }, IpAddr::V4(v4))
                    if (u32::from(v4) & v4_mask(*prefix)) == *network =>
                {
                    return true;
                }
                (Cidr::V6 { network, prefix }, IpAddr::V6(v6))
                    if (u128::from(v6) & v6_mask(*prefix)) == *network =>
                {
                    return true;
                }
                _ => {}
            }
        }
        false
    }

    fn v4_mask(prefix: u8) -> u32 {
        if prefix == 0 {
            0
        } else {
            !0u32 << (32 - prefix)
        }
    }

    fn v6_mask(prefix: u8) -> u128 {
        if prefix == 0 {
            0
        } else {
            !0u128 << (128 - prefix)
        }
    }
}

pub fn generate_secret() -> Result<String, SecondFactorError> {
    let mut bytes = [0u8; SECRET_BYTES];
    fill_random_bytes(&mut bytes)
        .map_err(|failure| SecondFactorError::RandomFailed(failure.to_string()))?;
    Ok(encode_base32(&bytes))
}

pub fn otpauth_uri(issuer: &str, account: &str, secret: &str) -> String {
    let encoded_issuer = percent_encode(issuer);
    let encoded_account = percent_encode(account);
    format!(
        "otpauth://totp/{encoded_issuer}:{encoded_account}?secret={secret}&issuer={encoded_issuer}&algorithm=SHA1&digits={CODE_DIGITS}&period={STEP_SECONDS}"
    )
}

pub fn totp_code(secret: &str, step: i64) -> Option<String> {
    if step < 0 {
        return None;
    }
    let key = decode_base32(secret)?;
    Some(format!("{:06}", hotp_value(&key, step as u64)))
}

pub fn accept_code(secret: &str, code: &str, now_unix: i64, last_step: Option<i64>) -> Option<i64> {
    let trimmed = code.trim();
    if trimmed.len() != CODE_DIGITS || !trimmed.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    if now_unix < 0 {
        return None;
    }
    let key = decode_base32(secret)?;
    let current = now_unix / STEP_SECONDS;
    for delta in [-1i64, 0, 1] {
        let Some(step) = current.checked_add(delta) else {
            continue;
        };
        if step < 0 {
            continue;
        }
        if last_step.is_some_and(|previous| step <= previous) {
            continue;
        }
        let expected = format!("{:06}", hotp_value(&key, step as u64));
        if constant_time_equal(expected.as_bytes(), trimmed.as_bytes()) {
            return Some(step);
        }
    }
    None
}

pub fn has_second_factor(db: &Db, user_id: &str) -> rusqlite::Result<bool> {
    db.conn().query_row(
        "SELECT EXISTS (SELECT 1 FROM user_second_factor WHERE user_id = ?1)",
        [user_id],
        |row| row.get(0),
    )
}

pub fn enroll_second_factor(
    db: &Db,
    request: &CommandRequest,
    secret: Option<&str>,
    code: &str,
) -> Result<String, CommandError> {
    commands::run_authenticated(
        db,
        ENROLL_SECOND_FACTOR,
        request,
        |db, command_id| -> Result<String, CommandError> {
            let secret = secret.ok_or(SecondFactorError::NoPendingEnrollment)?;
            let now = db.now_utc();
            let step = accept_code(secret, code, now.and_utc().timestamp(), None)
                .ok_or(SecondFactorError::CodeMismatch)?;
            db.conn().execute(
                "INSERT INTO user_second_factor \
                 (user_id, secret, enrolled_at, last_step, command_id) \
                 VALUES (?1, ?2, ?3, ?4, ?5) \
                 ON CONFLICT (user_id) DO UPDATE SET \
                   secret = excluded.secret, \
                   enrolled_at = excluded.enrolled_at, \
                   last_step = excluded.last_step, \
                   command_id = excluded.command_id",
                params![
                    request.user_id,
                    secret,
                    SqlInstant(now),
                    step,
                    command_id.id(),
                ],
            )?;
            commands::audit_success(
                db,
                request,
                ENROLL_SECOND_FACTOR,
                USER_TABLE,
                request.user_id,
                None,
                command_id,
            )?;
            Ok(request.user_id.to_string())
        },
    )
}

pub fn verify_second_factor(db: &Db, user_id: &str, code: &str) -> Result<(), SecondFactorError> {
    db.in_transaction(|db| attempt_second_factor(db, user_id, code))?
}

pub fn clear_second_factor(
    db: &Db,
    request: &CommandRequest,
    user_id: &str,
) -> Result<String, CommandError> {
    commands::run_refusable(
        db,
        CLEAR_SECOND_FACTOR,
        request,
        MANAGE_USERS,
        None,
        |db, command_id| -> Result<String, CommandError> {
            require_can_clear(db, request.user_id, user_id)?;
            db.conn().execute(
                "DELETE FROM user_second_factor WHERE user_id = ?1",
                [user_id],
            )?;
            commands::audit_success(
                db,
                request,
                CLEAR_SECOND_FACTOR,
                USER_TABLE,
                user_id,
                None,
                command_id,
            )?;
            Ok(user_id.to_string())
        },
    )
}

pub(crate) fn can_clear_second_factor(
    db: &Db,
    actor_id: &str,
    user_id: &str,
) -> Result<bool, CommandError> {
    match require_can_clear(db, actor_id, user_id) {
        Ok(()) => Ok(true),
        Err(
            CommandError::Forbidden {
                permission: Permission::SecurityAdmin,
            }
            | CommandError::SecondFactor(
                SecondFactorError::NotEnrolled
                | SecondFactorError::UnknownUser
                | SecondFactorError::SystemUser,
            ),
        ) => Ok(false),
        Err(failure) => Err(failure),
    }
}

fn require_can_clear(db: &Db, actor_id: &str, user_id: &str) -> Result<(), CommandError> {
    if user_id == SYSTEM_USER_ID {
        return Err(SecondFactorError::SystemUser.into());
    }
    let exists: bool = db.conn().query_row(
        "SELECT EXISTS (SELECT 1 FROM user WHERE id = ?1)",
        [user_id],
        |row| row.get(0),
    )?;
    if !exists {
        return Err(SecondFactorError::UnknownUser.into());
    }
    if credentials::holds_protected_access(db, user_id)? {
        commands::require_permission(db, actor_id, &SECURITY_ADMIN)?;
    }
    if !has_second_factor(db, user_id)? {
        return Err(SecondFactorError::NotEnrolled.into());
    }
    Ok(())
}

struct StoredFactor {
    secret: String,
    last_step: Option<i64>,
}

struct LockState {
    failed_attempts: i64,
    locked_until: Option<NaiveDateTime>,
}

fn attempt_second_factor(
    db: &Db,
    user_id: &str,
    code: &str,
) -> rusqlite::Result<Result<(), SecondFactorError>> {
    let now = db.now_utc();
    let lock = load_lock_state(db, user_id)?;
    let mut failed_attempts = lock.as_ref().map_or(0, |state| state.failed_attempts);
    if let Some(locked_until) = lock.as_ref().and_then(|state| state.locked_until) {
        if locked_until > now {
            audit_second_factor(db, user_id, "failed")?;
            return Ok(Err(SecondFactorError::Locked));
        }
        failed_attempts = 0;
    }
    if users::is_deactivated(db, user_id)? {
        audit_second_factor(db, user_id, "denied")?;
        return Ok(Err(SecondFactorError::Refused));
    }
    let Some(factor) = load_factor(db, user_id)? else {
        audit_second_factor(db, user_id, "failed")?;
        return Ok(Err(SecondFactorError::NotEnrolled));
    };
    if let Some(step) = accept_code(
        &factor.secret,
        code,
        now.and_utc().timestamp(),
        factor.last_step,
    ) {
        db.conn().execute(
            "UPDATE user_second_factor SET last_step = ?1 WHERE user_id = ?2",
            params![step, user_id],
        )?;
        if lock.is_some() {
            record_lock_progress(db, user_id, 0, None)?;
        }
        audit_second_factor(db, user_id, "success")?;
        return Ok(Ok(()));
    }
    if lock.is_some() {
        failed_attempts += 1;
        let locked_until = (failed_attempts >= MAX_FAILED_ATTEMPTS)
            .then(|| now + Duration::minutes(LOCKOUT_MINUTES));
        record_lock_progress(db, user_id, failed_attempts, locked_until)?;
    }
    audit_second_factor(db, user_id, "failed")?;
    Ok(Err(SecondFactorError::CodeMismatch))
}

fn load_lock_state(db: &Db, user_id: &str) -> rusqlite::Result<Option<LockState>> {
    db.conn()
        .query_row(
            "SELECT failed_attempts, locked_until FROM user_credential WHERE user_id = ?1",
            [user_id],
            |row| {
                let locked_until: Option<SqlInstant> = row.get(1)?;
                Ok(LockState {
                    failed_attempts: row.get(0)?,
                    locked_until: locked_until.map(|instant| instant.0),
                })
            },
        )
        .optional()
}

fn load_factor(db: &Db, user_id: &str) -> rusqlite::Result<Option<StoredFactor>> {
    db.conn()
        .query_row(
            "SELECT secret, last_step FROM user_second_factor WHERE user_id = ?1",
            [user_id],
            |row| {
                Ok(StoredFactor {
                    secret: row.get(0)?,
                    last_step: row.get(1)?,
                })
            },
        )
        .optional()
}

fn record_lock_progress(
    db: &Db,
    user_id: &str,
    failed_attempts: i64,
    locked_until: Option<NaiveDateTime>,
) -> rusqlite::Result<()> {
    db.conn().execute(
        "UPDATE user_credential SET failed_attempts = ?1, locked_until = ?2 WHERE user_id = ?3",
        params![failed_attempts, locked_until.map(SqlInstant), user_id],
    )?;
    Ok(())
}

fn audit_second_factor(db: &Db, user_id: &str, outcome: &str) -> rusqlite::Result<()> {
    db.conn().execute(
        "INSERT INTO audit_event \
         (id, position, occurred_at, user_id, action, target_table, target_id, outcome) \
         VALUES (?5, (SELECT COALESCE(MAX(position), 0) + 1 FROM audit_event), ?1, ?2, ?3, ?4, ?2, ?6)",
        params![
            SqlInstant(db.now_utc()),
            user_id,
            VERIFY_SECOND_FACTOR,
            USER_TABLE,
            new_ulid(db)?,
            outcome,
        ],
    )?;
    Ok(())
}

fn encode_base32(bytes: &[u8; SECRET_BYTES]) -> String {
    let mut out = String::with_capacity(SECRET_CHARS);
    for chunk in bytes.as_chunks::<5>().0 {
        let bits = (u64::from(chunk[0]) << 32)
            | (u64::from(chunk[1]) << 24)
            | (u64::from(chunk[2]) << 16)
            | (u64::from(chunk[3]) << 8)
            | u64::from(chunk[4]);
        for shift in [35, 30, 25, 20, 15, 10, 5, 0] {
            let index = ((bits >> shift) & 0x1f) as usize;
            out.push(char::from(BASE32_ALPHABET[index]));
        }
    }
    out
}

fn decode_base32(text: &str) -> Option<[u8; SECRET_BYTES]> {
    let input = text.as_bytes();
    if input.len() != SECRET_CHARS {
        return None;
    }
    let mut out = [0u8; SECRET_BYTES];
    for (block, chunk) in input.as_chunks::<8>().0.iter().enumerate() {
        let mut bits = 0u64;
        for &byte in chunk {
            let value = match byte {
                b'A'..=b'Z' => byte - b'A',
                b'2'..=b'7' => byte - b'2' + 26,
                _ => return None,
            };
            bits = (bits << 5) | u64::from(value);
        }
        let base = block * 5;
        out[base] = ((bits >> 32) & 0xff) as u8;
        out[base + 1] = ((bits >> 24) & 0xff) as u8;
        out[base + 2] = ((bits >> 16) & 0xff) as u8;
        out[base + 3] = ((bits >> 8) & 0xff) as u8;
        out[base + 4] = (bits & 0xff) as u8;
    }
    Some(out)
}

fn hotp_value(key: &[u8], counter: u64) -> u32 {
    let mac = hmac_sha1(key, &counter.to_be_bytes());
    let offset = usize::from(mac[19] & 0x0f);
    let binary = u32::from_be_bytes([
        mac[offset] & 0x7f,
        mac[offset + 1],
        mac[offset + 2],
        mac[offset + 3],
    ]);
    binary % 1_000_000
}

fn hmac_sha1(key: &[u8], message: &[u8]) -> [u8; 20] {
    let mut block = [0u8; 64];
    if key.len() > 64 {
        let hashed = sha1(key);
        block[..20].copy_from_slice(&hashed);
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let mut inner = Vec::with_capacity(64 + message.len());
    for byte in block {
        inner.push(byte ^ 0x36);
    }
    inner.extend_from_slice(message);
    let inner_hash = sha1(&inner);
    let mut outer = [0u8; 84];
    for (index, byte) in block.into_iter().enumerate() {
        outer[index] = byte ^ 0x5c;
    }
    outer[64..].copy_from_slice(&inner_hash);
    sha1(&outer)
}

fn sha1(message: &[u8]) -> [u8; 20] {
    let mut state: [u32; 5] = [
        0x6745_2301,
        0xEFCD_AB89,
        0x98BA_DCFE,
        0x1032_5476,
        0xC3D2_E1F0,
    ];
    let bit_length = (message.len() as u64).wrapping_mul(8);
    let mut padded = Vec::with_capacity(message.len() + 72);
    padded.extend_from_slice(message);
    padded.push(0x80);
    while padded.len() % 64 != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_length.to_be_bytes());
    for chunk in padded.as_chunks::<64>().0 {
        let mut words = [0u32; 80];
        for (index, slot) in words[..16].iter_mut().enumerate() {
            let offset = index * 4;
            *slot = u32::from_be_bytes([
                chunk[offset],
                chunk[offset + 1],
                chunk[offset + 2],
                chunk[offset + 3],
            ]);
        }
        for index in 16..80 {
            words[index] =
                (words[index - 3] ^ words[index - 8] ^ words[index - 14] ^ words[index - 16])
                    .rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = state;
        for (index, &word) in words.iter().enumerate() {
            let (mixed, constant) = match index {
                0..=19 => ((b & c) | ((!b) & d), 0x5A82_7999u32),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1u32),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
                _ => (b ^ c ^ d, 0xCA62_C1D6),
            };
            let next = a
                .rotate_left(5)
                .wrapping_add(mixed)
                .wrapping_add(e)
                .wrapping_add(constant)
                .wrapping_add(word);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = next;
        }
        state[0] = state[0].wrapping_add(a);
        state[1] = state[1].wrapping_add(b);
        state[2] = state[2].wrapping_add(c);
        state[3] = state[3].wrapping_add(d);
        state[4] = state[4].wrapping_add(e);
    }
    let mut digest = [0u8; 20];
    for (index, word) in state.into_iter().enumerate() {
        digest[index * 4..index * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    digest
}

fn constant_time_equal(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&a, &b) in left.iter().zip(right.iter()) {
        diff |= a ^ b;
    }
    diff == 0
}

fn percent_encode(text: &str) -> String {
    let mut encoded = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            encoded.push(char::from(byte));
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}
