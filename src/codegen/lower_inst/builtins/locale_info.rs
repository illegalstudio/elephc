//! Purpose:
//! Lowers ext/standard's locale queries `nl_langinfo()` and `localeconv()`.
//!
//! Called from:
//! - `crate::codegen::lower_inst::runtime_functions` for `RuntimeFnId::NlLanginfo` and
//!   `RuntimeFnId::Localeconv`.
//!
//! Key details:
//! - The runtime helpers live in `crate::codegen_support::runtime::system::locale_info` and
//!   return a fresh boxed `Mixed` cell ready to store.
//! - `nl_langinfo()`'s `$item` binds by PHP's `int` rules here, by the call site's
//!   `strict_types`, before the helper runs, as `getrusage()`'s `$mode` does. Binding can run a
//!   user error handler (a deprecation), so the call's line is published again before the helper
//!   may warn about the item.

use crate::codegen::context::FunctionContext;
use crate::codegen::lower_inst::scalar_param_guard::{emit_builtin_int_argument, BuiltinScalarParam};
use crate::codegen::{abi, Result};
use crate::ir::{Immediate, Instruction, RuntimeCallTarget};

use super::{ensure_arg_count, expect_operand, store_if_result};

/// Lowers `nl_langinfo($item)`.
///
/// A value PHP's `int` parameter refuses (a non-numeric string, an array, an object, and under
/// the caller's `strict_types=1` anything but an int) throws `TypeError` before libc is asked,
/// as in PHP; a coercive `null` binds as 0 after PHP's null-argument deprecation.
pub(crate) fn lower_nl_langinfo(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    ensure_arg_count(inst, "nl_langinfo", 1)?;
    // A direct call carries its file's `strict_types`; a callable wrapper defers it (`None`) and
    // binds coercively here, after its descriptor invoker validated the argument.
    let strict = matches!(
        inst.immediate,
        Some(Immediate::RuntimeCall(RuntimeCallTarget::ProfiledFunction { strict_types: Some(true), .. }))
    );
    let param = BuiltinScalarParam { function: "nl_langinfo", position: 1, name: "item", strict };
    emit_builtin_int_argument(ctx, expect_operand(inst, 0)?, &param)?;
    let result = abi::int_result_reg(ctx.emitter);
    abi::emit_push_reg(ctx.emitter, result);
    crate::codegen::lower_inst::core_builtins::publish_diagnostic_site(ctx, inst);
    let item = abi::int_arg_reg_name(ctx.emitter.target, 0);
    abi::emit_pop_reg(ctx.emitter, item);
    abi::emit_call_label(ctx.emitter, "__rt_nl_langinfo");
    store_if_result(ctx, inst)
}

/// Lowers `localeconv()`, whose helper boxes the current locale's formatting array.
pub(crate) fn lower_localeconv(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    ensure_arg_count(inst, "localeconv", 0)?;
    abi::emit_call_label(ctx.emitter, "__rt_localeconv");
    store_if_result(ctx, inst)
}
