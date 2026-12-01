mod score;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use syn::visit::{self, Visit};

struct Row {
    file: String,
    line: usize,
    name: String,
    score: String,
}

struct Collector<'a> {
    file: &'a str,
    scope: Vec<String>,
    owner: Option<String>,
    rows: Vec<Row>,
}

impl Collector<'_> {
    fn record(&mut self, ident: &syn::Ident, owned: bool, body: &syn::Block) {
        let mut parts = self.scope.clone();
        parts.push(ident.to_string());
        let scored = score::score(
            &ident.to_string(),
            self.owner.as_deref().filter(|_| owned),
            body,
        );
        let score = match scored.macro_unscored {
            true => format!("{} (macro not scored)", scored.points),
            false => scored.points.to_string(),
        };
        self.rows.push(Row {
            file: self.file.to_string(),
            line: ident.span().start().line,
            name: parts.join("::"),
            score,
        });
    }

    fn within(&mut self, name: String, walk: impl FnOnce(&mut Self)) {
        self.scope.push(name);
        walk(self);
        self.scope.pop();
    }
}

impl<'ast> Visit<'ast> for Collector<'_> {
    fn visit_item_fn(&mut self, item: &'ast syn::ItemFn) {
        self.record(&item.sig.ident, false, &item.block);
        self.within(item.sig.ident.to_string(), |me| {
            visit::visit_item_fn(me, item)
        });
    }

    fn visit_item_mod(&mut self, item: &'ast syn::ItemMod) {
        self.within(item.ident.to_string(), |me| visit::visit_item_mod(me, item));
    }

    fn visit_item_impl(&mut self, item: &'ast syn::ItemImpl) {
        let name = type_name(&item.self_ty);
        let outer = self.owner.replace(name.clone());
        self.within(name, |me| visit::visit_item_impl(me, item));
        self.owner = outer;
    }

    fn visit_impl_item_fn(&mut self, item: &'ast syn::ImplItemFn) {
        self.record(&item.sig.ident, true, &item.block);
        self.within(item.sig.ident.to_string(), |me| {
            visit::visit_impl_item_fn(me, item)
        });
    }

    fn visit_item_trait(&mut self, item: &'ast syn::ItemTrait) {
        let outer = self.owner.replace(item.ident.to_string());
        self.within(item.ident.to_string(), |me| {
            visit::visit_item_trait(me, item)
        });
        self.owner = outer;
    }

    fn visit_trait_item_fn(&mut self, item: &'ast syn::TraitItemFn) {
        if let Some(block) = &item.default {
            self.record(&item.sig.ident, true, block);
        }
        self.within(item.sig.ident.to_string(), |me| {
            visit::visit_trait_item_fn(me, item)
        });
    }
}

fn type_name(ty: &syn::Type) -> String {
    match ty {
        syn::Type::Path(path) => path
            .path
            .segments
            .last()
            .map_or_else(|| "_".to_string(), |segment| segment.ident.to_string()),
        _ => "_".to_string(),
    }
}

fn rust_files(path: &Path, found: &mut Vec<PathBuf>) -> std::io::Result<()> {
    if path.is_dir() {
        for entry in fs::read_dir(path)? {
            rust_files(&entry?.path(), found)?;
        }
    } else if path.is_file() {
        found.push(path.to_path_buf());
    } else {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "no such file or directory",
        ));
    }
    Ok(())
}

fn expand(arguments: &[String]) -> (Vec<PathBuf>, Vec<String>) {
    let mut files = Vec::new();
    let mut failures = Vec::new();
    for argument in arguments {
        let mut found = Vec::new();
        match rust_files(Path::new(argument), &mut found) {
            Ok(()) => files.extend(found.into_iter().filter(|file| {
                file.extension().is_some_and(|extension| extension == "rs")
                    || Path::new(argument).is_file()
            })),
            Err(error) => failures.push(format!("{argument}: {error}")),
        }
    }
    files.sort();
    files.dedup();
    (files, failures)
}

fn rows_of(file: &Path) -> Result<Vec<Row>, String> {
    let name = file.display().to_string();
    let text = fs::read_to_string(file).map_err(|error| format!("{name}: {error}"))?;
    let syntax = syn::parse_file(&text).map_err(|error| {
        let start = error.span().start();
        format!("{name}:{}:{}: {error}", start.line, start.column + 1)
    })?;
    let mut collector = Collector {
        file: &name,
        scope: Vec::new(),
        owner: None,
        rows: Vec::new(),
    };
    collector.visit_file(&syntax);
    collector.rows.sort_by_key(|row| row.line);
    Ok(collector.rows)
}

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    if arguments.is_empty() {
        eprintln!("usage: scripts/complexity <path.rs|dir>...");
        return ExitCode::from(2);
    }
    let (files, mut failures) = expand(&arguments);
    for file in files {
        match rows_of(&file) {
            Ok(rows) => {
                for row in rows {
                    println!("{}:{} {} {}", row.file, row.line, row.name, row.score);
                }
            }
            Err(failure) => failures.push(failure),
        }
    }
    for failure in &failures {
        eprintln!("{failure}");
    }
    if failures.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
