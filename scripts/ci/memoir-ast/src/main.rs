//! Purpose: inspect Rust syntax that cannot be classified by spelling alone.
//! Called from: scripts/audit_memoir_boundary.py, with production sources on stdin.
//! Key details: this separate tool has no dependency edge to the compiler or runtime.

use quote::ToTokens;
use std::io::{self, Read};
use syn::{visit::{self, Visit}, Expr, UseTree};

/// Evaluates only side-effect-free predicates known at compile time in release builds.
fn constant(expr: &Expr) -> Option<bool> {
    match expr {
        Expr::Lit(e) => match &e.lit {
            syn::Lit::Bool(b) => Some(b.value),
            _ => None,
        },
        Expr::Paren(e) => constant(&e.expr),
        Expr::Unary(e) if matches!(e.op, syn::UnOp::Not(_)) => constant(&e.expr).map(|v| !v),
        Expr::Macro(e) if e.mac.path.is_ident("cfg") &&
            matches!(e.mac.tokens.to_string().as_str(), "test" | "debug_assertions") => Some(false),
        Expr::Binary(e) => {
            use syn::BinOp::*;
            let value = |x: &Expr| match x {
                Expr::Lit(syn::ExprLit { lit: syn::Lit::Int(n), .. }) => n.base10_parse::<u128>().ok(),
                _ => None,
            };
            match e.op {
                And(_) if constant(&e.left) == Some(false) => Some(false),
                Or(_) if constant(&e.left) == Some(true) => Some(true),
                Eq(_) => Some(value(&e.left)? == value(&e.right)?),
                Ne(_) => Some(value(&e.left)? != value(&e.right)?),
                _ => None,
            }
        }
        _ => None,
    }
}

/// Reject aliases that hide the receiver of an inventoried operation.
fn hidden_import(tree: &UseTree, protected: bool, mem: bool) -> bool {
    let protected_name = |s: &str| matches!(s, "reference_count" | "fd_tables" | "owned_bytes");
    match tree {
        UseTree::Group(g) => g.items.iter().any(|t| hidden_import(t, protected, mem)),
        UseTree::Path(p) => hidden_import(&p.tree, protected || protected_name(&p.ident.to_string()), p.ident == "mem"),
        UseTree::Rename(r) => protected || protected_name(&r.ident.to_string()) || (mem && r.ident == "forget"),
        UseTree::Name(n) => (protected && n.ident != "self" && n.ident.to_string().starts_with(char::is_lowercase)) || (mem && n.ident == "forget"),
        UseTree::Glob(_) => protected,
    }
}

/// Collects diagnostics per production source file.
#[derive(Default)]
struct Audit {
    magician: bool,
    fd_adapter: bool,
    unsafe_depth: usize,
    issues: Vec<String>,
}

/// Check actual calls, so documentation and string literals cannot create diagnostics.
struct OwnershipCalls(Vec<String>);

impl OwnershipCalls {
    /// Recognize operation names in both qualified calls and method syntax.
    fn record(&mut self, ident: &syn::Ident) {
        let name = ident.to_string();
        if ["release", "retain", "retire", "cleanup", "publish", "emit_transfer", "emit_close",
            "emit_detach", "emit_reader", "incref", "decref", "emit_adopt", "emit_allocate",
            "emit_jump", "emit_call_label", "unwind", "replace_highlight", "clear_highlights"]
            .iter().any(|marker| name.contains(marker)) {
            self.0.push(format!("unreachable ownership operation {name}"));
        }
    }
}

impl<'ast> Visit<'ast> for OwnershipCalls {
    /// Inspect function paths including qualified Memoir helpers.
    fn visit_expr_call(&mut self, call: &'ast syn::ExprCall) {
        if let Expr::Path(path) = unparen(&call.func) {
            if let Some(last) = path.path.segments.last() {
                self.record(&last.ident);
            }
        }
        visit::visit_expr_call(self, call);
    }

    /// Inspect method calls including output publication.
    fn visit_expr_method_call(&mut self, call: &'ast syn::ExprMethodCall) {
        self.record(&call.method);
        visit::visit_expr_method_call(self, call);
    }
}

impl Audit {
    /// A dead ownership call cannot stand in for the required live operation.
    fn dead(&mut self, expr: &Expr) {
        let mut calls = OwnershipCalls(Vec::new());
        calls.visit_expr(expr);
        self.issues.extend(calls.0);
    }

    /// Inspect only the unreachable block, leaving the other arm live.
    fn dead_block(&mut self, block: &syn::Block) {
        let mut calls = OwnershipCalls(Vec::new());
        calls.visit_block(block);
        self.issues.extend(calls.0);
    }
}

/// Removes parentheses without changing the underlying lvalue.
fn unparen(mut e: &Expr) -> &Expr {
    while let Expr::Paren(p) = e {
        e = &p.expr;
    }
    e
}

/// Keep test-only helpers out of production policy, retaining their item attributes.
fn test_only(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(|a| a.path().is_ident("test") ||
        (a.path().is_ident("cfg") && a.parse_args::<syn::Ident>().is_ok_and(|id| id == "test")))
}

impl<'ast> Visit<'ast> for Audit {
    /// Avoid interpreting mock native operations as runtime code.
    fn visit_item_fn(&mut self, f: &'ast syn::ItemFn) {
        if !test_only(&f.attrs) {
            let outer = self.unsafe_depth;
            self.unsafe_depth = usize::from(f.sig.unsafety.is_some());
            visit::visit_item_fn(self, f);
            self.unsafe_depth = outer;
        }
    }

    /// Test modules often model raw foreign callbacks.
    fn visit_item_mod(&mut self, m: &'ast syn::ItemMod) {
        if !test_only(&m.attrs) { visit::visit_item_mod(self, m); }
    }

    /// Cover nested imports and grouped renames without scanning comments or strings.
    fn visit_item_use(&mut self, item: &'ast syn::ItemUse) {
        if self.fd_adapter && item.to_token_stream().to_string() == "pub (crate) use elephc_memoir :: buffers :: fd_tables :: * ;" {
            return;
        }
        if hidden_import(&item.tree, false, false) {
            self.issues.push(format!("hidden memory operation in {}", item.to_token_stream()));
        }
    }

    /// Safe RefCell and mutex writes outside unsafe blocks are ordinary Rust access.
    fn visit_expr_unsafe(&mut self, node: &'ast syn::ExprUnsafe) {
        self.unsafe_depth += 1;
        visit::visit_expr_unsafe(self, node);
        self.unsafe_depth -= 1;
    }

    /// Check direct calls and raw lvalues, including parenthesized and computed pointers.
    fn visit_expr(&mut self, expr: &'ast Expr) {
        match expr {
            Expr::If(e) => match constant(&e.cond) {
                Some(true) => if let Some((_, other)) = &e.else_branch { self.dead(other); },
                Some(false) => self.dead_block(&e.then_branch),
                None => (),
            },
            Expr::While(e) if constant(&e.cond) == Some(false) => self.dead_block(&e.body),
            Expr::Call(e) if self.magician => {
                if let Expr::Path(p) = unparen(&e.func) {
                    if p.path.segments.last().is_some_and(|s| s.ident == "forget") {
                        self.issues.push("discarding a native owner via forget".into());
                    }
                }
            }
            Expr::Assign(e) if self.magician && self.unsafe_depth > 0 => {
                if let Expr::Unary(u) = unparen(&e.left) {
                    if matches!(u.op, syn::UnOp::Deref(_)) &&
                        matches!(unparen(&u.expr), Expr::Cast(_) | Expr::MethodCall(_) | Expr::Call(_)) {
                        self.issues.push("computed pointer write outside Memoir".into());
                    }
                }
            }
            _ => (),
        }
        visit::visit_expr(self, expr);
    }

    /// A discarded closure never executes the cleanup it contains.
    fn visit_local(&mut self, local: &'ast syn::Local) {
        if let Some(init) = &local.init {
            if let Expr::Closure(c) = unparen(&init.expr) {
                if matches!(local.pat, syn::Pat::Wild(_)) {
                    self.dead(&c.body);
                }
            }
        }
        visit::visit_local(self, local);
    }

    /// An unused named closure is just as inert as a discarded one.
    fn visit_block(&mut self, block: &'ast syn::Block) {
        for (i, stmt) in block.stmts.iter().enumerate() {
            if let syn::Stmt::Local(local) = stmt {
                if let (syn::Pat::Ident(id), Some(init)) = (&local.pat, &local.init) {
                    if let Expr::Closure(c) = unparen(&init.expr) {
                        let name = id.ident.to_string();
                        if !block.stmts[i+1..].iter().any(|s| s.to_token_stream().to_string()
                            .split(|ch: char| !ch.is_alphanumeric() && ch != '_').any(|word| word == name)) {
                            self.dead(&c.body);
                        }
                    }
                }
            }
        }
        visit::visit_block(self, block);
    }
}

/// Accepts pairs of NUL-delimited paths and sources so mutation tests never touch the checkout.
fn main() {
    let mut input = String::new();
    io::stdin().read_to_string(&mut input).unwrap();
    let mut fields = input.split_terminator('\0');
    while let Some(path) = fields.next() {
        let source = fields.next().expect("missing Rust source");
        let mut audit = Audit {
            fd_adapter: path == "src/codegen_support/fd_tables.rs",
            magician: path.starts_with("crates/elephc-magician/"),
            ..Audit::default()
        };
        match syn::parse_file(source) {
            Ok(file) => audit.visit_file(&file),
            Err(error) => audit.issues.push(format!("cannot parse Rust source: {error}")),
        }
        for issue in audit.issues {
            println!("{path}\t{issue}");
        }
    }
}
