//! Purpose:
//! Emits PHP's misuse diagnostics for generators: resuming a running one, rewinding or
//! traversing one that already ran, delegating to one that cannot continue, and reading the
//! return value of one that has not returned.
//!
//! Called from:
//! - `crate::codegen_support::runtime::generators::emit_generator_runtime()`.
//!
//! Key details:
//! - Every `__rt_gen_fail_*` helper raises and never returns. The `__rt_gen_require_*` guards
//!   take the generator in the first argument register and preserve it when they return.

use super::coro::GEN_LAST_VALUE_OFFSET;
use crate::codegen_support::runtime::arrays::gc_candidates::{load, op};
use crate::codegen_support::runtime::fibers::{FIBER_STATE_OFFSET, FIBER_STATE_RUNNING};
use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

/// Failure label, class-id symbol, message symbol and message length.
const FAILURES: [(&str, &str, &str, usize); 6] = [
    ("__rt_gen_fail_running", "_spl_error_class_id", "_generator_msg_running", 42),
    ("__rt_gen_fail_rewind", "_spl_exception_class_id", "_generator_msg_rewind", 46),
    ("__rt_gen_fail_closed", "_spl_exception_class_id", "_generator_msg_closed", 43),
    ("__rt_gen_fail_delegate_aborted", "_spl_error_class_id", "_generator_msg_delegate_aborted", 90),
    ("__rt_gen_fail_delegate_running", "_spl_error_class_id", "_generator_msg_delegate_running", 58),
    ("__rt_gen_fail_no_return", "_spl_exception_class_id", "_generator_msg_no_return", 59),
];

/// Emits the failure helpers and the running-state guards on both ABIs.
pub(crate) fn emit_generator_errors(e: &mut Emitter) {
    for (label, class, message, length) in FAILURES {
        e.blank();
        e.label_global(label);
        load(e, abi::int_arg_reg_name(e.target, 0), abi::int_arg_reg_name(e.target, 0), class);
        abi::emit_symbol_address(e, abi::int_arg_reg_name(e.target, 1), message);
        op(e, &format!("mov x2, #{length}"), &format!("mov edx, {length}"), "pass the exact static PHP diagnostic length");
        abi::emit_jump(e, "__rt_throw_new_error");
    }
    require_idle(e);
    require_value(e);
}

/// Emits `__rt_gen_require_idle`: resuming a generator that is currently running raises.
fn require_idle(e: &mut Emitter) {
    e.blank();
    e.label_global("__rt_gen_require_idle");
    running_check(e, "__rt_gen_require_idle_ok");
    abi::emit_jump(e, "__rt_gen_fail_running");
    e.label("__rt_gen_require_idle_ok");
    abi::emit_return(e);
}

/// Emits `__rt_gen_require_value`: reading a running generator is only possible once it has
/// yielded, because PHP would otherwise have to resume it to answer.
fn require_value(e: &mut Emitter) {
    e.blank();
    e.label_global("__rt_gen_require_value");
    running_check(e, "__rt_gen_require_value_ok");
    op(e, &format!("ldr x9, [x0, #{GEN_LAST_VALUE_OFFSET}]"), &format!("cmp QWORD PTR [rdi + {GEN_LAST_VALUE_OFFSET}], 0"), "has the generator yielded a value yet?");
    op(e, "cbnz x9, __rt_gen_require_value_ok", "jne __rt_gen_require_value_ok", "the last yielded value stays readable while running");
    abi::emit_jump(e, "__rt_gen_fail_running");
    e.label("__rt_gen_require_value_ok");
    abi::emit_return(e);
}

/// Branches to `ok` unless the generator in the first argument register is running.
fn running_check(e: &mut Emitter, ok: &str) {
    if e.target.arch == Arch::AArch64 {
        op(e, &format!("ldr x9, [x0, #{FIBER_STATE_OFFSET}]"), "", "x9 = generator coroutine state");
    }
    op(e, &format!("cmp x9, #{FIBER_STATE_RUNNING}"), &format!("cmp QWORD PTR [rdi + {FIBER_STATE_OFFSET}], {FIBER_STATE_RUNNING}"), "is this generator currently running?");
    op(e, &format!("b.ne {ok}"), &format!("jne {ok}"), "idle generators may be driven");
}
