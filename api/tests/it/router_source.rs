use std::collections::BTreeSet;
use std::path::Path;

pub(super) fn composed_router() -> String {
    let app = include_str!("../../src/app.rs");
    let mut body = function_body(app, "pub fn router(").to_owned();
    let app_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/app");
    for (call, module) in merged_route_modules(&body) {
        let source = std::fs::read_to_string(app_dir.join(format!("{module}.rs")))
            .unwrap_or_else(|err| panic!("failed to read src/app/{module}.rs: {err}"));
        let routes = extract_route_calls(&source);
        assert!(
            !routes.is_empty(),
            "src/app/{module}.rs merged in router() declares no routes"
        );
        body = body.replace(&call, &routes);
    }
    assert!(
        !body.contains(".merge("),
        "unexpanded .merge( call left in composed_router()"
    );
    body
}

pub(super) fn declared_query_routes() -> BTreeSet<String> {
    let app = include_str!("../../src/app.rs");
    let router_body = function_body(app, "pub fn router(");
    let app_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/app");
    let mut routes = BTreeSet::new();
    collect_query_routes(router_body, &mut routes);
    for (_, module) in merged_route_modules(router_body) {
        let source = std::fs::read_to_string(app_dir.join(format!("{module}.rs")))
            .unwrap_or_else(|err| panic!("failed to read src/app/{module}.rs: {err}"));
        for body in api_routes_function_bodies(&source) {
            collect_query_routes(body, &mut routes);
        }
    }
    routes
}

fn merged_route_modules(body: &str) -> Vec<(String, String)> {
    let mut found = Vec::new();
    let mut offset = 0;
    while let Some(pos) = body[offset..].find(".merge(") {
        let start = offset + pos;
        let after = &body[start + ".merge(".len()..];
        let end = find_matching_paren(after).expect("unbalanced .merge( in router()");
        let inner = after[..end].trim();
        let module = inner
            .split_once("::routes(")
            .unwrap_or_else(|| panic!("unexpected .merge({inner}) in router()"))
            .0
            .trim()
            .to_string();
        let full = body[start..start + ".merge(".len() + end + 1].to_string();
        found.push((full, module));
        offset = start + ".merge(".len() + end + 1;
    }
    found
}

fn extract_route_calls(source: &str) -> String {
    let mut out = String::new();
    for body in api_routes_function_bodies(source) {
        let mut offset = 0;
        while offset < body.len() {
            let next_route = body[offset..].find(".route(").map(|p| (p, ".route("));
            let next_query = body[offset..]
                .find(".query_route(")
                .map(|p| (p, ".query_route("));
            let Some((rel, marker)) = (match (next_route, next_query) {
                (Some(a), Some(b)) => Some(if a.0 <= b.0 { a } else { b }),
                (Some(a), None) => Some(a),
                (None, Some(b)) => Some(b),
                (None, None) => None,
            }) else {
                break;
            };
            let start = offset + rel;
            let after = &body[start + marker.len()..];
            let end = find_matching_paren(after).expect("unbalanced route call");
            out.push_str("\n        .route(");
            out.push_str(&after[..end]);
            out.push(')');
            offset = start + marker.len() + end + 1;
        }
    }
    out
}

fn collect_query_routes(body: &str, out: &mut BTreeSet<String>) {
    for chunk in body.split(".query_route(").skip(1) {
        let path = chunk
            .trim_start()
            .strip_prefix('"')
            .and_then(|rest| rest.split('"').next())
            .expect("query_route path must be a string literal");
        out.insert(format!("/api{path}"));
    }
}

fn api_routes_function_bodies(source: &str) -> Vec<&str> {
    let mut bodies = Vec::new();
    let mut offset = 0;
    while let Some(pos) = source[offset..].find("-> ApiRoutes") {
        let abs = offset + pos;
        let after = &source[abs + "-> ApiRoutes".len()..];
        let Some((_, rest)) = after.split_once('{') else {
            break;
        };
        let Some((body, _)) = rest.split_once("\n}") else {
            break;
        };
        bodies.push(body);
        offset = abs + "-> ApiRoutes".len();
    }
    bodies
}

fn find_matching_paren(text: &str) -> Option<usize> {
    let mut depth = 1usize;
    let mut in_string = false;
    let mut escape = false;
    for (index, ch) in text.char_indices() {
        if in_string {
            if escape {
                escape = false;
            } else if ch == '\\' {
                escape = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }
        match ch {
            '"' => in_string = true,
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => {}
        }
    }
    None
}

fn function_body<'a>(source: &'a str, signature: &str) -> &'a str {
    source
        .split_once(signature)
        .unwrap()
        .1
        .split_once('{')
        .unwrap()
        .1
        .split_once("\n}")
        .unwrap()
        .0
}
