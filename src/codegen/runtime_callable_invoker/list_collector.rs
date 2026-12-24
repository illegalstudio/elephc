//! Purpose:
//! Checks the values a variadic collector stores as raw objects (`array<Foo>`), when the callee is
//! chosen at run time and its arguments come from an unpacked array.
//!
//! Called from:
//! - `coerce_current_value_to_target()`, while the values of the variadic are being converted.
//!
//! Key details:
//! - Such a body reads every element as an object pointer, so any other value must be refused
//!   before it is stored. The list itself is built by `variadic_tail` or the list container's path.

use super::*;

/// Throws a `TypeError` unless the boxed value in the result register, which it keeps, is an
/// instance of the class the variadic stores (`class` is its metadata id and kind).
pub(super) fn emit_class_check(
    class: (u64, i64),
    emitter: &mut Emitter,
    ctx: &mut InvokerEmitContext,
    data: &mut DataSection,
) {
    let result = abi::int_result_reg(emitter);
    let accepted = ctx.next_label("collector_class_accepted");
    let refused = ctx.next_label("collector_class_refused");
    abi::emit_push_reg(emitter, result);
    // -- ask whether the boxed value is an instance of the declared class --
    abi::emit_load_temporary_stack_slot(emitter, abi::int_arg_reg_name(emitter.target, 0), 0);
    abi::emit_load_int_immediate(emitter, abi::int_arg_reg_name(emitter.target, 1), class.0 as i64);
    abi::emit_load_int_immediate(emitter, abi::int_arg_reg_name(emitter.target, 2), class.1);
    abi::emit_call_label(emitter, "__rt_mixed_instanceof");
    abi::emit_branch_if_int_result_zero(emitter, &refused);
    abi::emit_jump(emitter, &accepted);
    emitter.label(&refused);
    emit_invoker_throwable(
        emitter, data, "_spl_type_error_class_id",
        "An unpacked value does not have the declared type of the variadic parameter",
    );
    emitter.label(&accepted);
    abi::emit_pop_reg(emitter, result);
}
