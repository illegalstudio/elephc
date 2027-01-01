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

/// What the raw storage of an object variadic accepts.
#[derive(Clone, Copy)]
pub(in crate::codegen) enum ClassCheck {
    /// The variadic is declared `object`.
    AnyObject,
    /// Instances of a class (kind 0) or an interface (kind 1), by metadata id.
    Instance(u64, i64),
    /// Nothing: the program has no metadata for the declared class.
    Refuse,
}

/// Returns the check for the values of the variadic of `sig`, when its body reads raw objects.
pub(in crate::codegen) fn class_check(
    module: &crate::ir::Module,
    sig: &FunctionSig,
) -> Option<ClassCheck> {
    let index = crate::types::signatures::variadic_param_index(sig)?;
    let PhpType::Array(element) = &sig.params[index].1 else { return None };
    let PhpType::Object(class) = element.codegen_repr() else { return None };
    let class = class.trim_start_matches('\\');
    Some(if class.is_empty() {
        ClassCheck::AnyObject
    } else if let Some(info) = module.class_infos.get(class) {
        ClassCheck::Instance(info.class_id, 0)
    } else if let Some(info) = module.interface_infos.get(class) {
        ClassCheck::Instance(info.interface_id, 1)
    } else {
        ClassCheck::Refuse
    })
}

/// Throws a `TypeError` unless the boxed value in the result register, which it keeps, passes
/// `check`.
pub(super) fn emit_class_check(
    check: ClassCheck,
    emitter: &mut Emitter,
    ctx: &mut InvokerEmitContext,
    data: &mut DataSection,
) {
    let result = abi::int_result_reg(emitter);
    let accepted = ctx.next_label("collector_class_accepted");
    let refused = ctx.next_label("collector_class_refused");
    abi::emit_push_reg(emitter, result);
    match check {
        ClassCheck::AnyObject => {
            // -- ask whether the boxed value is an object --
            abi::emit_call_label(emitter, "__rt_mixed_unbox");
            match emitter.target.arch {
                Arch::AArch64 => {
                    emitter.instruction("cmp x0, #6");                          // is the runtime tag the object tag?
                    emitter.instruction(&format!("b.eq {accepted}"));           // any object satisfies `object`
                }
                Arch::X86_64 => {
                    emitter.instruction("cmp rax, 6");                          // is the runtime tag the object tag?
                    emitter.instruction(&format!("je {accepted}"));             // any object satisfies `object`
                }
            }
        }
        ClassCheck::Instance(id, kind) => {
            // -- ask whether the boxed value is an instance of the declared class --
            abi::emit_load_temporary_stack_slot(emitter, abi::int_arg_reg_name(emitter.target, 0), 0);
            abi::emit_load_int_immediate(emitter, abi::int_arg_reg_name(emitter.target, 1), id as i64);
            abi::emit_load_int_immediate(emitter, abi::int_arg_reg_name(emitter.target, 2), kind);
            abi::emit_call_label(emitter, "__rt_mixed_instanceof");
            abi::emit_branch_if_int_result_zero(emitter, &refused);
            abi::emit_jump(emitter, &accepted);
        }
        ClassCheck::Refuse => {}
    }
    emitter.label(&refused);
    emit_invoker_throwable(
        emitter, data, "_spl_type_error_class_id",
        "An unpacked value does not have the declared type of the variadic parameter",
    );
    emitter.label(&accepted);
    abi::emit_pop_reg(emitter, result);
}
