//! Source guard against hard-coding a new label outside the catalog. Parsing Rust
//! avoids false matches in comments, examples, inline tests or runtime input.
use super::has_han;
use proc_macro2::{TokenStream, TokenTree};
use std::{fs, path::Path};
use syn::{
    visit::{self, Visit},
    Expr, ExprLit, Lit, LitStr,
};

#[derive(Default)]
struct Audit {
    findings: Vec<(usize, String)>,
}

impl Audit {
    fn inspect(&mut self, literal: &LitStr, label: bool) {
        let text = literal.value();
        let visible = text.trim();
        if visible.is_empty()
            || matches!(
                visible,
                "ProxyFilterGUI"
                    | "ProxyFilter"
                    | "HTTP CONNECT"
                    | "Clash YAML"
                    | "Proxifier PPX"
                    | "[Desktop Entry]"
                    | "SOCKS5"
                    | "TCP"
                    | "UDP"
                    | "QUIC"
                    | "DNS"
                    | "IP"
                    | "PID"
                    | "HTTP"
                    | "IPv4"
                    | "IPv6"
                    | "JSON"
                    | "TOML"
                    | "CIDR"
                    | "KiB/s"
                    | "MiB/s"
                    | "B/s"
                    | "ms"
                    | "ns"
            )
        {
            return;
        }
        // This is a development guard, not a runtime translator. Detect Chinese
        // anywhere, bare visible English labels and prose inside format! etc.
        let words = visible
            .split_ascii_whitespace()
            .filter(|s| {
                s.trim_matches(|c: char| c.is_ascii_punctuation() && !matches!(c, '{' | '}'))
                    .chars()
                    .all(|c| c.is_ascii_alphabetic())
                    && s.len() > 1
            })
            .count();
        if has_han(visible) || (label && words > 0) || words > 1 {
            self.findings.push((literal.span().start().line, text));
        }
    }

    fn tokens(&mut self, tokens: TokenStream) {
        for token in tokens {
            match token {
                TokenTree::Group(group) => self.tokens(group.stream()),
                TokenTree::Literal(literal) => {
                    if let Ok(string) = syn::parse2::<LitStr>(TokenTree::Literal(literal).into()) {
                        self.inspect(&string, false);
                    }
                }
                _ => {}
            }
        }
    }

    fn visible(&mut self, expr: &Expr) {
        if let Expr::Lit(ExprLit {
            lit: Lit::Str(value),
            ..
        }) = expr
        {
            self.inspect(value, true);
        } else {
            self.visit_expr(expr);
        }
    }
}

impl<'ast> Visit<'ast> for Audit {
    fn visit_item_mod(&mut self, item: &'ast syn::ItemMod) {
        if item.ident != "tests"
            && !item.attrs.iter().any(|attr| {
                attr.path().is_ident("cfg")
                    && attr.parse_args::<syn::Ident>().is_ok_and(|id| id == "test")
            })
        {
            visit::visit_item_mod(self, item);
        }
    }

    fn visit_item_fn(&mut self, item: &'ast syn::ItemFn) {
        if !item.attrs.iter().any(|a| a.path().is_ident("test")) {
            visit::visit_item_fn(self, item);
        }
    }

    fn visit_attribute(&mut self, _: &'ast syn::Attribute) {}

    fn visit_expr_method_call(&mut self, call: &'ast syn::ExprMethodCall) {
        let method = call.method.to_string();
        if matches!(method.as_str(), "expect" | "expect_err") {
            self.visit_expr(&call.receiver);
        } else if matches!(
            method.as_str(),
            "label"
                | "tooltip"
                | "child"
                | "aria_label"
                | "accessibility_label"
                | "message"
                | "error"
                | "placeholder"
                | "set_window_title"
        ) {
            self.visit_expr(&call.receiver);
            for arg in &call.args {
                self.visible(arg);
            }
        } else {
            visit::visit_expr_method_call(self, call);
        }
    }

    fn visit_lit_str(&mut self, literal: &'ast LitStr) {
        self.inspect(literal, false);
    }

    fn visit_macro(&mut self, invocation: &'ast syn::Macro) {
        if !invocation.path.is_ident("debug_assert") && !invocation.path.is_ident("unreachable") {
            self.tokens(invocation.tokens.clone());
        }
    }
}

fn collect(path: &Path, failures: &mut Vec<String>) {
    if path.is_dir() {
        if path.ends_with("tests") {
            return;
        }
        for file in fs::read_dir(path).unwrap() {
            collect(&file.unwrap().path(), failures);
        }
    } else if path.extension().is_some_and(|s| s == "rs") && !path.ends_with("tests.rs") {
        // `typography.rs` holds only installed font family names — platform
        // identifiers that must not be translated — and no user-facing copy.
        if path.file_name().is_some_and(|name| name == "typography.rs") {
            return;
        }
        let mut audit = Audit::default();
        let source = fs::read_to_string(path).unwrap();
        audit.visit_file(&syn::parse_file(&source).unwrap());
        for (line, label) in audit.findings {
            failures.push(format!("{}:{line}: {label:?}", path.display()));
        }
    }
}

#[test]
fn all_window_and_command_line_copy_uses_catalogs() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut failures = Vec::new();
    for part in ["ui", "main.rs", "core/cli.rs", "format.rs"] {
        collect(&src.join(part), &mut failures);
    }
    assert!(
        failures.is_empty(),
        "Review hard-coded copy:\n{}",
        failures.join("\n")
    );
}

#[test]
fn audit_covers_visible_labels_and_macros_but_not_test_fixtures() {
    let mut audit = Audit::default();
    audit.visit_file(&syn::parse_quote! {
        fn render() {
            button.label("Save").child(format!("状态：{n}"));
            button.tooltip("Please confirm");
        }
        #[cfg(test)] mod tests { const EXAMPLE: &str = "中文示例"; }
    });
    assert_eq!(audit.findings.len(), 3);
}
