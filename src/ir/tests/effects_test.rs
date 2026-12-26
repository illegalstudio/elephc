//! Purpose:
//! Verifies the EIR effect bitset and deterministic effect names.
//!
//! Called from:
//! - `crate::ir::tests`.
//!
//! Key details:
//! - Pure means no bits; observable operations must survive dead-code passes.

use crate::ir::{Effects, Op, RuntimeFnId};
use crate::types::PhpType;

/// Every direct output opcode can cross into a throwing hosted PHP callback.
#[test]
fn hosted_output_opcodes_are_throwing_effect_boundaries() {
    let required = Effects::OUTPUT | Effects::MAY_THROW;
    for op in [
        Op::EchoValue,
        Op::PrintValue,
        Op::WriteStrStdout,
        Op::WriteStdout,
        Op::Warn,
    ] {
        assert!(op.default_effects().contains(required), "{op:?}");
    }
}

/// Replacement results use independent scratch storage rather than borrowing their inputs.
#[test]
fn string_replacement_results_do_not_keep_argument_owners_alive() {
    for target in [RuntimeFnId::StrReplace, RuntimeFnId::StrIreplace] {
        assert_eq!(
            target.result_ownership(),
            crate::builtins::semantics::BuiltinResultOwnership::Independent,
            "{target:?}",
        );
    }
}

/// Reference publication checks access borrow state and may allocate a catchable Error.
#[test]
fn reference_publication_effects_preserve_borrow_guards_and_local_promotion() {
    let guard = Effects::READS_GLOBAL | Effects::WRITES_GLOBAL | Effects::READS_HEAP
        | Effects::WRITES_HEAP | Effects::ALLOC_HEAP | Effects::MAY_THROW
        | Effects::REFCOUNT_OP;
    for op in [Op::ClosureNew, Op::PropSet] {
        assert!(op.default_effects().contains(guard), "{op:?}");
        assert!(!op.default_effects().is_pure(), "{op:?}");
    }
    assert!(Op::ClosureNew.default_effects().contains(Effects::READS_LOCAL | Effects::WRITES_LOCAL));
}

/// Tandem sorting separates owners, changes both arrays and rejects invalid runtime inputs.
#[test]
fn multisort_effects_preserve_mutation_cow_and_validation() {
    let required = Effects::READS_HEAP | Effects::WRITES_HEAP | Effects::ALLOC_HEAP
        | Effects::REFCOUNT_OP | Effects::MAY_THROW | Effects::MAY_FATAL;
    assert_eq!(RuntimeFnId::ArrayMultisort.effects(), required);
    assert_eq!(RuntimeFnId::ArrayMultisort.intrinsic_effects(), required);
}

/// Array callbacks and cleanup stay observable without inventing a surrounding I/O event.
#[test]
fn array_callback_effects_preserve_barriers_without_claiming_io_boundaries() {
    let io_boundary = Effects::BLOCKING_IO | Effects::NETWORK_IO;
    let expected = Effects::all() & !io_boundary;
    for target in [
        RuntimeFnId::ArrayFilter,
        RuntimeFnId::ArrayFind,
        RuntimeFnId::ArrayFindKey,
        RuntimeFnId::ArrayAny,
        RuntimeFnId::ArrayAll,
        RuntimeFnId::ArrayReduce,
        RuntimeFnId::ArrayUdiff,
        RuntimeFnId::ArrayUintersect,
        RuntimeFnId::ArrayWalk,
        RuntimeFnId::ArrayWalkRecursive,
    ] {
        assert_eq!(target.effects(), expected, "{target:?}");
        assert_eq!(target.intrinsic_effects(), expected, "{target:?}");
        assert!(expected.may_observe() && expected.may_mutate() && expected.is_observable());
        assert!(!target.monitoring_policy().is_evented(), "{target:?}");
    }
}

/// `array_map()` validates a boxed source at run time and raises PHP's TypeError.
///
/// The checker admits `mixed`/union sources, so the lowering owns the
/// `Argument #2 ($array) must be of type array` guard. A discarded call must stay observable
/// and a surrounding `try` must keep its handler for the error to remain catchable.
#[test]
fn array_map_intrinsic_effects_keep_the_boxed_source_type_error() {
    let effects = RuntimeFnId::ArrayMap.intrinsic_effects();
    assert!(effects.contains(Effects::MAY_THROW), "{effects:?}");
    assert!(effects.contains(Effects::READS_HEAP | Effects::ALLOC_HEAP), "{effects:?}");
}

/// Joins may invoke string conversions and destructors even when their string result is discarded.
#[test]
fn implode_effects_preserve_string_conversion_callbacks() {
    let effects = RuntimeFnId::Implode.effects();
    let io_boundary = Effects::BLOCKING_IO | Effects::NETWORK_IO;
    assert_eq!(effects, Effects::all() & !io_boundary);
    assert!(effects.is_observable());
    assert!(effects.contains(Effects::WRITES_GLOBAL | Effects::MAY_THROW | Effects::REFCOUNT_OP));
    assert!(!effects.intersects(io_boundary));
    assert_eq!(RuntimeFnId::Implode.intrinsic_effects(), effects);
}

/// Both explicit collection and automatic safe points can execute arbitrary throwing destructors.
#[test]
fn collection_effects_include_destructor_callbacks() {
    let collect = crate::ir::GcControlOp::Collect.effects();
    assert_eq!(collect, Effects::all());
    assert_eq!(Op::GcCollect.default_effects(), collect);
    assert_eq!(Op::GcControl.default_effects(), collect);
    assert_eq!(crate::ir::GcControlOp::Disable.effects(), Effects::WRITES_GLOBAL);
    assert_eq!(crate::ir::GcControlOp::Enabled.effects(), Effects::READS_GLOBAL);
}

/// Boxed array projections read mutable storage, allocate owners, and may reject invalid runtime tags.
#[test]
fn array_projection_effects_preserve_heap_reads_and_failures() {
    let required = Effects::READS_HEAP | Effects::ALLOC_HEAP | Effects::REFCOUNT_OP
        | Effects::MAY_THROW | Effects::MAY_FATAL;
    for target in [RuntimeFnId::ArrayMerge, RuntimeFnId::ArrayReverse, RuntimeFnId::ArrayValues] {
        assert!(target.effects().contains(required), "{target:?}");
        assert!(!target.effects().is_pure(), "{target:?}");
    }
}

/// Iterator cleanup releases owned string anchors and must survive dead-code elimination.
#[test]
fn iter_end_effects_include_refcount_cleanup() {
    assert_eq!(
        Op::IterEnd.default_effects(),
        Effects::READS_HEAP | Effects::WRITES_HEAP | Effects::REFCOUNT_OP | Effects::MAY_DEOPT
    );
}

/// Warning-capable operations must not be reordered across state accessed by a user handler.
#[test]
fn warning_handlers_observe_and_mutate_program_state() {
    assert!(Effects::MAY_WARN.may_observe());
    assert!(Effects::MAY_WARN.may_mutate());
    assert!(Effects::MAY_WARN.is_observable());
}

/// The pure effect set is empty and reports itself as pure.
#[test]
fn pure_has_no_bits() {
    assert!(Effects::PURE.is_empty());
    assert!(Effects::PURE.is_pure());
}

/// Heap reads and writes are independent effect categories.
#[test]
fn reads_and_writes_are_orthogonal() {
    let read = Effects::READS_HEAP;
    let write = Effects::WRITES_HEAP;
    assert!(read.may_observe());
    assert!(!read.may_mutate());
    assert!(write.may_mutate());
    assert!(!write.may_observe());
}

/// Combined effects retain all component bits.
#[test]
fn combined_effects_compose() {
    let effects = Effects::READS_HEAP | Effects::MAY_FATAL;
    assert!(effects.contains(Effects::READS_HEAP));
    assert!(effects.contains(Effects::MAY_FATAL));
    assert_eq!(effects.names(), vec!["reads_heap", "may_fatal"]);
}

/// Typed array reads distinguish warning-capable access from silent probing.
#[test]
fn array_read_opcodes_have_precise_warning_contracts() {
    assert_eq!(
        Op::ArrayGet.default_effects(),
        Effects::READS_HEAP | Effects::MAY_WARN
    );
    assert_eq!(Op::ArrayGetSilent.default_effects(), Effects::READS_HEAP);
    assert_eq!(
        Op::HashGet.default_effects(),
        Effects::READS_HEAP | Effects::MAY_WARN
    );
    assert_eq!(Op::HashGetSilent.default_effects(), Effects::READS_HEAP);
    assert!(
        Op::LoadArrayElemRefCellExisting
            .default_effects()
            .contains(Effects::MAY_WARN)
    );
    assert!(
        !Op::LoadArrayElemRefCell
            .default_effects()
            .contains(Effects::MAY_WARN)
    );
}

/// Dynamic instance calls retain a catchable-error bit until target refinement proves otherwise.
#[test]
fn instance_call_opcodes_default_to_may_throw() {
    let expected = Effects::READS_HEAP | Effects::MAY_THROW | Effects::MAY_DEOPT;
    assert_eq!(Op::MethodCall.default_effects(), expected);
    assert_eq!(Op::NullsafeMethodCall.default_effects(), expected);
}

/// Constructorless factories allocate owning objects and must survive effect-based pruning.
#[test]
fn constructorless_object_allocation_preserves_heap_effects() {
    let effects = Op::DynamicObjectNewWithoutConstructorMixed.default_effects();
    assert!(effects.contains(Effects::READS_HEAP | Effects::WRITES_HEAP | Effects::ALLOC_HEAP
        | Effects::REFCOUNT_OP | Effects::MAY_THROW | Effects::MAY_FATAL));
}

/// Read-only runtime probes avoid the former all-effects fallback.
#[test]
fn runtime_function_probes_expose_targeted_effects() {
    assert_eq!(
        RuntimeFnId::FunctionExists.effects(),
        Effects::READS_GLOBAL
    );
    assert_eq!(
        RuntimeFnId::GetClass.effects(),
        Effects::READS_HEAP | Effects::MAY_THROW
    );
    assert_eq!(
        RuntimeFnId::GetParentClass.effects(),
        Effects::READS_HEAP | Effects::MAY_THROW
    );
    assert_eq!(RuntimeFnId::Clamp.effects(), Effects::MAY_THROW);
    assert_eq!(
        RuntimeFnId::SplAutoloadExtensions.effects(),
        Effects::READS_GLOBAL | Effects::WRITES_GLOBAL
    );
    assert_eq!(
        RuntimeFnId::Hrtime.effects(),
        Effects::READS_PROCESS | Effects::ALLOC_HEAP
    );
    assert_eq!(
        RuntimeFnId::PhpUname.effects(),
        Effects::READS_PROCESS | Effects::ALLOC_CONCAT | Effects::MAY_FATAL
    );
}

/// Curl transfer boundaries identify network work without classifying internal adapters.
#[test]
fn curl_runtime_effects_mark_network_boundaries() {
    let perform = RuntimeFnId::CurlEasyPerform.effects();
    assert!(perform.contains(Effects::NETWORK_IO));
    assert!(perform.contains(Effects::BLOCKING_IO));
    assert!(perform.contains(Effects::MAY_THROW));
    assert!(perform.contains(Effects::OUTPUT));
    assert!(perform.contains(Effects::ALLOC_HEAP));

    let progress = RuntimeFnId::CurlMultiExec.effects();
    assert!(progress.contains(Effects::NETWORK_IO));
    assert!(!progress.contains(Effects::BLOCKING_IO));
    assert!(progress.contains(Effects::MAY_THROW));
    assert!(progress.contains(Effects::OUTPUT));
    assert!(progress.contains(Effects::ALLOC_HEAP));

    let adapter = RuntimeFnId::CurlAdapterAddr.effects();
    assert!(!adapter.contains(Effects::NETWORK_IO));
    assert!(!adapter.contains(Effects::BLOCKING_IO));

    assert!(matches!(
        RuntimeFnId::CurlEasyPerform.monitoring_policy(),
        elephc_monitoring_contract::MonitoringPolicy::Io {
            kind: elephc_monitoring_contract::IoKind::Network,
            wait: elephc_monitoring_contract::WaitPolicy::Measured,
            trace_context: elephc_monitoring_contract::TraceContextPolicy::Automatic,
        }
    ));
}

/// Formatting calls retain arbitrary `__toString()` effects, including throws and globals.
#[test]
fn printf_family_effects_cover_userland_string_conversion() {
    for target in [
        RuntimeFnId::Fprintf,
        RuntimeFnId::Printf,
        RuntimeFnId::Sprintf,
        RuntimeFnId::Vfprintf,
        RuntimeFnId::Vprintf,
        RuntimeFnId::Vsprintf,
    ] {
        let effects = target.effects();
        assert!(effects.contains(Effects::MAY_THROW), "{target:?}");
        assert!(effects.contains(Effects::WRITES_GLOBAL), "{target:?}");
        assert!(effects.contains(Effects::OUTPUT), "{target:?}");
    }
}

/// Flip warnings may call handlers that throw, write globals or release objects.
#[test]
fn array_flip_effects_preserve_warning_handlers() {
    let effects = RuntimeFnId::ArrayFlip.effects();
    for required in [Effects::MAY_THROW, Effects::WRITES_GLOBAL, Effects::REFCOUNT_OP, Effects::OUTPUT] {
        assert!(effects.contains(required));
    }
}

/// Heap metric reads observe allocations and reset writes cannot disappear as unused calls.
#[test]
fn memory_metrics_effects_observe_heap_and_peak_resets() {
    for target in [RuntimeFnId::MemoryGetUsage, RuntimeFnId::MemoryGetPeakUsage,
        RuntimeFnId::MemoryGetAllocations, RuntimeFnId::MemoryGetFrees] {
        assert!(target.effects().contains(Effects::READS_GLOBAL | Effects::READS_HEAP));
        assert!(!target.effects().contains(Effects::ALLOC_HEAP));
        assert_eq!(target.result_ownership(), crate::builtins::semantics::BuiltinResultOwnership::NonHeap);
    }
    assert!(RuntimeFnId::MemoryResetPeakUsage.effects().contains(Effects::WRITES_GLOBAL));
}

/// Proven scalar flags retain read-only sampling, while dynamic errors and NAN warnings remain visible.
#[test]
fn memory_metrics_effects_follow_flag_types() {
    use crate::builtins::semantics::{BuiltinSemanticInput, resolve_builtin_effects};
    use crate::types::PhpType;
    for name in ["memory_get_usage", "memory_get_peak_usage"] {
        let definition = crate::builtins::registry::lookup(name).unwrap();
        for ty in [PhpType::Bool, PhpType::Int, PhpType::Str, PhpType::Void] {
            let input = BuiltinSemanticInput { name, args: &[], arg_types: &[ty], span: crate::span::Span::dummy() };
            let effects = resolve_builtin_effects(definition, &input);
            assert_eq!(effects, Effects::READS_GLOBAL | Effects::READS_HEAP);
            assert!(!effects.contains(Effects::MAY_WARN));
        }
        let input = BuiltinSemanticInput { name, args: &[], arg_types: &[PhpType::Float], span: crate::span::Span::dummy() };
        assert!(resolve_builtin_effects(definition, &input).contains(Effects::MAY_WARN));
        let input = BuiltinSemanticInput { name, args: &[], arg_types: &[PhpType::Mixed], span: crate::span::Span::dummy() };
        assert!(resolve_builtin_effects(definition, &input).contains(Effects::MAY_THROW));
        let input = BuiltinSemanticInput { name, args: &[], arg_types: &[PhpType::Array(Box::new(PhpType::Int))], span: crate::span::Span::dummy() };
        assert!(resolve_builtin_effects(definition, &input).contains(Effects::MAY_THROW));
    }
}

/// The int boundary conversions can run a warning handler on a float-form string.
#[test]
fn int_boundary_conversions_may_warn() {
    for op in [Op::EnumBackingStringToInt, Op::EnumBackingMixedToInt, Op::ReturnBoundaryMixedToInt] {
        assert!(op.default_effects().contains(Effects::MAY_WARN | Effects::MAY_THROW), "{op:?}");
    }
}

/// A comparison is a user-code boundary exactly when its operand types can pair an object with a
/// string, including inside arrays; every other pair keeps the opcode's default effects.
#[test]
fn object_string_comparisons_are_user_code_boundaries() {
    let object = PhpType::Object("Stringy".to_string());
    let list = |ty: &PhpType| PhpType::Array(Box::new(ty.clone()));
    for op in [Op::LooseEq, Op::LooseNotEq, Op::PhpRelCmp, Op::Spaceship] {
        for (left, right) in [
            (object.clone(), PhpType::Str),
            (object.clone(), PhpType::Mixed),
            (PhpType::Mixed, PhpType::Mixed),
            (PhpType::Str, PhpType::Mixed),
            (object.clone(), object.clone()),
            (list(&object), list(&PhpType::Str)),
        ] {
            assert_eq!(op.comparison_effects(&left, &right), Effects::all(), "{op:?} {left:?} {right:?}");
            assert_eq!(op.comparison_effects(&right, &left), Effects::all(), "{op:?} {right:?} {left:?}");
        }
        for (left, right) in [
            (PhpType::Str, PhpType::Str),
            (object.clone(), PhpType::Int),
            (PhpType::Mixed, PhpType::Int),
            (list(&PhpType::Int), list(&PhpType::Str)),
        ] {
            assert_eq!(
                op.comparison_effects(&left, &right), op.default_effects(), "{op:?} {left:?} {right:?}",
            );
        }
    }
    let mixed_min_max = Op::min_max_effects(&[PhpType::Int, object, PhpType::Str]);
    assert_eq!(mixed_min_max, Effects::all());
    assert_eq!(
        Op::min_max_effects(&[PhpType::Int, PhpType::Str, PhpType::Float]),
        Op::MixedMinMax.default_effects(),
    );
}
