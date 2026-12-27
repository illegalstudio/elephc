//! Purpose:
//! Allocates the iterator class `ArrayObject::getIterator()` hands out, without its constructor.
//!
//! Called from:
//! - The synthetic `ArrayObject::getIterator()` body in
//!   `crate::types::checker::builtin_spl_classes::storage`.
//!
//! Key details:
//! - The class name was already validated as `ArrayIterator` or a subclass when it was stored.
//! - PHP allocates an abstract `ArrayIterator` subclass here too, so this uses the native-factory
//!   form of constructorless allocation, which skips Reflection's abstract-class refusal.
//! - `internal: true` keeps the primitive out of PHP-visible builtin catalogs.
//! - The class-name immediate restricts allocation to `ArrayIterator` and its descendants, so
//!   codegen emits branches (and metadata) for that class tree only, not every class.

use crate::builtins::semantics::{
    BuiltinArgumentLowering, BuiltinCallablePolicy, BuiltinEffects, BuiltinLowering,
    BuiltinLoweringContext, BuiltinLoweringError, BuiltinRequirements, BuiltinResultOwnership,
    BuiltinResultType, BuiltinRuntimeFunctions, BuiltinSemantics, BuiltinTargetStrategy,
    BuiltinTargetSupport, BuiltinValidation, LoweredBuiltinValue, NormalizedBuiltinCall,
};
use crate::ir::{Effects, Immediate, Op};
use crate::types::PhpType;

builtin! {
    contract: "__elephc_array_iterator_allocate",
    semantics: BuiltinSemantics {
        validation: BuiltinValidation::SignatureOnly,
        result_type: BuiltinResultType::Declared,
        effects: BuiltinEffects::Shared(effects),
        result_ownership: BuiltinResultOwnership::Fresh,
        requirements: BuiltinRequirements::Static(&[]),
        target_strategy: BuiltinTargetStrategy::EirPrimitive,
        target_support: BuiltinTargetSupport::All,
        runtime_functions: BuiltinRuntimeFunctions::None,
        argument_lowering: BuiltinArgumentLowering::Standard,
        array_key_input: None,
        callable: BuiltinCallablePolicy::StaticOnly("compiler-internal ArrayObject iterator allocation"),
        lowering: BuiltinLowering::Eir(lower),
    },
}

/// Models allocation, refcounts, and dynamic class lookup failures conservatively.
fn effects(_: &crate::builtins::semantics::BuiltinSemanticInput<'_>) -> Effects {
    Op::DynamicObjectNewWithoutConstructorMixed.default_effects()
}

/// Lowers to native-factory constructorless allocation restricted to the `ArrayIterator` tree,
/// which admits abstract subclasses.
fn lower(ctx: &mut dyn BuiltinLoweringContext, call: &NormalizedBuiltinCall<'_>)
    -> Result<LoweredBuiltinValue, BuiltinLoweringError>
{
    if call.operands.len() != 1 {
        return Err(BuiltinLoweringError::new("ArrayObject iterator allocation requires a class name"));
    }
    let required_parent = ctx.intern_class_name("ArrayIterator");
    Ok(ctx.emit_value(Op::DynamicObjectNewWithoutConstructorMixed, call.operands.to_vec(),
        Some(Immediate::Data(required_parent)), PhpType::Mixed,
        Op::DynamicObjectNewWithoutConstructorMixed.default_effects(), Some(call.span)))
}
