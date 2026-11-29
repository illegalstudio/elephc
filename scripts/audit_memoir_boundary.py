#!/usr/bin/env python3
"""Audit Memoir's isolation, migrated owners and optional Magician archive."""
from __future__ import annotations

import argparse
from dataclasses import dataclass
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
CENTRALIZED_MEMORY_SYMBOLS = {
    "_ob_ptrs", "_ob_lens", "_ob_caps", "_ob_handler_stubs", "_ob_handler_envs",
    "_ob_name_ptrs", "_ob_name_lens", "_ob_chunk_sizes", "_ob_flags", "_ob_started",
    "_ob_level", "_ob_in_handler", "_ob_flushing", "_ob_implicit_flush",
    "_stream_context_options", "_stream_context_notification", "_stream_read_filters",
    "_stream_write_filters", "_glob_handles", "_user_filter_instances", "_ser_stream",
    "_class_name_count", "_class_name_entries", "_class_name_missing",
    "_user_wrappers", "_runtime_wrapper_class_buf", "_zip_stream_kind",
    "_zip_stream_uri_len", "_zip_stream_uri", "_zip_stream_mode_len", "_zip_stream_mode",
}
DIRECT_MEMORY_PRIMITIVES = (
    "emit_symbol_address(", "emit_load_symbol_to_reg(", "emit_store_reg_to_symbol(",
    "emit_store_zero_to_symbol(", ".instruction(",
)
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
            "context_leases.release_and_take_if_unreferenced(",
        ),
        "forbidden": ("active_contexts", "detached_contexts"),
    },
    "crates/elephc-magician/src/scope.rs": {
        "required": (
            "cell: RuntimeOwnerSlot",
            "RuntimeOwnerSlot::for_ownership(",
            "cell.for_ownership(ScopeCellOwnership::Owned)",
            ") -> RuntimeOwnerBatch",
            "let mut replaced = RuntimeOwnerBatch::empty()",
            "let mut cells = RuntimeOwnerBatch::empty()",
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
        "required": ("callback_owners: [RuntimeOwnerSlot;",),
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
            "emit_runtime_capture_address(",
            "DescriptorField::Environment",
            "EnvironmentField::CaptureCount",
            "BindingField::ByRef",
            "BindingTag::HEAP_OWNING",
            "emit_compare_binding_tag(",
        ),
        "forbidden": (
            "CALLABLE_DESC_RUNTIME_CAPTURE_OFFSET",
            "HEAP_CAPTURE_TAGS",
            'instruction("bl __rt_heap_alloc")',
            'instruction("call __rt_heap_alloc")',
            'instruction("bl __rt_object_handle_acquire")',
            'instruction("call __rt_object_handle_acquire")',
        ),
    },
    "crates/elephc-memoir/src/callables/layout.rs": {
        "required": (
            "pub struct BindingTag(u64)",
            "pub const HEAP_OWNING: [Self; 6]",
            "pub fn emit_compare_binding_tag(",
        ),
    },
    "crates/elephc-memoir/src/layout.rs": {
        "required": ("pub fn emit_load_mixed_float_payload(",),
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
        "required": ("BindingTag::TAGGED_SCALAR.raw()",),
        "forbidden": ("CALLABLE_BINDING_TAG_TAGGED_SCALAR",),
    },
    "src/codegen/lower_inst/enums.rs": {
        "required": (
            "value: elephc_memoir::ValueTag",
            "emit_compare_value_tag(ctx.emitter, tag_reg, value)",
        ),
        "forbidden": ("value: i64,",),
    },
    "src/codegen/lower_inst/scalar_param_guard.rs": {
        "required": (
            "layout::emit_load_mixed_float_payload(",
            "layout::emit_load_mixed_low(",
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
        ),
    },
    "src/codegen_support/runtime/strings/vsprintf.rs": {
        "required": (
            "layout::emit_load_mixed_tag(",
            "layout::emit_load_mixed_pair(",
            "layout::emit_load_mixed_low(",
        ),
        "forbidden": (
            'instruction("ldr x16, [x16, #8]")',
            'instruction("mov rsi, QWORD PTR [rdi + 8]")',
        ),
    },
    "src/codegen_support/runtime/exceptions/initialize.rs": {
        "required": ("throwable_storage::emit_initialize(",),
    },
    "src/codegen_support/runtime/exceptions/chain.rs": {
        "required": ("__rt_throwable_append_previous",),
    },
    "src/codegen_support/runtime/exceptions/destructor_throw.rs": {
        "required": ("__rt_throwable_take_boxed",),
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
        ),
        "forbidden": ("let slot_offset = (idx + 1) * 16",),
    },
    "src/codegen_support/wrappers/callback.rs": {
        "required": ("callables::layout::emit_load_callback_environment_word(",),
        "forbidden": (
            'instruction(&format!("ldr x19, [{env_reg}]"))',
            'instruction(&format!("mov r12, QWORD PTR [{env_reg}]"))',
        ),
    },
    "src/codegen_support/wrappers/fiber.rs": {
        "required": ("callables::argument_storage::emit_allocate_mixed_array(",),
    },
    "src/codegen_support/runtime/warning_dispatch.rs": {
        "required": ("callables::argument_storage::emit_allocate_mixed_array(",),
    },
    "src/codegen_support/runtime/exceptions/throw_current.rs": {
        "required": (
            "callables::argument_storage::emit_allocate_mixed_array(",
            "callables::argument_storage::emit_append_owned_cell_from_registers(",
            "callables::argument_storage::emit_box_owned_container(",
        ),
    },
    "src/codegen_support/callable_invoker_args.rs": {
        "required": (
            "values::array_header::emit_load_value_type_tag(",
            "callables::argument_storage::emit_box_owned_container(",
        ),
    },
    "src/codegen/lower_inst/callables/scope_probe.rs": {
        "required": ("values::array_header::emit_load_value_type_tag(",),
    },
    "src/codegen/lower_inst/builtins/isset.rs": {
        "required": (
            "values::array_header::emit_load_storage_kind(",
            "values::array_header::emit_load_value_type_tag(",
        ),
    },
    "src/codegen_support/runtime/zval/zval_pack_array_packed.rs": {
        "required": (
            "values::array_header::emit_load_value_type_tag(",
            "array_header::emit_load_element_stride(",
        ),
        "forbidden": ("[x0, #16]", "[rax + 16]"),
    },
    "src/codegen_support/abi/symbols.rs": {
        "required": (
            "symbol_owners::emit_replace_result_owner(",
            "symbol_owners::emit_publish_owner(",
            "emit_drain_symbol_owner(",
        ),
    },
    "src/codegen/context.rs": {
        "required": ("symbol_owners::emit_publish_owner(",),
    },
    "src/codegen/lower_inst/local_stores.rs": {
        "required": (
            "symbol_owners::emit_publish_owner(",
            "symbol_owners::emit_publish_address_owner(",
            "cleanup_fast_paths::scalar_mixed::emit_local_retirement_gate(",
        ),
    },
    "src/codegen/lower_inst/objects/property_stores.rs": {
        "required": ("symbol_owners::emit_publish_address_owner(",),
        "forbidden": ("release_previous_property_value(",),
    },
    "src/codegen/eval_property_helpers/replacement.rs": {
        "required": ("symbol_owners::emit_publish_owner(",),
    },
    "src/codegen/lower_inst/builtins/eval/scope_reload.rs": {
        "required": ("symbol_owners::emit_publish_staged_owner(",),
    },
    "src/codegen/frame.rs": {
        "required": (
            "abi::emit_drain_static_owner(",
            "terminal_cleanup::emit_fixed_point_pass(",
            "__elephc_eval_context_drain_owners_v1",
            "__elephc_eval_context_has_owners_v1",
        ),
        "forbidden": ("emit_static_symbol_value_cleanup(",),
    },
    "src/codegen/web.rs": {
        "required": ("abi::emit_drain_static_owner(",),
        "forbidden": ("emit_release_symbol_value(",),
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
            "symbol_owners::emit_publish_owner(",
            "symbol_owners::emit_drain_symbol_owner(",
        ),
    },
    "src/codegen_support/runtime/emitters/managed.rs": {
        "required": ("arrays::emit_published_graph_destructors(",),
    },
    "src/codegen/lower_inst/externs.rs": {
        "required": ("symbol_owners::emit_publish_owner(",),
    },
    "src/codegen/lower_inst/builtins/pcntl_handlers.rs": {
        "required": ("symbol_owners::emit_replace_owner_record(",),
    },
    "src/codegen_support/runtime/system/pcntl.rs": {
        "required": (
            "symbol_owners::emit_replace_owner_record(",
            "guarded_owners::emit_load_indexed_owner(",
            "guarded_owners::emit_clear_indexed_record(",
        ),
    },
    "src/codegen/lower_inst/builtins/system.rs": {
        "required": ("__rt_exception_cleanup_frames",),
    },
    "crates/elephc-magician/src/interpreter/builtins/core/runtime_introspection.rs": {
        "required": (
            "StagedRuntimeOwners",
            "retire_eval_owner_batch(",
            "finish_eval_owner_batch(",
        ),
    },
    "crates/elephc-magician/src/interpreter/builtins/time/aliases.rs": {
        "required": ("StagedRuntimeOwners",),
    },
    "crates/elephc-magician/src/stream_resources/curl.rs": {
        "required": ("RuntimeOwnerBatch",),
    },
    "crates/elephc-magician/src/stream_resources/owners.rs": {
        "required": ("RuntimeOwnerBatch",),
    },
    "crates/elephc-magician/src/ffi/context.rs": {
        "required": (
            "RuntimeOwnerBatch",
            "__elephc_eval_context_drain_owners_v1",
            "has_context_cell_owners",
        ),
    },
    "crates/elephc-magician/src/ffi/mbstring_array_references.rs": {
        "required": ("StagedRuntimeOwners", "with_runtime_owners(", "take_all().release("),
    },
    "crates/elephc-magician/src/interpreter/dynamic_functions/argument_owners.rs": {
        "required": (
            "RuntimeOwnerBatch",
            "Result<(Vec<EvaluatedCallArg>, RuntimeOwnerBatch), EvalStatus>",
            "retire_eval_owner_batch(",
            "with_mutable_runtime_owners",
            "Ok((evaluated_args, receiver_owners))",
        ),
        "forbidden": ("receiver_owners.transfer()",),
    },
    "src/codegen/eval_constructor_helpers.rs": {
        "required": (
            "throwable_storage::emit_store_message_pair(",
            "throwable_storage::emit_store_code(",
            "throwable_storage::emit_store_previous(",
        ),
    },
    "src/codegen_support/runtime/memoir/resources.rs": {
        "required": ("resource_weak::emit_reuse_registered_cell(",),
        "forbidden": ("CELL_OFFSET", "__rt_incref"),
    },
    "crates/elephc-magician/src/interpreter/scope_cells.rs": {
        "required": (
            "RuntimeOwnerBatch",
            "RuntimeOwnerSlot::for_ownership(",
            "with_runtime_owners(&incoming",
            "finish_eval_owner_batch(",
            "owners.release(",
            ") -> elephc_memoir::runtime_owners::RuntimeOwnerBatch",
            "Ok(update(scope, name))",
        ),
        "forbidden": ("RuntimeOwnerBatch::new(update(",),
    },
    "crates/elephc-magician/src/interpreter/statements/property_write_receivers.rs": {
        "required": ("StagedRuntimeOwners", "with_runtime_owners(", "take_all().release("),
    },
    "crates/elephc-magician/src/interpreter/statements/property_dimension_writes.rs": {
        "required": ("StagedRuntimeOwners", "with_runtime_owners(", "take_at("),
    },
    "crates/elephc-magician/src/interpreter/statements/dimension_writes.rs": {
        "required": ("StagedRuntimeOwners", "with_runtime_owners(", "release_receivers("),
    },
    "crates/elephc-magician/src/interpreter/statements/property_dimension_unset.rs": {
        "required": ("StagedRuntimeOwners", "with_runtime_owners(", "release_receivers("),
    },
    "crates/elephc-magician/src/interpreter/expressions/owned.rs": {
        "required": ("StagedRuntimeOwners", "RuntimeOwnerSlot", "with_runtime_owners(", "take_all().release("),
    },
    "crates/elephc-magician/src/interpreter/array_references.rs": {
        "required": ("StagedRuntimeOwners", "owners.stage("),
    },
    "crates/elephc-magician/src/interpreter/statements/instance_property_access.rs": {
        "required": ("Option<&StagedRuntimeOwners>",),
    },
    "crates/elephc-magician/src/interpreter/statements/static_property_access.rs": {
        "required": ("Option<&StagedRuntimeOwners>",),
    },
    "crates/elephc-magician/src/interpreter/output_handlers.rs": {
        "required": ("StagedRuntimeOwners", "RuntimeOwnerBatch", "with_runtime_owners(", "take_all().release("),
    },
    "crates/elephc-magician/src/interpreter/runtime_ops/simplexml_properties.rs": {
        "required": ("StagedRuntimeOwners", "RuntimeOwnerSlot", "with_runtime_owners(", "take_all().release("),
    },
    "crates/elephc-magician/src/interpreter/statements/local_offset_writes.rs": {
        "required": ("StagedRuntimeOwners", "with_runtime_owners(", "release_receivers("),
    },
    "crates/elephc-magician/src/interpreter/statements/class_resolution.rs": {
        "required": ("StagedRuntimeOwners", "with_runtime_owners(", "release_receivers("),
    },
    "crates/elephc-magician/src/interpreter/builtins/registry/owned_arguments.rs": {
        "required": ("StagedRuntimeOwners", "with_runtime_owners(", "finish_eval_owner_batch("),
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
        ),
        "forbidden": ("owners.take_all().transfer()",),
    },
    "crates/elephc-memoir/src/runtime_owner_frame.rs": {
        "required": ("with_mutable_owner_frame", "visit_mutable::<T>"),
    },
    "crates/elephc-memoir/src/runtime_owners.rs": {
        "required": (
            "pub struct RuntimeOwnerBatch",
            "pub fn contains(&self, cell: &RuntimeCellHandle)",
            "pub fn take_at(&self, index: usize)",
            "pub fn pop(&mut self)",
            "pub struct RuntimeOwnerReplacement",
            "pub struct RuntimeOwnerStack",
            "pub struct StagedRuntimeOwners",
            "pub const fn for_ownership(self, ownership: RuntimeCellOwnership)",
        ),
    },
    "crates/elephc-magician/src/runtime_hooks/owner_frames.rs": {
        "required": ("with_mutable_runtime_owners", "with_mutable_owner_frame("),
    },
    "crates/elephc-magician/src/interpreter/dynamic_functions/function_staging.rs": {
        "required": ("with_mutable_runtime_owners", "RuntimeOwnerBatch"),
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
        ),
    },
    "crates/elephc-magician/src/interpreter/expressions/closures.rs": {
        "required": ("StagedRuntimeOwners", "finish_eval_owner_batch("),
    },
    "crates/elephc-magician/src/runtime_hooks/release.rs": {
        "required": ("release_native_owner_batch", "RuntimeOwnerBatch", "cells.release("),
    },
    "crates/elephc-magician/src/runtime_hooks/object_owners.rs": {
        "required": (
            "StagedRuntimeOwners",
            "object_owners::replace(identity, retained)",
            "values.release_owner_batch(retained)",
        ),
        "forbidden": (
            "retained.take_all().transfer()",
            "fn owned_children(",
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
        "required": ("RuntimeOwnerSlot", "with_runtime_owners(&arg_array"),
    },
    "crates/elephc-magician/src/runtime_hooks/ops.rs": {
        "required": ("StagedRuntimeOwners", "with_runtime_owners(&arg_array"),
    },
    "crates/elephc-magician/src/runtime_hooks/ops/collection_calls.rs": {
        "required": ("RuntimeOwnerSlot", "with_runtime_owners(&value"),
    },
    "crates/elephc-magician/src/interpreter/builtins/registry/callable/execution.rs": {
        "required": ("RuntimeOwnerBatch", "arguments.finish("),
    },
    "crates/elephc-magician/src/interpreter/pcntl_escape.rs": {
        "required": ("RuntimeOwnerBatch", "with_mutable_runtime_owners", "pending.pop()"),
        "forbidden": ("Vec<(RuntimeCellHandle, bool)>",),
    },
    "crates/elephc-magician/src/interpreter/bytecode/vm.rs": {
        "required": (
            "stack: RuntimeOwnerStack",
            "RuntimeOwnerStack::empty()",
            "impl RuntimeOwners for Vm",
            "with_mutable_runtime_owners",
        ),
        "forbidden": ("stack: Vec<RuntimeCellHandle>",),
    },
    "crates/elephc-magician/src/interpreter/control.rs": {
        "required": (
            "impl RuntimeOwners for EvalControl",
            "impl RuntimeOwners for EvaluatedCallArg",
        ),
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
        "required": ("RuntimeOwnerReplacement", "owner.finish("),
    },
    "crates/elephc-magician/src/interpreter/dynamic_functions/closure_execution.rs": {
        "required": ("with_runtime_scope_owners", "result.as_ref().ok()"),
    },
    "crates/elephc-magician/src/interpreter/statements/dynamic_method_execution.rs": {
        "required": ("with_runtime_scope_owners", "result.as_ref().ok()"),
    },
    "crates/elephc-magician/src/interpreter/statements/native_method_execution.rs": {
        "required": ("RuntimeOwnerSlot", "with_runtime_owners(&result.as_ref().ok()"),
    },
    "crates/elephc-magician/src/interpreter/builtins/core/call_user_func.rs": {
        "required": ("RuntimeOwnerSlot", "callback.borrowed()"),
    },
    "crates/elephc-magician/src/interpreter/builtins/core/call_user_func_array.rs": {
        "required": ("RuntimeOwnerSlot", "callback.borrowed()"),
    },
    "crates/elephc-magician/src/interpreter/builtins/raw_memory/buffer_free.rs": {
        "required": ("RuntimeOwnerSlot", "finish_eval_argument_values("),
    },
    "crates/elephc-magician/src/interpreter/statements/loop_statements.rs": {
        "required": (
            "RuntimeOwnerSlot",
            "release_staged_cells(",
            "retire_replaced_scope_cells(",
        ),
    },
    "crates/elephc-magician/src/interpreter/include_exec.rs": {
        "required": ("RuntimeOwnerSlot", "with_runtime_owners(&source", "with_runtime_owners(&path"),
    },
    "crates/elephc-magician/src/interpreter/expressions/control_operators.rs": {
        "required": ("RuntimeOwnerSlot", "with_runtime_owners(&result.as_ref().ok()", "with_runtime_owners(&thrown"),
    },
    "crates/elephc-magician/src/interpreter/statements/property_dimension_guards.rs": {
        "required": ("RuntimeOwnerSlot", "with_runtime_owners(&current"),
    },
    "crates/elephc-magician/src/interpreter/statements/constant_evaluation.rs": {
        "required": ("RuntimeOwnerSlot", "with_runtime_owners(&equal", "with_runtime_owners(&value"),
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
        "required": ("with_eval_operands", "RuntimeOwnerSlot", "with_runtime_owners(&iterator"),
    },
    "crates/elephc-magician/src/interpreter/builtins/class_metadata.rs": {
        "required": ("with_collection_cells", "owners.stage(values.array_get("),
    },
    "crates/elephc-magician/src/interpreter/builtins/core/object_inventory.rs": {
        "required": ("with_collection_cells", "owners.stage(values.reflection_property_names("),
    },
    "crates/elephc-magician/src/interpreter/builtins/symbols/is_a.rs": {
        "required": ("with_collection_cells", "owners.stage(values.array_get("),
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
        "required": ("StagedRuntimeOwners", "RuntimeOwnerSlot", "owners.finish("),
    },
    "crates/elephc-magician/src/interpreter/generics/types.rs": {
        "required": ("with_collection_cells", "owners.stage(values.array_iter_value("),
    },
    "crates/elephc-magician/src/interpreter/builtins/json/json_decode.rs": {
        "required": ("with_collection_cells", "with_collection_result"),
    },
    "crates/elephc-magician/src/ffi/execute.rs": {
        "required": ("RuntimeOwnerSlot", "with_runtime_scope_owners"),
    },
    "crates/elephc-magician/src/interpreter/statements/reflection_instantiation.rs": {
        "required": ("with_collection_cells", "RuntimeOwnerSlot"),
    },
    "crates/elephc-magician/src/interpreter/operands.rs": {
        "required": (
            "StagedRuntimeOwners",
            "RuntimeOwnerSlot",
            "owners.finish(",
            "finish_eval_owner_batch(",
            "ReleaseOrder::Reverse",
        ),
        "forbidden": (
            "receiver_owners.into_iter().map(RuntimeOwnerSlot::new)",
            "receiver_owners.iter().map(RuntimeOwnerSlot::take)",
        ),
    },
    "crates/elephc-magician/src/interpreter/builtins/core/native_debug.rs": {
        "required": ("StagedRuntimeOwners", "with_runtime_owners(&owners"),
    },
    "crates/elephc-magician/src/interpreter/builtins/core/print_r.rs": {
        "required": ("with_eval_value_lease", "StagedRuntimeOwners"),
    },
    "crates/elephc-magician/src/interpreter/builtins/core/var_dump.rs": {
        "required": ("with_eval_value_lease",),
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
    "crates/elephc-magician/src/interpreter/statements/property_dispatch.rs": {
        "required": ("eval_owned_dynamic_class_name(",),
    },
    "crates/elephc-magician/src/interpreter/statements/array_updates.rs": {
        "required": (
            "eval_owned_dynamic_class_name(",
            "with_runtime_owners(&owner",
            "values.release(owner.take())",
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
        "required": ("RuntimeOwnerSlot", "with_runtime_owners(&closure", "with_eval_value_lease"),
    },
    "crates/elephc-magician/src/interpreter/statements/reference_writeback.rs": {
        "required": ("eval_release_value(context, values, replaced)",),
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
            "activation_records::emit_save_gc_release_suppression(",
            "activation_records::emit_restore_gc_release_suppression(",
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
            "layout::emit_load_mixed_tag(",
            "layout::emit_load_mixed_low(",
        ),
        "forbidden": ("add x0, x4, #24", "lea rdi, [r8 + 24]"),
    },
    "src/codegen/lower_inst/runtime_calls.rs": {
        "required": ("hash_layout::emit_value_address_from_entry(",),
        "forbidden": ("add x0, x4, #24", "lea rdi, [r8 + 24]"),
    },
    "src/codegen_support/runtime/strings/mbstring/capture_hash.rs": {
        "required": (
            "hash_layout::emit_store_entry_value(",
            "hash_layout::emit_load_header_field(",
        ),
        "forbidden": (
            "[x4, #24]", "[x4, #40]", "[r8 + 24]", "[r8 + 32]", "[r8 + 40]",
            'instruction(if arm { "ldr x9, [x0]" }',
            'instruction(if arm { "ldr x10, [x0, #8]" }',
        ),
    },
    "src/codegen_support/runtime/arrays/array_internal_pointer.rs": {
        "required": (
            "hash_layout::emit_entry_key(",
            "hash_layout::emit_entry_value(",
        ),
        "forbidden": ("[x10, #16]", "[x10, #24]", "[r10 + 16]", "[r10 + 24]"),
    },
    "src/codegen_support/runtime/arrays/hash_may_have_cyclic_values.rs": {
        "required": (
            "hash_layout::emit_load_header_field(",
            "hash_layout::emit_load_entry_field(",
        ),
        "forbidden": ("[rax + 8]", "[x0, #8]", "[r12 + 40]", "[x12, #40]"),
    },
    "src/codegen_support/runtime/arrays/hash_spread.rs": {
        "required": (
            "hash_layout::emit_load_header_field(",
            "hash_layout::emit_load_entry_field(",
        ),
        "forbidden": ("[x0, #8]", "[x10, #16]", "[r10 + 8]", "[rcx + 16]"),
    },
    "src/codegen_support/runtime/arrays/array_take_boxed.rs": {
        "required": (
            "hash_layout::emit_load_header_field(",
            "hash_layout::emit_entry_value(",
        ),
        "forbidden": ("QWORD PTR [rax], 0", "QWORD PTR [rdi], 0"),
    },
    "src/codegen_support/runtime/arrays/array_reverse_boxed.rs": {
        "required": (
            "container_header::emit_load_count(",
            "hash_layout::emit_order_edge(",
        ),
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
            "layout::emit_store_mixed_triple(",
            "layout::emit_temporary_mixed_cell_address(",
        ),
        "forbidden": (
            'instruction("stp x3, x4, [sp, #0]")',
            'instruction("stp x3, x4, [sp, #32]")',
        ),
    },
    "src/codegen_support/runtime/objects/mixed_array_fetch_for_write.rs": {
        "required": (
            "layout::emit_load_mixed_tag(",
            "layout::emit_load_mixed_low(",
            "packed_slots::emit_load_length(",
        ),
        "forbidden": (
            'instruction("ldr x11, [x0]")',
            'instruction("mov r11, QWORD PTR [rax]")',
        ),
    },
    "src/codegen_support/runtime/zval/zval_pack.rs": {
        "required": (
            "layout::emit_load_mixed_pair(",
            "layout::emit_load_mixed_tag(",
        ),
    },
    "src/codegen_support/runtime/strings/mbstring/snapshot.rs": {
        "required": ("array_header::emit_load_element_stride(",),
        "forbidden": ("[x0, #16]", "[rdi + 16]"),
    },
    "src/codegen_support/runtime/arrays/array_walk_boxed.rs": {
        "required": ("CleanupBoundary::new(",),
        "forbidden": ("emit_save_frame_try_prefix", "TRY_HANDLER_JMP_BUF_OFFSET"),
    },
    "src/codegen_support/runtime/arrays/array_udiff_uintersect.rs": {
        "required": ("CleanupBoundary::new(",),
        "forbidden": ("emit_save_frame_try_prefix", "TRY_HANDLER_JMP_BUF_OFFSET"),
    },
    "src/codegen_support/runtime/arrays/array_reduce_boxed.rs": {
        "required": ("CleanupBoundary::new(",),
        "forbidden": ("emit_save_frame_try_prefix", "TRY_HANDLER_JMP_BUF_OFFSET"),
    },
    "src/codegen_support/runtime/arrays/array_predicate_boxed.rs": {
        "required": ("CleanupBoundary::new(",),
        "forbidden": ("emit_save_frame_try_prefix", "TRY_HANDLER_JMP_BUF_OFFSET"),
    },
    "src/codegen_support/runtime/arrays/array_numeric_aggregate.rs": {
        "required": ("CleanupBoundary::new(",),
        "forbidden": ("emit_save_frame_try_prefix", "TRY_HANDLER_JMP_BUF_OFFSET"),
    },
    "src/codegen_support/runtime/arrays/array_map_boxed.rs": {
        "required": ("CleanupBoundary::new(",),
        "forbidden": ("emit_save_frame_try_prefix", "TRY_HANDLER_JMP_BUF_OFFSET"),
    },
    "src/codegen_support/runtime/callables/invoke_owned_args.rs": {
        "required": ("CleanupBoundary::new(", "boundary.emit_park_exception("),
        "forbidden": ("emit_save_frame_try_prefix", "TRY_HANDLER_JMP_BUF_OFFSET"),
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
        ),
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
    "src/codegen_support/runtime/system/json_encode_object.rs": {
        "required": (
            "emit_load_json_header_field(",
            "emit_json_property_row_address(",
            "emit_load_json_property_field(",
        ),
        "forbidden": ("add x13, x13, #24", "add rdi, 24"),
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
        "required": (
            "ProcessField",
            "emit_load_process_field(",
            "emit_store_process_field(",
        ),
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
            "RUNTIME_WRAPPER_CLASS.append(",
            "append_zip_metadata(",
        ),
        "forbidden": ("comm_directive(\"_zip_stream_", "comm_directive(\"_runtime_wrapper_class_buf"),
    },
    "src/codegen_support/runtime/io/user_filter.rs": {
        "required": ("UserFilterVtableField::Filter", "UserFilterVtableField::BrigadeArity"),
    },
    "src/codegen_support/runtime/io/user_filter/attach.rs": {
        "required": ("UserFilterVtableField::ParamsOffset", "UserFilterVtableField::OnCreate"),
    },
    "src/codegen_support/runtime/io/user_filter_brigade.rs": {
        "required": ("UserFilterVtableField::BoxedParams",),
    },
    "src/codegen_support/runtime/io/user_filter_lifecycle.rs": {
        "required": ("UserFilterVtableField::OnClose",),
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
        "required": ("throwable_storage::emit_load_message_pair(", "throwable_storage::emit_load_code("),
    },
    "src/codegen/lower_inst/core_closures.rs": {
        "required": (
            "callables::layout::runtime_descriptor_bytes(",
            "callables::layout::emit_load_runtime_capture_word(",
        ),
        "forbidden": ("CALLABLE_DESC_RUNTIME_CAPTURE_OFFSET",),
    },
    "crates/elephc-magician/src/interpreter/builtins/registry/callable/ownership.rs": {
        "required": ("receiver_owner: RuntimeOwnerSlot",),
        "forbidden": (
            "callable: EvaluatedCallable,\n    receiver_owner: Option<RuntimeCellHandle>",
        ),
    },
    "crates/elephc-magician/src/interpreter/bytecode/vm/activation.rs": {
        "required": ("args.take_at(index)",),
    },
    "src/codegen_support/runtime/arrays/usort_str.rs": {
        "required": (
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


def rust_tokens(source: str) -> list[Token]:
    """Skip nested comments, escaped/raw strings, chars and lifetime punctuation."""
    tokens = []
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
            line += source[start:i].count("\n")
            continue
        raw = re.match(r'(?:br|cr|r)(#*)"', source[i:])
        if raw:
            terminator = '"' + raw.group(1)
            end = source.find(terminator, i + raw.end())
            if end < 0:
                raise ValueError("unterminated Rust raw string")
            i = end + len(terminator)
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
        ident = re.match(r'(?:r#)?([A-Za-z_][A-Za-z0-9_]*)', source[i:])
        if ident:
            tokens.append(Token(ident.group(1), line))
            i += ident.end()
            continue
        if source.startswith("::", i):
            tokens.append(Token("::", line))
            i += 2
        else:
            tokens.append(Token(source[i], line))
            i += 1
    return tokens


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


def audit_migrated_source_contract(
    location: str,
    source: str,
    contract: dict[str, tuple[str, ...]],
) -> list[Finding]:
    """Keep migrated consumers on Memoir APIs instead of restoring physical policy locally."""
    findings = []
    for required in contract.get("required", ()):
        if required not in source:
            findings.append(Finding(
                "memoir-delegation",
                location,
                f"migrated consumer must delegate through {required}",
            ))
    for forbidden in contract.get("forbidden", ()):
        if forbidden in source:
            findings.append(Finding(
                "consumer-policy",
                location,
                f"migrated consumer must not own physical memory policy {forbidden}",
            ))
    for required in contract.get("required_regex", ()):
        if re.search(required, source) is None:
            findings.append(Finding(
                "memoir-delegation",
                location,
                f"migrated consumer must match Memoir delegation pattern {required}",
            ))
    for forbidden in contract.get("forbidden_regex", ()):
        if re.search(forbidden, source) is not None:
            findings.append(Finding(
                "consumer-policy",
                location,
                f"migrated consumer must not match local memory policy {forbidden}",
            ))
    return findings


def audit_centralized_memory_access(location: str, source: str) -> list[Finding]:
    """Reject direct access to physical runtime storage now owned by Memoir."""
    findings = []
    for line_number, line in enumerate(source.splitlines(), 1):
        if not any(primitive in line for primitive in DIRECT_MEMORY_PRIMITIVES):
            continue
        for symbol in CENTRALIZED_MEMORY_SYMBOLS:
            if f'"{symbol}"' in line:
                findings.append(Finding(
                    "physical-memory-access",
                    f"{location}:{line_number}",
                    f"runtime storage {symbol} must be addressed through Memoir",
                ))
    return findings


def audit_canonical_value_tags(location: str, source: str) -> list[Finding]:
    """Reject new numeric tag identities outside Memoir's named constants."""
    findings = []
    for match in re.finditer(r"\bValueTag::new\s*\(\s*\d+\s*\)", source):
        line = source.count("\n", 0, match.start()) + 1
        findings.append(Finding(
            "value-tag",
            f"{location}:{line}",
            "numeric value tags must use a named elephc_memoir::ValueTag constant",
        ))
    return findings


def audit_class_name_table_access(location: str, source: str) -> list[Finding]:
    """Require every dense class-name table base to flow through Memoir's row projection."""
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
    result = subprocess.run(["ar", "t", str(archive)], check=True, capture_output=True, text=True)
    memoir_members = [name for name in result.stdout.splitlines()
                      if name.startswith("elephc_memoir-") and name.endswith(".o")]
    symbols = ""
    if memoir_members:
        with tempfile.TemporaryDirectory(prefix="elephc-memoir-symbols-") as directory:
            objects = []
            for index, name in enumerate(memoir_members):
                result = subprocess.run(["ar", "p", str(archive), name], check=True, capture_output=True)
                obj = Path(directory) / f"{index}.o"
                obj.write_bytes(result.stdout)
                objects.append(str(obj))
            result = subprocess.run(["nm", "-gU", *objects], check=True, capture_output=True, text=True)
            symbols = result.stdout
    return audit_archive_symbols(str(archive), symbols)


def main() -> int:
    """Audit this checkout with Cargo's authoritative interpretation of its manifests."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=Path(__file__).resolve().parents[1])
    parser.add_argument("--magician-archive", type=Path, action="append", default=[],
                        help="inspect a built Magician static archive for Memoir symbols")
    args = parser.parse_args()
    root = args.root.resolve()
    try:
        result = subprocess.run(["cargo", "metadata", "--no-deps", "--locked", "--format-version", "1"],
                                cwd=root, check=True, capture_output=True, text=True)
        metadata = json.loads(result.stdout)
        findings = audit_metadata(metadata, root)
        for path in sorted((root / "crates/elephc-memoir/src").rglob("*.rs")):
            findings.extend(audit_source(path.relative_to(root).as_posix(), path.read_text()))
        owner_context = root / "crates/elephc-magician/src/context/core.rs"
        findings.extend(audit_migrated_owner_fields(
            owner_context.relative_to(root).as_posix(), owner_context.read_text()))
        for location, contract in MIGRATED_SOURCE_CONTRACTS.items():
            path = root / location
            if not path.is_file():
                findings.append(Finding(
                    "memoir-delegation", location, "migrated consumer source is missing"))
                continue
            findings.extend(audit_migrated_source_contract(
                location, path.read_text(), contract))
        for source_root in (root / "src", root / "crates/elephc-magician/src"):
            for path in sorted(source_root.rglob("*.rs")):
                location = path.relative_to(root).as_posix()
                source = path.read_text()
                findings.extend(audit_centralized_memory_access(location, source))
                findings.extend(audit_class_name_table_access(location, source))
                findings.extend(audit_canonical_value_tags(location, source))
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
    print("Memoir boundary: isolated compiler codegen and Magician runtime features; no separate native ABI.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
