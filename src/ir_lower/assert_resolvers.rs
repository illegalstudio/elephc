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
//!   compiled code that stores one (`AssertCallbackTake`, a call left to `assert_options()`),
//!   evaluated code, or a builtin named by a string known only at run time, which may be
//!   `assert_options()` or `ini_set()`. Invoking a `Closure` names no builtin, so a program that
//!   only calls closures gets no resolver.
//! - A callable wrapper's `assert()` uses the global resolver, and only for a callback no compiled
//!   code bound, so it resolves in the global scope as the ini wrappers do (#2824).
//! - The resolvers are synthetic functions, which PHP code cannot name or list.

use std::collections::{BTreeMap, HashMap};

use crate::ir::{
    CoreBuiltinOp, Function, Immediate, Instruction, Module, Op, RuntimeCallTarget, RuntimeFnId, ValueDef,
};
use crate::names::php_symbol_key;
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

/// The builtins a callable wrapper can run to fail an assertion or store a callback.
const ASSERTION_BUILTINS: [&str; 4] = ["assert", "assert_options", "ini_alter", "ini_set"];

/// Returns whether the program can have an `assert.callback` callback when an assertion fails:
/// a startup callback, compiled code that stores one, evaluated code, or a builtin the program
/// can call by a name or value known only at run time.
fn may_have_callback(module: &Module) -> bool {
    let startup = crate::codegen_support::startup_assertion_texts()[4]
        .as_ref()
        .is_some_and(|text| !text.is_empty());
    if startup || module.required_runtime_features.eval_bridge {
        return true;
    }
    let take = Some(Immediate::I64(CoreBuiltinOp::AssertCallbackTake.as_i64()));
    crate::ir_lower::program::all_lowered_functions(module).any(|function| {
        function.instructions.iter().any(|inst| {
            (inst.op == Op::CoreBuiltin && inst.immediate == take)
                || runtime_target(inst) == Some(RuntimeFnId::AssertOptions)
                || names_a_builtin(module, function, inst)
        })
    })
}

/// Returns whether a callable wrapper can run `assert()`: evaluated code, a call the compiler
/// left to the runtime function, or a builtin named at run time.
fn may_assert_through_a_wrapper(module: &Module) -> bool {
    module.required_runtime_features.eval_bridge
        || crate::ir_lower::program::all_lowered_functions(module).any(|function| {
            function.instructions.iter().any(|inst| {
                (runtime_target(inst) == Some(RuntimeFnId::Assert) && !is_direct_assert(inst))
                    || names_a_builtin(module, function, inst)
            })
        })
}

/// Returns the runtime function an instruction calls, if it is a typed runtime call.
fn runtime_target(inst: &Instruction) -> Option<RuntimeFnId> {
    match inst.immediate {
        Some(Immediate::RuntimeCall(RuntimeCallTarget::Function(target)))
        | Some(Immediate::RuntimeCall(RuntimeCallTarget::ProfiledFunction { target, .. }))
            if inst.op == Op::RuntimeCall =>
        {
            Some(target)
        }
        _ => None,
    }
}

/// Returns whether an instruction can call one of `ASSERTION_BUILTINS` through a callable.
///
/// A callable made from a literal, or a literal string callback, names its target in the data
/// pool. Any other string or `mixed` value turned into a callable, invoked, or passed as a
/// builtin's callback can name any builtin. A `Closure|null` value, or a callable already made,
/// names none of its own.
fn names_a_builtin(module: &Module, function: &Function, inst: &Instruction) -> bool {
    let may_name = |index: usize| {
        let Some(value) = inst.operands.get(index).and_then(|value| function.value(*value)) else {
            return false;
        };
        let literal = match value.def {
            ValueDef::Instruction { inst, .. } => function
                .instruction(inst)
                .filter(|definition| definition.op == Op::ConstStr),
            ValueDef::BlockParam { .. } => None,
        };
        match literal {
            Some(literal) => literal_names_an_assertion_builtin(module, literal),
            None => may_hold_a_name(module, &value.php_type),
        }
    };
    match inst.op {
        Op::FirstClassCallableNew | Op::CallableValueNew => literal_names_an_assertion_builtin(module, inst),
        Op::NormalizeCallable | Op::CallableDescriptorInvoke | Op::ExprCall => may_name(0),
        Op::RuntimeCall => runtime_target(inst)
            .is_some_and(|target| target.string_callback_operand_indices().any(may_name)),
        _ => false,
    }
}

/// Returns whether a literal's data-pool name is one of `ASSERTION_BUILTINS`, answering yes when
/// the instruction carries no name.
fn literal_names_an_assertion_builtin(module: &Module, inst: &Instruction) -> bool {
    let data = match inst.immediate {
        Some(Immediate::Data(data)) | Some(Immediate::ProfiledData { data, .. }) => data,
        _ => return true,
    };
    module.data.strings.get(data.as_raw() as usize).is_none_or(|name| {
        ASSERTION_BUILTINS.contains(&php_symbol_key(name.trim_start_matches('\\')).as_str())
    })
}

/// Returns whether a value of this type can be a string naming one of `ASSERTION_BUILTINS`.
///
/// A string or `mixed` value can name any builtin, a `Closure` none. A declared `callable`
/// (lowering erases the type only after the resolvers are lowered) resolves only the builtins
/// written as string literals at declared callables (`Module::declared_callable_names`), as its
/// conversion does.
fn may_hold_a_name(module: &Module, php_type: &PhpType) -> bool {
    match php_type {
        PhpType::Str | PhpType::Mixed => true,
        PhpType::DeclaredCallable => module
            .declared_callable_names
            .iter()
            .any(|name| ASSERTION_BUILTINS.contains(&php_symbol_key(name.trim_start_matches('\\')).as_str())),
        PhpType::Union(members) => members.iter().any(|member| may_hold_a_name(module, member)),
        _ => false,
    }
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
    // The scopes by class id, so the order and the names are deterministic.
    let mut scopes: BTreeMap<Option<u64>, Option<String>> = BTreeMap::new();
    if may_assert_through_a_wrapper(module) {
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
            crate::types::PhpType::Void,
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

    /// Lowers `source` for the host target and lists the assertion resolvers it generated.
    fn resolvers_of(source: &str) -> Vec<String> {
        let module = crate::ir_lower::tests::lower_source_at_for_target(
            source,
            std::path::Path::new("main.php"),
            std::path::Path::new("."),
            crate::codegen::platform::Target::parse("linux-x86_64").unwrap(),
        );
        module.functions.iter().filter(|function| is_resolver_name(&function.name)).map(|function| function.name.clone()).collect()
    }

    /// A resolver exists only when the program can have a callback: invoking closures, or
    /// passing a literal callback naming another builtin, names no assertion builtin, so none is
    /// lowered; a name known only at run time, or a direct install, can store a callback.
    #[test]
    fn resolvers_follow_what_can_store_a_callback() {
        let class = "class A { public function m(): void { assert(false); } }";
        assert!(resolvers_of(&format!("<?php {class} $f = fn(): int => 1; echo $f();")).is_empty());
        assert!(resolvers_of(&format!("<?php {class} $a = ['b', 'a']; usort($a, 'strcmp');")).is_empty());
        let relay = "function relay(callable $f): void { $f(); }";
        assert!(resolvers_of(&format!("<?php {class} {relay} relay(function (): void {{}}); relay('phpversion');")).is_empty());
        let opaque = resolvers_of(&format!("<?php {class} $f = trim(' assert_options '); $f(ASSERT_ACTIVE);"));
        assert_eq!(opaque.len(), 2, "{opaque:?}");
        for parameter in ["callable", "?callable", "callable|false"] {
            let declared = resolvers_of(&format!(
                "<?php {class} function call({parameter} $f): void {{ if ($f) {{ $f(ASSERT_ACTIVE); }} }} call('assert_options');"
            ));
            assert_eq!(declared.len(), 2, "{parameter}: {declared:?}");
        }
        let direct = resolvers_of(&format!("<?php {class} function cb() {{}} assert_options(ASSERT_CALLBACK, 'cb');"));
        assert!(direct.iter().any(|name| *name != resolver_name(None)), "{direct:?}");
    }
}
