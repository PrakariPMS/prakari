use std::cell::Cell;

use crate::db::{Db, IdSource};

const CROCKFORD_ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
const ULID_LENGTH: usize = 26;
const BITS_PER_CHARACTER: usize = 5;
const CHARACTER_MASK: u128 = 0b1_1111;
const TIMESTAMP_BITS: u32 = 48;
const RANDOM_BITS: u32 = 80;
const RANDOM_BYTES: usize = 10;
const MAX_RANDOMNESS: u128 = (1 << RANDOM_BITS) - 1;

pub fn new_ulid(db: &Db) -> rusqlite::Result<String> {
    let millis = db.now_utc().and_utc().timestamp_millis();
    let timestamp = u128::try_from(millis)
        .ok()
        .filter(|value| *value < 1 << TIMESTAMP_BITS)
        .ok_or(rusqlite::Error::IntegralValueOutOfRange(0, millis))?;
    let randomness = match db.id_source() {
        IdSource::Random => random_bits()?,
        IdSource::Descending { issued } => descending_bits(issued)?,
    };
    Ok(crockford((timestamp << RANDOM_BITS) | randomness))
}

pub fn fill_random_bytes(bytes: &mut [u8]) -> Result<(), getrandom::Error> {
    getrandom::fill(bytes)
}

fn random_bits() -> rusqlite::Result<u128> {
    let mut random_bytes = [0; RANDOM_BYTES];
    fill_random_bytes(&mut random_bytes)
        .map_err(|failure| rusqlite::Error::ToSqlConversionFailure(Box::new(failure)))?;
    Ok(random_bytes
        .iter()
        .fold(0_u128, |bits, byte| (bits << 8) | u128::from(*byte)))
}

fn descending_bits(issued: &Cell<u128>) -> rusqlite::Result<u128> {
    let count = issued.get();
    issued.set(count + 1);
    MAX_RANDOMNESS
        .checked_sub(count)
        .ok_or(rusqlite::Error::IntegralValueOutOfRange(0, i64::MAX))
}

fn crockford(value: u128) -> String {
    (0..ULID_LENGTH)
        .rev()
        .map(|position| {
            let index = (value >> (position * BITS_PER_CHARACTER)) & CHARACTER_MASK;
            char::from(CROCKFORD_ALPHABET[index as usize])
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::Clock;

    fn fixed_clock(millis: i64) -> Clock {
        Clock::Fixed(
            chrono::DateTime::from_timestamp_millis(millis)
                .unwrap()
                .fixed_offset(),
        )
    }

    #[test]
    fn ulids_in_same_millisecond_are_distinct_crockford_tokens() {
        let db = Db::create_prakari_in_memory(fixed_clock(0)).unwrap();
        let first = new_ulid(&db).unwrap();
        let second = new_ulid(&db).unwrap();
        assert_ne!(first, second);
        for token in [first, second] {
            assert_eq!(token.len(), 26);
            assert_eq!(&token[..10], "0000000000");
            assert!(token.bytes().all(|byte| CROCKFORD_ALPHABET.contains(&byte)));
        }
    }

    #[test]
    fn ulids_sort_by_their_time_prefix() {
        let mut db = Db::create_prakari_in_memory(fixed_clock(0)).unwrap();
        let first = new_ulid(&db).unwrap();
        db.set_clock(fixed_clock(1));
        let second = new_ulid(&db).unwrap();
        assert_eq!(&first[..10], "0000000000");
        assert_eq!(&second[..10], "0000000001");
        assert!(first < second);
    }

    #[test]
    fn os_random_bytes_differ_between_calls() {
        let mut first = [0; 32];
        let mut second = [0; 32];
        fill_random_bytes(&mut first).unwrap();
        fill_random_bytes(&mut second).unwrap();
        assert_ne!(first, second);
    }
}
