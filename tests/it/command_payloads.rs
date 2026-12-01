use std::collections::{BTreeMap, BTreeSet};

use prakari::payloads::CoreCommandPayload;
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
