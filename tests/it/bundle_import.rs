use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use chrono::{DateTime, FixedOffset, TimeZone};
use prakari::bundle_import::types::*;
use prakari::bundle_import::{self, BundleError, import_bundle};
use prakari::commands::Reader;
use prakari::db::{Clock, Db};
use prakari::permissions::Permission;
use prakari::reports::catalog;
use prakari::reports::model::ReportRequest;
use prakari::sha256::sha256_hex;
use serde::Serialize;
use serde_json::{Map, Value};

use crate::common::TempDir;

const CLOCK_ISO: &str = "2026-11-03T10:00:00-07:00";

fn test_clock() -> Clock {
    let dt: DateTime<FixedOffset> = DateTime::parse_from_rfc3339(CLOCK_ISO).unwrap();
    Clock::Fixed(dt)
}

fn dir(name: &str) -> TempDir {
    crate::common::unique_temp_dir(&format!("bundle_import_{name}"))
}

fn schema_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/interchange/v1")
}

fn schema_dir_v2() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/interchange/v2")
}

struct BundleBuilder {
    format_version: u32,
    source_system: String,
    source_version: String,
    exported_at: String,
    cutoff_on: Option<String>,
    practice: PracticeFile,
    streams: BTreeMap<String, Vec<String>>,
}

impl BundleBuilder {
    fn minimal() -> Self {
        Self {
            format_version: FORMAT_VERSION,
            source_system: "legacy_demo".to_string(),
            source_version: "2026.4".to_string(),
            exported_at: "2026-11-01T00:00:00Z".to_string(),
            cutoff_on: Some("2026-10-31".to_string()),
            practice: PracticeFile {
                name: "Front Range Dental".to_string(),
                timezone: "America/Denver".to_string(),
                buildings: vec![BuildingRow {
                    source_id: "b1".to_string(),
                    street: "100 Main St".to_string(),
                    city: "Denver".to_string(),
                    region: "CO".to_string(),
                    postal_code: "80202".to_string(),
                    timezone: "America/Denver".to_string(),
                }],
                offices: vec![OfficeRow {
                    source_id: "o1".to_string(),
                    building_source_id: "b1".to_string(),
                    name: "Downtown".to_string(),
                    default_fee_schedule_source_id: None,
                }],
                default_fee_schedule_source_id: None,
            },
            streams: BTreeMap::new(),
        }
    }

    fn minimal_v2() -> Self {
        let mut builder = Self::minimal();
        builder.format_version = FORMAT_VERSION_V2;
        builder
    }

    fn push_rows<T: Serialize>(&mut self, file: &str, rows: &[T]) {
        let entry = self.streams.entry(file.to_string()).or_default();
        for row in rows {
            entry.push(serde_json::to_string(row).unwrap());
        }
    }

    fn push_raw_line(&mut self, file: &str, line: &str) {
        self.streams
            .entry(file.to_string())
            .or_default()
            .push(line.to_string());
    }

    fn write_to(&self, root: &Path) {
        fs::create_dir_all(root).unwrap();
        let mut manifest_files = BTreeMap::new();

        let practice_bytes = serde_json::to_vec_pretty(&self.practice).unwrap();
        fs::write(root.join(PRACTICE_FILE), &practice_bytes).unwrap();
        manifest_files.insert(
            PRACTICE_FILE.to_string(),
            ManifestFileEntry {
                sha256: sha256_hex(&practice_bytes),
                rows: 1,
            },
        );

        for (file, lines) in &self.streams {
            let mut body = String::new();
            for line in lines {
                body.push_str(line);
                body.push('\n');
            }
            let bytes = body.as_bytes();
            fs::write(root.join(file), bytes).unwrap();
            manifest_files.insert(
                file.clone(),
                ManifestFileEntry {
                    sha256: sha256_hex(bytes),
                    rows: lines.len() as u64,
                },
            );
        }

        let manifest = BundleManifest {
            format_version: self.format_version,
            source_system: self.source_system.clone(),
            source_version: self.source_version.clone(),
            exported_at: self.exported_at.clone(),
            cutoff_on: self.cutoff_on.clone(),
            files: manifest_files,
        };
        let manifest_bytes = serde_json::to_vec_pretty(&manifest).unwrap();
        fs::write(root.join(MANIFEST_FILE), &manifest_bytes).unwrap();
    }
}

fn load_schema(filename: &str) -> Value {
    let path = schema_dir().join(filename);
    let raw = fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()));
    serde_json::from_str(&raw).unwrap_or_else(|e| panic!("invalid JSON in {}: {e}", path.display()))
}

fn assert_object_schema_matches_value(schema: &Value, golden: &Value, label: &str) {
    assert_eq!(
        schema.get("type").and_then(Value::as_str),
        Some("object"),
        "{label}: expected type=object"
    );
    assert_eq!(
        schema.get("additionalProperties").and_then(Value::as_bool),
        Some(false),
        "{label}: must set additionalProperties=false"
    );

    let schema_props: BTreeSet<String> = schema
        .get("properties")
        .and_then(Value::as_object)
        .unwrap_or_else(|| panic!("{label}: missing properties"))
        .keys()
        .cloned()
        .collect();
    let golden_obj: &Map<String, Value> = golden
        .as_object()
        .unwrap_or_else(|| panic!("{label}: golden must be JSON object"));
    let golden_keys: BTreeSet<String> = golden_obj.keys().cloned().collect();

    assert_eq!(
        schema_props, golden_keys,
        "{label}: schema properties must exactly match Rust struct fields"
    );

    let required: BTreeSet<String> = schema
        .get("required")
        .and_then(Value::as_array)
        .unwrap_or_else(|| panic!("{label}: missing required array"))
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect();
    assert!(
        required.is_subset(&schema_props),
        "{label}: required fields must be a subset of properties"
    );
    for req in &required {
        assert!(
            golden_obj.contains_key(req),
            "{label}: golden object missing required field {req}"
        );
    }
}

fn assert_rejects_unknown_field<T: serde::de::DeserializeOwned + std::fmt::Debug>(
    mut value: Value,
    label: &str,
) {
    value
        .as_object_mut()
        .unwrap()
        .insert("__unknown_extra__".to_string(), Value::from(1));
    let json = serde_json::to_string(&value).unwrap();
    let result = serde_json::from_str::<T>(&json);
    assert!(
        result.is_err(),
        "{label}: expected serde(deny_unknown_fields) to reject unknown field"
    );
}

#[test]
fn schema_files_match_rust_types_and_reject_unknown_fields() {
    let expected_schema_files = [
        "manifest.schema.json",
        "practice.schema.json",
        "procedure_codes.schema.json",
        "providers.schema.json",
        "operatories.schema.json",
        "patients.schema.json",
        "responsible_parties.schema.json",
        "appointment_types.schema.json",
        "availability_rules.schema.json",
        "appointments.schema.json",
        "completed_procedures.schema.json",
        "opening_balances.schema.json",
        "historical_claims.schema.json",
        "recall_types.schema.json",
        "patient_recalls.schema.json",
        "exceptions.schema.json",
    ];
    let mut actual_schema_files = BTreeSet::new();
    for entry in fs::read_dir(schema_dir()).unwrap() {
        let name = entry.unwrap().file_name().to_string_lossy().into_owned();
        if name.ends_with(".schema.json") {
            actual_schema_files.insert(name);
        }
    }
    let expected_set: BTreeSet<String> = expected_schema_files
        .iter()
        .map(|s| (*s).to_string())
        .collect();
    assert_eq!(actual_schema_files, expected_set);

    // 1. manifest
    let manifest_schema = load_schema("manifest.schema.json");
    let manifest = BundleManifest {
        format_version: 1,
        source_system: "legacy_demo".into(),
        source_version: "1.0".into(),
        exported_at: "2026-11-01T00:00:00Z".into(),
        cutoff_on: Some("2026-10-31".into()),
        files: BTreeMap::from([(
            PRACTICE_FILE.into(),
            ManifestFileEntry {
                sha256: "0".repeat(64),
                rows: 1,
            },
        )]),
    };
    let manifest_val = serde_json::to_value(&manifest).unwrap();
    assert_object_schema_matches_value(&manifest_schema, &manifest_val, "manifest");
    assert_rejects_unknown_field::<BundleManifest>(manifest_val, "manifest");
    let file_entry_schema = &manifest_schema["properties"]["files"]["additionalProperties"];
    let file_entry_val = serde_json::to_value(&manifest.files[PRACTICE_FILE]).unwrap();
    assert_object_schema_matches_value(file_entry_schema, &file_entry_val, "manifest.files[*]");
    assert_rejects_unknown_field::<ManifestFileEntry>(file_entry_val, "manifest.files[*]");

    // 2. practice (+ building, office)
    let practice_schema = load_schema("practice.schema.json");
    let practice = BundleBuilder::minimal().practice;
    let practice_val = serde_json::to_value(&practice).unwrap();
    assert_object_schema_matches_value(&practice_schema, &practice_val, "practice");
    assert_rejects_unknown_field::<PracticeFile>(practice_val, "practice");
    let building_val = serde_json::to_value(&practice.buildings[0]).unwrap();
    assert_object_schema_matches_value(
        &practice_schema["properties"]["buildings"]["items"],
        &building_val,
        "practice.buildings[]",
    );
    assert_rejects_unknown_field::<BuildingRow>(building_val, "practice.buildings[]");
    let office_val = serde_json::to_value(&practice.offices[0]).unwrap();
    assert_object_schema_matches_value(
        &practice_schema["properties"]["offices"]["items"],
        &office_val,
        "practice.offices[]",
    );
    assert_rejects_unknown_field::<OfficeRow>(office_val, "practice.offices[]");

    // 3. procedure_codes
    let pc_schema = load_schema("procedure_codes.schema.json");
    let pc = ProcedureCodeRow {
        code: "D1110".into(),
        chart_effect: Some("restoration".into()),
        description: "Prophylaxis - adult".into(),
        coverage_category: None,
    };
    let pc_val = serde_json::to_value(&pc).unwrap();
    assert_object_schema_matches_value(&pc_schema, &pc_val, "procedure_codes");
    assert_rejects_unknown_field::<ProcedureCodeRow>(pc_val, "procedure_codes");

    // 4. providers (+ membership)
    let prov_schema = load_schema("providers.schema.json");
    let prov = ProviderRow {
        source_id: "p1".into(),
        name: "Dr. Jane".into(),
        role: Some("dentist".into()),
        offices: vec![ProviderOfficeMembership {
            office_source_id: "o1".into(),
            effective_from: "2020-01-01".into(),
            effective_to: None,
        }],
        terminated_on: None,
        hidden: false,
        fee_schedule_source_id: None,
    };
    let prov_val = serde_json::to_value(&prov).unwrap();
    assert_object_schema_matches_value(&prov_schema, &prov_val, "providers");
    assert_rejects_unknown_field::<ProviderRow>(prov_val, "providers");
    let mem_val = serde_json::to_value(&prov.offices[0]).unwrap();
    assert_object_schema_matches_value(
        &prov_schema["properties"]["offices"]["items"],
        &mem_val,
        "providers.offices[]",
    );
    assert_rejects_unknown_field::<ProviderOfficeMembership>(mem_val, "providers.offices[]");

    // 5. operatories
    let op_schema = load_schema("operatories.schema.json");
    let op = OperatoryRow {
        source_id: "op1".into(),
        office_source_id: "o1".into(),
        name: "Op 1".into(),
        kind: "chair".into(),
        terminated_on: None,
        hidden: false,
    };
    let op_val = serde_json::to_value(&op).unwrap();
    assert_object_schema_matches_value(&op_schema, &op_val, "operatories");
    assert_rejects_unknown_field::<OperatoryRow>(op_val, "operatories");

    // 6. patients (+ additional_external_ids)
    let pat_schema = load_schema("patients.schema.json");
    let pat = PatientRow {
        source_id: "pat1".into(),
        first_name: "Ada".into(),
        last_name: "Lovelace".into(),
        preferred_name: Some("Ada".into()),
        birth_date: Some("1985-12-10".into()),
        sex: Some("female".into()),
        language: Some("en".into()),
        home_office_source_id: "o1".into(),
        provider_of_record_source_id: Some("p1".into()),
        chart_number: Some("CH-100".into()),
        fee_schedule_override_source_id: None,
        additional_external_ids: vec![AdditionalExternalId {
            entity_type: "legacy_ssn_hash".into(),
            raw_value: "abc".into(),
        }],
    };
    let pat_val = serde_json::to_value(&pat).unwrap();
    assert_object_schema_matches_value(&pat_schema, &pat_val, "patients");
    assert_rejects_unknown_field::<PatientRow>(pat_val, "patients");
    let add_val = serde_json::to_value(&pat.additional_external_ids[0]).unwrap();
    assert_object_schema_matches_value(
        &pat_schema["properties"]["additional_external_ids"]["items"],
        &add_val,
        "patients.additional_external_ids[]",
    );
    assert_rejects_unknown_field::<AdditionalExternalId>(
        add_val,
        "patients.additional_external_ids[]",
    );

    // 7. responsible_parties
    let rp_schema = load_schema("responsible_parties.schema.json");
    let rp = ResponsiblePartyRow {
        patient_source_id: "pat2".into(),
        guarantor_patient_source_id: "pat1".into(),
        effective_from: Some("2020-01-01".into()),
    };
    let rp_val = serde_json::to_value(&rp).unwrap();
    assert_object_schema_matches_value(&rp_schema, &rp_val, "responsible_parties");
    assert_rejects_unknown_field::<ResponsiblePartyRow>(rp_val, "responsible_parties");

    // 8. appointment_types
    let at_schema = load_schema("appointment_types.schema.json");
    let at = AppointmentTypeRow {
        source_id: "at1".into(),
        name: "Hygiene".into(),
        color: "#4a90e2".into(),
        is_hidden: false,
        is_emergency: false,
        provider_role: Some("hygienist".into()),
        default_minutes: Some(60),
        exam_minutes: Some(10),
        procedure_code: Some("D1110".into()),
        operatory_source_ids: vec!["op1".into()],
    };
    let at_val = serde_json::to_value(&at).unwrap();
    assert_object_schema_matches_value(&at_schema, &at_val, "appointment_types");
    assert_rejects_unknown_field::<AppointmentTypeRow>(at_val, "appointment_types");

    // 9. availability_rules
    let av_schema = load_schema("availability_rules.schema.json");
    let av = AvailabilityRuleRow {
        kind: "working_hours".into(),
        office_source_id: "o1".into(),
        provider_source_id: None,
        operatory_source_id: None,
        weekday: Some(1),
        date: None,
        effective_from: Some("2026-01-01".into()),
        effective_to: None,
        repeat_weeks: Some(1),
        start_local: "08:00:00".into(),
        end_local: "17:00:00".into(),
    };
    let av_val = serde_json::to_value(&av).unwrap();
    assert_object_schema_matches_value(&av_schema, &av_val, "availability_rules");
    assert_rejects_unknown_field::<AvailabilityRuleRow>(av_val, "availability_rules");

    // 10. appointments (+ provider_segments, events)
    let appt_schema = load_schema("appointments.schema.json");
    let appt = AppointmentRow {
        source_id: "a1".into(),
        patient_source_id: "pat1".into(),
        office_source_id: "o1".into(),
        operatory_source_id: Some("op1".into()),
        appointment_type_source_id: Some("at1".into()),
        starts_local: "2026-10-15T09:00:00".into(),
        duration_minutes: 60,
        status: "completed".into(),
        confirmation: "confirmed".into(),
        flow: "checked out".into(),
        provider_segments: vec![ProviderSegmentRow {
            role: "hygienist".into(),
            provider_source_id: "p2".into(),
            offset_minutes: 0,
            duration_minutes: 50,
        }],
        events: vec![AppointmentEventRow {
            event_type: "booked".into(),
            occurred_at: "2026-10-01T12:00:00Z".into(),
        }],
    };
    let appt_val = serde_json::to_value(&appt).unwrap();
    assert_object_schema_matches_value(&appt_schema, &appt_val, "appointments");
    assert_rejects_unknown_field::<AppointmentRow>(appt_val, "appointments");
    let seg_val = serde_json::to_value(&appt.provider_segments[0]).unwrap();
    assert_object_schema_matches_value(
        &appt_schema["properties"]["provider_segments"]["items"],
        &seg_val,
        "appointments.provider_segments[]",
    );
    assert_rejects_unknown_field::<ProviderSegmentRow>(seg_val, "appointments.provider_segments[]");
    let ev_val = serde_json::to_value(&appt.events[0]).unwrap();
    assert_object_schema_matches_value(
        &appt_schema["properties"]["events"]["items"],
        &ev_val,
        "appointments.events[]",
    );
    assert_rejects_unknown_field::<AppointmentEventRow>(ev_val, "appointments.events[]");

    // 11. completed_procedures (W19-04: MUST NOT have fee_cents)
    let proc_schema = load_schema("completed_procedures.schema.json");
    assert!(
        proc_schema["properties"].get("fee_cents").is_none(),
        "W19-04: completed_procedures.schema.json must never carry fee_cents"
    );
    let proc_row = CompletedProcedureRow {
        source_id: "pr1".into(),
        patient_source_id: "pat1".into(),
        office_source_id: "o1".into(),
        provider_source_id: "p1".into(),
        code: "D2392".into(),
        service_date: "2014-05-12".into(),
        tooth: Some("14".into()),
        surfaces: Some("MO".into()),
        material: Some("composite".into()),
        alloy: None,
        appointment_source_id: None,
        fee_cents: None,
    };
    let proc_val = serde_json::to_value(&proc_row).unwrap();
    assert_object_schema_matches_value(&proc_schema, &proc_val, "completed_procedures");
    assert_rejects_unknown_field::<CompletedProcedureRow>(proc_val, "completed_procedures");

    // 12. opening_balances
    let ob_schema = load_schema("opening_balances.schema.json");
    let ob = OpeningBalanceRow {
        source_id: "ob1".into(),
        patient_source_id: "pat1".into(),
        balance_cents: 12500,
    };
    let ob_val = serde_json::to_value(&ob).unwrap();
    assert_object_schema_matches_value(&ob_schema, &ob_val, "opening_balances");
    assert_rejects_unknown_field::<OpeningBalanceRow>(ob_val, "opening_balances");

    // 13. historical_claims
    let hc_schema = load_schema("historical_claims.schema.json");
    let hc = HistoricalClaimRow {
        source_id: "hc1".into(),
        patient_source_id: "pat1".into(),
        carrier_name: "Delta Dental".into(),
        service_date: "2026-09-15".into(),
        submitted_on: Some("2026-09-16".into()),
        status: "paid".into(),
        billed_cents: 25000,
        paid_cents: 20000,
        patient_cents: 5000,
        note: Some("Settled".into()),
    };
    let hc_val = serde_json::to_value(&hc).unwrap();
    assert_object_schema_matches_value(&hc_schema, &hc_val, "historical_claims");
    assert_rejects_unknown_field::<HistoricalClaimRow>(hc_val, "historical_claims");

    // 14. recall_types
    let rt_schema = load_schema("recall_types.schema.json");
    let rt = RecallTypeRow {
        source_id: "rt1".into(),
        name: "Prophy".into(),
        interval_months: 6,
        trigger_codes: vec!["D1110".into()],
    };
    let rt_val = serde_json::to_value(&rt).unwrap();
    assert_object_schema_matches_value(&rt_schema, &rt_val, "recall_types");
    assert_rejects_unknown_field::<RecallTypeRow>(rt_val, "recall_types");

    // 15. patient_recalls
    let pr_schema = load_schema("patient_recalls.schema.json");
    let pr = PatientRecallRow {
        source_id: "rec1".into(),
        patient_source_id: "pat1".into(),
        recall_type_source_id: "rt1".into(),
        interval_months_override: Some(4),
        disabled: false,
        disabled_reason: None,
    };
    let pr_val = serde_json::to_value(&pr).unwrap();
    assert_object_schema_matches_value(&pr_schema, &pr_val, "patient_recalls");
    assert_rejects_unknown_field::<PatientRecallRow>(pr_val, "patient_recalls");

    // 16. exceptions
    let ex_schema = load_schema("exceptions.schema.json");
    let ex = ImportException {
        category: "converter".into(),
        source_table: "legacy_notes".into(),
        source_id: "42".into(),
        reason: "unsupported attachment type".into(),
    };
    let ex_val = serde_json::to_value(&ex).unwrap();
    assert_object_schema_matches_value(&ex_schema, &ex_val, "exceptions");
    assert_rejects_unknown_field::<ImportException>(ex_val, "exceptions");
}

#[test]
fn full_bundle_imports_every_stream_and_preserves_w19_04_invariants() {
    let temp = dir("full_happy_path");
    let bundle_dir = temp.join("bundle");
    let db_path = temp.join("office.sqlite");

    let mut builder = BundleBuilder::minimal();
    builder.practice.buildings.push(BuildingRow {
        source_id: "b2".into(),
        street: "500 Coast Hwy".into(),
        city: "San Diego".into(),
        region: "CA".into(),
        postal_code: "92101".into(),
        timezone: "America/Los_Angeles".into(),
    });
    builder.practice.offices.push(OfficeRow {
        source_id: "o2".into(),
        building_source_id: "b2".into(),
        name: "Harbor".into(),
        default_fee_schedule_source_id: None,
    });

    builder.push_rows(
        PROCEDURE_CODES_FILE,
        &[
            ProcedureCodeRow {
                code: "D0120".into(),
                chart_effect: None,
                description: "Periodic oral evaluation".into(),
                coverage_category: None,
            },
            ProcedureCodeRow {
                code: "D1110".into(),
                chart_effect: None,
                description: "Prophylaxis - adult".into(),
                coverage_category: None,
            },
            ProcedureCodeRow {
                code: "D2392".into(),
                chart_effect: Some("restoration".into()),
                description: "Resin-based composite - two surfaces, posterior".into(),
                coverage_category: None,
            },
            ProcedureCodeRow {
                code: "D2790".into(),
                chart_effect: Some("crown".into()),
                description: "Crown - full cast high noble metal".into(),
                coverage_category: None,
            },
        ],
    );

    builder.push_rows(
        PROVIDERS_FILE,
        &[
            ProviderRow {
                source_id: "prov1".into(),
                name: "Dr. Alvarez".into(),
                role: Some("dentist".into()),
                offices: vec![
                    ProviderOfficeMembership {
                        office_source_id: "o1".into(),
                        effective_from: "2018-01-01".into(),
                        effective_to: None,
                    },
                    ProviderOfficeMembership {
                        office_source_id: "o2".into(),
                        effective_from: "2022-01-01".into(),
                        effective_to: None,
                    },
                ],
                terminated_on: None,
                hidden: false,
                fee_schedule_source_id: None,
            },
            ProviderRow {
                source_id: "prov2".into(),
                name: "Sam Hygienist".into(),
                role: Some("hygienist".into()),
                offices: vec![ProviderOfficeMembership {
                    office_source_id: "o1".into(),
                    effective_from: "2020-01-01".into(),
                    effective_to: None,
                }],
                terminated_on: None,
                hidden: false,
                fee_schedule_source_id: None,
            },
            ProviderRow {
                source_id: "prov3".into(),
                name: "Dr. Retired".into(),
                role: Some("dentist".into()),
                offices: vec![ProviderOfficeMembership {
                    office_source_id: "o1".into(),
                    effective_from: "2015-01-01".into(),
                    effective_to: None,
                }],
                terminated_on: None,
                hidden: true,
                fee_schedule_source_id: None,
            },
        ],
    );

    builder.push_rows(
        OPERATORIES_FILE,
        &[
            OperatoryRow {
                source_id: "op1".into(),
                office_source_id: "o1".into(),
                name: "Hygiene 1".into(),
                kind: "chair".into(),
                terminated_on: None,
                hidden: false,
            },
            OperatoryRow {
                source_id: "op2".into(),
                office_source_id: "o1".into(),
                name: "Doctor 1".into(),
                kind: "chair".into(),
                terminated_on: None,
                hidden: false,
            },
            OperatoryRow {
                source_id: "op3".into(),
                office_source_id: "o1".into(),
                name: "Old Chair".into(),
                kind: "chair".into(),
                terminated_on: None,
                hidden: true,
            },
        ],
    );

    builder.push_rows(
        PATIENTS_FILE,
        &[
            PatientRow {
                source_id: "pat1".into(),
                first_name: "Alice".into(),
                last_name: "Zephyr".into(),
                preferred_name: Some("Ali".into()),
                birth_date: Some("1980-04-12".into()),
                sex: Some("female".into()),
                language: Some("en".into()),
                home_office_source_id: "o1".into(),
                provider_of_record_source_id: Some("prov1".into()),
                chart_number: Some("C-1001".into()),
                fee_schedule_override_source_id: None,
                additional_external_ids: vec![AdditionalExternalId {
                    entity_type: "legacy_account".into(),
                    raw_value: "ACC-1".into(),
                }],
            },
            PatientRow {
                source_id: "pat2".into(),
                first_name: "Ben".into(),
                last_name: "Zephyr".into(),
                preferred_name: None,
                birth_date: Some("2012-08-22".into()),
                sex: Some("male".into()),
                language: Some("es".into()),
                home_office_source_id: "o1".into(),
                provider_of_record_source_id: Some("prov1".into()),
                chart_number: Some("C-1002".into()),
                fee_schedule_override_source_id: None,
                additional_external_ids: vec![],
            },
            PatientRow {
                source_id: "pat3".into(),
                first_name: "Cara".into(),
                last_name: "Olsen".into(),
                preferred_name: None,
                birth_date: Some("1991-01-19".into()),
                sex: Some("other".into()),
                language: None,
                home_office_source_id: "o2".into(),
                provider_of_record_source_id: None,
                chart_number: None,
                fee_schedule_override_source_id: None,
                additional_external_ids: vec![],
            },
        ],
    );

    builder.push_rows(
        RESPONSIBLE_PARTIES_FILE,
        &[ResponsiblePartyRow {
            patient_source_id: "pat2".into(),
            guarantor_patient_source_id: "pat1".into(),
            effective_from: Some("2020-01-01".into()),
        }],
    );

    builder.push_rows(
        APPOINTMENT_TYPES_FILE,
        &[
            AppointmentTypeRow {
                source_id: "at_hyg".into(),
                name: "Adult Prophy".into(),
                color: "#22aa88".into(),
                is_hidden: false,
                is_emergency: false,
                provider_role: Some("hygienist".into()),
                default_minutes: Some(60),
                exam_minutes: Some(10),
                procedure_code: Some("D1110".into()),
                operatory_source_ids: vec!["op1".into()],
            },
            AppointmentTypeRow {
                source_id: "at_emg".into(),
                name: "Emergency".into(),
                color: "#cc2222".into(),
                is_hidden: false,
                is_emergency: true,
                provider_role: Some("dentist".into()),
                default_minutes: Some(30),
                exam_minutes: None,
                procedure_code: None,
                operatory_source_ids: vec![],
            },
        ],
    );

    builder.push_rows(
        AVAILABILITY_RULES_FILE,
        &[
            AvailabilityRuleRow {
                kind: "working_hours".into(),
                office_source_id: "o1".into(),
                provider_source_id: None,
                operatory_source_id: None,
                weekday: Some(1),
                date: None,
                effective_from: Some("2026-01-01".into()),
                effective_to: None,
                repeat_weeks: Some(1),
                start_local: "08:00:00".into(),
                end_local: "17:00:00".into(),
            },
            AvailabilityRuleRow {
                kind: "working_hours".into(),
                office_source_id: "o1".into(),
                provider_source_id: Some("prov1".into()),
                operatory_source_id: None,
                weekday: Some(2),
                date: None,
                effective_from: Some("2026-01-01".into()),
                effective_to: None,
                repeat_weeks: Some(1),
                start_local: "09:00:00".into(),
                end_local: "16:00:00".into(),
            },
            AvailabilityRuleRow {
                kind: "blockout".into(),
                office_source_id: "o1".into(),
                provider_source_id: None,
                operatory_source_id: Some("op2".into()),
                weekday: None,
                date: Some("2026-11-10".into()),
                effective_from: None,
                effective_to: None,
                repeat_weeks: None,
                start_local: "12:00:00".into(),
                end_local: "13:00:00".into(),
            },
        ],
    );

    builder.push_rows(
        APPOINTMENTS_FILE,
        &[
            // Completed historical visit with hidden provider & hidden operatory so terminations
            // derive from its date (2026-10-15).
            AppointmentRow {
                source_id: "appt_done".into(),
                patient_source_id: "pat1".into(),
                office_source_id: "o1".into(),
                operatory_source_id: Some("op3".into()),
                appointment_type_source_id: Some("at_emg".into()),
                starts_local: "2026-10-15T09:00:00".into(),
                duration_minutes: 30,
                status: "completed".into(),
                confirmation: "confirmed".into(),
                flow: "checked out".into(),
                provider_segments: vec![ProviderSegmentRow {
                    role: "dentist".into(),
                    provider_source_id: "prov3".into(),
                    offset_minutes: 0,
                    duration_minutes: 30,
                }],
                events: vec![
                    AppointmentEventRow {
                        event_type: "booked".into(),
                        occurred_at: "2026-10-01T15:00:00Z".into(),
                    },
                    AppointmentEventRow {
                        event_type: "confirmed".into(),
                        occurred_at: "2026-10-14T15:00:00Z".into(),
                    },
                    AppointmentEventRow {
                        event_type: "arrived".into(),
                        occurred_at: "2026-10-15T14:55:00Z".into(),
                    },
                    AppointmentEventRow {
                        event_type: "seated".into(),
                        occurred_at: "2026-10-15T15:00:00Z".into(),
                    },
                    AppointmentEventRow {
                        event_type: "checked out".into(),
                        occurred_at: "2026-10-15T15:30:00Z".into(),
                    },
                ],
            },
            // Future booked hygiene visit on capable operatory op1
            AppointmentRow {
                source_id: "appt_future".into(),
                patient_source_id: "pat1".into(),
                office_source_id: "o1".into(),
                operatory_source_id: Some("op1".into()),
                appointment_type_source_id: Some("at_hyg".into()),
                starts_local: "2026-11-12T10:00:00".into(),
                duration_minutes: 60,
                status: "scheduled".into(),
                confirmation: "unconfirmed".into(),
                flow: "none".into(),
                provider_segments: vec![
                    ProviderSegmentRow {
                        role: "hygienist".into(),
                        provider_source_id: "prov2".into(),
                        offset_minutes: 0,
                        duration_minutes: 50,
                    },
                    ProviderSegmentRow {
                        role: "dentist".into(),
                        provider_source_id: "prov1".into(),
                        offset_minutes: 50,
                        duration_minutes: 10,
                    },
                ],
                events: vec![AppointmentEventRow {
                    event_type: "booked".into(),
                    occurred_at: "2026-10-20T16:00:00Z".into(),
                }],
            },
            // Cancelled visit (reservations released)
            AppointmentRow {
                source_id: "appt_cancel".into(),
                patient_source_id: "pat2".into(),
                office_source_id: "o1".into(),
                operatory_source_id: Some("op2".into()),
                appointment_type_source_id: None,
                starts_local: "2026-11-12T10:00:00".into(),
                duration_minutes: 30,
                status: "cancelled".into(),
                confirmation: "unconfirmed".into(),
                flow: "none".into(),
                provider_segments: vec![],
                events: vec![
                    AppointmentEventRow {
                        event_type: "booked".into(),
                        occurred_at: "2026-10-20T16:00:00Z".into(),
                    },
                    AppointmentEventRow {
                        event_type: "cancelled".into(),
                        occurred_at: "2026-10-25T16:00:00Z".into(),
                    },
                ],
            },
        ],
    );

    builder.push_rows(
        COMPLETED_PROCEDURES_FILE,
        &[
            // W19-04: 12-year-old D2392 completed procedure
            CompletedProcedureRow {
                source_id: "proc_2014".into(),
                patient_source_id: "pat1".into(),
                office_source_id: "o1".into(),
                provider_source_id: "prov1".into(),
                code: "D2392".into(),
                service_date: "2014-05-12".into(),
                tooth: Some("14".into()),
                surfaces: Some("MO".into()),
                material: Some("composite".into()),
                alloy: None,
                appointment_source_id: None,
                fee_cents: None,
            },
            // Gold crown with alloy
            CompletedProcedureRow {
                source_id: "proc_gold".into(),
                patient_source_id: "pat1".into(),
                office_source_id: "o1".into(),
                provider_source_id: "prov1".into(),
                code: "D2790".into(),
                service_date: "2026-09-15".into(),
                tooth: Some("19".into()),
                surfaces: None,
                material: Some("gold".into()),
                alloy: Some("high_noble".into()),
                appointment_source_id: None,
                fee_cents: None,
            },
        ],
    );

    builder.push_rows(
        OPENING_BALANCES_FILE,
        &[
            OpeningBalanceRow {
                source_id: "ob_pos".into(),
                patient_source_id: "pat1".into(),
                balance_cents: 12500,
            },
            OpeningBalanceRow {
                source_id: "ob_neg".into(),
                patient_source_id: "pat2".into(),
                balance_cents: -4500,
            },
            OpeningBalanceRow {
                source_id: "ob_zero".into(),
                patient_source_id: "pat3".into(),
                balance_cents: 0,
            },
        ],
    );

    builder.push_rows(
        HISTORICAL_CLAIMS_FILE,
        &[HistoricalClaimRow {
            source_id: "hc1".into(),
            patient_source_id: "pat1".into(),
            carrier_name: "Delta Dental".into(),
            service_date: "2026-09-15".into(),
            submitted_on: Some("2026-09-16".into()),
            status: "paid".into(),
            billed_cents: 120000,
            paid_cents: 60000,
            patient_cents: 60000,
            note: Some("Crown paid".into()),
        }],
    );

    builder.push_rows(
        RECALL_TYPES_FILE,
        &[RecallTypeRow {
            source_id: "rt_prophy".into(),
            name: "Prophy".into(),
            interval_months: 6,
            trigger_codes: vec!["D1110".into()],
        }],
    );

    builder.push_rows(
        PATIENT_RECALLS_FILE,
        &[
            PatientRecallRow {
                source_id: "pr_active".into(),
                patient_source_id: "pat1".into(),
                recall_type_source_id: "rt_prophy".into(),
                interval_months_override: Some(4),
                disabled: false,
                disabled_reason: None,
            },
            PatientRecallRow {
                source_id: "pr_disabled".into(),
                patient_source_id: "pat2".into(),
                recall_type_source_id: "rt_prophy".into(),
                interval_months_override: None,
                disabled: true,
                disabled_reason: Some("declined".into()),
            },
        ],
    );

    builder.push_rows(
        EXCEPTIONS_FILE,
        &[ImportException {
            category: "converter".into(),
            source_table: "legacy_docs".into(),
            source_id: "doc-9".into(),
            reason: "missing binary on disk".into(),
        }],
    );

    builder.write_to(&bundle_dir);
    // OS metadata files must be ignored during directory scan
    fs::write(bundle_dir.join(".DS_Store"), b"mac").unwrap();
    fs::write(bundle_dir.join("Thumbs.db"), b"win").unwrap();

    let result = import_bundle(&bundle_dir, &db_path, test_clock()).unwrap();
    assert_eq!(result.source_system, "legacy_demo");
    assert_eq!(result.source_version, "2026.4");
    assert_eq!(result.summary.count(keys::OFFICES), 2);
    assert_eq!(result.summary.count(keys::PROCEDURE_CODES), 4);
    assert_eq!(result.summary.count(keys::PROVIDERS), 3);
    assert_eq!(result.summary.count(keys::OPERATORIES), 3);
    assert_eq!(result.summary.count(keys::PATIENTS), 3);
    assert_eq!(result.summary.count(keys::RESPONSIBLE_PARTIES), 3); // 1 explicit + 2 self-default
    assert_eq!(result.summary.count(keys::APPOINTMENT_TYPES), 2);
    assert_eq!(result.summary.count(keys::AVAILABILITY_RULES), 2);
    assert_eq!(result.summary.count(keys::AVAILABILITY_BLOCKOUTS), 1);
    assert_eq!(result.summary.count(keys::APPOINTMENTS), 3);
    assert_eq!(result.summary.count(keys::PROCEDURES), 2);
    assert_eq!(result.summary.count(keys::OPENING_BALANCES), 2); // zero skipped
    assert_eq!(result.summary.count(keys::OPENING_BALANCE_CENTS), 8000); // 12500 - 4500
    assert_eq!(result.summary.count(keys::HISTORICAL_CLAIMS), 1);
    assert_eq!(result.summary.count(keys::RECALL_TYPES), 1);
    assert_eq!(result.summary.count(keys::PATIENT_RECALLS), 2);
    assert_eq!(result.summary.count(keys::TERMINATIONS_PROVIDERS), 1);
    assert_eq!(result.summary.count(keys::TERMINATIONS_OPERATORIES), 1);
    assert_eq!(result.exceptions.len(), 1);
    assert!(result.exception_report_path.exists());
    let tsv = fs::read_to_string(&result.exception_report_path).unwrap();
    assert!(tsv.contains("converter\tlegacy_docs\tdoc-9\tmissing binary on disk"));

    // Verify no leftover .converting file
    let mut converting = db_path.as_os_str().to_owned();
    converting.push(".converting");
    assert!(!PathBuf::from(converting).exists());

    // Open imported DB and inspect domain state
    let db = Db::open_prakari(&db_path, test_clock()).unwrap();

    // Practice cutover_on = cutoff_on + 1 day (2026-11-01)
    let cutover_on: Option<String> = db
        .conn()
        .query_row("SELECT cutover_on FROM practice", [], |r| r.get(0))
        .unwrap();
    assert_eq!(cutover_on.as_deref(), Some("2026-11-01"));

    // Hidden provider and operatory got terminated_on derived from 2026-10-15 visit
    let prov3_term: Option<String> = db
        .conn()
        .query_row(
            "SELECT terminated_on FROM provider WHERE name = 'Dr. Retired'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(prov3_term.as_deref(), Some("2026-10-15"));
    let op3_term: Option<String> = db
        .conn()
        .query_row(
            "SELECT terminated_on FROM operatory WHERE name = 'Old Chair'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(op3_term.as_deref(), Some("2026-10-15"));

    let null_source_appointments: i64 = db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM appointment WHERE source IS NULL",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(
        null_source_appointments, 0,
        "every imported appointment must record source_system"
    );

    // W19-04: every imported procedure has fee_cents = NULL and creates 2014 revision
    let fee_count: i64 = db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM procedure WHERE fee_cents IS NOT NULL",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(
        fee_count, 0,
        "W19-04: imported procedures must have NULL fee_cents"
    );

    let rev_2014: i64 = db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM procedurecode_revision WHERE effective_from = '2014-01-01'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(rev_2014, 1);

    // W19-04: Aged Unbilled report must NOT show imported completed procedures
    let owner_id: String = db
        .conn()
        .query_row(
            "SELECT id FROM user WHERE id != ?1 LIMIT 1",
            [prakari::db::SYSTEM_USER_ID],
            |r| r.get(0),
        )
        .unwrap();
    let reader = Reader { user_id: &owner_id };
    let unbilled =
        catalog::run_report(&db, &reader, "aged_unbilled", &ReportRequest::default()).unwrap();
    assert!(
        unbilled.rows.is_empty(),
        "W19-04: imported procedures must never appear on aged unbilled report"
    );

    // Negative opening balance was posted to patient_credit
    let credit_entries: i64 = db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM journal_line jl \
             JOIN account a ON a.id = jl.account_id \
             WHERE a.role = 'patient_credit' AND jl.credit_cents = 4500",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(credit_entries, 1);

    // Historical claim stored in imported_claim
    let claim_count: i64 = db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM imported_claim WHERE source_system = 'legacy_demo' AND carrier_name = 'Delta Dental'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(claim_count, 1);

    // Additional external ID recorded
    let extra_ext: i64 = db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM external_identifier \
             WHERE source = 'legacy_demo' AND entity_type = 'legacy_account' AND raw_value = 'ACC-1'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(extra_ext, 1);

    // Owner user holds ImportRun
    assert!(
        prakari::permissions::held_at_any_office(&db, &owner_id)
            .unwrap()
            .contains(&Permission::ImportRun)
    );
}

#[test]
fn empty_opening_balances_leaves_cutover_null() {
    let temp = dir("no_opening_balances");
    let bundle_dir = temp.join("bundle");
    let db_path = temp.join("office.sqlite");

    let mut builder = BundleBuilder::minimal();
    builder.cutoff_on = None;
    builder.write_to(&bundle_dir);

    let result = import_bundle(&bundle_dir, &db_path, test_clock()).unwrap();
    assert_eq!(result.summary.count(keys::OPENING_BALANCES), 0);

    let db = Db::open_prakari(&db_path, test_clock()).unwrap();
    let cutover_on: Option<String> = db
        .conn()
        .query_row("SELECT cutover_on FROM practice", [], |r| r.get(0))
        .unwrap();
    assert!(cutover_on.is_none());
}

#[test]
fn preflight_refuses_bad_bundles_without_creating_output_or_staging_files() {
    let assert_no_files = |db_path: &Path| {
        assert!(
            !db_path.exists(),
            "db file must not be created on preflight failure"
        );
        let mut converting = db_path.as_os_str().to_owned();
        converting.push(".converting");
        assert!(
            !PathBuf::from(converting).exists(),
            ".converting file must not be created on preflight failure"
        );
    };

    // 1. Existing output DB
    {
        let temp = dir("preflight_output_exists");
        let bundle_dir = temp.join("bundle");
        let db_path = temp.join("office.sqlite");
        BundleBuilder::minimal().write_to(&bundle_dir);
        fs::write(&db_path, b"existing").unwrap();
        let err = import_bundle(&bundle_dir, &db_path, test_clock()).unwrap_err();
        assert!(matches!(err, BundleError::OutputExists(_)));
        assert_eq!(fs::read(&db_path).unwrap(), b"existing");
    }

    // 2. Missing manifest
    {
        let temp = dir("preflight_missing_manifest");
        let bundle_dir = temp.join("bundle");
        fs::create_dir_all(&bundle_dir).unwrap();
        let db_path = temp.join("office.sqlite");
        let err = import_bundle(&bundle_dir, &db_path, test_clock()).unwrap_err();
        assert!(matches!(err, BundleError::MissingManifest(_)));
        assert_no_files(&db_path);
    }

    // 3. Unsupported format_version
    {
        let temp = dir("preflight_bad_version");
        let bundle_dir = temp.join("bundle");
        let db_path = temp.join("office.sqlite");
        BundleBuilder::minimal().write_to(&bundle_dir);
        let raw = fs::read_to_string(bundle_dir.join(MANIFEST_FILE)).unwrap();
        fs::write(
            bundle_dir.join(MANIFEST_FILE),
            raw.replace("\"format_version\": 1", "\"format_version\": 3"),
        )
        .unwrap();
        let err = import_bundle(&bundle_dir, &db_path, test_clock()).unwrap_err();
        assert!(matches!(err, BundleError::UnsupportedFormatVersion(3)));
        assert_no_files(&db_path);
    }

    // 4. Invalid source_system slug
    {
        let temp = dir("preflight_bad_slug");
        let bundle_dir = temp.join("bundle");
        let db_path = temp.join("office.sqlite");
        let mut b = BundleBuilder::minimal();
        b.source_system = "Bad PMS!".into();
        b.write_to(&bundle_dir);
        let err = import_bundle(&bundle_dir, &db_path, test_clock()).unwrap_err();
        assert!(matches!(err, BundleError::InvalidField { .. }));
        assert_no_files(&db_path);
    }

    // 5. Unknown file listed in manifest
    {
        let temp = dir("preflight_unknown_manifest_file");
        let bundle_dir = temp.join("bundle");
        let db_path = temp.join("office.sqlite");
        let mut b = BundleBuilder::minimal();
        b.push_raw_line("rogue.jsonl", "{}");
        b.write_to(&bundle_dir);
        let err = import_bundle(&bundle_dir, &db_path, test_clock()).unwrap_err();
        assert!(matches!(err, BundleError::UnknownManifestFile(name) if name == "rogue.jsonl"));
        assert_no_files(&db_path);
    }

    // 6. Unlisted regular file in bundle directory
    {
        let temp = dir("preflight_unlisted_file");
        let bundle_dir = temp.join("bundle");
        let db_path = temp.join("office.sqlite");
        BundleBuilder::minimal().write_to(&bundle_dir);
        fs::write(bundle_dir.join("stray.txt"), b"hello").unwrap();
        let err = import_bundle(&bundle_dir, &db_path, test_clock()).unwrap_err();
        assert!(matches!(err, BundleError::UnlistedBundleFile(name) if name == "stray.txt"));
        assert_no_files(&db_path);
    }

    // 7. SHA-256 mismatch
    {
        let temp = dir("preflight_checksum");
        let bundle_dir = temp.join("bundle");
        let db_path = temp.join("office.sqlite");
        let mut b = BundleBuilder::minimal();
        b.push_rows(
            PROCEDURE_CODES_FILE,
            &[ProcedureCodeRow {
                code: "D0120".into(),
                chart_effect: None,
                description: "Exam".into(),
                coverage_category: None,
            }],
        );
        b.write_to(&bundle_dir);
        // Tamper file without updating manifest
        fs::write(
            bundle_dir.join(PROCEDURE_CODES_FILE),
            "{\"code\":\"D0120\",\"description\":\"Tampered\"}\n",
        )
        .unwrap();
        let err = import_bundle(&bundle_dir, &db_path, test_clock()).unwrap_err();
        assert!(matches!(err, BundleError::ChecksumMismatch { .. }));
        assert_no_files(&db_path);
    }

    // 8. Row count mismatch
    {
        let temp = dir("preflight_row_count");
        let bundle_dir = temp.join("bundle");
        let db_path = temp.join("office.sqlite");
        let mut b = BundleBuilder::minimal();
        b.push_rows(
            PROCEDURE_CODES_FILE,
            &[ProcedureCodeRow {
                code: "D0120".into(),
                chart_effect: None,
                description: "Exam".into(),
                coverage_category: None,
            }],
        );
        b.write_to(&bundle_dir);
        let mut manifest: BundleManifest =
            serde_json::from_str(&fs::read_to_string(bundle_dir.join(MANIFEST_FILE)).unwrap())
                .unwrap();
        manifest.files.get_mut(PROCEDURE_CODES_FILE).unwrap().rows = 99;
        fs::write(
            bundle_dir.join(MANIFEST_FILE),
            serde_json::to_vec_pretty(&manifest).unwrap(),
        )
        .unwrap();
        let err = import_bundle(&bundle_dir, &db_path, test_clock()).unwrap_err();
        assert!(matches!(
            err,
            BundleError::RowCountMismatch {
                expected: 99,
                actual: 1,
                ..
            }
        ));
        assert_no_files(&db_path);
    }

    // 9. cutoff_on >= practice_today
    {
        let temp = dir("preflight_cutoff_today");
        let bundle_dir = temp.join("bundle");
        let db_path = temp.join("office.sqlite");
        let mut b = BundleBuilder::minimal();
        b.cutoff_on = Some("2026-11-03".into()); // same as test_clock practice today
        b.write_to(&bundle_dir);
        let err = import_bundle(&bundle_dir, &db_path, test_clock()).unwrap_err();
        assert!(matches!(err, BundleError::CutoffNotInPast { .. }));
        assert_no_files(&db_path);
    }

    // 10. Unknown JSON field in JSONL stream (e.g. fee_cents on completed_procedures)
    {
        let temp = dir("preflight_unknown_field");
        let bundle_dir = temp.join("bundle");
        let db_path = temp.join("office.sqlite");
        let mut b = BundleBuilder::minimal();
        b.push_raw_line(
            COMPLETED_PROCEDURES_FILE,
            r#"{"source_id":"p1","patient_source_id":"pat1","office_source_id":"o1","provider_source_id":"prov1","code":"D2392","service_date":"2026-01-01","fee_cents":15000}"#,
        );
        b.write_to(&bundle_dir);
        let err = import_bundle(&bundle_dir, &db_path, test_clock()).unwrap_err();
        assert!(matches!(err, BundleError::InvalidField { .. }));
        assert_no_files(&db_path);
    }

    // 11. Structural invariant: alloy without material="gold"
    {
        let temp = dir("preflight_alloy_not_gold");
        let bundle_dir = temp.join("bundle");
        let db_path = temp.join("office.sqlite");
        let mut b = BundleBuilder::minimal();
        b.push_rows(
            COMPLETED_PROCEDURES_FILE,
            &[CompletedProcedureRow {
                source_id: "p1".into(),
                patient_source_id: "pat1".into(),
                office_source_id: "o1".into(),
                provider_source_id: "prov1".into(),
                code: "D2392".into(),
                service_date: "2026-01-01".into(),
                tooth: Some("14".into()),
                surfaces: None,
                material: Some("composite".into()),
                alloy: Some("high_noble".into()),
                appointment_source_id: None,
                fee_cents: None,
            }],
        );
        b.write_to(&bundle_dir);
        let err = import_bundle(&bundle_dir, &db_path, test_clock()).unwrap_err();
        assert!(matches!(err, BundleError::InvalidField { .. }));
        assert_no_files(&db_path);
    }

    // 12. Structural invariant: disabled patient_recall without disabled_reason
    {
        let temp = dir("preflight_recall_disabled_no_reason");
        let bundle_dir = temp.join("bundle");
        let db_path = temp.join("office.sqlite");
        let mut b = BundleBuilder::minimal();
        b.push_rows(
            PATIENT_RECALLS_FILE,
            &[PatientRecallRow {
                source_id: "pr1".into(),
                patient_source_id: "pat1".into(),
                recall_type_source_id: "rt1".into(),
                interval_months_override: None,
                disabled: true,
                disabled_reason: None,
            }],
        );
        b.write_to(&bundle_dir);
        let err = import_bundle(&bundle_dir, &db_path, test_clock()).unwrap_err();
        assert!(matches!(err, BundleError::InvalidField { .. }));
        assert_no_files(&db_path);
    }
}

#[test]
fn semantic_row_errors_are_skipped_and_recorded_in_exceptions_tsv_without_aborting() {
    let temp = dir("semantic_skips");
    let bundle_dir = temp.join("bundle");
    let db_path = temp.join("office.sqlite");

    let mut builder = BundleBuilder::minimal();
    builder.push_rows(
        PROCEDURE_CODES_FILE,
        &[
            ProcedureCodeRow {
                code: "D1110".into(),
                chart_effect: None,
                description: "Prophy".into(),
                coverage_category: None,
            },
            ProcedureCodeRow {
                code: "D1110".into(), // duplicate code
                chart_effect: None,
                description: "Duplicate Prophy".into(),
                coverage_category: None,
            },
        ],
    );
    builder.push_rows(
        PROVIDERS_FILE,
        &[
            ProviderRow {
                source_id: "prov1".into(),
                name: "Dr. One".into(),
                role: Some("dentist".into()),
                offices: vec![ProviderOfficeMembership {
                    office_source_id: "o1".into(),
                    effective_from: "2020-01-01".into(),
                    effective_to: None,
                }],
                terminated_on: None,
                hidden: false,
                fee_schedule_source_id: None,
            },
            ProviderRow {
                source_id: "prov1".into(), // duplicate source_id
                name: "Dr. Dup".into(),
                role: Some("dentist".into()),
                offices: vec![],
                terminated_on: None,
                hidden: false,
                fee_schedule_source_id: None,
            },
        ],
    );
    builder.push_rows(
        OPERATORIES_FILE,
        &[
            OperatoryRow {
                source_id: "op1".into(),
                office_source_id: "o1".into(),
                name: "Op 1".into(),
                kind: "chair".into(),
                terminated_on: None,
                hidden: false,
            },
            OperatoryRow {
                source_id: "op2".into(),
                office_source_id: "o1".into(),
                name: "Op 2".into(),
                kind: "chair".into(),
                terminated_on: None,
                hidden: false,
            },
            OperatoryRow {
                source_id: "op_bad_office".into(),
                office_source_id: "no_such_office".into(),
                name: "Bad Op".into(),
                kind: "chair".into(),
                terminated_on: None,
                hidden: false,
            },
        ],
    );
    builder.push_rows(
        PATIENTS_FILE,
        &[
            PatientRow {
                source_id: "pat1".into(),
                first_name: "Alice".into(),
                last_name: "One".into(),
                preferred_name: None,
                birth_date: None,
                sex: None,
                language: None,
                home_office_source_id: "o1".into(),
                provider_of_record_source_id: None,
                chart_number: Some("DUP-CH".into()),
                fee_schedule_override_source_id: None,
                additional_external_ids: vec![],
            },
            PatientRow {
                source_id: "pat2".into(),
                first_name: "Bob".into(),
                last_name: "Two".into(),
                preferred_name: None,
                birth_date: None,
                sex: None,
                language: None,
                home_office_source_id: "o1".into(),
                provider_of_record_source_id: None,
                chart_number: Some("DUP-CH".into()), // duplicate chart_number logged, patient still imported
                fee_schedule_override_source_id: None,
                additional_external_ids: vec![],
            },
            PatientRow {
                source_id: "pat_bad".into(),
                first_name: "Ghost".into(),
                last_name: "Office".into(),
                preferred_name: None,
                birth_date: None,
                sex: None,
                language: None,
                home_office_source_id: "no_such_office".into(),
                provider_of_record_source_id: None,
                chart_number: None,
                fee_schedule_override_source_id: None,
                additional_external_ids: vec![],
            },
        ],
    );
    builder.push_rows(
        APPOINTMENT_TYPES_FILE,
        &[
            AppointmentTypeRow {
                source_id: "at_only_op1".into(),
                name: "Op1 Only".into(),
                color: "#112233".into(),
                is_hidden: false,
                is_emergency: false,
                provider_role: Some("dentist".into()),
                default_minutes: Some(30),
                exam_minutes: None,
                procedure_code: None,
                operatory_source_ids: vec!["op1".into()],
            },
            AppointmentTypeRow {
                source_id: "at_bad_mins".into(),
                name: "Bad Mins".into(),
                color: "#112233".into(),
                is_hidden: false,
                is_emergency: false,
                provider_role: Some("dentist".into()),
                default_minutes: Some(0), // invalid default_minutes -> imported as null + exception
                exam_minutes: None,
                procedure_code: None,
                operatory_source_ids: vec![],
            },
            AppointmentTypeRow {
                source_id: "at_dup_name".into(),
                name: "Op1 Only".into(), // duplicate name -> skipped + exception
                color: "#112233".into(),
                is_hidden: false,
                is_emergency: false,
                provider_role: Some("dentist".into()),
                default_minutes: Some(30),
                exam_minutes: None,
                procedure_code: None,
                operatory_source_ids: vec![],
            },
        ],
    );
    builder.push_rows(
        APPOINTMENTS_FILE,
        &[
            // Valid appointment
            AppointmentRow {
                source_id: "a_ok".into(),
                patient_source_id: "pat1".into(),
                office_source_id: "o1".into(),
                operatory_source_id: Some("op1".into()),
                appointment_type_source_id: Some("at_only_op1".into()),
                starts_local: "2026-11-10T09:00:00".into(),
                duration_minutes: 30,
                status: "scheduled".into(),
                confirmation: "unconfirmed".into(),
                flow: "none".into(),
                provider_segments: vec![],
                events: vec![AppointmentEventRow {
                    event_type: "booked".into(),
                    occurred_at: "2026-10-20T12:00:00Z".into(),
                }],
            },
            // Operatory not capable for at_only_op1
            AppointmentRow {
                source_id: "a_incapable".into(),
                patient_source_id: "pat1".into(),
                office_source_id: "o1".into(),
                operatory_source_id: Some("op2".into()),
                appointment_type_source_id: Some("at_only_op1".into()),
                starts_local: "2026-11-10T10:00:00".into(),
                duration_minutes: 30,
                status: "scheduled".into(),
                confirmation: "unconfirmed".into(),
                flow: "none".into(),
                provider_segments: vec![],
                events: vec![AppointmentEventRow {
                    event_type: "booked".into(),
                    occurred_at: "2026-10-20T12:00:00Z".into(),
                }],
            },
            // Declared status does not match folded event stream
            AppointmentRow {
                source_id: "a_mismatch".into(),
                patient_source_id: "pat1".into(),
                office_source_id: "o1".into(),
                operatory_source_id: Some("op1".into()),
                appointment_type_source_id: None,
                starts_local: "2026-11-10T11:00:00".into(),
                duration_minutes: 30,
                status: "completed".into(),
                confirmation: "unconfirmed".into(),
                flow: "none".into(),
                provider_segments: vec![],
                events: vec![AppointmentEventRow {
                    event_type: "booked".into(),
                    occurred_at: "2026-10-20T12:00:00Z".into(),
                }],
            },
        ],
    );
    builder.push_rows(
        COMPLETED_PROCEDURES_FILE,
        &[CompletedProcedureRow {
            source_id: "proc_unknown_code".into(),
            patient_source_id: "pat1".into(),
            office_source_id: "o1".into(),
            provider_source_id: "prov1".into(),
            code: "D9999".into(),
            service_date: "2026-10-01".into(),
            tooth: None,
            surfaces: None,
            material: None,
            alloy: None,
            appointment_source_id: None,
            fee_cents: None,
        }],
    );
    builder.push_rows(
        OPENING_BALANCES_FILE,
        &[
            OpeningBalanceRow {
                source_id: "ob1".into(),
                patient_source_id: "pat1".into(),
                balance_cents: 5000,
            },
            OpeningBalanceRow {
                source_id: "ob2_dup_chart".into(),
                patient_source_id: "pat1".into(), // second opening balance on same chart
                balance_cents: 1000,
            },
        ],
    );
    builder.push_rows(
        HISTORICAL_CLAIMS_FILE,
        &[
            HistoricalClaimRow {
                source_id: "hc1".into(),
                patient_source_id: "pat1".into(),
                carrier_name: "MetLife".into(),
                service_date: "2026-10-01".into(),
                submitted_on: None,
                status: "paid".into(),
                billed_cents: 10000,
                paid_cents: 8000,
                patient_cents: 2000,
                note: None,
            },
            HistoricalClaimRow {
                source_id: "hc1".into(), // duplicate claim source_id
                patient_source_id: "pat1".into(),
                carrier_name: "MetLife".into(),
                service_date: "2026-10-01".into(),
                submitted_on: None,
                status: "paid".into(),
                billed_cents: 10000,
                paid_cents: 8000,
                patient_cents: 2000,
                note: None,
            },
        ],
    );
    builder.push_rows(
        RECALL_TYPES_FILE,
        &[
            RecallTypeRow {
                source_id: "rt1".into(),
                name: "Prophy".into(),
                interval_months: 6,
                trigger_codes: vec!["D1110".into(), "D9999".into()],
            },
            RecallTypeRow {
                source_id: "rt2_dup_name".into(),
                name: "Prophy".into(),
                interval_months: 6,
                trigger_codes: vec![],
            },
        ],
    );
    builder.push_rows(
        PATIENT_RECALLS_FILE,
        &[
            PatientRecallRow {
                source_id: "pr1".into(),
                patient_source_id: "pat1".into(),
                recall_type_source_id: "rt1".into(),
                interval_months_override: None,
                disabled: false,
                disabled_reason: None,
            },
            PatientRecallRow {
                source_id: "pr2_dup_pair".into(),
                patient_source_id: "pat1".into(),
                recall_type_source_id: "rt1".into(),
                interval_months_override: None,
                disabled: false,
                disabled_reason: None,
            },
        ],
    );

    builder.write_to(&bundle_dir);

    let result = import_bundle(&bundle_dir, &db_path, test_clock()).unwrap();
    assert_eq!(result.summary.count(keys::PROCEDURE_CODES), 1);
    assert_eq!(result.summary.count(keys::PROCEDURE_CODES_SKIPPED), 1);
    assert_eq!(result.summary.count(keys::PROVIDERS), 1);
    assert_eq!(result.summary.count(keys::PROVIDERS_SKIPPED), 1);
    assert_eq!(result.summary.count(keys::OPERATORIES), 2);
    assert_eq!(result.summary.count(keys::OPERATORIES_SKIPPED), 1);
    assert_eq!(result.summary.count(keys::PATIENTS), 2);
    assert_eq!(result.summary.count(keys::PATIENTS_SKIPPED), 1);
    assert_eq!(result.summary.count(keys::CHART_NUMBERS_DUPLICATE), 1);
    assert_eq!(result.summary.count(keys::APPOINTMENT_TYPES), 2);
    assert_eq!(result.summary.count(keys::APPOINTMENT_TYPES_SKIPPED), 1);
    assert_eq!(result.summary.count(keys::APPOINTMENTS), 1);
    assert_eq!(result.summary.count(keys::APPOINTMENTS_SKIPPED), 2);
    assert_eq!(result.summary.count(keys::PROCEDURES), 0);
    assert_eq!(result.summary.count(keys::PROCEDURES_SKIPPED), 1);
    assert_eq!(result.summary.count(keys::OPENING_BALANCES), 1);
    assert_eq!(result.summary.count(keys::OPENING_BALANCES_SKIPPED), 1);
    assert_eq!(result.summary.count(keys::HISTORICAL_CLAIMS), 1);
    assert_eq!(result.summary.count(keys::HISTORICAL_CLAIMS_SKIPPED), 1);
    assert_eq!(result.summary.count(keys::RECALL_TYPES), 1);
    assert_eq!(result.summary.count(keys::RECALL_TYPES_SKIPPED), 1);
    assert_eq!(result.summary.count(keys::PATIENT_RECALLS), 1);
    assert_eq!(result.summary.count(keys::PATIENT_RECALLS_SKIPPED), 1);

    let tsv = fs::read_to_string(&result.exception_report_path).unwrap();
    assert!(tsv.contains("a_incapable"));
    assert!(tsv.contains("a_mismatch"));
    assert!(tsv.contains("proc_unknown_code"));
    assert!(tsv.contains("ob2_dup_chart"));
    assert!(tsv.contains("pr2_dup_pair"));
}

#[test]
fn cutoff_check_uses_practice_timezone_not_utc_date() {
    let temp = dir("cutoff_tz");
    let bundle_dir = temp.join("bundle");
    let db_path = temp.join("office.sqlite");

    // 2026-11-03 20:00 -07:00 is already 2026-11-04 03:00 UTC,
    // so in America/Denver practice_today is still 2026-11-03.
    // cutoff_on = 2026-11-03 must be refused even though UTC date is 2026-11-04!
    let evening_mountain = FixedOffset::west_opt(7 * 3600)
        .unwrap()
        .with_ymd_and_hms(2026, 11, 3, 20, 0, 0)
        .unwrap();

    let mut b = BundleBuilder::minimal();
    b.cutoff_on = Some("2026-11-03".into());
    b.write_to(&bundle_dir);

    let err = bundle_import::import_bundle(&bundle_dir, &db_path, Clock::Fixed(evening_mountain))
        .unwrap_err();
    assert!(matches!(err, BundleError::CutoffNotInPast { .. }));
    assert!(!db_path.exists());
}

#[test]
fn v2_json_schemas_match_rust_bundle_types_and_reject_unknown_properties() {
    let load_v2 = |filename: &str| -> Value {
        let raw = fs::read_to_string(schema_dir_v2().join(filename)).unwrap();
        serde_json::from_str(&raw).unwrap()
    };
    let expected: BTreeSet<&str> = [
        "manifest.schema.json",
        "practice.schema.json",
        "procedure_codes.schema.json",
        "fee_schedules.schema.json",
        "fees.schema.json",
        "providers.schema.json",
        "operatories.schema.json",
        "patients.schema.json",
        "responsible_parties.schema.json",
        "insurance_carriers.schema.json",
        "insurance_plans.schema.json",
        "patient_coverages.schema.json",
        "appointment_types.schema.json",
        "availability_rules.schema.json",
        "appointments.schema.json",
        "completed_procedures.schema.json",
        "treatment_plans.schema.json",
        "clinical_notes.schema.json",
        "perio_exams.schema.json",
        "documents.schema.json",
        "opening_balances.schema.json",
        "historical_ledger_lines.schema.json",
        "historical_claims.schema.json",
        "recall_types.schema.json",
        "patient_recalls.schema.json",
        "exceptions.schema.json",
        "reconciliation_totals.schema.json",
    ]
    .into_iter()
    .collect();
    let mut actual = BTreeSet::new();
    for entry in fs::read_dir(schema_dir_v2()).unwrap() {
        let name = entry.unwrap().file_name().to_string_lossy().into_owned();
        if name.ends_with(".schema.json") {
            actual.insert(name);
        }
    }
    let actual_refs: BTreeSet<&str> = actual.iter().map(String::as_str).collect();
    assert_eq!(actual_refs, expected);

    let manifest_schema = load_v2("manifest.schema.json");
    assert_eq!(manifest_schema["properties"]["format_version"]["const"], 2);

    let practice_v2_schema = load_v2("practice.schema.json");
    assert_object_schema_matches_value(
        &practice_v2_schema,
        &serde_json::to_value(PracticeFile {
            name: "Summit Dental".into(),
            timezone: "America/Denver".into(),
            buildings: vec![BuildingRow {
                source_id: "b1".into(),
                street: "100 Main St".into(),
                city: "Denver".into(),
                region: "CO".into(),
                postal_code: "80202".into(),
                timezone: "America/Denver".into(),
            }],
            offices: vec![OfficeRow {
                source_id: "o1".into(),
                building_source_id: "b1".into(),
                name: "Main".into(),
                default_fee_schedule_source_id: Some("fs1".into()),
            }],
            default_fee_schedule_source_id: Some("fs1".into()),
        })
        .unwrap(),
        "v2/practice.schema.json",
    );

    let fee_sched_schema = load_v2("fee_schedules.schema.json");
    assert_object_schema_matches_value(
        &fee_sched_schema,
        &serde_json::to_value(FeeScheduleRow {
            source_id: "fs1".into(),
            name: "Office Fees".into(),
            hidden: false,
        })
        .unwrap(),
        "fee_schedules.schema.json",
    );

    let fee_schema = load_v2("fees.schema.json");
    assert_object_schema_matches_value(
        &fee_schema,
        &serde_json::to_value(FeeRow {
            fee_schedule_source_id: "fs1".into(),
            code: "D0150".into(),
            office_source_id: Some("o1".into()),
            provider_source_id: Some("pr1".into()),
            effective_from: "2026-01-01".into(),
            amount_cents: Some(8500),
        })
        .unwrap(),
        "fees.schema.json",
    );

    let prov_v2_schema = load_v2("providers.schema.json");
    assert_object_schema_matches_value(
        &prov_v2_schema,
        &serde_json::to_value(ProviderRow {
            source_id: "pr1".into(),
            name: "Dr. Jane".into(),
            role: Some("dentist".into()),
            offices: vec![],
            terminated_on: None,
            hidden: false,
            fee_schedule_source_id: Some("fs1".into()),
        })
        .unwrap(),
        "v2/providers.schema.json",
    );

    let pat_v2_schema = load_v2("patients.schema.json");
    assert_object_schema_matches_value(
        &pat_v2_schema,
        &serde_json::to_value(PatientRow {
            source_id: "pat1".into(),
            first_name: "Ada".into(),
            last_name: "Lovelace".into(),
            preferred_name: None,
            birth_date: None,
            sex: None,
            language: None,
            home_office_source_id: "o1".into(),
            provider_of_record_source_id: None,
            chart_number: None,
            fee_schedule_override_source_id: Some("fs1".into()),
            additional_external_ids: vec![],
        })
        .unwrap(),
        "v2/patients.schema.json",
    );

    let carrier_schema = load_v2("insurance_carriers.schema.json");
    assert_object_schema_matches_value(
        &carrier_schema,
        &serde_json::to_value(InsuranceCarrierRow {
            source_id: "c1".into(),
            name: "Alpine Dental Benefits".into(),
        })
        .unwrap(),
        "insurance_carriers.schema.json",
    );

    let plan_schema = load_v2("insurance_plans.schema.json");
    assert_object_schema_matches_value(
        &plan_schema,
        &serde_json::to_value(InsurancePlanRow {
            source_id: "pl1".into(),
            carrier_source_id: "c1".into(),
            name: "Alpine PPO Gold".into(),
            deductible_kind: "amount".into(),
            deductible_cents: Some(5000),
            coinsurance_kind: "percent".into(),
            coinsurance_percent: Some(80),
            annual_max_kind: "amount".into(),
            annual_max_cents: Some(150000),
            family_annual_max_cents: Some(300000),
            benefit_year_start_month: 1,
            is_medicaid: false,
            plan_kind: "ppo".into(),
            monthly_capitation_cents: None,
            fee_schedule_source_id: Some("fs1".into()),
            allowed_fee_schedule_source_id: Some("fs2".into()),
            frequency_limits: vec![PlanFrequencyLimitRow {
                category: "prophy".into(),
                max_count: 2,
                window_months: 12,
                same_tooth: false,
            }],
            category_coinsurance: vec![PlanCategoryCoinsuranceRow {
                category: "preventive".into(),
                coinsurance_percent: 100,
                deductible_applies: false,
            }],
        })
        .unwrap(),
        "insurance_plans.schema.json",
    );

    let code_v2_schema = load_v2("procedure_codes.schema.json");
    assert_object_schema_matches_value(
        &code_v2_schema,
        &serde_json::to_value(ProcedureCodeRow {
            code: "D0150".into(),
            chart_effect: None,
            description: "Comprehensive exam".into(),
            coverage_category: Some("diagnostic".into()),
        })
        .unwrap(),
        "v2/procedure_codes.schema.json",
    );

    let cov_schema = load_v2("patient_coverages.schema.json");
    assert_object_schema_matches_value(
        &cov_schema,
        &serde_json::to_value(PatientCoverageRow {
            source_id: "cov1".into(),
            patient_source_id: "p1".into(),
            insurance_plan_source_id: "pl1".into(),
            subscriber_patient_source_id: "p1".into(),
            subscriber_relationship: "self".into(),
            member_id: Some("MEM-001".into()),
            group_number: Some("GRP-100".into()),
            ordinal: "primary".into(),
            effective_from: "2026-01-01".into(),
            effective_to: None,
            accumulator_adjustments: vec![BenefitAccumulatorAdjustmentRow {
                scope: "patient".into(),
                benefit_year_start: "2026-01-01".into(),
                used_cents: 25000,
                source: "legacy_migration".into(),
                note: Some("Prior year-to-date".into()),
            }],
        })
        .unwrap(),
        "patient_coverages.schema.json",
    );

    let hll_schema = load_v2("historical_ledger_lines.schema.json");
    assert_object_schema_matches_value(
        &hll_schema,
        &serde_json::to_value(HistoricalLedgerLineRow {
            source_id: "hl1".into(),
            patient_source_id: "p1".into(),
            occurred_on: "2026-10-15".into(),
            debit_cents: 12500,
            credit_cents: 0,
            kind: Some("charge".into()),
            provider_source_id: Some("prov1".into()),
        })
        .unwrap(),
        "historical_ledger_lines.schema.json",
    );

    let tp_schema = load_v2("treatment_plans.schema.json");
    assert_object_schema_matches_value(
        &tp_schema,
        &serde_json::to_value(TreatmentPlanRow {
            source_id: "tp1".into(),
            patient_source_id: "p1".into(),
            label: "Active plan".into(),
            presented_on: Some("2026-10-15".into()),
            items: vec![TreatmentPlanItemRow {
                source_id: "tpi1".into(),
                code: "X2000".into(),
                phase: 1,
                tooth: Some("14".into()),
                surfaces: Some("MO".into()),
                status: "accepted".into(),
                presented_on: Some("2026-10-15".into()),
                material: Some("composite".into()),
                alloy: None,
                appointment_source_id: Some("a1".into()),
            }],
        })
        .unwrap(),
        "treatment_plans.schema.json",
    );
    let tp_item_val = serde_json::to_value(TreatmentPlanItemRow {
        source_id: "tpi1".into(),
        code: "X2000".into(),
        phase: 1,
        tooth: Some("14".into()),
        surfaces: Some("MO".into()),
        status: "accepted".into(),
        presented_on: Some("2026-10-15".into()),
        material: Some("composite".into()),
        alloy: None,
        appointment_source_id: Some("a1".into()),
    })
    .unwrap();
    assert_object_schema_matches_value(
        &tp_schema["properties"]["items"]["items"],
        &tp_item_val,
        "treatment_plans.items[]",
    );
    let proc_v2_schema = load_v2("completed_procedures.schema.json");
    assert_object_schema_matches_value(
        &proc_v2_schema,
        &serde_json::to_value(CompletedProcedureRow {
            source_id: "pr1".into(),
            patient_source_id: "p1".into(),
            office_source_id: "o1".into(),
            provider_source_id: "prov1".into(),
            code: "D2392".into(),
            service_date: "2026-09-10".into(),
            tooth: Some("14".into()),
            surfaces: Some("MO".into()),
            material: Some("composite".into()),
            alloy: None,
            appointment_source_id: Some("a1".into()),
            fee_cents: Some(15000),
        })
        .unwrap(),
        "v2/completed_procedures.schema.json",
    );

    let note_schema = load_v2("clinical_notes.schema.json");
    assert_object_schema_matches_value(
        &note_schema,
        &serde_json::to_value(ClinicalNoteRow {
            source_id: "n1".into(),
            patient_source_id: "p1".into(),
            authored_at: Some("2026-09-10T15:30:00Z".into()),
            author_name: Some("Dr. Rivera".into()),
            kind: "progress".into(),
            body: "Patient tolerated procedure well.".into(),
            signed: true,
        })
        .unwrap(),
        "clinical_notes.schema.json",
    );

    let perio_schema = load_v2("perio_exams.schema.json");
    assert_object_schema_matches_value(
        &perio_schema,
        &serde_json::to_value(PerioExamRow {
            source_id: "pe1".into(),
            patient_source_id: "p1".into(),
            exam_on: "2026-05-01".into(),
            finished: true,
            readings: vec![PerioReadingRow {
                tooth: 14,
                site: "MB".into(),
                depth_mm: Some(4),
                recession_mm: Some(1),
                bleeding: Some(true),
                suppuration: Some(false),
                mobility: Some(0),
                furcation: None,
                mgj_mm: Some(4),
            }],
        })
        .unwrap(),
        "perio_exams.schema.json",
    );

    let doc_schema = load_v2("documents.schema.json");
    assert_object_schema_matches_value(
        &doc_schema,
        &serde_json::to_value(DocumentRow {
            source_id: "d1".into(),
            patient_source_id: "p1".into(),
            kind: "radiograph".into(),
            media_type: "image/jpeg".into(),
            relative_path: "imported/p1/bw1.jpg".into(),
            checksum: "a".repeat(64),
            acquired_on: Some("2026-05-01".into()),
            teeth: vec!["14".into()],
            provider_source_id: None,
            procedure_source_id: None,
            legacy_reference: None,
        })
        .unwrap(),
        "documents.schema.json",
    );

    let rec_schema = load_v2("reconciliation_totals.schema.json");
    assert_object_schema_matches_value(
        &rec_schema,
        &serde_json::to_value(ReconciliationTotalsFile {
            positive_ar_cents: 10000,
            patient_credit_cents: 2500,
            net_ar_cents: 7500,
            open_claim_billed_cents: 5000,
            counts: ReconciliationCounts {
                active_patients: 2,
                responsible_parties: 1,
                active_coverages: 1,
                future_scheduled_appointments: 1,
                open_claims: 1,
                active_treatment_plans: 1,
                perio_exams: 1,
                documents: 1,
            },
            account_balances: vec![ExpectedAccountBalance {
                patient_source_id: "p1".into(),
                balance_cents: 10000,
            }],
            accounted_exceptions: BTreeMap::from([("patient".into(), 1)]),
        })
        .unwrap(),
        "reconciliation_totals.schema.json",
    );
}

#[test]
fn v1_manifest_rejects_v2_insurance_streams() {
    let temp = dir("v1_rejects_v2");
    let bundle_dir = temp.join("bundle");
    let db_path = temp.join("office.sqlite");

    let mut builder = BundleBuilder::minimal();
    builder.push_rows(
        INSURANCE_CARRIERS_FILE,
        &[InsuranceCarrierRow {
            source_id: "c1".into(),
            name: "Alpine Dental".into(),
        }],
    );
    builder.write_to(&bundle_dir);

    let err = import_bundle(&bundle_dir, &db_path, test_clock()).unwrap_err();
    assert!(matches!(
        err,
        BundleError::UnknownManifestFile(ref name) if name == INSURANCE_CARRIERS_FILE
    ));
    assert!(!db_path.exists());
}

#[test]
fn v2_bundle_imports_carriers_plans_primary_secondary_coverages_and_reports_exceptions() {
    let temp = dir("v2_insurance");
    let bundle_dir = temp.join("bundle");
    let db_path = temp.join("office.sqlite");

    let mut builder = BundleBuilder::minimal_v2();
    builder.push_rows(
        PATIENTS_FILE,
        &[
            PatientRow {
                source_id: "p1".into(),
                first_name: "Elena".into(),
                last_name: "Vargas".into(),
                preferred_name: None,
                birth_date: Some("1986-03-14".into()),
                sex: Some("F".into()),
                language: Some("en".into()),
                home_office_source_id: "o1".into(),
                provider_of_record_source_id: None,
                chart_number: Some("C-100".into()),
                fee_schedule_override_source_id: None,
                additional_external_ids: vec![],
            },
            PatientRow {
                source_id: "p2".into(),
                first_name: "Mateo".into(),
                last_name: "Vargas".into(),
                preferred_name: None,
                birth_date: Some("2016-07-22".into()),
                sex: Some("M".into()),
                language: Some("en".into()),
                home_office_source_id: "o1".into(),
                provider_of_record_source_id: None,
                chart_number: Some("C-101".into()),
                fee_schedule_override_source_id: None,
                additional_external_ids: vec![],
            },
        ],
    );
    builder.push_rows(
        INSURANCE_CARRIERS_FILE,
        &[
            InsuranceCarrierRow {
                source_id: "c1".into(),
                name: "Alpine Dental Benefits".into(),
            },
            InsuranceCarrierRow {
                source_id: "c1_alias".into(),
                name: "alpine dental benefits".into(),
            },
            InsuranceCarrierRow {
                source_id: "c2".into(),
                name: "Cascade Care DHMO".into(),
            },
            InsuranceCarrierRow {
                source_id: "c1".into(),
                name: "Duplicate Source ID".into(),
            },
        ],
    );
    builder.push_rows(
        INSURANCE_PLANS_FILE,
        &[
            InsurancePlanRow {
                source_id: "pl1".into(),
                carrier_source_id: "c1".into(),
                name: "Alpine PPO Gold".into(),
                deductible_kind: "amount".into(),
                deductible_cents: Some(5000),
                coinsurance_kind: "percent".into(),
                coinsurance_percent: Some(80),
                annual_max_kind: "amount".into(),
                annual_max_cents: Some(150000),
                family_annual_max_cents: Some(300000),
                benefit_year_start_month: 1,
                is_medicaid: false,
                plan_kind: "ppo".into(),
                monthly_capitation_cents: None,
                fee_schedule_source_id: None,
                allowed_fee_schedule_source_id: None,
                frequency_limits: vec![
                    PlanFrequencyLimitRow {
                        category: "prophy".into(),
                        max_count: 2,
                        window_months: 12,
                        same_tooth: false,
                    },
                    PlanFrequencyLimitRow {
                        category: "crown".into(),
                        max_count: 1,
                        window_months: 60,
                        same_tooth: true,
                    },
                    PlanFrequencyLimitRow {
                        category: "prophy".into(),
                        max_count: 3,
                        window_months: 12,
                        same_tooth: false,
                    },
                ],
                category_coinsurance: vec![],
            },
            InsurancePlanRow {
                source_id: "pl2".into(),
                carrier_source_id: "c2".into(),
                name: "Cascade DHMO Basic".into(),
                deductible_kind: "amount".into(),
                deductible_cents: Some(0),
                coinsurance_kind: "percent".into(),
                coinsurance_percent: Some(0),
                annual_max_kind: "unlimited".into(),
                annual_max_cents: None,
                family_annual_max_cents: None,
                benefit_year_start_month: 7,
                is_medicaid: false,
                plan_kind: "dhmo".into(),
                monthly_capitation_cents: Some(1800),
                fee_schedule_source_id: None,
                allowed_fee_schedule_source_id: None,
                frequency_limits: vec![],
                category_coinsurance: vec![],
            },
            InsurancePlanRow {
                source_id: "pl_orphan".into(),
                carrier_source_id: "c_missing".into(),
                name: "Orphan Plan".into(),
                deductible_kind: "unknown".into(),
                deductible_cents: None,
                coinsurance_kind: "unknown".into(),
                coinsurance_percent: None,
                annual_max_kind: "unknown".into(),
                annual_max_cents: None,
                family_annual_max_cents: None,
                benefit_year_start_month: 1,
                is_medicaid: false,
                plan_kind: "ppo".into(),
                monthly_capitation_cents: None,
                fee_schedule_source_id: None,
                allowed_fee_schedule_source_id: None,
                frequency_limits: vec![],
                category_coinsurance: vec![],
            },
        ],
    );
    builder.push_rows(
        PATIENT_COVERAGES_FILE,
        &[
            PatientCoverageRow {
                source_id: "cov1".into(),
                patient_source_id: "p1".into(),
                insurance_plan_source_id: "pl1".into(),
                subscriber_patient_source_id: "p1".into(),
                subscriber_relationship: "self".into(),
                member_id: Some("MEM-100".into()),
                group_number: Some("GRP-A".into()),
                ordinal: "primary".into(),
                effective_from: "2026-01-01".into(),
                effective_to: None,
                accumulator_adjustments: vec![
                    BenefitAccumulatorAdjustmentRow {
                        scope: "patient".into(),
                        benefit_year_start: "2026-01-01".into(),
                        used_cents: 42500,
                        source: "migration_ytd".into(),
                        note: Some("Prior YTD paid".into()),
                    },
                    BenefitAccumulatorAdjustmentRow {
                        scope: "patient".into(),
                        benefit_year_start: "2026-07-01".into(),
                        used_cents: 1000,
                        source: "bad_month".into(),
                        note: None,
                    },
                ],
            },
            PatientCoverageRow {
                source_id: "cov2".into(),
                patient_source_id: "p1".into(),
                insurance_plan_source_id: "pl2".into(),
                subscriber_patient_source_id: "p1".into(),
                subscriber_relationship: "self".into(),
                member_id: Some("DHMO-99".into()),
                group_number: None,
                ordinal: "secondary".into(),
                effective_from: "2026-07-01".into(),
                effective_to: None,
                accumulator_adjustments: vec![],
            },
            PatientCoverageRow {
                source_id: "cov3_dep".into(),
                patient_source_id: "p2".into(),
                insurance_plan_source_id: "pl1".into(),
                subscriber_patient_source_id: "p1".into(),
                subscriber_relationship: "child".into(),
                member_id: Some("MEM-100".into()),
                group_number: Some("GRP-A".into()),
                ordinal: "primary".into(),
                effective_from: "2026-01-01".into(),
                effective_to: None,
                accumulator_adjustments: vec![],
            },
            PatientCoverageRow {
                source_id: "cov_dup_ord".into(),
                patient_source_id: "p1".into(),
                insurance_plan_source_id: "pl2".into(),
                subscriber_patient_source_id: "p1".into(),
                subscriber_relationship: "self".into(),
                member_id: Some("DUP".into()),
                group_number: None,
                ordinal: "primary".into(),
                effective_from: "2026-02-01".into(),
                effective_to: None,
                accumulator_adjustments: vec![],
            },
            PatientCoverageRow {
                source_id: "cov_missing_sub".into(),
                patient_source_id: "p2".into(),
                insurance_plan_source_id: "pl1".into(),
                subscriber_patient_source_id: "p_ghost".into(),
                subscriber_relationship: "child".into(),
                member_id: None,
                group_number: None,
                ordinal: "secondary".into(),
                effective_from: "2026-01-01".into(),
                effective_to: None,
                accumulator_adjustments: vec![],
            },
        ],
    );
    builder.write_to(&bundle_dir);

    let result = import_bundle(&bundle_dir, &db_path, test_clock()).unwrap();
    assert_eq!(result.summary.count(keys::INSURANCE_CARRIERS), 3);
    assert_eq!(result.summary.count(keys::INSURANCE_CARRIERS_SKIPPED), 1);
    assert_eq!(result.summary.count(keys::INSURANCE_PLANS), 2);
    assert_eq!(result.summary.count(keys::INSURANCE_PLANS_SKIPPED), 1);
    assert_eq!(
        result.summary.count(keys::INSURANCE_PLAN_FREQUENCY_LIMITS),
        2
    );
    assert_eq!(result.summary.count(keys::PATIENT_COVERAGES), 3);
    assert_eq!(result.summary.count(keys::PATIENT_COVERAGES_SKIPPED), 2);
    assert_eq!(
        result.summary.count(keys::BENEFIT_ACCUMULATOR_ADJUSTMENTS),
        1
    );

    let db = Db::open_prakari(&db_path, test_clock()).unwrap();
    let carrier_count: i64 = db
        .conn()
        .query_row("SELECT COUNT(*) FROM carrier", [], |row| row.get(0))
        .unwrap();
    assert_eq!(carrier_count, 2);

    let plan_count: i64 = db
        .conn()
        .query_row("SELECT COUNT(*) FROM insurance_plan", [], |row| row.get(0))
        .unwrap();
    assert_eq!(plan_count, 2);

    let (deductible_cents, coinsurance_percent, annual_max_cents, family_max_cents): (
        Option<i64>,
        Option<i64>,
        Option<i64>,
        Option<i64>,
    ) = db
        .conn()
        .query_row(
            "SELECT deductible_cents, coinsurance_percent, annual_max_cents, family_annual_max_cents \
             FROM insurance_plan WHERE name = 'Alpine PPO Gold'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .unwrap();
    assert_eq!(deductible_cents, Some(5000));
    assert_eq!(coinsurance_percent, Some(80));
    assert_eq!(annual_max_cents, Some(150000));
    assert_eq!(family_max_cents, Some(300000));

    let p1_coverages: Vec<(String, String, Option<String>, Option<String>)> = db
        .conn()
        .prepare(
            "SELECT c.ordinal, p.name, c.member_id, c.group_number \
             FROM coverage c \
             JOIN insurance_plan p ON p.id = c.insurance_plan_id \
             JOIN chart ch ON ch.id = c.chart_id \
             JOIN external_identifier ei ON ei.target_id = ch.patient_id \
               AND ei.entity_type = 'patient' AND ei.raw_value = 'p1' \
             ORDER BY c.ordinal",
        )
        .unwrap()
        .query_map([], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(
        p1_coverages,
        vec![
            (
                "primary".into(),
                "Alpine PPO Gold".into(),
                Some("MEM-100".into()),
                Some("GRP-A".into()),
            ),
            (
                "secondary".into(),
                "Cascade DHMO Basic".into(),
                Some("DHMO-99".into()),
                None,
            ),
        ]
    );

    let dep_subscriber_matches_p1: i64 = db
        .conn()
        .query_row(
            "SELECT COUNT(*) FROM coverage c \
             JOIN external_identifier cov_ei ON cov_ei.target_id = c.id \
               AND cov_ei.entity_type = 'coverage' AND cov_ei.raw_value = 'cov3_dep' \
             JOIN patient sub_pat ON sub_pat.person_id = c.subscriber_person_id \
             JOIN external_identifier sub_ei ON sub_ei.target_id = sub_pat.id \
               AND sub_ei.entity_type = 'patient' AND sub_ei.raw_value = 'p1' \
             WHERE c.subscriber_relationship = 'child'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(dep_subscriber_matches_p1, 1);

    let accum_used: i64 = db
        .conn()
        .query_row(
            "SELECT used_cents FROM benefit_accumulator_adjustment",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(accum_used, 42500);

    let tsv = fs::read_to_string(&result.exception_report_path).unwrap();
    assert!(tsv.contains("pl_orphan"));
    assert!(tsv.contains("cov_dup_ord"));
    assert!(tsv.contains("cov_missing_sub"));
    assert!(tsv.contains("bad_month") || tsv.contains("benefit_year_start_month"));
}

#[test]
fn v2_bundle_imports_positive_ar_negative_credit_and_historical_ledger_lines_with_cutover_guard() {
    let temp = dir("v2_ledger");
    let bundle_dir = temp.join("bundle");
    let db_path = temp.join("office.sqlite");

    let mut builder = BundleBuilder::minimal_v2();
    builder.cutoff_on = Some("2026-10-31".into());
    builder.push_rows(
        PATIENTS_FILE,
        &[
            PatientRow {
                source_id: "p_ar".into(),
                first_name: "Nora".into(),
                last_name: "Grant".into(),
                preferred_name: None,
                birth_date: Some("1980-05-01".into()),
                sex: Some("F".into()),
                language: Some("en".into()),
                home_office_source_id: "o1".into(),
                provider_of_record_source_id: None,
                chart_number: Some("L-1".into()),
                fee_schedule_override_source_id: None,
                additional_external_ids: vec![],
            },
            PatientRow {
                source_id: "p_cr".into(),
                first_name: "Owen".into(),
                last_name: "Hayes".into(),
                preferred_name: None,
                birth_date: Some("1982-06-02".into()),
                sex: Some("M".into()),
                language: Some("en".into()),
                home_office_source_id: "o1".into(),
                provider_of_record_source_id: None,
                chart_number: Some("L-2".into()),
                fee_schedule_override_source_id: None,
                additional_external_ids: vec![],
            },
            PatientRow {
                source_id: "p_hist".into(),
                first_name: "Priya".into(),
                last_name: "Kaur".into(),
                preferred_name: None,
                birth_date: Some("1984-07-03".into()),
                sex: Some("F".into()),
                language: Some("en".into()),
                home_office_source_id: "o1".into(),
                provider_of_record_source_id: None,
                chart_number: Some("L-3".into()),
                fee_schedule_override_source_id: None,
                additional_external_ids: vec![],
            },
        ],
    );
    builder.push_rows(
        OPENING_BALANCES_FILE,
        &[
            OpeningBalanceRow {
                source_id: "ob_ar".into(),
                patient_source_id: "p_ar".into(),
                balance_cents: 18550,
            },
            OpeningBalanceRow {
                source_id: "ob_cr".into(),
                patient_source_id: "p_cr".into(),
                balance_cents: -4225,
            },
        ],
    );
    builder.push_rows(
        HISTORICAL_LEDGER_LINES_FILE,
        &[
            HistoricalLedgerLineRow {
                source_id: "hl_1".into(),
                patient_source_id: "p_hist".into(),
                occurred_on: "2026-10-10".into(),
                debit_cents: 30000,
                credit_cents: 0,
                kind: None,
                provider_source_id: None,
            },
            HistoricalLedgerLineRow {
                source_id: "hl_2".into(),
                patient_source_id: "p_hist".into(),
                occurred_on: "2026-10-20".into(),
                debit_cents: 0,
                credit_cents: 12500,
                kind: None,
                provider_source_id: None,
            },
            HistoricalLedgerLineRow {
                source_id: "hl_mix_conflict".into(),
                patient_source_id: "p_ar".into(),
                occurred_on: "2026-10-15".into(),
                debit_cents: 5000,
                credit_cents: 0,
                kind: None,
                provider_source_id: None,
            },
        ],
    );
    builder.write_to(&bundle_dir);

    let result = import_bundle(&bundle_dir, &db_path, test_clock()).unwrap();
    assert_eq!(result.summary.count(keys::OPENING_BALANCES), 2);
    assert_eq!(
        result.summary.count(keys::OPENING_BALANCE_POSITIVE_CENTS),
        18550
    );
    assert_eq!(
        result.summary.count(keys::OPENING_BALANCE_CREDIT_CENTS),
        4225
    );
    assert_eq!(result.summary.count(keys::OPENING_BALANCE_CENTS), 14325);
    assert_eq!(result.summary.count(keys::HISTORICAL_LEDGER_LINES), 2);
    assert_eq!(
        result.summary.count(keys::HISTORICAL_LEDGER_LINES_SKIPPED),
        1
    );
    assert_eq!(
        result.summary.count(keys::HISTORICAL_LEDGER_DEBIT_CENTS),
        30000
    );
    assert_eq!(
        result.summary.count(keys::HISTORICAL_LEDGER_CREDIT_CENTS),
        12500
    );

    let db = Db::open_prakari(&db_path, test_clock()).unwrap();
    let cutover_on: Option<String> = db
        .conn()
        .query_row("SELECT cutover_on FROM practice LIMIT 1", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(cutover_on.as_deref(), Some("2026-11-01"));

    let ar_net: i64 = db
        .conn()
        .query_row(
            "SELECT COALESCE(SUM(jl.debit_cents - jl.credit_cents), 0) \
             FROM journal_line jl JOIN account a ON a.id = jl.account_id \
             WHERE a.role = 'accounts_receivable'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(ar_net, 18550 + 30000 - 12500);

    let credit_net: i64 = db
        .conn()
        .query_row(
            "SELECT COALESCE(SUM(jl.credit_cents - jl.debit_cents), 0) \
             FROM journal_line jl JOIN account a ON a.id = jl.account_id \
             WHERE a.role = 'patient_credit'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(credit_net, 4225);

    let practice_id: String = db
        .conn()
        .query_row("SELECT id FROM practice LIMIT 1", [], |row| row.get(0))
        .unwrap();
    let pre_cutover = db.conn().execute(
        "INSERT INTO journal_entry (id, practice_id, occurred_on, command_id, recorded_at) \
         VALUES ('01PRE000000000000000000001', ?1, '2026-10-31', \
                 (SELECT id FROM command LIMIT 1), '2026-11-03T17:00:00Z')",
        [&practice_id],
    );
    assert!(pre_cutover.is_err());

    let tsv = fs::read_to_string(&result.exception_report_path).unwrap();
    assert!(tsv.contains("hl_mix_conflict"));
}

#[test]
fn v2_bundle_imports_treatment_plans_clinical_notes_perio_exams_and_documents() {
    let temp = dir("v2_clinical_records");
    let bundle_dir = temp.join("bundle");
    let db_path = temp.join("office.sqlite");

    let mut builder = BundleBuilder::minimal_v2();
    builder.push_rows(
        PROCEDURE_CODES_FILE,
        &[
            ProcedureCodeRow {
                code: "X2000".into(),
                chart_effect: Some("restoration".into()),
                description: "Synthetic restoration".into(),
                coverage_category: None,
            },
            ProcedureCodeRow {
                code: "X3000".into(),
                chart_effect: Some("crown".into()),
                description: "Synthetic crown".into(),
                coverage_category: None,
            },
        ],
    );
    builder.push_rows(
        PATIENTS_FILE,
        &[PatientRow {
            source_id: "p1".into(),
            first_name: "Maya".into(),
            last_name: "Lin".into(),
            preferred_name: None,
            birth_date: Some("1989-02-10".into()),
            sex: Some("F".into()),
            language: Some("en".into()),
            home_office_source_id: "o1".into(),
            provider_of_record_source_id: None,
            chart_number: Some("CR-1".into()),
            fee_schedule_override_source_id: None,
            additional_external_ids: vec![],
        }],
    );
    builder.push_rows(
        TREATMENT_PLANS_FILE,
        &[TreatmentPlanRow {
            source_id: "tp1".into(),
            patient_source_id: "p1".into(),
            label: "Active Plan".into(),
            presented_on: Some("2025-11-01".into()),
            items: vec![
                TreatmentPlanItemRow {
                    source_id: "tpi1".into(),
                    code: "X2000".into(),
                    phase: 1,
                    tooth: Some("14".into()),
                    surfaces: Some("MO".into()),
                    status: "accepted".into(),
                    presented_on: Some("2025-11-01".into()),
                    material: Some("composite".into()),
                    alloy: None,
                    appointment_source_id: None,
                },
                TreatmentPlanItemRow {
                    source_id: "tpi2".into(),
                    code: "X3000".into(),
                    phase: 2,
                    tooth: Some("3".into()),
                    surfaces: None,
                    status: "proposed".into(),
                    presented_on: Some("2025-11-01".into()),
                    material: None,
                    alloy: None,
                    appointment_source_id: None,
                },
                TreatmentPlanItemRow {
                    source_id: "tpi_missing_code".into(),
                    code: "X9999".into(),
                    phase: 1,
                    tooth: None,
                    surfaces: None,
                    status: "proposed".into(),
                    presented_on: Some("2025-11-01".into()),
                    material: None,
                    alloy: None,
                    appointment_source_id: None,
                },
            ],
        }],
    );
    builder.push_rows(
        CLINICAL_NOTES_FILE,
        &[ClinicalNoteRow {
            source_id: "note1".into(),
            patient_source_id: "p1".into(),
            authored_at: Some("2026-08-14T16:15:00Z".into()),
            author_name: Some("Dr. Rivera".into()),
            kind: "progress".into(),
            body: "Discussed crown option on #3.".into(),
            signed: true,
        }],
    );
    builder.push_rows(
        PERIO_EXAMS_FILE,
        &[
            PerioExamRow {
                source_id: "pe_2025".into(),
                patient_source_id: "p1".into(),
                exam_on: "2025-11-01".into(),
                finished: true,
                readings: vec![
                    PerioReadingRow {
                        tooth: 14,
                        site: "B".into(),
                        depth_mm: Some(5),
                        recession_mm: Some(1),
                        bleeding: Some(true),
                        suppuration: Some(false),
                        mobility: Some(1),
                        furcation: Some(2),
                        mgj_mm: None,
                    },
                    PerioReadingRow {
                        tooth: 8,
                        site: "B".into(),
                        depth_mm: Some(3),
                        recession_mm: None,
                        bleeding: Some(false),
                        suppuration: None,
                        mobility: None,
                        furcation: Some(1),
                        mgj_mm: None,
                    },
                ],
            },
            PerioExamRow {
                source_id: "pe_2026".into(),
                patient_source_id: "p1".into(),
                exam_on: "2026-05-01".into(),
                finished: true,
                readings: vec![PerioReadingRow {
                    tooth: 14,
                    site: "B".into(),
                    depth_mm: Some(3),
                    recession_mm: Some(1),
                    bleeding: Some(false),
                    suppuration: Some(false),
                    mobility: Some(0),
                    furcation: Some(1),
                    mgj_mm: None,
                }],
            },
        ],
    );
    builder.push_rows(
        DOCUMENTS_FILE,
        &[
            DocumentRow {
                source_id: "doc1".into(),
                patient_source_id: "p1".into(),
                kind: "radiograph".into(),
                media_type: "image/jpeg".into(),
                relative_path: "imported/p1/bw1.jpg".into(),
                checksum: sha256_hex(b"fake-jpg-bytes"),
                acquired_on: Some("2026-05-01".into()),
                teeth: vec!["14".into()],
                provider_source_id: None,
                procedure_source_id: None,
                legacy_reference: None,
            },
            DocumentRow {
                source_id: "doc2_legacy".into(),
                patient_source_id: "p1".into(),
                kind: "other".into(),
                media_type: "application/x-legacy-reference".into(),
                relative_path: "legacy/doc2_legacy/pano.dcm".into(),
                checksum: sha256_hex(b"legacy:doc2_legacy:pano.dcm"),
                acquired_on: Some("2024-03-10".into()),
                teeth: vec![],
                provider_source_id: None,
                procedure_source_id: None,
                legacy_reference: Some("missing-file:pano.dcm".into()),
            },
            DocumentRow {
                source_id: "doc3_dup_path".into(),
                patient_source_id: "p1".into(),
                kind: "photo".into(),
                media_type: "image/jpeg".into(),
                relative_path: "imported/p1/bw1.jpg".into(),
                checksum: sha256_hex(b"other-bytes"),
                acquired_on: None,
                teeth: vec![],
                provider_source_id: None,
                procedure_source_id: None,
                legacy_reference: None,
            },
        ],
    );
    builder.write_to(&bundle_dir);

    let result = import_bundle(&bundle_dir, &db_path, test_clock()).unwrap();
    assert_eq!(result.summary.count(keys::TREATMENT_PLANS), 1);
    assert_eq!(result.summary.count(keys::TREATMENT_PLAN_ITEMS), 2);
    assert_eq!(result.summary.count(keys::TREATMENT_PLAN_ITEMS_SKIPPED), 1);
    assert_eq!(result.summary.count(keys::CLINICAL_NOTES), 1);
    assert_eq!(result.summary.count(keys::PERIO_EXAMS), 2);
    assert_eq!(result.summary.count(keys::PERIO_READINGS), 3);
    assert_eq!(result.summary.count(keys::DOCUMENTS), 2);
    assert_eq!(result.summary.count(keys::DOCUMENTS_SKIPPED), 1);
    assert_eq!(result.summary.count(keys::DOCUMENTS_LEGACY_REFERENCES), 1);

    let db = Db::open_prakari(&db_path, test_clock()).unwrap();
    let item_statuses: Vec<(i64, String)> = db
        .conn()
        .prepare("SELECT phase, status FROM treatment_plan_item ORDER BY phase")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(
        item_statuses,
        vec![(1, "accepted".to_string()), (2, "proposed".to_string())]
    );

    let (note_body, signed_event_id): (String, Option<String>) = db
        .conn()
        .query_row("SELECT body, signed_event_id FROM note LIMIT 1", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .unwrap();
    assert!(note_body.contains("Dr. Rivera"));
    assert!(note_body.contains("Discussed crown option on #3."));
    assert!(signed_event_id.is_some());

    let exams: Vec<(String, String)> = db
        .conn()
        .prepare("SELECT exam_on, status FROM perio_exam ORDER BY exam_on")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(
        exams,
        vec![
            ("2025-11-01".to_string(), "finished".to_string()),
            ("2026-05-01".to_string(), "finished".to_string()),
        ]
    );

    let depths: Vec<(String, i64)> = db
        .conn()
        .prepare(
            "SELECT pe.exam_on, ps.depth_mm \
             FROM perio_site ps JOIN perio_exam pe ON pe.id = ps.perio_exam_id \
             WHERE ps.tooth = 14 AND ps.site = 'B' ORDER BY pe.exam_on",
        )
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    assert_eq!(
        depths,
        vec![("2025-11-01".to_string(), 5), ("2026-05-01".to_string(), 3)]
    );

    let doc_count: i64 = db
        .conn()
        .query_row("SELECT COUNT(*) FROM document", [], |r| r.get(0))
        .unwrap();
    assert_eq!(doc_count, 2);

    let tsv = fs::read_to_string(&result.exception_report_path).unwrap();
    assert!(tsv.contains("tpi_missing_code"));
    assert!(tsv.contains("invalid furcation"));
    assert!(tsv.contains("doc3_dup_path"));
}

#[test]
fn v2_reconciliation_ties_out_exact_cents_and_flags_one_cent_discrepancy() {
    let temp = dir("v2_reconcile");
    let bundle_dir = temp.join("bundle");
    let db_path = temp.join("office.sqlite");

    let mut builder = BundleBuilder::minimal_v2();
    builder.cutoff_on = Some("2026-10-31".into());
    builder.push_rows(
        PATIENTS_FILE,
        &[
            PatientRow {
                source_id: "p1".into(),
                first_name: "Alice".into(),
                last_name: "Tieout".into(),
                preferred_name: None,
                birth_date: Some("1985-01-01".into()),
                sex: Some("F".into()),
                language: Some("en".into()),
                home_office_source_id: "o1".into(),
                provider_of_record_source_id: None,
                chart_number: Some("R-1".into()),
                fee_schedule_override_source_id: None,
                additional_external_ids: vec![],
            },
            PatientRow {
                source_id: "p2".into(),
                first_name: "Bob".into(),
                last_name: "Credit".into(),
                preferred_name: None,
                birth_date: Some("1987-02-02".into()),
                sex: Some("M".into()),
                language: Some("en".into()),
                home_office_source_id: "o1".into(),
                provider_of_record_source_id: None,
                chart_number: Some("R-2".into()),
                fee_schedule_override_source_id: None,
                additional_external_ids: vec![],
            },
        ],
    );
    builder.push_rows(
        OPENING_BALANCES_FILE,
        &[
            OpeningBalanceRow {
                source_id: "ob1".into(),
                patient_source_id: "p1".into(),
                balance_cents: 24575,
            },
            OpeningBalanceRow {
                source_id: "ob2".into(),
                patient_source_id: "p2".into(),
                balance_cents: -5025,
            },
        ],
    );
    builder.push_rows(
        HISTORICAL_CLAIMS_FILE,
        &[HistoricalClaimRow {
            source_id: "cl1".into(),
            patient_source_id: "p1".into(),
            carrier_name: "Alpine Dental".into(),
            service_date: "2026-10-15".into(),
            submitted_on: Some("2026-10-16".into()),
            status: "sent".into(),
            billed_cents: 18000,
            paid_cents: 0,
            patient_cents: 4500,
            note: None,
        }],
    );
    builder.push_rows(
        EXCEPTIONS_FILE,
        &[ImportException {
            category: "deleted_patient".into(),
            source_table: "patient".into(),
            source_id: "p_del".into(),
            reason: "deleted patient excluded before cutover".into(),
        }],
    );
    builder.write_to(&bundle_dir);

    let totals = ReconciliationTotalsFile {
        positive_ar_cents: 24575,
        patient_credit_cents: 5025,
        net_ar_cents: 19550,
        open_claim_billed_cents: 18000,
        counts: ReconciliationCounts {
            active_patients: 2,
            responsible_parties: 0,
            active_coverages: 0,
            future_scheduled_appointments: 0,
            open_claims: 1,
            active_treatment_plans: 0,
            perio_exams: 0,
            documents: 0,
        },
        account_balances: vec![
            ExpectedAccountBalance {
                patient_source_id: "p1".into(),
                balance_cents: 24575,
            },
            ExpectedAccountBalance {
                patient_source_id: "p2".into(),
                balance_cents: -5025,
            },
        ],
        accounted_exceptions: BTreeMap::from([("deleted_patient".into(), 1)]),
    };
    let totals_bytes = serde_json::to_vec_pretty(&totals).unwrap();
    fs::write(bundle_dir.join(RECONCILIATION_TOTALS_FILE), &totals_bytes).unwrap();
    let mut manifest: BundleManifest =
        serde_json::from_str(&fs::read_to_string(bundle_dir.join(MANIFEST_FILE)).unwrap()).unwrap();
    manifest.files.insert(
        RECONCILIATION_TOTALS_FILE.to_string(),
        ManifestFileEntry {
            sha256: sha256_hex(&totals_bytes),
            rows: 1,
        },
    );
    fs::write(
        bundle_dir.join(MANIFEST_FILE),
        serde_json::to_vec_pretty(&manifest).unwrap(),
    )
    .unwrap();

    import_bundle(&bundle_dir, &db_path, test_clock()).unwrap();
    let report = bundle_import::reconcile_bundle(&bundle_dir, &db_path, test_clock()).unwrap();
    assert!(report.passed);
    assert_eq!(report.positive_ar.variance_cents, 0);
    assert_eq!(report.patient_credit.variance_cents, 0);
    assert_eq!(report.net_ar.variance_cents, 0);
    assert_eq!(report.open_claim_billed.variance_cents, 0);
    assert!(report.top_account_discrepancies.is_empty());
    assert_eq!(report.counts["active_patients"].variance, 0);
    assert_eq!(report.counts["open_claims"].variance, 0);
    assert_eq!(report.accounted_exceptions.get("deleted_patient"), Some(&1));

    let (md_path, json_path) =
        bundle_import::write_reconciliation_reports(&db_path, &report).unwrap();
    let md = fs::read_to_string(&md_path).unwrap();
    assert!(md.contains("(PASS)"));
    assert!(md.contains("deleted_patient"));
    let parsed_json: bundle_import::ReconciliationReport =
        serde_json::from_str(&fs::read_to_string(&json_path).unwrap()).unwrap();
    assert_eq!(parsed_json, report);

    let mut off_by_one = totals;
    off_by_one.positive_ar_cents += 1;
    off_by_one.net_ar_cents += 1;
    off_by_one.account_balances[0].balance_cents += 1;
    let off_bytes = serde_json::to_vec_pretty(&off_by_one).unwrap();
    fs::write(bundle_dir.join(RECONCILIATION_TOTALS_FILE), &off_bytes).unwrap();
    manifest.files.insert(
        RECONCILIATION_TOTALS_FILE.to_string(),
        ManifestFileEntry {
            sha256: sha256_hex(&off_bytes),
            rows: 1,
        },
    );
    fs::write(
        bundle_dir.join(MANIFEST_FILE),
        serde_json::to_vec_pretty(&manifest).unwrap(),
    )
    .unwrap();

    let failed = bundle_import::reconcile_bundle(&bundle_dir, &db_path, test_clock()).unwrap();
    assert!(!failed.passed);
    assert_eq!(failed.positive_ar.variance_cents, -1);
    assert_eq!(failed.net_ar.variance_cents, -1);
    assert_eq!(failed.top_account_discrepancies.len(), 1);
    assert_eq!(failed.top_account_discrepancies[0].patient_source_id, "p1");
    assert_eq!(failed.top_account_discrepancies[0].variance_cents, -1);
    let failed_md = bundle_import::format_reconciliation_markdown(&failed);
    assert!(failed_md.contains("(FAIL)"));
    assert!(failed_md.contains("`p1`"));
}

#[test]
fn v2_bundle_accepts_primary_tooth_s_and_supernumerary_designations() {
    let temp = dir("v2_primary_tooth_s");
    let bundle_dir = temp.join("bundle");
    let db_path = temp.join("office.sqlite");

    let mut builder = BundleBuilder::minimal_v2();
    builder.push_rows(
        PROVIDERS_FILE,
        &[ProviderRow {
            source_id: "pr1".into(),
            name: "Dr. Rivera".into(),
            role: Some("dentist".into()),
            hidden: false,
            terminated_on: None,
            fee_schedule_source_id: None,
            offices: vec![ProviderOfficeMembership {
                office_source_id: "o1".into(),
                effective_from: "2020-01-01".into(),
                effective_to: None,
            }],
        }],
    );
    builder.push_rows(
        PROCEDURE_CODES_FILE,
        &[ProcedureCodeRow {
            code: "D2391".into(),
            chart_effect: Some("restoration".into()),
            description: "Resin composite - one surface, posterior".into(),
            coverage_category: None,
        }],
    );
    builder.push_rows(
        PATIENTS_FILE,
        &[PatientRow {
            source_id: "pat1".into(),
            first_name: "Sam".into(),
            last_name: "Patel".into(),
            preferred_name: None,
            birth_date: Some("2018-06-15".into()),
            sex: Some("M".into()),
            language: Some("en".into()),
            home_office_source_id: "o1".into(),
            provider_of_record_source_id: None,
            chart_number: Some("CH-S".into()),
            fee_schedule_override_source_id: None,
            additional_external_ids: vec![],
        }],
    );
    builder.push_rows(
        COMPLETED_PROCEDURES_FILE,
        &[
            CompletedProcedureRow {
                source_id: "proc_primary_s".into(),
                patient_source_id: "pat1".into(),
                office_source_id: "o1".into(),
                provider_source_id: "pr1".into(),
                code: "D2391".into(),
                service_date: "2025-02-10".into(),
                tooth: Some("S".into()),
                surfaces: Some("O".into()),
                material: Some("composite".into()),
                alloy: None,
                appointment_source_id: None,
                fee_cents: None,
            },
            CompletedProcedureRow {
                source_id: "proc_super_ss".into(),
                patient_source_id: "pat1".into(),
                office_source_id: "o1".into(),
                provider_source_id: "pr1".into(),
                code: "D2391".into(),
                service_date: "2025-02-11".into(),
                tooth: Some("SS".into()),
                surfaces: Some("O".into()),
                material: None,
                alloy: None,
                appointment_source_id: None,
                fee_cents: None,
            },
            CompletedProcedureRow {
                source_id: "proc_super_1s".into(),
                patient_source_id: "pat1".into(),
                office_source_id: "o1".into(),
                provider_source_id: "pr1".into(),
                code: "D2391".into(),
                service_date: "2025-02-12".into(),
                tooth: Some("1S".into()),
                surfaces: None,
                material: None,
                alloy: None,
                appointment_source_id: None,
                fee_cents: None,
            },
            CompletedProcedureRow {
                source_id: "proc_invalid_z".into(),
                patient_source_id: "pat1".into(),
                office_source_id: "o1".into(),
                provider_source_id: "pr1".into(),
                code: "D2391".into(),
                service_date: "2025-02-13".into(),
                tooth: Some("Z".into()),
                surfaces: None,
                material: None,
                alloy: None,
                appointment_source_id: None,
                fee_cents: None,
            },
        ],
    );
    builder.push_rows(
        TREATMENT_PLANS_FILE,
        &[TreatmentPlanRow {
            source_id: "tp_s".into(),
            patient_source_id: "pat1".into(),
            label: "Primary Plan".into(),
            presented_on: Some("2026-10-15".into()),
            items: vec![TreatmentPlanItemRow {
                source_id: "tpi_primary_s".into(),
                code: "D2391".into(),
                phase: 1,
                tooth: Some("S".into()),
                surfaces: Some("O".into()),
                status: "proposed".into(),
                presented_on: Some("2026-10-15".into()),
                material: None,
                alloy: None,
                appointment_source_id: None,
            }],
        }],
    );
    builder.write_to(&bundle_dir);

    let report = import_bundle(&bundle_dir, &db_path, test_clock()).unwrap();
    assert_eq!(report.summary.count(keys::PROCEDURES), 3);
    assert_eq!(report.summary.count(keys::PROCEDURES_SKIPPED), 1);
    assert_eq!(report.summary.count(keys::TREATMENT_PLAN_ITEMS), 1);
    assert!(
        report
            .exceptions
            .iter()
            .any(|e| e.source_id == "proc_invalid_z" && e.reason.contains("invalid tooth")),
        "invalid tooth Z should still be rejected: {:?}",
        report.exceptions
    );
    assert!(
        !report
            .exceptions
            .iter()
            .any(|e| e.source_id == "proc_primary_s" || e.source_id == "tpi_primary_s"),
        "primary tooth S must not produce exceptions: {:?}",
        report.exceptions
    );
}

#[test]
fn bundle_import_normalizes_legacy_sex_codes_and_patient_audit_labels_them_cleanly() {
    use prakari::patients::{self, PersonDetails, Sex};
    use prakari::reports::model::Cell;

    let tmp = dir("sex_normalization");
    let bundle_dir = tmp.join("bundle");
    let db_path = tmp.join("imported.sqlite");

    let mut builder = BundleBuilder::minimal();
    let cases: &[(&str, &str, Option<&str>, Option<&str>)] = &[
        ("pat_f", "Fiona", Some("F"), Some("female")),
        ("pat_m", "Marco", Some("M"), Some("male")),
        ("pat_x", "Alex", Some("X"), Some("other")),
        ("pat_u", "Uma", Some("U"), None),
        ("pat_female", "Claire", Some("female"), Some("female")),
        ("pat_male", "David", Some("male"), Some("male")),
        ("pat_other", "Jordan", Some("other"), Some("other")),
        ("pat_none", "Noelle", None, None),
    ];
    let rows: Vec<PatientRow> = cases
        .iter()
        .map(|(source_id, first_name, sex, _)| PatientRow {
            source_id: (*source_id).to_string(),
            first_name: (*first_name).to_string(),
            last_name: "Test".to_string(),
            preferred_name: None,
            birth_date: Some("1990-01-01".to_string()),
            sex: sex.map(str::to_string),
            language: Some("en".to_string()),
            home_office_source_id: "o1".to_string(),
            provider_of_record_source_id: None,
            chart_number: None,
            fee_schedule_override_source_id: None,
            additional_external_ids: vec![],
        })
        .collect();
    builder.push_rows(PATIENTS_FILE, &rows);
    builder.write_to(&bundle_dir);

    let report = import_bundle(&bundle_dir, &db_path, test_clock()).unwrap();
    assert_eq!(report.summary.count(keys::PATIENTS), cases.len() as i64);

    let db = Db::open_prakari(&db_path, test_clock()).unwrap();
    let mut patient_ids: BTreeMap<&str, String> = BTreeMap::new();
    for &(source_id, _, raw_sex, expected_sex) in cases {
        let (patient_id, stored_sex): (String, Option<String>) = db
            .conn()
            .query_row(
                "SELECT p.id, pe.sex \
                 FROM external_identifier ei \
                 JOIN patient p ON p.id = ei.target_id \
                 JOIN person pe ON pe.id = p.person_id \
                 WHERE ei.entity_type = 'patient' AND ei.raw_value = ?1",
                [source_id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap();
        assert_eq!(
            stored_sex.as_deref(),
            expected_sex,
            "source_id={source_id} raw_sex={raw_sex:?} should normalize to {expected_sex:?}"
        );
        patient_ids.insert(source_id, patient_id);
    }

    // Verify patient_audit labels Before/After sex values cleanly with no raw F/M/X/U fallbacks.
    let auditor = "01JA000000000000000000A001";
    crate::common::insert_user(&db, auditor, "Audit Tester");
    crate::common::create_role(
        &db,
        "role-sex-audit",
        "Sex Audit",
        &[
            Permission::PatientEdit,
            Permission::PatientView,
            Permission::SecurityAuditView,
        ],
    );
    crate::common::assign_role(&db, auditor, "role-sex-audit", None);

    let audit_cases: &[(&str, Option<Sex>, Cell, Cell)] = &[
        (
            "pat_f",
            Some(Sex::Male),
            Cell::Text("Female".to_string()),
            Cell::Text("Male".to_string()),
        ),
        (
            "pat_m",
            Some(Sex::Other),
            Cell::Text("Male".to_string()),
            Cell::Text("Other".to_string()),
        ),
        ("pat_x", None, Cell::Text("Other".to_string()), Cell::Empty),
        (
            "pat_u",
            Some(Sex::Female),
            Cell::Empty,
            Cell::Text("Female".to_string()),
        ),
    ];

    let reader = Reader { user_id: auditor };
    for (idx, (source_id, next_sex, expected_before, expected_after)) in
        audit_cases.iter().enumerate()
    {
        let patient_id = &patient_ids[source_id];
        let key = format!("sex-edit-{idx}");
        patients::set_person_details(
            &db,
            &crate::common::request_by(auditor, &key, &key),
            &PersonDetails {
                patient_id,
                preferred_name: None,
                sex: *next_sex,
                language: Some("en"),
                interpreter_needed: false,
            },
        )
        .unwrap();

        let audit_report = catalog::run_report(
            &db,
            &reader,
            "patient_audit",
            &ReportRequest {
                patient_id: Some(patient_id.clone()),
                ..ReportRequest::default()
            },
        )
        .unwrap();

        let field_idx = audit_report
            .columns
            .iter()
            .position(|c| c.key == "field")
            .unwrap();
        let before_idx = audit_report
            .columns
            .iter()
            .position(|c| c.key == "before")
            .unwrap();
        let after_idx = audit_report
            .columns
            .iter()
            .position(|c| c.key == "after")
            .unwrap();

        let sex_row = audit_report
            .rows
            .iter()
            .find(|r| r.cells[field_idx] == Cell::Text("Sex".to_string()))
            .unwrap_or_else(|| panic!("expected Sex audit row for {source_id}"));
        assert_eq!(
            &sex_row.cells[before_idx], expected_before,
            "before label mismatch for {source_id}"
        );
        assert_eq!(
            &sex_row.cells[after_idx], expected_after,
            "after label mismatch for {source_id}"
        );
    }
}

#[test]
fn bundle_import_normalizes_working_hours_times_and_day_book_loads_cleanly() {
    let tmp = dir("working_hours_day_book");
    let bundle_dir = tmp.join("bundle");
    let db_path = tmp.join("imported.sqlite");

    let mut builder = BundleBuilder::minimal();
    builder.push_rows(
        PROVIDERS_FILE,
        &[ProviderRow {
            source_id: "p1".into(),
            name: "Dr. Jane".into(),
            role: Some("dentist".into()),
            offices: vec![ProviderOfficeMembership {
                office_source_id: "o1".into(),
                effective_from: "2020-01-01".into(),
                effective_to: None,
            }],
            terminated_on: None,
            hidden: false,
            fee_schedule_source_id: None,
        }],
    );
    builder.push_rows(
        OPERATORIES_FILE,
        &[OperatoryRow {
            source_id: "op1".into(),
            office_source_id: "o1".into(),
            name: "Op 1".into(),
            kind: "chair".into(),
            terminated_on: None,
            hidden: false,
        }],
    );
    builder.push_rows(
        AVAILABILITY_RULES_FILE,
        &[
            AvailabilityRuleRow {
                kind: "working_hours".into(),
                office_source_id: "o1".into(),
                provider_source_id: None,
                operatory_source_id: None,
                weekday: Some(1),
                date: None,
                effective_from: Some("2026-01-01".into()),
                effective_to: None,
                repeat_weeks: Some(1),
                start_local: "08:00:00".into(),
                end_local: "17:00:00".into(),
            },
            AvailabilityRuleRow {
                kind: "working_hours".into(),
                office_source_id: "o1".into(),
                provider_source_id: Some("p1".into()),
                operatory_source_id: None,
                weekday: Some(1),
                date: None,
                effective_from: Some("2026-01-01".into()),
                effective_to: None,
                repeat_weeks: Some(1),
                start_local: "08:30:45".into(),
                end_local: "16:45:15".into(),
            },
            AvailabilityRuleRow {
                kind: "working_hours".into(),
                office_source_id: "o1".into(),
                provider_source_id: None,
                operatory_source_id: Some("op1".into()),
                weekday: Some(1),
                date: None,
                effective_from: Some("2026-01-01".into()),
                effective_to: None,
                repeat_weeks: Some(1),
                start_local: "08:00:00".into(),
                end_local: "08:00:30".into(),
            },
        ],
    );
    builder.write_to(&bundle_dir);

    let report = import_bundle(&bundle_dir, &db_path, test_clock()).unwrap();
    assert_eq!(report.summary.count(keys::AVAILABILITY_SKIPPED), 1);
    assert!(
        report
            .exceptions
            .iter()
            .any(|e| e.category == "availability" && e.reason.contains("minute precision")),
        "expected sub-minute working_hours exception, got {:?}",
        report.exceptions
    );

    let db = Db::open_prakari(&db_path, test_clock()).unwrap();
    let stored_times: Vec<(Option<String>, String, String)> = {
        let mut stmt = db
            .conn()
            .prepare("SELECT provider_id, start_time, end_time FROM availability_rule ORDER BY id")
            .unwrap();
        stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap()
    };
    assert_eq!(stored_times.len(), 2);
    assert_eq!(stored_times[0].0, None);
    assert_eq!(stored_times[0].1, "08:00");
    assert_eq!(stored_times[0].2, "17:00");
    assert!(stored_times[1].0.is_some());
    assert_eq!(stored_times[1].1, "08:30");
    assert_eq!(stored_times[1].2, "16:45");

    let office_id: String = db
        .conn()
        .query_row("SELECT id FROM office LIMIT 1", [], |row| row.get(0))
        .unwrap();
    let viewer = "01JA000000000000000000V001";
    crate::common::insert_user(&db, viewer, "Schedule Viewer");
    crate::common::create_role(&db, "role-sched-view", "Sched View", &[Permission::ScheduleView]);
    crate::common::assign_role(&db, viewer, "role-sched-view", None);

    let monday = chrono::NaiveDate::from_ymd_opt(2026, 11, 2).unwrap();
    let book = prakari::day_book::day_book(&db, &Reader { user_id: viewer }, &office_id, monday)
        .expect("day_book should load imported availability_rule rows");
    let open = book.open_hours.expect("Monday should have open_hours");
    assert_eq!(
        open.opens_local,
        monday.and_hms_opt(8, 0, 0).unwrap()
    );
    assert_eq!(
        open.closes_local,
        monday.and_hms_opt(17, 0, 0).unwrap()
    );
}

#[test]
fn v2_bundle_attaches_planned_and_completed_items_to_appointments_for_day_book() {
    let tmp = dir("appt_items_day_book");
    let bundle_dir = tmp.join("bundle");
    let db_path = tmp.join("imported.sqlite");

    let mut builder = BundleBuilder::minimal_v2();
    builder.push_rows(
        PROCEDURE_CODES_FILE,
        &[
            ProcedureCodeRow {
                code: "D2391".into(),
                chart_effect: Some("restoration".into()),
                description: "Resin-based composite - one surface, posterior".into(),
                coverage_category: None,
            },
            ProcedureCodeRow {
                code: "D1110".into(),
                chart_effect: None,
                description: "Prophylaxis - adult".into(),
                coverage_category: None,
            },
        ],
    );
    builder.push_rows(
        PROVIDERS_FILE,
        &[ProviderRow {
            source_id: "pr1".into(),
            name: "Dr. Jane".into(),
            role: Some("dentist".into()),
            offices: vec![ProviderOfficeMembership {
                office_source_id: "o1".into(),
                effective_from: "2020-01-01".into(),
                effective_to: None,
            }],
            terminated_on: None,
            hidden: false,
            fee_schedule_source_id: None,
        }],
    );
    builder.push_rows(
        OPERATORIES_FILE,
        &[OperatoryRow {
            source_id: "op1".into(),
            office_source_id: "o1".into(),
            name: "Op 1".into(),
            kind: "chair".into(),
            terminated_on: None,
            hidden: false,
        }],
    );
    builder.push_rows(
        PATIENTS_FILE,
        &[
            PatientRow {
                source_id: "pat1".into(),
                first_name: "Ada".into(),
                last_name: "Lovelace".into(),
                preferred_name: None,
                birth_date: Some("1985-12-10".into()),
                sex: Some("female".into()),
                language: Some("en".into()),
                home_office_source_id: "o1".into(),
                provider_of_record_source_id: Some("pr1".into()),
                chart_number: None,
                fee_schedule_override_source_id: None,
                additional_external_ids: vec![],
            },
            PatientRow {
                source_id: "pat2".into(),
                first_name: "Grace".into(),
                last_name: "Hopper".into(),
                preferred_name: None,
                birth_date: Some("1980-12-09".into()),
                sex: Some("female".into()),
                language: Some("en".into()),
                home_office_source_id: "o1".into(),
                provider_of_record_source_id: Some("pr1".into()),
                chart_number: None,
                fee_schedule_override_source_id: None,
                additional_external_ids: vec![],
            },
        ],
    );
    builder.push_rows(
        APPOINTMENTS_FILE,
        &[
            AppointmentRow {
                source_id: "a1".into(),
                patient_source_id: "pat1".into(),
                office_source_id: "o1".into(),
                operatory_source_id: Some("op1".into()),
                appointment_type_source_id: None,
                starts_local: "2026-11-02T09:00:00".into(),
                duration_minutes: 60,
                status: "scheduled".into(),
                confirmation: "unconfirmed".into(),
                flow: "none".into(),
                provider_segments: vec![ProviderSegmentRow {
                    role: "dentist".into(),
                    provider_source_id: "pr1".into(),
                    offset_minutes: 0,
                    duration_minutes: 60,
                }],
                events: vec![AppointmentEventRow {
                    event_type: "booked".into(),
                    occurred_at: "2026-10-30T15:00:00Z".into(),
                }],
            },
            AppointmentRow {
                source_id: "a2".into(),
                patient_source_id: "pat2".into(),
                office_source_id: "o1".into(),
                operatory_source_id: Some("op1".into()),
                appointment_type_source_id: None,
                starts_local: "2026-10-15T10:00:00".into(),
                duration_minutes: 60,
                status: "completed".into(),
                confirmation: "confirmed".into(),
                flow: "checked out".into(),
                provider_segments: vec![ProviderSegmentRow {
                    role: "dentist".into(),
                    provider_source_id: "pr1".into(),
                    offset_minutes: 0,
                    duration_minutes: 60,
                }],
                events: vec![
                    AppointmentEventRow {
                        event_type: "booked".into(),
                        occurred_at: "2026-10-10T15:00:00Z".into(),
                    },
                    AppointmentEventRow {
                        event_type: "confirmed".into(),
                        occurred_at: "2026-10-14T15:00:00Z".into(),
                    },
                    AppointmentEventRow {
                        event_type: "arrived".into(),
                        occurred_at: "2026-10-15T15:55:00Z".into(),
                    },
                    AppointmentEventRow {
                        event_type: "seated".into(),
                        occurred_at: "2026-10-15T16:00:00Z".into(),
                    },
                    AppointmentEventRow {
                        event_type: "checked out".into(),
                        occurred_at: "2026-10-15T17:00:00Z".into(),
                    },
                ],
            },
        ],
    );
    builder.push_rows(
        COMPLETED_PROCEDURES_FILE,
        &[
            CompletedProcedureRow {
                source_id: "proc_ok".into(),
                patient_source_id: "pat2".into(),
                office_source_id: "o1".into(),
                provider_source_id: "pr1".into(),
                code: "D1110".into(),
                service_date: "2026-10-15".into(),
                tooth: None,
                surfaces: None,
                material: None,
                alloy: None,
                appointment_source_id: Some("a2".into()),
                fee_cents: None,
            },
            CompletedProcedureRow {
                source_id: "proc_other_patient".into(),
                patient_source_id: "pat2".into(),
                office_source_id: "o1".into(),
                provider_source_id: "pr1".into(),
                code: "D1110".into(),
                service_date: "2026-10-15".into(),
                tooth: None,
                surfaces: None,
                material: None,
                alloy: None,
                appointment_source_id: Some("a1".into()),
                fee_cents: None,
            },
        ],
    );
    builder.push_rows(
        TREATMENT_PLANS_FILE,
        &[TreatmentPlanRow {
            source_id: "tp1".into(),
            patient_source_id: "pat1".into(),
            label: "Restorative Plan".into(),
            presented_on: Some("2026-10-15".into()),
            items: vec![
                TreatmentPlanItemRow {
                    source_id: "tpi1".into(),
                    code: "D2391".into(),
                    phase: 1,
                    tooth: Some("14".into()),
                    surfaces: Some("O".into()),
                    status: "proposed".into(),
                    presented_on: Some("2026-10-15".into()),
                    material: None,
                    alloy: None,
                    appointment_source_id: Some("a1".into()),
                },
                TreatmentPlanItemRow {
                    source_id: "tpi_missing_appt".into(),
                    code: "D1110".into(),
                    phase: 1,
                    tooth: None,
                    surfaces: None,
                    status: "proposed".into(),
                    presented_on: Some("2026-10-15".into()),
                    material: None,
                    alloy: None,
                    appointment_source_id: Some("missing_appt".into()),
                },
            ],
        }],
    );
    builder.write_to(&bundle_dir);

    let report = import_bundle(&bundle_dir, &db_path, test_clock()).unwrap();
    assert_eq!(report.summary.count(keys::APPOINTMENT_ITEMS), 2);
    assert!(
        report
            .exceptions
            .iter()
            .any(|e| e.source_id == "proc_other_patient" && e.reason.contains("another patient")),
        "expected cross-patient warning, got {:?}",
        report.exceptions
    );
    assert!(
        report
            .exceptions
            .iter()
            .any(|e| e.source_id == "tpi_missing_appt" && e.reason.contains("unmapped appointment_source_id")),
        "expected unmapped appointment warning, got {:?}",
        report.exceptions
    );

    let db = Db::open_prakari(&db_path, test_clock()).unwrap();
    let office_id: String = db
        .conn()
        .query_row("SELECT id FROM office LIMIT 1", [], |row| row.get(0))
        .unwrap();
    let viewer = "01JA000000000000000000V002";
    crate::common::insert_user(&db, viewer, "Schedule Viewer");
    crate::common::create_role(
        &db,
        "role-sched-view-items",
        "Sched View Items",
        &[Permission::ScheduleView, Permission::PatientView],
    );
    crate::common::assign_role(&db, viewer, "role-sched-view-items", None);

    let scheduled_day = chrono::NaiveDate::from_ymd_opt(2026, 11, 2).unwrap();
    let scheduled_book =
        prakari::day_book::day_book(&db, &Reader { user_id: viewer }, &office_id, scheduled_day)
            .unwrap();
    assert_eq!(scheduled_book.appointments.len(), 1);
    assert_eq!(scheduled_book.appointments[0].items.len(), 1);
    assert_eq!(scheduled_book.appointments[0].items[0].code, "D2391");
    assert_eq!(
        scheduled_book.appointments[0].items[0].target.as_deref(),
        Some("14")
    );

    let completed_day = chrono::NaiveDate::from_ymd_opt(2026, 10, 15).unwrap();
    let completed_book =
        prakari::day_book::day_book(&db, &Reader { user_id: viewer }, &office_id, completed_day)
            .unwrap();
    assert_eq!(completed_book.appointments.len(), 1);
    assert_eq!(completed_book.appointments[0].items.len(), 1);
    assert_eq!(completed_book.appointments[0].items[0].code, "D1110");
}

#[test]
fn v2_bundle_imports_fee_schedules_fees_and_populates_day_book_fees() {
    let tmp = dir("v2_fee_schedules_and_fees");
    let bundle_dir = tmp.join("bundle");
    let db_path = tmp.join("prakari.sqlite");

    let mut v1_bad = BundleBuilder::minimal();
    v1_bad.practice.default_fee_schedule_source_id = Some("fs1".into());
    let v1_dir = tmp.join("v1_bad");
    let v1_db = tmp.join("v1_bad.sqlite");
    v1_bad.write_to(&v1_dir);
    let err = import_bundle(&v1_dir, &v1_db, test_clock()).unwrap_err();
    assert!(
        err.to_string().contains("format_version 2"),
        "expected v2 rejection on v1 practice default_fee_schedule_source_id, got: {err}"
    );

    let mut builder = BundleBuilder::minimal_v2();
    builder.practice.default_fee_schedule_source_id = Some("fs_office".into());
    builder.practice.offices[0].default_fee_schedule_source_id = Some("fs_office".into());
    builder.push_rows(
        PROCEDURE_CODES_FILE,
        &[ProcedureCodeRow {
            code: "D2391".into(),
            chart_effect: Some("restoration".into()),
            description: "Resin 1s posterior".into(),
            coverage_category: None,
        }],
    );
    builder.push_rows(
        FEE_SCHEDULES_FILE,
        &[
            FeeScheduleRow {
                source_id: "fs_office".into(),
                name: "Office Fees".into(),
                hidden: false,
            },
            FeeScheduleRow {
                source_id: "fs_allowed".into(),
                name: "Allowed PPO".into(),
                hidden: false,
            },
        ],
    );
    builder.push_rows(
        PROVIDERS_FILE,
        &[ProviderRow {
            source_id: "pr1".into(),
            name: "Dr. Jane".into(),
            role: Some("dentist".into()),
            offices: vec![ProviderOfficeMembership {
                office_source_id: "o1".into(),
                effective_from: "2020-01-01".into(),
                effective_to: None,
            }],
            terminated_on: None,
            hidden: false,
            fee_schedule_source_id: Some("fs_office".into()),
        }],
    );
    builder.push_rows(
        OPERATORIES_FILE,
        &[OperatoryRow {
            source_id: "op1".into(),
            office_source_id: "o1".into(),
            name: "Op 1".into(),
            kind: "chair".into(),
            terminated_on: None,
            hidden: false,
        }],
    );
    builder.push_rows(
        FEES_FILE,
        &[
            FeeRow {
                fee_schedule_source_id: "fs_office".into(),
                code: "D2391".into(),
                office_source_id: None,
                provider_source_id: None,
                effective_from: "1900-01-01".into(),
                amount_cents: Some(19500),
            },
            FeeRow {
                fee_schedule_source_id: "fs_allowed".into(),
                code: "D2391".into(),
                office_source_id: Some("o1".into()),
                provider_source_id: Some("pr1".into()),
                effective_from: "1900-01-01".into(),
                amount_cents: Some(15000),
            },
        ],
    );
    builder.push_rows(
        PATIENTS_FILE,
        &[PatientRow {
            source_id: "pat1".into(),
            first_name: "Ada".into(),
            last_name: "Lovelace".into(),
            preferred_name: None,
            birth_date: Some("1985-12-10".into()),
            sex: Some("female".into()),
            language: Some("en".into()),
            home_office_source_id: "o1".into(),
            provider_of_record_source_id: Some("pr1".into()),
            chart_number: None,
            fee_schedule_override_source_id: Some("fs_office".into()),
            additional_external_ids: vec![],
        }],
    );
    builder.push_rows(
        INSURANCE_CARRIERS_FILE,
        &[InsuranceCarrierRow {
            source_id: "car1".into(),
            name: "Acme Carrier".into(),
        }],
    );
    builder.push_rows(
        INSURANCE_PLANS_FILE,
        &[InsurancePlanRow {
            source_id: "pl1".into(),
            carrier_source_id: "car1".into(),
            name: "Acme PPO".into(),
            deductible_kind: "amount".into(),
            deductible_cents: Some(5000),
            coinsurance_kind: "percent".into(),
            coinsurance_percent: Some(80),
            annual_max_kind: "amount".into(),
            annual_max_cents: Some(150000),
            family_annual_max_cents: None,
            benefit_year_start_month: 1,
            is_medicaid: false,
            plan_kind: "ppo".into(),
            monthly_capitation_cents: None,
            fee_schedule_source_id: None,
            allowed_fee_schedule_source_id: Some("fs_allowed".into()),
            frequency_limits: vec![],
            category_coinsurance: vec![],
        }],
    );
    builder.push_rows(
        APPOINTMENTS_FILE,
        &[AppointmentRow {
            source_id: "a1".into(),
            patient_source_id: "pat1".into(),
            office_source_id: "o1".into(),
            operatory_source_id: Some("op1".into()),
            appointment_type_source_id: None,
            starts_local: "2026-11-02T09:00:00".into(),
            duration_minutes: 60,
            status: "scheduled".into(),
            confirmation: "unconfirmed".into(),
            flow: "none".into(),
            provider_segments: vec![ProviderSegmentRow {
                role: "dentist".into(),
                provider_source_id: "pr1".into(),
                offset_minutes: 0,
                duration_minutes: 60,
            }],
            events: vec![AppointmentEventRow {
                event_type: "booked".into(),
                occurred_at: "2026-10-30T15:00:00Z".into(),
            }],
        }],
    );
    builder.push_rows(
        TREATMENT_PLANS_FILE,
        &[TreatmentPlanRow {
            source_id: "tp1".into(),
            patient_source_id: "pat1".into(),
            label: "Active".into(),
            presented_on: Some("2026-10-30".into()),
            items: vec![TreatmentPlanItemRow {
                source_id: "tpi1".into(),
                code: "D2391".into(),
                phase: 1,
                tooth: Some("14".into()),
                surfaces: Some("O".into()),
                status: "proposed".into(),
                presented_on: Some("2026-10-30".into()),
                material: None,
                alloy: None,
                appointment_source_id: Some("a1".into()),
            }],
        }],
    );
    builder.write_to(&bundle_dir);

    let report = import_bundle(&bundle_dir, &db_path, test_clock()).unwrap();
    assert_eq!(report.summary.count(keys::FEE_SCHEDULES), 2);
    assert_eq!(report.summary.count(keys::FEES), 2);
    assert_eq!(report.summary.count(keys::FEES_SKIPPED), 0);

    let db = Db::open_prakari(&db_path, test_clock()).unwrap();
    let practice_default: Option<String> = db
        .conn()
        .query_row("SELECT default_fee_schedule_id FROM practice LIMIT 1", [], |r| r.get(0))
        .unwrap();
    let office_default: Option<String> = db
        .conn()
        .query_row("SELECT default_fee_schedule_id FROM office LIMIT 1", [], |r| r.get(0))
        .unwrap();
    let provider_sched: Option<String> = db
        .conn()
        .query_row("SELECT fee_schedule_id FROM provider LIMIT 1", [], |r| r.get(0))
        .unwrap();
    let chart_override: Option<String> = db
        .conn()
        .query_row("SELECT fee_schedule_override_id FROM chart LIMIT 1", [], |r| r.get(0))
        .unwrap();
    let plan_allowed: Option<String> = db
        .conn()
        .query_row("SELECT allowed_fee_schedule_id FROM insurance_plan LIMIT 1", [], |r| r.get(0))
        .unwrap();
    assert!(practice_default.is_some());
    assert_eq!(office_default, practice_default);
    assert_eq!(provider_sched, practice_default);
    assert_eq!(chart_override, practice_default);
    assert!(plan_allowed.is_some());
    assert_ne!(plan_allowed, practice_default);

    let office_id: String = db
        .conn()
        .query_row("SELECT id FROM office LIMIT 1", [], |row| row.get(0))
        .unwrap();
    let viewer = "01JA000000000000000000V003";
    crate::common::insert_user(&db, viewer, "Schedule Viewer Fees");
    crate::common::create_role(
        &db,
        "role-sched-view-fees",
        "Sched View Fees",
        &[Permission::ScheduleView, Permission::PatientView],
    );
    crate::common::assign_role(&db, viewer, "role-sched-view-fees", None);
    let day = chrono::NaiveDate::from_ymd_opt(2026, 11, 2).unwrap();
    let book = prakari::day_book::day_book(&db, &Reader { user_id: viewer }, &office_id, day).unwrap();
    assert_eq!(book.appointments[0].items[0].fee_cents, Some(19500));
    assert_eq!(book.appointments[0].items[0].patient_cents, Some(19500));
    assert_eq!(
        book.appointments[0].items[0]
            .estimate_basis
            .as_ref()
            .map(|b| b.kind()),
        Some("self_pay")
    );
}

#[test]
fn v2_bundle_imports_category_coinsurance_and_completed_procedure_fees() {
    let tmp = dir("v2_category_coinsurance");
    let bundle_dir = tmp.join("bundle");
    let db_path = tmp.join("prakari.sqlite");

    let mut builder = BundleBuilder::minimal_v2();
    builder.practice.default_fee_schedule_source_id = Some("fs_office".into());
    builder.push_rows(
        PROCEDURE_CODES_FILE,
        &[
            ProcedureCodeRow {
                code: "T1356".into(),
                chart_effect: None,
                description: "Exam".into(),
                coverage_category: Some("preventive".into()),
            },
            ProcedureCodeRow {
                code: "T3541".into(),
                chart_effect: Some("restoration".into()),
                description: "Prophy".into(),
                coverage_category: Some("restorative".into()),
            },
        ],
    );
    builder.push_rows(
        FEE_SCHEDULES_FILE,
        &[FeeScheduleRow {
            source_id: "fs_office".into(),
            name: "Office Fees".into(),
            hidden: false,
        }],
    );
    builder.push_rows(
        FEES_FILE,
        &[
            FeeRow {
                fee_schedule_source_id: "fs_office".into(),
                code: "T1356".into(),
                office_source_id: None,
                provider_source_id: None,
                effective_from: "1900-01-01".into(),
                amount_cents: Some(6000),
            },
            FeeRow {
                fee_schedule_source_id: "fs_office".into(),
                code: "T3541".into(),
                office_source_id: None,
                provider_source_id: None,
                effective_from: "1900-01-01".into(),
                amount_cents: Some(7000),
            },
        ],
    );
    builder.push_rows(
        PROVIDERS_FILE,
        &[ProviderRow {
            source_id: "pr1".into(),
            name: "Dr. Jane".into(),
            role: Some("dentist".into()),
            offices: vec![ProviderOfficeMembership {
                office_source_id: "o1".into(),
                effective_from: "2020-01-01".into(),
                effective_to: None,
            }],
            terminated_on: None,
            hidden: false,
            fee_schedule_source_id: Some("fs_office".into()),
        }],
    );
    builder.push_rows(
        OPERATORIES_FILE,
        &[OperatoryRow {
            source_id: "op1".into(),
            office_source_id: "o1".into(),
            name: "Op 1".into(),
            kind: "chair".into(),
            terminated_on: None,
            hidden: false,
        }],
    );
    builder.push_rows(
        PATIENTS_FILE,
        &[PatientRow {
            source_id: "pat1".into(),
            first_name: "John".into(),
            last_name: "Smith".into(),
            preferred_name: None,
            birth_date: Some("1979-06-23".into()),
            sex: Some("male".into()),
            language: Some("en".into()),
            home_office_source_id: "o1".into(),
            provider_of_record_source_id: Some("pr1".into()),
            chart_number: None,
            fee_schedule_override_source_id: None,
            additional_external_ids: vec![],
        }],
    );
    builder.push_rows(
        INSURANCE_CARRIERS_FILE,
        &[InsuranceCarrierRow {
            source_id: "car1".into(),
            name: "REI".into(),
        }],
    );
    builder.push_rows(
        INSURANCE_PLANS_FILE,
        &[InsurancePlanRow {
            source_id: "pl1".into(),
            carrier_source_id: "car1".into(),
            name: "REI".into(),
            deductible_kind: "amount".into(),
            deductible_cents: Some(0),
            coinsurance_kind: "unknown".into(),
            coinsurance_percent: None,
            annual_max_kind: "unlimited".into(),
            annual_max_cents: None,
            family_annual_max_cents: None,
            benefit_year_start_month: 1,
            is_medicaid: false,
            plan_kind: "ppo".into(),
            monthly_capitation_cents: None,
            fee_schedule_source_id: None,
            allowed_fee_schedule_source_id: None,
            frequency_limits: vec![],
            category_coinsurance: vec![
                PlanCategoryCoinsuranceRow {
                    category: "preventive".into(),
                    coinsurance_percent: 100,
                    deductible_applies: false,
                },
                PlanCategoryCoinsuranceRow {
                    category: "restorative".into(),
                    coinsurance_percent: 80,
                    deductible_applies: true,
                },
            ],
        }],
    );
    builder.push_rows(
        PATIENT_COVERAGES_FILE,
        &[PatientCoverageRow {
            source_id: "cov1".into(),
            patient_source_id: "pat1".into(),
            insurance_plan_source_id: "pl1".into(),
            subscriber_patient_source_id: "pat1".into(),
            subscriber_relationship: "self".into(),
            member_id: Some("M1".into()),
            group_number: None,
            ordinal: "primary".into(),
            effective_from: "1900-01-01".into(),
            effective_to: None,
            accumulator_adjustments: vec![],
        }],
    );
    builder.push_rows(
        APPOINTMENTS_FILE,
        &[AppointmentRow {
            source_id: "a1".into(),
            patient_source_id: "pat1".into(),
            office_source_id: "o1".into(),
            operatory_source_id: Some("op1".into()),
            appointment_type_source_id: None,
            starts_local: "2025-12-13T09:00:00".into(),
            duration_minutes: 60,
            status: "completed".into(),
            confirmation: "confirmed".into(),
            flow: "checked out".into(),
            provider_segments: vec![ProviderSegmentRow {
                role: "dentist".into(),
                provider_source_id: "pr1".into(),
                offset_minutes: 0,
                duration_minutes: 60,
            }],
            events: vec![
                AppointmentEventRow {
                    event_type: "booked".into(),
                    occurred_at: "2025-12-10T15:00:00Z".into(),
                },
                AppointmentEventRow {
                    event_type: "confirmed".into(),
                    occurred_at: "2025-12-12T15:00:00Z".into(),
                },
                AppointmentEventRow {
                    event_type: "arrived".into(),
                    occurred_at: "2025-12-13T15:55:00Z".into(),
                },
                AppointmentEventRow {
                    event_type: "seated".into(),
                    occurred_at: "2025-12-13T16:00:00Z".into(),
                },
                AppointmentEventRow {
                    event_type: "checked out".into(),
                    occurred_at: "2025-12-13T17:00:00Z".into(),
                },
            ],
        }],
    );
    builder.push_rows(
        COMPLETED_PROCEDURES_FILE,
        &[
            CompletedProcedureRow {
                source_id: "cp1".into(),
                patient_source_id: "pat1".into(),
                office_source_id: "o1".into(),
                provider_source_id: "pr1".into(),
                code: "T1356".into(),
                service_date: "2025-12-13".into(),
                tooth: None,
                surfaces: None,
                material: None,
                alloy: None,
                appointment_source_id: Some("a1".into()),
                fee_cents: Some(6000),
            },
            CompletedProcedureRow {
                source_id: "cp2".into(),
                patient_source_id: "pat1".into(),
                office_source_id: "o1".into(),
                provider_source_id: "pr1".into(),
                code: "T3541".into(),
                service_date: "2025-12-13".into(),
                tooth: None,
                surfaces: None,
                material: None,
                alloy: None,
                appointment_source_id: Some("a1".into()),
                fee_cents: Some(7000),
            },
        ],
    );
    builder.write_to(&bundle_dir);

    let report = import_bundle(&bundle_dir, &db_path, test_clock()).unwrap();
    assert_eq!(report.summary.count(keys::INSURANCE_PLAN_CATEGORY_COINSURANCE), 2);
    assert_eq!(
        report.summary.count(keys::APPOINTMENTS),
        1,
        "exceptions: {:?}",
        report.exceptions
    );
    assert_eq!(
        report.summary.count(keys::APPOINTMENT_ITEMS),
        2,
        "exceptions: {:?}",
        report.exceptions
    );

    let db = Db::open_prakari(&db_path, test_clock()).unwrap();
    let office_id: String = db
        .conn()
        .query_row("SELECT id FROM office LIMIT 1", [], |row| row.get(0))
        .unwrap();
    let viewer = "01JA000000000000000000V004";
    crate::common::insert_user(&db, viewer, "Schedule Viewer Cat");
    crate::common::create_role(
        &db,
        "role-sched-view-cat",
        "Sched View Cat",
        &[Permission::ScheduleView, Permission::PatientView],
    );
    crate::common::assign_role(&db, viewer, "role-sched-view-cat", None);
    let day = chrono::NaiveDate::from_ymd_opt(2025, 12, 13).unwrap();
    let book = prakari::day_book::day_book(&db, &Reader { user_id: viewer }, &office_id, day).unwrap();
    assert_eq!(book.appointments[0].items[0].fee_cents, Some(6000));
    assert_eq!(book.appointments[0].items[0].patient_cents, Some(0));
    assert_eq!(book.appointments[0].items[1].fee_cents, Some(7000));
    assert_eq!(book.appointments[0].items[1].patient_cents, Some(1400));
    assert_eq!(
        book.appointments[0].items[0]
            .estimate_basis
            .as_ref()
            .map(|b| b.kind()),
        Some("estimate")
    );
}

#[test]
fn bundle_import_preserves_historical_dates_and_reports_date_fallbacks() {
    let temp = dir("historical_dates_and_fallbacks");
    let bundle_dir = temp.join("bundle");
    let db_path = temp.join("prakari.sqlite");

    let mut builder = BundleBuilder::minimal_v2();
    builder.push_rows(
        PROVIDERS_FILE,
        &[ProviderRow {
            source_id: "pr1".into(),
            name: "Dr. Jane".into(),
            role: Some("dentist".into()),
            offices: vec![ProviderOfficeMembership {
                office_source_id: "o1".into(),
                effective_from: "2020-01-01".into(),
                effective_to: None,
            }],
            terminated_on: None,
            hidden: false,
            fee_schedule_source_id: None,
        }],
    );
    builder.push_rows(
        PATIENTS_FILE,
        &[PatientRow {
            source_id: "pat1".into(),
            first_name: "Pat".into(),
            last_name: "History".into(),
            preferred_name: None,
            birth_date: Some("1980-01-01".into()),
            sex: None,
            language: None,
            home_office_source_id: "o1".into(),
            provider_of_record_source_id: Some("pr1".into()),
            chart_number: None,
            fee_schedule_override_source_id: None,
            additional_external_ids: vec![],
        }],
    );
    builder.push_rows(
        PROCEDURE_CODES_FILE,
        &[ProcedureCodeRow {
            code: "D2391".into(),
            description: "Resin 1S".into(),
            chart_effect: Some("restoration".into()),
            coverage_category: Some("restorative".into()),
        }],
    );
    builder.push_rows(
        COMPLETED_PROCEDURES_FILE,
        &[CompletedProcedureRow {
            source_id: "proc_hist".into(),
            patient_source_id: "pat1".into(),
            office_source_id: "o1".into(),
            provider_source_id: "pr1".into(),
            code: "D2391".into(),
            service_date: "2022-07-19".into(),
            tooth: Some("14".into()),
            surfaces: Some("O".into()),
            material: None,
            alloy: None,
            appointment_source_id: None,
            fee_cents: None,
        }],
    );
    builder.push_rows(
        TREATMENT_PLANS_FILE,
        &[
            TreatmentPlanRow {
                source_id: "tp_hist".into(),
                patient_source_id: "pat1".into(),
                label: "Historical Plan".into(),
                presented_on: Some("2023-05-10".into()),
                items: vec![TreatmentPlanItemRow {
                    source_id: "tpi_hist".into(),
                    code: "D2391".into(),
                    phase: 1,
                    tooth: Some("14".into()),
                    surfaces: Some("O".into()),
                    status: "accepted".into(),
                    presented_on: Some("2023-03-14".into()),
                    material: None,
                    alloy: None,
                    appointment_source_id: None,
                }],
            },
            TreatmentPlanRow {
                source_id: "tp_fallback".into(),
                patient_source_id: "pat1".into(),
                label: "Undated Plan".into(),
                presented_on: None,
                items: vec![TreatmentPlanItemRow {
                    source_id: "tpi_fallback".into(),
                    code: "D2391".into(),
                    phase: 1,
                    tooth: Some("19".into()),
                    surfaces: Some("O".into()),
                    status: "proposed".into(),
                    presented_on: None,
                    material: None,
                    alloy: None,
                    appointment_source_id: None,
                }],
            },
        ],
    );
    builder.push_rows(
        CLINICAL_NOTES_FILE,
        &[ClinicalNoteRow {
            source_id: "note_undated".into(),
            patient_source_id: "pat1".into(),
            authored_at: None,
            author_name: None,
            kind: "progress".into(),
            body: "No date in legacy system.".into(),
            signed: true,
        }],
    );
    builder.push_rows(
        PERIO_EXAMS_FILE,
        &[PerioExamRow {
            source_id: "pe_hist".into(),
            patient_source_id: "pat1".into(),
            exam_on: "2021-09-08".into(),
            finished: true,
            readings: vec![PerioReadingRow {
                tooth: 14,
                site: "B".into(),
                depth_mm: Some(3),
                recession_mm: None,
                bleeding: None,
                suppuration: None,
                mobility: None,
                furcation: None,
                mgj_mm: None,
            }],
        }],
    );
    builder.push_rows(
        DOCUMENTS_FILE,
        &[DocumentRow {
            source_id: "doc_hist".into(),
            patient_source_id: "pat1".into(),
            kind: "radiograph".into(),
            media_type: "image/jpeg".into(),
            relative_path: "pat1/hist.jpg".into(),
            checksum: sha256_hex(b"hist"),
            acquired_on: Some("2020-02-11".into()),
            provider_source_id: None,
            procedure_source_id: None,
            teeth: vec![],
            legacy_reference: None,
        }],
    );
    builder.write_to(&bundle_dir);

    let report = import_bundle(&bundle_dir, &db_path, test_clock()).unwrap();
    // Expect 4 fallback events: tp_fallback plan, tpi_fallback item, note_undated, plus hidden/none if any (here 3).
    assert_eq!(report.summary.count(keys::DATE_FALLBACKS), 3);
    assert!(report.exceptions.iter().any(|e| {
        e.category == "date_fallback" && e.source_id == "tp_fallback"
    }));
    assert!(report.exceptions.iter().any(|e| {
        e.category == "date_fallback" && e.source_id == "tpi_fallback"
    }));
    assert!(report.exceptions.iter().any(|e| {
        e.category == "date_fallback" && e.source_id == "note_undated"
    }));

    let db = Db::open_prakari(&db_path, test_clock()).unwrap();
    let recorded_at = |stream_type: &str, event_type: &str, min_prefix: &str| -> Vec<String> {
        let mut stmt = db
            .conn()
            .prepare(
                "SELECT recorded_at FROM chart_event \
                 WHERE stream_type = ?1 AND type = ?2 AND recorded_at LIKE ?3 \
                 ORDER BY position",
            )
            .unwrap();
        stmt.query_map(rusqlite::params![stream_type, event_type, min_prefix], |r| {
            r.get(0)
        })
        .unwrap()
        .collect::<Result<Vec<_>, _>>()
        .unwrap()
    };
    assert_eq!(recorded_at("procedure", "completed", "2022-07-19%").len(), 1);
    assert_eq!(
        recorded_at("treatment_plan", "version_created", "2023-05-10%").len(),
        1
    );
    assert_eq!(
        recorded_at("treatment_plan", "item_added", "2023-03-14%").len(),
        1
    );
    assert_eq!(
        recorded_at("treatment_plan", "item_accepted", "2023-03-14%").len(),
        1
    );
    assert_eq!(recorded_at("perio_exam", "recorded", "2021-09-08%").len(), 1);
    assert_eq!(recorded_at("document", "registered", "2020-02-11%").len(), 1);
}

#[test]
fn v2_bundle_classified_historical_ledger_lines_populate_scorecard_trends_and_preserve_equity() {
    let temp = dir("v2_classified_ledger_analytics");
    let bundle_dir = temp.join("bundle");
    let db_path = temp.join("office.sqlite");

    let mut builder = BundleBuilder::minimal_v2();
    builder.cutoff_on = Some("2026-10-31".into());
    builder.push_rows(
        PROVIDERS_FILE,
        &[
            ProviderRow {
                source_id: "prov_dds".into(),
                name: "Dr. Dentist".into(),
                role: Some("dentist".into()),
                offices: vec![ProviderOfficeMembership {
                    office_source_id: "o1".into(),
                    effective_from: "2020-01-01".into(),
                    effective_to: None,
                }],
                terminated_on: None,
                hidden: false,
                fee_schedule_source_id: None,
            },
            ProviderRow {
                source_id: "prov_hyg".into(),
                name: "Hygienist".into(),
                role: Some("hygienist".into()),
                offices: vec![ProviderOfficeMembership {
                    office_source_id: "o1".into(),
                    effective_from: "2020-01-01".into(),
                    effective_to: None,
                }],
                terminated_on: None,
                hidden: false,
                fee_schedule_source_id: None,
            },
        ],
    );
    builder.push_rows(
        PATIENTS_FILE,
        &[PatientRow {
            source_id: "p1".into(),
            first_name: "Maya".into(),
            last_name: "Patel".into(),
            preferred_name: None,
            birth_date: Some("1985-04-12".into()),
            sex: Some("F".into()),
            language: Some("en".into()),
            home_office_source_id: "o1".into(),
            provider_of_record_source_id: Some("prov_dds".into()),
            chart_number: Some("H-1".into()),
            fee_schedule_override_source_id: None,
            additional_external_ids: vec![],
        }],
    );
    builder.push_rows(
        HISTORICAL_LEDGER_LINES_FILE,
        &[
            HistoricalLedgerLineRow {
                source_id: "chg_dds".into(),
                patient_source_id: "p1".into(),
                occurred_on: "2026-10-05".into(),
                debit_cents: 100_000,
                credit_cents: 0,
                kind: Some("charge".into()),
                provider_source_id: Some("prov_dds".into()),
            },
            HistoricalLedgerLineRow {
                source_id: "chg_hyg".into(),
                patient_source_id: "p1".into(),
                occurred_on: "2026-10-06".into(),
                debit_cents: 25_000,
                credit_cents: 0,
                kind: Some("charge".into()),
                provider_source_id: Some("prov_hyg".into()),
            },
            HistoricalLedgerLineRow {
                source_id: "wo_1".into(),
                patient_source_id: "p1".into(),
                occurred_on: "2026-10-10".into(),
                debit_cents: 0,
                credit_cents: 10_000,
                kind: Some("contractual_write_off".into()),
                provider_source_id: Some("prov_dds".into()),
            },
            HistoricalLedgerLineRow {
                source_id: "adj_credit".into(),
                patient_source_id: "p1".into(),
                occurred_on: "2026-10-11".into(),
                debit_cents: 0,
                credit_cents: 5_000,
                kind: Some("adjustment".into()),
                provider_source_id: Some("prov_dds".into()),
            },
            HistoricalLedgerLineRow {
                source_id: "adj_debit".into(),
                patient_source_id: "p1".into(),
                occurred_on: "2026-10-12".into(),
                debit_cents: 2_000,
                credit_cents: 0,
                kind: Some("adjustment".into()),
                provider_source_id: Some("prov_dds".into()),
            },
            HistoricalLedgerLineRow {
                source_id: "pay_pat".into(),
                patient_source_id: "p1".into(),
                occurred_on: "2026-10-15".into(),
                debit_cents: 0,
                credit_cents: 40_000,
                kind: Some("patient_payment".into()),
                provider_source_id: Some("prov_dds".into()),
            },
            HistoricalLedgerLineRow {
                source_id: "pay_ins".into(),
                patient_source_id: "p1".into(),
                occurred_on: "2026-10-16".into(),
                debit_cents: 0,
                credit_cents: 50_000,
                kind: Some("insurance_payment".into()),
                provider_source_id: Some("prov_dds".into()),
            },
            HistoricalLedgerLineRow {
                source_id: "ref_pat".into(),
                patient_source_id: "p1".into(),
                occurred_on: "2026-10-18".into(),
                debit_cents: 3_000,
                credit_cents: 0,
                kind: Some("patient_refund".into()),
                provider_source_id: Some("prov_dds".into()),
            },
            HistoricalLedgerLineRow {
                source_id: "rec_ins".into(),
                patient_source_id: "p1".into(),
                occurred_on: "2026-10-19".into(),
                debit_cents: 2_000,
                credit_cents: 0,
                kind: Some("insurance_recoupment".into()),
                provider_source_id: Some("prov_dds".into()),
            },
            HistoricalLedgerLineRow {
                source_id: "xfer_1".into(),
                patient_source_id: "p1".into(),
                occurred_on: "2026-10-20".into(),
                debit_cents: 7_500,
                credit_cents: 0,
                kind: Some("balance_transfer".into()),
                provider_source_id: None,
            },
        ],
    );
    builder.write_to(&bundle_dir);

    let report = import_bundle(&bundle_dir, &db_path, test_clock()).unwrap();
    assert_eq!(report.summary.count(keys::HISTORICAL_LEDGER_LINES), 10);

    let db = Db::open_prakari(&db_path, test_clock()).unwrap();
    let actor = "01JA0000000000000000000999";
    crate::common::insert_user(&db, actor, "Analytics Auditor");
    crate::common::create_role(
        &db,
        "role-hist-analytics",
        "Hist Analytics",
        &[
            Permission::ReportFinancial,
            Permission::ReportProduction,
            Permission::MoneyReverseAny,
            Permission::MoneyReverseOwn,
        ],
    );
    crate::common::assign_role(&db, actor, "role-hist-analytics", None);
    let reader = Reader { user_id: actor };

    let role_balance = |role: &str| -> i64 {
        db.conn()
            .query_row(
                "SELECT COALESCE(SUM(jl.debit_cents - jl.credit_cents), 0) \
                 FROM journal_line jl JOIN account a ON a.id = jl.account_id \
                 WHERE a.role = ?1",
                [role],
                |row| row.get(0),
            )
            .unwrap()
    };
    assert_eq!(role_balance("accounts_receivable"), 34_500);
    assert_eq!(-role_balance("opening_balance_equity"), 34_500);
    assert_eq!(role_balance("undeposited_funds"), 0);
    assert_eq!(role_balance("bank"), 0);

    let oct_req = prakari::analytics::ScorecardRequest {
        period: None,
        from: Some(crate::common::date("2026-10-01")),
        to: Some(crate::common::date("2026-10-31")),
        office_id: None,
    };
    let sc = prakari::analytics::practice_scorecard(&db, &reader, &oct_req).unwrap();
    assert_eq!(sc.gross_production_cents.current, Some(125_000));
    assert_eq!(sc.net_production_cents.current, Some(112_000));
    assert_eq!(sc.net_collections_cents.current, Some(85_000));
    assert_eq!(sc.collection_rate_bp.current, Some(7589));
    assert_eq!(sc.hygiene_production_share_bp.current, Some(2230));

    let trends = prakari::analytics::practice_scorecard_trends(
        &db,
        &reader,
        &prakari::analytics::ScorecardRequest::default(),
    )
    .unwrap();
    let oct_bucket = trends
        .months
        .iter()
        .find(|m| m.month == "2026-10")
        .expect("2026-10 bucket present");
    assert_eq!(oct_bucket.gross_production_cents, Some(125_000));
    assert_eq!(oct_bucket.net_production_cents, Some(112_000));
    assert_eq!(oct_bucket.net_collections_cents, Some(85_000));
    assert_eq!(oct_bucket.collection_rate_bp, Some(7589));
    assert_eq!(oct_bucket.hygiene_production_share_bp, Some(2230));

    let entry_id_for = |raw_value: &str| -> String {
        db.conn()
            .query_row(
                "SELECT target_id FROM external_identifier \
                 WHERE entity_type = 'historical_line' AND raw_value = ?1",
                [raw_value],
                |row| row.get(0),
            )
            .unwrap()
    };
    let rev_date = crate::common::date("2026-11-03");
    prakari::journal::reverse_entry(
        &db,
        &prakari::commands::CommandRequest {
            user_id: actor,
            idempotency_key: "rev-hist-chg-dds",
            request_hash: "rev-hist-chg-dds-hash",
        },
        &entry_id_for("chg_dds"),
        rev_date,
    )
    .unwrap();
    prakari::journal::reverse_entry(
        &db,
        &prakari::commands::CommandRequest {
            user_id: actor,
            idempotency_key: "rev-hist-pay-pat",
            request_hash: "rev-hist-pay-pat-hash",
        },
        &entry_id_for("pay_pat"),
        rev_date,
    )
    .unwrap();

    let combined_req = prakari::analytics::ScorecardRequest {
        period: None,
        from: Some(crate::common::date("2026-10-01")),
        to: Some(crate::common::date("2026-11-30")),
        office_id: None,
    };
    let after_rev = prakari::analytics::practice_scorecard(&db, &reader, &combined_req).unwrap();
    assert_eq!(after_rev.gross_production_cents.current, Some(25_000));
    assert_eq!(after_rev.net_production_cents.current, Some(12_000));
    assert_eq!(after_rev.net_collections_cents.current, Some(45_000));
}
