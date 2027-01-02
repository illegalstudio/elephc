//! Purpose:
//! Defines the runtime module boundary and re-exports the runtime emission entry points.
//! This is the narrow public surface used by codegen to attach helper assembly and data sections.
//!
//! Called from:
//! - `crate::codegen_support::driver_support::generate_runtime()` while building the cached runtime object.
//! - `crate::codegen::finalize_user_asm()` when appending user-specific runtime data.
//!
//! Key details:
//! - Keep this surface small: runtime codegen imports these re-exports instead of reaching into leaf emitters directly.

mod arrays;
pub(crate) use arrays::emit_native_frame_owners;
/// Mode bits of `__rt_array_udiff_uintersect`, combined by the comparator set lowerings.
pub(crate) use arrays::{
    SET_INTERSECT, SET_KEYS_BY_CALLBACK, SET_KEYS_IDENTICAL, SET_VALUES_AS_STRINGS,
    SET_VALUES_IGNORED,
};
mod buffers;
mod callables;
pub(crate) use callables::{
    invoker_exit_arg_regs, INVOKER_EXIT_ESCAPE, INVOKER_EXIT_MAX_OWNERS, INVOKER_EXIT_NORMAL,
};
/// PHP loose-equality (`==`) walkers for boxed Mixed values, arrays, and objects.
mod compare;
/// `ext/curl` easy-handle runtime helpers (`__rt_curl_*`) over the `elephc_curl` bridge.
mod curl;
pub(crate) mod data;
mod diagnostics;
mod filter_regex;
mod error_handlers;
mod handler_state;
mod warning_dispatch;
pub(crate) use warning_dispatch::{replace_reporting_mask, COMPILE_WARNING_FLAG, REPORTING_TEXT_INVALIDATED};
mod emitters;
#[cfg(test)]
mod eval_tostring_tests;
mod bcmath;
mod eval_bridge;
mod eval_scope;
mod exceptions;
pub(crate) use exceptions::deep_cleanup::Scope as CleanupScope;
mod fibers;
/// Runtime helpers for generator state management (yield, resume, stack frames).
pub(crate) mod generators;
mod io;
/// The shared PHP `float`→`int` conversion (`__rt_php_float_to_int`).
mod numeric;
mod objects;
/// PDO Tier-D callback adapters (`__rt_pdo_*`) re-entering compiled-PHP callables.
mod pdo;
mod pointers;
/// The two-architecture macro assembler the ported ext/standard helpers are written on.
mod portable;
mod resource_ids;
mod resource_inventory;
pub(crate) use io::{VARIADIC_BOXED, VARIADIC_NAMED_ONLY, VARIADIC_SENSITIVE};
pub(crate) use resource_inventory::DEFAULT_CONTEXT_PAYLOAD;
pub(crate) mod property_ref_cells;
pub(crate) use strings::PROCESS_RESOURCE_KIND;
pub(crate) mod reference_cells;
/// PHP's `round($num, $precision, $mode)` runtime implementation (`__rt_round_mode`).
mod round_mode;
/// Standard PHP library constants, functions, and classes.
pub(crate) mod spl;
/// The whole-runtime System V call-alignment audit (x86_64). Test-only: it walks the
/// emitted runtime and fails when a `call` would hand its callee a misaligned stack.
#[cfg(test)]
mod sysv_call_alignment;
mod strings;
pub(crate) use strings::concat_scratch::scratch_capacity as concat_scratch_capacity;
/// The separator `http_build_query()` uses when the call passes none.
pub(crate) use strings::HTTP_QUERY_DEFAULT_SEPARATOR;
/// Status words `__rt_unpack` reports to the `unpack()` lowering.
pub(crate) use strings::{UNPACK_BAD_FORMAT, UNPACK_BAD_OFFSET, UNPACK_OK};
pub(crate) use strings::MB_STRIPOS_BAD_OFFSET;
mod system;
/// The data word `getopt()` leaves its `$rest_index` in.
pub(crate) use system::{
    getopt_settle_input_regs, GETOPT_DEFERRED_THROW, GETOPT_LONG_OPTIONS, GETOPT_REST_INDEX,
};
/// The modes and result words of the command runner.
pub(crate) use system::exec;
/// The layouts and statuses `mail()`'s helpers share with its lowering.
pub(crate) use system::mail;
/// The live `syslog.filter` word `ini_set()` moves.
pub(crate) use system::{emit_syslog_filter_reset, SYSLOG_FILTER};
/// The selectors `__rt_script_identity` takes for `getmyuid()`, `getmygid()`, `getmyinode()`
/// and `getlastmod()`.
pub(crate) use system::{SCRIPT_GID, SCRIPT_INODE, SCRIPT_MTIME, SCRIPT_UID};
/// The statuses of `__rt_time_sleep_until` the lowering turns into diagnostics, and php-src's
/// ceiling for its target.
pub(crate) use system::{SLEEP_UNTIL_CEILING, SLEEP_UNTIL_PAST, SLEEP_UNTIL_RANGE};
pub(crate) use system::{ini_parse_env, PARSE_INI_CORE, PARSE_INI_FILE};
pub(crate) use system::{
    BROWSCAP_DISPLAY_LOG, BROWSCAP_DISPLAY_STDERR, BROWSCAP_DISPLAY_STDOUT, BROWSCAP_HEADERS,
    BROWSCAP_STARTUP, BROWSCAP_STARTUP_CAPTURE, BROWSCAP_STARTUP_STATUS, GET_BROWSER,
};
pub(crate) use system::{
    FLAG_BOX, FLAG_RETURN, HIGHLIGHT, HIGHLIGHT_RELEASE_FN, HIGHLIGHT_SCAN_FN, KIND_FILE, KIND_SHOW,
    KIND_SOURCE, KIND_STRIP,
};
#[cfg(test)]
mod hosted_fatals;
/// zval pack/unpack bridge helpers (elephc values ↔ PHP zval structs).
mod zval;

pub(crate) use data::emit_runtime_data_fixed;

/// Returns the `(C entry point, runtime slot)` pairs the `elephc_curl` bridge is reached
/// through, so the publisher in `crate::codegen_support::curl` and the `__rt_curl_*`
/// helpers that read the slots stay derived from one table.
pub(crate) fn curl_abi_slots() -> &'static [(&'static str, &'static str)] {
    curl::slots::CURL_ABI_SLOTS
}
/// PHP's process exit status for an uncaught exception, shared with the codegen guards in
/// `codegen::lower_inst::exceptions` that report their own synthesized errors without ever
/// reaching `__rt_report_uncaught_exception`.
pub(crate) use exceptions::UNCAUGHT_EXIT_STATUS;
pub(crate) use exceptions::emit_creation_line_load;
/// Invokes unary cleanup while accumulating destructor exceptions in the caller's frame slot.
pub(crate) use exceptions::emit_guarded_cleanup_call;
/// The PHP object-handle pool: binding a handle at allocation and reading one back.
/// Every object-allocation site in codegen calls `emit_acquire_object_handle`.
pub(crate) use objects::{
    emit_acquire_object_handle, object_handle_free_slots, object_handle_index_slots,
};
/// The PHP RESOURCE-id registry — a numbering space entirely separate from the
/// object handles above. `RESOURCE_ID_TABLE_SLOTS` sizes its two side tables in
/// the fixed data section.
pub(crate) use resource_ids::RESOURCE_ID_TABLE_SLOTS;
/// The strict-types flag of `__rt_assert`'s description kind, which the `assert()` lowering sets.
pub(crate) use system::DESCRIPTION_STRICT as ASSERT_DESCRIPTION_STRICT;
pub(crate) use system::{
    BINDING_CURRENT as ASSERT_BINDING_CURRENT, BINDING_FAILURE as ASSERT_BINDING_FAILURE,
    BINDING_STARTUP as ASSERT_BINDING_STARTUP, RESOLVE_UNBOUND_ONLY as ASSERT_RESOLVE_UNBOUND_ONLY,
};
pub(crate) use data::{
    OB_CLOSURE_INVOKE_NAME, OB_DEFAULT_HANDLER_NAME, OB_NTC_CREATE_FAIL,
    OB_WARN_BAD_CALLBACK_GENERIC, OB_WARN_BAD_CALLBACK_PREFIX, OB_WARN_BAD_CALLBACK_SUFFIX,
};
/// Emit fixed runtime data section (symbols, constants, type metadata).
pub(crate) use data::emit_runtime_data_user;
pub(crate) use data::{is_user_filter_contract_method, is_user_wrapper_contract_method};
/// Emit user-program-specific runtime data section.
pub(crate) use emitters::emit_runtime;
/// The PHP 8.5 NAN-to-bool coercion probe, reached from `src/codegen/lower_inst` float
/// truthiness lowering as well as from the boxed-Mixed runtime helpers.
pub(crate) use arrays::{
    emit_nan_bool_coercion_probe, emit_nan_string_coercion_probe, nan_bool_coercion_warning_enabled,
};
/// The `__rt_hash_map` callback result-kind selector, chosen by the `array_map()` lowering.
pub(crate) use arrays::HashMapResultKind;
/// Retire allocator payload-base metadata before bulk web arena reclamation.
pub(crate) use arrays::heap_live_bases::emit_reset as emit_heap_live_bases_reset;
/// The call-stack overflow guard's shared symbol name. Codegen's prologue check and the
/// runtime emitter must name the same `.comm` word or the guard silently never fires.
pub(crate) use system::STACK_LIMIT_SYMBOL;
/// The tick list's head, tail and counter words, which the `--web` exit landing forgets.
pub(crate) use system::TICK_WORDS;
pub(crate) use system::{
    MAX_TIMEOUT_SECONDS as TIME_LIMIT_MAX_SECONDS, MODE_PROF as TIME_LIMIT_MODE_PROF,
    MODE_VIRTUAL as TIME_LIMIT_MODE_VIRTUAL, TIME_LIMIT_DEFER_HOOK, TIME_LIMIT_WORDS,
};
/// PHP's startup `LC_CTYPE` (`__rt_startup_locale`), selected once by each process entry.
pub(crate) use system::emit_startup_locale_call;
/// What `__rt_escapeshellarg` / `__rt_escapeshellcmd` report, and the cached
/// `sysconf(_SC_ARG_MAX)` their `ValueError` messages quote.
pub(crate) use strings::{EscapeStatus, CMD_MAX_LEN_SYMBOL};
/// Emit full runtime helpers (orchestrates all runtime sections).
pub(crate) use fibers::{
    FIBER_CALLABLE_OFFSET, FIBER_PENDING_THROW_OFFSET, FIBER_STACK_BASE_OFFSET,
    FIBER_STACK_SIZE_OFFSET, FIBER_START_ARGS_MAX, FIBER_START_ARGS_OFFSET,
    FIBER_START_ARG_COUNT_OFFSET, FIBER_STATE_NOT_STARTED, FIBER_STATE_RUNNING,
    FIBER_STATE_SUSPENDED, FIBER_STATE_TERMINATED, FIBER_TRANSFER_VALUE_OFFSET,
    FIBER_USER_ARG_MAX_OFFSET,
};

pub(crate) use exceptions::guards as exception_guards;
