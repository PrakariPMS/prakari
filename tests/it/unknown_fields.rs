use std::fs;
use std::path::{Path, PathBuf};

const TOLERATES_UNKNOWN_FIELDS: &[&str] = &[];

#[derive(Debug, PartialEq)]
enum Kind {
    Struct,
    Enum,
}

#[derive(Debug, PartialEq)]
enum Shape {
    Named,
    Tuple,
    Unit,
}

struct Item {
    file: String,
    name: String,
    kind: Kind,
    attributes: String,
    delimiter: Option<char>,
    inside: String,
}

struct Variant {
    name: String,
    shape: Shape,
}

#[derive(Debug, PartialEq)]
struct Extractor {
    name: String,
    in_result: bool,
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

fn sources() -> Vec<(String, String)> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    rust_files(&root.join("src"), &mut files);
    rust_files(&root.join("crates/rules/src"), &mut files);
    rust_files(&root.join("api/src"), &mut files);
    files.sort();
    files
        .into_iter()
        .map(|path| {
            let name = path
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .into_owned();
            (name, fs::read_to_string(&path).unwrap())
        })
        .collect()
}

fn matching_close(text: &str, open_at: usize) -> usize {
    let mut depth = 0usize;
    for (offset, character) in text[open_at..].char_indices() {
        match character {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                depth -= 1;
                if depth == 0 {
                    return open_at + offset;
                }
            }
            _ => {}
        }
    }
    text.len() - 1
}

fn identifier(text: &str) -> String {
    text.chars()
        .take_while(|c| c.is_alphanumeric() || *c == '_')
        .collect()
}

fn skip_visibility(text: &str) -> &str {
    let Some(rest) = text.strip_prefix("pub") else {
        return text;
    };
    let rest = rest.trim_start();
    if rest.starts_with('(') {
        rest[matching_close(rest, 0) + 1..].trim_start()
    } else {
        rest
    }
}

fn skip_attributes(mut text: &str) -> (&str, String) {
    let mut attributes = String::new();
    while text.starts_with("#[") {
        let close = matching_close(text, 1);
        attributes.push_str(&text[..=close]);
        attributes.push('\n');
        text = text[close + 1..].trim_start();
    }
    (text, attributes)
}

struct Scan {
    items: Vec<Item>,
    unrecognised: Vec<String>,
}

fn items_in(file: &str, text: &str) -> Vec<Item> {
    scan(file, text).items
}

fn scan(file: &str, text: &str) -> Scan {
    let mut items = Vec::new();
    let mut unrecognised = Vec::new();
    let mut at = 0;
    while let Some(found) = text[at..].find("#[") {
        let start = at + found;
        let (rest, attributes) = skip_attributes(&text[start..]);
        at = text.len() - rest.len();
        if !attributes.contains("Deserialize") {
            continue;
        }
        let declaration = skip_visibility(rest);
        let (kind, after_keyword) = if let Some(after) = declaration.strip_prefix("struct ") {
            (Kind::Struct, after)
        } else if let Some(after) = declaration.strip_prefix("enum ") {
            (Kind::Enum, after)
        } else {
            unrecognised.push(format!("{file} {}", identifier(declaration)));
            continue;
        };
        let name = identifier(after_keyword.trim_start());
        let after_name = &after_keyword.trim_start()[name.len()..];
        let Some(open) = after_name.find(['{', '(', ';']) else {
            continue;
        };
        let delimiter = after_name[open..].chars().next().unwrap();
        let inside = if delimiter == ';' {
            String::new()
        } else {
            let close = matching_close(after_name, open);
            after_name[open + 1..close].to_string()
        };
        items.push(Item {
            file: file.to_string(),
            name,
            kind,
            attributes,
            delimiter: Some(delimiter),
            inside,
        });
    }
    Scan {
        items,
        unrecognised,
    }
}

fn deserialized_items() -> Vec<Item> {
    sources()
        .iter()
        .flat_map(|(file, text)| items_in(file, text))
        .collect()
}

fn variants(item: &Item) -> Vec<Variant> {
    let mut pieces = Vec::new();
    let mut depth = 0usize;
    let mut start = 0;
    for (index, character) in item.inside.char_indices() {
        match character {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth -= 1,
            ',' if depth == 0 => {
                pieces.push(&item.inside[start..index]);
                start = index + 1;
            }
            _ => {}
        }
    }
    pieces.push(&item.inside[start..]);
    pieces
        .into_iter()
        .filter_map(|piece| {
            let (piece, _) = skip_attributes(piece.trim());
            let name = identifier(piece);
            if name.is_empty() {
                return None;
            }
            let shape = match piece[name.len()..].trim_start().chars().next() {
                Some('{') => Shape::Named,
                Some('(') => Shape::Tuple,
                _ => Shape::Unit,
            };
            Some(Variant { name, shape })
        })
        .collect()
}

fn denies(item: &Item) -> bool {
    item.attributes.contains("deny_unknown_fields")
}

fn has_named_fields(item: &Item) -> bool {
    match item.kind {
        Kind::Struct => item.delimiter == Some('{'),
        Kind::Enum => variants(item)
            .iter()
            .any(|variant| variant.shape == Shape::Named),
    }
}

fn is_tagged(item: &Item) -> bool {
    item.attributes.replace(' ', "").contains("tag=")
}

fn unit_variants(item: &Item) -> Vec<String> {
    variants(item)
        .into_iter()
        .filter(|variant| variant.shape == Shape::Unit)
        .map(|variant| variant.name)
        .collect()
}

fn missing_deny(items: &[Item], exempt: &[&str]) -> Vec<String> {
    items
        .iter()
        .filter(|item| has_named_fields(item) && !denies(item))
        .map(|item| format!("{} {}", item.file, item.name))
        .filter(|label| {
            !exempt
                .iter()
                .any(|name| label.ends_with(&format!(" {name}")))
        })
        .collect()
}

fn tagged_unit_variants(items: &[Item]) -> Vec<String> {
    items
        .iter()
        .filter(|item| item.kind == Kind::Enum && is_tagged(item))
        .flat_map(|item| {
            unit_variants(item)
                .into_iter()
                .map(move |variant| format!("{} {}::{}", item.file, item.name, variant))
        })
        .collect()
}

fn last_path_segment(text: &str) -> String {
    let path: String = text
        .chars()
        .take_while(|c| c.is_alphanumeric() || *c == '_' || *c == ':')
        .collect();
    path.rsplit("::").next().unwrap_or("").to_string()
}

fn json_extractors(text: &str) -> Vec<Extractor> {
    text.match_indices("Json<")
        .map(|(index, _)| {
            let before = &text[..index];
            let is_strict = before.ends_with("Strict")
                && !before[..before.len() - "Strict".len()]
                    .ends_with(|c: char| c.is_ascii_alphanumeric() || c == '_');
            let in_result = if is_strict {
                true
            } else {
                before.trim_end_matches("axum::").ends_with("Result<")
            };
            Extractor {
                name: last_path_segment(&text[index + "Json<".len()..]),
                in_result,
            }
        })
        .collect()
}

fn has_manual_deserialize_impl(text: &str) -> bool {
    text.match_indices("Deserialize").any(|(index, word)| {
        let mut rest = &text[index + word.len()..];
        if rest.starts_with('<') {
            let Some(close) = rest.find('>') else {
                return false;
            };
            rest = &rest[close + 1..];
        }
        rest.trim_start()
            .strip_prefix("for")
            .is_some_and(|after| !after.starts_with(|c: char| c.is_alphanumeric() || c == '_'))
    })
}

fn unscannable_declarations(file: &str, text: &str) -> Vec<String> {
    let mut found = Vec::new();
    if text.contains("macro_rules!") && text.contains("Deserialize") {
        found.push(format!("{file} macro_rules mentioning Deserialize"));
    }
    if has_manual_deserialize_impl(text) {
        found.push(format!("{file} manual Deserialize impl"));
    }
    for other in scan(file, text).unrecognised {
        found.push(format!(
            "{other} carries Deserialize but is not a struct or enum"
        ));
    }
    found
}

#[test]
fn every_deserialized_struct_and_enum_with_fields_rejects_unknown_fields() {
    assert_eq!(
        missing_deny(&deserialized_items(), TOLERATES_UNKNOWN_FIELDS),
        Vec::<String>::new()
    );
}

#[test]
fn no_tagged_deserialized_enum_has_a_unit_variant() {
    assert_eq!(
        tagged_unit_variants(&deserialized_items()),
        Vec::<String>::new()
    );
}

#[test]
fn the_scan_sees_the_request_types_it_guards() {
    let names: Vec<String> = deserialized_items().into_iter().map(|i| i.name).collect();
    for expected in [
        "CoreCommandPayload",
        "ToothRange",
        "UndoAppointmentEventRequest",
        "HoursSubjectRequest",
        "ChartCommandRequest",
        "Request",
        "PermissionsQuery",
        "ChartStateQuery",
        "ChartSummaryQuery",
    ] {
        assert!(names.iter().any(|name| name == expected), "{expected}");
    }
}

#[test]
fn every_get_query_struct_is_scanned_and_rejects_unknown_parameters() {
    let queries: Vec<Item> = deserialized_items()
        .into_iter()
        .filter(|item| item.file.starts_with("api/src/app") && item.name.ends_with("Query"))
        .collect();
    assert_eq!(queries.len(), 39);
    assert!(queries.iter().all(denies));
}

#[test]
fn every_json_body_extractor_names_a_scanned_type_and_answers_a_rejection_as_malformed() {
    let names: Vec<String> = deserialized_items().into_iter().map(|i| i.name).collect();
    let mut bodies = 0;
    for (file, text) in sources() {
        for extractor in json_extractors(&text) {
            let scanned = names.contains(&extractor.name);
            if scanned {
                bodies += 1;
                assert!(extractor.in_result, "{file} {}", extractor.name);
            } else {
                assert!(
                    !extractor.name.ends_with("Request"),
                    "{file} {}",
                    extractor.name
                );
            }
        }
    }
    assert!(bodies >= 25, "{bodies}");
}

#[test]
fn no_source_declares_a_request_type_the_scan_cannot_see() {
    for (file, text) in sources() {
        assert_eq!(unscannable_declarations(&file, &text), Vec::<String>::new());
    }
}

fn fixture_items(text: &str) -> Vec<Item> {
    items_in("fixture.rs", text)
}

fn fixture_names(text: &str) -> Vec<String> {
    fixture_items(text).into_iter().map(|i| i.name).collect()
}

#[test]
fn a_derive_list_split_over_several_lines_is_recognised() {
    let items = fixture_items(
        r##"
#[derive(
    Debug,
    Clone,
    Deserialize,
)]
pub struct Split {
    pub a: String,
}
"##,
    );
    assert_eq!(
        missing_deny(&items, &[]),
        vec!["fixture.rs Split".to_string()]
    );
}

#[test]
fn a_pub_crate_struct_is_a_struct_with_fields_not_an_enum() {
    let items = fixture_items(
        r##"
#[derive(Deserialize)]
pub(crate) struct Narrow {
    a: String,
}

#[derive(Deserialize)]
pub(in crate::inner) struct Narrower {
    a: String,
}
"##,
    );
    assert_eq!(items[0].kind, Kind::Struct);
    assert_eq!(items[1].kind, Kind::Struct);
    assert_eq!(
        missing_deny(&items, &[]),
        vec![
            "fixture.rs Narrow".to_string(),
            "fixture.rs Narrower".to_string()
        ]
    );
}

#[test]
fn a_struct_inside_a_nested_module_is_recognised_whatever_its_indentation() {
    let items = fixture_items(
        r##"
mod outer {
    mod inner {
        #[derive(Deserialize)]
        pub struct Deep {
            a: String,
        }

        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        pub struct Guarded {
            a: String,
        }
    }
}
"##,
    );
    assert_eq!(
        missing_deny(&items, &[]),
        vec!["fixture.rs Deep".to_string()]
    );
    assert_eq!(
        fixture_names("mod m { #[derive(Deserialize)] struct One { a: u8 } }"),
        vec!["One"]
    );
}

#[test]
fn a_derive_inside_cfg_attr_is_recognised() {
    let items = fixture_items(
        r##"
#[cfg_attr(feature = x, derive(Debug, Deserialize))]
struct Gated {
    a: String,
}
"##,
    );
    assert_eq!(
        missing_deny(&items, &[]),
        vec!["fixture.rs Gated".to_string()]
    );
}

#[test]
fn deny_unknown_fields_and_field_attributes_do_not_hide_or_split_a_struct() {
    let items = fixture_items(
        r##"
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Guarded {
    #[serde(default)]
    a: Option<String>,
}

#[derive(Deserialize)]
struct Open {
    #[serde(default)]
    a: Option<String>,
}
"##,
    );
    assert_eq!(
        missing_deny(&items, &[]),
        vec!["fixture.rs Open".to_string()]
    );
}

#[test]
fn tuple_and_unit_structs_and_enums_without_fields_need_no_deny() {
    let items = fixture_items(
        r##"
#[derive(Deserialize)]
struct Wrapper(String);

#[derive(Deserialize)]
struct Marker;

#[derive(Deserialize)]
enum Plain {
    A,
    B(u8),
}
"##,
    );
    assert_eq!(items.len(), 3);
    assert_eq!(missing_deny(&items, &[]), Vec::<String>::new());
}

#[test]
fn an_enum_with_a_struct_variant_needs_deny_even_when_the_variant_is_empty() {
    let items = fixture_items(
        r##"
#[derive(Deserialize)]
#[serde(tag = kind)]
enum Subject {
    Office {},
    Provider { id: String },
}
"##,
    );
    assert_eq!(
        missing_deny(&items, &[]),
        vec!["fixture.rs Subject".to_string()]
    );
}

#[test]
fn a_type_named_in_the_exemption_list_is_not_reported_and_others_still_are() {
    let items = fixture_items(
        r##"
#[derive(Deserialize)]
struct Lenient {
    a: String,
}

#[derive(Deserialize)]
struct Strict {
    a: String,
}
"##,
    );
    assert_eq!(
        missing_deny(&items, &["Lenient"]),
        vec!["fixture.rs Strict".to_string()]
    );
}

#[test]
fn a_tagged_enum_unit_variant_is_found_through_attributes_and_nested_commas() {
    let items = fixture_items(
        r##"
#[derive(Deserialize)]
#[serde(tag = command, rename_all = snake_case)]
enum Command {
    #[serde(rename = a)]
    Bare,
    WithFields { a: Vec<(u8, u8)>, b: u8 },
    Tupled(Vec<(u8, u8)>),
    Other,
}

#[derive(Deserialize)]
enum Untagged {
    Bare,
}
"##,
    );
    assert_eq!(
        tagged_unit_variants(&items),
        vec![
            "fixture.rs Command::Bare".to_string(),
            "fixture.rs Command::Other".to_string()
        ]
    );
}

#[test]
fn json_extractors_are_found_in_every_spelling_and_flagged_when_not_in_a_result() {
    let text = r##"
async fn a(body: Result<Json<One>, JsonRejection>) {}
async fn b(body: Result<axum::Json<Two>, JsonRejection>) {}
async fn c(Json(body): Json<Three>) {}
async fn d(Json(body): axum::Json<Four>) {}
async fn e(body: Json<Five>) {}
async fn f() -> Result<Json<Six>, ApiError> {}
async fn g(body: Json<payload::Seven>) {}
async fn h(body: Result<Json<payload::Eight>, JsonRejection>) {}
async fn i(body: Result<Json<crate::a::Nine>, JsonRejection>) {}
async fn j(StrictJson(body): StrictJson<Ten>) {}
async fn k(StrictJson(body): super::StrictJson<payload::Eleven>) {}
async fn l(body: NotStrictJson<Twelve>) {}
"##;
    let found: Vec<(String, bool)> = json_extractors(text)
        .into_iter()
        .map(|e| (e.name, e.in_result))
        .collect();
    let expected: Vec<(String, bool)> = [
        ("One", true),
        ("Two", true),
        ("Three", false),
        ("Four", false),
        ("Five", false),
        ("Six", true),
        ("Seven", false),
        ("Eight", true),
        ("Nine", true),
        ("Ten", true),
        ("Eleven", true),
        ("Twelve", false),
    ]
    .into_iter()
    .map(|(name, wrapped)| (name.to_string(), wrapped))
    .collect();
    assert_eq!(found, expected);
}

fn reported(text: &str) -> Vec<String> {
    unscannable_declarations("f.rs", text)
}

#[test]
fn a_macro_rules_mentioning_deserialize_is_reported() {
    assert_eq!(
        reported("macro_rules! make { () => { #[derive(Deserialize)] struct S { a: u8 } } }"),
        vec!["f.rs macro_rules mentioning Deserialize"]
    );
    assert_eq!(
        reported("macro_rules! make { () => { struct S; } }"),
        Vec::<String>::new()
    );
}

#[test]
fn a_hand_written_deserialize_impl_is_reported_whatever_its_lifetime_name_or_spacing() {
    for text in [
        "impl<'de> Deserialize<'de> for S {}",
        "impl<'a> Deserialize<'a> for S {}",
        "impl<'de> serde::Deserialize<'de>\n    for S {}",
        "impl<'de> Deserialize<'de>   \t for S {}",
        "impl<'de> Deserialize< 'de > for S {}",
    ] {
        assert_eq!(
            reported(text),
            vec!["f.rs manual Deserialize impl"],
            "{text}"
        );
    }
    for text in [
        "fn f<T: DeserializeOwned>() {}",
        "fn f<'a, T: Deserialize<'a>>() {}",
        "use serde::Deserialize;\nfn format() {}",
    ] {
        assert_eq!(reported(text), Vec::<String>::new(), "{text}");
    }
}

#[test]
fn a_deserialize_attribute_on_anything_but_a_struct_or_enum_is_reported() {
    assert_eq!(
        reported("make_request!(#[derive(Debug, Deserialize)] Thing);"),
        vec!["f.rs Thing carries Deserialize but is not a struct or enum"]
    );
    assert_eq!(
        reported("#[derive(Deserialize)]\nunion U { a: u8 }"),
        vec!["f.rs union carries Deserialize but is not a struct or enum"]
    );
    assert_eq!(
        reported("#[derive(Deserialize)]\nstruct S { a: u8 }"),
        Vec::<String>::new()
    );
}
