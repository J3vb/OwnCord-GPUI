//! `check-egress` (section 2.4 item 2, TLS-1, IMG-7).
//!
//! 1. Connection-opening APIs appear only in owncord-transport (and
//!    `Room::connect` in owncord-voice's room module).
//! 2. A web view fetches on its own, so there is one: YouTube's player
//!    (D-456), in owncord-platform's player module, opened by the app only.
//! 3. GPUI's `img()` never receives a network URI: GPUI must not fetch, so a
//!    literal (or `format!`) with a `scheme://` passed to `img()` fails.
//!    Images reach `img()` only as `ImageStore` handles or bundled assets.
//!
//! Limits (syntactic check, no name resolution): a path reached through an
//! alias (`use reqwest as r; r::Client::new()`, or a re-export under another
//! name) is not matched; the importing `use` of a listed item is, even when
//! renamed. Macro bodies are not parsed, except `img()` arguments that are
//! macro calls (`format!`). Compile-time bans (`deny.toml`, layers) and review
//! cover the rest.

use anyhow::Result;
use syn::visit::Visit;

use crate::source::{SourceFile, line, member_sources};
use crate::workspace::Workspace;

pub const TRANSPORT_CRATE: &str = "owncord-transport";
/// Files where `Room::connect` is allowed (the voice room module).
pub const ROOM_MODULE_PREFIXES: &[&str] = &["crates/owncord-voice/src/room"];

/// Web view paths, each with the only place that may name it.
const WEB_VIEW_PATHS: &[(&str, &str)] = &[
    ("webview2_com", "crates/owncord-platform/src/shell/player/"),
    (
        "webview2_com_sys",
        "crates/owncord-platform/src/shell/player/",
    ),
    ("player::open", "app/owncord-app/src/desktop/youtube.rs"),
];

/// Paths that open connections, matched on whole contiguous segments.
const EGRESS_PATHS: &[&str] = &[
    "reqwest::Client",
    "ClientBuilder",
    "connect_async",
    "TcpStream::connect",
    "UdpSocket::bind",
    "rustls::ClientConfig",
    "Room::connect",
];

/// Whether `pattern`'s segments occur contiguously in `path`.
fn contains_segments(path: &[String], pattern: &str) -> bool {
    let pat: Vec<&str> = pattern.split("::").collect();
    path.windows(pat.len())
        .any(|w| w.iter().zip(&pat).all(|(a, b)| a == b))
}

/// Whether `text` looks like a URI with a scheme (`https://`, `file://`, ...).
fn has_scheme(text: &str) -> bool {
    text.split_once("://").is_some_and(|(scheme, _)| {
        let scheme = scheme
            .rsplit(|c: char| !(c.is_ascii_alphanumeric() || "+-.".contains(c)))
            .next()
            .unwrap_or("");
        scheme
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic())
    })
}

fn tokens_have_scheme(tokens: &proc_macro2::TokenStream) -> bool {
    tokens.clone().into_iter().any(|tt| match tt {
        proc_macro2::TokenTree::Literal(lit) => {
            syn::parse_str::<syn::LitStr>(&lit.to_string()).is_ok_and(|s| has_scheme(&s.value()))
        }
        proc_macro2::TokenTree::Group(g) => tokens_have_scheme(&g.stream()),
        _ => false,
    })
}

/// Whether an `img()` argument carries a network URI.
fn expr_has_uri(expr: &syn::Expr) -> bool {
    match expr {
        syn::Expr::Lit(syn::ExprLit {
            lit: syn::Lit::Str(s),
            ..
        }) => has_scheme(&s.value()),
        syn::Expr::Macro(m) => tokens_have_scheme(&m.mac.tokens),
        syn::Expr::MethodCall(m) => expr_has_uri(&m.receiver) || m.args.iter().any(expr_has_uri),
        syn::Expr::Call(c) => c.args.iter().any(expr_has_uri),
        syn::Expr::Reference(r) => expr_has_uri(&r.expr),
        syn::Expr::Paren(p) => expr_has_uri(&p.expr),
        syn::Expr::Group(g) => expr_has_uri(&g.expr),
        _ => false,
    }
}

struct Finder<'a> {
    rel: &'a str,
    egress_allowed: bool,
    room_allowed: bool,
    problems: Vec<String>,
}

impl Finder<'_> {
    fn check_path(&mut self, segs: &[String], at: usize) {
        for (pat, home) in WEB_VIEW_PATHS {
            if contains_segments(segs, pat) && !self.rel.starts_with(home) {
                self.problems
                    .push(format!("{}:{at}: `{pat}` outside {home} (D-456)", self.rel));
            }
        }
        if self.egress_allowed {
            return;
        }
        for pat in EGRESS_PATHS {
            if *pat == "Room::connect" && self.room_allowed {
                continue;
            }
            if contains_segments(segs, pat) {
                self.problems.push(format!(
                    "{}:{at}: `{pat}` outside {TRANSPORT_CRATE} (TLS-1)",
                    self.rel
                ));
            }
        }
    }
}

fn path_segments(path: &syn::Path) -> Vec<String> {
    path.segments.iter().map(|s| s.ident.to_string()).collect()
}

fn use_paths(tree: &syn::UseTree, prefix: &mut Vec<String>, out: &mut Vec<Vec<String>>) {
    match tree {
        syn::UseTree::Path(p) => {
            prefix.push(p.ident.to_string());
            use_paths(&p.tree, prefix, out);
            prefix.pop();
        }
        syn::UseTree::Name(n) => out.push([prefix.as_slice(), &[n.ident.to_string()]].concat()),
        syn::UseTree::Rename(r) => out.push([prefix.as_slice(), &[r.ident.to_string()]].concat()),
        syn::UseTree::Group(g) => g.items.iter().for_each(|t| use_paths(t, prefix, out)),
        syn::UseTree::Glob(_) => {}
    }
}

impl<'ast> Visit<'ast> for Finder<'_> {
    fn visit_item_use(&mut self, node: &'ast syn::ItemUse) {
        let mut paths = Vec::new();
        use_paths(&node.tree, &mut Vec::new(), &mut paths);
        for p in paths {
            self.check_path(&p, line(node.use_token.span));
        }
    }
    fn visit_path(&mut self, node: &'ast syn::Path) {
        let at = node
            .segments
            .first()
            .map(|s| line(s.ident.span()))
            .unwrap_or(0);
        self.check_path(&path_segments(node), at);
        syn::visit::visit_path(self, node);
    }
    fn visit_expr_call(&mut self, node: &'ast syn::ExprCall) {
        if let syn::Expr::Path(p) = node.func.as_ref()
            && p.path.segments.last().is_some_and(|s| s.ident == "img")
            && node.args.iter().any(expr_has_uri)
        {
            let at = p
                .path
                .segments
                .first()
                .map(|s| line(s.ident.span()))
                .unwrap_or(0);
            self.problems.push(format!(
                "{}:{at}: img() with a network URI; use an ImageStore handle (IMG-7)",
                self.rel
            ));
        }
        syn::visit::visit_expr_call(self, node);
    }
}

/// Problems in one file. `member` is the package name.
pub fn check_file(member: &str, file: &SourceFile) -> Vec<String> {
    let mut finder = Finder {
        rel: &file.rel,
        egress_allowed: member == TRANSPORT_CRATE,
        room_allowed: ROOM_MODULE_PREFIXES.iter().any(|p| file.rel.starts_with(p)),
        problems: Vec::new(),
    };
    finder.visit_file(&file.ast);
    finder.problems
}

pub fn run(ws: &Workspace) -> Result<Vec<String>> {
    let mut problems = Vec::new();
    for member in &ws.members {
        if member.name == "xtask" {
            // xtask holds the patterns themselves as data.
            continue;
        }
        for file in member_sources(ws, &member.dir)? {
            problems.extend(check_file(&member.name, &file));
        }
    }
    Ok(problems)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(member: &str, rel: &str, code: &str) -> Vec<String> {
        check_file(
            member,
            &SourceFile {
                rel: rel.into(),
                text: code.to_owned(),
                ast: syn::parse_file(code).unwrap(),
            },
        )
    }

    #[test]
    fn img_with_network_uri_fails() {
        for code in [
            r#"fn v() { img("https://example.com/a.png"); }"#,
            r#"fn v() { gpui::img("http://x/y".to_string()); }"#,
            r#"fn v(id: u64) { img(format!("https://host/api/v1/files/{id}")); }"#,
            r#"fn v() { img(SharedUri::from("wss://x")); }"#,
        ] {
            assert_eq!(
                check("owncord-ui", "app/owncord-ui/src/a.rs", code).len(),
                1,
                "{code}"
            );
        }
    }

    // Edge case: bundled assets, handles and URL-looking text that is not
    // passed to img() stay allowed.
    #[test]
    fn img_with_asset_or_handle_passes() {
        for code in [
            r#"fn v() { img("icons/logo.svg"); }"#,
            r#"fn v(h: Handle) { img(h.render_image()); }"#,
            r#"fn v() { let _u = "https://example.com"; label("see https://x"); }"#,
        ] {
            let found = check("owncord-ui", "app/owncord-ui/src/a.rs", code);
            assert!(found.is_empty(), "{code}: {found:?}");
        }
    }

    #[test]
    fn egress_apis_outside_transport_fail() {
        let code = r#"
            use reqwest::Client;
            use tokio_tungstenite::{connect_async, tungstenite};
            fn f() { let _ = std::net::TcpStream::connect("x"); let _ = reqwest::ClientBuilder::new(); }
        "#;
        let found = check("owncord-core", "crates/owncord-core/src/a.rs", code);
        assert_eq!(found.len(), 4, "{found:?}");
        assert!(check(TRANSPORT_CRATE, "crates/owncord-transport/src/a.rs", code).is_empty());
    }

    // Edge case: Room::connect is allowed in the voice room module only, and
    // similarly named items (`MyClient`, `connect`) are not matched.
    #[test]
    fn room_connect_only_in_room_module() {
        let code = r#"async fn j() { let _ = livekit::Room::connect(url, token, opts).await; }"#;
        assert!(
            check(
                "owncord-voice",
                "crates/owncord-voice/src/room/join.rs",
                code
            )
            .is_empty()
        );
        assert_eq!(
            check("owncord-voice", "crates/owncord-voice/src/lib.rs", code).len(),
            1
        );
        let benign = r#"use crate::MyClient; fn f() { connect(); ws::Room::new(); }"#;
        assert!(check("owncord-core", "crates/owncord-core/src/a.rs", benign).is_empty());
    }

    #[test]
    fn a_web_view_only_for_the_player() {
        let host = r#"use webview2_com::take_pwstr; fn f() { webview2_com::pwstr(); }"#;
        let open = r#"async fn f() { let _ = player::open(w, d, v).await; }"#;
        let player = "crates/owncord-platform/src/shell/player/windows.rs";
        assert!(check("owncord-platform", player, host).is_empty());
        assert!(
            check(
                "owncord-app",
                "app/owncord-app/src/desktop/youtube.rs",
                open
            )
            .is_empty()
        );
        let other = "crates/owncord-platform/src/shell/tray.rs";
        assert_eq!(check("owncord-platform", other, host).len(), 2);
        let feature = "app/features/feat-chat/src/a.rs";
        assert_eq!(check("feat-chat", feature, open).len(), 1);
    }

    #[test]
    fn scheme_detection() {
        assert!(has_scheme("https://a"));
        assert!(has_scheme("see file://x"));
        assert!(!has_scheme("icons/a.svg"));
        assert!(!has_scheme("://nothing"));
    }
}
