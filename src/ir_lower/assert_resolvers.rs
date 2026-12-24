//! Purpose:
//! Lowers the compiled resolvers that bind the `assert.callback` callback when an assertion
//! fails: one for each class scope that calls `assert()` directly, and one for the global scope.
//!
//! Called from:
//! - `crate::ir_lower::program::lower()`, once closure scopes are specialized.
//! - `crate::codegen::lower_inst::builtins::assert` names a call site's resolver with
//!   `resolver_name()`, and `crate::ir_lower::function` lowers a resolver's body when
//!   `is_resolver_name()` recognizes it.
//! - `crate::ir_passes::inline` keeps a free function's direct `assert()` out of a host of
//!   another scope (`is_direct_assert()`), since the call site's scope picks the resolver.
//!
//! Key details:
//! - php-src resolves the callback each time `assert()` calls it, in the scope of the code that
//!   called `assert()`. elephc resolves a callable in compiled code built for one scope, so
//!   `__rt_assert` calls the resolver of its call site's scope, which binds the callback into the
//!   failure entry of `_assert_bindings`.
//! - The runtime object is shared between programs, so a call site passes its resolver's address
//!   to `__rt_assert` instead of the runtime naming it.
//! - The resolvers exist only when the program can have a callback: a startup `assert.callback`,
//!   compiled code that stores one (`AssertCallbackTake`), or a callable invoked by name or by
//!   value, or evaluated code, any of which may call `assert_options()` or `ini_set()`.
//! - A callable wrapper's `assert()` uses the global resolver, and only for a callback no compiled
//!   code bound, so it resolves in the global scope as the ini wrappers do (#2824).
//! - The resolvers are synthetic functions, which PHP code cannot name or list.

use std::collections::{BTreeMap, HashMap};

use crate::ir::{CoreBuiltinOp, Function, Immediate, Instruction, Module, Op, RuntimeCallTarget, RuntimeFnId};
use crate::parser::ast::ExprKind;
use crate::types::{CheckResult, FunctionSig, PhpType};

/// The kind of the generated resolver names.
const KIND: &str = "assert_callback";

/// Returns the name of the resolver for the class `class_id`, or for the global scope.
pub(crate) fn resolver_name(class_id: Option<u64>) -> String {
    match class_id {
        Some(class_id) => crate::names::internal_generated_function_name(KIND, &[class_id]),
        None => crate::names::internal_generated_function_name(KIND, &[]),
    }
}

/// Returns whether `name` is the name of an assertion callback resolver.
pub(crate) fn is_resolver_name(name: &str) -> bool {
    let global = resolver_name(None);
    let Some(rest) = name.strip_prefix(global.as_str()) else {
        return false;
    };
    rest.is_empty()
        || rest
            .strip_prefix(crate::names::INTERNAL_SYMBOL_SEPARATOR)
            .is_some_and(|id| !id.is_empty() && id.bytes().all(|byte| byte.is_ascii_digit()))
}

/// Returns whether `function` calls `assert()` directly: a callable wrapper's call carries no
/// `strict_types` of its own.
pub(crate) fn calls_assert_directly(function: &Function) -> bool {
    function.instructions.iter().any(is_direct_assert)
}

/// Returns whether an instruction is a direct `assert()` call, which resolves the callback in
/// the scope it runs in, rather than the one a callable wrapper makes.
pub(crate) fn is_direct_assert(inst: &Instruction) -> bool {
    inst.op == Op::RuntimeCall
        && matches!(
            inst.immediate,
            Some(Immediate::RuntimeCall(RuntimeCallTarget::ProfiledFunction {
                target: RuntimeFnId::Assert,
                strict_types: Some(_),
                ..
            }))
        )
}

/// Returns whether the program can have an `assert.callback` callback when an assertion fails.
fn may_have_callback(module: &Module) -> bool {
    let startup = crate::codegen_support::startup_assertion_texts()[4]
        .as_ref()
        .is_some_and(|text| !text.is_empty());
    let features = &module.required_runtime_features;
    if startup || features.descriptor_invoker || features.eval_bridge {
        return true;
    }
    let take = Some(Immediate::I64(CoreBuiltinOp::AssertCallbackTake.as_i64()));
    crate::ir_lower::program::all_lowered_functions(module).any(|function| {
        function
            .instructions
            .iter()
            .any(|inst| inst.op == Op::CoreBuiltin && inst.immediate == take)
    })
}

/// Lowers the resolvers this program needs into `module.functions`.
pub(crate) fn lower(
    module: &mut Module,
    check_result: &CheckResult,
    constants: &HashMap<String, (ExprKind, PhpType)>,
    fiber_return_sigs: &HashMap<String, FunctionSig>,
) {
    if !may_have_callback(module) {
        return;
    }
    let features = &module.required_runtime_features;
    let wrappers = features.descriptor_invoker || features.eval_bridge;
    // The scopes by class id, so the order and the names are deterministic.
    let mut scopes: BTreeMap<Option<u64>, Option<String>> = BTreeMap::new();
    if wrappers {
        scopes.insert(None, None);
    }
    for function in crate::ir_lower::program::all_lowered_functions(module) {
        if !calls_assert_directly(function) {
            continue;
        }
        let class = function
            .lexical_class
            .as_ref()
            .and_then(|class| module.class_infos.get(class).map(|info| (info.class_id, class)));
        match class {
            Some((class_id, class)) => scopes.insert(Some(class_id as u64), Some(class.clone())),
            None => scopes.insert(None, None),
        };
    }
    let functions = check_result.functions.clone();
    for (class_id, scope) in scopes {
        crate::ir_lower::function::lower_scoped_synthetic_function(
            &resolver_name(class_id),
            &[],
            scope.as_deref(),
            &[],
            module,
            check_result,
            &functions,
            constants,
            fiber_return_sigs,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The resolver names are internal symbols, told apart from every other generated name.
    #[test]
    fn resolver_names_are_recognized() {
        assert!(is_resolver_name(&resolver_name(None)));
        assert!(is_resolver_name(&resolver_name(Some(7))));
        assert!(!is_resolver_name("assert_callback"));
        assert!(!is_resolver_name(&format!("{}x", resolver_name(None))));
        assert!(!is_resolver_name(&crate::names::internal_generated_function_name("clone_apply", &[1])));
        assert!(resolver_name(None).starts_with(crate::names::INTERNAL_SYMBOL_SEPARATOR));
    }
}
