//! Purpose:
//! Static callback name and source-instruction recovery.
//!
//! Called from:
//! - `crate::codegen::lower_inst::builtins::arrays`.
//!
//! Key details:
//! - Preserves callback ABI, target parity, array storage, and ownership contracts.

use super::*;

/// Static callback operand metadata recovered from a literal-producing EIR instruction.
pub(super) struct StaticCallbackName {
    pub(super) name: String,
    pub(super) kind: StaticCallbackOperandKind,
    pub(super) receiver: Option<ValueId>,
}

/// Classifies whether a static callback came from a PHP string or `foo(...)` syntax.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum StaticCallbackOperandKind {
    StringLiteral,
    FirstClassCallable,
}

/// Returns whether a recovered callback is a bound method whose body the receiver's runtime class
/// selects, so only the descriptor created for it names the code to run.
///
/// That includes a private method of the calling class that wins over the one the receiver's
/// static class names: the direct binding enters the latter.
pub(super) fn callback_method_is_open(
    ctx: &FunctionContext<'_>,
    callback: &StaticCallbackName,
) -> Result<bool> {
    let (Some(("object", method)), Some(receiver)) =
        (callback.name.rsplit_once("::"), callback.receiver)
    else {
        return Ok(false);
    };
    let PhpType::Object(class_name) = ctx.value_php_type(receiver)?.codegen_repr() else {
        return Ok(false);
    };
    let (class_name, method_key) = (class_name.trim_start_matches('\\'), php_symbol_key(method));
    Ok(crate::codegen::lower_inst::callables::receiver_targets::receiver_method_is_open(
        ctx, class_name, &method_key,
    ) || crate::types::receiver_methods::scope_private_shadows(
        &ctx.module.class_infos,
        &ctx.module.interface_infos,
        class_name,
        &method_key,
        ctx.lexical_class(),
    ))
}

/// Returns whether a callback is a `[$object, 'method']` literal whose method body the
/// receiver's runtime class selects.
pub(super) fn callable_array_method_is_open(
    ctx: &FunctionContext<'_>,
    callback: ValueId,
    owner: &str,
) -> Result<bool> {
    let is_callable_array = matches!(
        ctx.value_php_type(callback)?.codegen_repr(),
        PhpType::Array(elem) if matches!(elem.codegen_repr(), PhpType::Mixed | PhpType::Str)
    );
    if !is_callable_array {
        return Ok(false);
    }
    match static_callable_array_callback_name(ctx, callback, owner)? {
        Some(callback) => callback_method_is_open(ctx, &callback),
        None => Ok(false),
    }
}

/// Returns a static callback name from a string literal or `foo(...)` descriptor instruction.
pub(super) fn static_callback_name_operand(
    ctx: &FunctionContext<'_>,
    value: ValueId,
    owner: &str,
) -> Result<StaticCallbackName> {
    let inst_ref = static_callback_source_instruction(ctx, value, owner)?;
    let receiver = inst_ref.operands.first().copied();
    let kind = match inst_ref.op {
        Op::ConstStr => StaticCallbackOperandKind::StringLiteral,
        Op::FirstClassCallableNew | Op::CallableValueNew | Op::CallableArrayNew => StaticCallbackOperandKind::FirstClassCallable,
        _ => unreachable!("callback source instruction was validated earlier"),
    };
    let data = match inst_ref.immediate.as_ref() {
        Some(Immediate::Data(data))
        | Some(Immediate::ProfiledData { data, .. }) => data,
        _ => {
            return Err(CodegenIrError::invalid_module(format!(
                "{} string literal has no data id",
                owner
            )));
        }
    };
    let name = ctx
        .module
        .data
        .strings
        .get(data.as_raw() as usize)
        .cloned()
        .ok_or_else(|| CodegenIrError::missing_entry("data string", data.as_raw()))?;
    Ok(StaticCallbackName {
        name,
        kind,
        receiver,
    })
}

/// Returns the literal callback-producing instruction for a callback operand.
pub(super) fn static_callback_source_instruction<'a>(
    ctx: &'a FunctionContext<'_>,
    value: ValueId,
    owner: &str,
) -> Result<&'a Instruction> {
    let value = strip_static_callback_acquire(ctx, value)?;
    let Some(value_ref) = ctx.function.value(value) else {
        return Err(CodegenIrError::missing_entry("value", value.as_raw()));
    };
    let ValueDef::Instruction { block, index, inst } = value_ref.def else {
        return Err(CodegenIrError::unsupported(format!(
            "{} with non-static callback operand",
            owner
        )));
    };
    let Some(inst_ref) = ctx.function.instruction(inst) else {
        return Err(CodegenIrError::missing_entry("instruction", inst.as_raw()));
    };
    if inst_ref.op == Op::LoadLocal {
        return static_callback_local_source_instruction(ctx, block, index, inst_ref, owner);
    }
    require_static_callback_source(inst_ref, owner)
}

/// Returns whether a callback operand can use the static callback binding path.
///
/// A receiver-bound callable whose receiver may select an override has no static target: only
/// its descriptor knows the method, so it is not recoverable. Neither is one whose method does
/// not declare exactly the `passed` arguments: its descriptor supplies the defaults.
pub(super) fn static_callback_operand_is_recoverable(
    ctx: &FunctionContext<'_>,
    value: ValueId,
    passed: usize,
) -> bool {
    static_callback_name_operand(ctx, value, "static callback probe").is_ok_and(|callback| {
        !callback_method_is_open(ctx, &callback).unwrap_or(true)
            && static_receiver_method_signature(ctx, &callback)
                .is_none_or(|sig| sig.variadic.is_none() && sig.params.len() == passed)
    })
}

/// Returns the signature of the method a receiver-bound callback names in the receiver's
/// static class, or `None` for any other callback.
fn static_receiver_method_signature<'a>(
    ctx: &'a FunctionContext<'_>,
    callback: &StaticCallbackName,
) -> Option<&'a crate::types::FunctionSig> {
    let (receiver, method) = (callback.receiver?, callback.name.strip_prefix("object::")?);
    let PhpType::Object(class_name) = ctx.value_php_type(receiver).ok()?.codegen_repr() else {
        return None;
    };
    let class = ctx.module.class_infos.get(class_name.trim_start_matches('\\'))?;
    class.methods.get(&php_symbol_key(method))
}

/// Returns true when a callback operand is a dynamic callable local, such as a parameter.
pub(super) fn descriptor_callback_local_without_same_block_store(
    ctx: &FunctionContext<'_>,
    value: ValueId,
) -> Result<bool> {
    let value = strip_static_callback_acquire(ctx, value)?;
    let Some(value_ref) = ctx.function.value(value) else {
        return Err(CodegenIrError::missing_entry("value", value.as_raw()));
    };
    let ValueDef::Instruction { block, index, inst } = value_ref.def else {
        return Ok(false);
    };
    let Some(inst_ref) = ctx.function.instruction(inst) else {
        return Err(CodegenIrError::missing_entry("instruction", inst.as_raw()));
    };
    if inst_ref.op != Op::LoadLocal {
        return Ok(false);
    }
    let Some(Immediate::LocalSlot(slot)) = inst_ref.immediate else {
        return Err(CodegenIrError::invalid_module(
            "array_map callback load_local has no local slot",
        ));
    };
    if same_block_store_before(ctx, block, index, slot)? {
        return Ok(false);
    }
    Ok(ctx.local_php_type(slot)? == PhpType::Callable)
}

/// Returns true when the selected local slot is stored earlier in the same EIR block.
pub(super) fn same_block_store_before(
    ctx: &FunctionContext<'_>,
    block: BlockId,
    load_index: u32,
    slot: LocalSlotId,
) -> Result<bool> {
    let block_ref = ctx
        .function
        .block(block)
        .ok_or_else(|| CodegenIrError::missing_entry("block", block.as_raw()))?;
    for (index, inst_id) in block_ref.instructions.iter().enumerate() {
        if index as u32 >= load_index {
            break;
        }
        let inst_ref = ctx
            .function
            .instruction(*inst_id)
            .ok_or_else(|| CodegenIrError::missing_entry("instruction", inst_id.as_raw()))?;
        if inst_ref.op == Op::StoreLocal
            && matches!(inst_ref.immediate, Some(Immediate::LocalSlot(candidate)) if candidate == slot)
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Resolves a local callback load to the last same-block store before that load.
pub(super) fn static_callback_local_source_instruction<'a>(
    ctx: &'a FunctionContext<'_>,
    block: BlockId,
    load_index: u32,
    load_inst: &Instruction,
    owner: &str,
) -> Result<&'a Instruction> {
    let Some(Immediate::LocalSlot(slot)) = load_inst.immediate else {
        return Err(CodegenIrError::invalid_module(format!(
            "{} load_local callback has no local slot",
            owner
        )));
    };
    let block_ref = ctx
        .function
        .block(block)
        .ok_or_else(|| CodegenIrError::missing_entry("block", block.as_raw()))?;
    let mut stored = None;
    for (index, inst_id) in block_ref.instructions.iter().enumerate() {
        if index as u32 >= load_index {
            break;
        }
        let inst_ref = ctx
            .function
            .instruction(*inst_id)
            .ok_or_else(|| CodegenIrError::missing_entry("instruction", inst_id.as_raw()))?;
        if inst_ref.op == Op::StoreLocal
            && matches!(inst_ref.immediate, Some(Immediate::LocalSlot(candidate)) if candidate == slot)
        {
            stored = inst_ref.operands.first().copied();
        }
    }
    let Some(stored) = stored else {
        return Err(CodegenIrError::unsupported(format!(
            "{} with local callback operand that has no prior same-block store",
            owner
        )));
    };
    let Some(value_ref) = ctx.function.value(stored) else {
        return Err(CodegenIrError::missing_entry("value", stored.as_raw()));
    };
    let ValueDef::Instruction { inst, .. } = value_ref.def else {
        return Err(CodegenIrError::unsupported(format!(
            "{} with local callback operand from non-instruction value",
            owner
        )));
    };
    let Some(inst_ref) = ctx.function.instruction(inst) else {
        return Err(CodegenIrError::missing_entry("instruction", inst.as_raw()));
    };
    require_static_callback_source(inst_ref, owner)
}

/// Verifies an instruction directly materializes a callback identity supported by the runtime.
pub(super) fn require_static_callback_source<'a>(
    inst: &'a Instruction,
    owner: &str,
) -> Result<&'a Instruction> {
    if matches!(inst.op, Op::ConstStr | Op::FirstClassCallableNew | Op::CallableValueNew | Op::CallableArrayNew) {
        Ok(inst)
    } else {
        Err(CodegenIrError::unsupported(format!(
            "{} with non-static callback operand",
            owner
        )))
    }
}
