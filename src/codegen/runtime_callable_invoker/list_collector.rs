//! Purpose:
//! Fills a variadic collector with raw elements (`array<int>`, `array<Foo>`) from an argument
//! container that is a hash, such as the array of `call_user_func_array($f, [4 => 1, 9 => 2])`.
//!
//! Called from:
//! - `emit_loaded_assoc_variadic_array_arg()`, when the callee's body reads list storage.
//!
//! Key details:
//! - Such a body cannot read a hash, and boxed cells are not its elements: the values are
//!   converted one by one into a packed list, as the list container's builder does.
//! - `emit_reject_invalid_named_arguments()` already threw for a name this storage cannot hold,
//!   so only values with integer keys reach the list.
//! - The list has room for every entry of the container, so appending never moves it. It is
//!   published before the first conversion, which can throw.
//! - A body that reads raw objects gets only instances of the declared class: the list
//!   container's builder makes the same check.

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

/// Returns whether the collector of `sig`, holding `element`s, reads a list of raw elements.
///
/// A by-reference collector holds reference cells, which this builder does not make.
pub(super) fn reads_raw_elements(sig: &FunctionSig, element: &PhpType) -> bool {
    !variadic_param_is_by_ref(sig)
        && element.codegen_repr() != PhpType::Mixed
        && !crate::types::signatures::variadic_storage_accepts_named_entries(sig)
}

/// Pushes a list of the container's values that no fixed parameter took, and returns its type.
pub(super) fn emit_from_hash(
    source_hash_reg: &str,
    sig: &FunctionSig,
    shape: &InvokerParamShape,
    element: &PhpType,
    emitter: &mut Emitter,
    ctx: &mut InvokerEmitContext,
    data: &mut DataSection,
) -> PhpType {
    let collector = PhpType::Array(Box::new(element.clone()));
    let result = abi::int_result_reg(emitter);
    // -- allocate a list with room for every entry of the argument container --
    abi::emit_load_from_address(
        emitter, abi::int_arg_reg_name(emitter.target, 0), source_hash_reg, 0,
    );
    abi::emit_load_int_immediate(
        emitter, abi::int_arg_reg_name(emitter.target, 1), element.stack_size() as i64,
    );
    abi::emit_call_label(emitter, "__rt_array_new");
    abi::emit_push_reg(emitter, result);
    ctx.argument_owners.record_pushed(shape.variadic_owner_index(), &collector, emitter);
    let list = list_reg(emitter);
    emitter.instruction(&format!("mov {list}, {result}"));                      // keep the list pointer for its element type stamp
    crate::codegen::emit_array_value_type_stamp(emitter, list, element);
    emit_loaded_assoc_variadic_entries(
        source_hash_reg,
        sig,
        shape.visible_regular,
        shape.visible_regular,
        0,
        false,
        Some(element),
        emitter,
        ctx,
        data,
    );
    collector
}

/// Converts the walked entry, saved at `value_offsets` (low word, high word, tag), to `element`
/// and appends it to the list saved at `list_offset`.
pub(super) fn emit_append_entry(
    list_offset: usize,
    value_offsets: [usize; 3],
    element: &PhpType,
    emitter: &mut Emitter,
    ctx: &mut InvokerEmitContext,
    data: &mut DataSection,
) {
    let (lo, hi, tag) = raw_hash_value_regs(emitter);
    for (reg, offset) in [lo, hi, tag].into_iter().zip(value_offsets) {
        abi::emit_load_temporary_stack_slot(emitter, reg, offset);
    }
    // -- convert the value to an owned element, then store it behind the last one --
    let pushed = push_loaded_mixed_hash_value_arg(Some(element), emitter, ctx, data);
    restore_pushed_value_after_release(emitter, &pushed);
    let list = list_reg(emitter);
    let (length, address, offset) = match emitter.target.arch {
        Arch::AArch64 => ("x10", "x11", "x12"),
        Arch::X86_64 => ("r10", "r11", "rcx"),
    };
    abi::emit_load_temporary_stack_slot(emitter, list, list_offset);
    abi::emit_load_from_address(emitter, length, list, 0);
    emit_store_current_value_to_array_slot(emitter, &pushed, list, address, offset, length);
    emit_increment_reg(emitter, length);
    abi::emit_store_to_address(emitter, length, list, 0);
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

/// Returns a register for the list pointer that no result register or stamp scratch overlaps.
fn list_reg(emitter: &Emitter) -> &'static str {
    match emitter.target.arch {
        Arch::AArch64 => "x13",
        Arch::X86_64 => "r8",
    }
}
