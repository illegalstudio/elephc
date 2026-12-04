//! Purpose:
//! Dispatches stream configuration to `stream_set_option` on an open wrapper.
//!
//! Called from:
//! - The native `stream_set_blocking` and `stream_set_timeout` builtin emitters.
//!
//! Key details:
//! - The wrapper stays alive through return conversion and retirement.
//! - Native booleans bypass boxing; other return shapes use PHP truthiness.

use crate::codegen_support::{abi, emit::Emitter, platform::Arch};
use elephc_memoir::buffers::{
    stream_tables::{self, UserWrapperMethod},
    wrapper_handle_owners::WrapperHandleOwners,
};

use super::user_wrapper::{
    emit_aarch64_handle_lookup, emit_aarch64_method_lookup, emit_x86_handle_lookup,
    emit_x86_method_lookup,
};

/// Emits `__rt_user_wrapper_set_option(fd, option, arg1, arg2) -> bool`.
pub fn emit_user_wrapper_set_option(emitter: &mut Emitter) {
    let owners = WrapperHandleOwners::new(0);
    let frame = WrapperHandleOwners::BYTES + 48;
    let receiver = abi::int_arg_reg_name(emitter.target, 0);
    let result = abi::int_result_reg(emitter);
    let no_handle = "__rt_uwsetopt_no_handle";
    let no_method = "__rt_uwsetopt_no_method";
    let retire = "__rt_uwsetopt_retire";
    let done = "__rt_uwsetopt_done";
    emitter.label_global("__rt_user_wrapper_set_option");
    abi::emit_frame_prologue(emitter, frame);
    match emitter.target.arch {
        Arch::AArch64 => emit_aarch64_handle_lookup(emitter, no_handle),
        Arch::X86_64 => emit_x86_handle_lookup(emitter, no_handle),
    }
    for argument in 1..=3 {
        abi::store_at_offset(emitter, abi::int_arg_reg_name(emitter.target, argument), argument * 8);
    }
    abi::emit_reg_move(emitter, result, receiver);
    owners.emit_retain_receiver(emitter);
    owners.emit_load_receiver(emitter, receiver);
    for argument in 1..=3 {
        abi::load_at_offset(emitter, abi::int_arg_reg_name(emitter.target, argument), argument * 8);
    }
    match emitter.target.arch {
        Arch::AArch64 => emit_aarch64_method_lookup(emitter, no_method, UserWrapperMethod::StreamSetOption),
        Arch::X86_64 => emit_x86_method_lookup(emitter, no_method, UserWrapperMethod::StreamSetOption),
    }
    stream_tables::emit_adapted_user_wrapper_call(emitter, retire);
    abi::emit_call_label(emitter, "__rt_wrapper_owned_bool");
    emitter.label(retire);
    abi::store_at_offset(emitter, result, 8);
    owners.emit_retire(emitter);
    abi::load_at_offset(emitter, result, 8);
    abi::emit_jump(emitter, done);
    emitter.label(no_method);
    owners.emit_retire(emitter);
    emitter.label(no_handle);
    abi::emit_load_int_immediate(emitter, result, 0);
    emitter.label(done);
    abi::emit_frame_restore(emitter, frame);
    abi::emit_return(emitter);
}
