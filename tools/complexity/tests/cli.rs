use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const SHAPES: &str = "fn plain() {}

fn guarded(a: bool, b: bool) {
    if a && b {}
}

mod inner {
    pub fn pick(n: u8) -> u8 {
        match n {
            0 => 1,
            _ => 2,
        }
    }
}

struct Holder;

impl Holder {
    fn looped(&self, items: &[bool]) {
        for item in items {
            if *item {}
        }
    }
}

trait Shape {
    fn required(&self);

    fn provided(&self, a: bool) {
        if a {}
    }
}
";

fn scratch(label: &str) -> PathBuf {
    let directory = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("complexity-{label}"));
    let _ = fs::remove_dir_all(&directory);
    fs::create_dir_all(&directory).unwrap();
    directory
}

fn run(arguments: &[&Path]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_prakari-complexity"))
        .args(arguments)
        .output()
        .unwrap()
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn every_function_and_method_is_listed_with_its_path_line_and_score() {
    let directory = scratch("shapes");
    let file = directory.join("shapes.rs");
    fs::write(&file, SHAPES).unwrap();
    let output = run(&[&file]);
    let name = file.display();
    assert!(output.status.success());
    assert_eq!(
        stdout(&output),
        format!(
            "{name}:1 plain 0\n{name}:3 guarded 2\n{name}:8 inner::pick 1\n{name}:19 Holder::looped 3\n{name}:29 Shape::provided 1\n"
        )
    );
}

#[test]
fn a_directory_lists_its_rust_files_sorted_by_file_then_line_and_skips_other_files() {
    let directory = scratch("directory");
    fs::create_dir_all(directory.join("sub")).unwrap();
    fs::write(directory.join("b.rs"), "fn second() {}\nfn third() {}\n").unwrap();
    fs::write(directory.join("sub/a.rs"), "fn nested() {}\n").unwrap();
    fs::write(directory.join("notes.txt"), "fn not_rust(").unwrap();
    let output = run(&[&directory]);
    let name = directory.display();
    assert!(output.status.success());
    assert_eq!(
        stdout(&output),
        format!("{name}/b.rs:1 second 0\n{name}/b.rs:2 third 0\n{name}/sub/a.rs:1 nested 0\n")
    );
}

#[test]
fn a_file_that_fails_to_parse_is_named_and_the_exit_is_non_zero() {
    let directory = scratch("syntax");
    let good = directory.join("good.rs");
    let bad = directory.join("bad.rs");
    fs::write(&good, "fn fine() {}\n").unwrap();
    fs::write(&bad, "fn broken( {\n").unwrap();
    let output = run(&[&bad, &good]);
    assert!(!output.status.success());
    assert!(stderr(&output).starts_with(&format!("{}:1:", bad.display())));
    assert_eq!(stdout(&output), format!("{}:1 fine 0\n", good.display()));
}

#[test]
fn a_path_that_does_not_exist_is_named_and_the_exit_is_non_zero() {
    let missing = scratch("missing").join("absent.rs");
    let output = run(&[&missing]);
    assert!(!output.status.success());
    assert!(stderr(&output).starts_with(&format!("{}:", missing.display())));
}

#[test]
fn no_argument_prints_usage_and_exits_with_two() {
    let output = run(&[]);
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(
        stderr(&output),
        "usage: scripts/complexity <path.rs|dir>...\n"
    );
}

#[test]
fn a_function_whose_macro_could_not_be_scored_says_so_in_its_row() {
    let directory = scratch("macro");
    let file = directory.join("macro.rs");
    fs::write(
        &file,
        "fn guarded(a: u8) {\n    matches!(a, 1 | 2 if a > 1);\n}\n",
    )
    .unwrap();
    let output = run(&[&file]);
    assert_eq!(
        stdout(&output),
        format!("{}:1 guarded 0 (macro not scored)\n", file.display())
    );
}

#[test]
fn methods_and_trait_defaults_calling_themselves_through_self_score_the_recursion_but_a_free_fn_does_not()
 {
    let directory = scratch("recursion");
    let file = directory.join("recursion.rs");
    fs::write(
        &file,
        "struct T;\nimpl T {\n    fn rec(&self) { self.rec() }\n}\ntrait U {\n    fn deep(&self) { self.deep() }\n}\nfn free(t: &T) { t.free() }\n",
    )
    .unwrap();
    let output = run(&[&file]);
    assert_eq!(
        stdout(&output),
        format!(
            "{0}:3 T::rec 1\n{0}:6 U::deep 1\n{0}:8 free 0\n",
            file.display()
        )
    );
}
