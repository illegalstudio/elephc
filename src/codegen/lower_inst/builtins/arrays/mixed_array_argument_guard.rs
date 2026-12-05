//! Purpose:
//! Emits PHP's `<function>(): Argument #N ($array) must be of type array, <type> given` TypeError
//! for a boxed `mixed` argument that holds no array, before an array builtin reads it.
//!
//! Called from:
//! - `crate::codegen::lower_inst::builtins::arrays::misc_dispatch` (`array_first`, `array_last`,
//!   `array_key_first`, `array_key_last`, argument #1).
//! - `crate::codegen::lower_inst::builtins::arrays::map_dispatch` (`array_map` argument #2).
//!
//! Key details:
//! - The checker admits a `mixed` argument to an `array` parameter, so the check is PHP's
//!   run-time one. Without it the edge helpers answered `null` for a string or an int.
//! - The type name follows php-src: `int`, `string`, `float`, `null`, `resource`, `Closure` for a
//!   callable, and the literal `true` / `false` for a bool. Objects use the bounds-checked
//!   runtime class-name lookup shared with `count()`, including namespaced subclasses.
//! - On the array path the guard leaves the UNBOXED container in `holder`, peeled through every
//!   nested Mixed box by `__rt_mixed_unbox`, so the edge helpers never see a box wrapping another
//!   box that their own normalizer would not unwrap. The caller's box keeps owning it.

use crate::codegen::abi;
use crate::codegen::context::FunctionContext;
use crate::codegen::lower_inst::exceptions::emit_type_error;
use crate::codegen::lower_inst::runtime_class_messages;
use crate::codegen::platform::Arch;
use crate::codegen::Result;

/// Runtime Mixed tags that are not array storage, with the type name php-src reports for them.
const NON_ARRAY_TAG_TYPE_NAMES: [(elephc_memoir::ValueTag, &str); 6] = [
    (elephc_memoir::ValueTag::INT, "int"),
    (elephc_memoir::ValueTag::STRING, "string"),
    (elephc_memoir::ValueTag::FLOAT, "float"),
    (elephc_memoir::ValueTag::NULL, "null"),
    (elephc_memoir::ValueTag::RESOURCE, "resource"),
    (elephc_memoir::ValueTag::CALLABLE, "Closure"),
];

/// Checks the boxed `mixed` value in `holder` and raises PHP's TypeError when it holds no array.
/// On the array path `holder` then holds the unboxed container (borrowed from the box); every
/// other caller-saved register may have been clobbered by the unbox call.
///
/// `argument` is the php-src parameter label, e.g. `#1 ($array)` or `#2 ($array)`, because the
/// same runtime check serves `array_map()`'s second parameter and the edge helpers' first.
pub(super) fn emit_mixed_array_argument_guard(
    ctx: &mut FunctionContext<'_>,
    function: &str,
    argument: &str,
    holder: &str,
) -> Result<()> {
    let ok_label = ctx.next_label("mixed_array_arg_ok");
    let bool_label = ctx.next_label("mixed_array_arg_bool");
    let true_label = ctx.next_label("mixed_array_arg_true");
    let false_label = ctx.next_label("mixed_array_arg_false");
    let object_label = ctx.next_label("mixed_array_arg_object");
    let unknown_label = ctx.next_label("mixed_array_arg_unknown");
    let error_labels: Vec<(elephc_memoir::ValueTag, &'static str, String)> =
        NON_ARRAY_TAG_TYPE_NAMES
        .iter()
        .map(|(tag, name)| (*tag, *name, ctx.next_label("mixed_array_arg_error")))
        .collect();
    let result = abi::int_result_reg(ctx.emitter);
    abi::emit_push_reg(ctx.emitter, holder);
    if holder != result {
        ctx.emitter.instruction(&format!("mov {result}, {holder}"));            // __rt_mixed_unbox reads the boxed cell from the result register
    }
    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("mov x9, x0");                              // keep the runtime tag past the pointer restore
            ctx.emitter.instruction("mov x10, x1");                             // keep the low payload word for the bool check
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("mov r10, rax");                            // keep the runtime tag past the pointer restore
            ctx.emitter.instruction("mov r11, rdi");                            // keep the low payload word for the bool check
        }
    }
    abi::emit_pop_reg(ctx.emitter, holder);
    let (tag, payload, beq, jmp) = match ctx.emitter.target.arch {
        Arch::AArch64 => ("x9", "x10", "b.eq", "b"),
        Arch::X86_64 => ("r10", "r11", "je", "jmp"),
    };
    elephc_memoir::emit_compare_value_tag(ctx.emitter, tag, elephc_memoir::ValueTag::INDEXED_ARRAY);
    ctx.emitter.instruction(&format!("{beq} {ok_label}"));                      // an indexed array is accepted
    elephc_memoir::emit_compare_value_tag(ctx.emitter, tag, elephc_memoir::ValueTag::ASSOC_ARRAY);
    ctx.emitter.instruction(&format!("{beq} {ok_label}"));                      // a hash is accepted
    elephc_memoir::emit_compare_value_tag(ctx.emitter, tag, elephc_memoir::ValueTag::BOOL);
    ctx.emitter.instruction(&format!("{beq} {bool_label}"));                    // php-src names the literal true/false, not bool
    for (value, _, label) in &error_labels {
        elephc_memoir::emit_compare_value_tag(ctx.emitter, tag, *value);
        ctx.emitter.instruction(&format!("{beq} {label}"));                     // raise the TypeError naming this payload kind
    }
    elephc_memoir::emit_compare_value_tag(ctx.emitter, tag, elephc_memoir::ValueTag::OBJECT);
    ctx.emitter.instruction(&format!("{beq} {object_label}"));                  // compose the TypeError using the actual object class
    ctx.emitter.instruction(&format!("{jmp} {unknown_label}"));                 // unknown tags retain the safe generic non-array fallback
    ctx.emitter.label(&bool_label);
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("cbz {payload}, {false_label}"));  // a zero bool payload is php-src's false
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("test {payload}, {payload}"));     // inspect the unboxed bool payload
            ctx.emitter.instruction(&format!("jz {false_label}"));              // a zero bool payload is php-src's false
        }
    }
    ctx.emitter.instruction(&format!("{jmp} {true_label}"));                    // every other bool payload is php-src's true
    let message = |type_name: &str| {
        format!("{function}(): Argument {argument} must be of type array, {type_name} given")
    };
    ctx.emitter.label(&false_label);
    emit_type_error(ctx, &message("false"));
    ctx.emitter.label(&true_label);
    emit_type_error(ctx, &message("true"));
    for (_, type_name, label) in &error_labels {
        ctx.emitter.label(label);
        emit_type_error(ctx, &message(type_name));
    }
    ctx.emitter.label(&object_label);
    ctx.emitter.instruction(&format!("mov {result}, {payload}"));               // class lookup reads the bare object, not its Mixed owner
    runtime_class_messages::emit_runtime_class_name_to_string_result(ctx, result, "object");
    runtime_class_messages::emit_concat_static_prefix(
        ctx,
        &format!("{function}(): Argument {argument} must be of type array, "),
    );
    runtime_class_messages::emit_concat_static_suffix(ctx, " given");
    abi::emit_call_label(ctx.emitter, "__rt_str_persist");
    crate::codegen::lower_inst::exceptions::emit_type_error_from_string_result(ctx);
    ctx.emitter.label(&unknown_label);
    emit_type_error(ctx, &message("object"));
    ctx.emitter.label(&ok_label);
    ctx.emitter.instruction(&format!("mov {holder}, {payload}"));               // hand the helper the unboxed container, not the box
    Ok(())
}
