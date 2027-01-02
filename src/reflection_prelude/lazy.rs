//! Purpose:
//! Adds PHP 8.4's lazy objects to the reflectors: their life cycle, as PHP code over a few raw
//! operations, and the methods of `ReflectionClass` and `ReflectionProperty` that drive it.
//!
//! Called from:
//! - `crate::reflection_prelude::inject_if_used()`, for a program that names a method that makes an
//!   object lazy.
//!
//! Key details:
//! - `build` declares the two reflectors with the changed methods only; each replaces the one
//!   of the same name, whose ordinary body refuses or answers for an object that is never lazy.
//! - The raw operations are `crate::codegen_support::runtime::objects::lazy`; the accesses that
//!   reach `__elephc_lazy_touch` are chosen by `crate::ir_lower::lazy_objects`.
//! - A temporary object is released before PHP code runs, so that the next object the program
//!   creates gets the number PHP gives it.

mod build;

use crate::parser::ast::{Program, StmtKind};

/// Gives `declarations` the lazy versions of the reflectors' methods and what those call.
pub(super) fn install(declarations: &mut Program) {
    for stmt in build::lazy_declarations() {
        let StmtKind::ClassDecl { name, methods, .. } = &stmt.kind else {
            declarations.push(stmt);
            continue;
        };
        let reflector = declarations.iter_mut().find_map(|known| match &mut known.kind {
            StmtKind::ClassDecl { name: known, methods, .. } if known == name => Some(methods),
            _ => None,
        });
        let Some(known) = reflector else {
            declarations.push(stmt);
            continue;
        };
        for method in methods {
            match known.iter_mut().find(|known| known.name == method.name) {
                Some(slot) => *slot = method.clone(),
                None => known.push(method.clone()),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The built declarations are the parse of the commented PHP form.
    #[test]
    fn built_declarations_match_the_php_reference() {
        crate::synthetic_class::oracle::assert_matches_php(
            &build::lazy_declarations(),
            include_str!("../../tests/fixtures/preludes/reflection_lazy.php"),
            crate::source::SourceMode::Php,
        );
    }

    /// Every method the source changes exists in the ordinary reflectors under the same parameters.
    #[test]
    fn changed_methods_keep_their_signatures() {
        let ordinary = super::super::declarations();
        let mut lazy = ordinary.clone();
        install(&mut lazy);
        let methods = |program: &Program, class: &str| {
            program.iter().find_map(|stmt| match &stmt.kind {
                StmtKind::ClassDecl { name, methods, .. } if name == class => Some(methods.clone()),
                _ => None,
            }).expect("reflector")
        };
        for class in ["ReflectionClass", "ReflectionProperty"] {
            let changed = methods(&lazy, class);
            for known in methods(&ordinary, class) {
                let now = changed.iter().find(|method| method.name == known.name).expect("kept method");
                let names = |method: &crate::parser::ast::ClassMethod| {
                    method.params.iter().map(|(name, ..)| name.clone()).collect::<Vec<_>>()
                };
                assert_eq!(names(now), names(&known), "{class}::{}", known.name);
            }
        }
    }
}
