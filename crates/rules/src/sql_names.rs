use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

pub fn sql_names<S: Copy>(all: &[S], keep: fn(S) -> bool, name: fn(S) -> &'static str) -> String {
    let quoted: Vec<String> = all
        .iter()
        .copied()
        .filter(|state| keep(*state))
        .map(|state| format!("'{}'", name(state).replace('\'', "''")))
        .collect();
    if quoted.is_empty() {
        return "''".to_string();
    }
    quoted.join(", ")
}
