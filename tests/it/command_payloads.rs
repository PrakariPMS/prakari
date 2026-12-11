use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use prakari::payloads::CoreCommandPayload;
use prakari::permissions::{AUTHENTICATION_OPERATIONS, PERMISSION_MAP, SYSTEM_OPERATIONS};
use serde_json::{Value, json};

fn target() -> Value {
    json!({
        "numbering_system": null,
        "tooth": "14",
        "surfaces": null,
        "region_kind": null,
        "region": null,
    })
}

fn completed() -> Value {
    json!({
        "chart_id": "chart",
        "procedure_code_id": "code",
        "service_date": "2026-11-01",
        "provider_id": "provider",
        "office_id": "office",
        "target": target(),
        "plan_item_id": null,
        "material": null,
        "alloy": null,
    })
}

fn perio_entries() -> Value {
    json!([{
        "teeth": { "first": 3, "last": 3 },
        "sites": ["DB"],
        "depth_mm": 4,
        "bleeding": true,
    }])
}

fn perio_exam() -> Value {
    json!({ "chart_id": "chart", "exam_on": "2026-11-01", "entries": perio_entries() })
}

fn samples() -> Vec<Value> {
    vec![
        json!({ "command": "record_finding", "input": {
            "chart_id": "chart",
            "finding_type": "caries",
            "observed_on": "2026-11-01",
            "target": target(),
            "material": null,
            "alloy": null,
            "label": null,
            "missing_reason": null,
        } }),
        json!({ "command": "plan_items", "items": [{
            "procedure_code_id": "code",
            "phase": 1,
            "target": target(),
            "material": null,
            "alloy": null,
        }] }),
        json!({ "command": "record_completed_procedure", "input": completed() }),
        json!({ "command": "complete_procedure", "input": completed() }),
        json!({ "command": "record_perio_exam", "input": perio_exam() }),
        json!({ "command": "record_perio_readings", "input": perio_exam() }),
        json!({ "command": "add_perio_readings", "exam_id": "exam", "entries": perio_entries() }),
        json!({ "command": "revise_perio_exam", "exam_id": "exam", "entries": perio_entries(), "reason": "typo" }),
        json!({ "command": "stage_perio_exam", "exam_id": "exam", "stage": 2, "grade": "B" }),
        json!({ "command": "finish_perio_exam", "exam_id": "exam", "acknowledge_incomplete": false }),
        json!({ "command": "record_bone_loss", "exam_id": "exam", "bone_loss_pct": 10 }),
        json!({
            "command": "revise_missing_reason",
            "missing_reason": "extracted",
            "reason": "chart review",
        }),
        json!({ "command": "carry_forward_perio_exam", "input": {
            "chart_id": "chart",
            "exam_on": "2026-11-01",
            "from_exam_id": "exam",
        } }),
        json!({ "command": "undo", "undone_command_id": "command", "reason": "mistake" }),
        json!({ "command": "enter_in_error", "stream": { "procedure": "procedure" }, "reason": "mistake" }),
        json!({
            "command": "revise_procedure",
            "procedure_id": "procedure",
            "target": target(),
            "reason": "wrong tooth",
        }),
        json!({ "command": "set_show_primary_teeth", "show": true }),
        json!({ "command": "undo_show_primary_teeth", "undone_command_id": "command" }),
        json!({ "command": "add_note_revision", "body": "note" }),
        json!({ "command": "sign_note", "note_id": "note", "revision_hash": "hash" }),
        json!({ "command": "record_history", "kind": "allergy", "name": "Latex", "detail": null }),
        json!({
            "command": "revise_history",
            "kind": "allergy",
            "id": "entry",
            "name": "Latex",
            "detail": null,
            "reason": "typo",
        }),
        json!({ "command": "history_entered_in_error", "kind": "allergy", "id": "entry", "reason": "mistake" }),
        json!({ "command": "history_inactivated", "kind": "allergy", "id": "entry", "reason": "resolved" }),
        json!({ "command": "premed_taken" }),
        json!({ "command": "no_known_allergies" }),
        json!({ "command": "review_history", "lists": ["allergy"], "patient_confirmed": false }),
        json!({
            "command": "acknowledge_history",
            "signer_name": "Marisol Vega",
            "signer_person_id": "person",
            "signed_on": "2026-11-10",
            "appointment_id": "visit",
            "note": "Signed at check-in",
        }),
        json!({ "command": "accept_plan_item", "plan_item_id": "item" }),
        json!({ "command": "decline_plan_item", "plan_item_id": "item" }),
        json!({ "command": "set_plan_item_referred", "plan_item_id": "item", "referred": true }),
        json!({ "command": "set_plan_phase_target", "phase": 2, "target_on": "2027-01-15" }),
        json!({ "command": "link_plan_alternatives", "item_ids": ["a", "b"], "longevity_notes": ["15 years", null] }),
        json!({
            "command": "send_lab_case",
            "plan_item_ids": ["item"],
            "lab_id": "lab",
            "provider_id": "provider",
            "material": "Zirconia",
            "shade": "A2",
            "impression_on": "2026-11-10",
            "impression_method": "scan",
            "due_on": "2026-11-20",
            "appointment_id": "visit",
        }),
        json!({ "command": "advance_lab_case", "lab_case_id": "case", "stage": "shipped" }),
        json!({ "command": "receive_lab_case", "lab_case_id": "case" }),
        json!({ "command": "record_lab_invoice", "lab_case_id": "case", "amount_cents": 78000, "invoice_number": "DA-5531" }),
        json!({ "command": "link_lab_case_visit", "lab_case_id": "case", "appointment_id": "visit" }),
        json!({ "command": "register_document", "relative_path": "a/b.jpg", "kind": "photo", "teeth": [] }),
    ]
}

fn command_names() -> BTreeSet<String> {
    let error =
        serde_json::from_value::<CoreCommandPayload>(json!({ "command": "no_such_command" }))
            .unwrap_err()
            .to_string();
    let listed = error.split("expected one of ").nth(1).unwrap();
    listed
        .split(", ")
        .map(|name| name.trim_matches('`').to_string())
        .collect()
}

fn sample_names() -> BTreeSet<String> {
    samples()
        .iter()
        .map(|sample| sample["command"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn every_command_has_a_sample_so_a_new_command_fails_here_until_it_is_covered() {
    assert_eq!(sample_names(), command_names());
    assert_eq!(samples().len(), command_names().len());
}

#[test]
fn every_command_sample_round_trips_to_the_same_wire_body() {
    for sample in samples() {
        let command: CoreCommandPayload = serde_json::from_value(sample.clone()).unwrap();
        assert_eq!(serde_json::to_value(&command).unwrap(), sample);
    }
}

const STRAY: &str = "stray_field";

fn object_paths(value: &Value, path: &mut Vec<String>, found: &mut Vec<Vec<String>>) {
    match value {
        Value::Object(fields) => {
            found.push(path.clone());
            for (name, field) in fields {
                path.push(name.clone());
                object_paths(field, path, found);
                path.pop();
            }
        }
        Value::Array(items) => {
            for (index, item) in items.iter().enumerate() {
                path.push(index.to_string());
                object_paths(item, path, found);
                path.pop();
            }
        }
        _ => {}
    }
}

fn paths_of(sample: &Value) -> Vec<Vec<String>> {
    let mut found = Vec::new();
    object_paths(sample, &mut Vec::new(), &mut found);
    found
}

fn label(path: &[String]) -> String {
    path.iter()
        .map(|step| {
            if step.chars().all(|c| c.is_ascii_digit()) {
                "[]".to_string()
            } else {
                step.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(".")
        .replace(".[]", "[]")
}

fn with_stray_at(sample: &Value, path: &[String]) -> Value {
    let mut stray = sample.clone();
    let mut here = &mut stray;
    for step in path {
        here = match here {
            Value::Array(items) => &mut items[step.parse::<usize>().unwrap()],
            other => &mut other[step.as_str()],
        };
    }
    here[STRAY] = json!(1);
    stray
}

#[test]
fn every_command_refuses_a_stray_field_in_every_object_at_every_depth() {
    for sample in samples() {
        for path in paths_of(&sample) {
            let stray = with_stray_at(&sample, &path);
            let failure = serde_json::from_value::<CoreCommandPayload>(stray)
                .expect_err(&format!("{} at {:?}", sample["command"], path))
                .to_string();
            assert!(
                failure.contains(&format!("unknown field `{STRAY}`"))
                    || failure.contains("expected map with a single key"),
                "{} at {:?}: {failure}",
                sample["command"],
                path
            );
        }
    }
}

#[test]
fn the_samples_carry_every_nested_object_the_commands_take() {
    let expected: BTreeMap<&str, Vec<&str>> = BTreeMap::from([
        ("record_finding", vec!["", "input", "input.target"]),
        ("plan_items", vec!["", "items[]", "items[].target"]),
        (
            "record_completed_procedure",
            vec!["", "input", "input.target"],
        ),
        ("complete_procedure", vec!["", "input", "input.target"]),
        (
            "record_perio_exam",
            vec!["", "input", "input.entries[]", "input.entries[].teeth"],
        ),
        (
            "record_perio_readings",
            vec!["", "input", "input.entries[]", "input.entries[].teeth"],
        ),
        (
            "add_perio_readings",
            vec!["", "entries[]", "entries[].teeth"],
        ),
        (
            "revise_perio_exam",
            vec!["", "entries[]", "entries[].teeth"],
        ),
        ("carry_forward_perio_exam", vec!["", "input"]),
        ("enter_in_error", vec!["", "stream"]),
        ("revise_procedure", vec!["", "target"]),
    ]);
    for sample in samples() {
        let name = sample["command"].as_str().unwrap();
        let found: Vec<String> = paths_of(&sample).iter().map(|path| label(path)).collect();
        let wanted = expected.get(name).cloned().unwrap_or_else(|| vec![""]);
        assert_eq!(found, wanted, "{name}");
    }
}

fn registered_command_operations() -> BTreeSet<&'static str> {
    PERMISSION_MAP
        .iter()
        .map(|(operation, _)| *operation)
        .chain(SYSTEM_OPERATIONS.iter().copied())
        .chain(AUTHENTICATION_OPERATIONS.iter().copied())
        .collect()
}

fn rust_sources(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            rust_sources(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            out.push(path);
        }
    }
}

fn is_ident_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

fn skip_line_comment(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len() && bytes[i] != b'\n' {
        i += 1;
    }
    i
}

fn skip_block_comment(bytes: &[u8], mut i: usize, line: &mut usize) -> usize {
    let mut depth = 1usize;
    while i < bytes.len() && depth > 0 {
        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'*' {
            depth += 1;
            i += 2;
        } else if i + 1 < bytes.len() && bytes[i] == b'*' && bytes[i + 1] == b'/' {
            depth -= 1;
            i += 2;
        } else {
            if bytes[i] == b'\n' {
                *line += 1;
            }
            i += 1;
        }
    }
    i
}

fn try_raw_string(source: &str, i: usize, line: &mut usize) -> Option<(usize, usize, String)> {
    let bytes = source.as_bytes();
    if i > 0 && is_ident_byte(bytes[i - 1]) {
        return None;
    }
    let mut j = match bytes[i] {
        b'r' => i + 1,
        b'b' if bytes.get(i + 1) == Some(&b'r') => i + 2,
        _ => return None,
    };
    let mut hashes = 0usize;
    while bytes.get(j) == Some(&b'#') {
        hashes += 1;
        j += 1;
    }
    if bytes.get(j) != Some(&b'"') {
        return None;
    }
    let start_line = *line;
    j += 1;
    let content_start = j;
    while j < bytes.len() {
        let closing = bytes[j] == b'"'
            && j + hashes < bytes.len()
            && bytes[j + 1..=j + hashes].iter().all(|&b| b == b'#');
        if closing {
            return Some((
                j + 1 + hashes,
                start_line,
                source[content_start..j].to_string(),
            ));
        }
        if bytes[j] == b'\n' {
            *line += 1;
        }
        j += 1;
    }
    Some((bytes.len(), start_line, source[content_start..].to_string()))
}

fn skip_char_or_lifetime(bytes: &[u8], i: usize) -> usize {
    if bytes.get(i + 1) == Some(&b'\\') {
        let limit = (i + 12).min(bytes.len());
        if let Some(rel) = bytes[i + 3..limit]
            .iter()
            .position(|&b| b == b'\'' || b == b'\n')
            && bytes[i + 3 + rel] == b'\''
        {
            return i + 4 + rel;
        }
    } else if bytes.get(i + 2) == Some(&b'\'') && bytes.get(i + 1) != Some(&b'\n') {
        return i + 3;
    }
    i + 1
}

fn take_normal_string(source: &str, mut i: usize, line: &mut usize) -> (usize, usize, String) {
    let bytes = source.as_bytes();
    let start_line = *line;
    i += 1;
    let mut content = String::new();
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\\' && i + 1 < bytes.len() {
            i = consume_string_escape(bytes, i, line, &mut content);
            continue;
        }
        if b == b'"' {
            return (i + 1, start_line, content);
        }
        if b == b'\n' {
            *line += 1;
        }
        let ch = source[i..].chars().next().unwrap();
        content.push(ch);
        i += ch.len_utf8();
    }
    (i, start_line, content)
}

fn consume_string_escape(bytes: &[u8], i: usize, line: &mut usize, content: &mut String) -> usize {
    let next = bytes[i + 1];
    let is_line_cont = next == b'\n' || (next == b'\r' && bytes.get(i + 2) == Some(&b'\n'));
    if is_line_cont {
        let mut j = i + if next == b'\r' { 3 } else { 2 };
        *line += 1;
        while matches!(bytes.get(j), Some(b' ' | b'\t')) {
            j += 1;
        }
        return j;
    }
    let decoded = match next {
        b'n' | b'r' | b't' => ' ',
        b'"' => '"',
        b'\'' => '\'',
        b'\\' => '\\',
        other => other as char,
    };
    content.push(decoded);
    i + 2
}

fn extract_rust_string_literals(source: &str) -> Vec<(usize, String)> {
    let bytes = source.as_bytes();
    let mut i = 0;
    let mut line = 1usize;
    let mut literals = Vec::new();

    while i < bytes.len() {
        if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'/') {
            i = skip_line_comment(bytes, i + 2);
        } else if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'*') {
            i = skip_block_comment(bytes, i + 2, &mut line);
        } else if let Some((next_i, start_line, content)) = try_raw_string(source, i, &mut line) {
            literals.push((start_line, content));
            i = next_i;
        } else if bytes[i] == b'\'' {
            i = skip_char_or_lifetime(bytes, i);
        } else if bytes[i] == b'"' {
            let (next_i, start_line, content) = take_normal_string(source, i, &mut line);
            literals.push((start_line, content));
            i = next_i;
        } else {
            if bytes[i] == b'\n' {
                line += 1;
            }
            i += 1;
        }
    }

    literals
}

#[derive(Debug, PartialEq, Eq)]
enum SqlToken {
    Word(String),
    SingleQuoted(String),
    Op(&'static str),
    LParen,
    RParen,
    Dot,
    Other,
}

fn take_sql_quoted(sql: &str, mut i: usize) -> (usize, String) {
    let bytes = sql.as_bytes();
    i += 1;
    let mut text = String::new();
    while i < bytes.len() {
        if bytes[i] == b'\'' {
            if bytes.get(i + 1) == Some(&b'\'') {
                text.push('\'');
                i += 2;
                continue;
            }
            return (i + 1, text);
        }
        let ch = sql[i..].chars().next().unwrap();
        text.push(ch);
        i += ch.len_utf8();
    }
    (i, text)
}

fn tokenize_sql(sql: &str) -> Vec<SqlToken> {
    let bytes = sql.as_bytes();
    let mut i = 0;
    let mut tokens = Vec::new();

    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
        } else if b == b'\'' {
            let (next_i, text) = take_sql_quoted(sql, i);
            tokens.push(SqlToken::SingleQuoted(text));
            i = next_i;
        } else if b.is_ascii_alphabetic() || b == b'_' {
            let start = i;
            while i < bytes.len() && is_ident_byte(bytes[i]) {
                i += 1;
            }
            tokens.push(SqlToken::Word(sql[start..i].to_string()));
        } else if b == b'!' && bytes.get(i + 1) == Some(&b'=') {
            tokens.push(SqlToken::Op("!="));
            i += 2;
        } else if b == b'<' && bytes.get(i + 1) == Some(&b'>') {
            tokens.push(SqlToken::Op("<>"));
            i += 2;
        } else {
            let token = match b {
                b'=' => SqlToken::Op("="),
                b'(' => SqlToken::LParen,
                b')' => SqlToken::RParen,
                b'.' => SqlToken::Dot,
                _ => SqlToken::Other,
            };
            tokens.push(token);
            i += 1;
        }
    }

    tokens
}

fn is_word(token: Option<&SqlToken>, wanted: &str) -> bool {
    matches!(token, Some(SqlToken::Word(word)) if word.eq_ignore_ascii_case(wanted))
}

fn collect_in_list_literals(tokens: &[SqlToken], lparen_idx: usize, found: &mut Vec<String>) {
    if !matches!(tokens.get(lparen_idx), Some(SqlToken::LParen)) {
        return;
    }
    let first_inside = lparen_idx + 1;
    if is_word(tokens.get(first_inside), "select") {
        return;
    }
    let mut depth = 1usize;
    for token in &tokens[first_inside..] {
        match token {
            SqlToken::LParen => depth += 1,
            SqlToken::RParen => {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            SqlToken::SingleQuoted(op) if depth == 1 => found.push(op.clone()),
            _ => {}
        }
    }
}

fn collect_forward_operation_literals(tokens: &[SqlToken], i: usize, found: &mut Vec<String>) {
    let next = i + 1;
    if matches!(tokens.get(next), Some(SqlToken::Op(_))) {
        if let Some(SqlToken::SingleQuoted(op)) = tokens.get(next + 1) {
            found.push(op.clone());
        }
    } else if is_word(tokens.get(next), "is") {
        let after_is = next
            + if is_word(tokens.get(next + 1), "not") {
                2
            } else {
                1
            };
        if let Some(SqlToken::SingleQuoted(op)) = tokens.get(after_is) {
            found.push(op.clone());
        }
    } else if is_word(tokens.get(next), "in") {
        collect_in_list_literals(tokens, next + 1, found);
    } else if is_word(tokens.get(next), "not") && is_word(tokens.get(next + 1), "in") {
        collect_in_list_literals(tokens, next + 2, found);
    }
}

fn is_reversed_operation_comparison(tokens: &[SqlToken], i: usize) -> bool {
    if !matches!(tokens.get(i + 1), Some(SqlToken::Op(_))) {
        return false;
    }
    is_word(tokens.get(i + 2), "operation")
        || (matches!(tokens.get(i + 2), Some(SqlToken::Word(_)))
            && matches!(tokens.get(i + 3), Some(SqlToken::Dot))
            && is_word(tokens.get(i + 4), "operation"))
}

fn sql_operation_literals(sql: &str) -> Vec<String> {
    let tokens = tokenize_sql(sql);
    let mut found = Vec::new();
    for (i, token) in tokens.iter().enumerate() {
        if is_word(Some(token), "operation") {
            collect_forward_operation_literals(&tokens, i, &mut found);
        } else if let SqlToken::SingleQuoted(op) = token
            && is_reversed_operation_comparison(&tokens, i)
        {
            found.push(op.clone());
        }
    }
    found
}

fn find_unregistered_sql_operations(
    relative_path: &str,
    source: &str,
    registered: &BTreeSet<&str>,
) -> (Vec<String>, Vec<String>) {
    let mut checked = Vec::new();
    let mut invalid = Vec::new();
    for (line, literal) in extract_rust_string_literals(source) {
        for op in sql_operation_literals(&literal) {
            checked.push(format!("{relative_path}:{line}: '{op}'"));
            if !registered.contains(op.as_str()) {
                invalid.push(format!(
                    "{relative_path}:{line}: unknown SQL command.operation '{op}'"
                ));
            }
        }
    }
    (checked, invalid)
}

#[test]
fn every_sql_command_operation_literal_in_src_is_a_registered_operation() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let registered = registered_command_operations();
    let mut files = Vec::new();
    rust_sources(&root.join("src"), &mut files);
    files.sort();

    let mut checked = Vec::new();
    let mut invalid = Vec::new();
    for path in files {
        let relative = path
            .strip_prefix(root)
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let source = fs::read_to_string(&path).unwrap();
        let (file_checked, file_invalid) =
            find_unregistered_sql_operations(&relative, &source, &registered);
        checked.extend(file_checked);
        invalid.extend(file_invalid);
    }

    assert!(
        checked
            .iter()
            .any(|hit| hit.starts_with("src/reports/provider_collections.rs:")),
        "gate failed to scan provider_collections.rs SQL operation literals: {checked:#?}"
    );
    assert!(
        checked
            .iter()
            .any(|hit| hit.starts_with("src/reports/production_collections.rs:")),
        "gate failed to scan production_collections.rs SQL operation literals: {checked:#?}"
    );
    assert!(
        invalid.is_empty(),
        "SQL queries reference unregistered command.operation literals:\n{}",
        invalid.join("\n")
    );
}

#[test]
fn sql_command_operation_gate_catches_typos_and_ignores_params_and_subqueries() {
    let registered = registered_command_operations();
    let fixture = r###"
        // comment: WHERE command.operation = 'ignored_in_comment'
        const VALID: &str = "SELECT 1 FROM command \
            WHERE command.operation IN ('post_receipt', 'unapply_allocation') \
              AND command.operation IN (SELECT value FROM json_each(?6)) \
              AND command.operation = ?2";
        const BAD_IN: &str = "SELECT 1 FROM command cmd \
            WHERE cmd.operation IN ( \
              'post_receipt', 'reverse_receipt', 'unapply_receipt_allocation' \
            )";
        const BAD_EQ: &str = r#"WHERE orig_cmd.operation = 'typo_eq' AND cmd.operation != 'typo_ne' AND cmd.operation <> 'typo_ne2' AND cmd.operation NOT IN ('typo_notin') AND 'typo_rev' = cmd.operation"#;
    "###;

    let (_, invalid) = find_unregistered_sql_operations("fixture.rs", fixture, &registered);
    assert_eq!(
        invalid,
        vec![
            "fixture.rs:7: unknown SQL command.operation 'reverse_receipt'",
            "fixture.rs:7: unknown SQL command.operation 'unapply_receipt_allocation'",
            "fixture.rs:11: unknown SQL command.operation 'typo_eq'",
            "fixture.rs:11: unknown SQL command.operation 'typo_ne'",
            "fixture.rs:11: unknown SQL command.operation 'typo_ne2'",
            "fixture.rs:11: unknown SQL command.operation 'typo_notin'",
            "fixture.rs:11: unknown SQL command.operation 'typo_rev'",
        ]
    );
}
