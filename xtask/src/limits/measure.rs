//! Sizes of files and functions, read from their syntax.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Result, anyhow};
use proc_macro2::{TokenStream, TokenTree};
use syn::spanned::Spanned;
use syn::visit::{self, Visit};

use crate::source::SourceFile;

/// Whether an attribute list keeps the item out of everything but tests.
fn only_in_tests(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(|attr| {
        if attr
            .path()
            .segments
            .last()
            .is_some_and(|s| s.ident == "test")
        {
            return true;
        }
        let syn::Meta::List(list) = &attr.meta else {
            return false;
        };
        let condition = list.tokens.to_string().replace(' ', "");
        list.path.is_ident("cfg") && (condition == "test" || condition.starts_with("all(test,"))
    })
}

/// Files only tests compile: those in a `tests`, `examples` or `benches`
/// folder, `tests.rs` and `*_tests.rs`, and what a `#[cfg(test)] mod name;`
/// pulls in.
pub fn test_only(files: &[SourceFile]) -> BTreeSet<String> {
    let mut modules = Vec::new();
    for file in files {
        let folder = child_folder(&file.rel);
        for item in &file.ast.items {
            if let syn::Item::Mod(m) = item
                && m.content.is_none()
                && only_in_tests(&m.attrs)
            {
                modules.push(format!("{folder}/{}", m.ident));
            }
        }
    }
    let by_place = |rel: &str| {
        let mut parts = rel.split('/').rev();
        let name = parts.next().unwrap_or_default();
        name == "tests.rs"
            || name.ends_with("_tests.rs")
            || parts.any(|p| matches!(p, "tests" | "examples" | "benches"))
    };
    files
        .iter()
        .map(|f| &f.rel)
        .filter(|rel| {
            by_place(rel)
                || modules.iter().any(|m| {
                    rel.strip_prefix(m.as_str())
                        .is_some_and(|rest| rest == ".rs" || rest.starts_with('/'))
                })
        })
        .cloned()
        .collect()
}

/// Where the `mod name;` items of a file live.
fn child_folder(rel: &str) -> String {
    let (folder, name) = rel.rsplit_once('/').unwrap_or(("", rel));
    match name {
        "lib.rs" | "main.rs" | "mod.rs" => folder.to_owned(),
        _ => rel.trim_end_matches(".rs").to_owned(),
    }
}

/// Lines of a file. A production file does not count its inline test modules.
pub fn file_lines(file: &SourceFile, test: bool) -> usize {
    let all = file.text.lines().count();
    if test {
        return all;
    }
    let tests: usize = file
        .ast
        .items
        .iter()
        .filter_map(|item| match item {
            syn::Item::Mod(m) if m.content.is_some() && only_in_tests(&m.attrs) => Some(m.span()),
            _ => None,
        })
        .map(|span| span.end().line - span.start().line + 1)
        .sum();
    all - tests
}

/// The three numbers of one function.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Measure {
    pub lines: usize,
    pub branches: usize,
    pub depth: usize,
}

/// Every production function of a file by name (`Type::name` for a method).
/// Two of the same name, such as one per operating system, count as the
/// larger of the two.
pub fn functions(file: &SourceFile) -> Result<BTreeMap<String, Measure>> {
    let tokens: TokenStream = file
        .text
        .parse()
        .map_err(|err| anyhow!("{}: {err}", file.rel))?;
    let mut code = BTreeSet::new();
    code_lines(tokens, &mut code);
    let mut found = Functions {
        code,
        owner: Vec::new(),
        out: BTreeMap::new(),
    };
    found.visit_file(&file.ast);
    Ok(found.out)
}

/// Lines that hold code: not blank and not only a comment. A doc comment is
/// an attribute to the parser, but never stands inside a function.
fn code_lines(tokens: TokenStream, out: &mut BTreeSet<usize>) {
    for tree in tokens {
        if let TokenTree::Group(group) = &tree {
            out.insert(group.span_open().start().line);
            code_lines(group.stream(), out);
            out.insert(group.span_close().end().line);
        } else {
            out.extend(tree.span().start().line..=tree.span().end().line);
        }
    }
}

struct Functions {
    code: BTreeSet<usize>,
    owner: Vec<String>,
    out: BTreeMap<String, Measure>,
}

impl Functions {
    fn add(&mut self, sig: &syn::Signature, body: &syn::Block, attrs: &[syn::Attribute]) {
        if only_in_tests(attrs) {
            return;
        }
        let first = body.brace_token.span.open().start().line;
        let last = body.brace_token.span.close().end().line;
        let mut inside = Body {
            branches: 1,
            ..Body::default()
        };
        inside.visit_block(body);
        let name = sig.ident.to_string();
        self.owner.push(name);
        let entry = self.out.entry(self.owner.join("::")).or_default();
        entry.lines = entry
            .lines
            .max(self.code.range(first..=last).count().saturating_sub(2));
        entry.branches = entry.branches.max(inside.branches);
        entry.depth = entry.depth.max(inside.deepest);
        // Functions declared inside this one are measured on their own.
        for stmt in &body.stmts {
            if let syn::Stmt::Item(item) = stmt {
                self.visit_item(item);
            }
        }
        self.owner.pop();
    }
}

impl<'ast> Visit<'ast> for Functions {
    fn visit_item_fn(&mut self, node: &'ast syn::ItemFn) {
        self.add(&node.sig, &node.block, &node.attrs);
    }
    fn visit_impl_item_fn(&mut self, node: &'ast syn::ImplItemFn) {
        self.add(&node.sig, &node.block, &node.attrs);
    }
    fn visit_trait_item_fn(&mut self, node: &'ast syn::TraitItemFn) {
        if let Some(body) = &node.default {
            self.add(&node.sig, body, &node.attrs);
        }
    }
    fn visit_item_mod(&mut self, node: &'ast syn::ItemMod) {
        if !only_in_tests(&node.attrs) {
            visit::visit_item_mod(self, node);
        }
    }
    fn visit_item_trait(&mut self, node: &'ast syn::ItemTrait) {
        self.owner.push(node.ident.to_string());
        visit::visit_item_trait(self, node);
        self.owner.pop();
    }
    fn visit_item_impl(&mut self, node: &'ast syn::ItemImpl) {
        if only_in_tests(&node.attrs) {
            return;
        }
        let name = match &*node.self_ty {
            syn::Type::Path(path) => path.path.segments.last().map(|s| s.ident.to_string()),
            _ => None,
        };
        self.owner.push(name.unwrap_or_else(|| "_".to_owned()));
        visit::visit_item_impl(self, node);
        self.owner.pop();
    }
}

/// Counts branches and depth in one body. A closure counts for the function
/// it stands in, because it is read there.
#[derive(Default)]
struct Body {
    branches: usize,
    depth: usize,
    deepest: usize,
}

impl Body {
    fn deeper(&mut self, inside: impl FnOnce(&mut Self)) {
        self.depth += 1;
        self.deepest = self.deepest.max(self.depth);
        inside(self);
        self.depth -= 1;
    }
}

impl<'ast> Visit<'ast> for Body {
    fn visit_item(&mut self, _: &'ast syn::Item) {}

    fn visit_expr_if(&mut self, node: &'ast syn::ExprIf) {
        self.branches += 1;
        self.visit_expr(&node.cond);
        self.deeper(|s| s.visit_block(&node.then_branch));
        match node.else_branch.as_ref().map(|(_, e)| &**e) {
            // `else if` is as deep as the `if` before it.
            Some(syn::Expr::If(next)) => self.visit_expr_if(next),
            Some(other) => self.deeper(|s| s.visit_expr(other)),
            None => {}
        }
    }
    fn visit_expr_while(&mut self, node: &'ast syn::ExprWhile) {
        self.branches += 1;
        self.visit_expr(&node.cond);
        self.deeper(|s| s.visit_block(&node.body));
    }
    fn visit_expr_for_loop(&mut self, node: &'ast syn::ExprForLoop) {
        self.branches += 1;
        self.visit_expr(&node.expr);
        self.deeper(|s| s.visit_block(&node.body));
    }
    fn visit_expr_loop(&mut self, node: &'ast syn::ExprLoop) {
        self.deeper(|s| s.visit_block(&node.body));
    }
    fn visit_expr_match(&mut self, node: &'ast syn::ExprMatch) {
        // Arms of one line are a table: long tables read fine.
        let long = |arm: &&syn::Arm| arm.span().start().line != arm.span().end().line;
        self.branches += node.arms.iter().skip(1).filter(long).count();
        self.visit_expr(&node.expr);
        self.deeper(|s| node.arms.iter().for_each(|arm| s.visit_arm(arm)));
    }
    fn visit_pat_guard(&mut self, node: &'ast syn::PatGuard) {
        self.branches += 1;
        visit::visit_pat_guard(self, node);
    }
    fn visit_local(&mut self, node: &'ast syn::Local) {
        if node.init.as_ref().is_some_and(|i| i.diverge.is_some()) {
            self.branches += 1;
        }
        visit::visit_local(self, node);
    }
    fn visit_expr_binary(&mut self, node: &'ast syn::ExprBinary) {
        if matches!(node.op, syn::BinOp::And(_) | syn::BinOp::Or(_)) {
            self.branches += 1;
        }
        visit::visit_expr_binary(self, node);
    }
    fn visit_expr_closure(&mut self, node: &'ast syn::ExprClosure) {
        self.deeper(|s| visit::visit_expr_closure(s, node));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(rel: &str, text: &str) -> SourceFile {
        SourceFile {
            rel: rel.to_owned(),
            text: text.to_owned(),
            ast: syn::parse_file(text).unwrap(),
        }
    }

    fn one(text: &str) -> Measure {
        let all = functions(&file("crates/x/src/lib.rs", text)).unwrap();
        assert_eq!(all.len(), 1, "{all:?}");
        all.into_values().next().unwrap()
    }

    #[test]
    fn counts_code_lines_and_not_comments() {
        let m = one(
            "fn a() {\n    // why\n\n    let x = \"two\n lines\";\n    /* and\n    more */\n    drop(x);\n}\n",
        );
        assert_eq!(m.lines, 3);
    }

    #[test]
    fn counts_every_way_through() {
        let m = one("fn a(x: Option<u8>, y: bool) {
                let Some(n) = x else { return };
                if y && n > 1 || n == 9 { return } else if y { return }
                match n { 0 => {}, 1 if y => {
                }, 2 => {}, _ => {
                } }
                for _ in 0..n { while y {} }
            }");
        // 1, let else, if, &&, ||, else if, two long arms, a guard, for, while.
        assert_eq!(m.branches, 11);
        assert_eq!(m.depth, 2);
    }

    #[test]
    fn a_closure_counts_where_it_stands_and_an_inner_fn_does_not() {
        let text = "impl T { fn a() {
                b(|| { if x() { y() } });
                fn inner() { if x() { if x() { if x() {} } } }
            } }";
        let all = functions(&file("crates/x/src/lib.rs", text)).unwrap();
        assert_eq!((all["T::a"].branches, all["T::a"].depth), (2, 2));
        assert_eq!(
            (all["T::a::inner"].branches, all["T::a::inner"].depth),
            (4, 3)
        );
    }

    #[test]
    fn test_code_is_left_out() {
        let text = "fn a() {}\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn b() {}\n}\n#[cfg(all(test, unix))]\nmod more {}\nfn c() {}\n";
        let f = file("crates/x/src/lib.rs", text);
        assert_eq!(file_lines(&f, false), 2);
        assert_eq!(file_lines(&f, true), 9);
        assert_eq!(functions(&f).unwrap().len(), 2);
    }

    // Edge case: a helper that is a test file only because of the `mod` line
    // that pulls it in, and everything below it.
    #[test]
    fn a_module_behind_cfg_test_is_a_test_file() {
        let files = [
            file(
                "crates/x/src/lib.rs",
                "mod a;\n#[cfg(test)]\nmod support;\n#[cfg(any(test, feature = \"f\"))]\nmod fake;",
            ),
            file("crates/x/src/support.rs", ""),
            file("crates/x/src/support/deep.rs", ""),
            file("crates/x/src/supporter.rs", ""),
            file("crates/x/src/fake.rs", ""),
            file("crates/x/src/a.rs", "#[cfg(test)]\nmod support;"),
            file("crates/x/src/a/support.rs", ""),
            file("crates/x/src/a/tests.rs", ""),
            file("crates/x/tests/it.rs", ""),
        ];
        let found: Vec<_> = test_only(&files).into_iter().collect();
        assert_eq!(
            found,
            [
                "crates/x/src/a/support.rs",
                "crates/x/src/a/tests.rs",
                "crates/x/src/support.rs",
                "crates/x/src/support/deep.rs",
                "crates/x/tests/it.rs",
            ]
        );
    }
}
