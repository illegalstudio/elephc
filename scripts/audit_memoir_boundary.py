#!/usr/bin/env python3
"""Audit Memoir's isolation, migrated owners and optional Magician archive."""
from __future__ import annotations

import argparse
from dataclasses import dataclass
from functools import lru_cache
import json
from pathlib import Path
import re
import subprocess
import sys
import tempfile

MEMOIR = "elephc-memoir"
MAGICIAN = "elephc-magician"
BANNED_TYPES = {"PhpType", "BuiltinId", "RuntimeFnId"}
BANNED_MODULES = {"codegen", "codegen_support", "types", "ir", "ir_lower", "pipeline"}
BANNED_ATTRIBUTES = {"link", "no_mangle", "export_name", "crate_type", "proc_macro"}
LEGACY_CENTRALIZED_MEMORY_SYMBOLS = {
    "_heap_buf", "_heap_off", "_obj_handle_index",
    "_gc_live", "_gc_peak", "_gc_allocs", "_gc_frees", "_heap_max",
    "_heap_debug_enabled", "_web_heap_guard_enabled",
    "_ob_ptrs", "_ob_lens", "_ob_caps", "_ob_handler_stubs", "_ob_handler_envs",
    "_ob_name_ptrs", "_ob_name_lens", "_ob_chunk_sizes", "_ob_flags", "_ob_started",
    "_ob_level", "_ob_in_handler", "_ob_flushing", "_ob_implicit_flush",
    "_stream_context_options", "_stream_context_notification", "_stream_read_filters",
    "_stream_write_filters", "_glob_handles", "_user_filter_instances", "_ser_stream",
    "_eof_flags", "_popen_files", "_dir_handles", "_zstream_handles", "_bzstream_handles",
    "_iconv_handles", "_iconv_write_options", "_tls_sessions", "_stream_chunk_size",
    "_stream_connect_host", "_php_wrapper_fds", "_fd_slot_sink", "_std_streams_marked",
    "_class_name_count", "_class_name_entries", "_class_identity_name_entries",
    "_class_name_missing", "_class_native_xml", "_user_wrapper_vtable_ptrs",
    "_user_wrapper_context_ptrs", "_user_filter_vtable_ptrs",
    "_user_wrappers", "_runtime_wrapper_class_buf", "_stream_opened", "_zip_stream_kind",
    "_zip_stream_uri_len", "_zip_stream_uri", "_zip_stream_mode_len", "_zip_stream_mode",
}
DIRECT_MEMORY_PRIMITIVES = (
    "emit_symbol_address(", "emit_load_symbol_to_reg(", "emit_store_reg_to_symbol(",
    "emit_store_zero_to_symbol(", ".instruction(",
)
STATIC_STORAGE_SYMBOL_PATTERNS = (
    re.compile(r'\bsymbol\s*:\s*"(?P<symbol>_[A-Za-z0-9_]+)"'),
    re.compile(r'\b(?:aligned_)?common\s*\(\s*"(?P<symbol>_[A-Za-z0-9_]+)"'),
    re.compile(r'\btable\s*\(\s*"(?P<symbol>_[A-Za-z0-9_]+)"'),
    re.compile(r'\bStaticOwnerSlot::new\s*\(\s*"(?P<symbol>_[A-Za-z0-9_]+)"'),
    re.compile(r'\bStaticRecordHead::new\s*\(\s*"(?P<symbol>_[A-Za-z0-9_]+)"'),
    re.compile(r'"(?P<symbol>_uncaught_internal_frame_[A-Za-z0-9_]+)"'),
)
STATIC_STORAGE_LOOP_PATTERN = re.compile(
    r"\bfor\s+(?P<variable>[a-z_][A-Za-z0-9_]*)\s+in\s*\["
    r"(?P<items>[^\]]*)\]\s*\{(?P<body>[^{}]*?)"
    r"\.(?:aligned_)?common\s*\(\s*(?P=variable)\s*,",
    re.DOTALL,
)
EXCEPTION_ABI_SYMBOLS = {"_exc_value", "_exc_handler_top", "_exc_call_frame_top"}
PROTECTED_CALLBACK_CONSUMERS = {
    "src/codegen_support/runtime/exceptions/protected.rs",
    "src/codegen_support/runtime/exceptions/deep_cleanup.rs",
    "src/codegen_support/runtime/eval_bridge/lifecycle.rs",
    "src/codegen_support/runtime/eval_bridge/output.rs",
    "src/codegen_support/runtime/eval_bridge/callable_adapter.rs",
    "src/codegen_support/runtime/eval_bridge/bit_not.rs",
    "src/codegen_support/runtime/eval_bridge/memory.rs",
    "src/codegen_support/runtime/eval_bridge/spl_storage_write.rs",
    "src/codegen_support/runtime/exceptions/owned_values.rs",
    "src/codegen_support/runtime/objects/native_debug.rs",
    "src/codegen_support/runtime/strings/mbstring/array_value.rs",
    "src/codegen_support/runtime/strings/mbstring/array_value/eval_references.rs",
    "src/codegen_support/runtime/strings/mbstring/callback.rs",
    "src/codegen_support/runtime/strings/mbstring/callbacks.rs",
    "src/codegen_support/runtime/strings/mbstring/callbacks/diagnostic.rs",
}
PROTECTED_CALLBACK_OFFSET = re.compile(
    r"\bTRY_HANDLER_SLOT_SIZE\b"
    r"|\[(?:sp, #|rsp \+ )(?:224|232|240|248|256)\]"
    r"|\b(?:emit_load_temporary_stack_slot|load_arg)\([^;\n]*,\s*(?:224|232|240|248|256)\s*\)"
    r"|\([0-3],\s*(?:224|232|240|248)\)"
)
PROTECTED_CALLBACK_REBASED_OFFSET = re.compile(
    r"\[(?:sp, #|rsp \+ )(?:320|328|336|344)\]"
)
DIRECT_PACKED_PAYLOAD_CONSUMERS = {
    "src/codegen/lower_inst/builtins/pcntl.rs",
    "src/codegen/lower_inst/builtins/pcntl_signals.rs",
    "src/codegen_support/runtime/arrays/array_sum_int.rs",
    "src/codegen_support/runtime/arrays/array_sum_probe_small.rs",
    "src/codegen_support/runtime/arrays/keyed_kernels.rs",
}
PACKED_SLOT_WIDTH_LITERAL = re.compile(
    r'\bmov\s+(?:x1|w1|rsi|esi),\s*#?(?:8|16)\b'
    r'|\bemit_load_int_immediate\([^\n]*(?:"(?:x1|w1|rsi|esi)"|int_arg_reg_name\(1\))'
    r'[^\n]*,\s*(?:8|16)\s*\)'
)
PACKED_SLOT_WIDTH_VARIABLE = re.compile(
    r"\b(?:const|let)\s+\w*(?:element|slot|stride|width)\w*"
    r"(?:\s*:\s*[^=;]+)?\s*=\s*(?:8|16)\b",
    re.IGNORECASE,
)
COROUTINE_GEOMETRY_IDENTIFIER = re.compile(
    r"^(?:"
    r"(?:FIBER|GEN)_[A-Z0-9_]+_OFFSET"
    r"|FIBER_OBJECT_SIZE"
    r"|FIBER_START_ARGS_MAX"
    r"|FIBER_START_ARG_LIMIT"
    r"|FIBER_STATE_(?:NOT_STARTED|RUNNING|SUSPENDED|TERMINATED)"
    r")$"
)
MEMOIR_STORAGE_GEOMETRY_IDENTIFIER = re.compile(
    r"^(?:"
    r"ITER_[A-Z0-9_]+_OFFSET_DELTA"
    r"|CALLABLE_DESC_[A-Z0-9_]+_OFFSET"
    r"|MIXED_(?:VALUE|METHOD|RECEIVER)_[A-Z0-9_]+_OFFSET"
    r"|STRING_(?:METHOD|CLASS)_OFFSET"
    r"|(?:FOREIGN_CONTEXT|CALLBACK)_CAPTURE_OFFSET"
    r"|THROWABLE_(?:CREATION_LINE_OFFSET|SCANNED_LOCATION_FLAG)"
    r"|TRY_HANDLER_(?:DIAG_DEPTH|JMP_BUF)_OFFSET"
    r"|(?:PRINT_)?TRACE_STATE_BYTES"
    r"|TRACE_(?:CURSOR|LIMIT|COUNT|OPTIONS|ARRAY)_OFFSET"
    r"|CALLBACK_(?:LINE|OPTIONS|ARG_COUNT|PRINT_INDEX|PRINT_ARG_COUNT)_OFFSET"
    r"|PCNTL_CPU_(?:CAPACITY|BUFFER_BYTES|COUNT_OFFSET|PID_OFFSET|FRAME_BYTES)"
    r"|PCNTL_WARNING_BUFFER_BYTES"
    r"|SIGNAL_BUFFER_BYTES"
    r"|MASK_(?:MODE|RESULT|SIGNALS|COUNT|NORMALIZED)_OFFSET"
    r"|MASK_FRAME_BYTES"
    r"|SIGINFO_BYTES"
    r"|WAIT_(?:SIGNALS|COUNT|SECONDS|NANOSECONDS|RESULT|NORMALIZED)_OFFSET"
    r"|WAIT_FRAME_BYTES"
    r"|NORMALIZE_(?:SOURCE|DEST|INDEX|COUNT|CURSOR)_OFFSET"
    r"|NORMALIZE_FRAME_BYTES"
    r"|STRING_COERCE_(?:PTR|LEN|INT|FULL)_OFFSET"
    r"|STRING_COERCE_FRAME_BYTES"
    r"|EXEC_(?:MIXED_CELL_OFFSET|FRAME_BYTES)"
    r"|CALL_ARG_STRIDE"
    r"|DESC_(?:PTR|CAP|ZERO|STRIDE|INLINE)"
    r"|MIN_CAPACITY_MASK"
    r"|(?:ARM|X86)_(?:DESC|FD|CAP)_SLOT"
    r")$"
)
RESUMABLE_EXCEPTION_CONSUMERS = {
    "src/codegen_support/runtime/arrays/array_map_boxed.rs",
    "src/codegen_support/runtime/arrays/array_reduce_boxed.rs",
    "src/codegen_support/runtime/arrays/array_predicate_boxed.rs",
    "src/codegen_support/runtime/arrays/array_udiff_uintersect.rs",
    "src/codegen_support/runtime/arrays/array_walk_boxed.rs",
    "src/codegen_support/runtime/arrays/array_numeric_aggregate.rs",
    "src/codegen_support/runtime/callables/invoke_owned_args.rs",
}
MIGRATED_OWNER_FIELDS = {
    "enum_cases": "RuntimeOwnerMap",
    "enum_case_values": "RuntimeOwnerMap",
    "constants": "RuntimeOwnerMap",
    "static_locals": "RuntimeOwnerMap",
    "static_properties": "RuntimeOwnerMap",
    "class_constants": "RuntimeOwnerMap",
    "instance_defaults": "RuntimeOwnerMap",
    "error_handlers": "RuntimeOwnerHistory",
    "exception_handlers": "RuntimeOwnerHistory",
    "pcntl_foreign_callables": "RuntimeOwnerRecordMap",
}
MIGRATED_SOURCE_CONTRACTS = {
    "src/codegen/lower_inst/method_intrinsics.rs": {
        "required": (
            "temporary_owners::emit_retain_consumed_register_argument(",
            "temporary_owners::emit_retain_consumed_stack_argument(",
        ),
        "production_forbidden": ('abi::emit_call_label(ctx.emitter, "__rt_incref")',),
    },
    "src/codegen/lower_inst/receiver_place.rs": {
        "required": (
            "array_ensure_unique::emit_branch_if_unique(",
            "state.emit_branch_if_raw(",
        ),
        "production_forbidden": ("ref_cell_state_offset(", "ldr w10, [{}, #-12]", "DWORD PTR [{} - 12]"),
    },
    "src/codegen_support/runtime/io/read_ahead.rs": {
        "required": (
            "elephc_memoir::buffers::read_ahead",
        ),
        "production_forbidden": (
            "const RA_DATA:",
            "bl_c(\"free\")",
            "bl_c(\"realloc\")",
            "__rt_decref_any",
        ),
    },
    "src/codegen_support/runtime/system/getopt.rs": {
        "required": (
            "elephc_memoir::getopt",
            "guard_long_options(&mut a)",
            "release_table(a)",
            "copy_name(a)",
        ),
        "production_forbidden": (
            "CALL_FRAME_CHAIN",
            "const GUARD_BYTES",
            "fn take_owner(",
            "owned_bytes::emit_allocate(",
        ),
    },
    "src/codegen_support/runtime/system/tick_functions.rs": {
        "required": (
            "elephc_memoir::callback_queue",
            "emit_unregister(emitter)",
            "emit_tick_release(emitter)",
        ),
        "production_forbidden": (
            "const NODE_",
            "owned_bytes::emit_allocate(",
            "fn emit_release_owners(",
            "CallableDescriptorShape::InstanceMethod as",
        ),
    },
    "src/codegen_support/runtime/system/shutdown_functions.rs": {
        "required": (
            "elephc_memoir::callback_queue",
            "emit_shutdown_release(emitter)",
        ),
        "production_forbidden": (
            "const NODE_",
            "owned_bytes::emit_allocate(",
        ),
    },
    "src/codegen_support/runtime/system/assertions.rs": {
        "required": (
            "acquire_callback(a, CALLBACK)",
            "release_description(",
            "take_exception(",
            "elephc_memoir::assertion_owners",
            "replace_text(&mut a",
            "append_storage(out",
            "defer_exception(&mut a",
        ),
        "production_forbidden": (
            "fn release_callback(", "fn release_description(", "fn acquire_callback(", "const A_DESCRIPTOR:",
            "fn emit_reset(",
            "const BINDING_BYTES",
            "comm_directive(\"_assert_",
        ),
    },
    "src/codegen_support/runtime/system/time_limit.rs": {
        "required": (
            "elephc_memoir::persistent_text",
            "replace_time_limit(&mut a)",
            "clear_time_limit(&mut a)",
        ),
        "production_forbidden": (
            "emit_store_reg_to_symbol(a.e, pointer, TIME_LIMIT_WORDS[0]",
            "const TIME_LIMIT_WORDS",
        ),
    },
    "src/codegen_support/runtime/system/last_error.rs": {
        "required": (
            "elephc_memoir::persistent_text",
            "copy_diagnostic(&mut a",
        ),
        "production_forbidden": (
            "emit_allocate_bytes_with_spare(",
            "fn emit_clear(",
        ),
    },
    "crates/elephc-magician/src/interpreter/builtins/registry/callable/forward_static_call.rs": {
        "required": (
            "with_collection_cells(values",
            "consume_eval_truthiness(relation",
        ),
        "production_forbidden": (
            "for operand in operands",
            "values.release(relation)",
            "operands.push(values.",
        ),
    },
    "crates/elephc-memoir/src/eval_context_slot.rs": {
        "required": (
            "const INVENTORY_CONTEXT: StaticStorage",
            "pub fn append_storage(",
            "pub fn emit_store(",
            "pub fn emit_load(",
        ),
    },
    "crates/elephc-memoir/src/runtime_opaque_owner.rs": {
        "required": (
            "pub struct OpaqueOwner<T>(Box<T>)",
            "pub fn allocate<T>(value: T) -> OpaqueOwner<T>",
            "pub fn publish<T>(owner: OpaqueOwner<T>) -> *mut T",
            "pub unsafe fn reclaim<T>(pointer: *mut T) -> Option<OpaqueOwner<T>>",
        ),
    },
    "crates/elephc-memoir/src/runtime_invoker_slots.rs": {
        "required": (
            "pub type PinnedInvokerSlot = Pin<Box<InvokerSlot>>",
            "pub fn pin(words: InvokerSlotWords) -> PinnedInvokerSlot",
            "release(state, slot.as_ref().take())",
            "if let Some(cell) = slot.take()",
            "pub unsafe fn read_word_at(address: usize) -> u64",
            "pub unsafe fn write_word_at(address: usize, word: u64)",
            "pub unsafe fn replace_word_at(address: usize, word: u64) -> u64",
            "pub unsafe fn read_pointer_at<T>(address: usize) -> *mut T",
            "pub unsafe fn replace_pointer_at<T>(address: usize, pointer: *mut T) -> *mut T",
        ),
    },
    "crates/elephc-memoir/src/runtime_foreign_owner.rs": {
        "required": (
            "pub struct ForeignOpaqueOwner<T>",
            "pub fn new(pointer: *mut T, release: unsafe extern \"C\" fn(*mut T))",
            "pub fn into_raw(mut self) -> *mut T",
            "impl<T> Drop for ForeignOpaqueOwner<T>",
        ),
    },
    "crates/elephc-memoir/src/runtime_pointer.rs": {
        "required": (
            "pub struct AtomicBorrowedPointer<T>",
            "pub unsafe fn publish_scoped(&self, pointer: *mut T)",
            "impl<T> Drop for AtomicBorrowedPointerGuard<'_, T>",
            "pub unsafe fn read_integer(",
            "pub unsafe fn write_integer(",
            "pub unsafe fn read_volatile_i64(",
            "pub unsafe fn write_volatile_i64(",
            "pub unsafe fn load_or_initialize_atomic_u64(",
        ),
    },
    "crates/elephc-memoir/src/object_handles.rs": {
        "required": ("pub fn emit_lookup_object_by_handle_and_class(",),
    },
    "crates/elephc-memoir/src/scoped_owners.rs": {
        "required": (
            "struct ScopedOwnerState<'a>",
            "pub enum UnserializeStateField",
            "pub fn emit_load_unserialize_state(",
            "pub fn emit_store_unserialize_state(",
            "pub fn emit_clear_unserialize_state(",
            "pub fn emit_defer_unserialize_data(",
            "pub fn emit_detach_unserialize_data(",
            "pub fn emit_promote_unserialize_data(",
            "pub fn emit_finish_unserialize_data(",
        ),
        "forbidden": ("pub struct ScopedOwnerState", "pub fn emit_drain_detached_data("),
    },
    "crates/elephc-memoir/src/reference_cells/validation_pins.rs": {
        "required": ("pub fn emit_clear_top(",),
    },
    "crates/elephc-memoir/src/values/hash_write_guard.rs": {
        "required": (
            "const TOP: StaticStorage",
            "pub(crate) fn append_storage(",
            "pub fn emit_clear_top(",
        ),
        "forbidden": ("const TOP: &str",),
    },
    "crates/elephc-memoir/src/data.rs": {
        "required": ("hash_write_guard::append_storage(",),
        "forbidden": ('target.common("_hash_write_guard_top"',),
    },
    "crates/elephc-memoir/src/values/reference_registry.rs": {
        "required": (
            "const COUNT: &str",
            "const VALUES: &str",
            "const UNSERIALIZE_CAPACITY: usize",
            "pub const fn snapshot_storage(",
            "pub fn emit_clear_count(",
            "pub fn emit_reserve_slot(",
            "pub fn emit_branch_if_slot_out_of_range(",
            "pub fn emit_clear_slot(",
            "pub fn emit_store_slot(",
            "pub fn emit_load_count(",
            "pub fn emit_load_slot(",
            "pub fn emit_register_unserialize_cell(",
        ),
        "forbidden": (
            "pub const COUNT", "pub const VALUES", "pub const UNSERIALIZE_CAPACITY",
        ),
    },
    "crates/elephc-memoir/src/values/serialize_registry.rs": {
        "required": (
            "const COUNT: &str",
            "const POINTERS: StaticStorage",
            "const INDICES: StaticStorage",
            "pub const fn stack_snapshot(",
            "pub fn emit_reset(",
            "pub fn emit_load_count(",
            "pub fn emit_store_count(",
        ),
        "forbidden": ("pub const COUNT", "pub const POINTERS", "pub const INDICES"),
    },
    "crates/elephc-memoir/src/values/stack_registry_snapshot.rs": {
        "required": (
            "pub(crate) pointers:",
            "pub(crate) indices:",
            "pub(crate) count:",
            "pub(crate) saved:",
            "pub(crate) label_prefix:",
        ),
        "forbidden": (
            "pub pointers:", "pub indices:", "pub count:",
            "pub saved:", "pub label_prefix:",
        ),
    },
    "crates/elephc-memoir/src/values/wire_reference_state.rs": {
        "required": (
            "pub enum WireReferenceStateField",
            "pub fn append_storage(",
            "pub fn emit_load(",
            "pub fn emit_store(",
            "pub fn emit_clear(",
            "pub fn emit_clear_operation_state(",
            "pub fn emit_increment_serialize_counter(",
            "pub fn emit_decrement_serialize_counter(",
        ),
    },
    "crates/elephc-memoir/src/values/reference_snapshot.rs": {
        "required": (
            "pub(crate) capacity: usize",
            "pub fn emit_prepare_prefix(&self, emitter: &mut impl Emitter, done: &str)",
            "wire_reference_state::emit_load(",
        ),
        "forbidden": ("pub capacity:", "legacy_symbol:", '"_unser_legacy_active"'),
    },
    "src/codegen/lower_inst/builtins/io/pgsql_weak.rs": {
        "required": ("object_handles::emit_lookup_object_by_handle_and_class(",),
        "forbidden": ("_heap_buf", "_heap_off", "_obj_handle_index"),
    },
    "src/codegen/lower_inst/builtins/eval/scope_context.rs": {
        "required": (
            "EvalContextSource::Inventory",
            "eval_context_slot::emit_load(",
        ),
        "forbidden": ("EvalContextSource::Symbol", '"_elephc_eval_inventory_context"'),
    },
    "src/codegen/lower_inst/builtins/eval/context_registration.rs": {
        "required": (
            "EvalContextSource::Inventory",
            "eval_context_slot::emit_store(",
        ),
        "forbidden": (
            "EVAL_INVENTORY_CONTEXT_SYMBOL",
            '"_elephc_eval_inventory_context"',
        ),
    },
    "src/codegen/eval_inventory_helper.rs": {
        "forbidden": (
            "EVAL_INVENTORY_CONTEXT_SYMBOL",
            '"_elephc_eval_inventory_context"',
        ),
    },
    "src/codegen_support/emit/row_capture.rs": {
        "required": (
            "elephc_memoir::eval_registration_rows::",
            "words: [DataWord; OPERANDS]",
        ),
        "production_forbidden": (
            '"__rt_eval_register_rows"',
            "words: [DataWord; 5]",
        ),
    },
    "src/codegen_support/runtime/eval_bridge.rs": {
        "required": ("elephc_memoir::eval_registration_rows::emit(emitter)",),
    },
    "crates/elephc-magician/src/context/native_catalog.rs": {
        "required": (
            "elephc_memoir::runtime_shared_storage::",
            "GenerationCache<NativeCatalog, CATALOG_CACHE_LIMIT>",
        ),
        "production_forbidden": ("VecDeque", "Rc::make_mut"),
    },
    "crates/elephc-magician/src/interpreter/dynamic_functions/native_execution.rs": {
        "required": (
            "finish_eval_argument_slots(",
            "release_expr_result(owner.take(), context, values)",
        ),
        "production_forbidden": ("finish_eval_argument_values(result, bound_args.values,",),
    },
    "crates/elephc-magician/src/ffi/native_catalog.rs": {
        "required": ("load_or_initialize_atomic_u64(token, ||", "ForeignOpaqueOwner::new("),
        "forbidden": ("token.cast::<AtomicU64>()",),
    },
    "crates/elephc-memoir/src/interop/raw_pointers.rs": {
        "required": (
            "pub fn emit_integer_load(",
            "pub fn emit_integer_store(",
            "pub fn emit_float_load(",
            "pub fn emit_float_store(",
            "pub fn emit_ptr_check_nonnull(",
            "pub fn emit_ptr_read_string(",
            "pub fn emit_ptr_write_string(",
        ),
    },
    "src/codegen/lower_inst/builtins/pointers.rs": {
        "required": (
            "raw_pointers::emit_integer_load(",
            "raw_pointers::emit_integer_store(",
            "raw_pointers::emit_float_load(",
            "raw_pointers::emit_float_store(",
        ),
        "forbidden": (
            "fn emit_width_load(", "fn emit_width_store(",
            "fn emit_float_width_load(", "fn emit_float_width_store(",
        ),
    },
    "src/codegen_support/runtime/pointers/ptr_check_nonnull.rs": {
        "required": ("pub use elephc_memoir::interop::raw_pointers::emit_ptr_check_nonnull;",),
        "forbidden": ("emitter.instruction(",),
    },
    "src/codegen_support/runtime/pointers/ptr_read_string.rs": {
        "required": ("pub use elephc_memoir::interop::raw_pointers::emit_ptr_read_string;",),
        "forbidden": ("emitter.instruction(",),
    },
    "src/codegen_support/runtime/pointers/ptr_write_string.rs": {
        "required": ("pub use elephc_memoir::interop::raw_pointers::emit_ptr_write_string;",),
        "forbidden": ("emitter.instruction(",),
    },
    "src/codegen/lower_inst/builtins/pcntl.rs": {
        "required": (
            "CpuAffinityFrame::BYTES",
            "CpuAffinityField::Count.offset()",
            "CPU_CAPACITY",
            "WARNING_BUFFER_BYTES",
            "concat_owners::emit_append_static(",
            "concat_owners::emit_prepend_static(",
        ),
        "forbidden": ("const PCNTL_CPU_CAPACITY", "const PCNTL_WARNING_BUFFER_BYTES"),
    },
    "src/codegen/lower_inst/builtins/pcntl_signals.rs": {
        "required": (
            "SignalMaskFrame::BYTES",
            "SignalMaskField::Normalized.offset()",
            "SignalWaitFrame::BYTES",
            "SignalWaitField::Normalized.offset()",
        ),
        "forbidden": ("const SIGNAL_CAPACITY", "const SIGINFO_BYTES"),
    },
    "src/codegen/lower_inst/builtins/pcntl_signal_values.rs": {
        "required": (
            "SignalNormalizationFrame::BYTES",
            "SignalNormalizationField::Destination.offset()",
            "SignalStringCoercionFrame::BYTES",
            "SignalStringCoercionField::FullyNumeric.offset()",
        ),
        "forbidden": ("const NORMALIZE_SOURCE_OFFSET", "const STRING_COERCE_PTR_OFFSET"),
    },
    "src/codegen/lower_inst/builtins/pcntl_exec.rs": {
        "required": ("ExecFrame::BYTES", "ExecField::MixedCell.offset()"),
        "forbidden": (
            "const BUILDER_OFFSET",
            "const CONTAINER_OFFSET",
            "const CURSOR_OFFSET",
            "const INDEX_OFFSET",
            "const KEY_LOW_OFFSET",
            "const KEY_HIGH_OFFSET",
            "const EXEC_MIXED_CELL_OFFSET",
            "const EXEC_FRAME_BYTES",
        ),
    },
    "crates/elephc-magician/src/interpreter/builtins/pcntl/scalars.rs": {
        "required": ("pcntl_storage::CPU_CAPACITY",),
        "forbidden": ("const PCNTL_CPU_CAPACITY",),
    },
    "crates/elephc-magician/src/interpreter/builtins/pcntl/exec.rs": {
        "required": (
            "ForeignOpaqueOwner::new(builder, elephc_pcntl::elephc_pcntl_exec_free)",
            "elephc_pcntl_exec_run(builder.into_raw())",
        ),
        "forbidden": ("struct ExecBuilderGuard", "impl Drop for ExecBuilderGuard"),
    },
    "crates/elephc-magician/src/interpreter/builtins/regex/engine.rs": {
        "required": (
            "handle: ForeignOpaqueOwner<c_void>",
            "ForeignOpaqueOwner::new(handle, provider.free)",
            "runtime_pointer::read_volatile_i64(slot)",
            "runtime_pointer::write_volatile_i64(slot, code)",
            "NativeOffsetPairs::with_search_range(",
            "offset_pairs.ranges().collect()",
        ),
        "forbidden": (
            "handle: *mut c_void", "impl Drop for Regex", ".read_volatile()", ".write_volatile(",
            "offset_pairs[", "chunks_exact(2)",
        ),
    },
    "src/codegen_support/runtime/curl/callbacks.rs": {
        "required": ("argument_storage::emit_load_bridge_argument(emitter)",),
        "forbidden": ("CALL_ARG_STRIDE", "MIXED_CELL_SIZE"),
    },
    "crates/elephc-memoir/src/pcntl_storage.rs": {
        "required": (
            "pub const CPU_CAPACITY",
            "pub const SIGNAL_CAPACITY",
            "pub struct CpuAffinityFrame",
            "pub enum SignalMaskField",
            "pub enum SignalWaitField",
            "pub enum SignalNormalizationField",
            "pub enum SignalStringCoercionField",
            "pub enum ExecField",
        ),
    },
    "crates/elephc-memoir/src/backtrace_storage.rs": {
        "required": (
            "pub struct TraceWalkStorage",
            "pub enum TraceWalkField",
            "pub struct FrameReaderStorage",
            "pub enum FrameReaderField",
        ),
    },
    "src/codegen_support/runtime/arrays/assoc_diff_intersect.rs": {
        "required": (
            "HashComparisonOwners::new(",
            "OWNERS.emit_acquire_input(",
            "OWNERS.emit_cast_operand(",
            "OWNERS.emit_compare(",
            "OWNERS.emit_insert_selected(",
            "OWNERS.emit_finish(",
        ),
        "forbidden": (
            '"__rt_decref_mixed"', '"__rt_mixed_cast_string"', '"__rt_incref"', '"__rt_str_persist"',
        ),
    },
    "src/codegen_support/runtime/arrays/array_flip_boxed.rs": {
        "required": (
            "incref::emit_stage_retained_frame_pointer(",
            "frame_owners::emit_guarded_retire_spill(",
            "str_persist::emit_store_persisted_result(",
        ),
        "production_forbidden": ('"__rt_incref"', '"__rt_str_persist"', '"__rt_decref_any"'),
    },
    "src/codegen_support/runtime/arrays/array_map.rs": {
        "required": ("frame_owners::emit_guarded_retire_spill(",),
        "production_forbidden": ('"__rt_decref_any"',),
    },
    "src/codegen_support/runtime/arrays/hash_append.rs": {
        "required": ("hash_payload::emit_retire_refused_append(",),
        "production_forbidden": ('"__rt_decref_any"', '"__rt_callable_descriptor_release"'),
    },
    "src/codegen/lower_inst/builtins/io/stream_file_ops.rs": {
        "required": (
            "wrapper_handle_owners::emit_branch_if_manual_close_blocked(",
            "fd_tables::emit_retire_fd_metadata(",
            "fd_tables::emit_clear_closed_fd_state(",
        ),
        "forbidden": ('"_user_wrapper_close_depths"', "fn retire_fd_metadata(", "FdTable::ConnectHost"),
    },
    "src/codegen/lower_inst/builtins/io/host_directory_process.rs": {
        "required": ("directory_owner::DEFAULT.symbol", "directory_owner::PUBLISH", "directory_owner::FORGET_CLOSED"),
        "forbidden": ('"_default_directory_owner"',),
    },
    "src/codegen_support/runtime/emitters/platform.rs": {
        "required": ("directory_owner::emit_runtime(", "eval_resource_retirement::emit_runtime("),
        "forbidden": ('"_elephc_eval_resource_retire_fn"',),
    },
    "src/codegen_support/runtime/resource_inventory.rs": {
        "required": (
            "resource_payload::EVAL_DEFAULT_CONTEXT_PAYLOAD",
            "ResourceNodeField",
            "ResourceNodeState",
            "resource_weak::emit_load_inventory_head(",
            "resource_ids::emit_inventory_hash_capacity(",
            "emit_load_node_field(",
            "emit_compare_node_state(",
        ),
        "forbidden": (
            "const DEFAULT_CONTEXT_PAYLOAD",
            "ID_OFFSET",
            "PAYLOAD_OFFSET",
            "SUBTYPE_OFFSET",
            "STATE_OFFSET",
            "CELL_OFFSET",
            "emit_id_cursor_address(",
        ),
        "production_forbidden": ("_resource_inventory_head",),
    },
    "crates/elephc-magician/src/stream_resources.rs": {
        "required": (
            "active_wrapper_operations: RuntimeAddressLeaseRegistry",
            "default_directory: RuntimeOwnerSlot",
            "resource_payload::reserve_eval_resource_payload",
        ),
        "forbidden": ("active_wrapper_operations: HashMap", "const EVAL_RESOURCE_PAYLOAD_BASE", "next_id: i64"),
    },
    "crates/elephc-magician/src/ffi/resource_retirement.rs": {
        "required": (
            "resource_cells::WeakResourceCells", "RuntimeOwnerOut::prepare(",
            "release_native_owner_batch(", ".owner(cell)?", ".take(cell as u64)",
            ".live_payloads(context as usize)", ".has_context(context as usize)",
        ),
        "forbidden": ("HashMap<", ".owner(cell as u64)"),
    },
    "src/codegen_support/runtime/io/user_wrapper_unbox.rs": {
        "required": (
            "mixed_transfer::emit_convert_owned_box(",
            "abi::emit_own_borrowed_string_return(",
            "mixed_transfer::emit_move_string_owner_to_result(",
        ),
        "forbidden": (
            'emit_call_label(emitter, "__rt_decref_mixed")',
            'emit_call_label(emitter, "__rt_decref_any")',
        ),
    },
    "crates/elephc-magician/src/context/core.rs": {
        "required": (
            "pending_throw: RuntimeOwnerSlot",
            "abi_owners: RuntimeLeaseCounter",
            "RuntimeLeaseCounter::new(1)",
        ),
        "forbidden": ("abi_owner_count",),
    },
    "crates/elephc-magician/src/context/pcntl_runtime.rs": {
        "required": (
            "callback: Option<RuntimeAddressOwner>",
            "context_leases: RuntimeAddressLeaseRegistry",
            "RuntimeAddressLease<ElephcEvalContext>",
            "context_leases.release_and_take_if_unreferenced(",
            "contexts.try_acquire_unique(",
        ),
        "forbidden": ("active_contexts", "detached_contexts", "contexts.insert_unique("),
    },
    "crates/elephc-magician/src/context/runtime_state.rs": {
        "required": ("with_runtime_owners(&records", "records.retire("),
        "production_forbidden": ("in self.pcntl_foreign_callables.take_all()",),
    },
    "crates/elephc-magician/src/interpreter/builtins/registry/callable/native_descriptor.rs": {
        "required": (
            "with_mutable_runtime_owners(&mut inventory, |(staged, pending)|",
            "with_runtime_owners(&original",
        ),
    },
    "crates/elephc-magician/src/scope.rs": {
        "required": (
            "cell: RuntimeOwnerSlot",
            "RuntimeOwnerSlot::for_ownership(",
            "cell.for_ownership(ScopeCellOwnership::Owned)",
            ") -> RuntimeOwnerBatch",
            "let mut replaced = RuntimeOwnerBatch::empty()",
            "let mut cells = RuntimeOwnerBatch::empty()",
            "fn take_reloaded_native_snapshots(&mut self) -> RuntimeOwnerBatch",
        ),
        "forbidden": (
            "RuntimeCellHandle::from_raw(cell.as_ptr())",
            "let mut replaced = Vec::new()",
            "let mut cells = Vec::new()",
        ),
        "required_regex": (
            r"pub fn set_respecting_references\([^{}]*?\)\s*-> RuntimeOwnerBatch",
            r"pub\(crate\) fn set_owned_respecting_references\([^{}]*?\)\s*-> RuntimeOwnerBatch",
            r"pub fn set_reference\([^{}]*?\)\s*-> RuntimeOwnerBatch",
            r"fn owned_cells_except\([^{}]*?\)\s*-> RuntimeOwnerBatch",
        ),
        "forbidden_regex": (
            r"fn (?:set_respecting_references|set_owned_respecting_references|set_reference|owned_cells_except)\([^{}]*?\)\s*-> Vec<RuntimeCellHandle>",
        ),
    },
    "crates/elephc-magician/src/stream_resources/types.rs": {
        "required": (
            "handle: ForeignOpaqueOwner<c_void>",
            "ForeignOpaqueOwner::new(handle, elephc_crypto::elephc_crypto_free)",
            "callback_owners: [RuntimeOwnerSlot;",
            "RuntimeOrderedOwnerMap<i64>",
            "ForeignHandleOwner<CurlEasyRelease>",
            "ForeignHandleOwner<CurlMultiRelease>",
            "ForeignHandleOwner<CurlShareRelease>",
        ),
        "forbidden": ("impl Drop for EvalHashContext", "attached: Vec<(i64, RuntimeOwnerSlot)>"),
    },
    "src/codegen/lower_inst/callables/selector_tables.rs": {
        "required": (
            "callables::storage::emit_allocate_descriptor(",
            "callable_layout::runtime_descriptor_bytes(",
        ),
        "forbidden": (
            'instruction("bl __rt_heap_alloc")',
            'instruction("call __rt_heap_alloc")',
            'instruction("bl __rt_object_handle_acquire")',
            'instruction("call __rt_object_handle_acquire")',
        ),
    },
    "src/codegen_support/runtime/callables/closure_copy.rs": {
        "required": (
            "emit_allocate_initialized_descriptor_from_result_size(",
            "emit_copy_runtime_header(",
            "emit_runtime_descriptor_size(",
            "capture_copy::emit_copy_shape(",
            "capture_copy::emit_copy_and_retain(",
        ),
        "forbidden": (
            "CALLABLE_DESC_RUNTIME_CAPTURE_OFFSET",
            "HEAP_CAPTURE_TAGS",
            "BindingField::ByRef",
            "BindingTag::HEAP_OWNING",
            'instruction("bl __rt_heap_alloc")',
            'instruction("call __rt_heap_alloc")',
            'instruction("bl __rt_object_handle_acquire")',
            'instruction("call __rt_object_handle_acquire")',
        ),
    },
    "crates/elephc-memoir/src/callables/layout.rs": {
        "required": (
            "pub struct DescriptorKind(u8)",
            "pub const DESCRIPTOR_KIND_MASK: u64",
            "pub const DESCRIPTOR_ORIGIN_STRING: u64",
            "pub const DESCRIPTOR_ORIGIN_ARRAY: u64",
            "pub struct BindingTag(u64)",
            "pub const HEAP_OWNING: [Self; 6]",
            "pub fn emit_compare_binding_tag(",
            "pub struct DefaultValueKind(u8)",
            "pub const COMPLEX: Self = Self(255)",
        ),
    },
    "crates/elephc-memoir/src/layout.rs": {
        "required": (
            "pub(crate) const MIXED_LOW_OFFSET: usize = 8;",
            "pub fn emit_load_mixed_float_payload(",
            "pub const STRING_KIND: crate::HeapKind",
            "pub const MANAGED_HEAP_KINDS: [crate::HeapKind; 9]",
        ),
    },
    "crates/elephc-memoir/src/heap_kind.rs": {
        "required": (
            "pub fn emit_load_kind(",
            "pub fn emit_compare_kind(",
            "pub fn emit_extract_kind_byte(",
            "pub fn emit_branch_register_outside_heap(",
            "pub fn emit_iterable_value_tag(",
        ),
    },
    "crates/elephc-memoir/src/value_tags.rs": {
        "required": (
            "pub struct ValueTagRange",
            "pub const ARRAY_VALUE_TAGS:",
            "pub const fn abi_i64(self) -> i64",
            "pub const fn abi_u64(self) -> u64",
            "pub fn emit_compare_value_tag_range(",
            "pub fn emit_extract_value_tag_from_metadata(",
            "pub fn emit_select_value_tag(",
        ),
    },
    "crates/elephc-memoir/src/array_value_type.rs": {
        "required": (
            "pub struct ArrayValueType(u8)",
            "pub const TAGGED_SCALAR: Self",
            "pub const POINTER_WORD: Self",
            "pub fn emit_compare_array_value_type(",
            "pub fn emit_load_array_value_type(",
        ),
    },
    "crates/elephc-memoir/src/values/array_header.rs": {
        "required": (
            "value_type: impl Into<ArrayValueType>",
            "emit_value_type_stamp_x86_64(",
        ),
        "forbidden": ("value_type_tag: ValueTag",),
    },
    "crates/elephc-memoir/src/memory.rs": {
        "required": (
            "pub const MIN_HEAP_BYTES: usize",
            "pub const DEFAULT_HEAP_BYTES: usize",
            "pub const MAX_HEAP_BYTES: usize",
            "pub enum HeapMetric",
            "pub enum HeapControlFlag",
            "pub fn emit_load_metric(",
            "pub fn emit_metric_address(",
            "pub fn emit_enable_control(",
        ),
    },
    "crates/elephc-memoir/src/strings/concat_scratch.rs": {
        "required": (
            "crate::memory::MIN_HEAP_BYTES",
            "crate::memory::MAX_HEAP_BYTES",
        ),
        "forbidden": ("heap_size.clamp(65_536, 1 << 30)",),
    },
    "src/cli.rs": {
        "required": (
            "elephc_memoir::memory::DEFAULT_HEAP_BYTES",
            "elephc_memoir::memory::MIN_HEAP_BYTES",
            "elephc_memoir::memory::MAX_HEAP_BYTES",
        ),
        "forbidden": ("const MAX_HEAP_SIZE", "65_536..=MAX_HEAP_SIZE"),
    },
    "src/codegen_support/runtime/spl/offset_convert.rs": {
        "required": (
            "SPL_OFFSET_STATUS_INT: ValueTag = ValueTag::INT",
            "SPL_OFFSET_STATUS_TYPE_ERROR: ValueTag = ValueTag::STRING",
            "SPL_OFFSET_STATUS_NULL: ValueTag = ValueTag::NULL",
            "emit_load_value_tag(emitter, \"x0\", SPL_OFFSET_STATUS_TYPE_ERROR)",
            "concat_scratch::emit_persist_concat_suffix(",
        ),
        "forbidden": (
            "SPL_OFFSET_STATUS_INT: i64 = 0",
            "SPL_OFFSET_STATUS_NULL: i64 = 8",
            'instruction("mov x0, #1")',
            'instruction("mov rax, 1")',
        ),
    },
    "crates/elephc-memoir/src/eval_scope_flags.rs": {
        "required": (
            "pub struct EvalScopeFlags(u32)",
            "pub const PRESENT: Self",
            "pub const OWNED: Self",
            "pub const NATIVE_DETACHED: Self",
            "pub const NATIVE_RETIRED: Self",
        ),
    },
    "crates/elephc-memoir/src/resource_kind.rs": {
        "required": (
            "pub struct ResourceKind(u8)",
            "pub const HASH_CONTEXT: Self",
            "pub const CURL_SHARE: Self",
            "pub const STREAM_CONTEXT: Self",
            "pub const PGSQL_OBJECT_FIRST: Self",
            "pub const PGSQL_OBJECT_LAST: Self",
            "pub fn emit_compare_pgsql_object_range(",
            "pub fn emit_load_resource_kind(",
            "pub fn emit_compare_resource_kind(",
        ),
    },
    "crates/elephc-memoir/src/property_reference_type.rs": {
        "required": (
            "pub struct PropertyReferenceType(u8)",
            "pub const INT: Self",
            "pub const FALSE: Self",
            "pub const ARRAY: Self",
            "pub fn emit_compare_property_reference_type(",
        ),
    },
    "src/types/param_binding.rs": {
        "required": (
            "Option<elephc_memoir::PropertyReferenceType>",
            "PropertyReferenceType::INT",
            "PropertyReferenceType::ARRAY",
        ),
        "forbidden": ("const PROPERTY_REF_TYPE_INT: u8 = 1",),
    },
    "src/codegen_support/runtime/property_ref_cells.rs": {
        "required": (
            "emit_compare_property_reference_type(",
            "PropertyReferenceType::INT",
            "PropertyReferenceType::ARRAY",
            "PropertyCellField",
            "emit_load_metadata(",
        ),
        "forbidden": (
            "PROPERTY_REF_TYPE_INT",
            "PROPERTY_REF_TYPE_ARRAY",
            "SUFFIX_PTR_OFFSET",
            "SUFFIX_LEN_OFFSET",
            "TYPE_CODE_OFFSET",
        ),
    },
    "crates/elephc-memoir/src/buffers/stream_tables.rs": {
        "required": (
            "pub enum UserWrapperMethod",
            "pub struct UserWrapperVtable<T>",
            "pub fn emit_load_user_wrapper_method(",
            "pub fn emit_load_user_wrapper_method_slot(",
            "pub fn emit_load_user_wrapper_boxed_mask(",
            "pub fn emit_load_user_wrapper_cast_result_tag(",
            "pub fn emit_request_state_clear(",
        ),
        "forbidden": (
            "pub const FD_CAPACITY",
            "pub const TLS_SESSION_SLOTS",
            "pub const USER_FILTER_INSTANCES",
            "pub const TLS_SESSIONS",
            "pub const READ_FILTERS",
            "pub const WRITE_FILTERS",
            "pub const EOF_FLAGS",
        ),
    },
    "crates/elephc-memoir/src/buffers/fd_tables.rs": {
        "exact_bodies": (
            ("emit_publish_fd_word", "assert_word_table(table); emit_fd_slot_grow_address(emitter, table, fd, address); "
             "emitter.emit_store_to_address(source, address, 0);"),
        ),
        "required": (
            "pub enum FdTable",
            "pub fn emitted_table_count(",
            "pub fn emit_fd_table_data(",
            "fn emit_fd_slot_address(",
            "fn emit_fd_slot_grow_address(",
            "pub fn emit_load_fd_byte(",
            "pub fn emit_publish_fd_byte(",
            "pub fn emit_publish_fd_byte_immediate(",
            "pub fn emit_clear_fd_byte(",
            "pub fn emit_load_fd_word(",
            "pub fn emit_publish_fd_word(",
            "pub fn emit_reserve_fd_word(",
            "pub fn emit_reserve_fd_byte(",
            "pub fn emit_clear_fd_word(",
            "pub fn emit_take_fd_word(",
            "pub fn emit_replace_fd_word(",
            "pub fn emit_publish_user_filter_instance(",
            "fn emit_user_filter_instance_pair_address(",
            "pub fn emit_load_user_filter_instance(",
            "pub fn emit_load_user_filter_instance_pair_presence(",
            "pub fn emit_detach_user_filter_instances(",
            "pub fn emit_publish_connect_host(",
            "pub fn emit_load_connect_host(",
            "pub fn emit_clear_fd_filter_state(",
            "pub fn emit_clear_closed_fd_state(",
            "pub fn emit_clear_pclosed_fd_state(",
            "pub fn emit_retire_fd_connect_host(",
            "pub fn emit_retire_fd_metadata(",
            "pub fn emit_fd_slot_grow(",
            "pub fn emit_fd_table_clear(",
            "pub fn emit_clear_all_fd_tables(",
        ),
        "forbidden": (
            "pub fn emit_fd_slot_address(",
            "pub fn emit_fd_slot_grow_address(",
            "pub fn emit_user_filter_instance_pair_address(",
        ),
    },
    "src/codegen_support/fd_tables.rs": {
        "required": ("pub(crate) use elephc_memoir::buffers::fd_tables::*;",),
        "forbidden": (
            "pub fn ",
            "pub(crate) fn ",
            "const DESC_",
            "realloc",
            "memset",
        ),
    },
    "src/codegen/lower_inst/builtins/io/stream_filters.rs": {
        "required": ("fd_tables::emit_clear_fd_filter_state(",),
    },
    "src/codegen_support/runtime/io/pclose.rs": {
        "required": ("fd_tables::emit_clear_pclosed_fd_state(",),
        "forbidden": ("FdTable::EofFlags", "FdTable::ChunkSize", "FdTable::PhpWrapperFds"),
    },
    "src/codegen/lower_inst/builtins/io.rs": {
        "required": ("stream_tables::UserWrapperMethod",),
        "forbidden": (
            "const STREAM_METADATA_SLOT",
            "const STREAM_WRAPPER_UNLINK_SLOT",
            "const STREAM_WRAPPER_MKDIR_SLOT",
            "const STREAM_WRAPPER_RMDIR_SLOT",
        ),
    },
    "src/codegen_support/runtime/io/user_wrapper.rs": {
        "required": (
            "UserWrapperMethod::StreamClose",
            "emit_load_user_wrapper_boxed_mask(",
            "emit_load_user_wrapper_method(",
        ),
        "forbidden": ("const VTABLE_SLOT_", "vtable_slot * 8"),
    },
    "src/codegen_support/runtime/io/user_wrapper_path_op.rs": {
        "required_before_each": (
            ("METADATA_OWNER.emit_publish(", "PATH_OWNER.emit_publish("),
            ("PATH_OWNER.emit_publish(", "METADATA_OWNER.emit_retire_boxed("),
        ),
        "required": (
            "emit_load_user_wrapper_method_slot(",
            "UserWrapperMethod::Rename",
            "PATH_OWNER.emit_publish(",
            "PATH_OWNER.emit_retire(",
            "RENAME_OWNER.emit_publish(",
            "RENAME_OWNER.emit_retire(",
        ),
        "forbidden": (
            "const VTABLE_RENAME_SLOT",
            "const VTABLE_RENAME_OFFSET",
            'emitter.instruction("bl __rt_decref_any")',
            'emitter.instruction("call __rt_decref_any")',
        ),
    },
    "src/codegen_support/runtime/strings/unpack.rs": {
        "required": (
            "RESULT_GUARD.emit_publish(",
            "RESULT_GUARD.emit_detach(",
        ),
    },
    "src/codegen_support/runtime/arrays/array_count_values.rs": {
        "required": (
            "TALLY_OWNER.emit_publish(",
            "TALLY_OWNER.emit_detach(",
        ),
    },
    "src/codegen_support/runtime/strings/mbstring.rs": {
        "required": (
            "foreign_release::emit_foreign_record_diagnostic(",
            "foreign_release::emit_foreign_record_cleanup(",
        ),
    },
    "src/codegen_support/runtime/strings/iconv/call.rs": {
        "required": (
            "foreign_release::emit_foreign_record_diagnostic(",
            "foreign_release::emit_foreign_record_cleanup(",
        ),
    },
    "src/codegen_support/runtime/io/user_wrapper_dir.rs": {
        "required": (
            "ARM_OPEN_OWNERS.emit_publish_handle(",
            "X86_OPEN_OWNERS.emit_publish_handle(",
            "stream_tables::emit_take_wrapper_owner(",
            "OWNERS.emit_retire(",
            "user_wrapper::emit_string_slot_call(",
            "user_wrapper::emit_guarded_slot_lookup(",
            "owners.emit_string_handoff(",
            "stream_tables::emit_adapted_user_wrapper_call(",
            "UserWrapperMethod::DirOpendir",
            "UserWrapperMethod::DirReaddir",
            "UserWrapperMethod::DirClosedir",
            "UserWrapperMethod::DirRewinddir",
        ),
        "forbidden": (
            "stream_tables::emit_clear_wrapper_slot(",
            "emitter.instruction(\"bl __rt_mixed_free_deep\")",
            "emitter.instruction(\"call __rt_mixed_free_deep\")",
            "const VTABLE_DIR_",
            "const DIR_READDIR_SLOT",
        ),
    },
    "src/codegen_support/runtime/io/fopen.rs": {
        "required": (
            "WrapperHandleOwners::new(",
            "WRAPPER_OWNERS.emit_load_receiver(",
            "StreamClassTable::WrapperContext.emit_load(",
            "emit_load_native_xml_class_flag(",
            "WRAPPER_OWNERS.emit_opened_path_address(",
            "WRAPPER_OWNERS.emit_publish_handle(",
            "WRAPPER_OWNERS.emit_retire(",
            "UserWrapperMethod::StreamOpen",
            "emit_load_user_wrapper_boxed_mask(",
            "emit_load_user_wrapper_method(",
        ),
        "forbidden": (
            "io_scratch::OPENED_PATH",
            "stream_tables::emit_find_wrapper_slot(",
            "instruction(\"ldr x11, [x10]\")",
        ),
        "production_forbidden": (
            'instruction("ldr x0, [sp, #32]")',
            'instruction("mov rax, QWORD PTR [rsp + 32]")',
        ),
    },
    "src/codegen_support/runtime/io/user_wrapper_cast.rs": {
        "required": (
            "pub use elephc_memoir::buffers::wrapper_results::emit_user_wrapper_stream_cast;",
        ),
        "production_forbidden": ("fn emit_user_wrapper_stream_cast(", "emit_branch_outside_heap("),
    },
    "crates/elephc-memoir/src/buffers/wrapper_results.rs": {
        "required": (
            "UserWrapperMethod::StreamCast", "emit_load_user_wrapper_cast_result_tag(",
            "mixed_transfer::emit_move_string_owner_to_result(",
            "emit_retire_stacked_owned_box_preserving_result(",
        ),
    },
    "src/codegen_support/runtime/io/stream_select.rs": {
        "required": (
            "read_ahead::emit_skip_drained(",
            "stream_tables::emit_branch_if_not_wrapper_fd(",
            "packed_slots::emit_transfer_word_for_compaction(",
            "packed_slots::emit_drop_mixed_word_for_compaction(",
        ),
        "production_forbidden": ("0x40000000", "__rt_decref_mixed", "emit_store_indexed_word(", "FdTable::ReadAhead"),
    },
    "src/codegen_support/runtime/io/user_wrapper_set_option.rs": {
        "required": (
            "stream_tables::emit_adapted_user_wrapper_call(",
            "abi::emit_call_label(emitter, \"__rt_wrapper_owned_bool\")",
            "owners.emit_retain_receiver(",
            "emit_aarch64_method_lookup(emitter, no_method, UserWrapperMethod::StreamSetOption)",
            "emit_x86_method_lookup(emitter, no_method, UserWrapperMethod::StreamSetOption)",
        ),
        "forbidden": ("const VTABLE_SET_OPTION_OFFSET",),
    },
    "src/codegen_support/runtime/io/fileinfo_cast.rs": {
        "required": (
            "emit_load_user_wrapper_cast_result_tag(",
            "emit_borrow_wrapper_owner_from_fd(",
            "layout::emit_load_mixed_tag(",
            "layout::emit_load_mixed_low(",
            "layout::emit_load_mixed_high(",
            "resource_ids::emit_find_payload_by_id(",
        ),
        "forbidden": (
            "USER_WRAPPER_VTABLE_CAST_RESULT_OFFSET",
            '"_resource_id_keys"',
            '"_resource_id_vals"',
            "RESOURCE_ID_TABLE_SLOTS",
        ),
    },
    "src/codegen_support/runtime/io/fileinfo_stat.rs": {
        "required": (
            "resource_ids::emit_find_payload_by_id(",
            "emit_borrow_wrapper_owner_from_fd(",
        ),
        "forbidden": ('"_resource_id_keys"', '"_resource_id_vals"', "RESOURCE_ID_TABLE_SLOTS"),
    },
    "crates/elephc-memoir/src/coroutine_storage.rs": {
        "required": (
            "pub const DEFAULT_FIBER_STACK_BYTES",
            "pub(crate) const AARCH64_SWITCH_SAVE_BYTES",
            "pub(crate) const X86_64_SWITCH_SAVE_BYTES",
            "pub const fn initial_frame_bytes(",
            "pub const fn initial_entry_offset(",
            "pub fn emit_payload_and_stack(emitter: &mut impl Emitter)",
            "pub fn emit_switch_context(",
            "pub enum CoroutineState",
            "pub enum CoroutineField",
            "pub enum GeneratorField",
            "pub fn emit_load_state_value(",
            "pub fn emit_load_start_argument(",
            "pub fn emit_store_start_argument(",
            "pub const CURRENT_FIBER:",
        ),
        "forbidden_regex": (
            r"pub const (?:FIBER|GEN)_[A-Z0-9_]+_OFFSET",
            r"pub const FIBER_OBJECT_SIZE",
        ),
    },
    "src/codegen_support/runtime/fibers/mod.rs": {
        "forbidden": ("const FIBER_DEFAULT_STACK_SIZE", "Object layout ("),
        "forbidden_regex": (
            r"FIBER_[A-Z0-9_]+_OFFSET",
            r"FIBER_STATE_(?:NOT_STARTED|RUNNING|SUSPENDED|TERMINATED)",
        ),
    },
    "src/codegen_support/runtime/fibers/entry.rs": {
        "required": ("TryRecord::Stack(", "CURRENT_FIBER.emit_load("),
        "forbidden": ("TRY_HANDLER_JMP_BUF_OFFSET", "emit_publish_try_handler("),
    },
    "src/codegen_support/runtime/fibers/switch.rs": {
        "required": ("coroutine_storage::emit_switch_context(",),
        "forbidden": (
            "stp x19, x20", "push r15",
            "const AARCH64_SWITCH_SAVE_BYTES",
            "const X86_64_SWITCH_SAVE_BYTES",
            "fn fiber_initial_stack_frame_bytes(",
            "fn fiber_initial_entry_offset(",
        ),
    },
    "crates/elephc-memoir/src/buffers/output.rs": {
        "function_sequences": (
            ("hold_exception", 'emit_load_symbol_to_reg("x0", "_exc_value", 0)',
             'emit_store_zero_to_symbol("_exc_value", 0)', 'emit_load_symbol_to_reg("x9", "_ob_held_exc", 0)',
             'emit_store_reg_to_symbol("x0", "_ob_held_exc", 0)', 'emit_load_symbol_to_reg("rax", "_exc_value", 0)',
             'emit_store_zero_to_symbol("_exc_value", 0)', 'emit_load_symbol_to_reg("r9", "_ob_held_exc", 0)',
             'emit_store_reg_to_symbol("rax", "_ob_held_exc", 0)'),
        ),
        "required": (
            "pub const DEFAULT_CAPACITY",
            "pub const fn initial_capacity_for_chunk(",
            "pub fn emit_select_initial_capacity(",
            "pub fn emit_slot_field_entry_address(",
            "pub fn emit_load_slot_field(",
            "pub fn emit_store_slot_field_entry(",
            "pub fn emit_store_slot_field(",
            "pub fn emit_clear_slot_field(",
        ),
    },
    "crates/elephc-memoir/src/values/resource_weak.rs": {
        "required": (
            "pub(super) fn emit_id_table_addresses(",
            "pub(super) fn emit_load_id_table_slot(",
            "pub(super) fn emit_store_id_table_slot(",
            "pub(super) fn emit_id_cursor_address(",
            "pub fn emit_load_inventory_head(",
            "pub fn append_id_cursor(",
            "crate::resource_kind::emit_compare_pgsql_object_range(",
            'abi::emit_call_label(emitter, "__rt_resource_id_mint")',
        ),
    },
    "src/codegen_support/runtime/resource_ids.rs": {
        "required": ("elephc_memoir::values::resource_ids::emit_resource_ids",),
        "production_forbidden": (
            "fn emit_resource_id_", "emit_id_table_addresses(", "emit_id_table_slot(",
        ),
    },
    "crates/elephc-memoir/src/values/resource_ids.rs": {
        "required": (
            "pub fn emit_find_payload_by_id(",
            "resource_weak::emit_id_table_addresses(",
            "resource_weak::emit_load_id_table_slot(",
            "resource_weak::emit_store_id_table_slot(",
            "resource_weak::emit_id_cursor_address(",
        ),
    },
    "src/codegen_support/runtime/io/ob_buffer.rs": {
        "required": (
            "output::emit_select_initial_capacity(",
            "output::emit_load_slot_field(",
            "output::emit_acquire_start_name(",
            "output::emit_retire_start_name(",
            "output::emit_acquire_removal_snapshot(",
            "output::emit_take_removal_snapshot(",
        ),
        "forbidden": ("const OB_DEFAULT_CAPACITY", "output::emit_slot_field_address("),
        "production_forbidden": (
            'instruction("bl __rt_str_persist"', 'instruction("call __rt_str_persist"',
            'instruction("bl __rt_decref_any"', 'instruction("call __rt_decref_any"',
        ),
    },
    "src/codegen_support/runtime/io/pathinfo_array.rs": {
        "required": ("hash_payload::emit_insert_string_result(",),
        "production_forbidden": (
            'instruction("bl __rt_str_persist"', 'instruction("call __rt_str_persist"',
            'instruction("bl __rt_hash_set"', 'instruction("call __rt_hash_set"',
        ),
    },
    **{
        path: {
            "required": (
                "output::emit_load_slot_field(",
                "eval_raw_values::emit_borrowed_string_bytes(emitter)",
            ),
            "forbidden": (
                "output::emit_slot_field_address(",
                "__elephc_eval_value_string_bytes_store",
            ),
        }
        for path in (
            "src/codegen_support/runtime/eval_bridge/aarch64_output.rs",
            "src/codegen_support/runtime/eval_bridge/x86_64_output.rs",
        )
    },
    "src/codegen_support/runtime/io/ob_status.rs": {
        "required": (
            "output::emit_load_slot_field(", "hash_payload::emit_persist_string_for_insert(",
        ),
        "forbidden": ("output::emit_slot_field_address(",),
        "production_forbidden": ('instruction("bl __rt_str_persist"', 'instruction("call __rt_str_persist"'),
    },
    "src/codegen_support/runtime/io/file_get_contents_url.rs": {
        "required": (
            "str_persist::emit_persist_result_after(",
            "NativeFdOwner::emit_adopt(",
            "NativeFdOwner::emit_load_fd(",
            "NativeFdOwner::emit_close",
            "NativeTlsFdOwner::emit_adopt(",
            "NativeTlsFdOwner::emit_load_fd(",
            "NativeTlsFdOwner::emit_close",
        ),
        "production_forbidden": (
            'instruction("bl __rt_str_persist"', 'instruction("call __rt_str_persist"',
            'instruction("call close"', 'emitter.syscall(6)', "_elephc_tls_close_fn",
        ),
    },
    "src/codegen_support/runtime/io/ftp.rs": {
        "required": (
            "NativeTlsFdOwner::emit_adopt_at(",
            "NativeTlsFdOwner::emit_close_at(",
            "NativeTlsFdOwner::emit_transfer_at(",
            "fd_tables::emit_reserve_fd_word(",
        ),
        "required_before_each": (
            ("fd_tables::emit_reserve_fd_word(", '"_elephc_tls_attach_fd_fn"'),
        ),
        "production_forbidden": ('instruction("call close"', 'emitter.syscall(6)'),
    },
    "src/codegen_support/runtime/io/fsockopen.rs": {
        "required": (
            "NativeTlsFdOwner::emit_adopt_at(",
            "NativeTlsFdOwner::emit_close_at(",
            "NativeTlsFdOwner::emit_transfer_at(",
            "fd_tables::emit_reserve_fd_word(",
        ),
        "required_before_each": (
            ("fd_tables::emit_reserve_fd_word(", '"_elephc_tls_attach_fd_fn"'),
        ),
        "production_forbidden": ('instruction("call close"', 'emitter.syscall(6)'),
    },
    "src/codegen_support/runtime/io/popen.rs": {
        "required": (
            "NativeHandleOwner::emit_adopt_at(",
            "owner.emit_descriptor(",
            "owner.emit_close_at(",
            "owner.emit_transfer_at(",
            "owner.emit_cleanup(",
        ),
        "required_before_each": (
            ("NativeHandleOwner::emit_adopt_at(", "owner.emit_descriptor("),
            ("owner.emit_descriptor(", "owner.emit_transfer_at("),
        ),
    },
    "src/codegen_support/runtime/io/opendir.rs": {
        "required": (
            "NativeHandleOwner::emit_adopt_at(",
            "owner.emit_descriptor(",
            "owner.emit_close_at(",
            "owner.emit_transfer_at(",
            "owner.emit_cleanup(",
        ),
        "required_before_each": (
            ("NativeHandleOwner::emit_adopt_at(", "owner.emit_descriptor("),
            ("owner.emit_descriptor(", "owner.emit_transfer_at("),
        ),
    },
    "src/codegen_support/runtime/io/opendir_glob.rs": {
        "required": (
            "NativeFdOwner::emit_adopt_at(",
            "NativeFdOwner::emit_close_at(",
            "NativeFdOwner::emit_transfer_at(",
        ),
        "required_before_each": (
            ("fd_tables::emit_reserve_fd_word(emitter, FdTable::GlobHandles", "glob_storage::emit_allocate("),
        ),
    },
    "src/codegen_support/runtime/io/fopen_php_url.rs": {
        "required": (
            "NativeFdOwner::emit_adopt_at(",
            "NativeFdOwner::emit_transfer_at(",
        ),
        "required_regex": (
            r"(?s)NativeFdOwner::emit_adopt_at\(emitter, 80\);(?:(?!NativeFdOwner::emit_transfer_at).)*fd_tables::emit_publish_fd_byte_immediate\(emitter, FdTable::PhpWrapperFds",
            r"(?s)NativeFdOwner::emit_adopt_at\(emitter, 80\);(?:(?!NativeFdOwner::emit_transfer_at).)*fd_tables::emit_publish_fd_byte\(emitter, FdTable::StreamOrigin",
            r"(?s)NativeFdOwner::emit_adopt_at\(emitter, 0\);(?:(?!NativeFdOwner::emit_transfer_at).)*fd_tables::emit_publish_fd_byte_immediate\(emitter, FdTable::PhpWrapperFds",
            r"(?s)NativeFdOwner::emit_adopt_at\(emitter, 0\);(?:(?!NativeFdOwner::emit_transfer_at).)*fd_tables::emit_publish_fd_byte\(emitter, FdTable::StreamOrigin",
        ),
    },
    "src/codegen_support/runtime/io/stash_connect_host.rs": {
        "required": (
            "NativeFdOwner::emit_adopt_at(",
            "NativeFdOwner::emit_transfer_at(",
            "str_persist::emit_persist_from_frame(",
        ),
        "required_before_each": (
            ("fd_tables::emit_reserve_connect_host(", "str_persist::emit_persist_from_frame("),
            ("str_persist::emit_persist_from_frame(", "fd_tables::emit_publish_connect_host("),
        ),
        "production_forbidden": ('"__rt_str_persist"',),
    },
    "src/codegen/lower_inst/builtins/io/fopen_core.rs": {
        "required_regex": (
            r"(?s)emit_literal_fopen_result\(ctx, inst, &resource\)\?;.*?store_if_result\(ctx, inst\)\?;.*?emit_php_filter_table_stamps\(ctx, mode_bits, filter_id\)",
        ),
    },
    "src/codegen/lower_inst/builtins/io/close_crypto_arch.rs": {
        "required": ("fd_tables::emit_reserve_fd_word(",),
        "required_before_each": (
            ("fd_tables::emit_reserve_fd_word(", '"_elephc_tls_attach_fd_fn"'),
            ("fd_tables::emit_reserve_fd_word(", '"_elephc_tls_attach_fd_client_cert_fn"'),
        ),
    },
    "src/codegen_support/stream_filters/zlib.rs": {
        "required_before_each": (
            ("fd_tables::emit_reserve_fd_word(emitter, FdTable::ZstreamHandles", "stream_state::emit_zeroed("),
            ("fd_tables::emit_reserve_fd_byte(emitter, FdTable::WriteFilters", "stream_state::emit_zeroed("),
        ),
    },
    "src/codegen_support/stream_filters/bzip2.rs": {
        "required_before_each": (
            ("fd_tables::emit_reserve_fd_word(emitter, FdTable::BzstreamHandles", "stream_state::emit_zeroed("),
            ("fd_tables::emit_reserve_fd_byte(emitter, FdTable::WriteFilters", "stream_state::emit_zeroed("),
        ),
    },
    "src/codegen_support/stream_filters/iconv_write.rs": {
        "required_before_each": (
            ("fd_tables::emit_reserve_fd_word(emitter, FdTable::IconvHandles", 'emitter.bl_c("iconv_open")'),
            ("fd_tables::emit_reserve_fd_byte(emitter, FdTable::WriteFilters", 'emitter.bl_c("iconv_open")'),
            ("fd_tables::emit_reserve_fd_byte(emitter, FdTable::IconvWriteOptions", 'emitter.bl_c("iconv_open")'),
        ),
    },
    "src/codegen_support/runtime/io/http.rs": {
        "required": (
            "NativeFdOwner::emit_adopt_at(",
            "NativeFdOwner::emit_close_at(",
            "NativeFdOwner::emit_transfer_at(",
        ),
        "production_forbidden": ('instruction("call close"', 'emitter.syscall(6)'),
    },
    "src/codegen_support/runtime/io/readfile_wrapper.rs": {
        "required": (
            "WrapperStreamOwners::emit_begin(", "WrapperStreamOwners::emit_consume_chunk(",
            "WrapperStreamOwners::emit_finish(", "WrapperStreamOwners::emit_callbacks(",
            "owner_pair::emit_retire_owned_result(",
        ),
        "production_forbidden": ('"__rt_user_wrapper_fclose"', '"__rt_decref_any"'),
    },
    "src/codegen_support/runtime/io/streams_ext.rs": {
        "required": (
            "NativeFdOwner::emit_adopt(", "NativeFdOwner::emit_load_fd(",
            "NativeFdOwner::emit_close(", "NativeFdOwner::emit_cleanup(",
            "NativeTlsFdOwner::emit_cleanup(",
        ),
        "production_forbidden": ('instruction("call close"', 'emitter.syscall(6)'),
    },
    "src/codegen_support/runtime/io/file_get_contents.rs": {
        "required": (
            "NativeFdOwner::emit_adopt(", "NativeFdOwner::emit_load_fd(",
            "NativeFdOwner::emit_close(",
        ),
        "production_forbidden": ('instruction("call close"', 'emitter.syscall(6)'),
    },
    "src/codegen_support/runtime/io/phar_read.rs": {
        "required": (
            "NativeFdOwner::emit_adopt(", "NativeFdOwner::emit_load_fd(",
            "owner_pair::emit_preserve_result_pair(", "NativeFdOwner::emit_close",
        ),
        "production_forbidden": (
            "__rt_path_is_wrapper", "__rt_user_wrapper_fclose",
            'instruction("call close"', 'emitter.syscall(6)',
        ),
    },
    "src/codegen/lower_inst/builtins/io/stream_file_dispatch.rs": {
        "required": ('abi::emit_call_label(ctx.emitter, "__rt_wrapper_stream_drain")',),
        "production_forbidden": ('"__rt_decref_any"', '"__rt_fread"'),
    },
    "crates/elephc-magician/src/interpreter/builtins/string/hash_support.rs": {
        "required": ("EvalHashContext::from_spec(",),
        "production_forbidden": ("elephc_crypto::elephc_crypto_free(", "elephc_crypto::elephc_crypto_init_spec("),
    },
    "crates/elephc-magician/src/ffi/reflection_classes.rs": {
        "required": ("transient_reflection_context(catalog_token)", "build_in_context(transient.as_ptr(),"),
        "production_forbidden": ("__elephc_eval_context_free(transient)",),
    },
    "src/codegen/lower_inst/builtins/arrays/callback_wrapper_frame.rs": {
        "required": ("MethodCallbackFrame::new(", "frame.emit_retire_boxed_arguments("),
        "forbidden": ("NO_CALLBACK_BOX_OFFSET", "emit_decref_if_refcounted(", "align_callback_frame_bytes("),
    },
    **{
        path: {
            "required": ("eval_raw_values::emit_reversed_string_cell(emitter)",),
            "forbidden": ("__elephc_eval_value_strrev_reverse",),
        }
        for path in (
            "src/codegen_support/runtime/eval_bridge/aarch64_numeric.rs",
            "src/codegen_support/runtime/eval_bridge/x86_64_numeric.rs",
        )
    },
    "src/codegen_support/runtime/io/ob_handler.rs": {
        "required": (
            "output::emit_load_slot_field(",
            'output_callback::emit_invoke_descriptor(emitter, "__rt_ob_result_to_bytes")',
            "output::emit_handler_result_mapping(",
        ),
        "forbidden": (
            "output::emit_slot_field_address(", "fn emit_ob_invoke_descriptor_x86_64(",
            "argument_storage::emit_box_arguments(",
        ),
        "production_forbidden": (
            '"__rt_str_persist"', '"__rt_mixed_cast_string"',
            'instruction("bl __rt_decref', 'instruction("call __rt_decref',
        ),
    },
    "crates/elephc-memoir/src/buffers/output_callback.rs": {
        "required": (
            "pub fn emit_invoke_descriptor(",
            "argument_storage::emit_box_arguments(",
            "emit_publish_in_frame(emitter, 80, 112)",
            "emit_detach_in_frame(emitter, 48, 80)",
        ),
    },
    "crates/elephc-memoir/src/strings/concat_window.rs": {
        "required": (
            "pub const LINE_INITIAL_CAPACITY",
            "pub const STREAM_READ_CHUNK_BYTES",
            "pub const STREAM_INITIAL_CAPACITY",
        ),
    },
    "crates/elephc-memoir/src/strings/str_persist.rs": {
        "required": (
            "pub fn emit_str_zero(emitter: &mut impl Emitter)",
            "fn emit_str_zero_linux_x86_64(emitter: &mut impl Emitter)",
        ),
    },
    "src/codegen_support/runtime/strings/str_persist.rs": {
        "required": ("pub use elephc_memoir::strings::str_persist::*;",),
        "forbidden": (
            "pub fn emit_str_zero(",
            "fn emit_str_zero_linux_x86_64(",
        ),
    },
    "src/codegen_support/runtime/io/fgets.rs": {
        "required": ("LINE_INITIAL_CAPACITY",),
        "forbidden": ("const INITIAL_LINE_CAPACITY",),
    },
    "crates/elephc-memoir/src/strings/format_windows.rs": {
        "required": (
            "pub const NUMBER_FORMAT_RAW_BUFFER_BYTES",
            "pub const NUMBER_FORMAT_GROUPED_RESULT_BYTES",
        ),
    },
    "src/codegen_support/runtime/strings/number_format.rs": {
        "required": (
            "NUMBER_FORMAT_RAW_BUFFER_BYTES as RAW_BUFFER_BYTES",
            "NUMBER_FORMAT_GROUPED_RESULT_BYTES as GROUPED_RESULT_BYTES",
        ),
        "forbidden": ("const RAW_BUFFER_BYTES", "const GROUPED_RESULT_BYTES"),
    },
    "crates/elephc-memoir/src/values/mixed_free_deep.rs": {
        "required": (
            "ResourceKind::STREAM",
            "ResourceKind::HASH_CONTEXT",
            "ResourceKind::CURL_SHARE",
            "resource_kind::emit_compare_pgsql_object_range(",
            "layout::MIXED_LOW_OFFSET",
        ),
        "forbidden": ('instruction("cmp x9, #2")', 'instruction("cmp r9, 8")'),
    },
    "crates/elephc-memoir/src/values/eval_scope_storage.rs": {
        "required": (
            "owned_flag: EvalScopeFlags",
            "visible_flags: EvalScopeFlags",
            "MIXED_OWNER_DESCRIPTOR",
            "EvalScopeFlags::NATIVE_RETIRED",
        ),
        "forbidden": ("ordinary Mixed owner fields use tag zero",),
    },
    "crates/elephc-magician/src/abi.rs": {
        "required": (
            "EvalScopeFlags::PRESENT.abi_u32()",
            "EvalScopeFlags::OWNED.abi_u32()",
            "EvalScopeFlags::NATIVE_DETACHED.abi_u32()",
        ),
        "forbidden": (
            "SCOPE_FLAG_PRESENT: u32 = 1 << 0",
            "SCOPE_FLAG_OWNED: u32 = 1 << 4",
        ),
    },
    "src/codegen_support/runtime/eval_scope.rs": {
        "required": (
            "eval_scope_storage::emit_lifecycle(",
            "eval_scope_storage::emit_access(",
        ),
        "forbidden": (
            "const EVAL_SCOPE_FLAG_OWNED: i64 = 1 << 4",
            "__elephc_eval_scope_set_", "__elephc_eval_scope_get_", "EntryField",
        ),
    },
    "crates/elephc-magician/src/interpreter/builtins/filesystem/user_wrapper_file_io.rs": {
        "required": (
            "with_replaced_runtime_cell(", "finish_runtime_result(", "eval_retire_user_wrapper_stream(",
        ),
        "forbidden": ("eval_user_wrapper_fopen_result(", "eval_resource_payload("),
        "production_forbidden": ("RuntimeOwnerReplacement::new(", "with_runtime_owners("),
    },
    "src/codegen/lower_inst/builtins/eval.rs": {
        "required": (
            "EVAL_SCOPE_FLAG_OWNED: EvalScopeFlags = EvalScopeFlags::OWNED",
            "EvalScopeFlags::NATIVE_SNAPSHOT",
            "EvalScopeFlags::NATIVE_DETACHED",
        ),
        "forbidden": (
            "const EVAL_SCOPE_FLAG_OWNED: i64 = 1 << 4",
            "EvalResultWords::VALUE_CELL", "EvalResultWords::ERROR",
        ),
    },
    "crates/elephc-memoir/src/values/scalar_storage.rs": {
        "required": (
            "pub const TAGGED_SCALAR_TAG_INT:",
            "pub fn emit_load_null_sentinel(",
            "pub fn emit_tagged_scalar_null(",
            "pub fn emit_normalize_pointer_word_tag(",
            "pub fn emit_float_null_sentinel(",
        ),
    },
    "crates/elephc-memoir/src/values/property_descriptor.rs": {
        "required": (
            "pub const UNINITIALIZED_TYPED_PROPERTY_SENTINEL:",
            "pub const TAGGED_SCALAR_PROPERTY_TAG:",
            "pub const JSON_DECLARED_FLAG:",
            "pub fn emit_extract_value_tag(",
            "pub fn emit_resolve_tagged_scalar_tag(",
        ),
    },
    "crates/elephc-memoir/src/strings/sprintf_record.rs": {
        "required": (
            "pub struct SprintfRecordTag(u8)",
            "pub const ERASED_ITERABLE: Self",
            "pub const DEFERRED: [Self; 7]",
            "pub fn emit_load(",
            "pub fn emit_compare(",
        ),
    },
    "src/codegen/lower_inst/builtins/strings/simple.rs": {
        "required": ("strcopy::emit_copy_result(",),
        "forbidden": ('__rt_strcopy"',),
    },
    "src/codegen_support/runtime/strings/str_pad.rs": {
        "required": ("strcopy::emit_copy_result(",),
        "forbidden": ('__rt_strcopy"',),
    },
    "src/codegen_support/runtime/strings/ucwords.rs": {
        "required": ("strcopy::emit_copy_result(",),
        "forbidden": ('__rt_strcopy"',),
    },
    "src/codegen/lower_inst/builtins/strings/printf.rs": {
        "required": (
            "strcopy::emit_copy_result(",
            "Option<elephc_memoir::strings::sprintf_record::SprintfRecordTag>",
            "SprintfRecordTag::ERASED_ITERABLE",
            "sprintf_record::emit_load(",
        ),
        "forbidden": (
            '__rt_strcopy"',
            "fn sprintf_deferred_record_tag(ty: &PhpType) -> Option<i64>",
            "PhpType::Iterable => Some(11)",
        ),
    },
    "src/codegen_support/runtime/strings/sprintf.rs": {
        "required": (
            "SprintfRecordTag::DEFERRED", "sprintf_record::emit_compare(",
            "owned_handoff::emit_retire_optional_string(", "format_buffer::emit_relocate_overlapping_field_aarch64(",
        ),
        "forbidden": ("for tag in [4, 5, 6, 7, 9, 10, 11]",),
        "production_forbidden": ("__rt_sprintf_overlap_backward",),
    },
    "src/codegen_support/runtime/strings/sprintf_x86_64.rs": {
        "required": (
            "SprintfRecordTag::DEFERRED", "sprintf_record::emit_compare(",
            "owned_handoff::emit_retire_optional_string(", "format_buffer::emit_relocate_overlapping_field_x86_64(",
        ),
        "forbidden": ("for tag in [4, 5, 6, 7, 9, 10, 11]",),
        "production_forbidden": ("__rt_sprintf_overlap_backward",),
    },
    "src/codegen_support/runtime/strings/sprintf_mixed_cast.rs": {
        "required": (
            "SprintfRecordTag::ERASED_ITERABLE",
            "sprintf_record::emit_compare(",
            "eval_result.emit_prepare(",
            "eval_result.emit_receive(",
            "output.emit_adopt_native(",
            "concat_owners::emit_append_static(",
        ),
        "forbidden": (
            'instruction("cmp x0, #11")', 'instruction("cmp rdi, 11")',
            'ACTIVE_EXCEPTION.emit_publish(emitter, "x1")',
            'ACTIVE_EXCEPTION.emit_publish(emitter, "rdi")',
            "__rt_heap_free_safe",
        ),
    },
    "src/codegen_support/runtime/strings/implode.rs": {
        "required": (
            "value_type: elephc_memoir::ArrayValueType",
            "emit_load_array_value_type(emitter, \"x4\", value_type)",
            "emit_load_array_value_type(emitter, \"ecx\", value_type)",
            "implode_buffer::emit_retire_cast_string(",
        ),
        "forbidden": ("value_type: u8",),
    },
    "src/codegen_support/runtime/io/fwrite.rs": {
        "required": ("owned_handoff::emit_retire_optional_string(",),
    },
    "src/codegen_support/runtime/eval_bridge/aarch64_compare.rs": {
        "required": ("concat::emit_eval_concat_wrapper(",),
    },
    "src/codegen_support/runtime/eval_bridge/x86_64_compare.rs": {
        "required": ("concat::emit_eval_concat_wrapper(",),
    },
    "src/codegen_support/runtime/system/unserialize/allowed_classes_aarch64.rs": {
        "required": (
            "scoped_owners::emit_load_unserialize_state(",
            "scoped_owners::emit_store_unserialize_state(",
            "scoped_owners::emit_clear_unserialize_state(",
            "packed_slots::emit_retire_copied_string_append(",
            "packed_slots::emit_load_indexed_word(",
            "packed_slots::emit_load_indexed_pair(",
            "packed_slots::emit_indexed_pair_address(",
            "packed_slots::emit_load_slot_pair(",
            "layout::emit_mixed_low_address(",
        ),
        "forbidden": (
            'instruction("ldr x9, [x9, x10]")',
            'instruction("ldp x1, x2, [x9]")',
            'instruction("ldr x3, [x9]")',
            'instruction("ldr x4, [x9, #8]")',
        ),
        "production_forbidden": (
            "_unser_allowed_mode",
            "_unser_allowed_list",
            "_unser_allowed_list_mixed",
        ),
    },
    "src/codegen_support/runtime/system/unserialize/allowed_classes_x86_64.rs": {
        "required": (
            "scoped_owners::emit_load_unserialize_state(",
            "scoped_owners::emit_store_unserialize_state(",
            "scoped_owners::emit_clear_unserialize_state(",
            "packed_slots::emit_retire_copied_string_append(",
            "packed_slots::emit_load_indexed_word(",
            "packed_slots::emit_load_indexed_pair(",
            "packed_slots::emit_indexed_pair_address(",
            "packed_slots::emit_load_slot_pair(",
            "layout::emit_mixed_low_address(",
        ),
        "forbidden": (
            'instruction("mov rdx, QWORD PTR [r11]")',
            'instruction("mov rcx, QWORD PTR [r11 + 8]")',
        ),
        "production_forbidden": (
            "_unser_allowed_mode",
            "_unser_allowed_list",
            "_unser_allowed_list_mixed",
        ),
    },
    "src/codegen_support/runtime/callables/named_parameter_errors.rs": {
        "required": ("concat_owners::emit_append_static(",),
    },
    "src/codegen_support/runtime/io/file_get_contents_range.rs": {
        "required": (
            "concat_owners::emit_prepend_static(",
            "concat_owners::emit_append_static(",
        ),
    },
    "src/codegen_support/runtime/strings/parse_url.rs": {
        "required": (
            "concat_owners::emit_prepend_static(",
            "concat_owners::emit_append_static(",
        ),
    },
    "crates/elephc-memoir/src/strings/concat_owners.rs": {
        "required": (
            "pub fn emit_replace_temporary_result",
            "pub fn emit_append_temporary_fragment",
            "pub fn emit_append_static(",
            "pub fn emit_prepend_static(",
            'emitter.emit_call_label("__rt_heap_free")',
        ),
    },
    "crates/elephc-memoir/src/strings/owned_handoff.rs": {
        "required": (
            "pub enum PreservedResult",
            "pub fn emit_retire_stacked_bytes_preserving_result(",
        ),
    },
    "src/codegen/lower_inst/builtins/strings/strip_tags.rs": {
        "required": ("owned_handoff::emit_retire_stacked_bytes_preserving_result(",),
        "production_forbidden": ('abi::emit_call_label(ctx.emitter, "__rt_heap_free_safe")',),
    },
    "src/codegen/lower_inst/literal_parameter_guards.rs": {
        "required": (
            "concat_owners::emit_prepend_static(",
            "concat_owners::emit_replace_temporary_result(",
        ),
    },
    "src/codegen/lower_inst/runtime_class_messages.rs": {
        "required": ("concat_owners::emit_append_static(",),
    },
    "src/codegen/lower_inst/conversions.rs": {
        "required": ("concat_owners::emit_append_static(",),
    },
    "src/codegen/lower_inst/builtins/strings/standard.rs": {
        "required": (
            "concat_owners::emit_append_static(",
            "concat_owners::emit_prepend_static(",
        ),
    },
    "src/codegen/lower_inst/builtins/strings/implode_source.rs": {
        "required": ("concat_owners::emit_append_static(",),
    },
    "src/codegen/lower_inst/builtins/arrays/range_size.rs": {
        "required": (
            "concat_owners::emit_append_static(",
            "concat_owners::emit_append_temporary_fragment(",
            "concat_owners::emit_prepend_static(",
        ),
    },
    "src/codegen/lower_inst/call_argument_unpack.rs": {
        "required": ("concat_owners::emit_append_static(",),
    },
    "src/codegen_support/runtime/system/json_last_error_msg.rs": {
        "required": (
            "concat_owners::emit_append_static(",
            "concat_owners::emit_append_temporary_fragment(",
        ),
    },
    "src/codegen_support/runtime/system/unserialize/diagnostics.rs": {
        "required": ("concat_owners::emit_replace_temporary_result(",),
    },
    "crates/elephc-memoir/src/reference_cells/canonical.rs": {
        "required": (
            "pub fn resolve_scalar_property(",
            "pub fn resolve_property_payload(",
        ),
    },
    "crates/elephc-memoir/src/reference_cells/invoker_marker.rs": {
        "required": (
            "pub struct InvokerSourceShape(u8)",
            "pub const INVOKER_ARG_REF_CELL_TAG: ValueTag",
            "pub fn emit_load_source_shape(",
        ),
    },
    "crates/elephc-memoir/src/frame_owners.rs": {
        "required": (
            "pub struct FrameSlotVisitTag(u8)",
            "pub const fn raw_reference_payload(tag: ValueTag)",
        ),
    },
    "crates/elephc-memoir/src/values/packed_slots.rs": {
        "required": (
            "pub enum PackedSlotWidth",
            "pub fn emit_array_new_slot_width(",
            "pub fn emit_compare_stride_to_slot_width(",
            "pub fn emit_load_stride(",
            "pub fn emit_load_slot_word(",
            "pub fn emit_load_slot_f64(",
            "pub fn emit_load_slot_pair(",
            "pub fn emit_store_slot_word(",
            "pub fn emit_store_slot_pair(",
            "pub fn emit_store_slot_f64(",
            "pub fn emit_load_indexed_pair(",
            "pub fn emit_load_indexed_f64(",
            "pub fn emit_indexed_pair_address(",
            "pub fn emit_indexed_stride_address(",
            "pub fn emit_load_packed_f64(",
            "pub fn emit_project_runtime_value(",
            "if low == array {",
            "if low == address {",
            "Arch::X86_64 if destination == array",
        ),
    },
    "crates/elephc-memoir/src/values/array_shift.rs": {
        "required": (
            'emit_packed_payload_aarch64(emitter, "x10", "x0")',
            'emit_packed_payload_x86_64(emitter, "r11", "rax")',
        ),
    },
    "crates/elephc-memoir/src/values/throwable_storage.rs": {
        "required": (
            "const SCANNED_LOCATION_FLAG:",
            "pub fn emit_mark_scanned_creation_line(",
            "pub fn emit_branch_if_native_creation_line(",
            "pub fn emit_clear_scanned_creation_line(",
            "pub fn emit_load_creation_line(",
            "pub fn emit_default_fields_with_line<",
            "pub fn emit_message_pair_aarch64(",
            "pub fn emit_stack_message(",
            "pub fn emit_frame_message(",
            "pub fn emit_local_static_message(",
            "write_line: impl FnOnce(",
            "if pointer == payload {",
        ),
        "forbidden": ("pub const SCANNED_LOCATION_FLAG:", "pub enum ThrowableField"),
    },
    "src/codegen_support/sentinels.rs": {
        "required": (
            "use elephc_memoir::values::property_descriptor::UNINITIALIZED_TYPED_PROPERTY_SENTINEL",
            "values::scalar_storage::emit_tagged_scalar_null(",
            "values::property_descriptor::emit_resolve_tagged_scalar_tag(",
        ),
        "forbidden": (
            "const MANAGED_HEAP_KINDS",
            "const SERPROP_FALSE_ONLY_BIT",
            "const JSON_DECLARED_PROPERTY_FLAG",
        ),
    },
    "src/codegen_support/runtime/eval_bridge/gc_boundary.rs": {
        "required": ("values::owned_payload::emit_owned_pointer_from_slot(", "emit_publish_and_address_buffer("),
        "forbidden": (
            'instruction("bl __rt_mixed_from_value")',
            'instruction("call __rt_mixed_from_value")',
            'instruction("bl __rt_decref_any")',
            'instruction("call __rt_decref_any")',
        ),
    },
    "crates/elephc-memoir/src/callables/descriptor_release.rs": {
        "required": (
            "BindingTag::STRING",
            "BindingTag::ITERABLE",
            "emit_compare_binding_tag(",
        ),
        "forbidden": (
            'instruction("cmp x15, #12")',
            'instruction("cmp rdx, 12")',
        ),
    },
    "src/codegen_support/callable_descriptor.rs": {
        "required": (
            "BindingTag::TAGGED_SCALAR.raw()",
            "kind: DefaultValueKind",
            "DescriptorKind::CLOSURE.abi_u64()",
            "DescriptorKind::FUNCTION.abi_u64()",
            "layout::DESCRIPTOR_KIND_MASK",
            "layout::DESCRIPTOR_ORIGIN_STRING",
            "layout::DESCRIPTOR_ORIGIN_ARRAY",
            "invocation.shape.descriptor_kind().abi_u64()",
        ),
        "forbidden": (
            "CALLABLE_BINDING_TAG_TAGGED_SCALAR",
            "CALLABLE_DESC_DEFAULT_",
            "CALLABLE_DESC_KIND_MASK: u64 = 0xff",
            "CALLABLE_DESC_ORIGIN_STRING: u64 = 1 << 8",
            "CALLABLE_DESC_ORIGIN_ARRAY: u64 = 1 << 9",
            "#[repr(u64)]",
        ),
    },
    "src/codegen/lower_inst/enums.rs": {
        "required": (
            "value: elephc_memoir::ValueTag",
            "emit_compare_value_tag(ctx.emitter, tag_reg, value)",
            "packed_slots::emit_store_packed_word(",
            "packed_slots::emit_publish_length(",
            "concat_owners::emit_append_static(",
        ),
        "forbidden": ("value: i64,", "24 + index * 8"),
    },
    "src/codegen/lower_inst/scalar_param_guard.rs": {
        "required": (
            "layout::emit_load_mixed_float_payload(",
            "layout::emit_load_mixed_low(",
            "owned_bytes::emit_release_safe(",
        ),
        "forbidden": (
            'instruction("movq xmm0, QWORD PTR [rax + 8]")',
            'instruction("ldr x0, [x0, #8]")',
        ),
    },
    "src/codegen/lower_inst/offset_unset.rs": {
        "required": ("layout::emit_load_mixed_low(",),
        "forbidden": (
            'instruction("ldr x10, [x9, #8]")',
            'instruction("cmp QWORD PTR [r10 + 8], 0")',
            'instruction("ldr x0, [x9, #8]")',
            'instruction("mov rdi, QWORD PTR [r10 + 8]")',
        ),
    },
    "src/codegen_support/runtime/strings/vsprintf.rs": {
        "required": (
            "layout::emit_load_mixed_tag(",
            "layout::emit_load_mixed_pair(",
            "layout::emit_load_mixed_low(",
            "packed_slots::emit_load_slot_word(",
            "packed_slots::emit_load_slot_pair(",
            "packed_slots::emit_indexed_stride_address(",
        ),
        "forbidden": (
            "emit_packed_payload_aarch64(",
            "emit_packed_payload(emitter",
            'instruction("ldr x16, [x16, #8]")',
            'instruction("mov rsi, QWORD PTR [rdi + 8]")',
            'instruction("ldr x16, [x15]")',
            'instruction("ldr x9, [x15, #8]")',
            'instruction("mov rsi, QWORD PTR [rax]")',
            'instruction("mov rcx, QWORD PTR [rax + 8]")',
        ),
    },
    "src/codegen_support/runtime/exceptions/initialize.rs": {
        "required": ("throwable_storage::emit_initialize(",),
    },
    "src/codegen_support/runtime/exceptions/destructor_throw.rs": {
        "required": ('instruction("bl __rt_throwable_take_boxed")', 'instruction("call __rt_throwable_take_boxed")', "emit_publish_chaining_active("),
        "forbidden": (
            'instruction("bl __rt_mixed_unbox")',
            'instruction("call __rt_mixed_unbox")',
            'instruction("bl __rt_decref_mixed")',
            'instruction("call __rt_decref_mixed")',
        ),
    },
    "src/codegen_support/wrappers/callback/descriptor.rs": {
        "required": (
            "callables::argument_storage::emit_allocate_mixed_array(",
            "callables::layout::emit_load_callback_environment_word(",
            "mixed_transfer::emit_convert_owned_box_to_string(",
            "mixed_transfer::emit_convert_owned_box(",
        ),
        "forbidden": (
            "let slot_offset = (idx + 1) * 16", "fn emit_release_preserved_mixed_result_after_cast(",
        ),
    },
    "src/codegen_support/wrappers/callback.rs": {
        "required": ("callables::layout::emit_load_callback_environment_word(",),
        "forbidden": (
            'instruction(&format!("ldr x19, [{env_reg}]"))',
            'instruction(&format!("mov r12, QWORD PTR [{env_reg}]"))',
        ),
    },
    "src/codegen_support/wrappers/fiber.rs": {
        "production_forbidden": (
            "packed_slots::emit_store_indexed_word(",
            "__rt_decref_mixed",
        ),
        "required_before_each": (
            ("DESCRIPTOR_ARGUMENTS.emit_publish(", "callable_descriptor::emit_load_invoker_from_descriptor("),
        ),
        "required": (
            "emit_copy_fiber_arguments(",
            "DESCRIPTOR_ARGUMENTS.emit_retire_boxed(",
            "callables::argument_storage::emit_allocate_mixed_array(",
        ),
    },
    "src/codegen_support/runtime/warning_dispatch.rs": {
        "required": (
            "callables::argument_storage::emit_allocate_mixed_array(", "WarningOwners::emit_publish(",
            "WarningOwners::emit_store_argument(", "WarningOwners::emit_finish(", "WarningOwners::emit_callbacks(",
        ),
        "forbidden": ("owner_records::", "const ARRAY:", "const ARGS:", "const RESULT:"),
    },
    "src/codegen_support/runtime/exceptions/throw_current.rs": {
        "function_sequences": (
            ("emit_throw_current_for", "ACTIVE_EXCEPTION.emit_load(", 'instruction("bl __rt_throwable_capture_trace")'),
            ("emit_throw_current_linux_x86_64", "ACTIVE_EXCEPTION.emit_load(", 'instruction("call __rt_throwable_capture_trace")'),
        ),
        "required": (
            "emit_load_previous_handler(",
            "emit_load_surviving_activation(",
            "TerminalExceptionOwners::new(",
            "owners.emit_take_and_box_arguments(",
            "owners.emit_retire_after_call(",
        ),
        "production_forbidden": (
            '"_php_exception_handler_callable"', '"_php_exception_handler_value"',
            'instruction("bl __rt_decref', 'instruction("call __rt_decref',
        ),
    },
    "src/codegen_support/abi/mod.rs": {
        "required": ("use elephc_memoir::return_ownership::{",),
        "forbidden": ("mod php_return;",),
    },
    "src/codegen_support/callable_invoker_args.rs": {
        "required": (
            "values::array_header::emit_load_value_type_tag(",
            "callables::argument_storage::emit_box_owned_container(",
            "emit_compare_value_tag(",
        ),
    },
    "src/codegen/lower_inst/string_write_offsets.rs": {
        "required": (
            "elephc_memoir::ValueTag::NULL",
            "elephc_memoir::emit_compare_value_tag(",
            "concat_owners::emit_append_static(",
        ),
    },
    "src/codegen/lower_inst/builtins/arrays/boxed_reduce.rs": {
        "required": ("elephc_memoir::emit_compare_value_tag_range(",),
    },
    "src/codegen/lower_inst/builtins/memory.rs": {
        "required": (
            "elephc_memoir::emit_compare_value_tag_range(",
            "elephc_memoir::SCALAR_VALUE_TAGS",
        ),
    },
    "src/codegen/lower_inst/callables/scope_probe.rs": {
        "required": ("values::array_header::emit_load_value_type_tag(",),
    },
    "src/codegen/lower_inst/builtins/isset.rs": {
        "required": (
            "values::array_header::emit_load_storage_kind(",
            "values::array_header::emit_load_value_type_tag(",
            "packed_slots::emit_load_length(",
        ),
        "forbidden": ("abi::emit_load_from_address(ctx.emitter, len_reg, array_reg, 0)",),
    },
    "src/codegen_support/runtime/zval/zval_pack_array_packed.rs": {
        "required": (
            "values::array_header::emit_load_value_type_tag(",
            "array_header::emit_load_element_stride(",
            "packed_slots::emit_load_slot_word(",
            "packed_slots::emit_load_slot_pair(",
            "packed_slots::emit_indexed_stride_address(",
        ),
        "forbidden": (
            "emit_packed_payload_aarch64(",
            "emit_packed_payload_x86_64(",
            "[x0, #16]",
            "[rax + 16]",
            'instruction("ldr x1, [x14]")',
            'instruction("ldr x0, [x14, #8]")',
            'instruction("ldr x2, [x14, #8]")',
            'instruction("mov rdi, QWORD PTR [r14]")',
            'instruction("mov rax, QWORD PTR [r14 + 8]")',
            'instruction("mov rsi, QWORD PTR [r14 + 8]")',
        ),
    },
    "src/codegen_support/runtime/io/var_dump_walk.rs": {
        "required": (
            "packed_slots::emit_load_indexed_word(",
            "packed_slots::emit_load_indexed_pair(",
            "layout::emit_load_mixed_tag(",
        ),
        "forbidden": (
            "24-byte header",
            "arr + 24 + N*8",
            'instruction("ldr x1, [x13, x15, lsl #3]")',
            'instruction("ldr x1, [x15]")',
            'instruction("ldr x2, [x15, #8]")',
            'instruction("mov rsi, QWORD PTR [r9 + rax * 8]")',
            'instruction("mov rsi, QWORD PTR [rax]")',
            'instruction("mov rdx, QWORD PTR [rax + 8]")',
        ),
    },
    "src/codegen_support/runtime/io/print_r_walk.rs": {
        "required": (
            "packed_slots::emit_load_indexed_word(",
            "packed_slots::emit_load_indexed_pair(",
            "layout::emit_load_mixed_tag(",
        ),
        "forbidden": (
            'instruction("ldr x1, [x13, x15, lsl #3]")',
            'instruction("ldr x1, [x15]")',
            'instruction("ldr x2, [x15, #8]")',
            'instruction("mov rsi, QWORD PTR [r9 + rax * 8]")',
            'instruction("mov rsi, QWORD PTR [rax]")',
            'instruction("mov rdx, QWORD PTR [rax + 8]")',
        ),
    },
    "src/codegen_support/runtime/system/json_encode_array_dynamic.rs": {
        "required": (
            "packed_slots::emit_load_indexed_word(",
            "packed_slots::emit_load_indexed_pair(",
            "packed_slots::emit_load_indexed_f64(",
        ),
        "forbidden": (
            "skip the 24-byte array header",
            "skip the 24-byte indexed-array header",
            'instruction("mov rax, QWORD PTR [rax + r10 * 8]")',
            'instruction("ldr x0, [x0, x4, lsl #3]")',
        ),
    },
    "src/codegen_support/runtime/system/json_encode_mixed.rs": {
        "required": (
            "reference_cells::emit_load_low(",
            "reference_cells::emit_load_high(",
            "object_storage::emit_load_dynamic_hash(",
        ),
        "forbidden": (
            'instruction("ldr x11, [x10, #8]")',
            'instruction("mov rdx, QWORD PTR [r11 + 8]")',
        ),
    },
    "src/codegen_support/runtime/system/json_encode_enum.rs": {
        "required": (
            "object_storage::emit_load_slot_low(",
            "object_storage::emit_load_slot_high(",
        ),
        "forbidden": (
            'instruction("ldp x1, x2, [x10]")',
            'instruction("mov rdx, QWORD PTR [rax + 8]")',
        ),
    },
    "src/codegen_support/runtime/system/serialize.rs": {
        "required": (
            "packed_slots::emit_load_indexed_word(",
            "packed_slots::emit_load_indexed_pair(",
            "wire_reference_state::emit_increment_serialize_counter(",
            "wire_reference_state::emit_decrement_serialize_counter(",
            "wire_reference_state::emit_clear(",
            "incomplete_object::emit_load_name_ptr(",
            "incomplete_object::emit_load_property_hash(",
        ),
        "forbidden": (
            "skip the 24-byte (3-word) array header",
            'instruction("mov rsi, QWORD PTR [rsi + rcx*8]")',
            '"_ser_value_counter"',
        ),
    },
    "src/codegen_support/runtime/system/serialize/context.rs": {
        "required": (
            "serialize_registry::stack_snapshot(",
            "serialize_registry::emit_load_count(",
            "serialize_registry::emit_store_count(",
            "wire_reference_state::emit_load(",
            "wire_reference_state::emit_store(",
        ),
        "production_forbidden": (
            '"_ser_value_counter"', '"_ser_legacy_active"',
            '"_ser_obj_count"', '"_ser_obj_ptrs"', '"_ser_obj_idxs"',
            'serialize_registry::COUNT', 'serialize_registry::POINTERS',
            'serialize_registry::INDICES',
        ),
    },
    "src/codegen_support/runtime/system/serialization_hooks.rs": {
        "required": (
            "WireReferenceStateField as WireState",
            "wire_reference_state::emit_load(",
            "wire_reference_state::emit_store(",
        ),
        "production_forbidden": ('"_ser_legacy_active"', '"_unser_legacy_active"'),
    },
    "src/codegen_support/runtime/objects/mixed_array_get.rs": {
        "required": (
            "packed_slots::emit_load_indexed_word(",
            "packed_slots::emit_load_indexed_pair(",
            "packed_slots::emit_retain_loaded_slot(",
            "incref::emit_retain_result(",
            "operands.emit_call(",
        ),
        "forbidden": (
            'instruction("ldr x0, [x10, x12, lsl #3]")',
            'instruction("mov rax, QWORD PTR [r10 + r8 * 8]")',
            'instruction("ldr x2, [x10, #8]")',
            'instruction("mov rsi, QWORD PTR [r10 + 8]")',
        ),
        "production_forbidden": (
            "emit_push_call_operand_owner(", "emit_pop_call_operand_owner(",
            'instruction("bl __rt_incref")', 'instruction("call __rt_incref")',
            'instruction("bl __rt_decref_mixed")', 'instruction("call __rt_decref_mixed")',
        ),
    },
    "src/codegen_support/runtime/objects/mixed_object_offset_unset.rs": {
        "required": (
            "OffsetUnsetOperands::for_target(", "operands.emit_acquire_receiver(",
            "operands.emit_call_borrowing_key(", "operands.emit_transfer_key(",
            "operands.emit_release_rejected_key(", "operands.emit_retire_receiver(",
        ),
        "production_forbidden": (
            "guards::guard(", "guards::unguard(", "__rt_decref_object", "__rt_decref_mixed", "__rt_incref",
        ),
    },
    "src/codegen_support/runtime/io/fputcsv.rs": {
        "required": (
            "packed_slots::emit_load_indexed_pair(",
            "owned_bytes::emit_allocate(",
            "owned_bytes::emit_release(",
        ),
        "forbidden": (
            'instruction("ldr x4, [x11, #32]")',
            'instruction("mov r9, QWORD PTR [rcx + 8]")',
            'instruction("bl __rt_heap_alloc")',
            'instruction("call __rt_heap_alloc")',
            'instruction("bl __rt_heap_free")',
            'instruction("call __rt_heap_free")',
        ),
    },
    "src/codegen_support/runtime/io/fgetcsv.rs": {
        "required": ("owned_bytes::emit_release_safe(",),
        "forbidden": (
            'instruction("bl __rt_heap_free_safe")',
            'instruction("call __rt_heap_free_safe")',
        ),
    },
    "src/codegen_support/runtime/io/csv_parse.rs": {
        "required": (
            "owned_bytes::emit_allocate(",
            "owned_bytes::emit_release(",
            "owned_bytes::emit_release_safe(",
            "owned_bytes::emit_grow_preserving_prefix(",
        ),
        "forbidden": (
            'instruction("bl __rt_heap_alloc")',
            'instruction("call __rt_heap_alloc")',
            'instruction("bl __rt_heap_free")',
            'instruction("call __rt_heap_free")',
            'instruction("bl __rt_heap_free_safe")',
            'instruction("call __rt_heap_free_safe")',
        ),
    },
    "src/codegen_support/runtime/system/json_integer_tree/aarch64.rs": {
        "required": (
            "packed_slots::emit_load_indexed_word(",
            "packed_slots::emit_compare_stride_to_slot_width(",
        ),
        "forbidden": ("skip the 24-byte array header", 'instruction("cmp x11, #8")'),
    },
    "src/codegen_support/runtime/system/json_integer_tree/x86_64.rs": {
        "required": ("packed_slots::emit_compare_stride_to_slot_width(",),
        "forbidden": ('instruction("cmp QWORD PTR [rdi + 16], 8")',),
    },
    "src/codegen_support/runtime/arrays/array_type_check.rs": {
        "required": (
            "packed_slots::emit_load_indexed_word(",
            "result_projection::emit_project_box_in_runtime_frame(",
        ),
        "forbidden": (
            'instruction("ldr x13, [x10, x1, lsl #3]")',
            'instruction("mov r11, QWORD PTR [r10 + rsi * 8]")',
        ),
        "production_forbidden": ('instruction("bl __rt_decref_mixed"', 'instruction("call __rt_decref_mixed"'),
    },
    "src/codegen_support/runtime/arrays/php_compare_slots.rs": {
        "required": ("packed_slots::emit_load_indexed_word(",),
        "forbidden": (
            'instruction("ldr x12, [x11, x10, lsl #3]")',
            'instruction("mov r9, QWORD PTR [r8 + rdx * 8]")',
        ),
    },
    "src/codegen_support/runtime/arrays/in_array_mixed_int.rs": {
        "required": ("packed_slots::emit_load_indexed_word(",),
        "forbidden": ('instruction("ldr x0, [x10, x9, lsl #3]")',),
    },
    "src/codegen_support/runtime/arrays/array_multisort.rs": {
        "required": (
            "packed_slots::emit_load_indexed_word(",
            "packed_slots::emit_load_indexed_word_delta(",
            "packed_slots::emit_store_indexed_word(",
            "packed_slots::emit_store_indexed_word_delta(",
        ),
        "forbidden": (
            'instruction("ldr x15, [x10, x13, lsl #3]")',
            'instruction("str x17, [x10, x13, lsl #3]")',
            'instruction("mov rcx, QWORD PTR [r10 + rax * 8]")',
            'instruction("mov QWORD PTR [r10 + rax * 8], rdx")',
        ),
    },
    "src/codegen_support/runtime/arrays/array_walk_recursive.rs": {
        "required": ("packed_slots::emit_load_indexed_word(",),
        "forbidden": (
            'instruction("ldr x0, [x1, x13, lsl #3]")',
            'instruction("ldr x1, [x1, x13, lsl #3]")',
        ),
    },
    "src/codegen_support/runtime/arrays/array_fill_keys.rs": {
        "required": (
            "packed_slots::emit_load_length(",
            "packed_slots::emit_load_indexed_pair(",
        ),
        "forbidden": (
            'instruction("ldr x2, [x5, #8]")',
            'instruction("mov rdx, QWORD PTR [r10 + 8]")',
        ),
    },
    "src/codegen_support/runtime/arrays/array_fill_keys_refcounted.rs": {
        "required": (
            "incref::emit_stage_retained_pointer(",
            "packed_slots::emit_load_length(",
            "packed_slots::emit_load_indexed_pair(",
        ),
        "forbidden": (
            'instruction("ldr x2, [x5, #8]")',
            'instruction("mov rdx, QWORD PTR [r10 + 8]")',
        ),
        "production_forbidden": ('instruction("bl __rt_incref"', 'instruction("call __rt_incref"'),
    },
    "src/codegen_support/runtime/arrays/array_map_str.rs": {
        "required": (
            "packed_slots::emit_load_slot_word(",
            "packed_slots::emit_load_slot_pair(",
            "packed_slots::emit_indexed_pair_address(",
            "packed_slots::emit_store_slot_pair(",
            "packed_slots::emit_copy_string_result_into_slot_aarch64(",
            "packed_slots::emit_append_string_result_to_frame_x86_64(",
        ),
        "forbidden": (
            'instruction("mov QWORD PTR [rcx], rax")',
            'instruction("mov QWORD PTR [rcx + 8], rdx")',
        ),
        "production_forbidden": ('instruction("bl __rt_str_persist"', 'instruction("call __rt_array_push_str"'),
    },
    "src/codegen_support/runtime/arrays/array_set_mixed_key.rs": {
        "required": (
            "elephc_memoir::values::array_set_mixed_key::emit_array_set_mixed_key(",
            "container_refusal_owner::emit_throw",
        ),
        "production_forbidden": (
            "emitter.instruction(", "__rt_float_key_to_int", "conditional_owner::emit_hash_set(",
        ),
    },
    "src/codegen/lower_inst/mixed_array_runtime.rs": {
        "required": ("hashes::materialize_hash_key_for_stacked_array_value(",),
    },
    "src/codegen/lower_inst/mixed_property_runtime.rs": {
        "required": ("GuardedArrayWriteValue::emit_stage(", "value_owner.emit_transfer("),
    },
    "crates/elephc-memoir/src/values/array_get_mixed_key.rs": {
        "required": (
            "packed_slots::emit_load_indexed_word(",
            "packed_slots::emit_load_indexed_pair(",
        ),
        "forbidden": (
            'instruction("ldr x1, [x10, x12, lsl #3]")',
            'instruction("ldr x0, [x10, x12, lsl #3]")',
            'instruction("mov rdi, QWORD PTR [r10 + r8 * 8]")',
            'instruction("mov rax, QWORD PTR [r10 + r8 * 8]")',
        ),
    },
    "src/codegen_support/abi/strings.rs": {
        "required": ("pub use elephc_memoir::values::mixed_transfer::emit_owned_mixed_string;",),
        "forbidden": ("pub fn emit_owned_mixed_string(",),
    },
    "src/codegen_support/abi/symbols.rs": {
        "required": (
            "symbol_owners::emit_replace_result_owner(",
            "symbol_owners::emit_publish_owner(",
            "emit_drain_symbol_owner(",
        ),
    },
    "src/codegen_support/abi/values.rs": {
        "required": (
            "incref::emit_retain_result(",
            "str_persist::emit_store_persisted_result(",
            "NativeOwnerRelease::",
        ),
        "production_forbidden": ('"__rt_incref"', '"__rt_str_persist"', '"__rt_decref_mixed"'),
    },
    "src/codegen/context.rs": {
        "required": (
            "symbol_owners::emit_publish_owner(",
            "symbol_owners::emit_publish_frame_owner(",
            "Option<LocalState>",
            "state.emit_bind_counted(",
            "target_state.emit_alias(",
            "state.emit_release_counted(",
        ),
        "production_forbidden": ("emit_release_counted_ref_binding(", "fn ref_cell_state_offset("),
    },
    "src/codegen/lower_inst/local_stores.rs": {
        "required": (
            "cleanup_fast_paths::scalar_mixed::emit_local_retirement_gate(",
            "frame_cells::emit_bind_local_or_null(",
            "frame_cells::emit_bind_local(",
            "frame_cells::emit_acquire_return_lease(",
            "frame_cells::emit_retain_local(",
            "frame_cells::emit_release_local(",
            "LocalReplacement {",
        ),
        "production_forbidden": ('"__rt_reference_cell_new"', '"__rt_reference_parameter_acquire"'),
    },
    "src/codegen/lower_inst/local_stores/owned_output.rs": {
        "required": ("frame_cells::emit_publish_raw_output(", "publish_current_ref_cell_value("),
        "production_forbidden": ('"__rt_heap_free_safe"', '"__rt_decref_any"'),
    },
    "src/codegen/lower_inst/objects/property_stores.rs": {
        "required": ("symbol_owners::emit_publish_address_owner(", "property::emit_bind_property("),
        "forbidden": ("release_previous_property_value(", '"__rt_reference_cell_retain_mixed"'),
    },
    "src/codegen/lower_inst/reference_arguments.rs": {
        "required": (
            "PushedPayload::TaggedScalar",
            ".emit_publish_new(",
            ".emit_publish_retained(",
            ".emit_take(",
            ".emit_release(",
            "reference_cells::emit_writeback_to_local(",
            "reference_cells::emit_retire_stacked_lease_if_live(",
            "array_writeback::emit_owned_indexed_array(",
            ".emit_publish_empty(",
            ".emit_guard_result(",
            ".emit_unlink(",
        ),
        "production_forbidden": (
            '"__rt_reference_cell_new"',
            '"__rt_reference_cell_release"',
            '"__rt_array_unbox_slots"',
            '"__rt_array_to_mixed"',
            '"__rt_cleanup_call_operand_descriptor"',
        ),
    },
    "src/codegen/lower_inst/call_cleanup.rs": {
        "required": (
            "StackOperandOwner::BYTES",
            ".emit_publish_result(",
            ".emit_take(",
            "owner_records::emit_branch_if_operand_aliases_result(",
        ),
    },
    "src/codegen/runtime_callable_invoker/reference_args.rs": {
        "required": ("reference_cells::emit_allocate_managed(", "reference_cells::emit_retire_box_under_pushed_cell("),
        "production_forbidden": ('"__rt_reference_cell_new"', '"__rt_decref_mixed"'),
    },
    "src/codegen/runtime_callable_invoker/reference_return.rs": {
        "required": ("reference_cells::emit_box_returned_cell(",),
        "production_forbidden": ('"__rt_reference_cell_owner"', '"__rt_reference_cell_release"'),
    },
    "src/codegen/eval_property_helpers/replacement.rs": {
        "required": ("symbol_owners::emit_publish_owner(",),
    },
    "src/codegen/eval_ref_arg_helpers.rs": {
        "required": ("ArgumentWriteback::new(", ".emit_acquire_mixed(", ".emit_mixed(", ".emit_typed("),
        "production_forbidden": ('"__rt_incref"', '"__rt_decref_mixed"', '"__rt_reference_is"'),
    },
    "src/codegen/lower_inst/objects/allocation_clone.rs": {
        "required": ("property::emit_initialize_owned_property(", "object_clone_slots::"),
        "production_forbidden": ('"__rt_reference_cell_new"',),
    },
    "src/codegen/lower_inst/builtins/eval/scope_reload.rs": {
        "required": ("symbol_owners::emit_publish_staged_owner(", "state.emit_branch_if_attached("),
    },
    "src/codegen/lower_inst/builtins/eval/scope_reload_checks.rs": {
        "required": ("state.emit_take(", "LocalState::emit_branch_if_uncounted("),
    },
    "src/codegen/frame.rs": {
        "production_forbidden": (
            'emit_symbol_address(ctx.emitter, "x11", "_web_exit_handler"',
            'emit_symbol_address(ctx.emitter, "r11", "_web_exit_handler"',
        ),
        "required": (
            "activation_records::emit_push_static_handler(",
            "activation_records::emit_rearm_static_handler(",
            "activation_records::emit_pop_static_handler(",
            "exception_state::emit_discard_exit_error(",
            "abi::emit_drain_static_owner(",
            "LocalState::new(offset)",
            "state.emit_mark_borrowed(",
            "terminal_cleanup::emit_fixed_point_pass(",
            '.extern_symbol("__elephc_eval_context_drain_owners_v1")',
            '.extern_symbol("__elephc_eval_context_has_owners_v1")',
        ),
        "forbidden": ("emit_static_symbol_value_cleanup(",),
    },
    "src/codegen/web.rs": {
        "function_sequences": (("emit_web_reset", 'abi::emit_call_label(emitter, "__rt_assert_reset"); '
                                 'abi::emit_call_label(emitter, "__rt_highlight_release");' , "emit_heap_arena_reset("),),
        "required": (
            "abi::emit_drain_static_owner(",
            "validation_pins::emit_clear_top(",
            "hash_write_guard::emit_clear_top(",
            "wire_reference_state::emit_clear_operation_state(",
            "magic_set_guard::emit_clear_head(",
            "stream_tables::emit_request_state_clear(",
            "fd_tables::emit_clear_all_fd_tables(",
        ),
        "production_forbidden": (
            "emit_release_symbol_value(",
            "emit_zero_symbol_bytes(",
            "FdTable::ALL",
            '"__rt_fd_table_clear"',
            '"_rt_reference_validation_pins_top"',
            '"_hash_write_guard_top"',
            '"_ser_value_counter"',
            '"_ser_legacy_active"',
            '"_unser_legacy_active"',
            '"_ser_obj_count"',
            '"_unser_count"',
            '"_unser_active"',
        ),
    },
    "src/codegen/web/application/shutdown.rs": {
        "required": (
            "abi::emit_drain_static_owner(",
            "terminal_cleanup::emit_fixed_point_pass(",
            "scope.allow_collection(",
            "scope.suppress_collection(",
        ),
    },
    "src/codegen/web/application.rs": {
        "required": (
            "wire_reference_state::emit_clear_operation_state(",
            "symbol_owners::emit_publish_owner(",
            "symbol_owners::emit_drain_symbol_owner(",
        ),
        "production_forbidden": (
            '"_ser_value_counter"', '"_ser_legacy_active"',
            '"_unser_legacy_active"', '"_ser_obj_count"',
            '"_unser_count"', '"_unser_active"',
        ),
    },
    "src/codegen_support/runtime/emitters/managed.rs": {
        "required": ("arrays::emit_published_graph_destructors(",),
    },
    "src/codegen/lower_inst/externs.rs": {
        "required": (
            "symbol_owners::emit_publish_owner(",
            "add_dynamic_storage(",
        ),
    },
    "src/codegen/lower_inst/builtins/pcntl_handlers.rs": {
        "required": (
            "pcntl_handlers::emit_replace_record(",
            "pcntl_handlers::emit_retire_displaced(",
        ),
        "production_forbidden": ("displaced.emit_load(",),
    },
    "src/codegen_support/runtime/system/pcntl.rs": {
        "required": (
            "CallbackArguments::for_target(emitter).emit_call(",
            "pcntl_handlers::emit_dispatch_mask_address(",
            "pcntl_handlers::emit_load_field(",
            "pcntl_handlers::emit_take_record(",
            "pcntl_handlers::emit_retire_displaced(",
        ),
        "production_forbidden": (
            '"__rt_array_new"',
            "__rt_decref_any",
            "displaced.emit_load(",
            "emit_push_call_operand_owner(",
            "emit_pop_call_operand_owner(",
        ),
    },
    "src/codegen/lower_inst/builtins/system.rs": {
        "required": ('instruction("bl __rt_exception_cleanup_frames")', 'instruction("call __rt_exception_cleanup_frames")'),
    },
    "crates/elephc-magician/src/interpreter/builtins/core/runtime_introspection.rs": {
        "required": (
            "StagedRuntimeOwners",
            "retire_eval_owner_batch(",
            "finish_eval_owner_batch(",
        ),
    },
    "crates/elephc-magician/src/interpreter/builtins/time/aliases.rs": {
        "required": (
            "StagedRuntimeOwners::default()",
            "finish_staged_runtime_owners(&temps, result, values)",
            "StagedRuntimeOwners",
        ),
    },
    "crates/elephc-magician/src/stream_resources/curl.rs": {
        "required": (
            "RuntimeOwnerBatch", "multi.attached.into_owned()", "multi.attached.insert(",
            "ForeignHandleOwner::new(", ".native.retire()",
        ),
        "forbidden": ("curl_ffi::easy_free(", "curl_ffi::multi_free(", "curl_ffi::share_free("),
    },
    "crates/elephc-magician/src/stream_resources/owners.rs": {
        "required": ("RuntimeOwnerBatch",),
    },
    "crates/elephc-magician/src/ffi/context.rs": {
        "function_sequences": (
            ("eval_native_frame_called_class_override_inner", "BorrowedBytesOut::prepare(out_ptr, out_len)",
             "native_frame_called_class_override_bytes(", "output.publish(called_ptr, called_len)"),
        ),
        "required": (
            "RuntimeOwnerBatch",
            "runtime_opaque_owner::OpaqueOwner<ElephcEvalContext>",
            "runtime_opaque_owner::allocate(",
            "runtime_opaque_owner::publish(",
            "runtime_opaque_owner::reclaim(",
            'export_name = "__elephc_eval_context_drain_owners_v1"',
            "has_context_cell_owners",
            "resource_retirement::live_payloads(context)",
            "resource_retirement::has_live_cells(ctx)",
            "take_php_cell_owners(&live)",
        ),
        "production_forbidden": (
            "Box<ElephcEvalContext>", "Box::new(", "Box::into_raw(", "Box::from_raw(",
        ),
    },
    "crates/elephc-magician/src/context/global_registry.rs": {
        "required": (
            "WeakOpaqueOwners",
            ".register(context as usize)",
            ".unregister(context as usize)",
            ".snapshot()",
        ),
        "production_forbidden": (
            "RefCell<Vec<*mut ElephcEvalContext>>",
            ".push(context)",
            ".retain(|entry| *entry != context)",
        ),
    },
    "crates/elephc-magician/src/ffi/opcache_status.rs": {
        "required": ("BorrowedBytesSlot", ".replace("),
        "production_forbidden": (
            "RefCell<Vec<u8>>",
            "buffer.clear()",
            "buffer.extend_from_slice(",
        ),
    },
    "crates/elephc-magician/src/interpreter/bytecode/cache.rs": {
        "required": ("ScopedBorrowedBytes::new(", ".with_source(", ".copy_if_within("),
        "production_forbidden": ("BorrowedBytesKey", "CacheKeyGuard", "from_raw_parts", "unsafe"),
    },
    "crates/elephc-magician/src/ffi/mbstring_array_references.rs": {
        "required": (
            "ReleaseOrder::Reverse", "CleanupErrorPolicy::Ignore",
            "StagedRuntimeOwners",
            "with_runtime_owners(",
            ".release_with_policy(",
            "RuntimeOwnerOut::prepare(",
            "identity_out.publish(",
        ),
        "forbidden_regex": (r"\*identity\s*=",),
    },
    "crates/elephc-magician/src/interpreter/builtins/registry/callable.rs": {
        "required": ("finish_rooted_cleanup(",),
    },
    "crates/elephc-magician/src/interpreter/dynamic_functions/argument_owners.rs": {
        "required": (
            "finish_rooted_cleanup(",
            "RuntimeOwnerBatch",
            "Result<(Vec<EvaluatedCallArg>, RuntimeOwnerBatch), EvalStatus>",
            "retire_eval_owner_batch(",
            "with_mutable_runtime_owners",
            "Ok((evaluated_args, receiver_owners))",
            "owners.capture(",
        ),
        "forbidden": ("receiver_owners.transfer()",),
    },
    "src/codegen/eval_constructor_helpers.rs": {
        "required": (
            "TryRecord::ArmFrameAbove(",
            "TryRecord::Frame(",
            ".emit_install_message(",
            "throwable_storage::emit_store_code(",
            ".emit_install_previous(",
        ),
        "forbidden": ("TRY_HANDLER_JMP_BUF_OFFSET", "_exc_handler_top"),
        "production_forbidden": ("heap_kind::emit_compare_kind(",),
    },
    "src/codegen_support/runtime/memoir/resources.rs": {
        "required": (
            "resource_weak::emit_reuse_registered_cell(",
            "ResourceKind::HASH_CONTEXT",
            "ResourceKind::EVAL_INERT",
            "ResourceKind::CURL_SHARE",
        ),
        "forbidden": ("CELL_OFFSET", "__rt_incref", 'instruction("cmp x2, #2")'),
    },
    "src/ir/runtime_fn.rs": {
        "required": (
            "pub const fn resource_kind(self) -> elephc_memoir::ResourceKind",
            "ResourceKind::STREAM",
            "ResourceKind::POPEN",
            "ResourceKind::DIRECTORY",
        ),
        "forbidden": ("pub const fn stamp(self) -> u64",),
    },
    "src/codegen/lower_inst/builtins/io/boxing_helpers.rs": {
        "required": ("cleanup.resource_kind()", "emit_load_resource_kind("),
        "forbidden": ('instruction(&format!("mov x2, #{}", kind))',),
    },
    "src/codegen/lower_inst/builtins/io/filter_helpers.rs": {
        "required": ("ResourceKind::STREAM_FILTER", "emit_load_resource_kind("),
        "forbidden": ('instruction("mov x2, #9")', 'instruction("mov esi, 9")'),
    },
    "crates/elephc-magician/src/runtime_hooks/ops/lifecycle_scalars.rs": {
        "required": (
            "ResourceKind::STREAM_CONTEXT.abi_i64()",
            "ResourceKind::STREAM_FILTER.abi_i64()",
            "owns_inert_handle(value)",
            "resource_retirement::register(cell, self.context, value)",
            "resource_retirement::register(resource.borrowed(), self.context, value)",
            "RuntimeOwnerInOut::default()",
            "finish_native_throw_output(count, throwable)",
        ),
        "forbidden": ('Some("stream-context") => Some(10)',),
    },
    "crates/elephc-magician/src/interpreter/scope_cells.rs": {
        "required": (
            "RuntimeOwnerBatch",
            "RuntimeOwnerSlot::for_ownership(",
            "with_runtime_owners(&incoming",
            "finish_eval_owner_batch(",
            "retire_runtime_owner_batch(",
            "result_owner.publish(result)",
            ") -> elephc_memoir::runtime_owners::RuntimeOwnerBatch",
            "Ok(update(scope, name))",
            "coerce_owned_declared_scalar_local_contracts(scope,",
        ),
        "forbidden": ("RuntimeOwnerBatch::new(update(", "debug_assert!(result_owner.replace("),
    },
    "crates/elephc-magician/src/interpreter/generics/locals.rs": {
        "required": (
            "with_eval_cell_replacement(value,",
            "value = coerce_owned_declared_scalar_local(",
            "with_consumed_runtime_cell(",
        ),
        "forbidden": ("eval_release_value(context, values, source)",),
    },
    "crates/elephc-magician/src/interpreter/statements/property_write_receivers.rs": {
        "required": (
            "StagedRuntimeOwners", "with_runtime_owners(", ".release_with_policy(",
            "finish_runtime_result(", "produced.publish(", "produced.finish_optional(",
            "consume_eval_truthiness(exists, values)",
        ),
    },
    "crates/elephc-magician/src/interpreter/statements/closure_binding.rs": {
        "required": ("callable.transfer_to_closure(",),
        "forbidden": ("into_callable_transferring_receiver(",),
    },
    "crates/elephc-magician/src/interpreter/statements/property_dimension_writes.rs": {
        "required": ("StagedRuntimeOwners", "with_runtime_owners(", "take_at("),
    },
    "crates/elephc-magician/src/interpreter/statements/dimension_writes.rs": {
        "required": ("StagedRuntimeOwners", "with_runtime_owners(", "release_receivers("),
    },
    "crates/elephc-magician/src/interpreter/statements/property_dimension_unset.rs": {
        "required": (
            "StagedRuntimeOwners", "with_runtime_owners(", "release_receivers(",
            "with_replaced_runtime_cell(", "with_initialized_eval_cell(value,",
        ),
        "production_forbidden": ("normalized.map_or(Ok(())",),
    },
    "crates/elephc-magician/src/interpreter/expressions/owned.rs": {
        "required": (
            "StagedRuntimeOwners", "RuntimeOwnerSlot", "with_runtime_owners(",
            ".release_with_policy(", "with_eval_cell_replacement(object,", "copied.finish(staged,",
        ),
    },
    "crates/elephc-magician/src/interpreter/array_references.rs": {
        "required": ("StagedRuntimeOwners", "owners.stage("),
    },
    "crates/elephc-magician/src/interpreter/statements/instance_property_access.rs": {
        "required_before_each": (
            ("with_consumed_eval_cell(value,", "context.bind_dynamic_property_alias(identity,"),
            ("let array = eval_reference_target_value(array_target,", "finish_eval_argument_values(result, [array],"),
            ("let child = values.array_get(array, index)", "finish_eval_argument_values(child, [array],"),
        ),
        "required": (
            "finish_eval_argument_values(result, [index],",
            "Option<&StagedRuntimeOwners>", "with_magic_property_name(property_name,",
            "with_eval_cell_replacement(property,", "with_consumed_eval_cell(property,",
            "consume_eval_truthiness(result, values)",
        ),
    },
    "crates/elephc-magician/src/interpreter/constant_eval.rs": {
        "required": ("with_runtime_owners(&owner", "owner.finish(reported,"),
    },
    "crates/elephc-magician/src/interpreter/statements/static_property_access.rs": {
        "required_before_each": (
            ("with_consumed_eval_cell(value,", "context.bind_static_property_alias(&declaring_class,"),
        ),
        "required": ("Option<&StagedRuntimeOwners>",),
    },
    "crates/elephc-magician/src/interpreter/output_handlers.rs": {
        "required": ("StagedRuntimeOwners", "RuntimeOwnerBatch", "with_runtime_owners(", ".release_with_policy("),
    },
    "crates/elephc-magician/src/interpreter/runtime_ops/simplexml_properties.rs": {
        "required": ("StagedRuntimeOwners", "RuntimeOwnerSlot", "with_runtime_owners(", ".release_with_policy("),
    },
    "crates/elephc-magician/src/interpreter/statements/local_offset_writes.rs": {
        "required": ("StagedRuntimeOwners", "with_runtime_owners(", "release_receivers("),
    },
    "crates/elephc-magician/src/interpreter/statements/class_resolution.rs": {
        "required": (
            "StagedRuntimeOwners", "with_runtime_owners(", "release_receivers(",
            "with_initialized_dynamic_object(object,", "object.finish(initialized,",
            "with_consumed_eval_cell(value,",
        ),
    },
    "crates/elephc-magician/src/interpreter/builtins/registry/owned_arguments.rs": {
        "required": (
            "StagedRuntimeOwners", "with_runtime_owners(", "finish_eval_owner_batch(",
            "owners.take_ordered_then_remaining(",
        ),
        "production_forbidden": ("releases.append(owners.take_all())",),
    },
    "crates/elephc-magician/src/interpreter/builtins/registry/binding.rs": {
        "required": (
            "Option<&StagedRuntimeOwners>",
            "owners.stage(",
            "with_runtime_owners(&defaults",
            "with_runtime_owners(&bound",
        ),
    },
    "crates/elephc-magician/src/interpreter/dynamic_functions.rs": {
        "required": (
            "StagedRuntimeOwners",
            "RuntimeOwnerSlot",
            "with_mutable_runtime_owners",
            "owners.stage(",
            "owners.take_first(",
            "eval_owned_dynamic_class_name(",
            "with_runtime_owners(&(&receiver, &value)",
            "with_mutable_runtime_owners(&mut evaluated_args,",
            "arguments.drain(..).map(|argument| argument.value).filter(",
        ),
    },
    "crates/elephc-magician/src/interpreter/dynamic_functions/builtin_arguments.rs": {
        "required": ("StagedRuntimeOwners", "owners.stage("),
    },
    "crates/elephc-magician/src/interpreter/call_argument_owners.rs": {
        "required": (
            "StagedRuntimeOwners",
            "RuntimeOwnerSlot",
            "own_unpacked_call_argument_owners(&mut arguments, owners.take_all())",
            "release_eval_argument_owner(owner, context, *values)",
        ),
        "forbidden": ("owners.take_all().transfer()",),
    },
    "crates/elephc-memoir/src/runtime_owner_frame.rs": {
        "required": (
            "with_mutable_owner_frame", "visit_mutable::<T>", "retire_owner_batch",
            "RuntimeOwnerReplacement::new(source)", "owner.finish_optional(result,",
            "pub unsafe fn attach_object_children<", "crate::object_owners::replace(identity, staged.take_all())",
            "pub unsafe fn with_evaluated_runtime_operands<", "finish(state, result, operands)",
        ),
    },
    "crates/elephc-memoir/src/runtime_owners.rs": {
        "required": (
            "pub struct RuntimeOwnerBatch",
            "pub fn contains(&self, cell: &RuntimeCellHandle)",
            "pub fn take_at(&self, index: usize)",
            "pub fn pop(&mut self)",
            "pub fn pop_into(&mut self",
            "self.replacement.publish(replacement)",
            "pub struct RuntimeOwnerReplacement",
            "result.is_borrowed() && result == self.original.borrowed()",
            "self.replacement.finish_optional(operation.and(cleanup)",
            "pub struct RuntimeOwnerStack",
            "pub struct StagedRuntimeOwners",
            "pub const fn for_ownership(self, ownership: RuntimeCellOwnership)",
        ),
        "forbidden": ("debug_assert!(self.replacement.replace(",),
    },
    "crates/elephc-magician/src/runtime_hooks/owner_frames.rs": {
        "required": (
            "with_mutable_runtime_owners", "with_mutable_owner_frame(",
            "with_mutable_runtime_owners(scope, consume)", "retire_owner_batch(",
            "replace_runtime_cell(source, hooks,", "with_replaced_runtime_cell(value, values,",
        ),
        "production_forbidden": ("struct RuntimeScopeOwners",),
    },
    "crates/elephc-magician/src/interpreter/dynamic_functions/function_staging.rs": {
        "required": (
            "with_mutable_runtime_owners",
            "RuntimeOwnerBatch",
            "Scalar { tag: elephc_memoir::ValueTag }",
            "tag.abi_u64()",
            "InvokerSlot::stage_owned(",
            "InvokerMixedSlot::stage_owned(",
        ),
        "forbidden": ("Scalar { tag: u64 }",),
        "production_forbidden": ("let _ = values.release_raw_", "let _ = values.release(retained)"),
    },
    "crates/elephc-magician/src/interpreter/dynamic_functions/function_binding.rs": {
        "required": ("with_mutable_runtime_owners",),
    },
    "crates/elephc-magician/src/interpreter/dynamic_functions/method_binding.rs": {
        "required": (
            "with_mutable_runtime_owners",
            "with_runtime_owners(&args",
            "surplus.take_all()",
        ),
        "forbidden": ("surplus.take_all().transfer()",),
    },
    "crates/elephc-magician/src/interpreter/statements/native_argument_binding.rs": {
        "required": ("RuntimeOwnerBatch", "with_mutable_runtime_owners"),
    },
    "crates/elephc-magician/src/interpreter/statements/native_constructor_defaults.rs": {
        "required": ("StagedRuntimeOwners", "RuntimeOwnerSlot"),
    },
    "crates/elephc-magician/src/interpreter/expressions/evaluation.rs": {
        "required": (
            "RuntimeOwnerBatch",
            "RuntimeOwnerSlot",
            "eval_owned_dynamic_class_name(",
            "consume_eval_truthiness(matched, values)",
        ),
    },
    "crates/elephc-magician/src/interpreter/expressions/closures.rs": {
        "required": ("StagedRuntimeOwners", "finish_eval_owner_batch("),
    },
    "crates/elephc-magician/src/runtime_hooks/release.rs": {
        "function_sequences": (
            ("release_native_owner_batch_with_status", "RuntimeOwnerInOut::new(pending)",
             "thrown.record_caught(caught)", "thrown.finish()"),
            ("release_reference_pin", "RuntimeOwnerInOut::new(pending)",
             "thrown.record_caught(caught)", "thrown.finish()"),
        ),
        "required": (
            "release_native_owner_batch", "RuntimeOwnerBatch", "retire_runtime_owner_batch(",
            "RuntimeOwnerInOut::new(pending)", "thrown.record_caught(", "thrown.finish()",
        ),
        "forbidden": ("pending.map_or(std::ptr::null_mut()",),
    },
    "crates/elephc-magician/src/runtime_hooks/object_owners.rs": {
        "required": (
            "attach_object_children(",
            "host_owner_frame_hooks()",
            "ElephcRuntimeOps::release_owner_batch",
            "owner_layout::GC_RESOURCE_CELL_TAG",
            "resource_retirement::gc_child(identity & !tag, index)",
        ),
        "forbidden": (
            "retained.take_all().transfer()",
            "fn owned_children(",
            "object_owners::replace(",
        ),
    },
    "crates/elephc-memoir/src/object_owners.rs": {
        "required": (
            "Vec<RuntimeAddressOwner>",
            "retained: RuntimeOwnerBatch",
            "Result<Option<RuntimeOwnerBatch>, RuntimeOwnerBatch>",
            "Option<RuntimeCellHandle>",
        ),
        "forbidden": ("HashMap<u64, Vec<usize>>",),
    },
    "crates/elephc-magician/src/runtime_hooks/mod.rs": {
        "required": ("RuntimeOwnerSlot", "with_runtime_owners(&arg_array", "arg_array.complete_receiver_update("),
    },
    "crates/elephc-magician/src/runtime_hooks/ops.rs": {
        "required": (
            "RuntimeOwnerSlot", "with_runtime_owners(&arg_array", "arg_array.complete_receiver_update(",
            "with_runtime_abi_operands(", "RuntimeOwnerInOut::default()", "finish_runtime_result(",
        ),
        "production_forbidden": ("let mut result = std::ptr::null_mut()",),
    },
    "crates/elephc-magician/src/interpreter/builtins/collection_builder.rs": {
        "required": (
            "self.cell.complete_receiver_update(", "RuntimeOwnerSlot", "with_collection_cells(",
            "with_runtime_owners(&self.cell, || use_values(self.values))",
        ),
        "forbidden": ("fn values(&mut self)",),
    },
    **{
        f"crates/elephc-magician/src/interpreter/builtins/filesystem/{name}.rs": {
            "required": ("with_collection_result(",),
        }
        for name in ("fsockopen", "stream_select", "stream_socket_accept", "stream_socket_recvfrom")
    },
    "crates/elephc-magician/src/interpreter/builtins/registry/dynamic_mutation.rs": {
        "required": (
            "eval_fsockopen_and_write_outputs(", "eval_stream_select_evaluated_call(",
            "eval_stream_socket_accept_and_write_peer(", "eval_stream_socket_recvfrom_and_write_address(",
        ),
    },
    "crates/elephc-magician/src/interpreter/builtins/pcntl/signals.rs": {
        "required": ("pcntl_runtime::begin_handler_dispatch(", "dispatch_lease.finish("),
        "production_forbidden": ("struct EvalHandlerDispatchGuard",),
    },
    "crates/elephc-magician/src/runtime_hooks/ops/collection_calls.rs": {
        "required": (
            "detach_container_read_owner(value, self)",
            "RuntimeOwnerInOut::default()", "finish_native_throw_output(unset != 0, throwable)",
        ),
    },
    "crates/elephc-magician/src/interpreter/builtins/registry/callable/execution.rs": {
        "required": ("RuntimeOwnerBatch", "arguments.finish(", "result.publish(value)"),
    },
    "crates/elephc-magician/src/interpreter/pcntl_escape.rs": {
        "required": (
            "RuntimeOwnerBatch", "with_mutable_runtime_owners", "pending.pop_into(current)",
            "with_consumed_runtime_cell(key,", "nested.finish(read,",
        ),
        "forbidden": ("Vec<(RuntimeCellHandle, bool)>", "debug_assert!(current.replace(", "values.release(key)"),
    },
    "crates/elephc-magician/src/interpreter/bytecode/vm.rs": {
        "required": (
            "scopes: Vec<OpaqueOwner<ElephcEvalScope>>",
            "stack: RuntimeOwnerStack",
            "RuntimeOwnerStack::empty()",
            "impl RuntimeOwners for Vm",
            "with_mutable_runtime_owners",
            "with_consumed_eval_cell(condition,",
        ),
        "forbidden": ("stack: Vec<RuntimeCellHandle>", "Vec<Box<ElephcEvalScope>>"),
    },
    "crates/elephc-magician/src/interpreter/control.rs": {
        "required": (
            "impl RuntimeOwners for EvalControl",
            "impl RuntimeOwners for EvaluatedCallArg",
            "slot: PinnedInvokerSlot",
            "tag: ValueTag",
            "values: Vec<RuntimeOwnerSlot>",
        ),
        "forbidden": ("RawWord {\n        tag: u64", "Pin<Box<InvokerSlot>>"),
        "production_forbidden": ("values: Vec<RuntimeCellHandle>",),
    },
    "crates/elephc-magician/src/context/reference_metadata.rs": {
        "required": (
            "impl RuntimeOwners for EvalReferenceTarget",
            "surplus: RuntimeOwnerBatch",
            "surplus: RuntimeOwnerList::new(surplus)",
        ),
        "forbidden": ("surplus: Vec<RuntimeCellHandle>",),
    },
    "crates/elephc-magician/src/interpreter/return_values.rs": {
        "required": ("with_eval_cell_replacement(value,",),
        "forbidden": ("RuntimeOwnerReplacement",),
    },
    "crates/elephc-magician/src/interpreter/dynamic_functions/closure_execution.rs": {
        "required": ("with_runtime_scope_owners", "result.as_ref().ok()"),
    },
    "crates/elephc-magician/src/interpreter/statements/dynamic_method_execution.rs": {
        "required": (
            "with_runtime_scope_owners", "result.as_ref().ok()",
            "with_runtime_owners(&(&receiver, &owners)", "owners.release_with_policy(",
            "eval_dynamic_method_with_staged_values(", "finish_runtime_result(",
        ),
        "forbidden": ("let mut owners = Vec::",),
    },
    "crates/elephc-magician/src/interpreter/statements/native_method_execution.rs": {
        "required": ("finish_runtime_result(", "ResultErrorPrecedence::Operation"),
        "required_regex": (
            r"with_mutable_runtime_owners\(&mut bound_args, \|bound_args\| \{\s*"
            r"let result = \(\|\| \{\s*normalize_tokenizer_native_arguments\(",
        ),
    },
    "crates/elephc-magician/src/interpreter/builtins/tokenizer/arguments.rs": {
        "required": (
            "replace_published_runtime_cell(&mut code.value,",
            "replace_published_runtime_cell(&mut flags.value,",
            "with_consumed_runtime_cell(",
        ),
        "forbidden": ("std::mem::replace(",),
    },
    "crates/elephc-magician/src/interpreter/builtins/scalars/common.rs": {
        "required": ("bytes, [integer], CleanupErrorPolicy::First, values, RuntimeValueOps::release,",),
    },
    "crates/elephc-magician/src/interpreter/statements/native_property_access.rs": {
        "required": ("with_consumed_eval_cell(name, context, values,",),
    },
    "crates/elephc-magician/src/interpreter/builtins/core/call_user_func.rs": {
        "required": (
            "with_eval_callback_operand(", "with_eval_operand_iter(",
            "callback.borrowed()", "callback.take_optional()",
        ),
        "production_forbidden": ("let mut operands = vec!",),
    },
    "crates/elephc-magician/src/interpreter/builtins/core/call_user_func_array.rs": {
        "required": ("with_eval_callback_operand(", "callback.borrowed()"),
        "production_forbidden": ("RuntimeOwnerSlot::new(",),
    },
    "crates/elephc-magician/src/interpreter/builtins/raw_memory/buffer_free.rs": {
        "required": ("RuntimeOwnerSlot", "finish_eval_argument_values("),
    },
    "crates/elephc-magician/src/interpreter/statements/loop_statements.rs": {
        "required": (
            "RuntimeOwnerSlot",
            "finish_runtime_result(",
            "release_staged_cells(",
            "retire_replaced_scope_cells(",
            "consume_eval_truthiness(",
            "bind_foreach_item(",
            "[&key, &value].into_iter().map(RuntimeOwnerSlot::take)",
        ),
    },
    "crates/elephc-magician/src/interpreter/include_exec.rs": {
        "required": ("with_consumed_eval_cell(source,", "with_consumed_eval_cell(path,"),
        "forbidden": ("RuntimeOwnerSlot", "eval_release_value("),
    },
    "crates/elephc-magician/src/interpreter/expressions/control_operators.rs": {
        "required": ("finish_runtime_result(", "with_runtime_owners(&thrown"),
    },
    "crates/elephc-magician/src/interpreter/statements/property_dimension_guards.rs": {
        "required": ("RuntimeOwnerSlot", "with_runtime_owners(&current", "with_initialized_eval_cell(current,"),
    },
    "crates/elephc-magician/src/interpreter/statements/constant_evaluation.rs": {
        "required": ("RuntimeOwnerSlot", "consume_eval_truthiness(equal, values)", "with_runtime_owners(&value"),
    },
    "crates/elephc-magician/src/interpreter/statements/scalar_offsets.rs": {
        "required": ("with_consumed_eval_cell(string_value,", "with_consumed_runtime_cell(integer,"),
        "production_forbidden": ("values.release(integer)", "eval_release_value(context, values, string_value)"),
    },
    "crates/elephc-magician/src/interpreter/statements/native_static_dispatch.rs": {
        "required": ("RuntimeOwnerSlot", "with_runtime_owners(&(&case, &equal)"),
    },
    "crates/elephc-magician/src/interpreter/builtins/array/sort.rs": {
        "required": ("RuntimeOwnerSlot", "with_runtime_owners(&result"),
    },
    "crates/elephc-magician/src/interpreter/builtins/math/round.rs": {
        "required": (
            "StagedRuntimeOwners",
            "finish_staged_runtime_owners(&owners",
            "owners.stage(eval_expr(",
        ),
    },
    "crates/elephc-magician/src/interpreter/builtins/array/count.rs": {
        "required": ("stage_collection_entry", "with_collection_cells"),
    },
    "crates/elephc-magician/src/interpreter/builtins/array/iterator_apply.rs": {
        "required": (
            "with_eval_operands", "with_consumed_eval_cell(iterator,",
            "with_consumed_eval_cell(value,",
        ),
    },
    "crates/elephc-magician/src/interpreter/builtins/array/array_map.rs": {
        "required": ("with_eval_operands(&args,", "EvalArrayBuilder"),
        "forbidden": ("eval_expr(callback,", "evaluated_arrays.push(eval_expr("),
    },
    "crates/elephc-magician/src/interpreter/builtins/class_metadata.rs": {
        "required": ("with_collection_cells", "owners.stage(values.array_get(", "with_consumed_runtime_cell("),
    },
    "crates/elephc-magician/src/interpreter/builtins/core/object_inventory.rs": {
        "required": ("with_collection_cells", "owners.stage(values.reflection_property_names("),
    },
    "crates/elephc-magician/src/interpreter/builtins/symbols/is_a.rs": {
        "required": ("with_collection_cells", "owners.stage(values.array_get(", "with_consumed_runtime_cell("),
    },
    "crates/elephc-magician/src/interpreter/builtins/symbols/get_object_vars.rs": {
        "required": ("with_collection_cells", "result.with_values("),
    },
    "crates/elephc-magician/src/interpreter/reflection/member_construction.rs": {
        "required": ("with_collection_cells", "owners.stage(values.object_property_iter_key("),
    },
    "crates/elephc-magician/src/interpreter/statements/array_append.rs": {
        "required": ("with_collection_cells", "with_collection_result"),
    },
    "crates/elephc-magician/src/interpreter/statements/callable_objects.rs": {
        "required": ("EvalArrayBuilder", "RuntimeOwnerSlot"),
    },
    "crates/elephc-magician/src/interpreter/runtime_ops/object_operators.rs": {
        "required": ("StagedRuntimeOwners", "RuntimeOwnerSlot", "owners.finish(", "with_consumed_runtime_cell("),
    },
    "crates/elephc-magician/src/interpreter/generics/types.rs": {
        "required": ("with_collection_cells", "owners.stage(values.array_iter_value("),
    },
    "crates/elephc-magician/src/interpreter/builtins/json/json_decode.rs": {
        "required": (
            "with_collection_cells", "with_collection_result", "with_eval_operands(&args,",
            "eval_json_decode_assoc_bytes(", "eval_json_decode_bytes(",
        ),
        "forbidden": ("let json = eval_expr(",),
    },
    "crates/elephc-magician/src/interpreter/builtins/filesystem/fscanf.rs": {
        "required": ("with_eval_operands(&args,", "eval_sscanf_bytes_result(&line,"),
        "forbidden": ("values.string_bytes_value(&line)",),
    },
    "crates/elephc-magician/src/interpreter/builtins/formatting/sscanf.rs": {
        "required": ("with_eval_operands(&args,", "eval_sscanf_matches(input,"),
        "forbidden": ("let input = eval_expr(",),
    },
    "crates/elephc-magician/src/interpreter/builtins/string/openssl_encrypt.rs": {
        "required": ("with_eval_cell_replacement(result,", "eval_write_direct_ref_target("),
    },
    "crates/elephc-magician/src/interpreter/builtins/tokenizer/location.rs": {
        "required": ("with_runtime_owners(&exception,", "exception.finish(constructed,"),
    },
    "crates/elephc-magician/src/ffi/execute.rs": {
        "required": ("RuntimeOwnerSlot", "with_runtime_scope_owners"),
    },
    "crates/elephc-magician/src/interpreter/statements/reflection_instantiation.rs": {
        "required": (
            "with_collection_cells", "with_initialized_eval_cell(", "with_collection_call(",
            "owners.stage(eval_reflection_attribute_arg_value(", "object.publish(values.new_object(",
        ),
    },
    "crates/elephc-magician/src/interpreter/operands.rs": {
        "required": (
            "StagedRuntimeOwners",
            "RuntimeOwnerSlot",
            "owners.finish(",
            "finish_eval_owner_batch(",
            "with_evaluated_runtime_operands(",
            "with_runtime_operand_owners(",
            "ReleaseOrder::Reverse",
            "context.resource_context_mut(id)",
            "with_consumed_runtime_cell(value, &mut (context, values)",
            "with_consumed_runtime_cell(value, values, |values, value| Ok(read(values, value))",
            "initialize(owner.borrowed(), context, values)",
            "owner.finish(initialized, |cell| eval_release_value(",
            "with_replaced_runtime_cell(",
        ),
        "forbidden": (
            "receiver_owners.into_iter().map(RuntimeOwnerSlot::new)",
            "receiver_owners.iter().map(RuntimeOwnerSlot::take)",
            "const INLINE_OPERANDS",
            "fn eval_operand_prefix<",
        ),
    },
    "crates/elephc-magician/src/interpreter/builtins/core/native_debug.rs": {
        "required": (
            "StagedRuntimeOwners", "with_runtime_owners(&owners", "values.echo_bytes(",
            "with_eval_cell_replacement(info,", "with_eval_cell_replacement(class,",
            "with_consumed_eval_cell(hash,",
        ),
    },
    "crates/elephc-magician/src/interpreter/builtins/core/print_r.rs": {
        "required": ("values.echo_bytes(", "StagedRuntimeOwners"),
        "production_forbidden": ("values.echo(output)",),
    },
    "crates/elephc-magician/src/interpreter/builtins/core/var_dump.rs": {
        "required": ("values.echo_bytes(", "with_collection_cells(values,", "owners.stage(values.cast_int(value)?)"),
        "production_forbidden": ("values.echo(output)",),
    },
    **{
        f"crates/elephc-magician/src/interpreter/builtins/{name}.rs": {
            "required": ("values.echo_bytes(",),
            "production_forbidden": ("values.echo(output)", "values.echo(cell)"),
        }
        for name in (
            "core/ob_start", "filesystem/fpassthru", "filesystem/readfile",
            "formatting/printf", "formatting/vprintf",
            "network_env/exec", "network_env/phpinfo",
        )
    },
    "crates/elephc-magician/src/interpreter/runtime_ops.rs": {
        "required": ("with_consumed_runtime_cell(", "fn echo_bytes("),
    },
    "crates/elephc-magician/src/interpreter/statements/property_update_expressions.rs": {
        "required": (
            "with_runtime_owners(&current", "with_runtime_owners(&source", "finish_runtime_result(",
            "eval_owned_property_update(",
        ),
    },
    "crates/elephc-magician/src/interpreter/builtins/symbols/function_exists.rs": {
        "required": ("RuntimeOwnerSlot", "with_runtime_owners(&(&value, &result)"),
    },
    "crates/elephc-magician/src/interpreter/builtins/symbols/isset.rs": {
        "required": ("RuntimeOwnerSlot", "with_runtime_owners(&result"),
    },
    "crates/elephc-magician/src/interpreter/builtins/symbols/empty.rs": {
        "required": ("RuntimeOwnerSlot", "with_runtime_owners(&value"),
    },
    "crates/elephc-magician/src/interpreter/builtins/symbols/empty/nullsafe.rs": {
        "required": (
            "with_consumed_eval_cell(object,", "with_consumed_eval_cell(index,",
            "with_eval_cell_replacement(object,", "with_eval_cell_replacement(index,",
        ),
        "forbidden": ("release_expr_result(", "finish_eval_argument_values("),
    },
    "crates/elephc-magician/src/interpreter/statements/pgsql_hydration.rs": {
        "required": ("with_eval_cell_replacement(row,", "with_initialized_dynamic_object(object,"),
        "forbidden": ("finish_eval_argument_values(result, [row]",),
    },
    "crates/elephc-magician/src/interpreter/statements/property_dispatch.rs": {
        "required": ("eval_owned_dynamic_class_name(",),
    },
    "crates/elephc-magician/src/interpreter/statements/array_updates.rs": {
        "required": (
            "eval_owned_dynamic_class_name(",
            "with_runtime_owners(&owner",
            "values.release(owner.take())",
            "result, ResultErrorPrecedence::Operation, values,",
            "result.update(|values, owners, _|",
            "result.publish(rebuilt)",
        ),
    },
    "crates/elephc-magician/src/interpreter/statements/const_declarations.rs": {
        "required": ("RuntimeOwnerSlot", "with_runtime_owners(&value"),
    },
    "crates/elephc-magician/src/interpreter/statements/dispatch.rs": {
        "required": ("RuntimeOwnerSlot", "with_runtime_owners(&(&current, &value)"),
    },
    "crates/elephc-magician/src/interpreter/statements/core_attributes.rs": {
        "required": ("RuntimeOwnerSlot", "with_runtime_owners(&result"),
    },
    "crates/elephc-magician/src/interpreter/reflection/owner_materialization.rs": {
        "required": (
            "StagedRuntimeOwners::default()",
            "temporaries.release(",
            "temporaries.complete(",
            "RuntimeOwnerSlot",
            "with_runtime_owners(&closure",
            "with_eval_value_lease",
            "with_initialized_eval_cell(object?",
            "with_initialized_eval_cell(object, context, values,",
            "with_consumed_runtime_cell(null, &mut (context, values)",
        ),
        "forbidden": ("let _ = eval_release_value(context, values, object)",),
    },
    "crates/elephc-magician/src/interpreter/reflection/function_construction.rs": {
        "required": ("with_initialized_eval_cell(object, context, values,",),
        "forbidden": ("let _ = eval_release_value(context, values, object)",),
    },
    "crates/elephc-magician/src/interpreter/statements/reference_writeback.rs": {
        "required": (
            "read_word_at(slot)",
            "write_word_at(slot, word)",
            "replace_word_at(slot, retained)",
            "read_pointer_at(slot)",
            "replace_pointer_at(slot, retained.as_ptr())",
            "eval_release_value(context, values, replaced)",
            "with_consumed_eval_cell(value,",
        ),
        "forbidden": (
            "slot as *const u64",
            "slot as *mut u64",
            "slot as *const *mut crate::value::RuntimeCell",
            "slot as *mut *mut crate::value::RuntimeCell",
        ),
    },
    "crates/elephc-magician/src/interpreter/expressions/calls/first_class.rs": {
        "required": ("eval_owned_dynamic_class_name(",),
    },
    "src/codegen/eval_static_property_helpers.rs": {
        "required": ("symbol_owners::emit_replace_result_owner(",),
    },
    "src/codegen_support/runtime/strings/bin2hex_len.rs": {
        "required": ("memory::emit_branch_if_size_exceeds_heap(",),
        "forbidden": ("_heap_max",),
    },
    "src/codegen_support/runtime/strings/chunk_split_len.rs": {
        "required": ("memory::emit_branch_if_size_exceeds_heap(",),
        "forbidden": ("_heap_max",),
    },
    "src/codegen_support/runtime/exceptions/protected.rs": {
        "required": (
            "ProtectedCallbackFrame::emit_enter(",
            "ProtectedCallbackFrame::emit_jump_buffer_argument(",
            "ProtectedCallbackFrame::emit_leave(",
        ),
        "forbidden": ("_gc_release_suppressed",),
    },
    "src/codegen_support/runtime/objects/dump_dynamic_props.rs": {
        "required": ("values::object_storage::emit_load_trailing_word(",),
    },
    "src/codegen_support/runtime/eval_bridge/aarch64_arrays.rs": {
        "required": ("values::object_storage::emit_load_trailing_word(",),
    },
    "src/codegen_support/runtime/eval_bridge/x86_64_arrays.rs": {
        "required": ("values::object_storage::emit_load_trailing_word(",),
    },
    "src/codegen/lower_inst/arrays.rs": {
        "required": (
            "hash_layout::emit_value_address_from_entry(",
            "packed_slots::emit_load_length(",
            "layout::emit_load_mixed_tag(",
            "layout::emit_load_mixed_low(",
            "packed_marker_writeback::emit_write(",
        ),
        "forbidden": (
            "add x0, x4, #24",
            "lea rdi, [r8 + 24]",
            "abi::emit_load_from_address(ctx.emitter, len_reg, array_reg, 0)",
            'format!("mov {}, QWORD PTR [{} - 8]", len_reg, array_reg)',
        ),
    },
    "src/codegen/lower_inst/iterators.rs": {
        "required": ("packed_slots::emit_load_length(", "IteratorField"),
        "forbidden": (
            "abi::emit_load_from_address(ctx.emitter, len_reg, array_reg, 0)",
            "_OFFSET_DELTA",
        ),
    },
    "src/codegen/lower_inst/callables.rs": {
        "required": (
            "MixedSelectorField",
            "MixedSelectorStorage",
            "MixedValueField",
            "MixedValueStorage",
            "StringSelectorField",
            "StringSelectorStorage",
        ),
        "forbidden": (
            "MIXED_VALUE_PAYLOAD_OFFSET",
            "MIXED_METHOD_TAG_OFFSET",
            "MIXED_METHOD_PAYLOAD_OFFSET",
            "MIXED_RECEIVER_TAG_OFFSET",
            "MIXED_RECEIVER_PAYLOAD_OFFSET",
            "STRING_METHOD_OFFSET",
            "STRING_CLASS_OFFSET",
        ),
    },
    "src/codegen_support/runtime/zval/zval_unpack_array.rs": {
        "required": ("HeaderField::NextIndex", "emit_store_header_field("),
        "forbidden": ("NEXT_INDEX_OFFSET",),
    },
    "src/codegen/lower_inst/builtins/strings/mbstring.rs": {
        "required": (
            "packed_slots::emit_load_length(",
            "packed_slots::emit_load_packed_word(",
        ),
        "forbidden": ("24 + index * 8",),
    },
    "src/codegen/lower_inst/builtins/arrays/values.rs": {
        "required": (
            "Option<elephc_memoir::ValueTag>",
            "packed_slots::emit_append_string_value_aarch64(",
            "packed_slots::emit_append_word_value_aarch64(",
            "packed_slots::emit_append_string_value_x86_64(",
            "packed_slots::emit_append_word_value_x86_64(",
            "owned_handoff::emit_stage_array_string_result(",
        ),
        "forbidden": (
            "fn converted_scalar_tag(target: &PhpType) -> Option<u8>",
            'emit_append_string_value_aarch64(ctx,',
            'emit_append_word_value_aarch64(ctx,',
            'emit_append_string_value_x86_64(ctx,',
            'emit_append_word_value_x86_64(ctx,',
        ),
    },
    "src/codegen/lower_inst/runtime_calls.rs": {
        "required": ("hash_layout::emit_value_address_from_entry(",),
        "forbidden": ("add x0, x4, #24", "lea rdi, [r8 + 24]"),
    },
    "src/codegen_support/runtime/strings/mbstring/capture_hash.rs": {
        "required": ("hash_write_guard::emit_pinned_entry_store(",),
        "production_forbidden": (
            "__rt_hash_pin", "__rt_hash_unpin", "__rt_hash_write_guard_claim",
            "__rt_hash_grow_owned", "__rt_hash_insert_owned", "hash_layout::emit_",
        ),
    },
    "src/codegen_support/runtime/strings/mbstring/query_enter.rs": {
        "required": ("hash_write_guard::emit_open_nested_cursor(",),
        "production_forbidden": ("__rt_hash_pin", "__rt_hash_unpin", "emit_load_owner_count",
                                 "fn select_existing("),
    },
    "src/codegen_support/runtime/strings/mbstring/query_register/storage.rs": {
        "required": ("hash_write_guard::emit_pin_and_publish_cursor(",
                     "hash_write_guard::emit_release_cursor("),
        "production_forbidden": ("__rt_hash_pin", "__rt_hash_unpin"),
    },
    "src/codegen_support/runtime/strings/mbstring/array.rs": {
        "required": ("packed_mixed_prefix::emit_from_length_prefixed_bytes(",),
        "production_forbidden": ("__rt_array_new", "__rt_decref_any", "emit_append_from_stack("),
    },
    "src/codegen_support/runtime/strings/str_offset_set.rs": {
        "required": ("guarded_snapshot::emit_publish_and_retire(",),
        "production_forbidden": ('"__rt_heap_free_safe"', '"__rt_concat_publish"'),
    },
    "src/codegen_support/runtime/strings/strip_tags/aarch64.rs": {
        "required": ("concat_scratch::emit_abandon_counted_reservation(",
                     "concat_scratch::emit_publish_owned_reservation("),
        "production_forbidden": ('"__rt_heap_free_safe"', 'instruction("bl __rt_concat_publish")'),
    },
    "src/codegen_support/runtime/strings/strip_tags/x86_64.rs": {
        "required": ("concat_scratch::emit_abandon_counted_reservation(",
                     "concat_scratch::emit_publish_owned_reservation("),
        "production_forbidden": ('"__rt_heap_free_safe"', 'instruction("call __rt_concat_publish")'),
    },
    "src/codegen_support/runtime/arrays/array_internal_pointer.rs": {
        "required": (
            "hash_layout::emit_entry_key(",
            "hash_layout::emit_entry_value(",
        ),
        "forbidden": ("[x10, #16]", "[x10, #24]", "[r10 + 16]", "[r10 + 24]"),
    },
    "src/codegen_support/runtime/arrays/array_pad.rs": {
        "required": (
            "array_pad_owners::emit_finish(",
            "hash_layout::emit_load_header_field(",
            "hash_layout::emit_entry_address_from_storage(",
            "hash_layout::emit_load_entry_field(",
            "packed_slots::emit_store_indexed_word(",
            "packed_slots::emit_publish_length(",
        ),
        "forbidden": (
            "[r10 + 40]", "[r10 + 24]", "[rax + 24]", "[rax + 56]",
            "[x10, #40]", "[x10, #24]", "[x14, #24]", "[x14, #56]",
            'instruction("shl rax, 6")', "lsl #6",
        ),
    },
    "src/codegen_support/runtime/arrays/array_walk.rs": {
        "required": (
            "packed_slots::emit_load_length(",
            "packed_slots::emit_load_indexed_word(",
        ),
        "forbidden": (
            "emit_packed_payload_aarch64(",
            "[x1, x20, lsl #3]",
            "[r10 + r13 * 8 + 24]",
        ),
    },
    "src/codegen_support/runtime/arrays/hash_sort.rs": {
        "required": (
            "layout::emit_branch_if_null_container(",
            "hash_layout::emit_load_header_field(",
            "native_words::emit_allocate_frame_vector(",
            "native_words::emit_release_frame_vector(",
            "emit_take_to_frame(",
            "emit_restore_from_frame(",
            "emit_chain_frame_pending(",
            "sort_frame::emit_initialize_keys(",
            "sort_frame::emit_pass_keys_to_engine(",
            "sort_frame::emit_restore_key_address(",
            "sort_frame::emit_retire_interrupted_keys(",
        ),
        "forbidden": (
            "NULL_SENTINEL", "QWORD PTR [rdi]", "ldr x0, [x0]",
            'bl_c("malloc")', 'bl_c("free")',
            "USER_BOXES", "USER_SAVED_BOX_REG", "boxed_keys_reg(",
        ),
        "production_forbidden": ('"__rt_decref_mixed"',),
    },
    "src/codegen_support/runtime/arrays/hash_sort/aarch64.rs": {
        "required": (
            "hash_layout::emit_load_entry_field(",
            "hash_layout::emit_store_entry_field(",
            "hash_layout::emit_load_header_field(",
            "hash_layout::emit_store_header_field(",
            "sort_frame::emit_with_boxed_keys(",
        ),
        "forbidden": ("[x0, #8]", "[x1, #8]", "[x0, #24]", "[x1, #24]"),
        "production_forbidden": ("emit_box_entry_key", "[x21, #8]", "bl __rt_decref_mixed"),
    },
    "src/codegen_support/runtime/arrays/hash_sort/x86_64.rs": {
        "required": (
            "hash_layout::emit_load_entry_field(",
            "hash_layout::emit_store_entry_field(",
            "hash_layout::emit_load_header_field(",
            "hash_layout::emit_store_header_field(",
            "sort_frame::emit_save_engine_key_address(",
            "sort_frame::emit_forward_engine_key_address(",
            "sort_frame::emit_with_boxed_keys(",
        ),
        "forbidden": (
            "[rdi + 8]", "[rsi + 8]", "[rdi + 24]", "[rsi + 24]",
        ),
        "production_forbidden": ("emit_box_entry_key", "[rbp - 120]", "call __rt_decref_mixed"),
    },
    "src/codegen_support/runtime/strings/escapeshell.rs": {
        "required": (
            "concat_scratch::emit_reserve(",
            "concat_scratch::emit_publish_reservation(",
            "concat_scratch::emit_abandon_reservation(",
        ),
        "production_forbidden": (
            '"__rt_concat_reserve"', '"__rt_concat_publish"', '"__rt_heap_free_safe"',
            "bl __rt_concat_reserve", "call __rt_concat_reserve",
            "bl __rt_concat_publish", "call __rt_concat_publish",
            "bl __rt_heap_free_safe", "call __rt_heap_free_safe",
        ),
    },
    "src/codegen_support/runtime/system/preg_match_all_capture_window.rs": {
        "required": (
            "native_words::emit_release_stack_vector(",
            "offset_pairs::emit_branch_if_indexed_start_nonnegative(",
            "offset_pairs::emit_scale_index(",
            "emit_allocate_capture_array(", "emit_release_capture_row(",
        ),
        "forbidden": ('bl_c("free")', "__rt_array_new", "__rt_decref_array"),
    },
    "src/codegen_support/runtime/system/preg_match_all_capture.rs": {
        "required": (
            "native_words::emit_pack_array_owners(", "native_words::emit_close_and_release_stack_vector(",
            "offset_pairs::Field::Start.emit_store(", "offset_pairs::Field::End.emit_load(",
            "offset_pairs::emit_scale_index(", "emit_allocate_capture_array(",
            "emit_publish_initial_capture_row(", "CaptureRowOwner::Indexed", ".emit_append_and_retire(",
            "emit_box_owned_capture_row(", "emit_release_capture_row(",
        ),
        "forbidden": ('"__rt_pma_cap_finish_loop', '"__rt_pma_cap_finish_free'),
        "production_forbidden": ("__rt_array_new", "__rt_array_push_refcounted", "__rt_decref_mixed", "__rt_decref_array"),
    },
    "crates/elephc-memoir/src/hash_may_have_cyclic_values.rs": {
        "required": (
            "hash_layout::emit_load_header_field(",
            "hash_layout::emit_load_entry_field(",
        ),
        "forbidden": ("[rax + 8]", "[x0, #8]", "[r12 + 40]", "[x12, #40]"),
    },
    "src/codegen_support/runtime/arrays/array_diff_key.rs": {
        "required": ("emit_insert_key_selection(",),
        "production_forbidden": ('instruction("bl __rt_incref"', 'instruction("call __rt_incref"'),
    },
    "src/codegen_support/runtime/arrays/array_intersect_key.rs": {
        "required": ("emit_insert_key_selection(",),
        "production_forbidden": ('instruction("bl __rt_incref"', 'instruction("call __rt_incref"'),
    },
    "src/codegen_support/runtime/arrays/array_chunk_refcounted.rs": {
        "required": ("packed_slots::emit_append_borrowed_word_aarch64(",),
        "production_forbidden": ('instruction("bl __rt_incref"', 'instruction("call __rt_incref"'),
    },
    "src/codegen_support/runtime/arrays/array_column_ref.rs": {
        "required": ("packed_slots::emit_append_refcounted_lookup_value(",),
        "production_forbidden": ('instruction("bl __rt_incref"', 'instruction("call __rt_incref"'),
    },
    "src/codegen_support/runtime/arrays/array_merge_refcounted.rs": {
        "required": ("packed_slots::emit_append_refcounted_frame_word_x86_64(",),
        "production_forbidden": ('instruction("bl __rt_incref"', 'instruction("call __rt_incref"'),
    },
    "src/codegen_support/runtime/arrays/array_combine_refcounted.rs": {
        "required": ("incref::emit_stage_retained_pointer(",),
        "production_forbidden": ('instruction("bl __rt_incref"', 'instruction("call __rt_incref"'),
    },
    "src/codegen_support/runtime/arrays/array_to_hash_unique.rs": {
        "required": (
            "incref::emit_retain_staged_pointer(",
            "hash_payload::emit_persist_indexed_string_from_saved_entry(",
        ),
        "production_forbidden": (
            'instruction("bl __rt_incref"', 'instruction("call __rt_incref"',
            'instruction("bl __rt_str_persist"', 'instruction("call __rt_str_persist"',
        ),
    },
    "src/codegen_support/runtime/arrays/mixed_cast_string.rs": {
        "required": (
            "owned_handoff::emit_persist_unboxed_string(",
            "return_ownership::emit_php_return_status(",
        ),
        "production_forbidden": (
            'instruction("bl __rt_str_persist"', 'instruction("call __rt_str_persist"',
            'instruction("mov x15, xzr"', 'instruction("mov x15, #1"',
            'instruction("xor r11d, r11d"', 'instruction("mov r11d, 1"',
        ),
    },
    "crates/elephc-memoir/src/values/hash_payload.rs": {
        "required": ("pub fn emit_acquire_for_insert(", "self.emit_clone_reference_for_insert("),
        "function_sequences": (
            ("emit_clone_reference_for_insert", "emit_clone_staged_reference(", "if self.reload_later",
             "frame_owners::emit_store_runtime_slot("),
            ("emit_acquire_for_insert", "ValueTag::REFERENCE_CELL", "branch_equal(emitter, &reference);",
             "emit_classify_for_copy(", "self.emit_clone_reference_for_insert("),
        ),
    },
    "src/codegen_support/runtime/arrays/hash_slice.rs": {
        "function_sequences": (
            ("emit_hash_slice", "HashPayloadSlots { low: 24, reload_later: false }.emit_acquire_for_insert("),
            ("emit_hash_slice_linux_x86_64", "HashPayloadSlots { low: 40, reload_later: false }.emit_acquire_for_insert("),
        ),
        "required": ("incref::emit_retain_staged_pointer(", ".emit_acquire_for_insert("),
        "production_forbidden": ("__rt_reference_cell_clone", 'instruction("bl __rt_incref"', 'instruction("call __rt_incref"'),
    },
    "src/codegen_support/runtime/arrays/mixed_cast_array.rs": {
        "required": (
            "mixed_boxing::emit_box_then_retire_frame_container(",
            "incref::emit_retain_staged_pointer(",
        ),
        "production_forbidden": ('instruction("bl __rt_incref"', 'instruction("call __rt_incref"'),
    },
    "src/codegen_support/runtime/arrays/mixed_operator_binops.rs": {
        "required": (
            "mixed_array_union::emit_finish(",
            "mixed_array_union::emit_widen(",
            "throwable_storage::emit_publish_string_throwable(",
        ),
    },
    "src/codegen_support/runtime/arrays/hash_flip.rs": {
        "required": (
            "emit_persist_string_for_insert(",
        ),
    },
    "src/codegen_support/runtime/arrays/hash_map.rs": {
        "required": (
            "emit_persist_string_for_insert(",
        ),
    },
    "src/codegen_support/runtime/arrays/hash_to_hash_unique.rs": {
        "required": (
            "frame_owners::emit_retire_runtime_slot(",
        ),
    },
    "src/codegen_support/runtime/arrays/hash_spread.rs": {
        "function_sequences": (
            ("emit_hash_spread", "HashPayloadSlots { low: 48, reload_later: true }.emit_acquire_for_insert("),
            ("emit_hash_spread_linux_x86_64", "HashPayloadSlots { low: 56, reload_later: true }.emit_acquire_for_insert("),
        ),
        "required": (
            "hash_layout::emit_load_header_field(",
            "hash_layout::emit_load_entry_field(",
            ".emit_acquire_for_insert(",
        ),
        "production_forbidden": ("__rt_reference_cell_clone",),
        "forbidden": ("[x0, #8]", "[x10, #16]", "[r10 + 8]", "[rcx + 16]"),
    },
    "src/codegen_support/runtime/arrays/hash_chunk.rs": {
        "required": ("emit_acquire_staged_reference_aware_value(emitter,",),
        "production_forbidden": ("__rt_reference_cell_clone", "__rt_incref"),
    },
    "src/codegen_support/runtime/arrays/array_hash_union.rs": {
        "required": ("hash_payload::emit_classify_for_copy(",),
        "forbidden": ("emit_compare_array_value_type_range(",),
    },
    "src/codegen_support/runtime/arrays/hash_array_union.rs": {
        "required": ("hash_payload::emit_classify_for_copy(",),
        "forbidden": ("emit_compare_array_value_type_range(",),
    },
    "src/codegen_support/runtime/arrays/array_union.rs": {
        "required": ("hash_payload::emit_classify_for_copy(",),
        "forbidden": (
            "emit_compare_array_value_type_range(",
            "emit_compare_value_tag(emitter",
        ),
    },
    "src/codegen_support/runtime/arrays/array_take_boxed.rs": {
        "required": (
            "hash_layout::emit_load_header_field(",
            "hash_layout::emit_entry_value(",
            "boxed_array::emit_take_entry_to_frame(",
            "boxed_array::emit_take_entry_to_out_slot(",
        ),
        "forbidden": (
            "QWORD PTR [rax], 0",
            "QWORD PTR [rdi], 0",
            "boxed_array::emit_acquire_entry_result(",
        ),
    },
    "src/codegen_support/runtime/arrays/array_reverse_boxed.rs": {
        "required": (
            "mixed_boxing::emit_acquire_prepared(",
            "reference_cells::emit_clone_owner(",
            "container_header::emit_load_count(",
            "hash_layout::emit_order_edge(",
        ),
        "production_forbidden": ("__rt_reference_cell_clone", "__rt_incref"),
        "forbidden": (
            'instruction("mov r10, QWORD PTR [rdi]")',
            'instruction("mov rdi, QWORD PTR [rdi]")',
            'instruction("ldr x9, [x1]")',
            'instruction("ldr x0, [x1]")',
        ),
    },
    "src/codegen_support/runtime/arrays/mixed_count.rs": {
        "required": ("container_header::emit_load_count(",),
        "forbidden": (
            'instruction("ldr x0, [x9]")',
            'instruction("mov rax, QWORD PTR [r10]")',
        ),
    },
    "src/codegen_support/runtime/arrays/mixed_is_empty.rs": {
        "required": ("container_header::emit_load_count(",),
        "forbidden": (
            'instruction("ldr x10, [x10]")',
            'instruction("mov rax, QWORD PTR [rdi]")',
        ),
    },
    "src/codegen_support/runtime/arrays/array_strict_eq.rs": {
        "required": (
            "array_iteration::emit_array_iter_next(",
            "layout::emit_store_mixed_triple(",
            "layout::emit_temporary_mixed_cell_address(",
        ),
        "forbidden": (
            "instruction(\"ldr x6, [x4, #16]\")",
            "instruction(\"mov r8, QWORD PTR [rsi + 16]\")",
            "instruction(\"stp x3, x4, [sp, #0]\")",
            "instruction(\"stp x3, x4, [sp, #32]\")",
        ),
        "production_forbidden": ('label_global("__rt_array_iter_next")',),
    },
    "src/codegen_support/runtime/objects/mixed_array_fetch_for_write.rs": {
        "required": ("elephc_memoir::values::mixed_array_fetch_for_write::emit_mixed_array_fetch_for_write",),
        "production_forbidden": (
            "emitter.instruction(", "__rt_decref_mixed", "selection.emit_prepare_mixed_write(",
        ),
    },
    "src/codegen_support/runtime/zval/zval_pack.rs": {
        "required": (
            "layout::emit_load_mixed_pair(",
            "layout::emit_load_mixed_tag(",
        ),
    },
    "src/codegen_support/runtime/strings/mbstring/snapshot.rs": {
        "required": (
            "array_header::emit_load_element_stride(",
            "packed_slots::emit_indexed_stride_address(",
        ),
        "forbidden": (
            "[x0, #16]", "[rdi + 16]",
            "emit_packed_payload_aarch64(",
            "emit_packed_byte_offset_address(",
        ),
    },
    "src/codegen_support/runtime/arrays/array_walk_boxed.rs": {
        "required": (
            "CleanupBoundary::new(", "CallbackOwners::emit_take_arguments(",
            "CallbackOwners::emit_retire_result(", "array_walk_owners::emit_acquire_source(",
            "entry.emit_clone_and_replace(", "entry.emit_branch_unless_array(", "VisitorArguments {",
            ".emit_restore_or_throw(", "frame_owners::emit_retire_local(",
        ),
        "production_forbidden": ('"__rt_mixed_clone"', "fn store_argument_owner(", "fn release_slot("),
        "forbidden": ("emit_save_frame_try_prefix", "TRY_HANDLER_JMP_BUF_OFFSET", "24 + index * 8"),
    },
    "src/codegen_support/runtime/arrays/array_udiff_uintersect.rs": {
        "required": (
            "CleanupBoundary::new(", "arguments.emit_box_pair(", "arguments.emit_invoke_consuming(",
            "array_iteration::emit_frame_entry(", "TEXTS.emit_compare(", "TEXTS.emit_release(",
            "mixed_from_value::emit_snapshot_with_payload(",
            ".emit_restore_or_throw(", "frame_owners::emit_retire_local_if_nonzero(",
        ),
        "production_forbidden": (
            '"__rt_callable_invoke_owned_args"', '"__rt_mixed_cast_string"', "emit_stage_cast_owner(",
            "fn release_slot(",
        ),
        "forbidden": ("emit_save_frame_try_prefix", "TRY_HANDLER_JMP_BUF_OFFSET"),
    },
    "src/codegen_support/runtime/arrays/array_change_key_case.rs": {
        "required": ("array_iteration::emit_frame_entry(",),
        "production_forbidden": ('"__rt_array_iter_next"', "ENTRY - 8", "ENTRY - 16"),
    },
    "src/codegen_support/runtime/arrays/array_reduce_boxed.rs": {
        "required": (
            "CleanupBoundary::new(", "arguments.emit_box_pair(", "arguments.emit_invoke_consuming(",
            "frame_owners::emit_promote_after_release(", "mixed_from_value::emit_snapshot_with_payload(",
            ".emit_restore_or_throw(", "frame_owners::emit_retire_local_if_nonzero(",
        ),
        "production_forbidden": ('"__rt_callable_invoke_owned_args"', "fn release_slot("),
        "forbidden": ("emit_save_frame_try_prefix", "TRY_HANDLER_JMP_BUF_OFFSET"),
    },
    "src/codegen_support/runtime/arrays/array_predicate_boxed.rs": {
        "required": (
            "CleanupBoundary::new(", "FramedArguments(", "arguments.emit_box(",
            "array_iteration::emit_frame_entry(", "arguments.emit_invoke_consuming(",
            ".emit_restore_or_throw(", "frame_owners::emit_retire_local_if_nonzero(",
        ),
        "production_forbidden": ('"__rt_callable_invoke_owned_args"', "fn release_slot("),
        "forbidden": ("emit_save_frame_try_prefix", "TRY_HANDLER_JMP_BUF_OFFSET"),
    },
    "src/codegen_support/runtime/strings/strcoll.rs": {
        "required": ("CStringPairFrame::new(", "COLLATION_OPERANDS.emit_stage(", "COLLATION_OPERANDS.emit_release("),
        "production_forbidden": ("__rt_heap_alloc", "__rt_heap_free"),
    },
    "src/codegen_support/runtime/strings/strtok.rs": {
        "required": (
            "tokenizer_state::emit_replace(", "tokenizer_state::emit_borrow(",
            "tokenizer_state::emit_save_position(", "tokenizer_state::emit_release_active(",
            "tokenizer_state::emit_shutdown(",
        ),
        "production_forbidden": (
            "_strtok_ptr", "_strtok_len", "_strtok_pos", "_strtok_active", "__rt_heap_free_safe",
        ),
    },
    "src/codegen_support/runtime/strings/http_build_query.rs": {
        "required": (
            "query_owners::emit_publish_output(", "query_owners::emit_publish_walk(",
            "query_owners::emit_detach(", "query_owners::emit_callbacks(",
            "frame_owners::emit_allocate_bytes_with_spare(",
        ),
        "production_forbidden": ('a.call("__rt_heap_alloc")', 'a.call("__rt_heap_free")'),
    },
    "src/codegen_support/runtime/arrays/array_numeric_aggregate.rs": {
        "required": (
            "CleanupBoundary::new(",
            "elephc_memoir::emit_compare_value_tag_range(",
            "mixed_transfer::emit_unbox_owned_numeric_to_frame(",
            "frame_owners::emit_retire_local_if_nonzero(",
        ),
        "forbidden": ("emit_save_frame_try_prefix", "TRY_HANDLER_JMP_BUF_OFFSET"),
        "production_forbidden": ('"__rt_decref_mixed"', "fn release_slot("),
    },
    "src/codegen_support/runtime/arrays/array_merge_boxed.rs": {
        "required": (
            "mixed_boxing::emit_acquire_prepared(",
            "reference_cells::emit_clone_owner(",
            "elephc_memoir::emit_compare_value_tag_range(",
            "elephc_memoir::ARRAY_VALUE_TAGS",
        ),
        "production_forbidden": ("__rt_reference_cell_clone", "__rt_incref"),
    },
    "src/codegen_support/runtime/arrays/array_map_boxed.rs": {
        "required": (
            "CleanupBoundary::new(",
            "array_map_owners::emit_snapshot(",
            "array_map_owners::emit_acquire_input(",
            "array_map_owners::emit_box_result(",
            "array_map_owners::emit_insert_result(",
            ".emit_restore_or_throw(", "frame_owners::emit_retire_local_if_nonzero(",
        ),
        "production_forbidden": ('"__rt_incref"', '"__rt_heap_free_safe"', "fn box_callback_result(", "fn release_slot("),
        "forbidden": ("emit_save_frame_try_prefix", "TRY_HANDLER_JMP_BUF_OFFSET"),
    },
    "src/codegen_support/runtime/callables/invoke_owned_args.rs": {
        "required": ("elephc_memoir::callables::invoke_owned_args::emit_callable_invoke_owned_args",),
        "production_forbidden": ("const OWNER_RECORD:", "CleanupBoundary::new(", "owner_records::"),
    },
    "src/codegen_support/runtime/error_handlers.rs": {
        "required": ("handler_owners::emit_error_handler_invoke(",),
        "production_forbidden": ("const SAVED_FIELDS:", "owner_records::", "frame_owners::"),
    },
    "crates/elephc-memoir/src/handler_owners.rs": {
        "required": (
            "pub fn emit_error_handler_invoke(", "owner_records::publish_compact_stack(",
            "frame_owners::emit_take_addressed(",
            "pub enum EvalHandlerKind", "pub fn emit_previous_to_out(",
            "pub fn emit_publish_callback(", "storage::emit_callback_adapter(",
        ),
    },
    "src/codegen/eval_error_handler_helpers.rs": {
        "required": (
            "EvalHandlerKind::Error.emit_previous_to_out(",
            "EvalHandlerKind::Error.emit_publish_callback(",
            "EvalHandlerKind::Error.emit_clear(",
        ),
        "forbidden": ("__rt_incref", "CaptureSlot::"),
    },
    "src/codegen/eval_handler_helpers.rs": {
        "required": (
            "EvalHandlerKind::Exception.emit_previous_to_out(",
            "EvalHandlerKind::Exception.emit_publish_callback(",
            "EvalHandlerKind::Exception.emit_clear(",
        ),
        "forbidden": ("__rt_incref", "CaptureSlot::"),
    },
    "crates/elephc-memoir/src/callables/invoke_owned_args.rs": {
        "required": ("CleanupBoundary::new(", "boundary.emit_park_exception("),
        "forbidden": ("emit_save_frame_try_prefix", "TRY_HANDLER_JMP_BUF_OFFSET"),
    },
    "src/codegen/runtime_callable_invoker/argument_owners.rs": {
        "required": ("invoker_frame::InvokerArgumentOwners", "owners.record_pushed("),
        "production_forbidden": ("struct InvokerArgumentOwners", "frame_owners::", "descriptor_slots:"),
    },
    "src/codegen/eval_callable_helpers/argument_owners.rs": {
        "required": (
            "begin_eval_argument_owners as begin", "keep_eval_argument_owner as keep",
            "finish_eval_argument_owners as finish",
        ),
        "production_forbidden": ("const ARM_HEAD:", "emit_link_call_operand_custom_cleanup_at_stack("),
    },
    "src/codegen/eval_property_helpers/unset_boundary.rs": {
        "required": ("CleanupBoundary::new(", "boundary.emit_install_with_previous("),
        "forbidden": ("emit_save_frame_try_prefix", "TRY_HANDLER_JMP_BUF_OFFSET"),
    },
    "src/codegen_support/runtime/data/user.rs": {
        "required": (
            "JsonClassDescriptor",
            "JsonPropertyDescriptor",
            "PropertyDescriptor",
            "SerializedPropertyDescriptor",
            "HydrationDiagnostic",
            "UserFilterVtable",
            "MethodNameRow",
            "StaticMethodNameRow",
            "FunctionNameRow",
            "MemberRow",
            "NameRow",
            "ClassRow",
            "ClassLookupRow",
            "ClassNameRow",
            "ClassNameTable::Identity",
            "table.append_rows(",
            "StreamClassTable::WrapperMethods.append_rows(",
            "StreamClassTable::WrapperContext.append_rows(",
            "StreamClassTable::FilterMethods.append_rows(",
            "append_native_xml_class_flags(",
            "UserWrapperMethod::ALL",
            "let vtable = UserWrapperVtable",
            "USER_WRAPPER_VTABLE_WORDS",
            "DynamicStorage::VALUE_PAIR",
            "DynamicStorage::STATIC_BINDING",
            "DynamicStorage::WORD",
            "object_declared_slot_offset(",
        ),
        "forbidden": (
            "const USER_WRAPPER_METHOD_NAMES",
            "pub(crate) const USER_WRAPPER_VTABLE_SLOTS",
            "USER_WRAPPER_STRING_RESULT_SLOTS",
            "USER_WRAPPER_SCALAR_RESULT_SLOTS",
            "comm_directive(",
        ),
        "forbidden_regex": (r"\b8\s*\+\s*\w+\s*\*\s*16\b",),
    },
    "src/codegen_support/runtime/callables/function_exists.rs": {
        "required": (
            "emit_function_name_row_address(",
            "emit_load_function_name_field(",
        ),
        "forbidden": (
            'instruction("lsl x12, x9, #4")',
            'instruction("add x12, x12, x9, lsl #3")',
            'instruction("shl r10, 4")',
            'instruction("shl r8, 3")',
        ),
    },
    "src/codegen_support/runtime/data/instanceof.rs": {
        "required": ("InstanceofTargetRow", "row.into_words()"),
    },
    "src/codegen_support/runtime/io/backtrace_variadic.rs": {
        "required": ("variadic_projection::emit_resolve_value(",),
        "forbidden": ("__rt_reference_cell_owner",),
    },
    "src/codegen_support/runtime/exceptions/throwable_trace.rs": {
        "required": ("elephc_memoir::values::throwable_trace::emit_throwable_trace",),
    },
    "crates/elephc-memoir/src/values/throwable_trace.rs": {
        "required": ("emit_trace_release(", "owned_payload::emit_owned_string("),
        "function_sequences": (
            ("emit_capture", "begin_capture(emitter);", "finish_capture(emitter);", "owned_payload::emit_owned_string("),
            ("emit_to_string", "begin_capture(emitter);", "finish_capture(emitter);"),
        ),
    },
    "src/codegen_support/runtime/io/include_open.rs": {
        "required": (
            "owned_bytes::emit_reader_guard(",
            "owned_bytes::emit_detach_reader(",
            "owned_bytes::emit_reader_unwind(",
            "native_fd_owner::emit_close_transferred_fd(",
        ),
        "required_before_each": (
            ("owned_bytes::emit_reader_guard(", "owned_bytes::emit_detach_reader("),
        ),
    },
    "src/codegen_support/runtime/system/ini_parse/file.rs": {
        "required": ("a.call(READ)", "mixed_boxing::emit_false("),
    },
    "src/codegen_support/runtime/system/highlight/mod.rs": {
        "forbidden_regex": (r"\bconst\s+\w+\s*:\s*usize",),
        "required": ("owned_bytes::emit_reader_guard(", "owned_bytes::emit_detach_reader(",
                     "persistent_text::highlight_bytes(", "persistent_text::HIGHLIGHT_TEXTS", "reader_frames::highlight::"),
    },
    "src/codegen_support/runtime/system/highlight/entry.rs": {
        "required": ("owned_bytes::emit_release_safe_result(", "mixed_boxing::emit_prepared(",
                     "output::emit_control_address(", "output::emit_depth_address(",
                     "highlight_owners::begin_body(", "highlight_owners::end_body(",
                     "highlight_owners::unwind_body(", "highlight_owners::unwind_bytes("),
    },
    "src/codegen_support/runtime/system/highlight/ini.rs": {
        "function_sequences": (("emit_set", "persistent_text::replace_highlight("),
                               ("emit_release", "persistent_text::clear_highlights(")),
        "forbidden": ("store_word(", "load_word("),
    },
    "src/codegen_support/runtime/system/highlight/output.rs": {
        "required": ("highlight_owners::TAG_OWNER", "reader_frames::tag::"),
        "forbidden_regex": (r"\bconst\s+TAG_\w+\s*:\s*usize",),
        "function_sequences": (
            ("emit_tag", "TAG_OWNER.guard(", "TAG_OWNER.allocate(", '"__rt_stdout_write"', "TAG_OWNER.release("),
            ("emit_tag_unwind", "TAG_OWNER.unwind("),
            ("emit_colour", "persistent_text::load_highlight("),
        ),
    },
    "crates/elephc-memoir/src/reference_count.rs": {
        "exact_bodies": (
            ("retain", 'e.emit_call_label("__rt_incref");'),
            ("release", 'e.emit_call_label("__rt_decref_any");'),
            ("tail_retain", 'e.emit_jump("__rt_incref");'),
            ("tail_release", 'e.emit_jump("__rt_decref_any");'),
        ),
        "function_sequences": (
            ("retain", 'e.emit_call_label("__rt_incref")'),
            ("release", 'e.emit_call_label("__rt_decref_any")'),
            ("tail_retain", 'e.emit_jump("__rt_incref")'),
            ("tail_release", 'e.emit_jump("__rt_decref_any")'),
        ),
    },
    "crates/elephc-memoir/src/buffers/reader_frames.rs": {
        "required": ("const _: () = assert!(super::valid(", "BUF = 64, 8;", "BUFFER = 72, 8;", "TAG_BLOCK = 24, 8;"),
    },
    "crates/elephc-memoir/src/buffers/highlight_owners.rs": {
        "required": ("GuardedBlock::new(tag::TAG_GUARD, tag::TAG_BLOCK)",),
        "function_sequences": (
            ("begin_body", "ControlField::Hold", "a.addi(t1, 1)", "a.store_word(t1, t0, 0)", "a.li(t1, 1)", "a.store(t1, HOLD)"),
            ("end_body", "ControlField::Hold", "a.subi(t1, 1)", "a.store_word(t1, t0, 0)",
             "a.li(t1, 0)", "a.store(t1, HOLD)", "release_held(a)", "release_scan(a, release_fn)"),
            ("release_held", "ControlField::HeldException", "a.load_word(ret, t0, 0)", "a.li(t1, 0)",
             "a.store_word(t1, t0, 0)", "reference_count::release(a.e)"),
            ("release_scan", "a.load(t0, SCAN)", "a.symbol(t0, release_fn)", "a.load(scan, SCAN)",
             "abi::emit_call_reg(a.e, t0)", "a.li(t0, 0)", "a.store(t0, SCAN)"),
            ("unwind_body", "dead_slot(a, t1, SCAN)", "a.symbol(t0, release_fn)", "a.mov(scan, t1)",
             "abi::emit_call_reg(a.e, t0)", "dead_slot(a, t0, HOLD)", "ControlField::Hold", "a.subi(t1, 1)",
             "a.store_word(t1, t0, 0)", "release_held(a)"),
            ("unwind_bytes", "for slot in [BUFFER, RESULT] {", "dead_slot(a, ret, slot)", "owned_bytes::emit_release_safe_result(a.e)"),
            ("dead_slot", "a.load(dst, 8)", "a.subi(dst, slot as u32)", "a.load_word(dst, dst, 0)"),
        ),
    },
    "crates/elephc-memoir/src/buffers/owned_bytes.rs": {
        "required": (
            "pub struct PrefixGrowth",
            "pub fn emit_allocate(",
            "pub fn emit_release(",
            "pub fn emit_release_safe(",
            "pub fn emit_grow_preserving_prefix(",
        ),
        "function_sequences": (
            ("emit_reader_unwind", "for slot in buffers {", "a.subi(base, slot as u32)", "a.load_word(a.ret, base, 0)",
             "emit_release_safe_result(a.e)", "a.subi(base, descriptor as u32)"),
            ("emit_reader_result", "a.load(record, out)", "a.load(pointer, buffer)", "a.load(length, size)",
             "a.store_word(pointer, record, 0)", "a.store_word(length, record, 8)"),
            ("guard", "a.store(scratch, self.block)", "emit_reader_guard(a.e, self.guard, callback)"),
            ("allocate", "emit_allocate(a.e)", "a.store(a.ret, self.block)"),
            ("release", "emit_detach_reader(a.e, self.guard)", "a.load(a.ret, self.block)", "emit_release(a.e, a.ret)"),
            ("unwind", "a.subi(base, self.block as u32)", "a.load_word(a.ret, base, 0)", "emit_release_safe_result("),
        ),
    },
    "crates/elephc-memoir/src/persistent_text.rs": {
        "required": ("ROW_SHIFT: u32 = 4",),
        "function_sequences": (
            ("highlight_bytes", "count * (1 << ROW_SHIFT)"),
            ("replace_highlight", "owned_bytes::emit_allocate(", "a.load_word(t2, t1, 0)",
             "a.store_word(ret, t1, 0)", "a.store_word(t3, t1, 8)", "a.mov(ret, t2)", "owned_bytes::emit_release_safe_result("),
            ("clear_highlights", "a.load_word(ret, t1, 0)", "a.store_word(t0, t1, 0)",
             "a.store_word(t0, t1, 8)", "owned_bytes::emit_release_safe_result("),
        ),
    },
    "crates/elephc-memoir/src/buffers/native_fd_owner.rs": {
        "function_sequences": (
            ("cleanup", 'Self::PopenFile => ("__rt_native_popen_owner_cleanup", "pclose")',
             'Self::DirectoryStream => ("__rt_native_dir_owner_cleanup", "closedir")'),
            ("emit_descriptor", "emitter.emit_load_temporary_stack_slot(emitter.int_arg_reg_name(0), self.slot.bytes())",
             'NativeHandleKind::PopenFile => "fileno"', 'NativeHandleKind::DirectoryStream => "dirfd"'),
        ),
        "required": (
            "emitter.emit_load_temporary_stack_slot(source, self.slot.bytes()); "
            "fd_tables::emit_publish_fd_word(emitter, table, fd, source, address); "
            "emit_unlink(emitter, self.slot.bytes());",
            'NativeHandleKind::PopenFile, Arch::AArch64) => (FdTable::PopenFiles, "x9", "x11", "x10")',
            'NativeHandleKind::PopenFile, Arch::X86_64) => (FdTable::PopenFiles, "r9", "r11", "r10")',
            'NativeHandleKind::DirectoryStream, Arch::AArch64) => (FdTable::DirHandles, "x0", "x10", "x9")',
            'NativeHandleKind::DirectoryStream, Arch::X86_64) => (FdTable::DirHandles, "rax", "r9", "r10")',
        ),
        "required_before_each": (("match (self.kind, emitter.arch())", "fd_tables::emit_publish_fd_word("),),
    },
    "crates/elephc-memoir/src/runtime_bytes.rs": {
        "exact_bodies": (
            ("prepare", "if pointer.is_null() || length.is_null() { return None; } "
             "let output = Self { pointer: unsafe { &mut *pointer }, length: unsafe { &mut *length } }; "
             "*output.pointer = std::ptr::null(); *output.length = 0; Some(output)"),
            ("publish", "*self.pointer = pointer; *self.length = length;"),
        ),
        "function_sequences": (("publish", "*self.pointer = pointer", "*self.length = length"),),
    },
    "src/codegen/lower_inst/builtins/highlight.rs": {
        "required": ("owned_bytes::emit_release_safe_result(",),
    },
    "crates/elephc-memoir/src/runtime_owner_out.rs": {
        "exact_bodies": (
            ("prepare", "let slot = NonNull::new(slot)?; unsafe { slot.as_ptr().write(std::ptr::null_mut()); } Some(Self { slot })"),
            ("publish", 'assert!(!owner.is_null(), "an owned output cannot publish a null cell"); '
             'assert!(!owner.is_borrowed(), "an owned output cannot publish a borrowed cell"); '
             "unsafe { self.slot.as_ptr().write(owner.as_ptr()); }"),
            ("record_caught", "self.caught |= caught;"),
        ),
        "function_sequences": (
            ("new", "assert!(owner.is_none_or(|cell| !cell.is_null() && !cell.is_borrowed())"),
            ("record_caught", "self.caught |= caught"),
            ("replace_pending", "RuntimeCellHandle::from_raw(*slot)", "Self::prepare(slot)",
             "output.publish_optional(cleanup(earlier))"),
            ("publish", "assert!(!owner.is_null()", "assert!(!owner.is_borrowed()",
             "self.slot.as_ptr().write(owner.as_ptr())"),
        ),
    },
    "src/codegen_support/runtime/exceptions/uncaught_report/eval_class_name.rs": {
        "required": ("EvalResultWords::emit_initialize_stack(", "EvalResultWords::emit_borrow_stack_cell(",
                     "EvalResultWords::emit_release_stack_cell("),
    },
    "src/codegen_support/runtime/io/include_read.rs": {
        "forbidden_regex": (r"\bconst\s+(?!UNWIND_FRAME\b)\w+\s*:\s*usize",),
        "function_sequences": (("done", "unlink_and_release(", "owned_bytes::emit_reader_result("),),
        "required": (
            "reader_frames::include::",
            "owned_bytes::emit_double_full_buffer(", "owned_bytes::emit_allocate(",
            "owned_bytes::emit_release_safe_result(",
            "owned_bytes::emit_reader_guard(",
            "owned_bytes::emit_detach_reader(",
            "owned_bytes::emit_reader_unwind(",
            "native_fd_owner::emit_close_transferred_fd(",
        ),
        "required_before_each": (
            ("owned_bytes::emit_reader_guard(", "owned_bytes::emit_detach_reader("),
        ),
    },
    "src/codegen_support/runtime/system/json_encode_object.rs": {
        "required_before_each": (
            ("owners.emit_begin(", "owners.emit_replace_receiver("),
            ("owners.emit_replace_receiver(", "owners.emit_release("),
            ("owners.emit_release(", "owners.emit_release_preserving_prefix("),
        ),
        "required": (
            "owners.emit_begin(",
            "owners.emit_replace_receiver(",
            "owners.emit_release(",
            "owners.emit_release_preserving_prefix(",
            "emit_load_json_header_field(",
            "emit_json_property_row_address(",
            "emit_load_json_property_field(",
            "object_storage::emit_indexed_slot_address(",
            "object_storage::emit_load_slot_low(",
            "object_storage::emit_load_slot_high(",
            "reference_cells::emit_load_low(",
        ),
        "forbidden": (
            "add x13, x13, #24",
            "add rdi, 24",
            'instruction("shl rcx, 4")',
            'instruction("mul x9, x16, x9")',
            'instruction("ldr x14, [x9]")',
            'instruction("ldr x15, [x9, #8]")',
            'instruction("mov rdx, QWORD PTR [rax]")',
            'instruction("mov rsi, QWORD PTR [rax + 8]")',
        ),
    },
    "crates/elephc-memoir/src/values/object_storage.rs": {
        "required": (
            "pub fn emit_indexed_slot_address(",
            "pub fn emit_dynamic_hash_address(",
            "pub fn emit_load_dynamic_hash(",
            "pub fn emit_store_dynamic_hash(",
            "pub fn emit_load_declared_object_bytes(",
        ),
    },
    "src/codegen_support/runtime/system/json_encode_object/property_presence.rs": {
        "required": ("object_storage::emit_indexed_slot_address(",),
        "forbidden": (
            'instruction("lsl x10, x10, #4")',
            'instruction("shl r11, 4")',
        ),
    },
    "src/codegen_support/runtime/system/unserialize/storage_aarch64.rs": {
        "required": (
            "object_storage::emit_load_slot_low(",
            "object_storage::emit_load_slot_high(",
            "object_storage::emit_store_slot_low(",
            "object_storage::emit_store_slot_high(",
            "object_storage::emit_clear_slot_high(",
            "layout::emit_load_mixed_low(",
        ),
        "forbidden": (
            'instruction("ldr x9, [x3, #8]")',
            'instruction("str x9, [x8]")',
            'instruction("str x9, [x8, #8]")',
            'instruction("str xzr, [x8, #8]")',
            'instruction("ldr x9, [x8, #8]")',
            'instruction("ldr x0, [x8]")',
        ),
    },
    "src/codegen_support/runtime/system/unserialize/storage_x86_64.rs": {
        "required": (
            "object_storage::emit_load_slot_low(",
            "object_storage::emit_load_slot_high(",
            "object_storage::emit_store_slot_low(",
            "object_storage::emit_store_slot_high(",
            "object_storage::emit_clear_slot_high(",
            "layout::emit_load_mixed_low(",
        ),
        "forbidden": (
            'instruction("mov rax, QWORD PTR [rcx + 8]")',
            'instruction("mov QWORD PTR [r10], rax")',
            'instruction("mov QWORD PTR [r10 + 8], rax")',
            'instruction("mov QWORD PTR [r10 + 8], 0")',
            'instruction("mov r11, QWORD PTR [r10 + 8]")',
            'instruction("mov rdi, QWORD PTR [r10]")',
        ),
    },
    "src/codegen_support/runtime/eval_bridge/aarch64_reflection_members.rs": {
        "required": ("emit_load_member_field(", "emit_advance_member_row("),
        "forbidden": ("add x10, x10, #56",),
    },
    "src/codegen_support/runtime/eval_bridge/x86_64_reflection_members.rs": {
        "required": ("emit_load_member_field(", "emit_advance_member_row("),
        "forbidden": ("add r10, 56",),
    },
    "src/codegen_support/runtime/eval_bridge/aarch64_reflection_names.rs": {
        "required": ("emit_load_name_field(", "emit_advance_name_row("),
        "forbidden": ("row_stride",),
    },
    "src/codegen_support/runtime/eval_bridge/x86_64_reflection_names.rs": {
        "required": ("emit_load_name_field(", "emit_advance_name_row("),
        "forbidden": ("row_stride",),
    },
    "src/codegen_support/runtime/eval_bridge/reflection_class_flags.rs": {
        "required": ("emit_load_class_field(", "emit_advance_class_row("),
        "forbidden": ("add x10, x10, #24", "add r10, 24"),
    },
    "src/codegen_support/runtime/objects/new_by_name.rs": {
        "required": ("emit_load_class_lookup_field(", "emit_advance_class_lookup_row("),
        "forbidden": ("add x10, x10, #32", "add r10, 32"),
    },
    "src/codegen_support/runtime/eval_bridge/aarch64_values_classes.rs": {
        "required": ("emit_load_class_lookup_field(", "emit_advance_class_lookup_row("),
    },
    "src/codegen_support/runtime/eval_bridge/x86_64_values_classes.rs": {
        "required": ("emit_load_class_lookup_field(", "emit_advance_class_lookup_row("),
    },
    "src/codegen_support/runtime/exceptions/dynamic_instanceof.rs": {
        "required": (
            "emit_load_instanceof_target_field(",
            "emit_advance_instanceof_target_row(",
        ),
        "forbidden": ("add x10, x10, #32", "add r11, 32"),
    },
    "src/codegen_support/runtime/io/ob_process.rs": {
        "function_sequences": (
            ("aarch64", "output::emit_hold_process_exception(", "output::emit_retire_process_replacement("),
            ("x86_64", "output::emit_hold_process_exception(", "output::emit_retire_process_replacement("),
        ),
        "required": (
            "ProcessField",
            "emit_load_process_field(",
            "emit_store_process_field(",
            "emit_load_slot_field(",
            "emit_store_slot_field_entry(",
            "output::emit_retire_process_replacement(",
        ),
        "forbidden": ("emit_slot_field_address(",),
        "production_forbidden": ('instruction("bl __rt_decref', 'instruction("call __rt_decref'),
    },
    "src/codegen_support/runtime/io/stream_wrapper_class.rs": {
        "required": (
            "emit_registration_entry_address(",
            "emit_load_registration_field(",
            "RUNTIME_WRAPPER_CLASS.emit_address(",
            "RUNTIME_WRAPPER_CLASS_MAX_BYTES",
        ),
        "forbidden": ("cmp x21, #64", "cmp r14, 64", "#1023", "shl r11, 5"),
    },
    "src/codegen_support/runtime/io/zip_stream_meta.rs": {
        "required": (
            "emit_store_zip_kind(",
            "emit_zip_string_slot_address(",
            "emit_store_zip_string_length(",
            "ZipMetadataString::Uri.max_bytes()",
            "ZipMetadataString::Mode.max_bytes()",
        ),
        "forbidden": ("shl x10, x10, #8", "shl r10, 8", "shl rax, 4"),
    },
    "src/codegen_support/runtime/io/stream_get_meta_data.rs": {
        "required": (
            "emit_load_zip_kind(",
            "emit_zip_string_slot_address(",
            "emit_load_zip_string_length(",
        ),
        "forbidden": ("_zip_stream_kind\"", "_zip_stream_uri\"", "_zip_stream_mode\""),
    },
    "src/codegen_support/runtime/data/fixed.rs": {
        "required": (
            "builtin_diagnostic_frame::append_data(",
            "RUNTIME_WRAPPER_CLASS.append(",
            "append_zip_metadata(",
            "cleanup_preserve::append_storage(",
            "exception_state::append_activation_storage(",
            "handler_owners::append_storage(",
            "scoped_owners::append_unserialize_storage(",
            "eval_context_slot::append_storage(",
            "wire_reference_state::append_storage(",
            "serialize_registry::append_data(",
            "reference_registry::append_unserialize_storage(",
            "owned_handoff::append_socket_storage(",
            "tokenizer_state::append_storage(",
            "append_deferred_capture_storage(",
            "mbstring_catalog::OWNER.storage().append(",
            "system_scratch::STRTOTIME_ISO.append(",
            "system_scratch::TIMEZONE_ENV.append(",
            "magic_set_guard::HEAD_STORAGE.append(",
            "fd_tables::emit_fd_table_data(",
            "io_scratch::FTP_DATA_ADDRESS.append(",
            "io_scratch::URL_SOCKET_ADDRESS.append(",
            "io_scratch::FSOCKOPEN_ADDRESS.append(",
        ),
        "forbidden": (
            "comm_directive(\"_zip_stream_",
            "comm_directive(\"_runtime_wrapper_class_buf",
            "comm_directive(\"_exc_",
            "comm_directive(\"_unser_context",
            "comm_directive(\"_elephc_eval_inventory_context",
            "comm_directive(\"_ser_value_counter",
            "comm_directive(\"_ser_legacy_active",
            "comm_directive(\"_unser_legacy_active",
            "comm_directive(\"_ser_obj_count",
            "comm_directive(\"_ser_obj_ptrs",
            "comm_directive(\"_ser_obj_idxs",
            "comm_directive(\"_unser_count",
            "comm_directive(\"_unser_values",
            "comm_directive(\"_php_error_handler_",
            "comm_directive(\"_strtok_",
            "comm_directive(\"_php_exception_handler_",
            "comm_directive(\"_accept_peer_",
            "comm_directive(\"_recvfrom_addr_",
            "comm_directive(\"_mbstring_deferred_capture_",
            "comm_directive(\"_strtotime_iso_buf",
            "comm_directive(\"_php_tz_",
            "comm_directive(\"_magic_set_guard_head",
            "comm_directive(\"_iconv_write_options",
            "comm_directive(\"_tls_sessions",
            "comm_directive(\"_ftp_data_addr",
            "comm_directive(\"_fgc_url_addr",
            "comm_directive(\"_fsockopen_addr",
        ),
    },
    "src/codegen_support/runtime/system/pcntl_data.rs": {
        "required": (
            "pcntl_handlers::append_handler_tables(",
            "pcntl_handlers::append_dispatch_mask(",
        ),
        "forbidden": (".zero 1024", "__rt_pcntl_handler_kind"),
    },
    "src/codegen_support/runtime/strings/mbstring/catalog.rs": {
        "required": (
            "mbstring_catalog::emit_load(",
            "mbstring_catalog::emit_publish(",
            "mbstring_catalog::emit_take(",
        ),
        "forbidden": ('"_mbstring_catalog_array"',),
    },
    "src/codegen_support/value_boxing.rs": {
        "required": (
            "mixed_boxing::emit_dynamic_container(",
            "fn runtime_value_tag(ty: &PhpType) -> ValueTag",
            "ArrayValueType::POINTER_WORD",
            "values::mixed_boxing::emit_payload(",
            "values::mixed_boxing::emit_tagged_scalar(",
            "values::mixed_boxing::emit_box_then_retire_original(",
            "values::mixed_boxing::emit_claimed_string_box_then_retire(",
            "temporary_owners::emit_retire_stacked_owner_preserving_result(",
        ),
        "forbidden": (
            "REFERENCE_CELL_VALUE_TAG",
            "fn mixed_unbox_payload_reg(",
            "emit_load_temporary_stack_slot(",
            "__rt_str_claim",
            "__rt_heap_free_safe",
        ),
    },
    "src/codegen/lower_inst/callables/results.rs": {
        "required": (
            "values::mixed_transfer::emit_convert_owned_box(",
            "values::mixed_transfer::emit_detach_owned_refcounted_payload(",
        ),
        "forbidden": (
            "fn emit_object_descriptor_result(",
            "fn emit_tagged_scalar_result(",
            'abi::emit_call_label(emitter, "__rt_decref_mixed")',
        ),
    },
    "src/codegen/runtime_callable_invoker.rs": {
        "required": (
            "TryRecord::Frame(",
            "packed_slots::emit_load_packed_word(",
            "packed_slots::emit_packed_byte_offset_address(",
            "emit_publish_and_address_buffer(",
            "emit_retire_stacked_owned_box_preserving_result(",
            "emit_retire_stacked_owned_box_to_null(",
            "argument_storage::emit_insert_borrowed_argument_entry(",
            "payload.emit_store(",
        ),
        "forbidden": (
            "fn restore_pushed_value_after_release(",
            "TRY_HANDLER_JMP_BUF_OFFSET",
            "24 + index * elem_size",
            "emit_add_usize(emitter, data_reg, 24)",
            "emit_add_usize(emitter, dest_reg, 24)",
            "fn emit_insert_assoc_variadic_entry(",
        ),
    },
    "crates/elephc-magician/src/curl_ffi.rs": {
        "required": ("runtime_bytes::copy_sized_output(", "runtime_bytes::copy_borrowed("),
    },
    "src/codegen/lower_inst/core_builtins/backtrace.rs": {
        "required": (
            "TraceWalkStorage::MATERIALIZE_BYTES",
            "TraceWalkField::Cursor.offset()",
            "FrameReaderStorage::bytes(",
            "FrameReaderField::ArgumentCount.offset()",
            "packed_slots::emit_load_indexed_word(",
            "packed_slots::emit_indexed_word_address(",
            "packed_slots::emit_indexed_pair_address(",
        ),
        "forbidden": (
            "const TRACE_STATE_BYTES",
            "const CALLBACK_LINE_OFFSET",
            "instruction(\"sub sp, sp, #64\")",
            "instruction(\"sub rsp, 48\")",
            "[r11 + r10 * 8 + 24]",
            "[r11 + r10 + 24]",
        ),
    },
    "src/codegen/eval_reflection_owner_helpers.rs": {
        "required": ("emit_publish_retained_owner_property(",),
        "forbidden": (
            'instruction("bl __rt_incref")',
            'instruction("call __rt_incref")',
        ),
    },
    "src/codegen_support/runtime/spl/fixed_array.rs": {
        "required": (
            "emit_replace_with_borrowed_mixed(",
            "emit_replace_with_materialized_mixed(",
            "emit_retain_loaded_slot(",
            "packed_slots::emit_load_indexed_word(",
            "packed_slots::emit_store_indexed_word(",
        ),
        "forbidden": (
            'instruction("bl __rt_incref")',
            'instruction("call __rt_incref")',
            'instruction("bl __rt_decref_mixed")',
            'instruction("call __rt_decref_mixed")',
        ),
    },
    "src/codegen/runtime_callable_invoker/defaults.rs": {
        "required": (
            "values::mixed_transfer::emit_detach_owned_refcounted_payload(",
            "values::mixed_transfer::emit_discard_owned_box(",
            'ctx.next_label("invoker_object_default_allocation_fail")',
            'ctx.next_label("invoker_object_default_constructor_fail")',
        ),
        "forbidden": (
            'abi::emit_call_label(emitter, "__rt_mixed_unbox")',
            'abi::emit_call_label(emitter, "__rt_incref")',
            'abi::emit_call_label(emitter, "__rt_decref_mixed")',
        ),
    },
    "src/codegen_support/runtime/objects/call_destructor.rs": {
        "required": ("cleanup_preserve::emit_publish_owned_mixed_exception(",),
        "forbidden": (
            'instruction("bl __rt_mixed_unbox")',
            'instruction("bl __rt_incref")',
            'instruction("bl __rt_decref_mixed")',
            'instruction("call __rt_mixed_unbox")',
            'instruction("call __rt_incref")',
            'instruction("call __rt_decref_mixed")',
        ),
    },
    "src/codegen/lower_inst/builtins/io/stream_dispatch_helpers.rs": {
        "required": (
            "owned_handoff::ACCEPT_PEER.emit_take(",
            "owned_handoff::RECVFROM_ADDRESS.emit_take(",
            "publish_current_owned_output(",
            "handoff.emit_discard(",
        ),
        "forbidden": ("_accept_peer_ptr", "_recvfrom_addr_ptr"),
    },
    "src/codegen_support/runtime/io/stream_socket_accept.rs": {
        "required": (
            "emit_empty_owned_string(emitter)",
            "owned_handoff::ACCEPT_PEER.emit_publish(",
            "owned_handoff::ACCEPT_PEER.emit_discard(",
        ),
        "forbidden": ("_accept_peer_ptr", "_accept_peer_len"),
    },
    "src/codegen_support/runtime/io/stream_socket_recvfrom.rs": {
        "required": (
            "emit_empty_owned_string(emitter)",
            "owned_handoff::RECVFROM_ADDRESS.emit_publish(",
            "owned_handoff::RECVFROM_ADDRESS.emit_discard(",
        ),
        "forbidden": ("_recvfrom_addr_ptr", "_recvfrom_addr_len"),
    },
    "src/codegen_support/runtime/io/format_sockaddr.rs": {
        "required": ("emit_empty_owned_string(emitter)", "emit_inline_owned_copy("),
        "production_forbidden": ('emitter.label("__rt_fsu_copy',),
    },
    "src/codegen_support/runtime/io/stream_socket_get_name.rs": {
        "required": ("emit_empty_owned_string(emitter)", "emit_inline_owned_copy("),
        "production_forbidden": ('emitter.label("__rt_ssgn_unix_copy', 'emitter.label("__rt_ssgn_unix_alloc'),
    },
    "src/codegen_support/runtime/io/tempnam.rs": {
        "required": ("strcopy::emit_copy_bytes(",),
        "production_forbidden": ('bl_c("memcpy")',),
    },
    "src/codegen_support/runtime/io/stream_registry.rs": {
        "required": ("buffers::stream_registry::emit_stream_registry(",),
        "production_forbidden": ("REGISTRATION_BYTES", "fn emit_cleanup(", "fn emit_retire("),
    },
    "src/codegen_support/runtime/objects/object_vars.rs": {
        "required": (
            "object_storage::emit_load_declared_slot_owner_tag(", "object_storage::emit_load_trailing_word",
            "incomplete_object::emit_load_name_ptr(", "incomplete_object::emit_load_property_hash(",
        ),
        "forbidden": ('instruction("lsr x12, x12, #4")', 'instruction("shr r11, 4")'),
    },
    "src/codegen_support/runtime/objects/debug_info.rs": {
        "required": (
            "activation_records::emit_save_frame_try_prefix(",
            "TryRecord::Frame(",
            "activation_records::emit_restore_frame_try_prefix(",
        ),
        "production_forbidden": ("TRY_HANDLER_JMP_BUF_OFFSET", "TRY_HANDLER_DIAG_DEPTH_OFFSET"),
    },
    "src/codegen_support/runtime/io/var_dump_object.rs": {
        "required": (
            "object_storage::emit_slot_address(",
            "object_storage::emit_load_slot_low(",
            "object_storage::emit_load_slot_high(",
            "incomplete_object::emit_load_property_hash(",
        ),
        "production_forbidden": (
            'instruction("ldr x2, [x11, #8]")',
            'instruction("mov rdx, QWORD PTR [r11 + 8]")',
        ),
    },
    "src/codegen/lower_inst/objects/property_hash_fetch_for_write.rs": {
        "required": ("object_storage::emit_load_trailing_word(",),
        "forbidden": ('instruction("sub x11, x11, #8")', 'instruction("mov rdi, QWORD PTR [r11 + rcx - 8]")'),
    },
    "src/codegen_support/runtime/strings/mbstring/capture_invoke.rs": {
        "required": ("frame_owners::emit_clear_addressed(", "frame_owners::emit_take_addressed("),
        "forbidden": ('instruction("ldr x0, [x9, #8]")', 'instruction("mov rax, QWORD PTR [r10 + 8]")'),
    },
    "src/codegen_support/runtime/strings/mbstring/capture_invoke/initialize.rs": {
        "required": (
            "capture_publish::emit_initialize_output(",
            "capture_publish::emit_transfer_output(",
            "capture_publish::emit_transfer_displaced(",
        ),
    },
    "src/codegen_support/runtime/strings/mbstring/capture_reference_begin.rs": {
        "required": ("capture_publish::emit_initialize_reference_output(", "capture_publish::emit_publish_writer("),
    },
    "src/codegen_support/runtime/strings/mbstring/query_remove.rs": {
        "required": ("hash_unset::emit_pinned_entry_removal(",),
        "production_forbidden": ("__rt_hash_write_guard_claim", "__rt_hash_pin", "__rt_hash_unpin"),
    },
    "src/codegen_support/runtime/strings/mbstring/stringable.rs": {
        "required": ("owned_handoff::emit_clear_native_string_result(", "owned_handoff::emit_publish_native_string_result("),
    },
    "src/codegen_support/runtime/strings/mbstring/callbacks.rs": {
        "required": ("owned_handoff::emit_publish_native_string_result(",),
    },
    "src/codegen/lower_inst/builtins/strings/mbstring/capture.rs": {
        "required": ("capture_publish::emit_initialize_stack_state(",),
    },
    "src/codegen_support/runtime/reference_cells/validation_publish.rs": {
        "required": ("reference_cells::native_validation_publish::emit(",),
        "forbidden": (
            "__rt_reference_commit_native_rooted",
            "fn enter_pin(",
            "fn branch_unless_conflict(",
        ),
    },
    "src/codegen_support/runtime/reference_cells/property_unset.rs": {
        "required": ("reference_cells::property::emit_unset_transaction(",),
        "forbidden": ("emit_replace_with_uninitialized(",),
    },
    "crates/elephc-magician/src/interpreter/reflection/class_lookup.rs": {
        "required": ("with_collection_cells(", "owners.stage("),
        "forbidden": ("values.release(names_array)?", "values.release(cast_filter)?"),
    },
    "crates/elephc-magician/src/interpreter/builtins/symbols/get_class_methods.rs": {
        "required": ("with_collection_cells(", "owners.stage("),
        "forbidden": ("values.release(method_names)?",),
    },
    "crates/elephc-magician/src/interpreter/reflection/class_member_api.rs": {
        "required": ("with_collection_cells(", "owners.stage("),
        "forbidden": ("values.release(names_array)?",),
    },
    "crates/elephc-magician/src/interpreter/builtins/filesystem/user_wrapper_controls.rs": {
        "required": ("with_collection_cells(", "owners.stage(result)"),
        "forbidden": (
            "let ok = values.truthy(result)?;",
            "let position = eval_int_value(result, values)?;",
        ),
    },
    "crates/elephc-magician/src/interpreter/builtins/filesystem/user_wrapper_streams.rs": {
        "required": (
            "with_collection_cells(", "owners.stage(result)", "values.echo_bytes(",
            "with_eval_resource_origin(from, context, values,", "with_eval_resource_origin(to, context, values,",
            "eval_dynamic_method_with_staged_values(", "with_temporary_user_wrapper(",
            "with_consumed_runtime_cell(", "with_eval_cell_replacement(object,",
        ),
        "forbidden": (
            "let bytes = values.string_bytes(result)?;",
            "let written = eval_int_value(result, values)?;",
            "let eof = values.truthy(result)?;",
        ),
        "production_forbidden": ("values.echo(output)", "owners.take_all().transfer()"),
    },
    "crates/elephc-magician/src/interpreter/builtins/filesystem/values_dispatch.rs": {
        "required": ("with_primary_resource_origin(evaluated_args, context, values,",),
    },
    "crates/elephc-magician/src/interpreter/builtins/curl/mod.rs": {
        "required": (
            "with_primary_resource_origin(evaluated_args, context, values,",
            "eval_json_decode_assoc_bytes(bytes,", "with_eval_cell_replacement(decoded,",
        ),
    },
    "crates/elephc-magician/src/interpreter/builtins/curl/curl_getinfo.rs": {
        "required": ("eval_curl_json_array(&json,",),
        "forbidden": ("eval_json_decode_values_result(", "values.string_bytes_value(&json)"),
    },
    "crates/elephc-magician/src/interpreter/builtins/curl/curl_version.rs": {
        "required": ("eval_curl_json_array(&json,",),
        "forbidden": ("eval_json_decode_values_result(", "values.string_bytes_value(&json)"),
    },
    "crates/elephc-magician/src/interpreter/builtins/curl/callbacks.rs": {
        "required": (
            "with_eval_resource_origin(table_id, context, values,",
            "AtomicBorrowedPointer<EvalCurlCallbackFrame>",
            "ACTIVE_FRAME.publish_scoped(&raw mut frame)",
            "runtime_pointer::borrow_slice(spec.argv, argc)",
            "with_consumed_eval_cell(result, context, values,",
        ),
        "forbidden": ("AtomicPtr<EvalCurlCallbackFrame>", "struct ActiveFrameGuard", "spec.argv.add("),
    },
    "crates/elephc-magician/src/regex_provider.rs": {
        "required": (
            "AtomicBorrowedPointer<i64>",
            "PREG_LAST_ERROR_SLOT.store(last_error)",
            "PREG_LAST_ERROR_SLOT.load()",
        ),
        "forbidden": ("AtomicPtr<i64>",),
    },
    "crates/elephc-magician/src/interpreter/builtins/curl/handle.rs": {
        "required": ("with_collection_cells(values,", "owners.stage(values.cast_string(value)?)"),
    },
    "crates/elephc-magician/src/interpreter/builtins/formatting/common.rs": {
        "required": ("with_collection_cells(values,", "owners.stage(values.cast_float(value)?)"),
    },
    "crates/elephc-magician/src/interpreter/builtins/raw_memory/ptr_set.rs": {
        "required": (
            "eval_float_value(value, values)",
            "runtime_pointer::write_integer(",
        ),
        "forbidden": ("write_unaligned",),
    },
    "crates/elephc-magician/src/interpreter/builtins/raw_memory/ptr_get.rs": {
        "required": ("runtime_pointer::read_integer(",),
        "forbidden": ("read_unaligned",),
    },
    "crates/elephc-magician/src/interpreter/builtins/raw_memory/ptr_read_f32.rs": {
        "required": ("runtime_pointer::read_f32(",),
        "forbidden": ("read_unaligned",),
    },
    "crates/elephc-magician/src/interpreter/builtins/raw_memory/ptr_read_f64.rs": {
        "required": ("runtime_pointer::read_f64(",),
        "forbidden": ("read_unaligned",),
    },
    "crates/elephc-magician/src/interpreter/builtins/raw_memory/ptr_write_f32.rs": {
        "required": ("runtime_pointer::write_f32(",),
        "forbidden": ("write_unaligned",),
    },
    "crates/elephc-magician/src/interpreter/builtins/raw_memory/ptr_write_f64.rs": {
        "required": ("runtime_pointer::write_f64(",),
        "forbidden": ("write_unaligned",),
    },
    "crates/elephc-magician/src/interpreter/builtins/filesystem/user_wrapper_directories.rs": {
        "required": (
            "with_collection_result(", "result.publish(value)",
            "eval_dynamic_method_with_staged_values(", "owners.stage(values.string(path)?)",
            "with_consumed_runtime_cell(",
        ),
        "forbidden": (
            "if values.type_tag(result)?",
            "values.string_bytes(result)?",
            "owners.take_all().transfer()",
        ),
    },
    **{
        f"crates/elephc-magician/src/interpreter/builtins/filesystem/user_wrapper_{name}.rs": {
            "required": ("eval_dynamic_method_with_staged_values(", "consume_eval_truthiness("),
            "forbidden": ("values.truthy(result)?", "owners.take_all().transfer()"),
        }
        for name in ("path_ops", "options", "metadata")
    },
    "crates/elephc-magician/src/interpreter/builtins/core/backtrace_runtime.rs": {
        "required": (
            "owners.stage(eval_current_function_arg(", "values.echo_bytes(",
            "result.with_values(|values| values.runtime_backtrace_entry(",
            "with_eval_cell_replacement(value,", 'object.publish(values.new_object("SensitiveParameterValue")?)',
        ),
        "forbidden": ("values.release(value)?",),
    },
    "src/codegen_support/runtime/io/user_filter.rs": {
        "required": ("UserFilterVtableField::Filter", "UserFilterVtableField::BrigadeArity"),
    },
    "src/codegen_support/runtime/io/user_filter/attach.rs": {
        "required": (
            "UserFilterVtableField::ParamsOffset", "UserFilterVtableField::OnCreate",
            "fd_tables::emit_publish_user_filter_instance(",
            "FdTable::ReadFilters",
            "FdTable::WriteFilters",
            "user_filter_owners::emit_guard_params(",
            "user_filter_owners::emit_guard_receiver(",
            "user_filter_owners::emit_publish_params_property(",
            "user_filter_owners::emit_prepare_direction_owners(",
        ),
        "required_before_each": (
            ("fd_tables::emit_reserve_user_filter_instance(", "user_filter_owners::emit_prepare_direction_owners("),
            ("fd_tables::emit_reserve_fd_byte(emitter, FdTable::ReadFilters", "user_filter_owners::emit_prepare_direction_owners("),
            ("fd_tables::emit_reserve_fd_byte(emitter, FdTable::WriteFilters", "user_filter_owners::emit_prepare_direction_owners("),
        ),
        "forbidden": (
            "emit_store_filter_instance(",
            "stream_tables::emit_publish_filter_pair(",
        ),
        "production_forbidden": (
            'instruction("bl __rt_decref', 'instruction("call __rt_decref',
            'instruction("bl __rt_incref', 'instruction("call __rt_incref',
        ),
    },
    "src/codegen_support/runtime/io/user_filter_brigade.rs": {
        "required": (
            "UserFilterVtableField::BoxedParams",
            "packed_slots::emit_load_indexed_word(",
        ),
    },
    "src/codegen_support/runtime/io/user_filter_lifecycle.rs": {
        "required": (
            "UserFilterVtableField::OnClose",
            "fd_tables::emit_detach_user_filter_instances(",
            "fd_tables::emit_load_user_filter_instance_pair_presence(",
            "fd_tables::emit_clear_closed_fd_state(",
        ),
        "forbidden": (
            "fd_tables::emit_user_filter_instance_pair_address(",
            "guarded_owners::emit_load_indexed_owner(",
            "guarded_owners::emit_clear_indexed_owner(",
            "emit_clear_filter_instance(",
            "stream_tables::emit_detach_filter_pair(",
            "stream_tables::emit_guard_detached_filter_pair(",
        ),
    },
    "src/codegen_support/runtime/io/user_wrapper_url_stat.rs": {
        "required": (
            "stream_tables::emit_load_user_wrapper_result_adapter(",
            "stream_tables::emit_adapted_user_wrapper_call(",
            "owners.emit_handoff(",
            "UserWrapperMethod::UrlStat",
            "emit_load_user_wrapper_method(",
            "WrapperStatOwners::new(",
            "owners.emit_publish(",
            "owners.emit_callbacks(",
            "owners.emit_retire_receiver(",
            "wrapper_stat_owners::emit_retire_stat_array(",
            "wrapper_stat_owners::emit_project_owned_field_words(",
        ),
        "forbidden": ("const VTABLE_URL_STAT_OFFSET",),
        "production_forbidden": ('instruction("bl __rt_decref', 'instruction("call __rt_decref'),
    },
    "src/codegen_support/runtime/io/stream_context_set_option_4.rs": {
        "required": ("stream_context_owners::emit_nested_option_store(",),
        "forbidden": ('instruction("bl __rt_hash_set")', 'instruction("call __rt_hash_set")'),
    },
    "src/codegen_support/runtime/strings/mbstring/variables.rs": {
        "required": ("native_variable::emit_mbstring_accessors(",),
        "forbidden": ("emitter.instruction(", "label_global_c_entry("),
    },
    "src/codegen_support/runtime/arrays/array_merge_recursive.rs": {
        "required": (
            "hash_merge_owners::emit_amr_box_value", "MergeHashOwners::new(", "owners.emit_publish(",
            "owners.emit_adopt_projection(", "owners.emit_retire_projections(", "owners.emit_finish(",
        ),
        "forbidden": ("__rt_amr_free_na", 'instruction("bl __rt_decref_hash")', 'instruction("call __rt_decref_hash")'),
    },
    "src/codegen_support/runtime/arrays/hash_entry_reference.rs": {
        "required": (
            "hash_entry_references::emit(",
            "hash_iter::emit_value_and_resume_iterators(",
        ),
        "production_forbidden": (
            "emitter.instruction(", "emit_iter_resync(", "emit_iter_resync_successor(",
        ),
    },
    "src/codegen_support/runtime/arrays/hash_set.rs": {
        "required": (
            "elephc_memoir::values::hash_set::emit_hash_set(",
            "container_refusal_owner::emit_throw",
        ),
        "production_forbidden": (
            '__rt_hash_set', 'hash_bucket::', 'hash_write_guard::', 'emitter.instruction(',
        ),
    },
    "src/codegen_support/runtime/arrays/array_intersect_hash.rs": {
        "required": (
            "hash_selection_owners::emit_begin(",
            "hash_selection_owners::emit_new_result(",
            "hash_selection_owners::emit_hold_box(",
            "hash_selection_owners::emit_hold_first_string(",
            "hash_selection_owners::emit_hold_second_owner(",
            "hash_selection_owners::emit_retire_operand(",
            "hash_selection_owners::emit_insert_selected(",
            "hash_selection_owners::emit_finish(",
        ),
        "production_forbidden": ("__rt_decref_mixed", "__rt_heap_free", "__rt_str_persist", "__rt_incref"),
    },
    "src/codegen_support/runtime/strings/locale_strtod.rs": {
        "required": ("locale_handle::emit_get_or_create(",),
        "production_forbidden": ('"_elephc_c_locale"', 'bl_c("newlocale")'),
    },
    "src/codegen_support/runtime/objects/mixed_array_set.rs": {
        "required": (
            "slots.emit_discard_empty_cast(", "slots.emit_clear_cell_lease(",
            "slots.emit_retain_heap_cell(", "slots.emit_retire_after_publish(",
            "slots.emit_capture_cast(", "slots.emit_release_value(",
            "OffsetWriteOperands {", "operands.emit_call(", "operands.emit_release_value(",
            "operands.emit_replace_reference_value(",
            "selection.emit_prepare_mixed_write(", ".emit_unique_hash_for_set(", "AttachedHashChild {",
        ),
        "forbidden": (
            'instruction("bl __rt_heap_free_safe")', 'instruction("call __rt_heap_free_safe")',
            "emit_push_call_operand_owner(",
        ),
        "production_forbidden": (
            '"bl __rt_array_to_mixed"', '"call __rt_array_to_mixed"',
            '"bl __rt_hash_ensure_unique"', '"call __rt_hash_ensure_unique"',
            '"bl __rt_decref_mixed"', '"call __rt_decref_mixed"',
            '"bl __rt_decref_any"', '"call __rt_decref_any"',
            '"bl __rt_reference_replace"', '"call __rt_reference_replace"',
            '"bl __rt_mixed_cast_string"', '"call __rt_mixed_cast_string"',
        ),
    },
    "src/codegen_support/runtime/objects/mixed_array_append.rs": {
        "required": ("AttachedArrayOwner(0).emit_publish(", "AttachedArrayOwner(8).emit_publish("),
        "production_forbidden": ("layout::emit_store_mixed_low(",),
    },
    "src/codegen_support/runtime/io/notification.rs": {
        "required": (
            "NotificationOwners::new(", "owners.emit_publish(", "owners.emit_prepare_call(",
            "owners.emit_finish(", "owners.emit_callbacks(",
        ),
        "forbidden": ("notification_owner_offsets(", "emit_publish_notification_owners("),
    },
    "src/codegen_support/runtime/io/file_get_contents_wrapper.rs": {
        "required": ("WrapperReadOwners::new(", "owners.emit_publish_fd(", "owners.emit_close_and_take("),
        "forbidden": ("__rt_exception_guard_owned", "__rt_exception_unguard_owned", "__rt_str_persist"),
    },
    "src/codegen_support/runtime/io/stream_get_contents.rs": {
        "required": (
            "STREAM_INITIAL_CAPACITY",
            "STREAM_READ_CHUNK_BYTES",
            "StreamReadWindow::new(",
            "owners.emit_publish(",
            "owners.emit_detach(",
            "emit_stream_read_callbacks(",
        ),
        "forbidden": (
            "const INITIAL_CAPACITY",
            "const READ_CHUNK",
            "fn stream_window(",
            "WindowSlots {",
        ),
    },
    "src/codegen/lower_inst/builtins/io/context_result_helpers.rs": {
        "required": ("stream_context_owners::STORE_OPTIONS",),
        "forbidden": ("emit_store_options(", "__rt_incref"),
    },
    "src/codegen/lower_inst/builtins/io/stream_context.rs": {
        "required": ("stream_context_owners::STORE_NOTIFICATION",),
        "forbidden": ("emit_legacy_notification_store(",),
    },
    "src/codegen/lower_inst/objects/mixed_property_type_guard.rs": {
        "required": (
            "owned_handoff::emit_persist_owned_string_result(", "owned_handoff::emit_box_persisted_string_result(",
        ),
        "forbidden": ("TOSTRING_FRAME_BYTES", "BOXED_STRING_FRAME_BYTES"),
    },
    "src/codegen/lower_inst/builtins/eval/introspection.rs": {
        "required": (
            "EvalResultWords::emit_initialize_stack(", "EvalResultWords::emit_take_stack_cell(",
            "owned_handoff::emit_consume_eval_string_result(",
        ),
        "forbidden": ("emit_owned_eval_class_name_string(",),
    },
    "src/codegen/lower_inst/builtins/eval/status.rs": {
        "required": (
            "EvalResultWords::emit_take_stack_throwable(",
            "EvalResultWords::emit_take_addressed_throwable(",
            '.extern_symbol("__elephc_eval_scope_release_native_snapshots_v1")',
            "foreign_pending::emit_boxed_call(",
        ),
        "forbidden": ("EvalResultWords::ERROR", "__rt_throwable_take_boxed"),
    },
    "crates/elephc-memoir/src/foreign_pending.rs": {
        "required": (
            "pub fn emit_boxed_call<",
            'emit_call_label("__rt_throwable_box_owned")',
            'emit_call_label("__rt_throwable_take_boxed")',
            "frame_owners::emit_take_stack(",
        ),
    },
    "src/codegen_support/runtime/strings/mbstring/restore.rs": {
        "required_regex": (
            r'(?s)instruction\("cmp r11, 0"\).*instruction\("mov r11, -1"\).*instruction\("cmove rdx, r11"\)',
        ),
    },
    "src/codegen/lower_inst/builtins/eval/calls.rs": {
        "required": ("release_reloaded_eval_snapshots(ctx)", "EvalScopeFlags::NATIVE_RETIRED",
                     "EvalResultWords::emit_take_stack_cell("),
        "forbidden": ("EvalResultWords::VALUE_CELL",),
    },
    "src/codegen/eval_callable_helpers.rs": {
        "required": (
            "EvalResultWords::emit_initialize_stack(",
            "EvalResultWords::emit_take_stack_cell(",
            "EvalResultWords::emit_take_stack_throwable(",
            "CallbackCaptureField",
            "MixedSelectorField",
            "MixedSelectorStorage",
        ),
        "forbidden": (
            "__rt_throwable_take_boxed",
            "FOREIGN_CONTEXT_CAPTURE_OFFSET",
            "CALLBACK_CAPTURE_OFFSET",
            "MIXED_METHOD_TAG_OFFSET",
            "MIXED_METHOD_PAYLOAD_OFFSET",
            "MIXED_RECEIVER_TAG_OFFSET",
            "MIXED_RECEIVER_PAYLOAD_OFFSET",
        ),
    },
    "src/codegen_support/runtime/strings/mbstring/callback/invoke.rs": {
        "required": (
            "EvalResultWords::emit_initialize_stack(",
            "EvalResultWords::emit_take_stack_cell(",
            "EvalResultWords::emit_take_stack_throwable_cell(",
        ),
    },
    "src/codegen_support/runtime/strings/mbstring/input.rs": {
        "required": (
            "frame_owners::emit_take_addressed(",
            "EvalResultWords::emit_discard_stack_error_cell(",
            "mbstring_catalog::emit_load(",
            "EvalResultWords::emit_initialize_stack(",
        ),
        "production_forbidden": (
            "instruction(\"ldr x0, [sp, #64]\")",
            "instruction(\"mov rax, QWORD PTR [rsp + 64]\")",
        ),
        "forbidden": ("\"_mbstring_catalog_array\"",),
    },
    "src/codegen_support/runtime/strings/mbstring/input/objects.rs": {
        "required": ("EvalResultWords::emit_take_stack_cell(",),
    },
    **{
        f"src/codegen/lower_inst/builtins/eval/{adapter}.rs": {
            "required": ("EvalResultWords::emit_take_stack_cell(",),
            "forbidden": ("EvalResultWords::VALUE_CELL",),
        }
        for adapter in ("constructorless", "dynamic_calls", "reflection_class", "symbol_queries")
    },
    **{
        f"src/codegen_support/runtime/eval_bridge/{arch}_casts.rs": {
            "required": ("eval_raw_values::emit(",),
            "forbidden": (
                "__elephc_eval_value_retain_raw_string",
                "__elephc_eval_value_retain_raw_heap_word",
                "__elephc_eval_value_from_raw_heap_word",
            ),
        }
        for arch in ("aarch64", "x86_64")
    },
    "src/codegen_support/runtime/spl/doubly_linked_list.rs": {
        "required": (
            "spl_storage::emit_dll_reset_storage(",
            "spl_storage::emit_dll_destructive_step(",
            "spl_storage::emit_release_rejected_argument(",
            "packed_slots::emit_load_retained_slot(",
            "packed_slots::emit_load_indexed_word(",
        ),
        "forbidden": (
            "__rt_spl_dll_unserialize_clear_loop", "emit_packed_payload(",
            'instruction("bl __rt_incref")', 'instruction("call __rt_incref")',
            'instruction("bl __rt_decref_mixed")', 'instruction("call __rt_decref_mixed")',
        ),
    },
    **{
        f"src/codegen_support/runtime/pdo/pdo_call_{adapter}.rs": {
            "required": (
                "ForeignCleanup::new(", "cleanup.emit_enter(", "cleanup.emit_install_callback(",
                "cleanup.emit_restore_callback(", "cleanup.emit_begin_retirement(",
                "cleanup.emit_retire(", "cleanup.emit_finish(",
            ),
            "forbidden": (
                "emit_discard_caught_exception(", "emit_release_boxed_array(",
                'instruction("bl __rt_decref_mixed")', 'instruction("call __rt_decref_mixed")',
            ),
        }
        for adapter in ("scalar", "agg_step", "agg_final", "collation")
    },
    "src/codegen_support/runtime/callables/is_callable.rs": {
        "required": ("emit_load_method_name_field(", "emit_load_static_method_name_field("),
    },
    "src/codegen/lower_inst/builtins/output_buffering.rs": {
        "required": (
            "DescriptorField::Name",
            "DescriptorField::NameLength",
            "callable_layout::emit_load_kind(",
        ),
    },
    "src/codegen/eval_method_helpers.rs": {
        "required": (
            "TryRecord::ArmFrameAbove(", "TryRecord::Frame(",
            "throwable_storage::emit_load_message_pair(", "throwable_storage::emit_load_code(",
            "mixed_boxing::emit_nullable_object(",
        ),
        "forbidden": ("TRY_HANDLER_JMP_BUF_OFFSET", "_exc_handler_top"),
    },
    "src/codegen/lower_inst/core_closures.rs": {
        "required": (
            "callables::layout::runtime_descriptor_bytes(",
            "callables::layout::emit_load_runtime_capture_word(",
            "frame_cells::emit_promote_local(",
        ),
        "forbidden": ("CALLABLE_DESC_RUNTIME_CAPTURE_OFFSET",),
        "production_forbidden": ('"__rt_reference_cell_new"', '"__rt_property_reference_cell_new"'),
    },
    "crates/elephc-magician/src/interpreter/builtins/registry/callable/ownership.rs": {
        "required": (
            "receiver_owner: RuntimeOwnerSlot",
            "with_runtime_owners(&self.receiver_owner, || inspect(&self.callable))",
            "self.with_rooted_callback(|callback| probe(callback, context, values))",
            "let result = materialize(self.callable, context, values);",
        ),
        "forbidden": (
            "callable: EvaluatedCallable,\n    receiver_owner: Option<RuntimeCellHandle>",
        ),
    },
    "crates/elephc-magician/src/interpreter/builtins/symbols/is_callable.rs": {
        "required": ("Some(receiver) => with_consumed_runtime_cell(", "read_and_release_eval_cell(string,"),
        "production_forbidden": ("values.release(receiver)", "values.release(string)"),
    },
    "crates/elephc-magician/src/interpreter/builtins/symbols/get_class_vars.rs": {
        "required": ("read_and_release_eval_cell(property_names,",),
        "production_forbidden": ("values.release(property_names)",),
    },
    "crates/elephc-magician/src/interpreter/builtins/regex/preg_grep.rs": {
        "required": ("read_and_release_eval_cell(converted,",),
        "production_forbidden": ("values.release(converted)",),
    },
    "crates/elephc-magician/src/interpreter/bytecode/vm/activation.rs": {
        "required": (
            "args.take_at(index)",
            "runtime_opaque_owner::allocate(ElephcEvalScope::new())",
            "finish_runtime_result(",
        ),
        "forbidden": ("Box::new(ElephcEvalScope::new())",),
    },
    "src/codegen_support/runtime/arrays/usort_str.rs": {
        "required": ("emit_packed_sort_range(", "PackedSlotWidth::Pair"),
        "forbidden": (
            "emit_load_packed_byte_offset_word(",
            "emit_load_packed_byte_offset_word_delta(",
            "emit_store_packed_byte_offset_word_delta(",
        ),
    },
    "src/codegen_support/mbstring_query.rs": {
        "required": ("offset_of!(MbNativeQueryV1", "offset_of!(MbNativeCaptureV1"),
        "forbidden": ("for field in [0, 8, 16, 32]",),
    },
    "src/codegen_support/runtime/strings/mbstring/capture_invoke/query_policy.rs": {
        "required": ("offset_of!(MbNativeQueryV1, context)", "CONFIGURATION_OFFSET", "FILTER_OFFSET"),
        "forbidden": ("[x11, #24]", "[x11, #32]", "[r11 + 24]", "[r11 + 32]"),
    },
    "crates/elephc-memoir/src/exception_state.rs": {
        "required_literals": ("bl __rt_throwable_append_previous", "call __rt_throwable_append_previous"),
        "required": (
            "pub const ACTIVE_EXCEPTION: StaticOwnerSlot",
            "pub const HANDLER_CHAIN: StaticRecordHead",
            "pub const CALL_FRAME_CHAIN: StaticRecordHead",
            "pub fn emit_take_to_frame(",
            "pub fn emit_chain_pending_from_frame(",
            "pub fn emit_chain_frame_pending(",
        ),
    },
    "crates/elephc-memoir/src/protected_callback.rs": {
        "required": (
            "activation_records::emit_save_gc_release_suppression(",
            "activation_records::emit_restore_gc_release_suppression(",
            "pub const ARG0: FrameOffset",
            "pub fn emit_enter(",
            "pub fn emit_leave(",
        ),
    },
    "src/codegen_support/runtime/exceptions/deep_cleanup.rs": {
        "required": ("ProtectedCallbackFrame::emit_load_argument(",),
    },
    "src/codegen_support/runtime/eval_bridge/lifecycle.rs": {
        "required": ("ProtectedCallbackFrame::emit_load_argument(",),
    },
    "src/codegen_support/runtime/eval_bridge/output.rs": {
        "required": ("ProtectedCallbackFrame::emit_load_argument(",),
    },
    "src/codegen_support/runtime/eval_bridge/callable_adapter.rs": {
        "required": ("ProtectedCallbackFrame::emit_load_argument(",),
    },
    "src/codegen_support/cdylib.rs": {
        "required": (
            "library_diagnostic::storage()",
            "library_diagnostic::emit_copy_helper(",
            "library_diagnostic::emit_clear(",
            "add_static_storage(storage)",
        ),
        "forbidden": ("_elephc_last_error_buffer", "LAST_ERROR_BUFFER_CAPACITY"),
    },
    "src/codegen_support/cdylib/lifecycle.rs": {
        "required": ("library_diagnostic::emit_load_pointer(",),
        "forbidden": ("_elephc_last_error_present", "_elephc_last_error_buffer"),
    },
    "crates/elephc-magician/src/ffi/scope.rs": {
        "function_sequences": (
            ("__elephc_eval_scope_release_native_snapshots_v1", "scope.take_reloaded_native_snapshots()",
             "RuntimeOwnerOut::replace_pending(slot,", "release_native_owner_batch(owners, earlier)"),
        ),
        "required": (
            "RuntimeOwnerOut::prepare(", ".publish(thrown)",
            "runtime_opaque_owner::publish_new(", "runtime_opaque_owner::reclaim(",
            "scope.take_reloaded_native_snapshots()", "release_native_owner_batch(owners, earlier)",
            "scope.take_native_snapshot(",
        ),
        "forbidden_regex": (r"\*throwable\s*=", r"\*slot\b", r"RuntimeOwnerOut::prepare\(slot\)"),
        "production_forbidden": ("Box::new(", "Box::into_raw(", "Box::from_raw("),
    },
    "crates/elephc-magician/src/ffi/callables.rs": {
        "required": ("RuntimeOwnerOut::prepare(", "out.publish(bound)", "with_replaced_runtime_cell("),
        "forbidden_regex": (r"\*out\s*=",),
    },
    "crates/elephc-magician/src/ffi/object_introspection.rs": {
        "required": ("with_replaced_runtime_cell(", "with_consumed_runtime_cell(",),
        "forbidden": ("eval_object_class_name_inner(context, boxed.as_ptr()",),
    },
    "crates/elephc-magician/src/ffi/dynamic_destructors.rs": {
        "required": (
            "outcome, [&receiver], CleanupErrorPolicy::First, values",
            "RuntimeOwnerOut::prepare(", "EvalPropertyWriteWords::prepare(",
            "throwable_out.publish_optional(thrown)", "target.publish_optional(output)",
            "with_runtime_owners(", "finish_owner_cleanup(",
        ),
        "forbidden": ("value_block.add(", "value_block.byte_add("),
        "forbidden_regex": (r"\*(?:throwable_out|clone_out)\s*=",),
    },
    "crates/elephc-magician/src/interpreter/argument_value_owners.rs": {
        "required": ("RuntimeArgumentCleanupOwner", "associate_unpacked_argument_owners("),
        "forbidden": ("VecDeque",),
    },
    "src/codegen/lower_inst/exception_instructions.rs": {
        "required": ("TryRecord::Frame(", "activation_records::emit_restore_frame_try_handler("),
        "forbidden": ("TRY_HANDLER_JMP_BUF_OFFSET", "_exc_handler_top"),
    },
    "src/codegen/lower_inst/objects/runtime_property_writes.rs": {
        "required": (
            "TryRecord::Stack(", "emit_restore_sp_try_handler(",
            "WriteWords::emit_retire_value(", "WriteWords::emit_throw_after_retiring_value(",
            "layout::emit_load_mixed_low(",
        ),
        "forbidden": (
            "TRY_HANDLER_JMP_BUF_OFFSET", "_exc_handler_top",
            'emit_load_from_address(ctx.emitter, "x0", box_reg, 8)',
            'emit_load_from_address(ctx.emitter, "rdi", box_reg, 8)',
        ),
    },
    "src/codegen_support/runtime/arrays/array_set_callable.rs": {
        "required": ("elephc_memoir::values::array_set_refcounted::emit_array_set_callable",),
        "forbidden": (".instruction(",),
    },
    "src/ir_lower/stmt/array_write_core.rs": {
        "required_regex": (
            r"(?s)fn emit_indexed_array_set\([^{}]*\)\s*\{.*?pin_in_flight_owners\(.*?Op::ArraySet.*?unpin_in_flight_owners\(",
        ),
    },
    "src/codegen_support/runtime/generators/coro.rs": {
        "required": (
            "GeneratorYieldKey::emit_stage(",
            "GeneratorYieldKey::emit_take(",
            "layout::emit_load_mixed_low(",
            "coroutine_storage::emit_ignore_switch_result(",
            "GeneratorOwner::Return.emit_tail_retain(",
        ),
        "forbidden": (
            'instruction("ldr x10, [x0, #8]")',
            'instruction("mov r10, QWORD PTR [rdi + 8]")',
        ),
        "production_forbidden": (
            '"bl __rt_decref_mixed"', '"call __rt_decref_mixed"', '"b __rt_incref"', '"jmp __rt_incref"',
        ),
    },
    "src/codegen/lower_inst/builtins/strings/mbstring/mbstring_fast.rs": {
        "required": (
            "result_projection::emit_retain_string_result(",
            "result_projection::emit_string_length_and_release(",
            "result_projection::emit_boxed_array_length_and_release(",
            "result_projection::emit_array_length_and_release(",
            "result_projection::emit_unbox_boxed_int(",
            "result_projection::emit_boxed_string_length(",
        ),
        "production_forbidden": ('"__rt_incref"', '"__rt_decref_any"', '"bl __rt_decref_any"', '"call __rt_decref_any"'),
    },
    "src/codegen_support/runtime/eval_bridge/aarch64_clone.rs": {
        "required": (
            "object_clone_slots::emit_boxed_slot_count(",
            "object_clone_slots::emit_boxed_dynamic_hash(",
            "layout::emit_load_mixed_low(",
        ),
        "forbidden": (
            "emitter.label(\"__rt_object_clone_shallow_boxed_dyn\")",
            "instruction(\"lsr x12, x12, #4\")",
            "instruction(\"ldr x9, [x0, #8]\")",
        ),
    },
    "src/codegen_support/runtime/eval_bridge/x86_64_clone.rs": {
        "required": (
            "object_clone_slots::emit_boxed_slot_count(",
            "object_clone_slots::emit_boxed_dynamic_hash(",
            "layout::emit_load_mixed_low(",
        ),
        "forbidden": (
            "emitter.label(\"__rt_object_clone_shallow_boxed_dyn_x86\")",
            "instruction(\"shr r10, 4\")",
            "instruction(\"mov r10, QWORD PTR [rdi + 8]\")",
        ),
    },
    "src/codegen_support/runtime/system/unserialize/decoder_x86_64.rs": {
        "required": (
            "incomplete_object::emit_load_property_hash(",
            "incomplete_object::emit_store_property_hash(",
            "scoped_owners::emit_load_unserialize_state(",
            "scoped_owners::emit_store_unserialize_state(",
            "reference_registry::emit_reserve_slot(",
            "reference_registry::emit_branch_if_slot_out_of_range(",
            "reference_registry::emit_clear_slot(",
            "reference_registry::emit_store_slot(",
            "reference_registry::emit_load_count(",
            "reference_registry::emit_load_slot(",
            "wire_reference_state::emit_load(",
            "wire_reference_state::emit_store(",
            "layout::emit_load_mixed_tag(",
            "layout::emit_load_mixed_low(",
        ),
        "forbidden": (
            'instruction("mov r10, QWORD PTR [r9]")',
            'instruction("mov r9, QWORD PTR [r9 + 8]")',
            '"QWORD PTR [r9]",',
        ),
        "production_forbidden": (
            '"_unser_count"', '"_unser_values"', '"_unser_depth"',
            '"_unser_legacy_active"', "{PROPERTY_HASH}",
        ),
    },
    "src/codegen_support/runtime/system/unserialize/decoder_aarch64.rs": {
        "required": (
            "incomplete_object::emit_load_property_hash(",
            "incomplete_object::emit_store_property_hash(",
            "scoped_owners::emit_load_unserialize_state(",
            "scoped_owners::emit_store_unserialize_state(",
            "reference_registry::emit_reserve_slot(",
            "reference_registry::emit_branch_if_slot_out_of_range(",
            "reference_registry::emit_clear_slot(",
            "reference_registry::emit_store_slot(",
            "reference_registry::emit_load_count(",
            "reference_registry::emit_load_slot(",
            "wire_reference_state::emit_load(",
            "wire_reference_state::emit_store(",
            "layout::emit_load_mixed_tag(",
            "layout::emit_load_mixed_low(",
        ),
        "forbidden": (
            'instruction("ldr x10, [x13]")',
            'instruction("ldr x13, [x13, #8]")',
        ),
        "production_forbidden": (
            '"_unser_count"', '"_unser_values"', '"_unser_depth"',
            '"_unser_legacy_active"', "{PROPERTY_HASH}",
        ),
    },
    "src/codegen_support/runtime/system/unserialize/custom.rs": {
        "required": ("serializable::emit_retire_hydration_result(",
                     "incomplete_object::emit_store_property_hash("),
        "production_forbidden": ('"__rt_heap_free_safe"', '"__rt_unser_custom_return_string"'),
    },
    "src/codegen_support/runtime/system/serialize/custom.rs": {
        "required": ("serializable::emit_retire_serialized_value(",),
        "production_forbidden": ('"__rt_heap_free_safe"', '"__rt_serializable_raw_cleanup"'),
    },
    "src/codegen_support/runtime/system/unserialize/context.rs": {
        "required": (
            "reference_registry::snapshot_storage()",
            "reference_registry::emit_clear_count(",
            "scoped_owners::emit_load_unserialize_state(",
            "scoped_owners::emit_store_unserialize_state(",
            "scoped_owners::emit_clear_unserialize_state(",
            "wire_reference_state::emit_load(",
        ),
        "production_forbidden": (
            "UNSERIALIZE_CAPACITY",
            '"_unser_count"', '"_unser_values"', '"_unser_depth"',
            '"_unser_allowed_mode"', '"_unser_allowed_list"',
            '"_unser_allowed_list_mixed"', '"_unser_active"', '"_unser_context"',
            '"_unser_legacy_active"',
        ),
    },
    "src/codegen_support/runtime/system/unserialize/temporaries.rs": {
        "required": (
            "scoped_owners::emit_defer_unserialize_data(",
            "scoped_owners::emit_detach_unserialize_data(",
            "scoped_owners::emit_finish_unserialize_data(",
        ),
        "production_forbidden": (
            '"_unser_temporaries"', '"_unser_active"', '"__rt_unserialize_finish_data"',
        ),
    },
    "src/codegen_support/runtime/system/unserialize/legacy_context.rs": {
        "required": ("scoped_owners::emit_promote_unserialize_data(",),
        "production_forbidden": ('"_unser_temporaries"', '"_unser_active"'),
    },
    "src/codegen_support/runtime/system/unserialize/property_cleanup.rs": {
        "required": ("hydration_owners::unserialize_context(",),
        "production_forbidden": ('"_unser_active"',),
    },
    "src/codegen_support/runtime/fibers/api/arm64.rs": {
        "function_sequences": (
            ("emit_throw_state_error", "throwable_storage::emit_allocate(",
             "throwable_storage::emit_default_code(", "throwable_storage::emit_empty_previous(",
             "emit_throwable_creation_line_from_call_site(", "ACTIVE_EXCEPTION.emit_publish("),
        ),
        "required": ("scoped_owners::emit_load_unserialize_state(",),
        "production_forbidden": ('"_unser_active"',),
    },
    "src/codegen_support/runtime/fibers/api/x86_64.rs": {
        "function_sequences": (
            ("emit_throw_state_error_x86_64", "throwable_storage::emit_allocate(",
             "throwable_storage::emit_default_code(", "throwable_storage::emit_empty_previous(",
             "emit_throwable_creation_line_from_call_site(", "ACTIVE_EXCEPTION.emit_publish("),
        ),
        "required": ("scoped_owners::emit_load_unserialize_state(",),
        "production_forbidden": ("_unser_active",),
    },
    "src/codegen_support/runtime/objects/object_not_array.rs": {
        "required": (
            "builtin_diagnostic_frame::emit_snapshot(",
            "builtin_diagnostic_frame::emit_associate(",
            "sentinels::emit_builtin_throwable_default_fields(",
            "concat_scratch::emit_persist_concat_suffix(",
        ),
    },
    "src/codegen_support/runtime/system/serialize/magic_result.rs": {
        "required": (
            "throwable_storage::emit_error_with_auxiliary_zero(",
            "sentinels::emit_throwable_creation_line_from_call_site,",
        ),
    },
    "src/codegen/lower_inst/builtins/io/pgsql_legacy.rs": {
        "required": (
            "ResourceKind::PGSQL_OBJECT_FIRST",
            "ResourceKind::PGSQL_OBJECT_LAST",
            "emit_compare_pgsql_object_range(",
            "layout::emit_load_mixed_low(",
            "layout::emit_load_mixed_high(",
        ),
        "forbidden": (
            'instruction("cmp x3, #11")',
            'instruction("cmp rcx, 14")',
            'instruction("sub x10, x10, #11")',
            'instruction("sub r10, 11")',
        ),
    },
    "src/codegen_support/runtime/exceptions/uncaught_report.rs": {
        "function_sequences": (
            ("emit_report_uncaught_exception", "ACTIVE_EXCEPTION.emit_load(", 'instruction("bl __rt_throwable_capture_trace")'),
            ("emit_report_uncaught_exception_x86_64", "ACTIVE_EXCEPTION.emit_load(", 'instruction("call __rt_throwable_capture_trace")'),
        ),
        "required": ("builtin_diagnostic_frame::emit_branch_if_unavailable(",),
    },
    "src/codegen_support/runtime/system/preg_replace_callback.rs": {
        "required": (
            "OwnedOutputWindow::new(", "output.emit_ensure(", "CallbackOwners::new(",
            "owners.emit_finish_matching(", "owners.emit_abort(",
            "offset_pairs::emit_scale_index(", "offset_pairs::Field::End.emit_load(",
        ),
        "forbidden": (
            'instruction("bl __rt_preg_cb_ensure")',
            'instruction("call __rt_preg_cb_ensure")',
            "native_words::emit_release_stack_vector(",
        ),
    },
    "src/codegen_support/runtime/system/preg_match.rs": {
        "required": (
            "offset_pairs::PAIR_SIZE", "offset_pairs::emit_scale_index(",
            "offset_pairs::Field::Start.emit_zero(", "offset_pairs::Field::End.emit_load(",
        ),
    },
    "src/codegen_support/runtime/system/preg_match_all.rs": {
        "required": ("offset_pairs::PAIR_SIZE", "offset_pairs::Field::End.emit_store("),
    },
    "src/codegen_support/runtime/system/preg_replace.rs": {
        "required": (
            "offset_pairs::PAIR_SIZE", "offset_pairs::emit_load_stack_indexed(",
            "offset_pairs::Field::End.stack_offset(",
        ),
    },
    "src/codegen_support/runtime/system/preg_split.rs": {
        "required": (
            "offset_pairs::emit_scale_index(", "offset_pairs::Field::End.emit_store(",
            "offset_pairs::Field::End.emit_load(", "emit_allocate_capture_array(",
            "CaptureRowOwner::Stack(", ".emit_append_and_retire(", "emit_release_capture_row(",
        ),
        "production_forbidden": ("__rt_array_new", "__rt_array_push_refcounted", "__rt_decref_mixed", "__rt_decref_array"),
    },
    "crates/elephc-magician/src/ffi/ob_handlers.rs": {
        "required": ("RuntimeOwnerOut::prepare(", "result_out.publish(", "thrown_out.publish("),
        "forbidden_regex": (r"request\.(?:result|thrown)\s*=", r"\*thrown\s*="),
    },
    "crates/elephc-magician/src/ffi/util.rs": {
        "required": (
            "ElephcEvalResult::clear_output(", "ElephcEvalResult::publish_owned_or_retire(",
            "publish_outcome(outcome, out, release_scope_cell)",
        ),
        "forbidden_regex": (r"(?:\(\*out\)|out)\.(?:kind|value_cell|error)\s*=",),
    },
    "crates/elephc-magician/src/ffi/function_calls.rs": {
        "required": ("owner_layout::decode_borrowed_cells(",),
        "forbidden": ("slice::from_raw_parts(args",),
    },
    "crates/elephc-magician/src/ffi/object_construction.rs": {
        "required": ("owner_layout::decode_borrowed_cells(",),
        "forbidden": ("slice::from_raw_parts(args",),
    },
    "crates/elephc-magician/src/ffi/symbols.rs": {
        "required": ("EvalOutcome::Value(result)",),
        "forbidden_regex": (r"\(\*out\)\.(?:kind|value_cell|error)\s*=",),
    },
    "src/codegen_support/runtime/objects/native_debug.rs": {
        "required": (
            "DebugSnapshotSlot", "emit_link_call_operand_custom_cleanup_at_stack(",
            "emit_debug_snapshot_visitor(", "emit_retire_debug_snapshot(",
        ),
        "forbidden": ("emit_push_call_operand_owner(",),
    },
    "src/codegen_support/cdylib/phpext.rs": {
        "required": (
            "REPLACEMENT_OWNER_STORAGE.storage(", "REPLACEMENT_OWNER_STORAGE.emit_begin_export(",
            "REPLACEMENT_OWNER_STORAGE.emit_end_export(",
        ),
    },
    "src/codegen_support/runtime/exceptions/chain.rs": {
        "required": (
            "emit_native_chain_adoption(",
            "REPLACEMENT_OWNER_STORAGE.emit_selector_arguments(",
        ),
    },
    "crates/elephc-magician/src/ffi/scope_owners.rs": {
        "required": ("RuntimeOwnerVisitor", "MIXED_OWNER_DESCRIPTOR"),
        "forbidden": ("type OwnerVisitor =", "visitor(slot, 0, context)"),
    },
    "src/codegen_support/runtime/objects/stdclass.rs": {
        "required": (
            "object_storage::emit_load_declared_object_bytes(",
            "object_storage::emit_dynamic_hash_address(",
            "object_storage::emit_store_dynamic_hash(",
        ),
        "forbidden": (
            "obj+8",
            'instruction("mov x0, #16")',
            'instruction("mov rax, 16")',
            'instruction("add x0, x0, #8")',
            'instruction("add rdi, 8")',
        ),
    },
    "src/codegen/lower_inst/builtins/io/stream_buckets.rs": {
        "required": ("layout::emit_load_mixed_low(",),
        "forbidden": (
            'instruction("ldr x0, [x0, #8]")',
            'instruction("ldr x9, [x0, #8]")',
            'instruction("mov rax, QWORD PTR [rax + 8]")',
            'instruction("mov r10, QWORD PTR [rax + 8]")',
        ),
    },
    "src/codegen/lower_inst/builtins/io/stream_bucket_arch.rs": {
        "production_forbidden": (
            "emit_publish_appended_owner(",
            "__rt_array_push_int",
        ),
        "required": (
            "packed_slots::emit_box_appended_array(",
            "layout::emit_load_mixed_low(",
        ),
        "forbidden": (
            'emit_load_from_address(ctx.emitter, "x0", "x0", 8)',
            'emit_load_from_address(ctx.emitter, "rax", "rax", 8)',
            'instruction("ldr x0, [x0, #8]")',
            'instruction("ldr x9, [x0, #8]")',
            'instruction("mov rax, QWORD PTR [rax + 8]")',
            'instruction("mov r10, QWORD PTR [rax + 8]")',
        ),
    },
    "src/codegen/lower_inst/builtins/arrays/boxed_mutation.rs": {
        "required": ("layout::emit_load_mixed_low(", "boxed_array::emit_install_stacked_payload("),
        "production_forbidden": ('"__rt_decref_any"',),
        "forbidden": (
            'instruction("ldr x0, [x0, #8]")',
            'instruction("mov rax, QWORD PTR [rax + 8]")',
        ),
    },
    "src/codegen/lower_inst/builtins/arrays/sort_dispatch.rs": {
        "required": ("mixed_transfer::emit_owned_callback_box_cast_to_int(",),
        "production_forbidden": ('"__rt_decref_mixed"',),
    },
    "src/codegen/lower_inst/builtins/arrays/map_dispatch.rs": {
        "required": (
            "callback_environment::emit_boxed_input_wrapper(",
            "callback_environment::emit_release_descriptor_preserving_result(",
            "callback_environment::emit_store_entry(",
        ),
        "production_forbidden": ('"bl __rt_decref_mixed"', '"call __rt_decref_mixed"'),
    },
    "src/codegen/lower_inst/builtins/arrays/callback_wrapper_emit.rs": {
        "required": (
            "callback_environment::emit_reserve_one_slot(",
            "callback_environment::emit_store_entry(",
            "callback_environment::emit_environment_arg(",
        ),
    },
    "crates/elephc-magician/src/interpreter/builtins/string/strstr.rs": {
        "required": ("with_eval_operands(", "eval_string_search_operands("),
        "production_forbidden": ("eval_expr(",),
    },
    "crates/elephc-magician/src/interpreter/builtins/string/stristr.rs": {
        "required": ("eval_string_search_operands(",),
        "production_forbidden": ("eval_expr(",),
    },
    "src/phpext/producer.rs": {
        "required": (
            "HOSTED_ACTIVATION_IMAGE_SUPPORT", "HOSTED_TRANSPORT_STORAGE_SUPPORT",
            "HOSTED_OBJECT_INDEX_SUPPORT", "HOSTED_OBJECT_OWNERS_SUPPORT", "HOSTED_RETIREMENT_SUPPORT",
        ),
        "required_literals": ("ep_state_shutdown();",),
        "production_forbidden": ("free(ep_template)", 'include_str!("objects_index.c")'),
    },
    "src/phpext/prune.rs": {
        "required": ("HOSTED_ACTIVATION_IMAGE_SUPPORT", "HOSTED_RETIREMENT_SUPPORT"),
    },
    "crates/elephc-memoir/src/interop/hosted_retirement.c": {
        "required": (
            "ep_call_new(", "ep_reserve_host_retirement(", "ep_retire_host_exception(",
            "ep_retired_host_exception *volatile retired", "ep_parked_host_exception *volatile parked",
            "ep_retired_host_exceptions_abandon(retired)", "ep_parked_host_exceptions_abandon(parked)",
            "ep_push_parked_host_exception(", "ep_take_parked_host_exception(",
            "ep_replace_host_exception(", "*slot = replacement;",
            "ep_parked_host_exceptions_release_or_abandon(", "zend_catch",
            "ep_transport_drop(", "ep_state_drop_image(", "ep_host_output_release(",
        ),
    },
    "src/phpext/activation.c": {
        "required": (
            "ep_call_new(", "ep_reserve_host_retirement(&reserved", "ep_retire_host_exception(&reserved",
            "ep_state_initialize(", "ep_state_new_image(", "ep_state_checkpoint(", "ep_state_copy_image(",
            "ep_state_drop_image(", "ep_host_output_capture(", "ep_host_output_park_warning(",
            "ep_host_output_resume_warning(",
            "ep_parked_host_exceptions_release_or_abandon(&call->parked_host_exceptions)",
            "ep_push_parked_host_exception(&call->parked_host_exceptions)",
            "ep_take_parked_host_exception(&call->parked_host_exceptions)",
            "ep_replace_host_exception(&predecessor->exception, parked.exception)",
        ),
        "production_forbidden": (
            "elephc_state_begin", "elephc_state_zero_begin", "free(EP_GLOBAL(snapshot))",
            "free(@IDENT@_globals->snapshot)", "realloc(call->output", "parked_warning_buffer",
            "sizeof(*parked)",
        ),
    },
    "src/phpext/transport.c": {
        "required": ("ep_transport_allocate(",),
        "production_forbidden": (
            "typedef struct ep_allocation", "offsetof(ep_allocation, bytes)", "parked_warning_buffer",
            "static void ep_call_destroy(", "static void ep_call_abandon_chain(",
        ),
    },
    "src/phpext/objects_host.c": {
        "required": (
            "ep_object_index_discard_empty(&request->native)", "ep_object_index_discard_empty(&request->wrappers)",
            "ep_state_drop_image(", "ep_object_index_discard_empty(", "ep_push_object_value(",
            "ep_retire_object_values(", "ep_drop_object_request(", "ep_swap_staged_object_value(",
            "ep_bind_object_wrapper(", "ep_unbind_object_wrapper(", "ep_retain_object_wrapper_root(",
            "ep_stage_object_wrapper_root(",
        ),
        "production_forbidden": (
            "zval_ptr_dtor(", "GC_ADDREF(", "ep_object_index_insert(", "ep_object_index_remove(",
            "ep_object_index_destroy(",
        ),
    },
    "src/phpext/objects_registry.c": {
        "required": ("ep_transport_drop_charged(", "ep_new_object_request(", "ep_stage_object_lease(", "ep_object_unlink("),
        "production_forbidden": ("allocation->next", "ep_object_index_insert("),
    },
    "src/phpext/objects_lifecycle.c": {
        "required": ("ep_unbind_object_wrapper(", "zend_object_std_dtor("),
        "production_forbidden": ("ep_object_index_remove(", "lease->wrapper = NULL"),
    },
    "crates/elephc-memoir/src/interop/hosted_object_owners.c": {
        "required": (
            "ep_object_index_insert(&request->native", "ep_object_index_insert(&lease->request->wrappers",
            "ep_take_object_value(request, owner, &retired)", "zval_ptr_dtor(&retired)",
            "ep_object_index_destroy(&request->native)", "ep_object_index_destroy(&request->wrappers)",
        ),
    },
    "src/codegen/lower_inst/builtins/json.rs": {
        "required": ("object_storage::emit_load_dynamic_hash(",),
        "forbidden": (
            'instruction("ldr x0, [x0, #8]")',
            'instruction("mov rax, QWORD PTR [rax + 8]")',
        ),
    },
}


@dataclass(frozen=True)
class Finding:
    """One actionable boundary violation with a stable category."""
    code: str
    location: str
    message: str


def audit_metadata(metadata: dict, root: Path) -> list[Finding]:
    """Validate all workspace production edges, including aliases and target cfgs."""
    findings: list[Finding] = []
    root = root.resolve()
    if Path(metadata["workspace_root"]).resolve() != root:
        return [Finding("workspace", str(root), "Cargo metadata belongs to another workspace")]
    members = set(metadata["workspace_members"])
    packages = [p for p in metadata["packages"] if p["id"] in members]
    expected = root / "crates/elephc-memoir/Cargo.toml"
    matches = [p for p in packages if p["name"] == MEMOIR and Path(p["manifest_path"]).resolve() == expected]
    if len(matches) != 1:
        return [Finding("package", str(expected), "expected one local Memoir workspace package")]
    memoir = matches[0]
    loc = str(expected.relative_to(root))
    dependencies = memoir["dependencies"]
    if (len(dependencies) != 1 or dependencies[0]["name"] != "libc"
            or not dependencies[0].get("optional")
            or any(dependencies[0].get(key) is not None for key in ("kind", "target", "rename", "path"))):
        findings.append(Finding("dependency", loc, "Memoir may depend only on optional registry libc for the runtime feature"))
    if memoir["features"] != {"default": [], "codegen": [], "runtime": ["dep:libc"]}:
        findings.append(Finding("features", loc, "Memoir must isolate dependency-free codegen from the opt-in libc runtime"))
    if memoir.get("links") is not None:
        findings.append(Finding("native-link", loc, "Memoir must not declare a native links library"))
    library = [t for t in memoir["targets"] if Path(t["src_path"]).resolve() == expected.parent / "src/lib.rs"]
    if (len(library) != 1 or library[0]["crate_types"] != ["rlib"]
            or any(set(t["crate_types"]) - {"rlib", "bin"} for t in memoir["targets"])):
        findings.append(Finding("crate-type", loc, "Memoir must produce only an ordinary rlib, never a native library"))
    if any(set(t["kind"]) & {"custom-build", "bin"} for t in memoir["targets"]):
        findings.append(Finding("native-build", loc, "Memoir must not have a build script or binary target"))
    compiler = [p for p in packages if Path(p["manifest_path"]).resolve() == root / "Cargo.toml"]
    if len(compiler) != 1:
        return findings + [Finding("compiler", "Cargo.toml", "expected one root compiler package")]
    compiler = compiler[0]
    magician_manifest = root / "crates" / MAGICIAN / "Cargo.toml"
    magicians = [p for p in packages if p["name"] == MAGICIAN
                 and Path(p["manifest_path"]).resolve() == magician_manifest]
    if len(magicians) != 1:
        return findings + [Finding("magician-link", str(magician_manifest), "expected one local Magician workspace package")]
    consumers = {compiler["id"]: ("codegen", "compiler-link"), magicians[0]["id"]: ("runtime", "magician-link")}
    by_path = {Path(p["manifest_path"]).resolve().parent: p["id"] for p in packages}
    by_name = {p["name"]: p["id"] for p in packages}
    graph: dict[str, list[str]] = {}
    for package in packages:
        edges = []
        direct_memoir = []
        for dependency in package["dependencies"]:
            if dependency.get("kind") is not None:
                continue  # Build/dev consumers are host tools, not generated-program dependencies.
            path = dependency.get("path")
            target = by_path.get(Path(path).resolve()) if path else by_name.get(dependency["name"])
            # Cargo's name is canonical even when rename changes the Rust dependency identifier.
            if dependency["name"] == MEMOIR:
                target = memoir["id"]
            if target:
                edges.append(target)
            if target == memoir["id"]:
                direct_memoir.append(dependency)
        graph[package["id"]] = edges
        if package["id"] in consumers:
            feature, code = consumers[package["id"]]
            if (len(direct_memoir) != 1 or direct_memoir[0].get("optional")
                    or direct_memoir[0].get("target") is not None
                    or Path(direct_memoir[0].get("path") or ".").resolve() != expected.parent
                    or direct_memoir[0].get("uses_default_features") is not False
                    or direct_memoir[0].get("features") != [feature]):
                manifest = str(Path(package["manifest_path"]).relative_to(root))
                findings.append(Finding(code, manifest, f"expected a direct local Memoir dependency with only {feature} enabled"))

    def reaches_memoir(start: str) -> bool:
        """Handle cycles without hiding indirect production consumers."""
        pending = list(graph.get(start, []))
        visited = set()
        while pending:
            item = pending.pop()
            if item == memoir["id"]:
                return True
            if item not in visited:
                visited.add(item)
                pending.extend(graph.get(item, []))
        return False

    for package in packages:
        if package["id"] != memoir["id"] and package["id"] not in consumers and reaches_memoir(package["id"]):
            findings.append(Finding("runtime-consumer", package["name"], "production dependency reaches Memoir outside the compiler and Magician"))
    return findings


@dataclass(frozen=True)
class Token:
    """An identifier or punctuation token outside Rust comments and literals."""
    text: str
    line: int
    start: int
    end: int


RUST_RAW_STRING_OPEN = re.compile(r'(?:br|cr|r)(#*)"')
RUST_IDENTIFIER = re.compile(r'(?:r#)?([A-Za-z_][A-Za-z0-9_]*)')


@dataclass(frozen=True)
class RustSource:
    """One lexical view for token, contract and assembly audits."""
    tokens: tuple[Token, ...]
    comments: tuple[tuple[int, int], ...]
    literals: tuple[tuple[int, int], ...]


def rust_tokens(source: str) -> tuple[Token, ...]:
    """Read identifiers and punctuation outside comments and literals."""
    return scan_rust(source).tokens


@lru_cache(maxsize=8)
def scan_rust(source: str) -> RustSource:
    """Track nested comments, escaped/raw strings, chars and lifetime punctuation."""
    tokens, comments, literals = [], [], []
    i = 0
    line = 1
    while i < len(source):
        start = i
        if source[i].isspace():
            line += source[i] == "\n"
            i += 1
            continue
        if source.startswith("//", i):
            end = source.find("\n", i)
            i = len(source) if end < 0 else end
            comments.append((start, i))
            continue
        if source.startswith("/*", i):
            depth = 1
            i += 2
            while depth and i < len(source):
                if source.startswith("/*", i):
                    depth += 1
                    i += 2
                elif source.startswith("*/", i):
                    depth -= 1
                    i += 2
                else:
                    i += 1
            if depth:
                raise ValueError("unterminated Rust block comment")
            comments.append((start, i))
            line += source[start:i].count("\n")
            continue
        raw = RUST_RAW_STRING_OPEN.match(source, i)
        if raw:
            terminator = '"' + raw.group(1)
            end = source.find(terminator, raw.end())
            if end < 0:
                raise ValueError("unterminated Rust raw string")
            i = end + len(terminator)
            literals.append((start, i))
            line += source[start:i].count("\n")
            continue
        prefix = 1 if source.startswith(('b"', 'c"'), i) else 0
        if source[i + prefix:i + prefix + 1] == '"':
            i += prefix + 1
            while i < len(source):
                if source[i] == "\\":
                    i += 2
                elif source[i] == '"':
                    i += 1
                    break
                else:
                    i += 1
            else:
                raise ValueError("unterminated Rust string")
            literals.append((start, i))
            line += source[start:i].count("\n")
            continue
        char_start = i + 1 if source.startswith("b'", i) else i
        if source[char_start:char_start + 1] == "'":
            char_end = char_start + 2
            if source[char_start + 1:char_start + 2] == "\\":
                char_end = char_start + 3
                if source[char_start + 2:char_start + 4] == "u{":
                    close = source.find("}", char_start + 4)
                    char_end = close + 1 if close >= 0 else len(source)
                elif source[char_start + 2:char_start + 3] == "x":
                    char_end = char_start + 5
            if source[char_end:char_end + 1] == "'":
                i = char_end + 1
                continue
            # A lifetime is punctuation followed by an identifier, not a character literal.
        ident = RUST_IDENTIFIER.match(source, i)
        if ident:
            tokens.append(Token(ident.group(1), line, start, ident.end()))
            i = ident.end()
            continue
        if source.startswith("::", i):
            tokens.append(Token("::", line, start, i + 2))
            i += 2
        else:
            tokens.append(Token(source[i], line, start, i + 1))
            i += 1
    return RustSource(tuple(tokens), tuple(comments), tuple(literals))


RUST_ESCAPE = re.compile(r"\\(x[0-9a-fA-F]{2}|u\{[0-9a-fA-F_]+\}|\n\s*|.)")
CONCAT_OPEN = r"\bconcat\s*!\s*[(\[{]\s*"
CONCAT_SUFFIX = re.compile(r"(?:" + CONCAT_OPEN + r")+$")


def decode_escape(match: re.Match) -> str:
    """Decode Rust string escapes for emitted assembly, without decoding raw strings."""
    token = match[1]
    if token.startswith("x") and len(token) == 3:
        return chr(int(token[1:], 16))
    if token.startswith("u{"):
        return chr(int(token[2:-1].replace("_", ""), 16))
    if token.startswith("\n"):
        return ""
    return {"n": "\n", "r": "\r", "t": "\t", "0": "\0"}.get(token, token)


def concat_exits(prefix: str) -> int | None:
    """Count nested closing delimiters followed by a comma in one linear pass."""
    closed = 0
    comma = False
    for ch in prefix:
        if ch.isspace():
            continue
        if ch == "," and not comma:
            comma = True
        elif ch in ")}]":
            closed += 1
            comma = False
        else:
            return None
    return closed if comma else None


def rust_string_literals(source: str) -> list[tuple[str, int]]:
    """Fold static nested concat! operands, retaining the first literal's source offset."""
    parsed = scan_rust(source)
    source = mask_ranges(source, parsed.comments)
    result = []
    previous_end = depth = 0
    for start, end in parsed.literals:
        opening = source.index('"', start, end) + 1
        closing = source.rindex('"', opening, end)
        body = source[opening:closing]
        if "\\" in body and "r" not in source[start:opening]:
            body = RUST_ESCAPE.sub(decode_escape, body)
        gap = source[previous_end:start]
        nested = CONCAT_SUFFIX.search(gap)
        prefix = gap[:nested.start()] if nested else gap
        entered = nested.group().count("concat") if nested else 0
        # A comma may separate sibling nested invocations inside the same concat!.
        exited = concat_exits(prefix) if depth else None
        if exited is not None and depth > exited:
            previous, offset = result.pop()
            result.append((previous + body, offset))
            depth += entered - exited
        else:
            depth = entered
            result.append((body, opening))
        previous_end = end
    return result


def disabled_in_production(expr: tuple[str, ...]) -> bool:
    """Evaluate test=false, leaving feature and target predicates unknown."""
    def evaluate(parts):
        if parts in (("test",), ("false",)):
            return False
        if parts == ("true",):
            return True
        if len(parts) < 3 or parts[1] != "(" or parts[-1] != ")":
            return None
        values = []
        start, depth = 2, 0
        for index in range(2, len(parts)):
            token = parts[index]
            if not depth and token in (",", ")"):
                if index > start:
                    values.append(evaluate(parts[start:index]))
                start = index + 1
            depth += (token == "(") - (token == ")")
        if parts[0] == "not" and len(values) == 1 and values[0] is not None:
            return not values[0]
        if parts[0] == "all":
            return False if False in values else None if None in values else True
        if parts[0] == "any":
            return True if True in values else None if None in values else False
        return None

    return evaluate(expr) is False


@lru_cache(maxsize=32)
def without_cfg_test_items(source: str) -> str:
    """Blank cfg(test) items while preserving source line numbers for diagnostics."""
    tokens = rust_tokens(source)
    ranges = []
    index = 0
    while index < len(tokens):
        if tokens[index].text != "#":
            index += 1
            continue
        if tuple(t.text for t in tokens[index:index + 3]) not in (("#", "[", "cfg"), ("#", "[", "test"), ("#", "[", "cfg_attr")):
            index += 1
            continue
        close = index + 3
        while close < len(tokens) and tokens[close].text != "]":
            close += 1
        attr = tuple(t.text for t in tokens[index + 2:close])
        if attr[:2] == ("cfg_attr", "("):
            depth = 0
            for j in range(2, len(attr) - 1):
                if attr[j] == "," and not depth:
                    if disabled_in_production(("not", "(") + attr[2:j] + (")",)):
                        attr = attr[j + 1:-1]
                    break
                depth += (attr[j] == "(") - (attr[j] == ")")
        if attr != ("test",) and not (attr[:2] == ("cfg", "(") and disabled_in_production(attr[2:-1])):
            index += 1
            continue
        cursor = close + 1
        nested_header = 0
        while cursor < len(tokens):
            token = tokens[cursor].text
            if nested_header == 0 and token in ("{", ";"):
                break
            nested_header += (token in ("(", "[")) - (token in (")", "]"))
            cursor += 1
        if cursor == len(tokens):
            break
        if tokens[cursor].text == ";":
            ranges.append((tokens[index].start, tokens[cursor].end))
            index = cursor + 1
            continue
        depth = 0
        end = cursor
        while end < len(tokens):
            depth += (tokens[end].text == "{") - (tokens[end].text == "}")
            if depth == 0:
                break
            end += 1
        if depth != 0:
            raise ValueError("unterminated cfg(test) item")
        ranges.append((tokens[index].start, tokens[end].end))
        index = end + 1
    return mask_ranges(source, ranges)


def mask_ranges(source: str, ranges: list[tuple[int, int]] | tuple[tuple[int, int], ...]) -> str:
    """Blank exact character spans, retaining offsets and diagnostics."""
    parts = []
    cursor = 0
    for start, end in ranges:
        parts.append(source[cursor:start])
        parts.append(re.sub(r"[^\n]", " ", source[start:end]))
        cursor = end
    return "".join(parts) + source[cursor:]


def audit_source(location: str, source: str) -> list[Finding]:
    """Reject compiler semantic types and native-export attributes in real Rust code."""
    try:
        tokens = rust_tokens(source)
    except ValueError as error:
        return [Finding("rust-source", location, str(error))]
    findings = []
    for index, token in enumerate(tokens):
        where = f"{location}:{token.line}"
        if token.text in BANNED_TYPES:
            findings.append(Finding("php-eir", where, f"{token.text} belongs to compiler semantics"))
        if (token.text == "crate" and index + 2 < len(tokens)
                and tokens[index + 1].text == "::" and tokens[index + 2].text in BANNED_MODULES):
            findings.append(Finding("compiler-module", where, "compiler modules must not be copied into Memoir"))
        if token.text == "#":
            cursor = index + 1
            if cursor < len(tokens) and tokens[cursor].text == "!":
                cursor += 1
            if cursor < len(tokens) and tokens[cursor].text == "[":
                depth = 1
                cursor += 1
                while cursor < len(tokens) and depth:
                    item = tokens[cursor]
                    depth += (item.text == "[") - (item.text == "]")
                    if item.text in BANNED_ATTRIBUTES:
                        findings.append(Finding("native-export", where, f"attribute {item.text} would expose a separate native ABI"))
                    cursor += 1
    unsafe_policy = {"lib.rs": "deny", "codegen_root.rs": "forbid"}
    policy = unsafe_policy.get(Path(location).name)
    if policy:
        required = ["#", "!", "[", policy, "(", "unsafe_code", ")", "]"]
        depth = 0
        unconditional = False
        for index, token in enumerate(tokens):
            if depth == 0 and [t.text for t in tokens[index:index + len(required)]] == required:
                unconditional = True
            depth += (token.text == "{") - (token.text == "}")
        if not unconditional:
            findings.append(Finding("unsafe-policy", location, f"expected unconditional {policy}(unsafe_code)"))
    return findings


def audit_migrated_owner_fields(location: str, source: str) -> list[Finding]:
    """Keep persistent Magician cell inventories on their Memoir owner protocols."""
    try:
        tokens = rust_tokens(source)
    except ValueError as error:
        return [Finding("rust-source", location, str(error))]
    findings = []
    for field, expected in MIGRATED_OWNER_FIELDS.items():
        declarations = [index for index, token in enumerate(tokens[:-2])
                        if token.text == field and tokens[index + 1].text == ":"]
        if not declarations:
            findings.append(Finding("owner-field", location,
                                    f"migrated owner field {field} is missing"))
            continue
        actual = tokens[declarations[0] + 2]
        if actual.text != expected:
            findings.append(Finding(
                "owner-container", f"{location}:{actual.line}",
                f"{field} must use Memoir {expected}, not {actual.text}",
            ))
    return findings


HOSTED_C_ALLOCATOR = re.compile(
    r"""/\*[\s\S]*?\*/|//(?:\\\n|[^\n])*|"(?:\\[\s\S]|[^"\\])*"|'(?:\\[\s\S]|[^'\\])*'"""
    r"|(?P<allocator>\b(?:malloc|calloc|realloc|reallocarray|aligned_alloc|posix_memalign|free|strdup|strndup)\b)",
)


def audit_hosted_c_allocators(location: str, source: str) -> list[Finding]:
    """Keep the PHP extension adapter's native C allocations in Memoir's generated fragments."""
    findings = []
    for match in HOSTED_C_ALLOCATOR.finditer(source):
        allocator = match["allocator"]
        if allocator:
            line = source.count("\n", 0, match.start()) + 1
            findings.append(Finding(
                "hosted-c-allocator", f"{location}:{line}",
                f"{allocator} must be used through a Memoir hosted storage operation",
            ))
    return findings


def function_bodies(tokens: tuple[Token, ...], name: str):
    """Find the bounds of named function bodies without counting braces inside literals."""
    for index, token in enumerate(tokens[:-1]):
        if token.text != "fn" or tokens[index + 1].text != name:
            continue
        depth = 0
        brackets = 0
        for item in tokens[index + 2:]:
            brackets += (item.text == "[") - (item.text == "]")
            if item.text == ";" and not depth and not brackets:
                break
            if item.text == "{":
                if not depth:
                    start = item.end
                depth += 1
            elif item.text == "}" and depth:
                depth -= 1
                if not depth:
                    yield start, item.start
                    break


@lru_cache(maxsize=1)
def repeated_call_contracts() -> dict[str, dict[str, tuple[str, ...]]]:
    """Load reviewed function-level call sequences, never infer expectations from the checkout."""
    inventory = Path(__file__).with_name("ci") / "memoir_calls.txt"
    result = {}
    location = None
    for number, line in enumerate(inventory.read_text().splitlines(), 1):
        if not line or line.startswith("#"):
            continue
        if not line.startswith(" "):
            if line not in MIGRATED_SOURCE_CONTRACTS or line in result:
                raise ValueError(f"{inventory}:{number}: unknown or duplicate consumer {line}")
            location = line
            result[location] = {}
            continue
        name, *calls = line.split()
        if not calls or not location or name in result[location]:
            raise ValueError(f"{inventory}:{number}: invalid or duplicate function {name}")
        result[location][name] = tuple(calls)
    if not result or not all(result.values()):
        raise ValueError(f"{inventory}: empty ownership inventory")
    return result


def hosted_functions(code: str):
    """Locate static C helpers and Zend lifecycle macro bodies in the hosted templates."""
    header = r"(?m)^static\s+(?:\w+[ \t]+\**)*(?P<name>\w+)\s*\([^;{}]*\)\s*\{"
    for match in re.finditer(header, code):
        depth = 1
        for brace in re.finditer(r"[{}]", code[match.end():]):
            depth += 1 if brace[0] == "{" else -1
            if depth == 0:
                yield brace.start(), match.start("name"), match.end() + brace.start(), match["name"]
                break


@lru_cache(maxsize=8)
def executable_source(source: str) -> str:
    """Exclude obvious dead branches, unevaluated macros and tails after unconditional exits."""
    source = without_cfg_test_items(source)
    if not any(marker in source for marker in ("if", "return", "continue", "break", "!")):
        return source
    tokens = rust_tokens(source)
    words = [token.text for token in tokens]
    pairs = {}
    stack = []
    for i, word in enumerate(words):
        if word in ("(", "[", "{"):
            stack.append(i)
        elif word in (")", "]", "}") and stack:
            pairs[stack.pop()] = i
    ranges = []
    i = 0
    while i < len(words):
        start = i
        word = words[i]
        end = None
        if word in ("stringify", "debug_assert", "debug_assert_eq", "debug_assert_ne",
                    "debug_assert_matches") and words[i+1:i+2] == ["!"]:
            end = pairs.get(i + 2)
        elif word == "if":
            cursor = i + 1
            negated = words[cursor:cursor + 1] == ["!"]
            cursor += int(negated)
            if words[cursor:cursor + 1] == ["("] and cursor in pairs:
                cursor = pairs[cursor] + 1
            elif words[cursor:cursor + 3] == ["cfg", "!", "("] and cursor + 2 in pairs:
                cursor = pairs[cursor + 2] + 1
            else:
                cursor += 1
            predicate = words[i + 1 + int(negated):cursor]
            while predicate[:1] == ["("] and predicate[-1:] == [")"]:
                predicate = predicate[1:-1]
            disabled = (predicate == (["true"] if negated else ["false"]) or
                        (not negated and predicate[:3] == ["cfg", "!", "("] and
                         disabled_in_production(tuple(predicate[3:-1]))))
            if disabled and words[cursor:cursor + 1] == ["{"]:
                end = pairs.get(cursor)
        elif word in ("return", "break", "continue") and i and words[i-1] in ("{", ";"):
            # Preserve ownership calls in the returned expression itself.
            cursor = i + 1
            while cursor < len(tokens) and words[cursor] not in (";", "}"):
                cursor = pairs.get(cursor, cursor) + 1
            if cursor == len(tokens) or words[cursor] != ";":
                i += 1
                continue
            start = cursor + 1
            cursor = start
            while cursor < len(tokens) and words[cursor] != "}":
                cursor = pairs.get(cursor, cursor) + 1
            if cursor > start:
                end = cursor - 1
        if end is None:
            i += 1
            continue
        ranges.append((tokens[start].start, tokens[end].end))
        i = end + 1
    return mask_ranges(source, ranges)


# Record only operations whose operands encode a physical ownership decision.
# This inventory is independent of the broad file-level delegation requirements.
OWNER_OPERATION = re.compile(
    r"(?<!\w)(?:reference_count\s*::\s*(?:tail_)?(?:retain|release)"
    r"|fd_tables\s*::\s*emit_(?:publish|replace|take)_fd_word"
    r"|persistent_text::(?:replace_highlight|clear_highlights|load_highlight|highlight_bytes)"
    r"|TAG_OWNER\.(?:guard|allocate|release|unwind)"
    r"|(?:Native\w*Owner|frame_owners|incref|packed_slots|owned_bytes|native_words)::"
    r"emit_(?:adopt_at|close_at|transfer_at|retire_runtime_slot|retain_staged_pointer|"
    r"release_frame_vector|release_safe|release|retire_spill|reader_guard|reader_unwind|detach_reader|reader_result)"
    r"|highlight_owners::(?:begin_body|end_body|unwind_body|unwind_bytes|dead_slot)"
    r"|owner\.emit_(?:descriptor|close_at|transfer_at|cleanup)"
    r"|output::emit_hold_process_exception|EvalResultWords::emit_(?:borrow|release)_stack_cell"
    r"|iterator_storage::emit_change_key_owners)\s*\("
)


def ownership_operations(source: str) -> list[str]:
    """Associate each operation with its enclosing function, branch and exact arguments."""
    source = executable_source(source)
    parsed = scan_rust(source)
    code = mask_ranges(source, sorted(parsed.comments + parsed.literals))
    clean = mask_ranges(source, parsed.comments)
    matches = list(OWNER_OPERATION.finditer(code))
    if not matches:
        return []
    tokens = parsed.tokens
    functions = {tokens[i + 1].text for i, t in enumerate(tokens[:-1])
                 if t.text == "fn" and tokens[i + 1].text != "("}
    spans = sorted((end - start, start, end, name) for name in functions
                   for start, end in function_bodies(tokens, name))
    result = []
    stack = []
    cursor = 0
    boundary = 0
    for match in matches:
        while cursor < len(tokens) and tokens[cursor].start < match.end() - 1:
            t = tokens[cursor]
            if t.text == "{":
                header = code[boundary:t.start].strip()
                if re.match(r"(?:if|else|match|while|for|loop)\b", header) or header.endswith("=>"):
                    stack.append(" ".join(clean[boundary:t.start].split()))
                else:
                    stack.append("")
            elif t.text == "}" and stack:
                stack.pop()
            if t.text in (";", "{", "}"):
                boundary = t.end
            cursor += 1
        depth = 0
        for j in range(cursor, len(tokens)):
            depth += (tokens[j].text == "(") - (tokens[j].text == ")")
            if depth == 0:
                break
        if depth:
            raise ValueError("unbalanced ownership call")
        name = next((name for _, start, end, name in spans if start <= match.start() < end), "<outside>")
        guards = " / ".join(filter(None, stack))
        call = " ".join(clean[match.start():tokens[j].end].split())
        if call.startswith("reference_count"):
            # Most reference helpers receive the pointer implicitly in x0 or rax.
            # Bind the preceding load or move to the transfer that consumes it.
            # Walk Rust tokens so interpolated offsets and comments cannot split a load.
            # Include both target arms and look past null checks on the return register.
            start = next((lo for _, lo, hi, _ in spans if lo <= match.start() < hi), match.start())
            prep = []
            end = match.start()
            for k in range(cursor - 1, -1, -1):
                t = tokens[k]
                if t.end < start or match.start() - t.start > 1600:
                    break
                if t.text not in (";", "{", "}"):
                    continue
                stmt = " ".join(clean[t.end:end].split())
                end = t.start
                if not stmt or stmt == "elephc_memoir::" or stmt.endswith("=>"):
                    continue
                if not ("instruction(" in stmt or "load_" in stmt or "move(" in stmt) or len(stmt) > 210:
                    break
                prep.append(stmt)
                if len(prep) == 4 or not re.search(r'"(?:cbn?z|cmp|test|jz|jnz|je|jne|b\.\w+)\s|format!', stmt):
                    break
            if prep:
                call = "; ".join([*reversed(prep), call])
        result.append(f"{name} | {guards} | {call}")
    return result


@lru_cache(maxsize=1)
def owner_operands() -> dict[str, list[str]]:
    """Load the reviewed host decisions independently of the files being checked."""
    inventory = Path(__file__).with_name("ci") / "memoir_operands.txt"
    data = {}
    location = None
    for index, line in enumerate(inventory.read_text().splitlines(), 1):
        if line.startswith("#") or not line:
            continue
        if line.startswith("    ") and location and " | " in line:
            data[location].append(line.strip())
        elif line.startswith("src/") and line.endswith(".rs") and line not in data:
            location = line
            data[location] = []
        else:
            raise ValueError(f"{inventory}:{index}: invalid ownership contract")
    if not data or not all(data.values()):
        raise ValueError("missing owner operands")
    return data


def audit_owner_operands(location: str, source: str) -> list[Finding]:
    """Detect a dropped call, a different owner or moving cleanup to another arm."""
    expected = owner_operands().get(location, [])
    if not expected and not OWNER_OPERATION.search(source):
        return []
    observed = ownership_operations(source)
    def normalized(row: str) -> str:
        # Keep literal contents intact. Ignore only layout and trailing argument commas.
        return re.sub(r'"(?:[^"\\]|\\.)*"|,\s*(?=\))|\s+',
                      lambda m: m[0] if m[0].startswith('"') else "", row)

    observed = list(map(normalized, observed))
    expected = list(map(normalized, expected))
    if observed == expected:
        return []
    index = next((i for i, pair in enumerate(zip(expected, observed)) if pair[0] != pair[1]),
                 min(len(expected), len(observed)))
    return [Finding("owner-operands", location, f"operation {index + 1}: "
                    f"expected {(expected + ['<end>'])[index]}, found {(observed + ['<end>'])[index]}")]


def audit_repeated_calls(location: str, source: str) -> list[Finding]:
    """Check order and multiplicity per backend, including repeated cleanup exits."""
    expected = repeated_call_contracts().get(location, {})
    required = MIGRATED_SOURCE_CONTRACTS[location].get("required", ())
    calls = {step[:-1] for step in required if re.fullmatch(r"(?:owner\.)?\.?\w+(?:::\w+)*\(", step)}
    if not calls and not expected:
        return []
    src = executable_source(source)
    parsed = scan_rust(src)
    code = mask_ranges(src, sorted(parsed.comments + parsed.literals))
    positions = {}
    tracked = {call for steps in expected.values() for call in steps}
    for call in sorted(calls | tracked, key=len, reverse=True):
        prefix = "" if call.startswith(".") else r"(?<!\w)"
        hits = [m.start() for m in re.finditer(prefix + re.escape(call) + r"\s*\(", code)
                if not re.search(r"\bfn\s+$", code[max(0, m.start() - 10):m.start()])]
        if call in tracked or len(hits) > 1:
            for offset in hits:
                positions[offset] = call
    if not positions and not expected:
        return []
    actual = {}
    names = {parsed.tokens[i + 1].text for i, t in enumerate(parsed.tokens[:-1])
             if t.text == "fn" and parsed.tokens[i + 1].text != "("}
    # Assign nested helpers to their innermost function only.
    spans = sorted((end - start, start, end, name) for name in names
                   for start, end in function_bodies(parsed.tokens, name))
    if location.endswith(".c"):
        spans = list(hosted_functions(code))
    for pos, call in sorted(positions.items()):
        owner = next((name for _, start, end, name in spans if start <= pos < end), "<outside>")
        actual.setdefault(owner, []).append(call)
    return [Finding("memoir-delegation", location,
                    f"{name}: expected {expected.get(name, ())}, found {tuple(actual.get(name, ()))}")
            for name in sorted(set(expected) | set(actual))
            if expected.get(name, ()) != tuple(actual.get(name, ()))]


def audit_migrated_source_contract(
    location: str,
    source: str,
    contract: dict[str, tuple[str, ...]],
) -> list[Finding]:
    """Keep migrated consumers on Memoir APIs instead of restoring physical policy locally."""
    findings = []
    production = without_cfg_test_items(source)
    source = executable_source(source)
    # Disabled calls cannot satisfy a requirement. Keep forbidden operations
    # visible even when the caller puts them inside a dead branch.
    production = mask_ranges(production, scan_rust(production).comments)
    parsed = scan_rust(source)
    literals = parsed.literals
    source = mask_ranges(source, parsed.comments)

    def in_code(offset: int) -> bool:
        return not any(start <= offset < end for start, end in literals)

    def positions(fragment: str) -> list[int]:
        """A delegation must start in Rust code, except for explicit literal contracts."""
        left = r"(?<!\w)" if fragment[0].isalnum() or fragment[0] == "_" else ""
        right = r"(?!\w)" if fragment[-1].isalnum() or fragment[-1] == "_" else ""
        return [match.start() for match in re.finditer(left + re.escape(fragment).replace(r";\ ", r";\s*") + right, source)
                if fragment.startswith('"') or in_code(match.start())]

    def body_tokens(body: str) -> list[str]:
        """Ignore trivia but retain the exact arguments, literals and control flow."""
        syntax = scan_rust(body)
        spans = [(t.start, t.end) for t in syntax.tokens] + list(syntax.literals)
        return [body[i:j] for i, j in sorted(spans)]

    if contract.get("exact_bodies"):
        original = scan_rust(production)
        for function, expected in contract["exact_bodies"]:
            actual = [body_tokens(production[i:j]) for i, j in function_bodies(original.tokens, function)]
            if actual != [body_tokens(expected)]:
                findings.append(Finding("memoir-delegation", location, f"unexpected ownership body for {function}"))

    for function, *steps in contract.get("function_sequences", ()):
        bodies = list(function_bodies(parsed.tokens, function))
        if not bodies:
            findings.append(Finding("memoir-delegation", location, f"missing function {function}"))
        for start, end in bodies:
            cursor = start
            for step in steps:
                match = next((pos for pos in positions(step) if cursor <= pos < end), None)
                if match is None:
                    findings.append(Finding("memoir-delegation", location,
                                            f"{function} must delegate in order, missing {step}"))
                    break
                cursor = match + len(step)
    for required in contract.get("required_literals", ()):
        if not any(required in source[start:end] for start, end in literals):
            findings.append(Finding("memoir-delegation", location, f"missing runtime literal {required}"))
    for required in contract.get("required", ()):
        if not positions(required):
            findings.append(Finding(
                "memoir-delegation",
                location,
                f"migrated consumer must delegate through {required}",
            ))
    for forbidden in (*contract.get("forbidden", ()), *contract.get("production_forbidden", ())):
        if forbidden in production:
            findings.append(Finding(
                "consumer-policy",
                location,
                f"migrated consumer must not own physical memory policy {forbidden}",
            ))
    for required in contract.get("required_regex", ()):
        if not any(in_code(match.start()) for match in re.finditer(required, source)):
            findings.append(Finding(
                "memoir-delegation",
                location,
                f"migrated consumer must match Memoir delegation pattern {required}",
            ))
    for before, after in contract.get("required_before_each", ()):
        before_positions = positions(before)
        after_positions = positions(after)
        if (not after_positions or len(before_positions) != len(after_positions)
                or any(first >= second for first, second in zip(before_positions, after_positions))
                or any(second >= next_first for second, next_first in zip(after_positions, before_positions[1:]))):
            findings.append(Finding(
                "memoir-delegation",
                location,
                f"migrated consumer must place {before} before each {after}",
            ))
    for forbidden in contract.get("forbidden_regex", ()):
        if re.search(forbidden, production) is not None:
            findings.append(Finding(
                "consumer-policy",
                location,
                f"migrated consumer must not match local memory policy {forbidden}",
            ))
    return findings


def rust_aliases(tokens: tuple[Token, ...], name: str) -> set[str]:
    """Recognize ordinary and grouped use paths with an explicit alias."""
    aliases = {name} | {tokens[i + 2].text for i, t in enumerate(tokens[:-2])
                        if t.text == name and tokens[i + 1].text == "as"}
    for i, token in enumerate(tokens[:-3]):
        if token.text == "type" and tokens[i + 2].text == "=":
            j = i + 3
            while j + 1 < len(tokens) and tokens[j + 1].text == "::":
                j += 2
            if j < len(tokens) and tokens[j].text in aliases:
                aliases.add(tokens[i + 1].text)
    return aliases


def audit_raw_ffi_box_ownership(location: str, source: str) -> list[Finding]:
    """Keep production ABI Box allocation transitions inside Memoir."""
    try:
        tokens = rust_tokens(without_cfg_test_items(source))
    except ValueError as error:
        return [Finding("rust-source", location, str(error))]
    findings = []
    aliases = rust_aliases(tokens, "Box")
    magician = location.startswith("crates/elephc-magician/src/")
    if magician:
        aliases |= rust_aliases(tokens, "CString") | rust_aliases(tokens, "Vec")
    for index, token in enumerate(tokens[:-2]):
        if token.text not in aliases or tokens[index + 1].text != "::":
            continue
        cursor = index + 2
        if tokens[cursor].text == "<":
            depth = 1
            cursor += 1
            while cursor < len(tokens) and depth:
                depth += (tokens[cursor].text == "<") - (tokens[cursor].text == ">")
                cursor += 1
            if cursor + 1 >= len(tokens) or tokens[cursor].text != "::":
                continue
            cursor += 1
        operation = tokens[cursor]
        if operation.text not in {"into_raw", "from_raw", "into_raw_with_allocator", "from_raw_in"} and not (
            magician and operation.text in {"leak", "into_raw_parts", "into_raw_parts_with_alloc"}
        ):
            continue
        findings.append(Finding(
            "raw-box-owner",
            f"{location}:{token.line}",
            f"{operation.text} ABI ownership transitions must use Memoir runtime_opaque_owner",
        ))
    return findings


def audit_staged_owner_release(location: str, source: str) -> list[Finding]:
    """Prevent release from discarding a published inventory before destructors run."""
    if not location.startswith("crates/elephc-magician/src/") or "take_all" not in source:
        return []
    try:
        tokens = rust_tokens(without_cfg_test_items(source))
    except ValueError as error:
        return [Finding("rust-source", location, str(error))]
    chain = [".", "take_all", "(", ")", ".", "release", "("]
    return [
        Finding(
            "detached-owner-release",
            f"{location}:{token.line}",
            "release staged owners in place or publish the detached batch before release",
        )
        for index, token in enumerate(tokens)
        if token.text == "." and [part.text for part in tokens[index:index + len(chain)]] == chain
    ]


def audit_raw_ffi_slice_construction(location: str, source: str) -> list[Finding]:
    """Keep Magician's production raw byte-slice and C-string borrows inside Memoir."""
    if not location.startswith("crates/elephc-magician/src/"):
        return []
    try:
        tokens = rust_tokens(without_cfg_test_items(source))
    except ValueError as error:
        return [Finding("rust-source", location, str(error))]
    findings = [
        Finding(
            "raw-slice-borrow",
            f"{location}:{token.line}",
            f"{token.text} must use Memoir runtime_bytes",
        )
        for token in tokens
        if token.text in {"from_raw_parts", "from_raw_parts_mut", "slice_from_raw_parts", "slice_from_raw_parts_mut"}
    ]
    strings = rust_aliases(tokens, "CStr")
    for index, token in enumerate(tokens[:-2]):
        if token.text in strings and [part.text for part in tokens[index + 1:index + 3]] == ["::", "from_ptr"]:
            findings.append(Finding(
                "raw-c-string-borrow",
                f"{location}:{token.line}",
                "CStr::from_ptr must use Memoir runtime_bytes",
            ))
    return findings


def audit_raw_ffi_byte_writes(location: str, source: str) -> list[Finding]:
    """Keep Magician's production raw byte writes inside Memoir."""
    if not location.startswith("crates/elephc-magician/src/"):
        return []
    try:
        tokens = rust_tokens(without_cfg_test_items(source))
    except ValueError as error:
        return [Finding("rust-source", location, str(error))]
    return [
        Finding(
            "raw-byte-write",
            f"{location}:{token.line}",
            f"{token.text} must use Memoir runtime_bytes",
        )
        for token in tokens
        if token.text in {"copy_nonoverlapping", "write_bytes", "copy_to_nonoverlapping", "copy_from_nonoverlapping"}
    ]


def audit_raw_pointer_access(location: str, source: str) -> list[Finding]:
    """Keep production native memory dereferences inside Memoir."""
    findings = []
    if location.startswith("crates/elephc-magician/src/"):
        try:
            tokens = rust_tokens(without_cfg_test_items(source))
        except ValueError as error:
            return [Finding("rust-source", location, str(error))]
        production = without_cfg_test_items(source)
        parsed = scan_rust(production)
        code = mask_ranges(production, sorted(parsed.comments + parsed.literals))
        # Method syntax on file and lock types shares read/write names with pointers.
        # Restrict those matches to explicit unsafe blocks or declared pointer receivers.
        if "unsafe" in code:
            pointer_names = set(re.findall(r"\b(\w+)\s*:\s*\*\s*(?:mut|const)\b", code))
            unsafe = []
            for i, token in enumerate(tokens):
                if token.text == "{":
                    unsafe.append((i and tokens[i - 1].text == "unsafe") or bool(unsafe and unsafe[-1]))
                elif token.text == "}" and unsafe:
                    unsafe.pop()
                elif token.text == "." and i and i + 2 < len(tokens):
                    method = tokens[i + 1].text
                    receiver = tokens[i - 1].text
                    args = [t.text for t in tokens[i + 3:i + 5]]
                    file_io = method == "read" and args[:1] != [")"]
                    if method == "write" and any(unsafe) and receiver.isidentifier() and receiver not in pointer_names:
                        declared_file = r"\b" + re.escape(receiver) + r"\s*:\s*(?:&\s*mut\s+)?(?:std::fs::)?File\b"
                        # Only an actual File binding justifies write in an unsafe block.
                        # Raw pointers to references also accept an argument beginning with &.
                        scope = code[code.rfind("fn ", 0, token.start) + 1:token.start]
                        binding = list(re.finditer(declared_file, scope))
                        file_io = bool(binding and not re.search(
                            r"\blet\s+(?:mut\s+)?" + re.escape(receiver) + r"\b", scope[binding[-1].end():]))
                    raw = (method in {"copy_to", "copy_from"} or
                           (method in {"replace", "swap"} and receiver in pointer_names) or
                           (method in {"read", "write"} and (receiver in pointer_names or
                                                             (any(unsafe) and not file_io))) or
                           (method in {"alloc", "dealloc", "realloc", "alloc_zeroed"} and receiver == "System"))
                    if raw and tokens[i + 2].text == "(":
                        findings.append(Finding("raw-pointer-access", f"{location}:{token.line}",
                                                f"native {method} must use a Memoir operation"))
                elif (token.text == "*" and any(unsafe) and i + 2 < len(tokens)
                      and tokens[i + 1].text.isidentifier()):
                    cursor = i + 2
                    while cursor < len(tokens) and tokens[cursor].text == ")":
                        cursor += 1
                    if cursor >= len(tokens) or tokens[cursor].text != "=":
                        continue
                    # A destructuring binding from &mut is already a Rust reference.
                    name = tokens[i + 1].text
                    prefix = code[max(0, token.start - 512):token.start].rstrip("( ")
                    bindings = list(re.finditer(r"\blet\s+(?:mut\s+)?" + re.escape(name) + r"\b", prefix))
                    if bindings and re.match(r"\s*=\s*&mut\s+\w+\s*;[^{}]*$", prefix[bindings[-1].end():]):
                        continue
                    if re.search(r"\blet\s+[\w:]+\s*\{\s*" + re.escape(name)
                                 + r"\s*,\s*\.\.\s*\}\s*=\s*&mut\s+\w+\s+else\s*"
                                   r"\{\s*return\s+\w+\s*;\s*\}\s*;\s*$", prefix):
                        continue
                    findings.append(Finding("raw-pointer-access", f"{location}:{token.line}",
                                            "native slot write must use a Memoir operation"))
        modules = {
            "ptr": {"read", "write", "copy", "replace", "swap", "swap_nonoverlapping", "drop_in_place"},
            "alloc": {"alloc", "alloc_zeroed", "dealloc", "realloc"},
            "libc": {"malloc", "calloc", "free", "realloc", "reallocarray", "posix_memalign",
                     "aligned_alloc", "strdup", "strndup", "memcpy", "memmove", "memset"},
        }
        paths = {alias: ops for name, ops in modules.items() for alias in rust_aliases(tokens, name)}
        for index, token in enumerate(tokens[:-2]):
            if token.text not in paths or tokens[index + 1].text != "::":
                continue
            cursor = index + 2
            grouped = tokens[cursor].text == "{"
            while cursor < len(tokens) and tokens[cursor].text != "}":
                operation = tokens[cursor]
                if operation.text in paths[token.text]:
                    findings.append(Finding(
                        "raw-pointer-access", f"{location}:{operation.line}",
                        f"{token.text}::{operation.text} must use a Memoir native memory operation",
                    ))
                if not grouped:
                    break
                cursor += 1
        findings.extend(
            Finding(
                "raw-pointer-access",
                f"{location}:{token.line}",
                f"{token.text} must use Memoir runtime_pointer",
            )
            for token in tokens
            if token.text in {
                "read_unaligned", "write_unaligned", "read_volatile", "write_volatile",
            }
        )
    if location == "src/codegen/lower_inst/builtins/pointers.rs":
        production = without_cfg_test_items(source)
        physical_instructions = (
            "ldrb w0, [x0]", "ldrh w0, [x0]", "ldr w0, [x0]", "ldr x0, [x0]",
            "movzx eax, BYTE PTR [rax]", "movzx eax, WORD PTR [rax]",
            "mov eax, DWORD PTR [rax]", "mov rax, QWORD PTR [rax]",
            "ldr s0, [x0]", "ldr d0, [x0]", "str s0, [x0]", "str d0, [x0]",
            "movss xmm0, DWORD PTR [rax]", "movsd xmm0, QWORD PTR [rax]",
            "movss DWORD PTR [rax], xmm0", "movsd QWORD PTR [rax], xmm0",
        )
        for instruction in physical_instructions:
            for match in re.finditer(re.escape(instruction), production):
                line = production.count("\n", 0, match.start()) + 1
                findings.append(Finding(
                    "raw-pointer-emission",
                    f"{location}:{line}",
                    "generated raw-pointer dereferences must use Memoir interop::raw_pointers",
                ))
    return findings


def audit_coroutine_storage_geometry(location: str, source: str) -> list[Finding]:
    """Keep physical Fiber and Generator layout identifiers private to Memoir."""
    if location.startswith("crates/elephc-memoir/"):
        return []
    source = without_cfg_test_items(source)
    try:
        tokens = rust_tokens(source)
    except ValueError as error:
        return [Finding("rust-source", location, str(error))]
    return [
        Finding(
            "coroutine-layout",
            f"{location}:{token.line}",
            f"{token.text} is Memoir-owned coroutine geometry",
        )
        for token in tokens
        if COROUTINE_GEOMETRY_IDENTIFIER.fullmatch(token.text)
    ]


def audit_memoir_storage_geometry(location: str, source: str) -> list[Finding]:
    """Keep migrated runtime layout identifiers private to Memoir."""
    if location.startswith("crates/elephc-memoir/"):
        return []
    source = without_cfg_test_items(source)
    try:
        tokens = rust_tokens(source)
    except ValueError as error:
        return [Finding("rust-source", location, str(error))]
    return [
        Finding(
            "memoir-layout",
            f"{location}:{token.line}",
            f"{token.text} is Memoir-owned runtime geometry",
        )
        for token in tokens
        if MEMOIR_STORAGE_GEOMETRY_IDENTIFIER.fullmatch(token.text)
    ]


def discover_centralized_memory_symbols(memoir_sources: list[str]) -> set[str]:
    """Derive fixed storage symbols from Memoir's typed declarations."""
    symbols = set(LEGACY_CENTRALIZED_MEMORY_SYMBOLS)
    for source in memoir_sources:
        string_constants = dict(re.findall(
            r'\b(?:pub\s+)?const\s+([A-Z][A-Z0-9_]*)\s*:\s*&(?:\'static\s+)?str\s*=\s*'
            r'"(_[A-Za-z0-9_]+)"',
            source,
        ))
        for pattern in STATIC_STORAGE_SYMBOL_PATTERNS:
            symbols.update(match.group("symbol") for match in pattern.finditer(source))
        for loop in STATIC_STORAGE_LOOP_PATTERN.finditer(source):
            items = loop.group("items")
            symbols.update(re.findall(r'"(_[A-Za-z0-9_]+)"', items))
            symbols.update(
                symbol for name, symbol in string_constants.items()
                if re.search(rf"\b{re.escape(name)}\b", items)
            )
        for name, symbol in string_constants.items():
            if re.search(rf'\bsymbol\s*:\s*{re.escape(name)}\b', source):
                symbols.add(symbol)
            if re.search(rf'\bStaticOwnerSlot::new\s*\(\s*{re.escape(name)}\b', source):
                symbols.add(symbol)
    return symbols


PRIVATE_HASH_LIFETIME_SYMBOLS = frozenset({
    "__rt_hash_pin",
    "__rt_hash_unpin",
    "__rt_hash_write_guard_claim",
    "__rt_hash_write_guard_owns",
    "__rt_hash_write_guard_push",
    "__rt_hash_write_guard_pop",
    "__rt_hash_grow_owned",
})
REFCOUNT_SYMBOLS = {"__rt_incref", "__rt_decref_any"}
RAW_HEAP_CALL_SYMBOLS = frozenset({
    "__rt_heap_alloc",
    "__rt_heap_free",
    "__rt_heap_free_safe",
    "__rt_mixed_from_value",
    "__rt_concat_reserve",
    "__rt_concat_publish",
    "__rt_strcopy",
})
RAW_ARRAY_OWNER_CALLS = re.compile(
    r"__rt_(?:heap_(?:alloc|free)\w*|(?:incref|decref)\w*|str_persist|reference_cell_clone\w*)"
)
RAW_HEAP_EMITTERS = (".call(", ".emit_call_label(", "emit_call_label(", "emit_jump(", "frame_owners::emit_release(")
NATIVE_ALLOCATOR = r"(?:malloc|calloc|realloc|reallocarray|aligned_alloc|posix_memalign|free|strdup|strndup)"
BRANCH = r"(?i:bl|callq?|b|jmpq?)"
NATIVE_CALL = re.compile(r"\b" + BRANCH + r"\s+_?" + NATIVE_ALLOCATOR + r"\b")
RAW_MEMORY_TEMPLATE_CALL = re.compile(
    r"\b" + BRANCH + r"[ \t]+(?P<symbol>__rt_\w+)\b"
)


def audit_centralized_memory_access(
    location: str,
    source: str,
    centralized_symbols: set[str] | None = None,
) -> list[Finding]:
    """Reject direct access to physical runtime storage now owned by Memoir."""
    findings = []
    source = without_cfg_test_items(source)
    symbols = centralized_symbols or LEGACY_CENTRALIZED_MEMORY_SYMBOLS
    array_runtime = location.startswith("src/codegen_support/runtime/arrays/")
    # The SysV test module names heap labels in its stack alignment allowlist.
    test_file = ("/tests/" in location or Path(location).name == "tests.rs"
                 or location.endswith("_tests.rs")
                 or location == "src/codegen_support/runtime/sysv_call_alignment.rs")
    try:
        literals = rust_string_literals(source)
        source = mask_ranges(source, scan_rust(source).comments)
    except ValueError as error:
        return [Finding("rust-source", location, str(error))]
    # The Linux spelling table lists libc names as data, without issuing calls.
    table = None
    if location == "src/codegen_support/platform/linux_transform.rs":
        table = re.search(r"const C_SYMBOLS: &\[&str\] = &\[[^\]]*\]", source)
    for body, body_offset in literals:
        in_table = table and table.start() <= body_offset < table.end()
        if location.startswith(("src/codegen/", "src/codegen_support/")) and (
            NATIVE_CALL.search(body)
            or (not in_table and re.fullmatch("_?" + NATIVE_ALLOCATOR, body))
        ):
            line = source.count("\n", 0, body_offset) + 1
            findings.append(Finding("native-allocator", f"{location}:{line}",
                                    "libc allocation and release must use a Memoir owner"))
        for match in re.finditer(r'_[A-Za-z0-9_]+', body):
            symbol = match.group(0)
            if symbol in PRIVATE_HASH_LIFETIME_SYMBOLS:
                line_number = source.count("\n", 0, body_offset + match.start()) + 1
                findings.append(Finding(
                    "hash-lifetime-api",
                    f"{location}:{line_number}",
                    f"hash lifetime operation {symbol} must use a Memoir transaction",
                ))
                continue
            owner_call = symbol in RAW_HEAP_CALL_SYMBOLS or symbol in REFCOUNT_SYMBOLS or (
                array_runtime and RAW_ARRAY_OWNER_CALLS.fullmatch(symbol) is not None
            )
            if symbol not in symbols and not owner_call:
                continue
            offset = body_offset + match.start()
            line_number = source.count("\n", 0, offset) + 1
            statement_start = max(
                source.rfind(";", 0, offset),
                source.rfind("{", 0, offset),
                source.rfind("}", 0, offset),
            ) + 1
            statement_end = source.find(";", offset)
            statement = source[statement_start:]
            if statement_end >= 0:
                statement = source[statement_start:statement_end + 1]
            direct = re.sub(r"\s+", "", statement)
            if owner_call:
                # Inline assembly templates and direct call emitters bypass the buffer owner API.
                inline_call = re.search(r"\b" + BRANCH + r"[ \t]+$", body[:match.start()])
                # A standalone helper literal also covers an alias passed to an emitter later.
                alias = (symbol in RAW_HEAP_CALL_SYMBOLS or symbol in REFCOUNT_SYMBOLS) and body == symbol
                # Standalone test fixtures can compare expected assembly. An actual emitter
                # invocation remains a boundary crossing regardless of the file name.
                emitted = any(primitive in direct for primitive in RAW_HEAP_EMITTERS)
                template = any(primitive in direct for primitive in (".instruction(", ".raw("))
                # Expected labels in test tables and assertions are data. Assigning a label
                # to a callable alias must still fail, including in a test-named file.
                assigned = re.search(r'(?<![=<>!])=\s*(?:concat\s*!\s*[(\[{]\s*)*(?:[bc]?r#*)?"$',
                                     source[statement_start:body_offset]) is not None
                if emitted or (inline_call and (template or not test_file)) or (alias and (assigned or not test_file)):
                    findings.append(Finding(
                        "raw-heap-call", f"{location}:{line_number}",
                        f"direct call to {symbol} must use a Memoir buffer or owner API",
                    ))
                continue
            if not any(primitive in direct for primitive in DIRECT_MEMORY_PRIMITIVES):
                continue
            findings.append(Finding(
                "physical-memory-access",
                f"{location}:{line_number}",
                f"runtime storage {symbol} must be addressed through Memoir",
            ))
    return findings


def audit_mutable_storage_declarations(location: str, source: str) -> list[Finding]:
    """Reject owner-bearing mutable storage that bypasses Memoir's dynamic shapes."""
    source = without_cfg_test_items(source)
    findings = []
    if location == "src/codegen_support/runtime/data/user.rs":
        for match in re.finditer(r"\bcomm_directive\s*\(", source):
            line = source.count("\n", 0, match.start()) + 1
            findings.append(Finding(
                "untyped-memory-storage",
                f"{location}:{line}",
                "program-dependent mutable storage must use Memoir DynamicStorage",
            ))
    if location == "src/codegen_support/data_section.rs":
        return findings
    for match in re.finditer(r"\badd_comm\s*\((?P<body>[^;]+)\);", source, re.DOTALL):
        body = match.group("body")
        size = body.rsplit(",", maxsplit=1)[-1].strip()
        if size == "8":
            continue
        line = source.count("\n", 0, match.start()) + 1
        findings.append(Finding(
            "untyped-memory-storage",
            f"{location}:{line}",
            "non-scalar common storage must use a Memoir StaticStorage or DynamicStorage shape",
        ))
    return findings


def audit_memory_assembly_template(location: str, source: str) -> list[Finding]:
    """Keep private Memoir calls out of handwritten native assembly templates."""
    array_runtime = location.startswith("src/codegen_support/runtime/arrays/")
    findings = []
    code = re.sub(r"/\*[\s\S]*?\*/", lambda m: " " + "\n" * m[0].count("\n"), source)
    for number, line in enumerate(code.splitlines(), start=1):
        line = re.split(r"//|#", line, maxsplit=1)[0]
        if NATIVE_CALL.search(line):
            findings.append(Finding("native-allocator", f"{location}:{number}",
                                    "libc allocation and release must use a Memoir owner"))
        for match in RAW_MEMORY_TEMPLATE_CALL.finditer(line):
            symbol = match["symbol"]
            if symbol in RAW_HEAP_CALL_SYMBOLS or symbol in REFCOUNT_SYMBOLS or (array_runtime and RAW_ARRAY_OWNER_CALLS.fullmatch(symbol)):
                findings.append(Finding("raw-heap-call", f"{location}:{number}",
                                        f"{symbol} in an assembly template must use a Memoir fragment"))
    return findings


def audit_exception_abi_symbols(location: str, source: str) -> list[Finding]:
    """Keep every physical exception-state symbol private to Memoir's typed facade."""
    source = without_cfg_test_items(source)
    findings = []
    for symbol in sorted(EXCEPTION_ABI_SYMBOLS):
        for match in re.finditer(re.escape(f'"{symbol}"'), source):
            line = source.count("\n", 0, match.start()) + 1
            findings.append(Finding(
                "exception-abi",
                f"{location}:{line}",
                f"physical exception state {symbol} must be selected through Memoir",
            ))
    return findings


def audit_protected_callback_geometry(location: str, source: str) -> list[Finding]:
    """Reject callback-frame offsets that duplicate Memoir's protected frame geometry."""
    production = without_cfg_test_items(source)
    if location not in PROTECTED_CALLBACK_CONSUMERS and not re.search(
        r"\bemit_protected(?:_status)?\s*\(", production,
    ):
        return []
    matches = list(PROTECTED_CALLBACK_OFFSET.finditer(production))
    if "/mbstring/array_value" in location:
        matches.extend(PROTECTED_CALLBACK_REBASED_OFFSET.finditer(production))
    findings = []
    for match in matches:
        line = production.count("\n", 0, match.start()) + 1
        findings.append(Finding(
            "protected-callback-layout",
            f"{location}:{line}",
            "protected callback spill offsets must come from ProtectedCallbackFrame",
        ))
    return findings


def audit_resumable_exception_ownership(location: str, source: str) -> list[Finding]:
    """Keep cleanup chaining on the owned pending and previous frame protocol."""
    if location not in RESUMABLE_EXCEPTION_CONSUMERS:
        return []
    production = without_cfg_test_items(source)
    return [
        Finding(
            "resumable-exception-owner",
            f"{location}:{production.count(chr(10), 0, match.start()) + 1}",
            "resumable cleanup must chain through a Memoir exception-state transaction",
        )
        for match in re.finditer(r'"(?:bl |call )?__rt_exception_chain"', production)
    ]


def audit_canonical_value_tags(location: str, source: str) -> list[Finding]:
    """Reject construction of physical runtime identities outside Memoir."""
    source = without_cfg_test_items(source)
    findings = []
    constructors = (
        (r"\bValueTag::new\s*\(", "value tag"),
        (r"\bArrayValueType::new\s*\(", "array value type"),
        (r"\bValueTag::[A-Z_]+\.raw\(\)\s+as\s+(?:i64|u64)\b", "widened value tag"),
        (r"\bu64::from\(\s*ValueTag::[A-Z_]+\.raw\(\)\s*\)", "widened value tag"),
    )
    for pattern, identity in constructors:
        for match in re.finditer(pattern, source):
            line = source.count("\n", 0, match.start()) + 1
            findings.append(Finding(
                "value-tag",
                f"{location}:{line}",
                f"{identity} identities must be selected through a named Memoir constant",
            ))
    tokens = rust_tokens(source)
    for current, following in zip(tokens, tokens[1:]):
        if current.text == "0" and following.text.startswith("x7fff_ffff_ffff_fffe"):
            findings.append(Finding(
                "null-sentinel",
                f"{location}:{current.line}",
                "the physical null marker must be selected through Memoir",
            ))
    for index, token in enumerate(tokens):
        if token.text != "emit_load_int_immediate":
            continue
        cursor = index + 1
        while cursor < len(tokens) and tokens[cursor].text != "(":
            cursor += 1
        depth = 0
        while cursor < len(tokens):
            depth += (tokens[cursor].text == "(") - (tokens[cursor].text == ")")
            if tokens[cursor].text == "NULL_SENTINEL":
                findings.append(Finding(
                    "null-sentinel",
                    f"{location}:{token.line}",
                    "null materialization must use Memoir's typed helper",
                ))
                break
            cursor += 1
            if depth == 0:
                break
    return findings


def audit_raw_runtime_identities(location: str, source: str) -> list[Finding]:
    """Reject high-confidence numeric value and managed-heap identities outside Memoir."""
    source = without_cfg_test_items(source)
    findings = []
    raw_immediate = re.compile(
        r'"(?:cmp|mov)[^"\n]*,\s*#?(?:0|1|2|3|4|5|6|7|8|9|10|11)\b'
    )
    raw_heap_immediate = re.compile(
        r'"(?:cmp|mov)[^"\n]*,\s*#?(?:1|2|3|4|5|6|7|8|9)\b'
    )
    raw_zero = re.compile(
        r'"(?:xor\s+([A-Za-z0-9]+),\s*\1|mov\s+[A-Za-z0-9]+,\s*xzr)"'
    )
    raw_value_layout = re.compile(
        r'"(?:lsr|shr|and|ubfx)\b[^"\n]*(?:#?8\b|0x7f(?:00)?\b|#?127\b)'
    )
    raw_kind_layout = re.compile(
        r'"and\b[^"\n]*(?:0xff\b|#?255\b)'
    )
    value_tag_comment = re.compile(
        r"\btag(?:\s+\d+|\s*=|\s+is\b|\s+means\b|\s+identifies\b|$)"
        r"|\bvalue_tag\b|\bvalue type\b|boxed Mixed\(null\)|PHP object kind",
        re.IGNORECASE,
    )
    foreign_markers = (
        "elephcresult", "sqlite_", "html-tag", "php-tag", "tag-name",
        "resource subtype", "resource kind", "probe bit", "request one",
        "type-erased iterable", "out.tag", "allowed raw tag",
    )
    for line_number, line in enumerate(source.splitlines(), 1):
        if "emitter.instruction" not in line or "//" not in line:
            continue
        comment = line.split("//", 1)[1]
        lowered = comment.lower()
        foreign_value_domain = any(marker in lowered for marker in foreign_markers)
        heap_domain = "heap kind" in lowered or "heap-kind" in lowered
        value_domain = value_tag_comment.search(comment) is not None
        if (raw_immediate.search(line) is not None or raw_zero.search(line) is not None) \
                and not foreign_value_domain and not heap_domain and value_domain:
            findings.append(Finding(
                "value-tag",
                f"{location}:{line_number}",
                "runtime value-tag identities must use Memoir's typed ValueTag emitters",
            ))
        if heap_domain and raw_heap_immediate.search(line) is not None:
            findings.append(Finding(
                "heap-kind",
                f"{location}:{line_number}",
                "managed heap identities must use Memoir's typed HeapKind emitters",
            ))
        value_layout_domain = any(marker in lowered for marker in (
            "value_type", "value type", "element tag", "payload descriptor",
        ))
        if value_layout_domain and raw_value_layout.search(line) is not None:
            findings.append(Finding(
                "memory-layout",
                f"{location}:{line_number}",
                "packed runtime value tags must be decoded through Memoir",
            ))
        kind_layout_domain = heap_domain or any(marker in lowered for marker in (
            "storage kind", "storage-kind", "kind tag",
        ))
        if kind_layout_domain and raw_kind_layout.search(line) is not None:
            findings.append(Finding(
                "memory-layout",
                f"{location}:{line_number}",
                "packed runtime kind bytes must be decoded through Memoir",
            ))
    return findings


def audit_class_name_table_access(location: str, source: str) -> list[Finding]:
    """Require every dense class-name table base to flow through Memoir's row projection."""
    source = without_cfg_test_items(source)
    findings = []
    lines = source.splitlines()
    table_helpers = (
        "emit_class_name_table_address(",
        "emit_local_class_name_table_address(",
    )
    for index, line in enumerate(lines):
        if not any(helper in line for helper in table_helpers):
            continue
        window = "\n".join(lines[index:index + 12])
        if "emit_class_name_row_address(" not in window:
            findings.append(Finding(
                "class-name-layout",
                f"{location}:{index + 1}",
                "dense class-name table rows must be selected through Memoir",
            ))
    return findings


ASSEMBLY_STATEMENT_END = r";[ \t]*(?://[^\n]*)?\n[ \t]*"
ASSEMBLY_CALL_PREFIX = r"[A-Za-z_][A-Za-z0-9_.:]*[.:]"
NULL_BOX_TAG = (
    r'\bemit_load_value_tag\([^;]*,\s*"(?:x0|[er]ax)",\s*(?:elephc_memoir::)?ValueTag::NULL\s*\)'
    + ASSEMBLY_STATEMENT_END
)
NULL_BOX_LOW = (
    r'(?:instruction\("(?:mov x1, (?:#0|xzr)|mov rdi, 0|xor edi, edi|xor rdi, rdi)"\)'
    r'|emit_load_int_immediate\([^;]*,\s*"(?:x1|rdi)",\s*0\s*\)'
    r'|emit_load_null_sentinel\([^;]*,\s*"(?:x1|rdi)"\s*\))'
    + ASSEMBLY_STATEMENT_END
)
NULL_BOX_HIGH = (
    r'(?:instruction\("(?:mov x2, (?:#0|xzr)|mov rsi, 0|xor esi, esi|xor rsi, rsi)"\)'
    r'|emit_load_int_immediate\([^;]*,\s*"(?:x2|rsi)",\s*0\s*\))'
    + ASSEMBLY_STATEMENT_END
)
RAW_NULL_BOX = re.compile(
    rf"^[ \t]*{ASSEMBLY_CALL_PREFIX}"
    rf"(?:{NULL_BOX_TAG}{ASSEMBLY_CALL_PREFIX}{NULL_BOX_LOW}{ASSEMBLY_CALL_PREFIX}{NULL_BOX_HIGH}"
    rf"|{NULL_BOX_LOW}{ASSEMBLY_CALL_PREFIX}{NULL_BOX_HIGH}{ASSEMBLY_CALL_PREFIX}{NULL_BOX_TAG})"
    rf'(?:{ASSEMBLY_CALL_PREFIX}label\("[^"\n]*"\){ASSEMBLY_STATEMENT_END})?'
    rf'{ASSEMBLY_CALL_PREFIX}(?:instruction\("(?:bl|call|b|jmp) __rt_mixed_from_value"\)'
    r'|emit_call_label\([^;]*,\s*"__rt_mixed_from_value"\s*\))',
    re.MULTILINE,
)


def audit_semantic_memory_transactions(location: str, source: str) -> list[Finding]:
    """Reject ownership algorithms that must remain behind Memoir's semantic API."""
    findings = []
    production_source = without_cfg_test_items(source)
    if (location.startswith("crates/elephc-magician/src/interpreter/builtins/string/")
            and "eval_expr" in production_source):
        tokens = rust_tokens(production_source)
        for token, following in zip(tokens, tokens[1:]):
            if token.text == "eval_expr" and following.text == "(":
                findings.append(Finding(
                    "string-operand-ownership",
                    f"{location}:{token.line}",
                    "evaluate eager string operands through Memoir's scoped owner transaction",
                ))
    if "ThrowableField::" in production_source:
        findings.append(Finding(
            "throwable-field-layout",
            location,
            "compact Throwable fields must be accessed through Memoir's message, code and previous-owner operations",
        ))
    if "output::emit_slot_field_address(" in production_source:
        findings.append(Finding(
            "output-slot-layout",
            location,
            "output-buffer slot indexing must use Memoir's typed field helpers",
        ))
    if "fn emit_hash_may_have_cyclic_values" in source:
        findings.append(Finding(
            "gc-classifier",
            location,
            "GC graph classifiers must be implemented in Memoir",
        ))
    socket_handoff_symbols = (
        "_accept_peer_ptr", "_accept_peer_len", "_recvfrom_addr_ptr", "_recvfrom_addr_len",
    )
    for symbol in socket_handoff_symbols:
        if symbol in source:
            findings.append(Finding(
                "owned-handoff",
                location,
                f"owned socket handoff {symbol} must be accessed through Memoir",
            ))
    direct_mixed_transfer = re.search(
        r"(?:emit_call_label|instruction)\([^\n]*__rt_mixed_unbox"
        r".{0,1600}(?:emit_call_label|instruction)\([^\n]*__rt_incref"
        r".{0,1600}(?:emit_call_label|instruction)\([^\n]*__rt_decref_mixed",
        production_source,
        re.DOTALL,
    )
    if direct_mixed_transfer is not None:
        findings.append(Finding(
            "mixed-transfer",
            location,
            "Mixed unbox, retain and source retirement must use Memoir's transfer transaction",
        ))
    stacked_box_retirement = re.search(
        r"abi::emit_push_reg\(([^,\n]+), ([^\n]+)\);\s*"
        r'(?:abi::emit_call_label\(\1, "__rt_incref"\);\s*)?'
        r"abi::emit_load_temporary_stack_slot\(\1, \2, 16\);\s*"
        r'(?:abi::emit_call_label\(\1, "__rt_decref_mixed"\)|'
        r"abi::emit_decref_if_refcounted\(\1, &PhpType::Mixed\));\s*"
        r"abi::emit_pop_reg\(\1, \2\);\s*"
        r"abi::emit_release_temporary_stack\(\1, (?:16|32)\);",
        production_source,
    )
    if stacked_box_retirement is not None:
        findings.append(Finding(
            "stacked-box-retirement",
            location,
            "retiring a stacked Mixed box while preserving a result must use Memoir",
        ))
    if "ValueTag::NULL" in production_source and "__rt_mixed_from_value" in production_source:
        for match in RAW_NULL_BOX.finditer(production_source):
            line = production_source.count("\n", 0, match.start()) + 1
            findings.append(Finding(
                "mixed-null-box",
                f"{location}:{line}",
                "the Mixed null constructor arguments must come from Memoir",
            ))
    direct_concat_call = re.compile(
        r'(?:emit_call_label\((?:[^;\n]*,\s*)?"__rt_concat"\s*\)'
        r'|instruction\(\s*"(?:bl|call) __rt_concat"\s*\))'
    )
    concat_calls = list(direct_concat_call.finditer(production_source))
    for previous, following in zip(concat_calls, concat_calls[1:]):
        between = production_source[previous.end():following.start()]
        if len(between) > 1600:
            continue
        if re.search(r"\bfn\s+[A-Za-z_][A-Za-z0-9_]*\s*\(", between):
            continue
        if (
            "concat_owners::" in between
            or "concat_scratch::emit_persist_concat_suffix(" in between
        ):
            continue
        line = production_source.count("\n", 0, following.start()) + 1
        findings.append(Finding(
            "transient-concat-owner",
            f"{location}:{line}",
            "multi-fragment concat replacement must retire transient inputs through Memoir",
        ))
        break
    direct_fd_storage_access = re.search(
        r"\b(?:emit_fd_slot_(?:grow_)?address|emit_user_filter_instance_pair_address)\s*\(",
        production_source,
    )
    if direct_fd_storage_access is not None:
        findings.append(Finding(
            "fd-storage-access",
            location,
            "fd-indexed storage must use Memoir's typed byte, word, pair or lifecycle operations",
        ))
    return findings


def audit_packed_allocation_geometry(location: str, source: str) -> list[Finding]:
    """Keep packed payload bases and allocator slot widths behind Memoir's typed facade."""
    has_payload_projection = "emit_packed_payload" in source
    has_literal_allocation = (
        "__rt_array_new" in source
        and (PACKED_SLOT_WIDTH_LITERAL.search(source) or PACKED_SLOT_WIDTH_VARIABLE.search(source))
    )
    if not has_payload_projection and not has_literal_allocation:
        return []
    production = without_cfg_test_items(source)
    findings = []
    if location not in DIRECT_PACKED_PAYLOAD_CONSUMERS:
        for match in re.finditer(r"\bemit_packed_payload(?:_aarch64|_x86_64)?\s*\(", production):
            findings.append(Finding(
                "packed-payload-layout",
                f"{location}:{production.count(chr(10), 0, match.start()) + 1}",
                "direct payload-base access is reserved for reviewed bulk or external-ABI consumers",
            ))
    lines = production.splitlines()
    for index, line in enumerate(lines):
        if (PACKED_SLOT_WIDTH_LITERAL.search(line) is None
                and PACKED_SLOT_WIDTH_VARIABLE.search(line) is None):
            continue
        window = "\n".join(lines[index:index + 20])
        if "__rt_array_new" not in window:
            continue
        findings.append(Finding(
            "packed-slot-width",
            f"{location}:{index + 1}",
            "packed allocator widths must be selected through Memoir's PackedSlotWidth",
        ))
    return findings


def audit_archive_symbols(location: str, symbols: str) -> list[Finding]:
    """Require the eval registry and reject compiler emitter definitions in Magician."""
    memoir_symbols = [line for line in symbols.splitlines() if "elephc_memoir" in line]
    findings = []
    for symbol in ("allocate", "resolve", "release"):
        # Legacy and v0 Rust mangling both retain the length-prefixed function path.
        path = f"13elephc_memoir12eval_buffers{len(symbol)}{symbol}"
        if not any(path in line for line in memoir_symbols):
            findings.append(Finding("archive-runtime", location, f"Memoir eval buffer {symbol} is missing"))
    if any("codegen_root" in line for line in memoir_symbols):
        findings.append(Finding("archive-codegen", location, "Magician contains Memoir compiler emitter symbols"))
    return findings


def audit_magician_archive(archive: Path) -> list[Finding]:
    """Inspect Memoir's objects without asking nm to parse unrelated archive members."""
    archive = archive.resolve()
    result = subprocess.run(["ar", "t", str(archive)], check=True, capture_output=True, text=True)
    memoir_members = [name for name in result.stdout.splitlines()
                      if name.startswith("elephc_memoir-") and name.endswith(".o")]
    symbols = ""
    if memoir_members:
        with tempfile.TemporaryDirectory(prefix="elephc-memoir-symbols-") as directory:
            subprocess.run(
                ["ar", "x", str(archive), *memoir_members],
                cwd=directory,
                check=True,
                capture_output=True,
            )
            objects = [str(Path(directory) / name) for name in memoir_members]
            result = subprocess.run(["nm", "-gU", *objects], check=True, capture_output=True, text=True)
            symbols = result.stdout
    return audit_archive_symbols(str(archive), symbols)


def audit_rust_syntax(sources: dict[str, str]) -> list[Finding]:
    """Parse relevant Rust files in one process, including any in-memory mutations."""
    manifest = Path(__file__).with_name("ci") / "memoir-ast/Cargo.toml"
    data = "".join(f"{path}\0{source}\0" for path, source in sources.items())
    run = subprocess.run(["cargo", "run", "--quiet", "--locked", "--manifest-path", str(manifest)],
                         input=data, text=True, check=True, stdout=subprocess.PIPE)
    findings = []
    for line in run.stdout.splitlines():
        path, message = line.split("\t", 1)
        findings.append(Finding("rust-ownership", path, message))
    return findings


def audit_checkout(root: Path) -> list[Finding]:
    """Audit the checkout with Cargo's authoritative interpretation of its manifests."""
    result = subprocess.run(["cargo", "metadata", "--no-deps", "--locked", "--format-version", "1"],
                            cwd=root, check=True, capture_output=True, text=True)
    findings = audit_metadata(json.loads(result.stdout), root)
    memoir_paths = sorted((root / "crates/elephc-memoir/src").rglob("*.rs"))
    memoir_sources = [path.read_text() for path in memoir_paths]
    centralized_symbols = discover_centralized_memory_symbols(memoir_sources)
    for path, source in zip(memoir_paths, memoir_sources):
        findings.extend(audit_source(path.relative_to(root).as_posix(), source))
    owner_context = root / "crates/elephc-magician/src/context/core.rs"
    findings.extend(audit_migrated_owner_fields(
        owner_context.relative_to(root).as_posix(), owner_context.read_text()))
    for location, contract in MIGRATED_SOURCE_CONTRACTS.items():
        path = root / location
        if not path.is_file():
            findings.append(Finding(
                "memoir-delegation", location, "migrated consumer source is missing"))
            continue
        source = path.read_text()
        findings.extend(audit_migrated_source_contract(location, source, contract))
        findings.extend(audit_repeated_calls(location, source))
    for path in sorted((root / "src/phpext").rglob("*.c")):
        findings.extend(audit_hosted_c_allocators(path.relative_to(root).as_posix(), path.read_text()))
    for location in owner_operands():
        if not (root / location).is_file():
            findings.append(Finding("owner-operands", location, "ownership consumer is missing"))
    syntax = {path.relative_to(root).as_posix(): src for path, src in zip(memoir_paths, memoir_sources)}
    for source_root in (root / "src", root / "crates/elephc-magician/src"):
        for path in sorted(source_root.rglob("*")):
            if path.suffix in (".s", ".S", ".asm"):
                location = path.relative_to(root).as_posix()
                findings.extend(audit_memory_assembly_template(location, path.read_text()))
        for path in sorted(source_root.rglob("*.rs")):
            location = path.relative_to(root).as_posix()
            source = path.read_text()
            if location in MIGRATED_SOURCE_CONTRACTS or any(word in source for word in (
                "unsafe", "reference_count", "fd_tables", "owned_bytes", "forget", "ManuallyDrop", "leak", "release",
                "retain", "publish", "cleanup", "retire", "emit_transfer",
            )):
                syntax[location] = source
            if location.startswith("src/"):
                findings.extend(audit_owner_operands(location, source))
            findings.extend(audit_centralized_memory_access(location, source, centralized_symbols))
            findings.extend(audit_mutable_storage_declarations(location, source))
            findings.extend(audit_exception_abi_symbols(location, source))
            findings.extend(audit_protected_callback_geometry(location, source))
            findings.extend(audit_resumable_exception_ownership(location, source))
            findings.extend(audit_class_name_table_access(location, source))
            findings.extend(audit_canonical_value_tags(location, source))
            findings.extend(audit_raw_runtime_identities(location, source))
            findings.extend(audit_raw_ffi_box_ownership(location, source))
            findings.extend(audit_staged_owner_release(location, source))
            findings.extend(audit_raw_ffi_slice_construction(location, source))
            findings.extend(audit_raw_ffi_byte_writes(location, source))
            findings.extend(audit_raw_pointer_access(location, source))
            findings.extend(audit_coroutine_storage_geometry(location, source))
            findings.extend(audit_memoir_storage_geometry(location, source))
            findings.extend(audit_semantic_memory_transactions(location, source))
            findings.extend(audit_packed_allocation_geometry(location, source))
    findings.extend(audit_rust_syntax(syntax))
    return findings


def main() -> int:
    """Run the source audit, the archive audit, or both."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=Path(__file__).resolve().parents[1])
    parser.add_argument("--magician-archive", type=Path, action="append", default=[],
                        help="inspect a built Magician static archive for Memoir symbols")
    parser.add_argument("--archive-only", action="store_true",
                        help="inspect only the supplied Magician archives")
    args = parser.parse_args()
    if args.archive_only and not args.magician_archive:
        parser.error("--archive-only requires --magician-archive")

    try:
        findings = [] if args.archive_only else audit_checkout(args.root.resolve())
        for archive in args.magician_archive:
            findings.extend(audit_magician_archive(archive))
    except subprocess.CalledProcessError as error:
        print(f"Memoir boundary audit could not complete: {error}", file=sys.stderr)
        stderr = error.stderr
        if isinstance(stderr, bytes):
            stderr = stderr.decode(errors="replace")
        if stderr:
            print(stderr.rstrip(), file=sys.stderr)
        return 2
    except (OSError, ValueError, KeyError) as error:
        print(f"Memoir boundary audit could not complete: {error}", file=sys.stderr)
        return 2
    for finding in findings:
        print(f"{finding.location}: [{finding.code}] {finding.message}", file=sys.stderr)
    if findings:
        return 1
    if not args.archive_only:
        print("Memoir boundary: isolated compiler codegen and Magician runtime features; no separate native ABI.")
    if args.magician_archive:
        print("Memoir archive boundary: Magician contains the buffer runtime and no compiler emitters.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
