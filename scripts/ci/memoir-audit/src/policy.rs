//! Purpose: shared names and patterns for boundary rules.
//! Called from: scanner, contracts and emitter checks.
//! Key details: inventories name protected APIs independently of the files being reviewed.
pub const BANNED_TYPES: &[&str] = &[r"BuiltinId", r"PhpType", r"RuntimeFnId"];
pub const BANNED_MODULES: &[&str] = &[
    r"codegen",
    r"codegen_support",
    r"ir",
    r"ir_lower",
    r"pipeline",
    r"types",
];
pub const BANNED_ATTRIBUTES: &[&str] = &[
    r"crate_type",
    r"export_name",
    r"link",
    r"no_mangle",
    r"proc_macro",
];
pub const LEGACY_CENTRALIZED_MEMORY_SYMBOLS: &[&str] = &[
    r"_bzstream_handles",
    r"_class_identity_name_entries",
    r"_class_name_count",
    r"_class_name_entries",
    r"_class_name_missing",
    r"_class_native_xml",
    r"_dir_handles",
    r"_eof_flags",
    r"_fd_slot_sink",
    r"_gc_allocs",
    r"_gc_frees",
    r"_gc_live",
    r"_gc_peak",
    r"_glob_handles",
    r"_heap_buf",
    r"_heap_debug_enabled",
    r"_heap_max",
    r"_heap_off",
    r"_iconv_handles",
    r"_iconv_write_options",
    r"_ob_caps",
    r"_ob_chunk_sizes",
    r"_ob_flags",
    r"_ob_flushing",
    r"_ob_handler_envs",
    r"_ob_handler_stubs",
    r"_ob_implicit_flush",
    r"_ob_in_handler",
    r"_ob_lens",
    r"_ob_level",
    r"_ob_name_lens",
    r"_ob_name_ptrs",
    r"_ob_ptrs",
    r"_ob_started",
    r"_obj_handle_index",
    r"_php_wrapper_fds",
    r"_popen_files",
    r"_runtime_wrapper_class_buf",
    r"_ser_stream",
    r"_std_streams_marked",
    r"_stream_chunk_size",
    r"_stream_connect_host",
    r"_stream_context_notification",
    r"_stream_context_options",
    r"_stream_opened",
    r"_stream_read_filters",
    r"_stream_write_filters",
    r"_tls_sessions",
    r"_user_filter_instances",
    r"_user_filter_vtable_ptrs",
    r"_user_wrapper_context_ptrs",
    r"_user_wrapper_vtable_ptrs",
    r"_user_wrappers",
    r"_web_heap_guard_enabled",
    r"_zip_stream_kind",
    r"_zip_stream_mode",
    r"_zip_stream_mode_len",
    r"_zip_stream_uri",
    r"_zip_stream_uri_len",
    r"_zstream_handles",
];
pub const DIRECT_MEMORY_PRIMITIVES: &[&str] = &[
    r"emit_symbol_address(",
    r"emit_load_symbol_to_reg(",
    r"emit_store_reg_to_symbol(",
    r"emit_store_zero_to_symbol(",
    r".instruction(",
];
pub const STATIC_STORAGE_SYMBOL_PATTERNS: &[&str] = &[
    r###"\bsymbol\s*:\s*"(?P<symbol>_[A-Za-z0-9_]+)""###,
    r###"\b(?:aligned_)?common\s*\(\s*"(?P<symbol>_[A-Za-z0-9_]+)""###,
    r###"\btable\s*\(\s*"(?P<symbol>_[A-Za-z0-9_]+)""###,
    r###"\bStaticOwnerSlot::new\s*\(\s*"(?P<symbol>_[A-Za-z0-9_]+)""###,
    r###"\bStaticRecordHead::new\s*\(\s*"(?P<symbol>_[A-Za-z0-9_]+)""###,
    r###""(?P<symbol>_uncaught_internal_frame_[A-Za-z0-9_]+)""###,
];
pub const STATIC_STORAGE_LOOP_PATTERN: &str = concat!(
    r"(?s)\bfor\s+(?P<variable>[a-z_][A-Za-z0-9_]*)\s+in\s*\[(?P<items>[^\]]*)\]",
    r"\s*\{(?P<body>[^{}]*?)\.(?:aligned_)?common\s*\(\s*(?P<argument>[a-z_][A-Za-z0-9_]*)\s*,",
);
pub const EXCEPTION_ABI_SYMBOLS: &[&str] = &[r"_exc_call_frame_top", r"_exc_handler_top", r"_exc_value"];
pub const PROTECTED_CALLBACK_CONSUMERS: &[&str] = &[
    r"src/codegen_support/runtime/eval_bridge/bit_not.rs",
    r"src/codegen_support/runtime/eval_bridge/callable_adapter.rs",
    r"src/codegen_support/runtime/eval_bridge/lifecycle.rs",
    r"src/codegen_support/runtime/eval_bridge/memory.rs",
    r"src/codegen_support/runtime/eval_bridge/output.rs",
    r"src/codegen_support/runtime/eval_bridge/spl_storage_write.rs",
    r"src/codegen_support/runtime/exceptions/deep_cleanup.rs",
    r"src/codegen_support/runtime/exceptions/owned_values.rs",
    r"src/codegen_support/runtime/exceptions/protected.rs",
    r"src/codegen_support/runtime/objects/native_debug.rs",
    r"src/codegen_support/runtime/strings/mbstring/array_value.rs",
    r"src/codegen_support/runtime/strings/mbstring/array_value/eval_references.rs",
    r"src/codegen_support/runtime/strings/mbstring/callback.rs",
    r"src/codegen_support/runtime/strings/mbstring/callbacks.rs",
    r"src/codegen_support/runtime/strings/mbstring/callbacks/diagnostic.rs",
];
pub const PROTECTED_CALLBACK_OFFSET: &str = concat!(
    r"\bTRY_HANDLER_SLOT_SIZE\b|\[(?:sp, #|rsp \+ )(?:224|232|240|248|256)\]|\b",
    r"(?:emit_load_temporary_stack_slot|load_arg)\([^;\n]*,\s*(?:224|232|240|248|256)\s*\)|\([0-3],",
    r"\s*(?:224|232|240|248)\)",
);
pub const PROTECTED_CALLBACK_REBASED_OFFSET: &str = r"\[(?:sp, #|rsp \+ )(?:320|328|336|344)\]";
pub const DIRECT_PACKED_PAYLOAD_CONSUMERS: &[&str] = &[
    r"src/codegen/lower_inst/builtins/pcntl.rs",
    r"src/codegen/lower_inst/builtins/pcntl_signals.rs",
    r"src/codegen_support/runtime/arrays/array_sum_int.rs",
    r"src/codegen_support/runtime/arrays/array_sum_probe_small.rs",
    r"src/codegen_support/runtime/arrays/keyed_kernels.rs",
];
pub const PACKED_SLOT_WIDTH_LITERAL: &str = concat!(
    r###"\bmov\s+(?:x1|w1|rsi|esi),\s*#?(?:8|16)\b|\bemit_load_int_immediate\([^\n]*(?:"(?:x1|w1|rsi"###,
    r###"|esi)"|int_arg_reg_name\(1\))[^\n]*,\s*(?:8|16)\s*\)"###,
);
pub const PACKED_SLOT_WIDTH_VARIABLE: &str =
    r"(?i)\b(?:const|let)\s+\w*(?:element|slot|stride|width)\w*(?:\s*:\s*[^=;]+)?\s*=\s*(?:8|16)\b";
pub const COROUTINE_GEOMETRY_IDENTIFIER: &str = concat!(
    r"^(?:(?:FIBER|GEN)_[A-Z0-9_]+_OFFSET|FIBER_OBJECT_SIZE|FIBER_START_ARGS_MAX",
    r"|FIBER_START_ARG_LIMIT|FIBER_STATE_(?:NOT_STARTED|RUNNING|SUSPENDED|TERMINATED))$",
);
pub const MEMOIR_STORAGE_GEOMETRY_IDENTIFIER: &str = concat!(
    r"^(?:ITER_[A-Z0-9_]+_OFFSET_DELTA|CALLABLE_DESC_[A-Z0-9_]+_OFFSET|MIXED_(?:VALUE|METHOD",
    r"|RECEIVER)_[A-Z0-9_]+_OFFSET|STRING_(?:METHOD|CLASS)_OFFSET|(?:FOREIGN_CONTEXT",
    r"|CALLBACK)_CAPTURE_OFFSET|THROWABLE_(?:CREATION_LINE_OFFSET|SCANNED_LOCATION_FLAG)",
    r"|TRY_HANDLER_(?:DIAG_DEPTH|JMP_BUF)_OFFSET|(?:PRINT_)?TRACE_STATE_BYTES|TRACE_(?:CURSOR|LIMIT",
    r"|COUNT|OPTIONS|ARRAY)_OFFSET|CALLBACK_(?:LINE|OPTIONS|ARG_COUNT|PRINT_INDEX",
    r"|PRINT_ARG_COUNT)_OFFSET|PCNTL_CPU_(?:CAPACITY|BUFFER_BYTES|COUNT_OFFSET|PID_OFFSET",
    r"|FRAME_BYTES)|PCNTL_WARNING_BUFFER_BYTES|SIGNAL_BUFFER_BYTES|MASK_(?:MODE|RESULT|SIGNALS|COUNT",
    r"|NORMALIZED)_OFFSET|MASK_FRAME_BYTES|SIGINFO_BYTES|WAIT_(?:SIGNALS|COUNT|SECONDS|NANOSECONDS",
    r"|RESULT|NORMALIZED)_OFFSET|WAIT_FRAME_BYTES|NORMALIZE_(?:SOURCE|DEST|INDEX|COUNT",
    r"|CURSOR)_OFFSET|NORMALIZE_FRAME_BYTES|STRING_COERCE_(?:PTR|LEN|INT|FULL)_OFFSET",
    r"|STRING_COERCE_FRAME_BYTES|EXEC_(?:MIXED_CELL_OFFSET|FRAME_BYTES)|CALL_ARG_STRIDE|DESC_(?:PTR",
    r"|CAP|ZERO|STRIDE|INLINE)|MIN_CAPACITY_MASK|(?:ARM|X86)_(?:DESC|FD|CAP)_SLOT)$",
);
pub const RESUMABLE_EXCEPTION_CONSUMERS: &[&str] = &[
    r"src/codegen_support/runtime/arrays/array_map_boxed.rs",
    r"src/codegen_support/runtime/arrays/array_numeric_aggregate.rs",
    r"src/codegen_support/runtime/arrays/array_predicate_boxed.rs",
    r"src/codegen_support/runtime/arrays/array_reduce_boxed.rs",
    r"src/codegen_support/runtime/arrays/array_udiff_uintersect.rs",
    r"src/codegen_support/runtime/arrays/array_walk_boxed.rs",
    r"src/codegen_support/runtime/callables/invoke_owned_args.rs",
];
pub const MIGRATED_OWNER_FIELDS: &[(&str, &str)] = &[
    ("enum_cases", "RuntimeOwnerMap"),
    ("enum_case_values", "RuntimeOwnerMap"),
    ("constants", "RuntimeOwnerMap"),
    ("static_locals", "RuntimeOwnerMap"),
    ("static_properties", "RuntimeOwnerMap"),
    ("class_constants", "RuntimeOwnerMap"),
    ("instance_defaults", "RuntimeOwnerMap"),
    ("error_handlers", "RuntimeOwnerHistory"),
    ("exception_handlers", "RuntimeOwnerHistory"),
    ("pcntl_foreign_callables", "RuntimeOwnerRecordMap"),
];
pub const HOSTED_C_ALLOCATOR: &str = concat!(
    r###"/\*[\s\S]*?\*/|//(?:\\\n|[^\n])*|"(?:\\[\s\S]|[^"\\])*"|'(?:\\[\s\S]|[^'\\])*'|(?P<allocator>"###,
    r"\b(?:malloc|calloc|realloc|reallocarray|aligned_alloc|posix_memalign|free|strdup|strndup)\b)",
);
pub const OWNER_OPERATION: &str = concat!(
    r"\b(?:reference_count\s*::\s*(?:tail_)?(?:retain|release)|fd_tables\s*::\s*emit_(?:publish",
    r"|replace|take)_fd_word|persistent_text::(?:replace_highlight|clear_highlights|load_highlight",
    r"|highlight_bytes)|TAG_OWNER\.(?:guard|allocate|release|unwind)|(?:Native\w*Owner|frame_owners",
    r"|incref|packed_slots|owned_bytes|native_words)::emit_(?:adopt_at|close_at|transfer_at",
    r"|retire_runtime_slot|retain_staged_pointer|try_allocate_frame_bytes|release_frame_vector|release_safe|release",
    r"|retire_spill|reader_guard|reader_unwind|detach_reader|reader_result)|highlight_owners::",
    r"(?:begin_body|end_body|unwind_body|unwind_bytes|dead_slot)|owner\.emit_(?:descriptor|close_at",
    r"|transfer_at|cleanup)|output::emit_hold_process_exception|EvalResultWords::emit_(?:borrow",
    r"|release)_stack_cell|iterator_storage::emit_change_key_owners)\s*\(",
);
pub const PRIVATE_HASH_LIFETIME_SYMBOLS: &[&str] = &[
    r"__rt_hash_grow_owned",
    r"__rt_hash_pin",
    r"__rt_hash_unpin",
    r"__rt_hash_write_guard_claim",
    r"__rt_hash_write_guard_owns",
    r"__rt_hash_write_guard_pop",
    r"__rt_hash_write_guard_push",
];
pub const REFCOUNT_SYMBOLS: &[&str] = &[r"__rt_decref_any", r"__rt_incref"];
pub const RAW_HEAP_CALL_SYMBOLS: &[&str] = &[
    r"__rt_concat_publish",
    r"__rt_concat_reserve",
    r"__rt_heap_alloc",
    r"__rt_heap_free",
    r"__rt_heap_free_safe",
    r"__rt_mixed_from_value",
    r"__rt_strcopy",
];
pub const RAW_ARRAY_OWNER_CALLS: &str =
    r"__rt_(?:heap_(?:alloc|free)\w*|(?:incref|decref)\w*|str_persist|reference_cell_clone\w*)";
pub const RAW_HEAP_EMITTERS: &[&str] = &[
    r".call(",
    r".emit_call_label(",
    r"emit_call_label(",
    r"emit_jump(",
    r"frame_owners::emit_release(",
];
pub const NATIVE_ALLOCATOR: &str =
    r"(?:malloc|calloc|realloc|reallocarray|aligned_alloc|posix_memalign|free|strdup|strndup)";
pub const BRANCH: &str = r"(?i:bl|callq?|b|jmpq?)";
pub const NATIVE_CALL: &str = r"\b(?i:bl|callq?|b|jmpq?)\s+_?(?:malloc|calloc|realloc|reallocarray|aligned_alloc|posix_memalign|free|strdup|strndup)\b";
pub const RAW_MEMORY_TEMPLATE_CALL: &str = r"\b(?i:bl|callq?|b|jmpq?)[ \t]+(?P<symbol>__rt_\w+)\b";
pub const RAW_NULL_BOX: &str = concat!(
    r###"(?m)^[ \t]*[A-Za-z_][A-Za-z0-9_.:]*[.:](?:\bemit_load_value_tag\([^;]*,\s*"(?:x0|[er]ax)","###,
    r"\s*(?:elephc_memoir::)?ValueTag::NULL\s*\);[ \t]*",
    r###"(?://[^\n]*)?\n[ \t]*[A-Za-z_][A-Za-z0-9_.:]*[.:](?:instruction\("(?:mov x1, (?:#0|xzr)"###,
    r###"|mov rdi, 0|xor edi, edi|xor rdi, rdi)"\)|emit_load_int_immediate\([^;]*,\s*"(?:x1|rdi)",\s*0"###,
    r###"\s*\)|emit_load_null_sentinel\([^;]*,\s*"(?:x1|rdi)"\s*\));[ \t]*"###,
    r###"(?://[^\n]*)?\n[ \t]*[A-Za-z_][A-Za-z0-9_.:]*[.:](?:instruction\("(?:mov x2, (?:#0|xzr)"###,
    r###"|mov rsi, 0|xor esi, esi|xor rsi, rsi)"\)|emit_load_int_immediate\([^;]*,\s*"(?:x2|rsi)",\s*0"###,
    r###"\s*\));[ \t]*(?://[^\n]*)?\n[ \t]*|(?:instruction\("(?:mov x1, (?:#0|xzr)|mov rdi, 0"###,
    r###"|xor edi, edi|xor rdi, rdi)"\)|emit_load_int_immediate\([^;]*,\s*"(?:x1|rdi)",\s*0\s*\)"###,
    r###"|emit_load_null_sentinel\([^;]*,\s*"(?:x1|rdi)"\s*\));[ \t]*"###,
    r###"(?://[^\n]*)?\n[ \t]*[A-Za-z_][A-Za-z0-9_.:]*[.:](?:instruction\("(?:mov x2, (?:#0|xzr)"###,
    r###"|mov rsi, 0|xor esi, esi|xor rsi, rsi)"\)|emit_load_int_immediate\([^;]*,\s*"(?:x2|rsi)",\s*0"###,
    r"\s*\));[ \t]*(?://[^\n]*)?\n[ \t]*[A-Za-z_][A-Za-z0-9_.:]*[.:]\bemit_load_value_tag\([^;]*,",
    r###"\s*"(?:x0|[er]ax)",\s*(?:elephc_memoir::)?ValueTag::NULL\s*\);[ \t]*(?://[^\n]*)?\n[ \t]*)"###,
    r###"(?:[A-Za-z_][A-Za-z0-9_.:]*[.:]label\("[^"\n]*"\);[ \t]*"###,
    r###"(?://[^\n]*)?\n[ \t]*)?[A-Za-z_][A-Za-z0-9_.:]*[.:](?:instruction\("(?:bl|call|b"###,
    r###"|jmp) __rt_mixed_from_value"\)|emit_call_label\([^;]*,\s*"__rt_mixed_from_value"\s*\))"###,
);
pub const PHYSICAL_INSTRUCTIONS: &[&str] = &[
    r"ldrb w0, [x0]",
    r"ldrh w0, [x0]",
    r"ldr w0, [x0]",
    r"ldr x0, [x0]",
    r"movzx eax, BYTE PTR [rax]",
    r"movzx eax, WORD PTR [rax]",
    r"mov eax, DWORD PTR [rax]",
    r"mov rax, QWORD PTR [rax]",
    r"ldr s0, [x0]",
    r"ldr d0, [x0]",
    r"str s0, [x0]",
    r"str d0, [x0]",
    r"movss xmm0, DWORD PTR [rax]",
    r"movsd xmm0, QWORD PTR [rax]",
    r"movss DWORD PTR [rax], xmm0",
    r"movsd QWORD PTR [rax], xmm0",
];
pub const MODULES: &[(&str, &[&str])] = &[
    (
        "ptr",
        &[
            "copy",
            "drop_in_place",
            "read",
            "replace",
            "swap",
            "swap_nonoverlapping",
            "write",
        ],
    ),
    ("alloc", &["alloc", "alloc_zeroed", "dealloc", "realloc"]),
    (
        "libc",
        &[
            "aligned_alloc",
            "calloc",
            "free",
            "malloc",
            "memcpy",
            "memmove",
            "memset",
            "posix_memalign",
            "realloc",
            "reallocarray",
            "strdup",
            "strndup",
        ],
    ),
];
pub const RAW_VALUE_LAYOUT: &str = r###""(?:lsr|shr|and|ubfx)\b[^"\n]*(?:#?8\b|0x7f(?:00)?\b|#?127\b)"###;
pub const RAW_KIND_LAYOUT: &str = r###""and\b[^"\n]*(?:0xff\b|#?255\b)"###;
pub const VALUE_TAG_COMMENT: &str = r"(?i)\btag(?:\s+\d+|\s*=|\s+is\b|\s+means\b|\s+identifies\b|$)|\bvalue_tag\b|\bvalue type\b|boxed Mixed\(null\)|PHP object kind";
pub const FOREIGN: &[&str] = &[
    "elephcresult",
    "sqlite_",
    "html-tag",
    "php-tag",
    "tag-name",
    "resource subtype",
    "resource kind",
    "probe bit",
    "request one",
    "type-erased iterable",
    "out.tag",
    "allowed raw tag",
];
pub const STACKED_BOX_RETIREMENT: &str = concat!(
    r###"abi::emit_push_reg\(([^,\n]+), ([^\n]+)\);\s*(?:abi::emit_call_label\(\1, "__rt_incref"\);"###,
    r"\s*)?abi::emit_load_temporary_stack_slot\(\1, \2, 16\);\s*",
    r###"(?:abi::emit_call_label\(\1, "__rt_decref_mixed"\)"###,
    r"|abi::emit_decref_if_refcounted\(\1, &PhpType::Mixed\));\s*abi::emit_pop_reg\(\1, \2\);",
    r"\s*abi::emit_release_temporary_stack\(\1, (?:16|32)\);",
);
pub const DIRECT_CONCAT_CALL: &str = r###"(?:emit_call_label\((?:[^;\n]*,\s*)?"__rt_concat"\s*\)|instruction\(\s*"(?:bl|call) __rt_concat"\s*\))"###;
