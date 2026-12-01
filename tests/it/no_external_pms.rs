use std::fs;
use std::path::{Path, PathBuf};

const SCANNED_DIRS: &[&str] = &[
    "src",
    "api",
    "crates",
    "tests",
    "schema",
    "tools",
    "ui/src",
    "ui/browser-tests",
    "desktop",
    "scripts",
    "docs",
];

const SCANNED_FILES: &[&str] = &[
    "Cargo.toml",
    "README.md",
    "CONTRIBUTING.md",
    "CONTEXT.md",
    "DESIGN.md",
];

const SKIPPED_DIR_NAMES: &[&str] = &["target", "node_modules", "dist", "test-results", ".git"];

const FORBIDDEN_SUBSTRINGS: &[&str] = &[
    concat!("open", "dental"),
    concat!("open ", "dental"),
    concat!("open_", "dental"),
    concat!("open-", "dental"),
    concat!("den", "trix"),
    concat!("eagle", "soft"),
    concat!("soft", "dent"),
    concat!("practice", "works"),
    concat!("denti", "con"),
    concat!("curve", "hero"),
    concat!("tab", "32"),
    concat!("care", "stream"),
    concat!("pat", "num"),
    concat!("atoz_", "root"),
    concat!("od_", "convert"),
    concat!("import_", "od_"),
    concat!("install_", "conversion"),
    concat!("convert_open_", "dental"),
    concat!("prakari-", "convert"),
    concat!("prakari_", "convert"),
    concat!("econ", "nector"),
    concat!("od", "fhir"),
    concat!("mysql2", "sqlite"),
];

const FORBIDDEN_WORDS: &[&str] = &[
    concat!("at", "oz"),
    concat!("de", "xis"),
    concat!("x", "dr"),
    concat!("vix", "win"),
];

const SELF_FILE: &str = "tests/it/no_external_pms.rs";

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

fn collect_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if path.is_dir() {
            if !SKIPPED_DIR_NAMES.contains(&name) {
                collect_files(&path, out);
            }
        } else if is_text_source(name) {
            out.push(path);
        }
    }
}

fn is_text_source(name: &str) -> bool {
    const EXTS: &[&str] = &[
        ".rs", ".toml", ".sql", ".ts", ".js", ".cjs", ".mjs", ".svelte", ".py", ".sh", ".json",
        ".md", ".tsv", ".txt", ".feature",
    ];
    EXTS.iter().any(|ext| name.ends_with(ext))
        || matches!(name, "gate" | "land" | "lifecycles" | "scenarios")
}

fn contains_word(haystack: &str, needle: &str) -> bool {
    let bytes = haystack.as_bytes();
    let is_word = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    let mut start = 0;
    while let Some(pos) = haystack[start..].find(needle) {
        let abs = start + pos;
        let before_ok = abs == 0 || !is_word(bytes[abs - 1]);
        let after = abs + needle.len();
        let after_ok = after == bytes.len() || !is_word(bytes[after]);
        if before_ok && after_ok {
            return true;
        }
        start = abs + 1;
    }
    false
}

fn scan_text(rel_path: &str, text: &str) -> Vec<String> {
    let mut violations = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let lower = line.to_ascii_lowercase();
        for forbidden in FORBIDDEN_SUBSTRINGS {
            if lower.contains(forbidden) {
                violations.push(format!(
                    "{rel_path}:{}: forbidden external-PMS reference '{forbidden}'",
                    index + 1
                ));
            }
        }
        for forbidden in FORBIDDEN_WORDS {
            if contains_word(&lower, forbidden) {
                violations.push(format!(
                    "{rel_path}:{}: forbidden external-PMS reference '{forbidden}'",
                    index + 1
                ));
            }
        }
    }
    violations
}

#[test]
fn prakari_contains_no_external_pms_references_or_converter_crate() {
    assert!(
        !root().join("crates/convert").exists(),
        "crates/convert must not exist in prakari (converters live in a separate repository)"
    );
    assert!(
        !root().join("src/conversion.rs").exists(),
        "src/conversion.rs must not exist in prakari (replaced by src/bundle_import/)"
    );

    let mut files: Vec<PathBuf> = SCANNED_FILES
        .iter()
        .map(|f| root().join(f))
        .filter(|p| p.exists())
        .collect();
    for dir in SCANNED_DIRS {
        collect_files(&root().join(dir), &mut files);
    }
    files.sort();
    files.dedup();

    let mut violations = Vec::new();
    for path in files {
        let rel = path
            .strip_prefix(root())
            .unwrap()
            .to_string_lossy()
            .into_owned();
        if rel == SELF_FILE {
            continue;
        }
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        violations.extend(scan_text(&rel, &text));
    }

    assert!(
        violations.is_empty(),
        "external-PMS references found in prakari (see ADR 0019):\n{}",
        violations.join("\n")
    );
}

#[test]
fn scanner_catches_external_pms_terms_and_ignores_clean_code() {
    let clean = "pub fn import_bundle(from: &Path) -> Result<BundleImportResult, BundleError> {}\n\
                 enum Outcome { MatchedExisting }\n";
    assert!(scan_text("src/bundle_import/mod.rs", clean).is_empty());

    let sample = format!(
        "const SOURCE: &str = \"{}{}\";\nconst REF: &str = \"{}{}\";\nconst SHARE: &str = \"{}{}\";\n",
        "open", "dental", "den", "trix", "at", "oz"
    );
    let hits = scan_text("src/bad.rs", &sample);
    assert_eq!(hits.len(), 3);
    assert!(hits[0].starts_with("src/bad.rs:1:"));
    assert!(hits[1].starts_with("src/bad.rs:2:"));
    assert!(hits[2].starts_with("src/bad.rs:3:"));
}
