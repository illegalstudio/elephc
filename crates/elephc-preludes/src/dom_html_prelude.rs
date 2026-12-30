//! Purpose:
//! Termwind-facing DOM HTML subset: `DOMDocument::loadHTML()` plus the node
//! types and properties `HtmlRenderer` / `ValueObjects\Node` walk
//! (`getElementsByTagName`, `childNodes`, `nodeName`, `nodeValue`,
//! `getAttribute`, sibling pointers, `saveXML`).
//!
//! Called from:
//! - `crate::pipeline::compile()` and the codegen test harness via
//!   `inject_if_used`, before name resolution, and `inject_after_autoload`.
//!
//! Key details:
//! - Choice (B) versus draft PR #654: that PR is a 178k-line PHP 8.5
//!   libxml2+Lexbor bridge (`crates/elephc-dom`) still in progress. This
//!   prelude is a pay-for-use HTML fragment walker that does not add a
//!   second native DOM engine. Same PHP class names and `LIBXML_*`
//!   integers so #654 can replace this surface when it lands.
//! - Injected only when the program names a DOM class. No `--with-dom`
//!   flag and no `elephc-dom` crate.
//! - Delivered as built synthetic AST (like the other Rust preludes), not a native
//!   builtin, so every supported target gets the same walk with no new assembly.
//! - Attribute-name validation and DOMException remain available without libxml2.
//! - A standalone DOMException reference injects only its declaration; walker
//!   references add the HTML helpers and weak-cache dependency when needed.

mod attributes;
pub mod detect;
mod entities;
mod generated;
mod node_cache;
mod text;

use std::sync::OnceLock;

use elephc_core::errors::CompileError;
use elephc_chopper::syntax::parser::ast::{Program, TypeExpr};
use crate::synthetic_class::{
    class, e_int, e_method_call, e_new_fq, e_new_static, e_not, e_null, e_prop, e_str, e_var,
    method, s_assign, s_expr, s_if, s_return, s_throw, t_class, t_nullable,
};

/// Built prelude cache. The declarations are built once and reused for every injecting
/// compile.
static PRELUDE: OnceLock<Program> = OnceLock::new();

/// Identifies actual DOM class references for XML receiver detection before injection.
pub fn program_uses_dom_html(program: &[elephc_chopper::syntax::parser::ast::Stmt]) -> bool {
    detect::program_uses_dom_html(program)
}

/// Builds the cached DOM HTML prelude exactly once.
pub fn declarations() -> Program {
    PRELUDE
        .get_or_init(|| {
            let mut program = Vec::new();
            program.extend(entities::declarations());
            program.extend(attributes::declarations());
            program.extend(node_cache::declarations());
            program.extend(text::declarations());
            program.extend(generated::declarations());
            program.push(modern_dom_declaration());
            // A non-dummy declaration span marks an elephc prelude class as user-declared for
            // PHP's coercive parameter binding; `Span::dummy()` would make `new DOMDocument(1, …)`
            // reject the integer instead of coercing it to a string. Distinct synthetic spans also
            // keep span-keyed checker maps from conflating built nodes.
            for declaration in &mut program {
                if !declaration.span.identifies_a_node() {
                    declaration.span = elephc_chopper::syntax::span::Span::synthetic();
                }
            }
            program
        })
        .clone()
}

/// Builds the PHP 8.4 `Dom\XMLDocument::createFromFile()` interop surface.
///
/// SimpleXML's `simplexml_import_dom()` tests construct a modern document and mutate it
/// through the imported view. Extending the prelude's legacy `DOMDocument` keeps one live
/// libxml tree, which is what the import path already shares.
fn modern_dom_declaration() -> elephc_chopper::syntax::parser::ast::Stmt {
    class("Dom\\XMLDocument")
        .extends("\\DOMDocument")
        .method(method("createFromFile")
            .static_()
            .param("filename", TypeExpr::Str)
            .param_default("options", TypeExpr::Int, e_int(0))
            .param_default("overrideEncoding", t_nullable(TypeExpr::Str), e_null())
            .returns(t_class("static"))
            .body(vec![
                s_assign("document", e_new_static(Vec::new())),
                s_if(
                    e_not(e_method_call(
                        e_var("document"),
                        "load",
                        vec![e_var("filename"), e_var("options")],
                    )),
                    vec![s_throw(e_new_fq(
                        "Exception",
                        vec![e_str("Failed to load XML from file")],
                    ))],
                    Vec::new(),
                    None,
                ),
                s_if(
                    e_prop(e_var("document"), "__elephc_simplexml"),
                    vec![s_expr(e_method_call(
                        e_prop(e_var("document"), "__elephc_simplexml"),
                        "__elephc_set_document_encoding",
                        vec![e_str("UTF-8")],
                    ))],
                    Vec::new(),
                    None,
                ),
                s_return(e_var("document")),
            ]))
        .method(method("createFromString")
            .static_()
            .param("source", TypeExpr::Str)
            .param_default("options", TypeExpr::Int, e_int(0))
            .param_default("overrideEncoding", t_nullable(TypeExpr::Str), e_null())
            .returns(t_class("static"))
            .body(vec![
                s_assign("document", e_new_static(Vec::new())),
                s_if(
                    e_not(e_method_call(
                        e_var("document"),
                        "loadXML",
                        vec![e_var("source"), e_var("options")],
                    )),
                    vec![s_throw(e_new_fq(
                        "Exception",
                        vec![e_str("Failed to load XML from string")],
                    ))],
                    Vec::new(),
                    None,
                ),
                s_if(
                    e_prop(e_var("document"), "__elephc_simplexml"),
                    vec![s_expr(e_method_call(
                        e_prop(e_var("document"), "__elephc_simplexml"),
                        "__elephc_set_document_encoding",
                        vec![e_str("UTF-8")],
                    ))],
                    Vec::new(),
                    None,
                ),
                s_return(e_var("document")),
            ]))
        .build()
}

/// Prepends the Termwind DOM HTML prelude when the program names a DOM class.
///
/// `force` exists for the codegen harness and future opt-in; ordinary compiles
/// pass `false` and rely on `program_uses_dom_html`.
pub fn inject_if_used(
    program: Program,
    force: bool,
    inventory: &mut elephc_core::prelude_inventory::PreludeInventory,
) -> Program {
    elephc_chopper::syntax::compiler_stack::with_compiler_stack(|| {
        inject_if_used_on_compiler_stack(program, force, inventory)
    })
}

/// Keeps detector cloning, recursive scanning and prelude construction inside the phase budget.
fn inject_if_used_on_compiler_stack(
    program: Program,
    force: bool,
    inventory: &mut elephc_core::prelude_inventory::PreludeInventory,
) -> Program {
    let Some((mut combined, walker)) = pending_prelude(&program, force, inventory) else {
        return program;
    };
    inventory.record_program("dom-html", &combined);
    combined.extend(program);
    if walker { crate::core_prelude::ensure_weak_reference(combined, inventory) }
    else { combined }
}

/// Selects missing declarations, allowing autoload to upgrade an exception-only prelude.
fn pending_prelude(
    program: &[elephc_chopper::syntax::parser::ast::Stmt],
    force: bool,
    inventory: &elephc_core::prelude_inventory::PreludeInventory,
) -> Option<(Program, bool)> {
    use elephc_chopper::syntax::parser::ast::StmtKind;

    let injected = inventory.groups.get("dom-html");
    if injected.is_some_and(|group| group.classes.contains("domdocument")) {
        return None;
    }
    if !force && !detect::program_uses_dom_html(program) {
        return None;
    }
    let exception = injected.is_some_and(|group| group.classes.contains("domexception"));
    let walker = force || detect::program_uses_dom_walker(program);
    if exception && !walker {
        return None;
    }
    let mut prelude = declarations();
    prelude.retain(|stmt| match &stmt.kind {
        StmtKind::ClassDecl { name, .. } if name.eq_ignore_ascii_case("DOMException") => !exception,
        _ => walker,
    });
    Some((prelude, walker))
}

/// Discovers DOM references loaded by autoload without reinjecting an existing prelude.
/// Only the new declarations are resolved, preserving already-resolved application names.
pub fn inject_after_autoload(
    program: Program,
    inventory: &mut elephc_core::prelude_inventory::PreludeInventory,
) -> Result<Program, CompileError> {
    elephc_chopper::syntax::compiler_stack::with_compiler_stack(|| {
        let Some((prelude, walker)) = pending_prelude(&program, false, inventory) else {
            return Ok(program);
        };
        let mut combined = elephc_core::hooks::resolve::get()(prelude)?;
        inventory.record_program("dom-html", &combined);
        combined.extend(program);
        Ok(if walker { crate::core_prelude::ensure_weak_reference(combined, inventory) }
            else { combined })
    })
}


