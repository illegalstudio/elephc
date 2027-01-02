//! Purpose:
//! Builds the records of global constants that carry more than a value: the ones the program
//! declares, and the builtin ones php-src flags.
//!
//! Called from:
//! - `super::Builder::build()`.
//!
//! Key details:
//! - Values are not recorded; the prelude reads them from `get_defined_constants()`.
//! - The module of an ordinary builtin constant is found in the extension records, so only
//!   flagged builtin constants need one of their own.

use crate::parser::ast::{AttributeGroup, Expr, ExprKind, Stmt, StmtKind};
use crate::span::Span;
use crate::synthetic_class::{attr, e_str};

use super::callables::is_deprecated;
use super::{Builder, Record, Value};

/// Constants php-src registers with `CONST_NO_FILE_CACHE` (`main/main_arginfo.h`).
const NO_FILE_CACHE: [&str; 2] = ["PHP_BINARY", "PHP_SAPI"];

impl Builder<'_> {
    /// Returns the constant records, or none when the program never reflects a constant.
    pub(super) fn global_constant_records(
        &mut self,
        program: &[Stmt],
        usage: &crate::prelude_prune::usage::Usage,
    ) -> Vec<(String, Value)> {
        if !usage.classes.contains("reflectionconstant") && !usage.literals.contains("reflectionconstant") {
            return Vec::new();
        }
        let mut out = Vec::new();
        self.user_constants(program, &mut out);
        for constant in elephc_builtin_contract::constants() {
            let groups = internal_deprecation(constant.name);
            let no_cache = NO_FILE_CACHE.contains(&constant.name);
            if !constant.module.is_php() || (groups.is_empty() && !no_cache) {
                continue;
            }
            let mut record = Record::default();
            record.set("ext", Value::str(constant.module.registered_name()));
            record.set("nocache", Value::Bool(no_cache));
            record.set("depr", Value::Bool(!groups.is_empty()));
            record.set("attr", self.attributes(None, &groups));
            out.push((format!("const:{}", constant.name), record.finish()));
        }
        out
    }

    /// Collects `const` declarations and literal `define()` calls in source order.
    fn user_constants(&mut self, program: &[Stmt], out: &mut Vec<(String, Value)>) {
        for stmt in program {
            if !super::is_program_source(stmt) {
                continue;
            }
            match &stmt.kind {
                StmtKind::NamespaceBlock { body, .. }
                | StmtKind::Synthetic(body)
                | StmtKind::IncludeOnceGuard { body, .. } => self.user_constants(body, out),
                StmtKind::ConstDecl { name, .. } => self.user_constant(name, stmt.span, &stmt.attributes, out),
                StmtKind::ExprStmt(expr) => {
                    let ExprKind::FunctionCall { name, args } = &expr.kind else { continue };
                    if !name.as_str().trim_start_matches('\\').eq_ignore_ascii_case("define") {
                        continue;
                    }
                    if let Some(ExprKind::StringLiteral(constant)) = args.first().map(|arg| &arg.kind) {
                        self.user_constant(constant, stmt.span, &[], out);
                    }
                }
                _ => {}
            }
        }
    }

    /// Records one declared constant with its file and attributes.
    fn user_constant(&mut self, name: &str, span: Span, groups: &[AttributeGroup], out: &mut Vec<(String, Value)>) {
        let mut record = Record::default();
        record.set("user", Value::Bool(true));
        self.location(&mut record, span);
        record.set("depr", Value::Bool(is_deprecated(groups)));
        record.set("attr", self.attributes(None, groups));
        out.push((format!("const:{}", name.trim_start_matches('\\')), record.finish()));
    }
}

/// Rebuilds the `#[Deprecated]` attribute of a constant the compiled PHP profile deprecates.
fn internal_deprecation(name: &str) -> Vec<AttributeGroup> {
    let detail = elephc_builtin_contract::global_constant_deprecation(name)
        .filter(|row| row.applies_to(crate::codegen_support::compile_php_version()))
        .and_then(|row| row.message.split_once(" is deprecated since "));
    let Some((_, detail)) = detail else { return Vec::new() };
    let (since, message) = detail.split_once(", ").unwrap_or((detail, ""));
    vec![deprecated_attribute(Some(since), message)]
}

/// Builds the `#[Deprecated]` attribute php-src generates; an empty message is left out.
pub(super) fn deprecated_attribute(since: Option<&str>, message: &str) -> AttributeGroup {
    let given = [("since", since), ("message", Some(message).filter(|message| !message.is_empty()))];
    let args = given.into_iter().filter_map(|(name, value)| {
        let value = Box::new(e_str(value?));
        Some(Expr::new(ExprKind::NamedArg { name: name.to_string(), value }, Span::dummy()))
    });
    attr("Deprecated", args.collect())
}
