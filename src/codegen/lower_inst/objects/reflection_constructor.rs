//! Purpose:
//! Validates Reflection subclass constructor forwarding before metadata population.
//!
//! Called from:
//! - `crate::codegen::lower_inst::objects::fixed_new::lower_object_new()`.
//!
//! Key details:
//! - Metadata is populated before user constructors run, so every user constructor in the
//!   inheritance chain must forward the builtin owner's leading parameters unchanged.

use super::super::method_name_data;
use super::*;

/// Tells whether a Reflection subclass constructor provably forwards the owner's leading
/// parameters to `parent::__construct()` first, so its metadata can be populated up front.
///
/// php lets a subclass constructor skip the parent entirely (psysh's `ConstructParameter`): the
/// reflector then stays uninitialized and its getters throw "Internal error: Failed to retrieve
/// the reflection object". `false` therefore leaves the metadata unpopulated instead of refusing
/// the program.
pub(super) fn reflection_subclass_forwards_constructor(
    ctx: &FunctionContext<'_>,
    class_name: &str,
    owner_class: &str,
    constructor: Option<&ConstructorCallTarget>,
) -> bool {
    validate_reflection_subclass_constructor_forwarding(ctx, class_name, owner_class, constructor)
        .is_ok()
}

/// Rejects Reflection subclass constructors whose parent metadata arguments cannot be proven.
fn validate_reflection_subclass_constructor_forwarding(
    ctx: &FunctionContext<'_>,
    class_name: &str,
    owner_class: &str,
    constructor: Option<&ConstructorCallTarget>,
) -> Result<()> {
    let Some(constructor) = constructor else {
        return Err(reflection_constructor_forwarding_error(class_name, owner_class));
    };
    if constructor.impl_class == owner_class {
        return Ok(());
    }
    let required_parent_params = ctx
        .module
        .class_infos
        .get(owner_class)
        .and_then(|info| info.methods.get("__construct"))
        .map(|signature| signature.params.len())
        .ok_or_else(|| reflection_constructor_forwarding_error(class_name, owner_class))?;
    let constructor_key = php_symbol_key("__construct");
    let mut impl_class = constructor.impl_class.clone();
    let mut visited = crate::fast_hash::FastSet::default();
    loop {
        if impl_class.eq_ignore_ascii_case(owner_class) {
            return Ok(());
        }
        if !visited.insert(php_symbol_key(&impl_class)) {
            return Err(reflection_constructor_forwarding_error(class_name, owner_class));
        }
        let function = ctx
            .module
            .class_methods
            .iter()
            .find(|function| {
                !function.flags.is_static
                    && function
                        .name
                        .rsplit_once("::")
                        .is_some_and(|(candidate_class, candidate_method)| {
                            candidate_class == impl_class
                                && candidate_method.eq_ignore_ascii_case("__construct")
                        })
            })
            .ok_or_else(|| reflection_constructor_forwarding_error(class_name, owner_class))?;
        // Answered up front (`CalleeFacts::constructor_forwards`) once the constructor's body may
        // be gone; a live body is scanned.
        let forwards = match function
            .callee_facts
            .constructor_forwards
            .as_ref()
            .and_then(|answers| answers.get(required_parent_params))
        {
            Some(answer) => *answer,
            None => constructor_forwards_parent(ctx.module, function, required_parent_params),
        };
        if !forwards {
            return Err(reflection_constructor_forwarding_error(class_name, owner_class));
        }
        let parent_name = ctx
            .module
            .class_infos
            .get(&impl_class)
            .and_then(|info| info.parent.as_deref())
            .ok_or_else(|| reflection_constructor_forwarding_error(class_name, owner_class))?;
        let next_impl = crate::types::constructor_owner(&ctx.module.class_infos, parent_name)
            .and_then(|(_, info)| info.method_impl_classes.get(&constructor_key))
            .cloned()
            .ok_or_else(|| reflection_constructor_forwarding_error(class_name, owner_class))?;
        if next_impl == impl_class {
            return Err(reflection_constructor_forwarding_error(class_name, owner_class));
        }
        impl_class = next_impl;
    }
}

/// How many leading-parameter counts `CalleeFacts::constructor_forwards` answers for.
pub(in crate::codegen) const CONSTRUCTOR_FORWARD_FACT_LIMIT: usize = 16;

/// Whether `function` (a constructor) calls `parent::__construct()` once, as its first action,
/// forwarding its own first `required_parent_params` parameters unchanged.
///
/// The body-dependent half of the forwarding check; the walk up the parent chain stays in
/// [`validate_reflection_subclass_constructor_forwarding`]. Computed ahead of time for every
/// constructor (`block_emit::precompute_callee_facts`), because the constructors of other classes
/// are read while one `new` site is lowered, possibly after their bodies were released.
pub(in crate::codegen) fn constructor_forwards_parent(
    module: &crate::ir::Module,
    function: &crate::ir::Function,
    required_parent_params: usize,
) -> bool {
    let parent_calls = function
        .blocks
        .iter()
        .flat_map(|block| {
            block.instructions.iter().filter_map(move |inst_id| {
                let instruction = function.instruction(*inst_id)?;
                if instruction.op != Op::StaticMethodCall {
                    return None;
                }
                let data = expect_data(instruction).ok()?;
                let target = module.data.strings.get(data.as_raw() as usize)?;
                target
                    .eq_ignore_ascii_case("parent::__construct")
                    .then_some((block, *inst_id, instruction))
            })
        })
        .collect::<Vec<_>>();
    let [(block, call_id, call)] = parent_calls.as_slice() else {
        return false;
    };
    if block.id != function.entry || call.operands.len() < required_parent_params {
        return false;
    }
    if function.params.len() < required_parent_params + 1 {
        return false;
    }
    let Some(forwarded_slots) = function
        .params
        .iter()
        .skip(1)
        .take(required_parent_params)
        .map(|param| {
            function
                .locals
                .iter()
                .find(|local| local.name.as_deref() == Some(param.name.as_str()))
                .map(|local| local.id)
        })
        .collect::<Option<Vec<_>>>()
    else {
        return false;
    };
    if call
        .operands
        .iter()
        .take(required_parent_params)
        .zip(forwarded_slots.iter())
        .any(|(operand, expected)| reflection_forwarded_local(function, *operand) != Some(*expected))
    {
        return false;
    }
    for inst_id in block.instructions.iter().take_while(|inst_id| **inst_id != *call_id) {
        let Some(instruction) = function.instruction(*inst_id) else {
            return false;
        };
        if matches!(
            instruction.immediate,
            Some(Immediate::LocalSlot(slot)) if forwarded_slots.contains(&slot)
        ) && instruction.op != Op::LoadLocal
        {
            return false;
        }
        if !matches!(
            instruction.op,
            Op::ConcatReset
                | Op::LoadLocal
                | Op::Acquire
                | Op::Borrow
                | Op::Move
                // A `mixed` leading parameter (`ReflectionClass::__construct($objectOrClass)`)
                // is forwarded through a box of the local, and the box's own reference is
                // released right after it is acquired for the call.
                | Op::MixedBox
                | Op::Release
                | Op::StoreLocal
                | Op::PushCallOperandOwner
                | Op::Nop
        ) {
            return false;
        }
    }
    true
}

/// Peels ownership-only EIR wrappers to the parameter slot read for one parent argument.
fn reflection_forwarded_local(
    function: &crate::ir::Function,
    mut value: ValueId,
) -> Option<LocalSlotId> {
    loop {
        let value_info = function.value(value)?;
        let ValueDef::Instruction { inst, .. } = value_info.def else {
            return None;
        };
        let instruction = function.instruction(inst)?;
        if instruction.op == Op::LoadLocal {
            return match instruction.immediate {
                Some(Immediate::LocalSlot(slot)) => Some(slot),
                _ => None,
            };
        }
        if !matches!(
            instruction.op,
            Op::Acquire | Op::Borrow | Op::Move | Op::MixedBox
        ) {
            return None;
        }
        value = *instruction.operands.first()?;
    }
}

/// Builds the diagnostic for a Reflection subclass constructor Elephc cannot model safely.
fn reflection_constructor_forwarding_error(
    class_name: &str,
    owner_class: &str,
) -> CodegenIrError {
    CodegenIrError::unsupported(format!(
        "Reflection subclass {}::__construct must directly forward the leading {} constructor parameters unchanged to parent::__construct() as its first action",
        class_name, owner_class
    ))
}
