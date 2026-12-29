//! Purpose:
//! Optimizes the method bodies the checker retained in `ClassInfo::method_decls` when they hold
//! a `$GLOBALS` access whose key is still computed.
//!
//! Called from:
//! - `crate::optimize::optimize_checked_program()`, after the program itself is optimized.
//!
//! Key details:
//! - EIR lowers class and enum methods from these checker copies (trait methods only exist
//!   there, flattened into each consuming class), so the optimized program AST never reaches it.
//!   A program global is addressed by its compile-time name: a key such as `"fl" . "ag"` held in
//!   a local has to be folded in the retained copy too, or the access would name no symbol.
//! - The copies run through the same phases as the program instead of borrowing the optimized AST
//!   body by span: loop unrolling moves spans, and a trait body differs from its flattened copy.
//! - Bodies without such a key are left alone. A key that is still computed afterwards is refused
//!   by `crate::ir_lower::lower_program()`.

use std::collections::HashMap;

use crate::global_decls::find_dynamic_globals_key;
use crate::names::Name;
use crate::parser::ast::{ClassMethod, Program, Stmt, StmtKind};
use crate::types::{CheckResult, ClassInfo};

/// Runs `optimize` over every retained method body that holds a computed `$GLOBALS` key.
///
/// The affected methods are presented as one class declaration per owner, so class-sensitive
/// phases see the class the body is emitted for. Methods come back in the order they were given.
pub(super) fn optimize_dynamic_globals_methods(
    check: &mut CheckResult,
    optimize: impl FnOnce(Program, &CheckResult) -> Program,
) {
    let program: Program = affected_methods(&check.classes)
        .into_iter()
        .map(|(name, methods)| class_declaration(name, &check.classes[name], methods))
        .collect();
    if program.is_empty() {
        return;
    }
    for statement in optimize(program, check) {
        let StmtKind::ClassDecl { name, methods, .. } = statement.kind else {
            unreachable!("the optimizer keeps class declarations")
        };
        let info = check.classes.get_mut(&name).expect("the class was read from this table");
        let retained = info.method_decls.iter_mut().filter(|method| has_dynamic_key(method));
        for (retained, optimized) in retained.zip(methods) {
            debug_assert_eq!(retained.name, optimized.name);
            retained.body = optimized.body;
        }
    }
}

/// Returns whether a method body reads or writes `$GLOBALS` through a computed key.
fn has_dynamic_key(method: &ClassMethod) -> bool {
    find_dynamic_globals_key(&method.body).is_some()
}

/// Collects the affected methods of each class, in class-name order so the result is deterministic.
fn affected_methods(classes: &HashMap<String, ClassInfo>) -> Vec<(&String, Vec<ClassMethod>)> {
    let mut affected: Vec<_> = classes
        .iter()
        .filter_map(|(name, info)| {
            let methods: Vec<_> =
                info.method_decls.iter().filter(|method| has_dynamic_key(method)).cloned().collect();
            (!methods.is_empty()).then_some((name, methods))
        })
        .collect();
    affected.sort_by_key(|(name, _)| *name);
    affected
}

/// Builds the declaration that carries one class's affected methods through the optimizer.
fn class_declaration(name: &str, info: &ClassInfo, methods: Vec<ClassMethod>) -> Stmt {
    Stmt::new(
        StmtKind::ClassDecl {
            name: name.to_string(),
            generics: None,
            extends: info.parent.clone().map(Name::from),
            implements: Vec::new(),
            is_abstract: info.is_abstract,
            is_final: info.is_final,
            is_readonly_class: info.is_readonly_class,
            trait_uses: Vec::new(),
            properties: Vec::new(),
            methods,
            constants: Vec::new(),
        },
        info.declaration_span,
    )
}
