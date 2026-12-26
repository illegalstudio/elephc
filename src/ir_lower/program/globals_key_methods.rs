//! Purpose:
//! Resolves computed `$GLOBALS` keys in class-like method bodies before they are lowered, and
//! collects the program-global names those bodies address.
//!
//! Called from:
//! - `crate::ir_lower::program::lower_on_compiler_stack()`.
//!
//! Key details:
//! - Methods are lowered from the checker's `ClassInfo::method_decls` (trait methods flattened,
//!   relative types bound), which the post-typecheck AST optimizer never rewrites. A key that is
//!   already a literal in the optimized program can therefore still be computed here, and
//!   lowering a computed key would read or write a detached `$GLOBALS` projection.
//! - The affected bodies go through the same optimizer phases as the program. The flattened
//!   method is optimized rather than replaced by its AST twin: a trait's own body still holds the
//!   `__CLASS__` placeholder, which must not take part in constant folding.
//! - A key that stays computed refuses the program, exactly as in a plain function.

use super::*;
use crate::errors::CompileError;
use crate::global_decls::{
    collect_global_var_names, collect_global_write_names, find_dynamic_globals_key,
};

/// Class-like method bodies whose `$GLOBALS` keys had to be folded, with the global names every
/// class-like method addresses.
#[derive(Default)]
pub(super) struct GlobalsKeyMethods {
    /// Complete method list per class or enum with at least one rewritten body.
    rewritten: HashMap<String, Vec<ClassMethod>>,
    /// Names the method bodies declare `global` or address through `$GLOBALS`.
    pub(super) names: HashSet<String>,
    /// Names the method bodies write through `$GLOBALS`.
    pub(super) writes: HashSet<String>,
}

impl GlobalsKeyMethods {
    /// Returns the methods to lower for `class_name`: the rewritten list when one of its bodies
    /// had a computed `$GLOBALS` key, the checker's declarations otherwise, and `declared` for a
    /// class the checker does not know.
    pub(super) fn methods_to_lower<'a>(
        &'a self,
        class_name: &str,
        check_result: &'a CheckResult,
        declared: &'a [ClassMethod],
    ) -> &'a [ClassMethod] {
        if let Some(methods) = self.rewritten.get(class_name) {
            return methods;
        }
        check_result
            .classes
            .get(class_name)
            .map_or(declared, |class_info| class_info.method_decls.as_slice())
    }
}

/// Folds the computed `$GLOBALS` keys of every checked method body and collects the global names
/// the resulting bodies address.
///
/// `program` is the optimized program, used as the call-effect context. Returns the diagnostic of
/// the first key that is still computed after optimization.
pub(super) fn resolve(
    program: &Program,
    check_result: &CheckResult,
) -> Result<GlobalsKeyMethods, CompileError> {
    let mut class_names: Vec<&String> = check_result.classes.keys().collect();
    class_names.sort();

    let mut resolved = GlobalsKeyMethods::default();
    let mut fragment = Program::new();
    for class_name in &class_names {
        let class_info = &check_result.classes[*class_name];
        for method in &class_info.method_decls {
            if find_dynamic_globals_key(&method.body).is_some() {
                fragment.push(method_carrier(class_name, class_info, method));
            }
        }
    }
    if !fragment.is_empty() {
        let optimized =
            crate::optimize::optimize_checked_fragment(program, fragment, check_result);
        for stmt in optimized {
            let StmtKind::ClassDecl { name, methods, .. } = stmt.kind else {
                continue;
            };
            let target = resolved
                .rewritten
                .entry(name.clone())
                .or_insert_with(|| check_result.classes[&name].method_decls.clone());
            for method in methods {
                let twin = target.iter_mut().find(|candidate| {
                    candidate.is_static == method.is_static && candidate.name == method.name
                });
                if let Some(twin) = twin {
                    twin.body = method.body;
                }
            }
        }
    }

    let (mut names, mut writes) = (HashSet::new(), HashSet::new());
    for class_name in class_names {
        for method in resolved.methods_to_lower(class_name, check_result, &[]) {
            if let Some(span) = find_dynamic_globals_key(&method.body) {
                return Err(dynamic_key_error(span));
            }
            names.extend(collect_global_var_names(&method.body));
            writes.extend(collect_global_write_names(&method.body));
        }
    }
    resolved.names = names;
    resolved.writes = writes;
    Ok(resolved)
}

/// Builds the diagnostic for a `$GLOBALS` key that has no compile-time name.
pub(super) fn dynamic_key_error(span: crate::span::Span) -> CompileError {
    CompileError::new(
        span,
        "Dynamic $GLOBALS keys are not supported; use a literal key",
    )
}

/// Wraps one flattened method in a class declaration the AST optimizer can walk.
fn method_carrier(class_name: &str, class_info: &ClassInfo, method: &ClassMethod) -> Stmt {
    Stmt::new(
        StmtKind::ClassDecl {
            name: class_name.to_string(),
            generics: None,
            extends: class_info.parent.as_deref().map(crate::names::Name::from),
            implements: Vec::new(),
            is_abstract: false,
            is_final: false,
            is_readonly_class: false,
            trait_uses: Vec::new(),
            properties: Vec::new(),
            methods: vec![method.clone()],
            constants: Vec::new(),
        },
        method.span,
    )
}
