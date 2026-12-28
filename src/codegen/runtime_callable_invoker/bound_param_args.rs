//! Purpose:
//! Binds the arguments of a call through a callable to declared parameter types that are not
//! one plain scalar: nullable, union, class, `array`, `iterable`, `callable`, `object`,
//! `false`/`null`, and every element a typed variadic collects.
//!
//! Called from:
//! - The indexed and associative argument builders in the parent module.
//!
//! Key details:
//! - The acceptance and conversion rules live in one module routine (`BIND_PARAM_HELPER`),
//!   shared with direct calls; an invoker only passes the parameter's table and the caller's
//!   strictness, which it reads from the invocation profile word.
//! - A bound argument is always an owned boxed cell. An owned source is rooted in the
//!   invoker's conversion slot while the routine runs, because converting it can call user
//!   code (`__toString()`, an error handler) that throws.
//! - A refusal jumps to the module's shared refusal routine, which names the callee from the
//!   descriptor. A variadic element's position is only known at run time, so its message
//!   prefix leaves the position out and the routine writes it.

use super::*;
use crate::codegen::lower_inst::{
    emit_branch_if_refused, BIND_PARAM_HELPER, INVOKER_REFUSE_ARGUMENT_HELPER,
};

/// One declared parameter an invoker binds through the module routine.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::codegen) struct BoundParameter {
    /// Zero-based position among the PHP-visible parameters.
    pub(in crate::codegen) index: usize,
    /// The parameter name, or `None` for a variadic, whose message names only a position.
    pub(in crate::codegen) name: Option<String>,
    /// PHP's spelling of the declared type.
    pub(in crate::codegen) type_name: String,
    /// Data symbol of the binding table.
    pub(in crate::codegen) table: String,
}

/// Where the position a refusal reports comes from.
#[derive(Clone, Copy)]
pub(super) enum ArgumentPosition {
    /// The parameter's own position, already spelled in the message prefix.
    Declared,
    /// `register + base`, for a positional variadic element.
    Register(&'static str, usize),
    /// The word at this temporary stack offset, for a variadic hash entry.
    Stack(usize),
}

/// Binds the boxed argument in the integer result register, leaving an owned boxed cell there.
///
/// `owned` says whether the source cell belongs to the invoker; the routine then consumes it.
pub(super) fn bind(
    emitter: &mut Emitter,
    ctx: &mut InvokerEmitContext,
    data: &mut DataSection,
    parameter: &BoundParameter,
    owned: bool,
    position: ArgumentPosition,
) {
    let target = emitter.target;
    let result = abi::int_result_reg(emitter);
    let refuse = ctx.next_label("bound_param_refuse");
    let done = ctx.next_label("bound_param_done");
    if owned {
        ctx.argument_owners.record_coercion_source(emitter);
        abi::emit_push_reg(emitter, result);
    }
    // -- pass the declared type's table and the caller's strictness --
    let strict = abi::int_arg_reg_name(target, 2);
    abi::load_at_offset(emitter, strict, INVOKER_SCOPE_OFFSET);
    match target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("asr {strict}, {strict}, #2"));        // recover the weak/strict scope from the encoded profile
            emitter.instruction(&format!("cmn {strict}, #2"));                  // strict callers pass -2 or -class_id-3
            emitter.instruction(&format!("cset {strict}, le"));                 // one selects strict_types=1 binding
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("sar {strict}, 2"));                   // recover the weak/strict scope from the encoded profile
            emitter.instruction(&format!("cmp {strict}, -2"));                  // strict callers pass -2 or -class_id-3
            emitter.instruction("setle dl");                                    // one selects strict_types=1 binding
            emitter.instruction("movzx edx, dl");                               // widen the flag to the whole argument register
        }
    }
    abi::emit_symbol_address(emitter, abi::int_arg_reg_name(target, 1), &parameter.table);
    abi::emit_call_label(emitter, BIND_PARAM_HELPER);
    emit_branch_if_refused(emitter, &refuse);
    if owned {
        // -- the bound cell takes over: root it while the source is released --
        ctx.argument_owners.record_coercion_source(emitter);
        abi::emit_push_reg(emitter, result);
        abi::emit_load_temporary_stack_slot(emitter, result, 16);
        abi::emit_decref_if_refcounted(emitter, &PhpType::Mixed);
        abi::emit_pop_reg(emitter, result);
        abi::emit_release_temporary_stack(emitter, 16);
        ctx.argument_owners.clear_coercion_source(emitter);
    }
    abi::emit_jump(emitter, &done);
    emitter.label(&refuse);
    emit_refusal(emitter, ctx, data, parameter, owned, position);
    emitter.label(&done);
}

/// Hands the refused cell in the integer result register to the shared refusal routine.
fn emit_refusal(
    emitter: &mut Emitter,
    ctx: &InvokerEmitContext,
    data: &mut DataSection,
    parameter: &BoundParameter,
    owned: bool,
    position: ArgumentPosition,
) {
    let prefix = match (&parameter.name, position) {
        (Some(name), ArgumentPosition::Declared) => format!(
            "(): Argument #{} (${name}) must be of type {}, ", parameter.index + 1, parameter.type_name,
        ),
        _ => format!(" must be of type {}, ", parameter.type_name),
    };
    let target = emitter.target;
    let (prefix_label, prefix_len) = data.add_string(prefix.as_bytes());
    let site = abi::int_arg_reg_name(target, 4);
    // -- site word: the run-time position above the "no caller location" bit --
    match position {
        ArgumentPosition::Declared => abi::emit_load_int_immediate(emitter, site, 0),
        ArgumentPosition::Register(register, base) => {
            abi::emit_reg_move(emitter, site, register);
            match target.arch {
                Arch::AArch64 => emitter.instruction(&format!("add {site}, {site}, #{}", base + 1)), // one-based position of this element
                Arch::X86_64 => emitter.instruction(&format!("add {site}, {}", base + 1)), // one-based position of this element
            }
        }
        ArgumentPosition::Stack(offset) => {
            // An owned source still occupies one temporary slot above the caller's offsets.
            abi::emit_load_temporary_stack_slot(emitter, site, offset + if owned { 16 } else { 0 });
        }
    }
    emit_site_word(emitter, ctx, site);
    abi::emit_symbol_address(emitter, abi::int_arg_reg_name(target, 1), &prefix_label);
    abi::emit_load_int_immediate(emitter, abi::int_arg_reg_name(target, 2), prefix_len as i64);
    abi::load_at_offset(emitter, abi::int_arg_reg_name(target, 3), INVOKER_DESCRIPTOR_OFFSET);
    abi::emit_jump(emitter, INVOKER_REFUSE_ARGUMENT_HELPER);
}

/// Shifts a position into the refusal routine's site word and marks an internal callee, whose
/// `TypeError` never names the caller's location.
pub(super) fn emit_site_word(emitter: &mut Emitter, ctx: &InvokerEmitContext, site: &str) {
    let internal = ctx.scalar_guards.as_ref().is_some_and(|guards| guards.internal_callee);
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("lsl {site}, {site}, #1"));            // keep bit zero for the caller-location switch
            if internal {
                emitter.instruction(&format!("orr {site}, {site}, #1"));        // an internal callee reports no caller location
            }
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("shl {site}, 1"));                     // keep bit zero for the caller-location switch
            if internal {
                emitter.instruction(&format!("or {site}, 1"));                  // an internal callee reports no caller location
            }
        }
    }
}

/// Loads, owns and binds one positional variadic element whose borrowed cell is in the integer
/// result register, then converts it to the collector's element storage.
///
/// Returns the stored type; the value in its result registers is owned by the collector.
pub(super) fn bind_variadic_element(
    emitter: &mut Emitter,
    ctx: &mut InvokerEmitContext,
    data: &mut DataSection,
    parameter: &BoundParameter,
    element_ty: &PhpType,
    position: ArgumentPosition,
) -> PhpType {
    let marker = ctx.next_label("bound_variadic_reference");
    let owned = ctx.next_label("bound_variadic_owned");
    let tag = abi::secondary_scratch_reg(emitter);
    // -- a variable argument may travel as a reference marker: read its value --
    abi::emit_load_from_address(emitter, tag, abi::int_result_reg(emitter), 0);
    emit_branch_if_invoker_ref_cell_tag(tag, &marker, emitter);
    abi::emit_incref_if_refcounted(emitter, &PhpType::Mixed);
    abi::emit_jump(emitter, &owned);
    emitter.label(&marker);
    emit_box_loaded_invoker_ref_cell_value_as_mixed(emitter, ctx);
    emitter.label(&owned);
    bind(emitter, ctx, data, parameter, true, position);
    if matches!(element_ty.codegen_repr(), PhpType::Mixed | PhpType::Union(_)) {
        return PhpType::Mixed;
    }
    coerce_owned_mixed(Some(element_ty), true, emitter, ctx, data)
}
