use proc_macro2::{TokenStream, TokenTree};
use syn::parse::Parser;
use syn::punctuated::Punctuated;
use syn::visit::{self, Visit};
use syn::{BinOp, Expr, Token};

const BRANCHING_KEYWORDS: &[&str] = &["if", "match", "for", "while", "loop"];
const DOUBLED_OPERATORS: &[char] = &['&', '|'];

#[derive(Debug, PartialEq, Eq)]
pub struct Score {
    pub points: u32,
    pub macro_unscored: bool,
}

struct Scorer<'a> {
    function: &'a str,
    owner: Option<&'a str>,
    recurses: bool,
    nesting: u32,
    points: u32,
    macro_unscored: bool,
}

pub fn score(function: &str, owner: Option<&str>, body: &syn::Block) -> Score {
    let mut scorer = Scorer {
        function,
        owner,
        recurses: false,
        nesting: 0,
        points: 0,
        macro_unscored: false,
    };
    scorer.visit_block(body);
    Score {
        points: scorer.points + u32::from(scorer.recurses),
        macro_unscored: scorer.macro_unscored,
    }
}

impl Scorer<'_> {
    fn structural(&mut self) {
        self.points += 1 + self.nesting;
    }

    fn nested(&mut self, walk: impl FnOnce(&mut Self)) {
        self.nesting += 1;
        walk(self);
        self.nesting -= 1;
    }

    fn branch(&mut self, node: &syn::ExprIf) {
        self.visit_expr(&node.cond);
        self.nested(|me| me.visit_block(&node.then_branch));
        match node.else_branch.as_ref().map(|(_, expr)| &**expr) {
            Some(Expr::If(next)) => {
                self.points += 1;
                self.branch(next);
            }
            Some(other) => {
                self.points += 1;
                self.nested(|me| me.visit_expr(other));
            }
            None => {}
        }
    }

    fn calls_itself(&self, call: &syn::ExprCall) -> bool {
        let Expr::Path(path) = &*call.func else {
            return false;
        };
        let names: Vec<String> = path
            .path
            .segments
            .iter()
            .map(|segment| segment.ident.to_string())
            .collect();
        match names.as_slice() {
            [only] => only == self.function,
            [first, .., name] if matches!(first.as_str(), "crate" | "self" | "super") => {
                name == self.function
            }
            [.., owner, name] => {
                name == self.function && (owner == "Self" || self.owner == Some(owner.as_str()))
            }
            [] => false,
        }
    }

    fn calls_itself_by_method(&self, call: &syn::ExprMethodCall) -> bool {
        self.owner.is_some()
            && call.method == self.function
            && matches!(&*call.receiver, Expr::Path(path) if path.path.is_ident("self"))
    }
}

fn logical_operators<'a>(
    expr: &'a Expr,
    operators: &mut Vec<&'a BinOp>,
    leaves: &mut Vec<&'a Expr>,
) {
    match expr {
        Expr::Binary(binary) if matches!(binary.op, BinOp::And(_) | BinOp::Or(_)) => {
            logical_operators(&binary.left, operators, leaves);
            operators.push(&binary.op);
            logical_operators(&binary.right, operators, leaves);
        }
        other => leaves.push(other),
    }
}

fn operator_runs(operators: &[&BinOp]) -> u32 {
    let changes = operators
        .windows(2)
        .filter(|pair| std::mem::discriminant(pair[0]) != std::mem::discriminant(pair[1]))
        .count();
    1 + changes as u32
}

fn mentions_branching(tokens: TokenStream) -> bool {
    let mut previous_operator = None;
    for tree in tokens {
        let operator = match &tree {
            TokenTree::Ident(ident) if BRANCHING_KEYWORDS.contains(&ident.to_string().as_str()) => {
                return true;
            }
            TokenTree::Group(group) if mentions_branching(group.stream()) => return true,
            TokenTree::Punct(punct) if DOUBLED_OPERATORS.contains(&punct.as_char()) => {
                Some(punct.as_char())
            }
            _ => None,
        };
        if operator.is_some() && operator == previous_operator {
            return true;
        }
        previous_operator = operator;
    }
    false
}

impl<'ast> Visit<'ast> for Scorer<'_> {
    fn visit_item(&mut self, _: &'ast syn::Item) {}

    fn visit_expr_if(&mut self, node: &'ast syn::ExprIf) {
        self.structural();
        self.branch(node);
    }

    fn visit_expr_match(&mut self, node: &'ast syn::ExprMatch) {
        self.structural();
        self.visit_expr(&node.expr);
        self.nested(|me| node.arms.iter().for_each(|arm| me.visit_arm(arm)));
    }

    fn visit_expr_for_loop(&mut self, node: &'ast syn::ExprForLoop) {
        self.structural();
        self.visit_expr(&node.expr);
        self.nested(|me| me.visit_block(&node.body));
    }

    fn visit_expr_while(&mut self, node: &'ast syn::ExprWhile) {
        self.structural();
        self.visit_expr(&node.cond);
        self.nested(|me| me.visit_block(&node.body));
    }

    fn visit_expr_loop(&mut self, node: &'ast syn::ExprLoop) {
        self.structural();
        self.nested(|me| me.visit_block(&node.body));
    }

    fn visit_local(&mut self, node: &'ast syn::Local) {
        let Some(init) = &node.init else { return };
        self.visit_expr(&init.expr);
        if let Some((_, diverge)) = &init.diverge {
            self.structural();
            self.nested(|me| me.visit_expr(diverge));
        }
    }

    fn visit_expr_closure(&mut self, node: &'ast syn::ExprClosure) {
        self.nested(|me| visit::visit_expr_closure(me, node));
    }

    fn visit_expr_binary(&mut self, node: &'ast syn::ExprBinary) {
        if !matches!(node.op, BinOp::And(_) | BinOp::Or(_)) {
            visit::visit_expr_binary(self, node);
            return;
        }
        let mut operators = Vec::new();
        let mut leaves = Vec::new();
        logical_operators(&node.left, &mut operators, &mut leaves);
        operators.push(&node.op);
        logical_operators(&node.right, &mut operators, &mut leaves);
        self.points += operator_runs(&operators);
        leaves.into_iter().for_each(|leaf| self.visit_expr(leaf));
    }

    fn visit_expr_break(&mut self, node: &'ast syn::ExprBreak) {
        self.points += u32::from(node.label.is_some());
        visit::visit_expr_break(self, node);
    }

    fn visit_expr_continue(&mut self, node: &'ast syn::ExprContinue) {
        self.points += u32::from(node.label.is_some());
    }

    fn visit_expr_call(&mut self, node: &'ast syn::ExprCall) {
        self.recurses |= self.calls_itself(node);
        visit::visit_expr_call(self, node);
    }

    fn visit_expr_method_call(&mut self, node: &'ast syn::ExprMethodCall) {
        self.recurses |= self.calls_itself_by_method(node);
        visit::visit_expr_method_call(self, node);
    }

    fn visit_macro(&mut self, node: &'ast syn::Macro) {
        let parsed = Punctuated::<Expr, Token![,]>::parse_terminated.parse2(node.tokens.clone());
        match parsed {
            Ok(arguments) => arguments
                .iter()
                .for_each(|argument| self.visit_expr(argument)),
            Err(_) => self.macro_unscored |= mentions_branching(node.tokens.clone()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn points(source: &str) -> u32 {
        scored(source).points
    }

    fn scored(source: &str) -> Score {
        let function: syn::ItemFn = syn::parse_str(source).unwrap();
        score(&function.sig.ident.to_string(), None, &function.block)
    }

    fn method_points(owner: &str, source: &str) -> u32 {
        let method: syn::ImplItemFn = syn::parse_str(source).unwrap();
        score(&method.sig.ident.to_string(), Some(owner), &method.block).points
    }

    #[test]
    fn a_function_with_no_branching_scores_zero() {
        assert_eq!(points("fn f() -> i32 { 1 }"), 0);
    }

    #[test]
    fn if_else_if_else_scores_one_each() {
        assert_eq!(
            points("fn f(a: i32) { if a == 1 {} else if a == 2 {} else if a == 3 {} else {} }"),
            4
        );
    }

    #[test]
    fn if_let_and_a_single_match_each_score_one() {
        assert_eq!(points("fn f(a: Option<i32>) { if let Some(_) = a {} }"), 1);
        assert_eq!(points("fn f(a: i32) { match a { 1 => {}, _ => {} } }"), 1);
    }

    #[test]
    fn loops_score_one_each_and_a_while_let_too() {
        assert_eq!(points("fn f() { for _ in 0..1 {} }"), 1);
        assert_eq!(points("fn f() { while true {} }"), 1);
        assert_eq!(
            points("fn f(a: Option<i32>) { while let Some(_) = a {} }"),
            1
        );
        assert_eq!(points("fn f() { loop {} }"), 1);
    }

    #[test]
    fn let_else_scores_one_and_nests_its_else_block() {
        assert_eq!(
            points("fn f(a: Option<i32>) { let Some(_) = a else { return }; }"),
            1
        );
        assert_eq!(
            points("fn f(a: Option<i32>) { let Some(_) = a else { if true {} return }; }"),
            3
        );
    }

    #[test]
    fn nesting_adds_its_depth_to_each_structure() {
        assert_eq!(
            points("fn f() { for _ in 0..1 { if true { if true {} } } }"),
            6
        );
    }

    #[test]
    fn a_closure_raises_nesting_without_an_increment() {
        assert_eq!(
            points("fn f() { let g = || { if true { 1 } else { 2 } }; }"),
            3
        );
        assert_eq!(points("fn f() { let g = || 1; }"), 0);
    }

    #[test]
    fn a_plain_break_or_continue_is_free_and_a_labelled_one_scores_one() {
        assert_eq!(points("fn f() { for _ in 0..1 { if true { break; } } }"), 3);
        assert_eq!(
            points("fn f() { for _ in 0..1 { if true { continue; } } }"),
            3
        );
        assert_eq!(
            points("fn f() { 'a: for _ in 0..1 { if true { break 'a; } } }"),
            4
        );
        assert_eq!(
            points("fn f() { 'a: for _ in 0..1 { if true { continue 'a; } } }"),
            4
        );
    }

    #[test]
    fn each_run_of_like_boolean_operators_scores_one() {
        assert_eq!(
            points("fn f(a: bool, b: bool, c: bool, d: bool) -> bool { a && b && c || d }"),
            2
        );
        assert_eq!(
            points("fn f(a: bool, b: bool, c: bool) -> bool { a && b && c }"),
            1
        );
        assert_eq!(
            points("fn f(a: bool, b: bool, c: bool) -> bool { a || b && c }"),
            2
        );
        assert_eq!(
            points("fn f(a: bool, b: bool, c: bool) -> bool { a && (b || c) }"),
            2
        );
    }

    #[test]
    fn a_direct_call_to_itself_scores_one() {
        assert_eq!(
            points("fn f(n: u32) -> u32 { if n == 0 { 0 } else { f(n - 1) } }"),
            3
        );
        assert_eq!(points("fn f(n: u32) -> u32 { Self::f(n) }"), 1);
        assert_eq!(points("fn f(n: u32) -> u32 { g(n) }"), 0);
    }

    #[test]
    fn a_method_calling_itself_through_self_scores_one_for_the_recursion() {
        assert_eq!(
            method_points("T", "fn rec(&self) { if x { self.rec() } }"),
            2
        );
        assert_eq!(method_points("T", "fn rec(&self) { self.other() }"), 0);
        assert_eq!(method_points("T", "fn rec(&self) { other.rec() }"), 0);
    }

    #[test]
    fn a_function_recursing_several_times_scores_the_recursion_once() {
        assert_eq!(
            method_points(
                "T",
                "fn rec(&self) { self.rec(); self.rec(); T::rec(self); }"
            ),
            1
        );
        assert_eq!(points("fn f() { f(); f(); }"), 1);
    }

    #[test]
    fn a_path_call_recurses_when_its_owner_is_the_impl_type_or_a_crate_path() {
        assert_eq!(method_points("T", "fn rec() { T::rec() }"), 1);
        assert_eq!(method_points("T", "fn rec() { Self::rec() }"), 1);
        assert_eq!(method_points("T", "fn rec() { crate::a::rec() }"), 1);
        assert_eq!(method_points("T", "fn rec() { a::T::rec() }"), 1);
        assert_eq!(method_points("T", "fn rec() { U::rec() }"), 0);
        assert_eq!(method_points("T", "fn rec() { T::other() }"), 0);
        assert_eq!(points("fn rec() { U::rec() }"), 0);
    }

    #[test]
    fn an_else_if_adds_one_without_nesting_and_keeps_its_body_at_the_if_depth() {
        assert_eq!(
            points(
                "fn f(a: bool, b: bool, c: bool) { for _ in 0..1 { if a { } else if b { if c { } } } }"
            ),
            7
        );
    }

    #[test]
    fn a_nested_fn_does_not_count_toward_the_outer_fn() {
        assert_eq!(points("fn f() { fn g() { if true {} } }"), 0);
    }

    #[test]
    fn a_try_operator_is_free() {
        assert_eq!(points("fn f() -> Option<i32> { let a = g()?; Some(a) }"), 0);
    }

    #[test]
    fn branching_inside_a_macro_is_scored() {
        assert_eq!(
            points("fn f(a: bool) { assert!(if a { true } else { false }); }"),
            2
        );
        assert_eq!(
            points("fn f(a: bool, b: bool) { println!(\"{}\", a && b); }"),
            1
        );
    }

    #[test]
    fn an_unparsable_macro_with_branching_is_marked_and_one_without_is_not() {
        let marked = scored("fn f(a: u8) { matches!(a, 1 | 2 if a > 1); }");
        assert_eq!(
            marked,
            Score {
                points: 0,
                macro_unscored: true
            }
        );
        let doubled = scored("fn f(a: u8) { m!(a => a && a); }");
        assert!(doubled.macro_unscored);
        assert!(scored("fn f(a: u8) { m!(a => [loop]); }").macro_unscored);
        let plain = scored("fn f(a: u8) { matches!(a, 1 | 2); }");
        assert_eq!(
            plain,
            Score {
                points: 0,
                macro_unscored: false
            }
        );
    }

    #[test]
    fn campbells_sum_of_primes_scores_seven() {
        assert_eq!(
            points(
                "fn sum_of_primes(max: u32) -> u32 {
                    let mut total = 0;
                    'outer: for i in 1..=max {
                        for j in 2..i {
                            if i % j == 0 { continue 'outer; }
                        }
                        total += i;
                    }
                    total
                }"
            ),
            7
        );
    }
}
