//! Purpose:
//! Registry direct-hook invariant tests for source-sensitive builtins.
//!
//! Called from:
//! - `cargo test -p elephc-magician` through Rust's test harness.
//!
//! Key details:
//! - Assertions use registry metadata APIs rather than dispatcher literals.

use super::*;

/// Verifies source-sensitive behavior is declared by each builtin binding.
#[test]
fn source_argument_bindings_are_explicit_and_have_direct_hooks() {
    let mut source_arguments = eval_declared_builtin_function_names()
        .iter()
        .copied()
        .filter(|name| eval_declared_builtin_requires_source_arguments(name))
        .collect::<Vec<_>>();
    source_arguments.sort_unstable();
    // `extract` writes the CALLER's variables, so it needs the source arguments to reach its
    // direct hook (codegen test `eval::test_eval_extract_reaches_its_direct_hook`).
    assert_eq!(
        source_arguments,
        [
            "buffer_free",
            "call_user_func",
            "call_user_func_array",
            "clone",
            "extract",
            "forward_static_call",
            "forward_static_call_array",
            "get_defined_vars",
            "implode",
        ]
    );
    for name in source_arguments {
        assert!(
            eval_declared_builtin_spec(name).is_some_and(|spec| spec.direct.is_some()),
            "{name} must retain its direct hook"
        );
    }
}

/// Verifies non-runtime direct-call fallback is limited to source-sensitive pre-dispatch.
#[test]
fn declared_builtin_registry_marks_only_pre_dispatched_adapters_without_direct_hooks() {
        let mut without_direct: Vec<&str> = eval_declared_builtin_function_names()
            .iter()
            .copied()
            .filter(|name| {
                eval_declared_builtin_spec(name)
                    .is_some_and(|spec| spec.direct.is_none() && spec.runtime_builtin.is_none())
            })
            .collect();
        without_direct.sort_unstable();

        assert_eq!(
            without_direct,
            [
                "array_pop",
                "array_push",
                "array_shift",
                "array_splice",
                "array_unshift",
                "array_walk",
                "array_walk_recursive",
                "arsort",
                "asort",
                "end",
                "flock",
                "fsockopen",
                "krsort",
                "ksort",
                "natcasesort",
                "natsort",
                "next",
                "pfsockopen",
                "prev",
                "proc_open",
                "reset",
                "rsort",
                "settype",
                "shuffle",
                "sort",
                "stream_select",
                "stream_socket_accept",
                "stream_socket_recvfrom",
                "uasort",
                "uksort",
                "usort",
            ]
        );
}

/// Limits runtime-backed adapters to reviewed signature gaps; other bindings use shared dispatch.
///
/// `headers_sent()` joined `intval()` and `round()`: its two by-reference outputs are bound by the
/// direct adapter, while the flag itself still comes from the runtime.
#[test]
fn runtime_builtin_bindings_keep_only_reviewed_signature_adapters() {
    for runtime_id in elephc_builtin_contract::RuntimeBuiltinId::ALL {
        let contract = elephc_builtin_contract::lookup_id(runtime_id.builtin_id())
            .expect("runtime builtin contract must exist");
        if !matches!(elephc_builtin_contract::eval_support(contract),
            elephc_builtin_contract::BackendSupport::Implemented(_)) {
            assert!(eval_raw_declared_builtin_spec(contract.name).is_none(),
                "{} must remain unavailable until its declared adapter is implemented", contract.name);
            continue;
        }
        let spec = eval_raw_declared_builtin_spec(contract.name)
            .expect("runtime builtin must have an eval binding");
        // `serialize` / `unserialize` never take the shared helper from eval
        // (`elephc_builtin_contract::eval_execution`): an object of an eval-declared class exists
        // only in the interpreter, so they stay plain interpreter adapters.
        if matches!(
            runtime_id,
            elephc_builtin_contract::RuntimeBuiltinId::Serialize
                | elephc_builtin_contract::RuntimeBuiltinId::Unserialize
        ) {
            assert_eq!(spec.runtime_builtin, None, "{}", contract.name);
            assert!(spec.direct.is_some() || spec.values.is_some(), "{}", contract.name);
            continue;
        }
        assert_eq!(spec.runtime_builtin, Some(runtime_id));
        if matches!(
            runtime_id,
            elephc_builtin_contract::RuntimeBuiltinId::Intval
                | elephc_builtin_contract::RuntimeBuiltinId::Round
                | elephc_builtin_contract::RuntimeBuiltinId::MemoryGetUsage
                | elephc_builtin_contract::RuntimeBuiltinId::MemoryGetPeakUsage
                | elephc_builtin_contract::RuntimeBuiltinId::HeadersSent
                | elephc_builtin_contract::RuntimeBuiltinId::Header
                | elephc_builtin_contract::RuntimeBuiltinId::HttpResponseCode
        ) {
            assert!(spec.direct.is_some(), "{} needs a direct adapter", spec.name);
            assert!(spec.values.is_some(), "{} needs a values adapter", spec.name);
        } else {
            assert!(spec.direct.is_none(), "{} must use runtime dispatch", spec.name);
            assert!(spec.values.is_none(), "{} must use runtime dispatch", spec.name);
        }
    }
}
