//! Purpose:
//! Resolves EIR static-call effects through lexical scope and checked class hierarchies.
//!
//! Called from:
//! - The whole-module effect-refinement fixed point and final instruction rewrite.
//!
//! Key details:
//! - `self` and `parent` select an early-bound implementation.
//! - `static` includes concrete implementations even on abstract classes; eval keeps bridge effects.

use super::{
    call_argument_coercion_effects, callable_key,
    literal_parameter_guard_effects, php_symbol_key, resolved_callable_effects,
    Effects, Function, Immediate, Op, RefinementContext,
};

/// Resolves named and lexical receivers, unioning no-interpreter late-static implementations.
pub(super) fn static_call_effects(
    function: &Function,
    instruction: &crate::ir::Instruction,
    context: &RefinementContext<'_>,
) -> Option<Effects> {
    let Immediate::Data(name_id) = instruction.immediate.as_ref()? else { return None; };
    let name = context.data.strings.get(name_id.as_raw() as usize)?;
    // `@late@Class=id;…@static::m`: the scope's private method or one same-signature
    // redeclaration per arm runs, so the call has the union of their effects.
    let (late_private_arms, name) = match name.strip_prefix("@late@") {
        Some(rest) => {
            let (arms, name) = rest.split_once('@')?;
            (Some(arms), name)
        }
        None => (None, name.as_str()),
    };
    let (receiver, method) = name.rsplit_once("::")?;
    let receiver = receiver.trim_start_matches('\\');
    let class_name = match receiver {
        "self" | "static" => function.lexical_class.as_deref()?,
        "parent" => context.classes.get(function.lexical_class.as_deref()?)?.parent.as_deref()?,
        _ => receiver,
    };
    let class_key = php_symbol_key(class_name);
    // The symbol-key index replaces a linear scan over every class per static call site.
    let (class_name, class) = context.classes
        .get_key_value(context.index.by_symbol_key.get(&class_key)?)?;
    let method_key = php_symbol_key(method);
    if receiver != "static" {
        return implementation_effects(function, instruction, context, class, &method_key,
            matches!(receiver, "self" | "parent"));
    }
    if context.has_dynamic_class_barrier {
        return Some(Op::EvalStaticMethodCall.default_effects());
    }
    if let Some(arms) = late_private_arms {
        let mut effects =
            implementation_effects(function, instruction, context, class, &method_key, false)?;
        for arm in arms.split(';') {
            let (arm_class, _) = arm.split_once('=')?;
            let arm_class = context.classes.get(arm_class)?;
            effects |= implementation_effects(
                function, instruction, context, arm_class, &method_key, false,
            )?;
        }
        return Some(effects);
    }
    // With no lexical vtable slot, codegen calls this implementation directly.
    // Private methods are absent from descendant implementation maps.
    if !class.static_vtable_slots.contains_key(&method_key) {
        return implementation_effects(function, instruction, context, class, &method_key, false);
    }

    let mut effects = Effects::PURE;
    let mut found = false;
    let candidates = context.index.subclasses.get(class_name.as_str()).map(Vec::as_slice).unwrap_or(&[]);
    for candidate in candidates {
        #[cfg(test)]
        STATIC_CALL_CANDIDATES.with(|count| count.set(count.get() + 1));
        let Some(class) = context.classes.get(candidate) else { continue; };
        // Calling an abstract class can select its abstract slot instead of any child body.
        // Keep this failure observable even when every concrete override is pure.
        if class.abstract_static_methods.contains(&method_key) {
            effects |= abstract_declaration_effects(function, instruction, class, &method_key)?;
            found = true;
            continue;
        }
        effects |= implementation_effects(function, instruction, context, class, &method_key, false)?;
        found = true;
    }
    found.then_some(effects)
}

/// Abstract slots can run literal guards and argument coercions before failing dispatch.
fn abstract_declaration_effects(
    function: &Function,
    instruction: &crate::ir::Instruction,
    class: &crate::types::ClassInfo,
    method: &str,
) -> Option<Effects> {
    let signature = class.static_methods.get(method)?;
    let guards = literal_parameter_guard_effects(signature.params.iter().map(|(_, ty)| ty));
    let coercions = call_argument_coercion_effects(function, instruction,
        signature.params.iter().enumerate().map(|(index, (_, ty))|
            (ty, signature.ref_params.get(index).copied().unwrap_or(false))));
    Some(Effects::READS_HEAP | Effects::MAY_FATAL | guards | coercions)
}

/// Includes argument coercions and the actual inherited static or lexical-instance body.
fn implementation_effects(
    function: &Function,
    instruction: &crate::ir::Instruction,
    context: &RefinementContext<'_>,
    class: &crate::types::ClassInfo,
    method: &str,
    lexical_instance: bool,
) -> Option<Effects> {
    let (implementation, parameter_offset) =
        if let Some(implementation) = class.static_method_impl_classes.get(method) {
            (implementation, 0)
        } else if lexical_instance {
            // Codegen supplies `$this` separately; EIR operands contain only user arguments.
            (class.method_impl_classes.get(method)?, 1)
        } else {
            return None;
        };
    let target = callable_key(&format!("{implementation}::{method}"));
    resolved_callable_effects(function, instruction, &target, parameter_offset, context)
}

#[cfg(test)]
thread_local! {
    /// Classes `static::` calls considered as late-static candidates, on this thread.
    pub(super) static STATIC_CALL_CANDIDATES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Parent-chain walks `class_is_same_or_subclass` made, on this thread.
    pub(super) static STATIC_CALL_CHAIN_WALKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Returns whether `candidate` is `base` or inherits from it through its parent chain.
///
/// The per-call walk `ClassIndex::subclasses` replaced; kept to check the index against it.
#[cfg(test)]
pub(super) fn class_is_same_or_subclass(
    classes: &crate::fast_hash::FastMap<String, crate::types::ClassInfo>,
    candidate: &str,
    base: &str,
) -> bool {
    STATIC_CALL_CHAIN_WALKS.with(|count| count.set(count.get() + 1));
    let mut current = Some(candidate);
    let mut hops = 0usize;
    while let Some(class_name) = current {
        if class_name == base {
            return true;
        }
        hops += 1;
        if hops > classes.len() {
            return false;
        }
        current = classes.get(class_name).and_then(|class| class.parent.as_deref());
    }
    false
}
