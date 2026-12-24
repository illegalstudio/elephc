//! Purpose:
//! Lowers PHP's assertions: `assert()`, `assert_options()`, and the internal readers and
//! writers of `zend.assertions` and the `assert.*` directives that the `zend.assertions` guard
//! and the injected ini wrappers call.
//!
//! Called from:
//! - `crate::codegen::lower_inst::runtime_functions` for the matching `RuntimeFnId`s.
//!
//! Key details:
//! - `assert()` computes the assertion's truthiness here and hands the description to
//!   `__rt_assert` by kind: 0 none, 1 a borrowed string, 3 a borrowed `Mixed` cell, 4 an owned
//!   cell this lowering boxed (an object or a scalar), which the runtime releases. The runtime
//!   tells a Throwable from a value it converts to a string, and from one php's
//!   `Throwable|string|null` parameter refuses; the kind carries the caller's `strict_types`.
//! - `assert()` also passes its scope's callback resolver (`crate::ir_lower::assert_resolvers`),
//!   which the runtime calls when the assertion fails: php-src resolves the callback in the scope
//!   of `assert()`'s caller. A callable wrapper's call passes the global resolver, for a callback
//!   no compiled code bound.
//! - `assert_options()` passes whether `$value` was given: php tells an omitted value from an
//!   explicit null, and only the direct call carries the difference.
//! - The runtime helpers live in `crate::codegen_support::runtime::system::assertions`.

use crate::codegen::context::FunctionContext;
use crate::codegen::lower_inst::scalar_param_guard::{emit_builtin_int_argument, BuiltinScalarParam};
use crate::codegen::platform::Arch;
use crate::codegen::{abi, CodegenIrError, Result};
use crate::ir::{Immediate, Instruction, RuntimeCallTarget, ValueId};
use crate::types::PhpType;

use super::{ensure_arg_count, expect_operand, store_if_result};

/// Description kinds of `__rt_assert`.
const DESCRIPTION_NONE: i64 = 0;
const DESCRIPTION_STRING: i64 = 1;
const DESCRIPTION_BORROWED_CELL: i64 = 3;
const DESCRIPTION_OWNED_CELL: i64 = 4;

/// Lowers `assert($assertion, $description = null)` into
/// `__rt_assert(truth, kind, a, b, resolver, mode)`.
pub(crate) fn lower_assert(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    if inst.operands.is_empty() || inst.operands.len() > 2 {
        return Err(CodegenIrError::invalid_module(format!(
            "assert expects 1 or 2 operands, got {}",
            inst.operands.len()
        )));
    }
    let assertion = expect_operand(inst, 0)?;
    let strict = if strict_caller(inst) {
        crate::codegen_support::runtime::ASSERT_DESCRIPTION_STRICT
    } else {
        0
    };
    crate::codegen::lower_inst::predicates::emit_value_truthiness(ctx, assertion, "assert")?;
    let result = abi::int_result_reg(ctx.emitter);
    abi::emit_push_reg(ctx.emitter, result);
    let kind = match inst.operands.get(1).copied() {
        None => {
            load_empty_description(ctx);
            DESCRIPTION_NONE
        }
        Some(description) => load_description(ctx, description)?,
    };
    let target = ctx.emitter.target;
    let (first, second) = description_regs(ctx);
    abi::emit_reg_move(ctx.emitter, abi::int_arg_reg_name(target, 3), second);
    abi::emit_reg_move(ctx.emitter, abi::int_arg_reg_name(target, 2), first);
    abi::emit_load_int_immediate(ctx.emitter, abi::int_arg_reg_name(target, 1), kind | strict);
    load_resolver(ctx, inst);
    abi::emit_pop_reg(ctx.emitter, abi::int_arg_reg_name(target, 0));
    abi::emit_call_label(ctx.emitter, "__rt_assert");
    store_if_result(ctx, inst)
}

/// Loads the call site's callback resolver and its mode into the fifth and sixth arguments: a
/// direct call's resolver, compiled for its scope, in mode 0; a callable wrapper's call, the
/// global resolver, which only resolves a callback no compiled code bound; 0 when the program
/// has no such resolver.
fn load_resolver(ctx: &mut FunctionContext<'_>, inst: &Instruction) {
    let target = ctx.emitter.target;
    let (resolver, mode) = (abi::int_arg_reg_name(target, 4), abi::int_arg_reg_name(target, 5));
    let direct = matches!(
        inst.immediate,
        Some(Immediate::RuntimeCall(RuntimeCallTarget::ProfiledFunction { strict_types: Some(_), .. }))
    );
    let class_id = if direct { ctx.lexical_class_id() } else { -1 };
    let name = crate::ir_lower::assert_resolvers::resolver_name(u64::try_from(class_id).ok());
    if ctx.module.functions.iter().any(|function| function.name == name) {
        abi::emit_symbol_address(ctx.emitter, resolver, &crate::names::function_symbol(&name));
        let unbound_only = if direct { 0 } else { crate::codegen_support::runtime::ASSERT_RESOLVE_UNBOUND_ONLY };
        abi::emit_load_int_immediate(ctx.emitter, mode, unbound_only);
    } else {
        abi::emit_load_int_immediate(ctx.emitter, resolver, 0);
        abi::emit_load_int_immediate(ctx.emitter, mode, 0);
    }
}

/// Returns whether the call binds its parameters strictly: a direct call carries its file's
/// `strict_types`; a callable wrapper binds coercively, as php does for the callbacks an internal
/// function such as `array_map()` invokes.
fn strict_caller(inst: &Instruction) -> bool {
    matches!(
        inst.immediate,
        Some(Immediate::RuntimeCall(RuntimeCallTarget::ProfiledFunction { strict_types: Some(true), .. }))
    )
}

/// Returns the two registers a description leaves its words in: the string pair, whose first
/// register also holds a cell pointer.
fn description_regs(ctx: &FunctionContext<'_>) -> (&'static str, &'static str) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => ("x1", "x2"),
        Arch::X86_64 => ("rax", "rdx"),
    }
}

/// Zeroes the description words for a call without one.
fn load_empty_description(ctx: &mut FunctionContext<'_>) {
    let (first, second) = description_regs(ctx);
    abi::emit_load_int_immediate(ctx.emitter, first, 0);
    abi::emit_load_int_immediate(ctx.emitter, second, 0);
}

/// Loads one description into the description registers and returns its kind.
fn load_description(ctx: &mut FunctionContext<'_>, description: ValueId) -> Result<i64> {
    let (first, second) = description_regs(ctx);
    let ty = ctx.raw_value_php_type(description)?;
    match ty.codegen_repr() {
        PhpType::Void | PhpType::Never => {
            load_empty_description(ctx);
            Ok(DESCRIPTION_NONE)
        }
        PhpType::Str => {
            super::strings::load_value_as_string_to_regs(ctx, description, "assert", first, second)?;
            Ok(DESCRIPTION_STRING)
        }
        PhpType::Mixed | PhpType::Union(_) => {
            ctx.load_value_to_result(description)?;
            move_result_to_description(ctx);
            Ok(DESCRIPTION_BORROWED_CELL)
        }
        _ => {
            super::super::generator_instructions::emit_value_as_owned_mixed(ctx, description)?;
            move_result_to_description(ctx);
            Ok(DESCRIPTION_OWNED_CELL)
        }
    }
}

/// Moves a cell pointer from the result register into the first description register.
fn move_result_to_description(ctx: &mut FunctionContext<'_>) {
    let (first, _) = description_regs(ctx);
    let result = abi::int_result_reg(ctx.emitter);
    abi::emit_reg_move(ctx.emitter, first, result);
}

/// Lowers `assert_options($option, $value)` into `__rt_assert_options(option, given, cell)`.
///
/// `$option` binds like php's `int` parameter, by the caller's `strict_types`. A given `$value`
/// reaches the runtime as an owned `Mixed` cell, which it stores as the callback or releases.
pub(crate) fn lower_assert_options(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    if inst.operands.is_empty() || inst.operands.len() > 2 {
        return Err(CodegenIrError::invalid_module(format!(
            "assert_options expects 1 or 2 operands, got {}",
            inst.operands.len()
        )));
    }
    let param = BuiltinScalarParam { function: "assert_options", position: 1, name: "option", strict: strict_caller(inst) };
    emit_builtin_int_argument(ctx, expect_operand(inst, 0)?, &param)?;
    let result = abi::int_result_reg(ctx.emitter);
    abi::emit_push_reg(ctx.emitter, result);
    let target = ctx.emitter.target;
    match inst.operands.get(1).copied() {
        Some(value) => {
            super::super::generator_instructions::emit_value_as_owned_mixed(ctx, value)?;
            abi::emit_reg_move(ctx.emitter, abi::int_arg_reg_name(target, 2), result);
            abi::emit_load_int_immediate(ctx.emitter, abi::int_arg_reg_name(target, 1), 1);
        }
        None => {
            abi::emit_load_int_immediate(ctx.emitter, abi::int_arg_reg_name(target, 2), 0);
            abi::emit_load_int_immediate(ctx.emitter, abi::int_arg_reg_name(target, 1), 0);
        }
    }
    abi::emit_pop_reg(ctx.emitter, abi::int_arg_reg_name(target, 0));
    abi::emit_call_label(ctx.emitter, "__rt_assert_options");
    store_if_result(ctx, inst)
}

/// Lowers the internal `__elephc_assertions_enabled()`: whether `zend.assertions` is above 0.
pub(crate) fn lower_assertions_enabled(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    ensure_arg_count(inst, "__elephc_assertions_enabled", 0)?;
    let result = abi::int_result_reg(ctx.emitter);
    abi::emit_load_symbol_to_reg(ctx.emitter, result, "_assert_values", 0);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("cmp x0, #0");                              // compare zend.assertions with 0
            ctx.emitter.instruction("cset x0, gt");                             // only a positive value runs the assertion
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("cmp rax, 0");                              // compare zend.assertions with 0
            ctx.emitter.instruction("setg al");                                 // only a positive value runs the assertion
            ctx.emitter.instruction("movzx eax, al");                           // widen the flag to a PHP boolean
        }
    }
    store_if_result(ctx, inst)
}

/// Lowers the internal `__elephc_ini_assert_get($directive)`: a fresh `Mixed` cell holding the
/// directive's text, or null for an unset `assert.callback`.
pub(crate) fn lower_ini_assert_get(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    ensure_arg_count(inst, "__elephc_ini_assert_get", 1)?;
    ctx.load_value_to_result(expect_operand(inst, 0)?)?;
    let target = ctx.emitter.target;
    let result = abi::int_result_reg(ctx.emitter);
    abi::emit_reg_move(ctx.emitter, abi::int_arg_reg_name(target, 0), result);
    abi::emit_call_label(ctx.emitter, "__rt_ini_assert_get");
    store_if_result(ctx, inst)
}

/// Lowers the internal `__elephc_ini_assert_set($directive, $value)`: moves or restores the
/// directive and answers its previous text, null, or false when php refuses the change.
pub(crate) fn lower_ini_assert_set(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let name = "__elephc_ini_assert_set";
    ensure_arg_count(inst, name, 2)?;
    ctx.load_value_to_result(expect_operand(inst, 0)?)?;
    let result = abi::int_result_reg(ctx.emitter);
    abi::emit_push_reg(ctx.emitter, result);
    let target = ctx.emitter.target;
    let (pointer, length) = (abi::int_arg_reg_name(target, 1), abi::int_arg_reg_name(target, 2));
    super::strings::load_value_as_string_to_regs(ctx, expect_operand(inst, 1)?, name, pointer, length)?;
    abi::emit_pop_reg(ctx.emitter, abi::int_arg_reg_name(target, 0));
    abi::emit_call_label(ctx.emitter, "__rt_ini_assert_set");
    store_if_result(ctx, inst)
}
