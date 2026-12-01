pub(super) fn composed_router() -> String {
    let app = include_str!("../../src/app.rs");
    let mut body = function_body(app, "pub fn router(").to_owned();
    for (merge, source) in [
        (
            ".merge(ledger::routes())",
            include_str!("../../src/app/ledger.rs"),
        ),
        (
            ".merge(claims::routes())",
            include_str!("../../src/app/claims.rs"),
        ),
    ] {
        assert_eq!(body.matches(merge).count(), 1, "expected one {merge}");
        let feature = function_body(source, "fn routes(");
        let routes = feature.trim().strip_prefix("Router::new()").unwrap();
        body = body.replace(merge, routes);
    }
    body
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
