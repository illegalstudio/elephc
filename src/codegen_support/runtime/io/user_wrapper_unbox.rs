//! Purpose:
//! Adapts boxed PHP callback returns to the native stream-wrapper result ABI.
//!
//! Called from:
//! - The fixed-slot wrapper dispatchers for scalar and string results.
//!
//! Key details:
//! - A borrowed return gets an independent owner before conversion can reenter PHP.
//! - Memoir transfers the converted result after retiring the source.

use crate::codegen_support::{abi, emit::Emitter};
use elephc_memoir::buffers::stream_tables::{USER_WRAPPER_DISCARD_HEAP, USER_WRAPPER_DISCARD_STRING};
use elephc_memoir::values::mixed_transfer::{self, ResultShape};

/// Emits conversions and retirement for the native callback return shapes.
pub fn emit_wrapper_result_adapters(emitter: &mut Emitter) {
    emit_conversion(
        emitter, "__rt_wrapper_unbox_int", "__rt_wrapper_unbox_int_owned",
        "__rt_mixed_cast_int", ResultShape::Word,
    );
    emit_conversion(
        emitter, "__rt_wrapper_unbox_string", "__rt_wrapper_unbox_string_owned",
        "__rt_mixed_cast_string", ResultShape::String,
    );
    emit_discarder(emitter, USER_WRAPPER_DISCARD_STRING, true);
    emit_discarder(emitter, USER_WRAPPER_DISCARD_HEAP, false);
    super::user_wrapper_result_box::emit_wrapper_result_boxes(emitter);
}

/// Retires a callback result only when its private return ABI transfers an owner.
fn emit_discarder(emitter: &mut Emitter, entry: &str, string: bool) {
    let owned = format!("{entry}_owned");
    emitter.label_global(entry);
    abi::emit_branch_if_php_return_owned(emitter, &owned);
    abi::emit_return(emitter);
    emitter.label(&owned);
    if string {
        mixed_transfer::emit_move_string_owner_to_result(emitter);
        elephc_memoir::buffers::owned_bytes::emit_tail_release_safe_result(emitter);
    } else {
        elephc_memoir::reference_count::tail_release(emitter);
    }
}

/// Uses the compiled PHP return marker to normalize the source to one owned box.
fn emit_conversion(
    emitter: &mut Emitter, entry: &str, owned: &str, cast: &str, result: ResultShape<'_>,
) {
    emitter.blank();
    emitter.label_global(entry);
    abi::emit_frame_prologue(emitter, 16);
    emit_own_wrapper_box(emitter, owned);
    let source = abi::int_result_reg(emitter);
    mixed_transfer::emit_convert_owned_box(emitter, result, |emitter| {
        abi::emit_reg_move(emitter, abi::int_arg_reg_name(emitter.target, 0), source);
        abi::emit_call_label(emitter, cast);
        if matches!(result, ResultShape::String) {
            abi::emit_own_borrowed_string_return(emitter);
        }
    });
    abi::emit_frame_restore(emitter, 16);
    abi::emit_return(emitter);
}

/// Acquires an owned box if the compiled method only lent its result.
pub(super) fn emit_own_wrapper_box(emitter: &mut Emitter, owned: &str) {
    abi::emit_branch_if_php_return_owned(emitter, owned);
    let source = abi::int_result_reg(emitter);
    abi::emit_push_reg(emitter, source);
    elephc_memoir::reference_count::retain(emitter);
    abi::emit_pop_reg(emitter, source);
    emitter.label(owned);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::{Arch, Platform, Target};
    use crate::codegen_support::runtime::emit_runtime;
    use crate::codegen_support::RuntimeFeatures;

    /// Every helper that reads a wrapper result as a raw scalar must route through the
    /// conversion, on BOTH architectures.
    ///
    /// Two of those families have no behavioural reproducer: no wrapper body written so
    /// far makes `stream_open` or the path ops infer a `Mixed` return, so their mask bit
    /// is never set and removing their conversion changes no observable output. That is
    /// exactly why they need a structural check — a behavioural test cannot tell whether
    /// their wiring is present or has rotted away.
    #[test]
    fn every_scalar_reading_helper_routes_through_the_unbox_conversion() {
        for (platform, arch) in [
            (Platform::MacOS, Arch::AArch64),
            (Platform::Linux, Arch::X86_64),
        ] {
            let mut emitter = Emitter::new(Target::new(platform, arch));
            emitter.emit_text_prelude();
            emit_runtime(&mut emitter, RuntimeFeatures::all());
            let asm = emitter.output();
            let call = if arch == Arch::X86_64 {
                "call __rt_wrapper_unbox_int"
            } else {
                "bl __rt_wrapper_unbox_int"
            };
            let sites = asm.matches(call).count();
            assert!(
                sites >= 11,
                "{arch:?}: only {sites} call sites convert a boxed scalar result; the seven \
                 stream slots plus stream_open, dir_opendir, the path ops and rename should \
                 all be wired"
            );
            assert!(
                asm.contains("__rt_wrapper_unbox_int:"),
                "{arch:?}: the conversion helper itself must be emitted"
            );
        }
    }
}
