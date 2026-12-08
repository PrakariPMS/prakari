use std::path::{Path, PathBuf};

struct PlanTableExemption {
    path: &'static str,
    constant: &'static str,
    reason: &'static str,
}

const PLAN_TABLE_EXEMPTIONS: &[PlanTableExemption] = &[
    PlanTableExemption {
        path: "src/plans.rs",
        constant: "PLAN_TABLE",
        reason: "audit label PLAN_TABLE names treatment_plan for command read targets",
    },
    PlanTableExemption {
        path: "src/plans.rs",
        constant: "PLAN_VERSION_TABLE",
        reason: "audit label PLAN_VERSION_TABLE names treatment_plan_version for command audits",
    },
    PlanTableExemption {
        path: "src/plans.rs",
        constant: "PLAN_ITEM_TABLE",
        reason: "audit label PLAN_ITEM_TABLE names treatment_plan_item for command audits",
    },
];

#[test]
fn event_store_tables_are_named_only_inside_their_store() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut sources = Vec::new();
    rust_sources(&root.join("src"), &mut sources);
    let mut hits = Vec::new();
    for path in &sources {
        let relative = relative_source(root, path);
        let source = std::fs::read_to_string(path).unwrap();
        for (index, line) in source.lines().enumerate() {
            let line_number = index + 1;
            if names_chart_event_table(line) && !chart_event_store(&relative) {
                hits.push(format!(
                    "{relative}:{line_number}: chart_event: {}",
                    line.trim()
                ));
            }
            if names_plan_table_outside_its_store(&relative, line)
                && exemption(&relative, line).is_none()
            {
                hits.push(format!(
                    "{relative}:{line_number}: plan table: {}",
                    line.trim()
                ));
            }
        }
    }
    assert!(hits.is_empty(), "{hits:#?}");
    for exemption in PLAN_TABLE_EXEMPTIONS {
        assert!(!exemption.reason.is_empty(), "{}", exemption.path);
        assert!(
            !plan_store(exemption.path),
            "{}:{} {}",
            exemption.path,
            exemption.constant,
            exemption.reason
        );
        let source = std::fs::read_to_string(root.join(exemption.path)).unwrap();
        let declared = source
            .lines()
            .find(|line| constant_name(line) == Some(exemption.constant));
        assert!(
            declared.is_some_and(names_plan_table),
            "{}:{} is exempt ({}) but is not a constant naming a plan table",
            exemption.path,
            exemption.constant,
            exemption.reason
        );
    }
}

fn exemption(path: &str, line: &str) -> Option<&'static str> {
    let name = constant_name(line)?;
    PLAN_TABLE_EXEMPTIONS
        .iter()
        .find(|exemption| exemption.path == path && exemption.constant == name)
        .map(|exemption| exemption.reason)
}

fn constant_name(line: &str) -> Option<&str> {
    let declaration = line.trim().strip_prefix("const ")?;
    let (name, rest) = declaration.split_once(": &str = \"")?;
    (rest.ends_with("\";") && name.bytes().all(is_ident_byte)).then_some(name)
}

fn chart_event_store(path: &str) -> bool {
    path == "src/chart_events.rs" || path.starts_with("src/chart_events/")
}

const PLAN_STORE: &str = "src/chart_events/plan.rs";
const PROCEDURE_STORE: &str = "src/chart_events/procedure.rs";
const PROCEDURE_PLAN_ITEM: &str = "procedure_plan_item";

fn plan_store(path: &str) -> bool {
    path == PLAN_STORE
}

fn may_name_plan_table(path: &str, table: &str) -> bool {
    plan_store(path) || (path == PROCEDURE_STORE && table == PROCEDURE_PLAN_ITEM)
}

fn names_plan_table_outside_its_store(path: &str, line: &str) -> bool {
    plan_tables_named(line)
        .iter()
        .any(|table| !may_name_plan_table(path, table))
}

fn rust_sources(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            rust_sources(&path, out);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            out.push(path);
        }
    }
}

fn relative_source(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .components()
        .map(|component| component.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

fn names_chart_event_table(line: &str) -> bool {
    let mut rest = line;
    while let Some(index) = rest.find("chart_event") {
        let after = index + "chart_event".len();
        let ended = rest[after..]
            .chars()
            .next()
            .is_none_or(|character| !character.is_ascii_alphanumeric() && character != '_');
        if ended {
            return true;
        }
        rest = &rest[after..];
    }
    false
}

fn names_plan_table(line: &str) -> bool {
    !plan_tables_named(line).is_empty()
}

fn plan_tables_named(line: &str) -> Vec<&str> {
    let mut tables = Vec::new();
    let bytes = line.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if !is_ident_byte(bytes[index]) {
            index += 1;
            continue;
        }
        let start = index;
        while index < bytes.len() && is_ident_byte(bytes[index]) {
            index += 1;
        }
        let word = &line[start..index];
        if word.starts_with("treatment_plan")
            || word == PROCEDURE_PLAN_ITEM
            || bare_plan_item_table(word)
        {
            tables.push(word);
        }
    }
    tables
}

fn bare_plan_item_table(word: &str) -> bool {
    word == "plan_item" || word.starts_with("plan_item_acceptance")
}

const SQL_JSON_OBJECT_ALLOWLIST: &[&str] = &["src/claims/creation.rs", "src/claims/submission.rs"];

#[test]
fn sqlite_is_not_used_as_a_json_serializer_for_payloads() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut sources = Vec::new();
    rust_sources(&root.join("src"), &mut sources);
    let mut hits = Vec::new();
    for path in &sources {
        let relative = relative_source(root, path);
        let source = std::fs::read_to_string(path).unwrap();
        for (index, line) in source.lines().enumerate() {
            let line_number = index + 1;
            if line.contains("SELECT json_array(") {
                hits.push(format!("{relative}:{line_number}: {}", line.trim()));
            }
            if line.contains("SELECT json_object(")
                && !SQL_JSON_OBJECT_ALLOWLIST.contains(&relative.as_str())
            {
                hits.push(format!("{relative}:{line_number}: {}", line.trim()));
            }
        }
    }
    assert!(hits.is_empty(), "{hits:#?}");
}

#[test]
fn dynamic_in_lists_use_json_each() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut sources = Vec::new();
    rust_sources(&root.join("src"), &mut sources);
    let mut hits = Vec::new();
    for path in &sources {
        let relative = relative_source(root, path);
        let source = std::fs::read_to_string(path).unwrap();
        for (index, line) in source.lines().enumerate() {
            let line_number = index + 1;
            if line.contains("IN ({placeholders})") {
                hits.push(format!("{relative}:{line_number}: {}", line.trim()));
            }
        }
    }
    assert!(hits.is_empty(), "{hits:#?}");
}

fn is_ident_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}
