//! Purpose:
//! Verifies target-specific global loads in the JSON self-return finalizer.
//!
//! Called from:
//! - The focused runtime emitter unit suites in CI.
//!
//! Key details:
//! - x86_64 loads global values directly instead of dereferencing the loaded value.

use crate::codegen_support::{emit::Emitter, platform::Target};

/// The final x86_64 state capture must not dereference an already-loaded global value.
#[test]
fn x86_self_return_final_state_does_not_dereference_loaded_globals() {
    let mut emitter = Emitter::new(Target::parse("linux-x86_64").unwrap());
    super::emit_json_encode_object(&mut emitter);
    let assembly = emitter.output();
    let final_state = assembly
        .split_once("__rt_json_obj_finalize_x:\n")
        .unwrap()
        .1;

    for symbol in [
        "_concat_off",
        "_json_last_error",
        "_json_active_flags",
        "_json_active_depth",
        "_json_indent_depth",
        "_json_depth_limit",
    ] {
        assert!(final_state.contains(symbol), "missing final capture of {symbol}");
    }
    assert!(
        !final_state.contains("r8"),
        "final capture dereferences a loaded global through r8:\n{final_state}"
    );
}
