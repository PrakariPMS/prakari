use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const LAYERS: &[(&str, u8)] = &[("prakari-rules", 0), ("prakari", 1), ("api", 2)];

const TOOLS: &[&str] = &["prakari-complexity"];

const RULES_PACKAGE: &str = "prakari-rules";
const RULES_SOURCES: &str = "crates/rules/src";
const RULES_ROOT: &str = "crates/rules/src/lib.rs";

const ALLOWED_RULES_DEPENDENCIES: &[&str] = &["serde", "chrono", "ts-rs"];
const DEFAULT_FEATURES_OFF: &[&str] = &["serde", "chrono"];
const CHRONO_FEATURES: &[&str] = &["alloc"];
const FORBIDDEN_TOKENS: &[&str] = &[
    "std",
    "export",
    "export_to",
    "export_all",
    "export_all_to",
    "include",
    "include_str",
    "include_bytes",
    "path",
];
const NO_STD_ATTRIBUTE: &str = "#![cfg_attr(not(any(test, feature = \"ts\")), no_std)]";
const FORBID_UNSAFE: &str = "#![forbid(unsafe_code)]";
const EXTERN_ALLOC: &str = "extern crate alloc;";

struct Package {
    name: String,
    manifest: String,
    manifest_text: String,
    lib_root: Option<String>,
    dependencies: Vec<Dependency>,
}

struct Dependency {
    name: String,
    rename: Option<String>,
    uses_default_features: bool,
    features: Vec<String>,
}

struct Token {
    text: String,
    line: usize,
}

fn layer_of(package: &str) -> Option<u8> {
    LAYERS
        .iter()
        .find(|(name, _)| *name == package)
        .map(|(_, layer)| *layer)
}

fn packages_from_metadata(metadata: &Value, root: &Path) -> Vec<Package> {
    let prefix = format!("{}/", root.display());
    metadata["packages"]
        .as_array()
        .expect("cargo metadata lists packages")
        .iter()
        .map(|package| {
            let manifest_path = package["manifest_path"].as_str().unwrap_or_default();
            Package {
                name: package["name"].as_str().unwrap_or_default().to_string(),
                manifest: manifest_path.trim_start_matches(&prefix).to_string(),
                manifest_text: fs::read_to_string(manifest_path).unwrap_or_default(),
                lib_root: package["targets"]
                    .as_array()
                    .map(Vec::as_slice)
                    .unwrap_or_default()
                    .iter()
                    .find(|target| {
                        target["kind"]
                            .as_array()
                            .is_some_and(|kinds| kinds.iter().any(|kind| kind == "lib"))
                    })
                    .and_then(|target| target["src_path"].as_str())
                    .map(|path| path.trim_start_matches(&prefix).to_string()),
                dependencies: package["dependencies"]
                    .as_array()
                    .map(Vec::as_slice)
                    .unwrap_or_default()
                    .iter()
                    .map(|dependency| Dependency {
                        name: dependency["name"].as_str().unwrap_or_default().to_string(),
                        rename: dependency["rename"].as_str().map(str::to_string),
                        uses_default_features: dependency["uses_default_features"]
                            .as_bool()
                            .unwrap_or(true),
                        features: dependency["features"]
                            .as_array()
                            .map(Vec::as_slice)
                            .unwrap_or_default()
                            .iter()
                            .filter_map(|feature| feature.as_str().map(str::to_string))
                            .collect(),
                    })
                    .collect(),
            }
        })
        .collect()
}

fn is_key_character(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '-'
}

fn names_key(line: &str, key: &str) -> bool {
    line.match_indices(key).any(|(at, _)| {
        let before = line[..at].chars().next_back();
        let after = line[at + key.len()..].chars().next();
        !before.is_some_and(is_key_character) && !after.is_some_and(is_key_character)
    })
}

fn dependency_line(package: &Package, dependency: &Dependency) -> Option<usize> {
    let key = dependency.rename.as_deref().unwrap_or(&dependency.name);
    let mut in_dependencies = false;
    for (index, line) in package.manifest_text.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            in_dependencies = trimmed.contains("dependencies");
        }
        if in_dependencies && names_key(trimmed, key) {
            return Some(index + 1);
        }
    }
    None
}

fn name_line(package: &Package) -> usize {
    package
        .manifest_text
        .lines()
        .position(|line| line.trim_start().starts_with("name"))
        .map_or(1, |index| index + 1)
}

fn dependency_failure(package: &Package, dependency: &Dependency, body: &str) -> String {
    match dependency_line(package, dependency) {
        Some(line) => format!("{}:{line}: {body}", package.manifest),
        None => format!(
            "{}: {body} (the dependency's line was not found in the manifest)",
            package.manifest
        ),
    }
}

fn layers_table_line(name: &str) -> usize {
    include_str!("layers.rs")
        .lines()
        .position(|line| line.contains(&format!("(\"{name}\", ")))
        .map_or(1, |index| index + 1)
}

fn layer_violations(packages: &[Package]) -> Vec<String> {
    let mut found = Vec::new();
    for package in packages {
        if TOOLS.contains(&package.name.as_str()) {
            continue;
        }
        let Some(own) = layer_of(&package.name) else {
            found.push(format!(
                "{}:{}: workspace member {:?} is not in LAYERS",
                package.manifest,
                name_line(package),
                package.name
            ));
            continue;
        };
        for dependency in &package.dependencies {
            if !packages.iter().any(|other| other.name == dependency.name) {
                continue;
            }
            if TOOLS.contains(&dependency.name.as_str()) {
                found.push(dependency_failure(
                    package,
                    dependency,
                    &format!(
                        "{} depends on the tool {}; no crate may depend on a tool",
                        package.name, dependency.name
                    ),
                ));
                continue;
            }
            match layer_of(&dependency.name) {
                None => found.push(dependency_failure(
                    package,
                    dependency,
                    &format!("workspace dependency {:?} is not in LAYERS", dependency.name),
                )),
                Some(layer) if layer >= own => found.push(dependency_failure(
                    package,
                    dependency,
                    &format!(
                        "{} (layer {own}) depends on {} (layer {layer}); a crate depends only on lower layers",
                        package.name, dependency.name
                    ),
                )),
                Some(_) => {}
            }
        }
    }
    for (name, _) in LAYERS {
        if !packages.iter().any(|package| package.name == *name) {
            found.push(format!(
                "tests/it/layers.rs:{}: LAYERS names {name:?}, which is not a workspace member",
                layers_table_line(name)
            ));
        }
    }
    found
}

fn manifest_purity_violations(packages: &[Package]) -> Vec<String> {
    let mut found = Vec::new();
    for package in packages
        .iter()
        .filter(|package| package.name == RULES_PACKAGE)
    {
        for line in lib_path_lines(package) {
            found.push(format!(
                "{}:{line}: the rules crate must not set a [lib] path",
                package.manifest
            ));
        }
        for dependency in &package.dependencies {
            let name = dependency.name.as_str();
            if !ALLOWED_RULES_DEPENDENCIES.contains(&name) {
                found.push(dependency_failure(
                    package,
                    dependency,
                    &format!(
                        "the rules crate may depend only on {}, not {name}",
                        allowed_dependency_list()
                    ),
                ));
                continue;
            }
            if DEFAULT_FEATURES_OFF.contains(&name) && dependency.uses_default_features {
                found.push(dependency_failure(
                    package,
                    dependency,
                    &format!("the rules crate must set default-features = false on {name}"),
                ));
            }
            if name == "chrono" {
                for feature in dependency
                    .features
                    .iter()
                    .filter(|feature| !CHRONO_FEATURES.contains(&feature.as_str()))
                {
                    found.push(dependency_failure(
                        package,
                        dependency,
                        &format!(
                            "the rules crate may enable only the alloc feature of chrono, not {feature}"
                        ),
                    ));
                }
            }
        }
    }
    found
}

fn lib_path_lines(package: &Package) -> Vec<usize> {
    let mut in_lib = false;
    let mut found = Vec::new();
    for (index, line) in package.manifest_text.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            in_lib = trimmed.trim_matches(&['[', ']', ' '][..]) == "lib";
        } else if (in_lib && names_key(trimmed, "path")) || trimmed.starts_with("lib.path") {
            found.push(index + 1);
        }
    }
    found
}

fn allowed_dependency_list() -> String {
    let (last, rest) = ALLOWED_RULES_DEPENDENCIES.split_last().unwrap();
    format!("{} and {last}", rest.join(", "))
}

fn leading_inner_attributes(tokens: &[Token]) -> Vec<Vec<&str>> {
    let mut attributes = Vec::new();
    let mut at = 0;
    while tokens.get(at).is_some_and(|token| token.text == "#")
        && tokens.get(at + 1).is_some_and(|token| token.text == "!")
        && tokens.get(at + 2).is_some_and(|token| token.text == "[")
    {
        let mut depth = 0;
        let mut end = at + 2;
        while end < tokens.len() {
            match tokens[end].text.as_str() {
                "[" => depth += 1,
                "]" => depth -= 1,
                _ => {}
            }
            end += 1;
            if depth == 0 {
                break;
            }
        }
        attributes.push(tokens[at..end].iter().map(|t| t.text.as_str()).collect());
        at = end;
    }
    attributes
}

fn lib_rs_violations(file: &str, text: &str) -> Vec<String> {
    let tokens = tokenize(text);
    let attributes = leading_inner_attributes(&tokens);
    let declares_attribute = |required: &str| {
        let wanted = tokenize(required);
        let wanted: Vec<&str> = wanted.iter().map(|t| t.text.as_str()).collect();
        attributes.contains(&wanted)
    };
    let declares_alloc = tokens.windows(4).any(|window| {
        ["extern", "crate", "alloc", ";"]
            .iter()
            .zip(window)
            .all(|(want, t)| *want == t.text)
    });
    let mut missing = Vec::new();
    for required in [NO_STD_ATTRIBUTE, FORBID_UNSAFE] {
        if !declares_attribute(required) {
            missing.push(required);
        }
    }
    if !declares_alloc {
        missing.push(EXTERN_ALLOC);
    }
    missing
        .iter()
        .map(|required| format!("{file}: the rules crate must declare {required}"))
        .collect()
}

fn crate_root_violations(package: &Package, workspace: &Path, expected: &str) -> Vec<String> {
    match &package.lib_root {
        None => vec![format!(
            "{}: the rules crate has no lib target",
            package.manifest
        )],
        Some(root_file) if root_file != expected => vec![format!(
            "{root_file}: the rules crate root must be {expected}"
        )],
        Some(root_file) => lib_rs_violations(
            root_file,
            &fs::read_to_string(workspace.join(root_file)).unwrap_or_default(),
        ),
    }
}

fn purity_violations(file: &str, text: &str) -> Vec<String> {
    tokenize(text)
        .iter()
        .filter(|token| FORBIDDEN_TOKENS.contains(&token.text.as_str()))
        .map(|token| {
            format!(
                "{file}:{}: the rules crate must not use the token {}",
                token.line, token.text
            )
        })
        .collect()
}

fn tokenize(text: &str) -> Vec<Token> {
    let chars: Vec<char> = text.chars().collect();
    let mut tokens = Vec::new();
    let mut line = 1;
    let mut i = 0;
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    while i < chars.len() {
        let c = chars[i];
        if c == '\n' {
            line += 1;
            i += 1;
        } else if c.is_whitespace() {
            i += 1;
        } else if c == '/' && chars.get(i + 1) == Some(&'/') {
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
        } else if c == '/' && chars.get(i + 1) == Some(&'*') {
            let mut depth = 0;
            while i < chars.len() {
                if chars[i] == '/' && chars.get(i + 1) == Some(&'*') {
                    depth += 1;
                    i += 2;
                } else if chars[i] == '*' && chars.get(i + 1) == Some(&'/') {
                    depth -= 1;
                    i += 2;
                    if depth == 0 {
                        break;
                    }
                } else {
                    if chars[i] == '\n' {
                        line += 1;
                    }
                    i += 1;
                }
            }
        } else if c == '"' {
            let start = i;
            i += 1;
            while i < chars.len() && chars[i] != '"' {
                if chars[i] == '\\' {
                    i += 1;
                }
                if chars.get(i) == Some(&'\n') {
                    line += 1;
                }
                i += 1;
            }
            i += 1;
            tokens.push(Token {
                text: chars[start..i.min(chars.len())].iter().collect(),
                line,
            });
        } else if c == '\'' {
            if chars.get(i + 1) == Some(&'\\') {
                i += 2;
                while i < chars.len() && chars[i] != '\'' {
                    i += 1;
                }
                i += 1;
            } else if chars.get(i + 2) == Some(&'\'') {
                i += 3;
            } else {
                i += 1;
            }
        } else if is_word(c) {
            let raw_start = if c == 'b' && chars.get(i + 1) == Some(&'r') {
                i + 1
            } else {
                i
            };
            let hashes = chars[raw_start + 1..]
                .iter()
                .take_while(|&&h| h == '#')
                .count();
            if chars[raw_start] == 'r' && chars.get(raw_start + 1 + hashes) == Some(&'"') {
                let closing: String = std::iter::once('"')
                    .chain(std::iter::repeat_n('#', hashes))
                    .collect();
                let body_start = raw_start + 2 + hashes;
                let rest: String = chars[body_start..].iter().collect();
                let end = rest.find(&closing).map_or(chars.len(), |at| {
                    body_start + rest[..at].chars().count() + closing.len()
                });
                line += chars[i..end.min(chars.len())]
                    .iter()
                    .filter(|&&n| n == '\n')
                    .count();
                tokens.push(Token {
                    text: chars[i..end.min(chars.len())].iter().collect(),
                    line,
                });
                i = end;
            } else if c == 'r'
                && chars.get(i + 1) == Some(&'#')
                && chars.get(i + 2).is_some_and(|&n| is_word(n))
            {
                i += 2;
            } else {
                let start = i;
                while i < chars.len() && is_word(chars[i]) {
                    i += 1;
                }
                tokens.push(Token {
                    text: chars[start..i].iter().collect(),
                    line,
                });
            }
        } else {
            tokens.push(Token {
                text: c.to_string(),
                line,
            });
            i += 1;
        }
    }
    tokens
}

fn rust_files(directory: &Path, found: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(directory).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            rust_files(&path, found);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            found.push(path);
        }
    }
}

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

fn cargo_metadata(directory: &Path) -> Value {
    let output = Command::new(env!("CARGO"))
        .args([
            "metadata",
            "--format-version",
            "1",
            "--no-deps",
            "--offline",
        ])
        .current_dir(directory)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "cargo metadata failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

fn workspace_packages() -> Vec<Package> {
    packages_from_metadata(&cargo_metadata(root()), root())
}

fn synthetic(name: &str, dependencies: &[&str]) -> Package {
    Package {
        name: name.to_string(),
        manifest: format!("{name}/Cargo.toml"),
        lib_root: None,
        manifest_text: format!(
            "[package]\nname = \"{name}\"\n\n[dependencies]\n{}",
            dependencies
                .iter()
                .map(|dependency| format!("{dependency} = {{ path = \"../{dependency}\" }}\n"))
                .collect::<String>()
        ),
        dependencies: dependencies
            .iter()
            .map(|dependency| Dependency {
                name: dependency.to_string(),
                rename: None,
                uses_default_features: true,
                features: Vec::new(),
            })
            .collect(),
    }
}

fn layered_workspace(label: &str, low_manifest_tail: &str, root_tail: &str) -> PathBuf {
    let directory = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("layers-{label}"));
    let _ = fs::remove_dir_all(&directory);
    for (member, package) in [("low", "prakari-rules"), ("high", "prakari")] {
        fs::create_dir_all(directory.join(member).join("src")).unwrap();
        fs::write(directory.join(member).join("src/lib.rs"), "").unwrap();
        let tail = if member == "low" {
            low_manifest_tail
        } else {
            ""
        };
        fs::write(
            directory.join(member).join("Cargo.toml"),
            format!(
                "[package]\nname = \"{package}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n{tail}"
            ),
        )
        .unwrap();
    }
    fs::write(
        directory.join("Cargo.toml"),
        format!("[workspace]\nmembers = [\"low\", \"high\"]\nresolver = \"3\"\n{root_tail}"),
    )
    .unwrap();
    directory
}

#[test]
fn every_workspace_crate_depends_only_on_lower_layers() {
    assert_eq!(
        layer_violations(&workspace_packages()),
        Vec::<String>::new()
    );
}

#[test]
fn the_rules_crate_passes_its_manifest_and_source_checks() {
    let mut files = Vec::new();
    rust_files(&root().join(RULES_SOURCES), &mut files);
    let packages = workspace_packages();
    let mut violations = manifest_purity_violations(&packages);
    for package in packages
        .iter()
        .filter(|package| package.name == RULES_PACKAGE)
    {
        violations.extend(crate_root_violations(package, root(), RULES_ROOT));
    }
    files.sort();
    for path in files {
        let name = path.strip_prefix(root()).unwrap().to_string_lossy();
        let text = fs::read_to_string(&path).unwrap();
        violations.extend(purity_violations(&name, &text));
    }
    assert_eq!(violations, Vec::<String>::new());
}

#[test]
fn a_dependency_on_a_higher_layer_is_named_with_manifest() {
    let packages = [
        synthetic("prakari-rules", &["serde", "prakari"]),
        synthetic("prakari", &[]),
        synthetic("api", &[]),
    ];
    assert_eq!(
        layer_violations(&packages),
        vec![
            "prakari-rules/Cargo.toml:6: prakari-rules (layer 0) depends on prakari (layer 1); a crate depends only on lower layers"
                .to_string()
        ]
    );
}

#[test]
fn a_dependency_on_the_same_layer_is_refused() {
    let packages = [
        synthetic("prakari-rules", &[]),
        synthetic("prakari", &[]),
        synthetic("api", &["api"]),
    ];
    assert_eq!(
        layer_violations(&packages),
        vec![
            "api/Cargo.toml:5: api (layer 2) depends on api (layer 2); a crate depends only on lower layers"
                .to_string()
        ]
    );
}

#[test]
fn a_dependency_on_a_tool_is_refused_from_every_layer_and_the_tool_itself_is_accepted() {
    let packages = [
        synthetic("prakari-rules", &["prakari-complexity"]),
        synthetic("prakari", &["prakari-complexity"]),
        synthetic("api", &["prakari-complexity"]),
        synthetic("prakari-complexity", &[]),
    ];
    let refusal = |package: &str| {
        format!(
            "{package}/Cargo.toml:5: {package} depends on the tool prakari-complexity; no crate may depend on a tool"
        )
    };
    assert_eq!(
        layer_violations(&packages),
        vec![refusal("prakari-rules"), refusal("prakari"), refusal("api"),]
    );
}

#[test]
fn a_dependency_on_a_lower_layer_is_accepted() {
    let packages = [
        synthetic("prakari-rules", &[]),
        synthetic("prakari", &["prakari-rules"]),
        synthetic("api", &["prakari"]),
    ];
    assert_eq!(layer_violations(&packages), Vec::<String>::new());
}

#[test]
fn a_workspace_member_missing_from_the_table_is_named() {
    let packages = [
        synthetic("prakari-rules", &[]),
        synthetic("prakari", &[]),
        synthetic("api", &[]),
        synthetic("prakari-extra", &[]),
    ];
    assert_eq!(
        layer_violations(&packages),
        vec![
            "prakari-extra/Cargo.toml:2: workspace member \"prakari-extra\" is not in LAYERS"
                .to_string()
        ]
    );
}

#[test]
fn a_table_entry_that_is_no_workspace_member_is_named() {
    let packages = [synthetic("prakari-rules", &[]), synthetic("prakari", &[])];
    let found = layer_violations(&packages);
    assert_eq!(found.len(), 1);
    let rest = found[0].strip_prefix("tests/it/layers.rs:").unwrap();
    let (line, message) = rest.split_once(": ").unwrap();
    assert_eq!(
        message,
        "LAYERS names \"api\", which is not a workspace member"
    );
    let table_line = include_str!("layers.rs")
        .lines()
        .nth(line.parse::<usize>().unwrap() - 1)
        .unwrap();
    assert!(table_line.contains("\"api\""));
}

#[test]
fn a_dependency_on_a_workspace_crate_outside_the_table_is_named() {
    let packages = [
        synthetic("prakari-rules", &[]),
        synthetic("prakari", &[]),
        synthetic("api", &["prakari-extra"]),
        synthetic("prakari-extra", &[]),
    ];
    assert_eq!(
        layer_violations(&packages),
        vec![
            "api/Cargo.toml:5: workspace dependency \"prakari-extra\" is not in LAYERS".to_string(),
            "prakari-extra/Cargo.toml:2: workspace member \"prakari-extra\" is not in LAYERS"
                .to_string()
        ]
    );
}

#[test]
fn metadata_json_is_read_into_packages_with_dependency_package_names() {
    let root_path = Path::new("/work");
    let metadata = json!({"packages": [{
        "name": "prakari-rules",
        "manifest_path": "/work/crates/rules/Cargo.toml",
        "dependencies": [
            {"name": "prakari", "rename": "base", "path": "/work", "kind": null},
            {"name": "serde", "rename": null, "path": null, "kind": "dev", "uses_default_features": false, "features": ["derive", "alloc"]}
        ]
    }]});
    let packages = packages_from_metadata(&metadata, root_path);
    assert_eq!(packages.len(), 1);
    assert_eq!(packages[0].manifest, "crates/rules/Cargo.toml");
    let names: Vec<&str> = packages[0]
        .dependencies
        .iter()
        .map(|dependency| dependency.name.as_str())
        .collect();
    assert_eq!(names, vec!["prakari", "serde"]);
    assert_eq!(packages[0].dependencies[0].rename.as_deref(), Some("base"));
    assert_eq!(packages[0].dependencies[1].rename, None);
    assert!(packages[0].dependencies[0].uses_default_features);
    assert!(packages[0].dependencies[0].features.is_empty());
    assert!(!packages[0].dependencies[1].uses_default_features);
    assert_eq!(
        packages[0].dependencies[1].features,
        vec!["derive", "alloc"]
    );
}

#[test]
fn a_failure_whose_manifest_line_cannot_be_found_names_the_manifest_and_says_so() {
    let metadata = json!({"packages": [
        {
            "name": "prakari-rules",
            "manifest_path": "/work/crates/rules/Cargo.toml",
            "dependencies": [{"name": "prakari", "rename": null, "path": "/work"}]
        },
        {"name": "prakari", "manifest_path": "/work/Cargo.toml", "dependencies": []}
    ]});
    let packages = packages_from_metadata(&metadata, Path::new("/work"));
    let found: Vec<String> = layer_violations(&packages)
        .into_iter()
        .filter(|message| !message.starts_with("tests/it/layers.rs"))
        .collect();
    assert_eq!(
        found,
        vec![
            "crates/rules/Cargo.toml: prakari-rules (layer 0) depends on prakari (layer 1); a crate depends only on lower layers (the dependency's line was not found in the manifest)"
                .to_string()
        ]
    );
}

#[test]
fn every_dependency_spelling_cargo_accepts_is_seen_by_the_layer_check() {
    let cases: [(&str, &str, &str, usize); 9] = [
        (
            "no-spaces",
            "[dependencies]\nprakari={path=\"../high\"}\n",
            "",
            6,
        ),
        (
            "spaced-inline",
            "[dependencies]\nprakari = { path = \"../high\" }\n",
            "",
            6,
        ),
        (
            "own-table",
            "[dependencies.prakari]\npath=\"../high\"\n",
            "",
            5,
        ),
        (
            "renamed",
            "[dependencies]\nbase = { path = \"../high\", package = \"prakari\" }\n",
            "",
            6,
        ),
        (
            "renamed-table",
            "[dependencies.base]\npath = \"../high\"\npackage = \"prakari\"\n",
            "",
            5,
        ),
        (
            "workspace-inherited",
            "[dependencies]\nprakari.workspace = true\n",
            "[workspace.dependencies]\nprakari = { path = \"high\" }\n",
            6,
        ),
        (
            "dev-dependency",
            "[dev-dependencies]\nprakari = { path = \"../high\" }\n",
            "",
            6,
        ),
        (
            "build-dependency",
            "[build-dependencies]\nprakari = { path = \"../high\" }\n",
            "",
            6,
        ),
        (
            "target-specific",
            "[target.'cfg(unix)'.dependencies]\nprakari = { path = \"../high\" }\n",
            "",
            6,
        ),
    ];
    for (label, low_tail, root_tail, line) in cases {
        let directory = layered_workspace(label, low_tail, root_tail);
        let packages = packages_from_metadata(&cargo_metadata(&directory), &directory);
        let violations: Vec<String> = layer_violations(&packages)
            .into_iter()
            .filter(|message| !message.contains(": LAYERS names"))
            .collect();
        assert_eq!(
            violations,
            vec![format!(
                "low/Cargo.toml:{line}: prakari-rules (layer 0) depends on prakari (layer 1); a crate depends only on lower layers"
            )],
            "{label}"
        );
    }
}

fn rules_manifest(dependencies: &[(&str, bool, &[&str])]) -> Package {
    Package {
        name: RULES_PACKAGE.to_string(),
        manifest: "crates/rules/Cargo.toml".to_string(),
        lib_root: None,
        manifest_text: format!(
            "[package]\nname = \"prakari-rules\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n\n[dependencies]\n{}",
            dependencies
                .iter()
                .map(|(name, _, _)| format!("{name} = \"1\"\n"))
                .collect::<String>()
        ),
        dependencies: dependencies
            .iter()
            .map(|(name, defaults, features)| Dependency {
                name: name.to_string(),
                rename: None,
                uses_default_features: *defaults,
                features: features.iter().map(|feature| feature.to_string()).collect(),
            })
            .collect(),
    }
}

#[test]
fn the_rules_crate_depends_only_on_serde_chrono_and_ts_rs_with_default_features_off() {
    let accepted = rules_manifest(&[
        ("serde", false, &["derive", "alloc"]),
        ("chrono", false, &[]),
        ("ts-rs", true, &["no-serde-warnings"]),
    ]);
    assert_eq!(
        manifest_purity_violations(&[accepted]),
        Vec::<String>::new()
    );
    let alloc_only = rules_manifest(&[("chrono", false, &["alloc"])]);
    assert_eq!(
        manifest_purity_violations(&[alloc_only]),
        Vec::<String>::new()
    );
    let refused = rules_manifest(&[
        ("rusqlite", false, &[]),
        ("chrono", true, &[]),
        ("serde", true, &["derive"]),
        ("ts-rs", true, &[]),
    ]);
    let clock = rules_manifest(&[("chrono", false, &["clock"])]);
    let clock_and_alloc = rules_manifest(&[("chrono", false, &["alloc", "std"])]);
    assert_eq!(
        manifest_purity_violations(&[refused, clock, clock_and_alloc]),
        vec![
            "crates/rules/Cargo.toml:8: the rules crate may depend only on serde, chrono and ts-rs, not rusqlite".to_string(),
            "crates/rules/Cargo.toml:9: the rules crate must set default-features = false on chrono".to_string(),
            "crates/rules/Cargo.toml:10: the rules crate must set default-features = false on serde".to_string(),
            "crates/rules/Cargo.toml:8: the rules crate may enable only the alloc feature of chrono, not clock".to_string(),
            "crates/rules/Cargo.toml:8: the rules crate may enable only the alloc feature of chrono, not std".to_string(),
        ]
    );
}

#[test]
fn a_rules_dependency_is_checked_through_cargo_metadata_in_every_spelling() {
    let cases: [(&str, &str, usize, &str); 6] = [
        (
            "sql-no-spaces",
            "[dependencies]\nrusqlite={version=\"0.41\"}\n",
            6,
            "the rules crate may depend only on serde, chrono and ts-rs, not rusqlite",
        ),
        (
            "sql-table",
            "[dependencies.rusqlite]\nversion = \"0.41\"\n",
            5,
            "the rules crate may depend only on serde, chrono and ts-rs, not rusqlite",
        ),
        (
            "runtime-renamed",
            "[dependencies]\nrt = { version = \"1\", package = \"tokio\" }\n",
            6,
            "the rules crate may depend only on serde, chrono and ts-rs, not tokio",
        ),
        (
            "web-dev",
            "[dev-dependencies]\naxum = \"0.8\"\n",
            6,
            "the rules crate may depend only on serde, chrono and ts-rs, not axum",
        ),
        (
            "chrono-defaults",
            "[dependencies]\nchrono = \"0.4\"\n",
            6,
            "the rules crate must set default-features = false on chrono",
        ),
        (
            "chrono-clock",
            "[dependencies]\nchrono = { version = \"0.4\", default-features = false, features = [\"clock\"] }\n",
            6,
            "the rules crate may enable only the alloc feature of chrono, not clock",
        ),
    ];
    for (label, tail, line, body) in cases {
        let directory = layered_workspace(label, tail, "");
        let packages = packages_from_metadata(&cargo_metadata(&directory), &directory);
        assert_eq!(
            manifest_purity_violations(&packages),
            vec![format!("low/Cargo.toml:{line}: {body}")],
            "{label}"
        );
    }
    let accepted = layered_workspace(
        "chrono-alloc",
        "[dependencies]\nchrono = { version = \"0.4\", default-features = false, features = [\"alloc\"] }\nserde = { version = \"1\", default-features = false, features = [\"derive\", \"alloc\"] }\n",
        "",
    );
    let packages = packages_from_metadata(&cargo_metadata(&accepted), &accepted);
    assert_eq!(manifest_purity_violations(&packages), Vec::<String>::new());
}

fn declares(what: &str) -> String {
    format!("crates/rules/src/lib.rs: the rules crate must declare {what}")
}

#[test]
fn lib_rs_declares_no_std_outside_tests_and_the_ts_feature() {
    let file = "crates/rules/src/lib.rs";
    let good = format!("{NO_STD_ATTRIBUTE}\n{FORBID_UNSAFE}\n{EXTERN_ALLOC}\n");
    assert_eq!(lib_rs_violations(file, &good), Vec::<String>::new());
    let reordered =
        format!("{FORBID_UNSAFE}\n{NO_STD_ATTRIBUTE}\n{EXTERN_ALLOC}\npub fn a() {{}}\n");
    assert_eq!(lib_rs_violations(file, &reordered), Vec::<String>::new());
    let spaced = "#![cfg_attr( not( any( test, feature = \"ts\" ) ), no_std )]\n#![forbid(unsafe_code)]\nextern crate alloc;\n";
    assert_eq!(lib_rs_violations(file, spaced), Vec::<String>::new());

    let cases: Vec<(&str, String, Vec<String>)> = vec![
        (
            "weakened",
            format!("#![cfg_attr(not(test), no_std)]\n{FORBID_UNSAFE}\n{EXTERN_ALLOC}\n"),
            vec![declares(NO_STD_ATTRIBUTE)],
        ),
        (
            "another feature name",
            format!(
                "#![cfg_attr(not(any(test, feature = \"tz\")), no_std)]\n{FORBID_UNSAFE}\n{EXTERN_ALLOC}\n"
            ),
            vec![declares(NO_STD_ATTRIBUTE)],
        ),
        (
            "no alloc",
            format!("{NO_STD_ATTRIBUTE}\n{FORBID_UNSAFE}\n"),
            vec![declares(EXTERN_ALLOC)],
        ),
        (
            "no forbid",
            format!("{NO_STD_ATTRIBUTE}\n{EXTERN_ALLOC}\n"),
            vec![declares(FORBID_UNSAFE)],
        ),
        (
            "outer attribute",
            format!(
                "{FORBID_UNSAFE}\n{EXTERN_ALLOC}\n#[cfg_attr(not(any(test, feature = \"ts\")), no_std)]\n"
            ),
            vec![declares(NO_STD_ATTRIBUTE)],
        ),
        (
            "attribute after an item",
            format!("{FORBID_UNSAFE}\n{EXTERN_ALLOC}\npub fn a() {{}}\n{NO_STD_ATTRIBUTE}\n"),
            vec![declares(NO_STD_ATTRIBUTE)],
        ),
        (
            "block comment",
            format!(
                "/*\n{NO_STD_ATTRIBUTE}\n*/\n{FORBID_UNSAFE}\n{EXTERN_ALLOC}\npub fn p() {{ println!(\"x\"); }}\n"
            ),
            vec![declares(NO_STD_ATTRIBUTE)],
        ),
        (
            "line comment",
            format!("// {NO_STD_ATTRIBUTE}\n{FORBID_UNSAFE}\n{EXTERN_ALLOC}\n"),
            vec![declares(NO_STD_ATTRIBUTE)],
        ),
        (
            "multi-line string",
            format!(
                "{FORBID_UNSAFE}\n{EXTERN_ALLOC}\nconst A: &str = \"\n{NO_STD_ATTRIBUTE}\n\";\n"
            ),
            vec![declares(NO_STD_ATTRIBUTE)],
        ),
        (
            "forbid in a comment",
            format!("{NO_STD_ATTRIBUTE}\n/* {FORBID_UNSAFE} */\n{EXTERN_ALLOC}\n"),
            vec![declares(FORBID_UNSAFE)],
        ),
        (
            "alloc in a string",
            format!("{NO_STD_ATTRIBUTE}\n{FORBID_UNSAFE}\nconst A: &str = \"{EXTERN_ALLOC}\";\n"),
            vec![declares(EXTERN_ALLOC)],
        ),
        (
            "empty",
            String::new(),
            vec![
                declares(NO_STD_ATTRIBUTE),
                declares(FORBID_UNSAFE),
                declares(EXTERN_ALLOC),
            ],
        ),
    ];
    for (label, text, expected) in cases {
        assert_eq!(lib_rs_violations(file, &text), expected, "{label}");
    }
}

#[test]
fn the_crate_root_must_be_src_lib_rs_so_the_scan_reads_every_file_cargo_compiles() {
    let good = format!("{NO_STD_ATTRIBUTE}\n{FORBID_UNSAFE}\n{EXTERN_ALLOC}\n");
    let leaking = "extern crate alloc;\npub fn p() { println!(\"x\"); }\n";
    for (label, lib_path, root_file) in [
        ("moved-root-in-src", "src/root.rs", "low/src/root.rs"),
        (
            "moved-root-outside-src",
            "outside/root.rs",
            "low/outside/root.rs",
        ),
    ] {
        let directory = layered_workspace(label, &format!("[lib]\npath = \"{lib_path}\"\n"), "");
        fs::write(directory.join("low/src/lib.rs"), &good).unwrap();
        fs::create_dir_all(directory.join("low/outside")).unwrap();
        fs::write(directory.join(root_file), leaking).unwrap();
        let packages = packages_from_metadata(&cargo_metadata(&directory), &directory);
        let rules = packages
            .iter()
            .find(|package| package.name == RULES_PACKAGE)
            .unwrap();
        assert_eq!(rules.lib_root.as_deref(), Some(root_file), "{label}");
        let expected = vec![format!(
            "{root_file}: the rules crate root must be low/src/lib.rs"
        )];
        assert_eq!(
            crate_root_violations(rules, &directory, "low/src/lib.rs"),
            expected,
            "{label}"
        );
        fs::write(directory.join(root_file), &good).unwrap();
        assert_eq!(
            crate_root_violations(rules, &directory, "low/src/lib.rs"),
            expected,
            "{label}: a root with the attributes is still the wrong root"
        );
        assert_eq!(
            manifest_purity_violations(&packages),
            vec!["low/Cargo.toml:6: the rules crate must not set a [lib] path".to_string()],
            "{label}"
        );
    }
    let directory = layered_workspace("default-root", "", "");
    fs::write(directory.join("low/src/lib.rs"), leaking).unwrap();
    let packages = packages_from_metadata(&cargo_metadata(&directory), &directory);
    let rules = packages
        .iter()
        .find(|package| package.name == RULES_PACKAGE)
        .unwrap();
    assert_eq!(
        crate_root_violations(rules, &directory, "low/src/lib.rs"),
        vec![
            "low/src/lib.rs: the rules crate must declare #![cfg_attr(not(any(test, feature = \"ts\")), no_std)]"
                .to_string(),
            "low/src/lib.rs: the rules crate must declare #![forbid(unsafe_code)]".to_string(),
        ]
    );
    fs::write(directory.join("low/src/lib.rs"), &good).unwrap();
    assert_eq!(
        crate_root_violations(rules, &directory, "low/src/lib.rs"),
        Vec::<String>::new()
    );
    assert_eq!(manifest_purity_violations(&packages), Vec::<String>::new());
    let no_lib = Package {
        lib_root: None,
        ..synthetic(RULES_PACKAGE, &[])
    };
    assert_eq!(
        crate_root_violations(&no_lib, &directory, "low/src/lib.rs"),
        vec!["prakari-rules/Cargo.toml: the rules crate has no lib target".to_string()]
    );
}

#[test]
fn a_lib_path_key_is_refused_in_every_spelling() {
    let cases: [(&str, &str, usize); 4] = [
        ("[lib]\npath = \"x.rs\"\n", "", 2),
        ("[lib]\nname = \"a\"\npath=\"x.rs\"\n", "", 3),
        ("lib.path = \"x.rs\"\n", "", 1),
        (
            "[lib]\nname = \"a\"\n\n[dependencies]\npath = \"x\"\n",
            "",
            0,
        ),
    ];
    for (text, _, line) in cases {
        let mut package = rules_manifest(&[]);
        package.manifest_text = text.to_string();
        let expected = if line == 0 {
            Vec::new()
        } else {
            vec![format!(
                "crates/rules/Cargo.toml:{line}: the rules crate must not set a [lib] path"
            )]
        };
        assert_eq!(manifest_purity_violations(&[package]), expected, "{text}");
    }
}

fn assert_tokens(text: &str, expected: &[(usize, &str)]) {
    let wanted: Vec<String> = expected
        .iter()
        .map(|(line, token)| {
            format!(
                "crates/rules/src/lib.rs:{line}: the rules crate must not use the token {token}"
            )
        })
        .collect();
    assert_eq!(
        purity_violations("crates/rules/src/lib.rs", text),
        wanted,
        "{text}"
    );
}

#[test]
fn the_token_std_is_refused_anywhere_but_comments_and_strings() {
    let cases: [(&str, &[(usize, &str)]); 8] = [
        ("extern crate std;\n", &[(1, "std")]),
        ("use std as s;\n", &[(1, "std")]),
        ("use r#std::fs;\n", &[(1, "std")]),
        (
            "#[cfg(feature = \"ts\")]\nfn f() { std::fs::read(\"x\"); }\n",
            &[(2, "std")],
        ),
        ("pub fn a() { ::std::println!(\"x\"); }\n", &[(1, "std")]),
        (
            "use m::{self, std};\npub use core::{fmt, std::io};\n",
            &[(1, "std"), (2, "std")],
        ),
        (
            "pub fn a(std: u8) -> u8 { std }\n",
            &[(1, "std"), (1, "std")],
        ),
        ("use alloc::vec::Vec;\nuse core::fmt;\n#![no_std]\n", &[]),
    ];
    for (text, expected) in cases {
        assert_tokens(text, expected);
    }
}

#[test]
fn ts_rs_file_writers_are_refused() {
    assert_tokens(
        "#[ts(export_all)]\nstruct A;\n#[ts(export_all_to = \"x\")]\nstruct B;\n#[ts(export)]\nstruct C;\n#[ts(export_to = \"y\")]\nstruct D;\nfn f() { C::export(); D::export_to(\"z\"); }\n",
        &[
            (1, "export_all"),
            (3, "export_all_to"),
            (5, "export"),
            (7, "export_to"),
            (9, "export"),
            (9, "export_to"),
        ],
    );
}

#[test]
fn source_from_outside_the_scanned_tree_is_refused() {
    assert_tokens(
        "include!(\"../x.rs\");\nconst A: &str = include_str!(\"x\");\nconst B: &[u8] = include_bytes!(\"x\");\n#[path = \"../x.rs\"]\nmod m;\n#[cfg_attr(test, path = \"y.rs\")]\nmod n;\n",
        &[
            (1, "include"),
            (2, "include_str"),
            (3, "include_bytes"),
            (4, "path"),
            (6, "path"),
        ],
    );
}

#[test]
fn a_function_named_now_or_today_is_not_refused() {
    assert_tokens(
        "pub fn now(today: u8) -> u8 { today }\npub fn a() { let _ = now(1); let _ = Foo::today(); }\n",
        &[],
    );
}

#[test]
fn comments_strings_and_raw_strings_do_not_carry_the_std_token() {
    let text = "// use std::fs;\n/* use std::{fs, io}; /* nested */ std::env */\n/// std::io::stdin()\npub fn a(now: u64) -> &'static str { let _ = '\\n'; let _ = 'x'; \"std::fs Utc::now\" }\npub fn b<'a>(x: &'a str) -> &'a str { r#\"use std::io; export_all\"# ; x }\n";
    assert_tokens(text, &[]);
}

#[test]
fn a_violation_after_a_multi_line_comment_and_string_keeps_its_line() {
    let text = "/* one\ntwo */\nconst S: &str = \"a\nb\";\nuse std::fs;\n";
    assert_tokens(text, &[(5, "std")]);
}
