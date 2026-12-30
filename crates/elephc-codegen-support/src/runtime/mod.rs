//! Purpose:
//! Defines the runtime module boundary and re-exports the runtime emission entry points.
//! This is the narrow public surface used by codegen to attach helper assembly and data sections.
//!
//! Called from:
//! - `crate::driver_support::generate_runtime()` while building the cached runtime object.
//! - `crate::codegen::finalize_user_asm()` when appending user-specific runtime data.
//!
//! Key details:
//! - Keep this surface small: runtime codegen imports these re-exports instead of reaching into leaf emitters directly.

pub mod arrays;
pub use arrays::emit_native_frame_owners;
/// Mode bits of `__rt_array_udiff_uintersect`, combined by the comparator set lowerings.
pub use arrays::{
    SET_INTERSECT, SET_KEYS_BY_CALLBACK, SET_KEYS_IDENTICAL, SET_VALUES_AS_STRINGS,
    SET_VALUES_IGNORED,
};
pub mod buffers;
pub mod callables;
pub use callables::{
    invoker_exit_arg_regs, INVOKER_EXIT_ESCAPE, INVOKER_EXIT_MAX_OWNERS, INVOKER_EXIT_NORMAL,
};
/// PHP loose-equality (`==`) walkers for boxed Mixed values, arrays, and objects.
pub mod compare;
/// `ext/curl` easy-handle runtime helpers (`__rt_curl_*`) over the `elephc_curl` bridge.
pub mod curl;
pub mod data;
pub mod diagnostics;
pub mod filter_regex;
pub mod error_handlers;
pub mod handler_state;
pub mod warning_dispatch;
pub use warning_dispatch::{replace_reporting_mask, COMPILE_WARNING_FLAG, REPORTING_TEXT_INVALIDATED};
pub mod emitters;
#[cfg(test)]
pub mod eval_tostring_tests;
pub mod bcmath;
pub mod eval_bridge;
pub mod eval_scope;
pub mod exceptions;
pub use exceptions::deep_cleanup::Scope as CleanupScope;
pub mod fibers;
/// Runtime helpers for generator state management (yield, resume, stack frames).
pub mod generators;
pub mod io;
/// The shared PHP `float`→`int` conversion (`__rt_php_float_to_int`).
pub mod numeric;
pub mod objects;
/// PDO Tier-D callback adapters (`__rt_pdo_*`) re-entering compiled-PHP callables.
pub mod pdo;
pub mod pointers;
/// The two-architecture macro assembler the ported ext/standard helpers are written on.
pub mod portable;
pub mod resource_ids;
pub mod resource_inventory;
pub use io::{VARIADIC_BOXED, VARIADIC_NAMED_ONLY, VARIADIC_SENSITIVE};
pub use resource_inventory::DEFAULT_CONTEXT_PAYLOAD;
pub mod property_ref_cells;
pub use strings::PROCESS_RESOURCE_KIND;
pub mod reference_cells;
/// PHP's `round($num, $precision, $mode)` runtime implementation (`__rt_round_mode`).
pub mod round_mode;
/// Standard PHP library constants, functions, and classes.
pub mod spl;
/// The whole-runtime System V call-alignment audit (x86_64). Test-only: it walks the
/// emitted runtime and fails when a `call` would hand its callee a misaligned stack.
pub mod sysv_call_alignment;
pub mod strings;
pub use strings::concat_scratch::scratch_capacity as concat_scratch_capacity;
/// The separator `http_build_query()` uses when the call passes none.
pub use strings::HTTP_QUERY_DEFAULT_SEPARATOR;
/// Status words `__rt_unpack` reports to the `unpack()` lowering.
pub use strings::{UNPACK_BAD_FORMAT, UNPACK_BAD_OFFSET, UNPACK_OK};
pub use strings::MB_STRIPOS_BAD_OFFSET;
pub mod system;
/// The data word `getopt()` leaves its `$rest_index` in.
pub use system::GETOPT_REST_INDEX;
pub use system::{ini_parse_env, PARSE_INI_CORE, PARSE_INI_FILE};
pub use system::{
    FLAG_BOX, FLAG_RETURN, HIGHLIGHT, HIGHLIGHT_RELEASE_FN, HIGHLIGHT_SCAN_FN, KIND_FILE, KIND_SHOW,
    KIND_SOURCE, KIND_STRIP,
};
#[cfg(test)]
pub mod hosted_fatals;
/// zval pack/unpack bridge helpers (elephc values ↔ PHP zval structs).
pub mod zval;

pub use data::emit_runtime_data_fixed;

/// Returns the `(C entry point, runtime slot)` pairs the `elephc_curl` bridge is reached
/// through, so the publisher in `crate::curl` and the `__rt_curl_*`
/// helpers that read the slots stay derived from one table.
pub fn curl_abi_slots() -> &'static [(&'static str, &'static str)] {
    curl::slots::CURL_ABI_SLOTS
}
/// PHP's process exit status for an uncaught exception, shared with the codegen guards in
/// `codegen::lower_inst::exceptions` that report their own synthesized errors without ever
/// reaching `__rt_report_uncaught_exception`.
pub use exceptions::UNCAUGHT_EXIT_STATUS;
pub use exceptions::emit_creation_line_load;
/// Invokes unary cleanup while accumulating destructor exceptions in the caller's frame slot.
pub use exceptions::emit_guarded_cleanup_call;
/// The PHP object-handle pool: binding a handle at allocation and reading one back.
/// Every object-allocation site in codegen calls `emit_acquire_object_handle`.
pub use objects::{
    emit_acquire_object_handle, object_handle_free_slots, object_handle_index_slots,
};
/// The PHP RESOURCE-id registry — a numbering space entirely separate from the
/// object handles above. `RESOURCE_ID_TABLE_SLOTS` sizes its two side tables in
/// the fixed data section.
pub use resource_ids::RESOURCE_ID_TABLE_SLOTS;
/// The strict-types flag of `__rt_assert`'s description kind, which the `assert()` lowering sets.
pub use system::DESCRIPTION_STRICT as ASSERT_DESCRIPTION_STRICT;
pub use system::{BINDING_CURRENT as ASSERT_BINDING_CURRENT, BINDING_STARTUP as ASSERT_BINDING_STARTUP};
pub use data::{
    OB_CLOSURE_INVOKE_NAME, OB_DEFAULT_HANDLER_NAME, OB_NTC_CREATE_FAIL,
    OB_WARN_BAD_CALLBACK_GENERIC, OB_WARN_BAD_CALLBACK_PREFIX, OB_WARN_BAD_CALLBACK_SUFFIX,
};
/// Emit fixed runtime data section (symbols, constants, type metadata).
pub use data::emit_runtime_data_user;
pub use data::{is_user_filter_contract_method, is_user_wrapper_contract_method};
/// Emit user-program-specific runtime data section.
pub use emitters::emit_runtime;
/// The PHP 8.5 NAN-to-bool coercion probe, reached from `src/codegen/lower_inst` float
/// truthiness lowering as well as from the boxed-Mixed runtime helpers.
pub use arrays::{
    emit_nan_bool_coercion_probe, emit_nan_string_coercion_probe, nan_bool_coercion_warning_enabled,
};
/// The `__rt_hash_map` callback result-kind selector, chosen by the `array_map()` lowering.
pub use arrays::HashMapResultKind;
/// Retire allocator payload-base metadata before bulk web arena reclamation.
pub use arrays::heap_live_bases::emit_reset as emit_heap_live_bases_reset;
/// The call-stack overflow guard's shared symbol name. Codegen's prologue check and the
/// runtime emitter must name the same `.comm` word or the guard silently never fires.
pub use system::STACK_LIMIT_SYMBOL;
/// The tick list's head, tail and counter words, which the `--web` exit landing forgets.
pub use system::TICK_WORDS;
pub use system::{
    MODE_PROF as TIME_LIMIT_MODE_PROF,
    MODE_VIRTUAL as TIME_LIMIT_MODE_VIRTUAL, TIME_LIMIT_WORDS,
};
/// PHP's startup `LC_CTYPE` (`__rt_startup_locale`), selected once by each process entry.
pub use system::emit_startup_locale_call;
/// What `__rt_escapeshellarg` / `__rt_escapeshellcmd` report, and the cached
/// `sysconf(_SC_ARG_MAX)` their `ValueError` messages quote.
pub use strings::{EscapeStatus, CMD_MAX_LEN_SYMBOL};
/// Emit full runtime helpers (orchestrates all runtime sections).
pub use fibers::{
    FIBER_CALLABLE_OFFSET, FIBER_PENDING_THROW_OFFSET, FIBER_STACK_BASE_OFFSET,
    FIBER_STACK_SIZE_OFFSET, FIBER_START_ARGS_MAX, FIBER_START_ARGS_OFFSET,
    FIBER_START_ARG_COUNT_OFFSET, FIBER_STATE_NOT_STARTED, FIBER_STATE_RUNNING,
    FIBER_STATE_SUSPENDED, FIBER_STATE_TERMINATED, FIBER_TRANSFER_VALUE_OFFSET,
    FIBER_USER_ARG_MAX_OFFSET,
};

pub use exceptions::guards as exception_guards;
