//! Purpose:
//! Verifies native function result and reference-slot cleanup after interrupted writeback.
//!
//! Called from:
//! - The Magician interpreter unit-test harness.
//!
//! Key details:
//! - Injected release errors consume their owner, matching throwing native destructors.
//! - Staged replacement cells model owners already transferred by the native callee.

use super::super::*;
use super::support::*;
use crate::runtime_hooks::owner_frames::RuntimeOwners;

/// Native entry replaces exact source leases once and retires every root despite cleanup throws.
#[test]
fn native_argument_evaluation_owners_transfer_and_cleanup_exact_leases() {
    for pins in [false, true] {
        for cleanup_throws in [false, true] {
            let mut context = ElephcEvalContext::new();
            let mut values = FakeOps { native_argument_pins: pins, ..FakeOps::default() };
            let reference = values.string("reference").unwrap();
            let first = values.retain(reference).unwrap();
            let second = values.retain(reference).unwrap();
            let scalar = values.int(3).unwrap();
            let arguments = vec![first, second, scalar].into_iter().map(|value| EvaluatedCallArg {
                evaluation_owner: None, name: None, value, ref_target: None,
            }).collect();
            let (arguments, owners) = own_evaluated_call_arguments(arguments, |_, index| index < 2);
            let mut bound = BoundNativeFunctionArgs {
                evaluation_owners: arguments.iter().filter_map(|arg| arg.evaluation_owner.clone()).collect(),
                values: Vec::new(), named_keys: Vec::new(),
                ref_slots: vec![BoundNativeFunctionRefSlot::ManagedMixed {
                    original: reference, cell: 0,
                    pin: Box::new(std::cell::UnsafeCell::new([0; 4])),
                }],
            };
            bound.evaluation_owners.push(bound.evaluation_owners[0].clone());
            let mut slots = Vec::new();
            owners.visit_owned_slots(&mut |slot| slots.push(slot as usize));
            assert_eq!(slots.len(), 3, "each acquired source lease has one saved-frame owner");
            assert_eq!(slots.iter().copied().collect::<std::collections::HashSet<_>>().len(), 3,
                "repeated values still have distinct real owner fields");
            assert!(arguments[2].evaluation_owner.is_none(), "value arguments need no shared owner allocation");
            assert!(values.native_argument_pin_events.is_empty(), "source evaluation stays PHP-visible");
            pin_native_call_evaluation_owners(&bound, &mut context, &mut values).unwrap();
            pin_native_call_evaluation_owners(&bound, &mut context, &mut values).unwrap();
            let source_slots = slots.clone();
            slots.clear();
            owners.visit_owned_slots(&mut |slot| slots.push(slot as usize));
            assert_eq!(slots.len(), 3, "pending pins still own the source leases before native entry");
            assert_eq!(slots.iter().copied().collect::<std::collections::HashSet<_>>().len(), 3,
                "the collector sees each actual owner once after transfer into pending pins");
            if pins {
                assert!(!slots.contains(&source_slots[0]) && !slots.contains(&source_slots[1]),
                    "stale Rust descriptors must not duplicate the actual native pin owners");
                assert!(slots.contains(&source_slots[2]), "the scalar owner never transferred");
            }
            assert_eq!(values.native_argument_pin_events.len(), if pins { 2 } else { 0 },
                "each distinct lease pins once even when the value pointer is repeated");
            assert_eq!(values.cell_owners[&(reference.as_ptr() as usize)], 3,
                "pinning replaces an owner without changing physical owner counts");
            let result = values.int(7).unwrap();
            if cleanup_throws { values.fail_release_call = Some(values.releases.len()); }
            let result = finish_eval_argument_owners(Ok(result), &owners, &mut context, &mut values);
            owners.visit_owned_slots(&mut |_| panic!("cleanup must detach every source owner, even on error"));
            if cleanup_throws {
                assert_eq!(result, Err(EvalStatus::UncaughtThrowable));
            } else {
                values.release(result.unwrap()).unwrap();
            }
            assert_eq!(values.cell_owners[&(reference.as_ptr() as usize)], 1,
                "both argument leases retire while the real caller binding remains");
            assert_eq!(values.native_argument_pin_events.len(), if pins { 4 } else { 0 },
                "a failed first release cannot strand the second root");
            values.release(reference).unwrap();
            assert!(values.cell_owners.values().all(|count| *count == 0));
        }
    }
}

/// Native Mixed reference defaults can escape a constructor activation without legacy copyback.
#[test]
fn native_mixed_reference_defaults_have_independent_persistent_owners() {
    for (by_ref, param_type, expected_reference) in [
        (true, EvalParameterTypeVariant::Mixed, true),
        (false, EvalParameterTypeVariant::Mixed, false),
        (true, EvalParameterTypeVariant::String, false),
    ] {
        let mut context = ElephcEvalContext::new();
        let mut values = FakeOps::default();
        let mut signature = crate::context::NativeCallableSignature::new(1);
        signature.set_param_name(0, "value");
        signature.set_param_type(0, EvalParameterType::new(vec![param_type], false));
        signature.set_param_by_ref(0, by_ref);
        signature.set_param_default(0, crate::context::NativeCallableDefault::String("default".into()));
        let args = bind_native_callable_bound_args_with_mode(Some(signature), Vec::new(), None,
            EvalByRefBindingMode::RequireTarget, &mut context, &mut values).unwrap();
        assert_eq!(values.is_reference(args[0].value).unwrap(), expected_reference);
        let escaped = values.retain(args[0].value).unwrap();
        release_native_bound_args(&args, &mut context, &mut values).unwrap();
        assert_eq!(values.get(escaped), FakeValue::String("default".into()));
        values.release(escaped).unwrap();
        assert!(values.cell_owners.values().all(|owners| *owners == 0), "default and wrapper owners must both retire");
    }
}

/// Variadic writeback retires its array-read lease after both successful and rejected publication.
#[test]
fn variadic_reference_writeback_releases_owned_element_reads() {
    for reject in [false, true] {
        let mut values = FakeOps::default();
        let mut context = ElephcEvalContext::new();
        let mut caller = ElephcEvalScope::new();
        let mut callee = ElephcEvalScope::new();
        let old = values.string("original").unwrap();
        caller.set_from_aot("target", old, ScopeCellOwnership::Owned);
        let replacement = values.string("replacement").unwrap();
        let key = values.int(0).unwrap();
        let array = values.array_new(1).unwrap();
        let array = values.array_set(array, key, replacement).unwrap();
        let target_scope: *mut ElephcEvalScope = if reject { std::ptr::null_mut() } else { &mut caller };
        let bound = BoundMethodArg {
            value: array,
            ref_target: None,
            variadic_ref_targets: vec![(key, EvalReferenceTarget::Variable {
                scope: target_scope, name: "target".into(),
            })],
        };
        bind_method_scope_args(&mut callee, &["values".into()], &[true],
            std::slice::from_ref(&bound), &mut context, &mut values).unwrap();
        let before = values.cell_owners[&(replacement.as_ptr() as usize)];
        let result = write_back_method_ref_args(&["values".into()], std::slice::from_ref(&bound),
            &callee, &mut context, &mut values);
        assert_eq!(result, if reject { Err(EvalStatus::RuntimeFatal) } else { Ok(()) });
        assert_eq!(values.cell_owners[&(replacement.as_ptr() as usize)], before + usize::from(!reject));
        assert_eq!(values.releases.iter().filter(|value| **value == replacement).count(), 1,
            "the acquired array read must retire independently of publication");
        if !reject { assert_eq!(caller.visible_cell("target"), Some(replacement)); }
    }
}

/// Native nullable-integer references stage both words and dirty the caller on tag-only changes.
#[test]
fn native_nullable_integer_reference_staging_preserves_payload_and_tag() {
    for (before, after) in [(None, Some(3)), (Some(3), None), (Some(3), Some(7))] {
        let mut values = FakeOps::default();
        let mut context = ElephcEvalContext::new();
        let mut scope = ElephcEvalScope::new();
        let original = match before { Some(value) => values.int(value).unwrap(), None => values.null().unwrap() };
        scope.set_from_aot("value", original, ScopeCellOwnership::Owned);
        scope.mark_name_clean("value");
        let mut function = NativeFunction::new(std::ptr::null_mut(), fake_native_return_descriptor, 1);
        assert!(function.set_param_type(0, EvalParameterType::new(vec![EvalParameterTypeVariant::Int], true)));
        assert!(function.set_param_by_ref(0, true));
        assert!(function.set_param_tagged_scalar_ref(0, true));
        let mut bound = bind_evaluated_native_function_args(&function, vec![EvaluatedCallArg {
            evaluation_owner: None,
            name: None, value: original.borrowed(),
            ref_target: Some(EvalReferenceTarget::Variable { scope: &mut scope, name: "value".into() }),
        }], &mut context, &mut values).unwrap();
        let BoundNativeFunctionRefSlot::TaggedScalar { slot, .. } = &mut bound.ref_slots[0] else {
            panic!("nullable integers must expose a full payload/tag slot");
        };
        assert_eq!(**slot, [before.unwrap_or(0) as u64, if before.is_some() { EVAL_TAG_INT } else { EVAL_TAG_NULL }]);
        let address = (slot.as_mut() as *mut [u64; 2]) as usize;
        let read = eval_invoker_slot_ref_target_value(address, EVAL_INVOKER_TAGGED_SCALAR_SOURCE, &mut values).unwrap();
        assert_eq!(values.get(read), before.map_or(FakeValue::Null, FakeValue::Int));
        values.release(read).unwrap();
        let replacement = match after { Some(value) => values.int(value).unwrap(), None => values.null().unwrap() };
        write_back_invoker_slot_ref_target(address, EVAL_INVOKER_TAGGED_SCALAR_SOURCE, replacement, &mut values).unwrap();
        values.release(replacement).unwrap();
        write_back_native_function_ref_args(&bound, &mut context, &mut values).unwrap();
        assert_eq!(values.get(scope.visible_cell("value").unwrap()), after.map_or(FakeValue::Null, FakeValue::Int));
        assert!(scope.entry("value").unwrap().flags().dirty);
        for marker in bound.values { values.release(marker).unwrap(); }
        let current = scope.visible_cell("value").unwrap();
        values.release(current).unwrap();
        assert_eq!(values.cell_owners.values().sum::<usize>(), 0);
    }
}

/// Native scalar references reserve both words written by concrete invoker markers.
#[test]
fn native_scalar_reference_staging_reserves_a_full_marker_slot() {
    let mut values = FakeOps::default();
    let mut context = ElephcEvalContext::new();
    let mut scope = ElephcEvalScope::new();
    let original = values.int(3).unwrap();
    scope.set_from_aot("value", original, ScopeCellOwnership::Owned);
    let mut function = NativeFunction::new(std::ptr::null_mut(), fake_native_return_descriptor, 1);
    assert!(function.set_param_type(
        0,
        EvalParameterType::new(vec![EvalParameterTypeVariant::Int], false),
    ));
    assert!(function.set_param_by_ref(0, true));
    let mut bound = bind_evaluated_native_function_args(
        &function,
        vec![EvaluatedCallArg {
            evaluation_owner: None,
            name: None,
            value: original.borrowed(),
            ref_target: Some(EvalReferenceTarget::Variable {
                scope: &mut scope,
                name: "value".into(),
            }),
        }],
        &mut context,
        &mut values,
    ).unwrap();
    let BoundNativeFunctionRefSlot::RawWord { slot, .. } = &mut bound.ref_slots[0] else {
        panic!("integer references must use a raw scalar marker slot");
    };
    assert_eq!(std::mem::size_of_val(slot.as_ref()), 16);
    assert_eq!(**slot, [3, 0]);
    slot[0] = 7;
    slot[1] = u64::MAX;
    write_back_native_function_ref_args(&bound, &mut context, &mut values).unwrap();
    assert_eq!(values.get(scope.visible_cell("value").unwrap()), FakeValue::Int(7));
    for marker in bound.values { values.release(marker).unwrap(); }
    let current = scope.visible_cell("value").unwrap();
    values.release(current).unwrap();
    assert_eq!(values.cell_owners.values().sum::<usize>(), 0);
}

/// Native iterable references reserve the tag word written beside their owned heap pointer.
#[test]
fn native_iterable_reference_staging_reserves_a_full_marker_slot() {
    let mut values = FakeOps::default();
    let mut context = ElephcEvalContext::new();
    let mut scope = ElephcEvalScope::new();
    let original = values.array_new(0).unwrap();
    scope.set_from_aot("value", original, ScopeCellOwnership::Owned);
    let mut function = NativeFunction::new(std::ptr::null_mut(), fake_native_return_descriptor, 1);
    assert!(function.set_param_type(
        0,
        EvalParameterType::new(vec![EvalParameterTypeVariant::Iterable], false),
    ));
    assert!(function.set_param_by_ref(0, true));
    let mut bound = bind_evaluated_native_function_args(
        &function,
        vec![EvaluatedCallArg {
            evaluation_owner: None,
            name: None,
            value: original.borrowed(),
            ref_target: Some(EvalReferenceTarget::Variable {
                scope: &mut scope,
                name: "value".into(),
            }),
        }],
        &mut context,
        &mut values,
    ).unwrap();
    let BoundNativeFunctionRefSlot::OwnedRawWord { slot, .. } = &mut bound.ref_slots[0] else {
        panic!("iterable references must expose a full raw heap marker slot");
    };
    assert_eq!(std::mem::size_of_val(slot.as_ref()), 16);
    assert_eq!(**slot, [original.as_ptr() as u64, 0]);
    slot[1] = u64::MAX;
    write_back_native_function_ref_args(&bound, &mut context, &mut values).unwrap();
    for marker in bound.values { values.release(marker).unwrap(); }
    let current = scope.visible_cell("value").unwrap();
    values.release(current).unwrap();
    assert_eq!(values.cell_owners.values().sum::<usize>(), 0);
}

/// Deferred default trees retire allocated prefixes and restore lexical scope on every failure.
#[test]
fn native_default_expression_releases_partial_arrays_and_restores_scope() {
    let default = NativeCallableDefault::Expression {
        expression: Box::new(EvalExpr::Array(vec![
            EvalArrayElement::Value(EvalExpr::Const(EvalConst::String("prefix".into()))),
            EvalArrayElement::KeyValue {
                key: EvalExpr::Const(EvalConst::String("key".into())),
                value: EvalExpr::Array(vec![
                    EvalArrayElement::Value(EvalExpr::Const(EvalConst::String("nested".into()))),
                    EvalArrayElement::Value(EvalExpr::DeferredDefaultError("missing parent".into())),
                ]),
            },
        ])),
        lexical_class: "Probe".into(),
        // This deliberately unusable native descriptor must never be invoked by Rust binding.
        reflection_factory: Some(usize::MAX),
    };
    let mut context = ElephcEvalContext::new();
    context.push_class_scope("Outer");
    let mut values = FakeOps::default();
    for _ in 0..8 {
        assert_eq!(materialize_native_callable_default(&default, &mut context, &mut values),
            Err(EvalStatus::UncaughtThrowable));
        assert_eq!(context.current_class_scope(), Some("Outer"));
        let error = context.take_pending_throw().expect("owned default error");
        eval_release_value(&mut context, &mut values, error).unwrap();
        assert_eq!(values.cell_owners.values().sum::<usize>(), 0);
    }
}

/// PHP array reference declarations stage the box itself, matching the native packed-or-hash ABI.
#[test]
fn native_array_reference_staging_owns_a_boxed_slot() {
    let mut values = FakeOps::default();
    let mut context = ElephcEvalContext::new();
    let mut scope = ElephcEvalScope::new();
    let array = values.array_new(0).unwrap();
    let mut function = NativeFunction::new(std::ptr::null_mut(), fake_native_return_descriptor, 1);
    assert!(function.set_param_type(0, EvalParameterType::new(vec![EvalParameterTypeVariant::Array], false)));
    assert!(function.set_param_by_ref(0, true));
    let bound = bind_evaluated_native_function_args(
        &function,
        vec![EvaluatedCallArg {
            evaluation_owner: None,
            name: None, value: array.borrowed(),
            ref_target: Some(EvalReferenceTarget::Variable { scope: &mut scope, name: "items".into() }),
        }],
        &mut context, &mut values,
    ).unwrap();
    assert_eq!(bound.ref_slots.len(), 1);
    let BoundNativeFunctionRefSlot::Mixed { original, slot, .. } = &bound.ref_slots[0] else {
        panic!("array references must stage a boxed value, not its raw payload");
    };
    assert_eq!(*original, array);
    assert_eq!(**slot, array.as_ptr());
    assert_eq!(values.cell_owners[&(array.as_ptr() as usize)], 2);
    write_back_native_function_ref_args(&bound, &mut context, &mut values).unwrap();
    for marker in bound.values { values.release(marker).unwrap(); }
    assert_eq!(values.cell_owners[&(array.as_ptr() as usize)], 1);
    assert_eq!(values.cell_owners.values().sum::<usize>(), 1);
}

/// Call completion and pre-invocation failures retire internal cells without releasing caller borrows.
#[test]
fn native_function_retires_bound_cell_owners_on_every_dispatch_exit() {
    for exit in ["return", "array failure", "unsupported", "arity"] {
        let mut values = FakeOps::default();
        let mut context = ElephcEvalContext::new();
        let result = values.int(42).unwrap();
        let owned = values.string("default").unwrap();
        let caller = values.string("caller").unwrap();
        let mut function = NativeFunction::new(
            result.as_ptr().cast(), fake_native_return_descriptor, if exit == "arity" { 3 } else { 2 },
        );
        if exit == "unsupported" { function.set_bridge_supported(false); }
        if exit == "array failure" { values.fail_array_set_call(0); }
        let bound = BoundNativeFunctionArgs {
            evaluation_owners: Vec::new(),
            values: vec![owned, caller.borrowed()], ref_slots: Vec::new(),
            named_keys: vec![None, None],
        };
        let outcome = eval_native_function_with_values(function, bound, &mut context, &mut values);
        assert_eq!(outcome.is_ok(), exit == "return", "{exit}");
        assert_eq!(values.cell_owners[&(owned.as_ptr() as usize)], 0, "{exit}");
        assert_eq!(values.cell_owners[&(caller.as_ptr() as usize)], 1, "{exit}");
    }
}

/// Defaults and scalar coercions own their cells, including a default replaced during coercion.
#[test]
fn native_function_binding_releases_defaults_and_coercions_after_dispatch() {
    let mut values = FakeOps::default();
    let mut context = ElephcEvalContext::new();
    let result = values.int(42).unwrap();
    let caller = values.string("7").unwrap();
    let mut function = NativeFunction::new(result.as_ptr().cast(), fake_native_return_descriptor, 3);
    assert!(function.set_param_type(0, EvalParameterType::new(vec![EvalParameterTypeVariant::Int], false)));
    assert!(function.set_param_type(1, EvalParameterType::new(vec![EvalParameterTypeVariant::String], false)));
    assert!(function.set_param_default(1, NativeCallableDefault::Int(8)));
    assert!(function.set_param_default(2, NativeCallableDefault::String("default".into())));
    let bound = bind_evaluated_native_function_args(
        &function, vec![EvaluatedCallArg { evaluation_owner: None, name: None, value: caller, ref_target: None }],
        &mut context, &mut values,
    ).unwrap();
    assert!(bound.values.iter().all(|value| !value.is_borrowed()));
    let outcome = eval_native_function_with_values(function, bound, &mut context, &mut values).unwrap();
    assert_eq!(outcome, result);
    assert_eq!(values.cell_owners[&(caller.as_ptr() as usize)], 1);
    assert_eq!(values.cell_owners.values().sum::<usize>(), 2);
}

/// A later type rejection releases earlier coercions and defaults while caller operands remain live.
#[test]
fn native_function_binding_releases_partial_type_conversions() {
    let mut values = FakeOps::default();
    let mut context = ElephcEvalContext::new();
    let caller = values.string("7").unwrap();
    let invalid = values.string("not an array").unwrap();
    let mut function = NativeFunction::new(std::ptr::null_mut(), fake_native_return_descriptor, 2);
    assert!(function.set_param_type(0, EvalParameterType::new(vec![EvalParameterTypeVariant::Int], false)));
    assert!(function.set_param_type(1, EvalParameterType::new(vec![EvalParameterTypeVariant::Array], false)));
    let outcome = bind_evaluated_native_function_args(
        &function,
        vec![
            EvaluatedCallArg { evaluation_owner: None, name: None, value: caller, ref_target: None },
            EvaluatedCallArg { evaluation_owner: None, name: None, value: invalid, ref_target: None },
        ],
        &mut context, &mut values,
    );
    assert!(matches!(outcome, Err(EvalStatus::RuntimeFatal)));
    assert_eq!(values.cell_owners[&(caller.as_ptr() as usize)], 1);
    assert_eq!(values.cell_owners[&(invalid.as_ptr() as usize)], 1);
    assert_eq!(values.cell_owners.values().sum::<usize>(), 2);
}

/// A failing later default does not strand cells allocated for earlier omitted parameters.
#[test]
fn native_function_binding_releases_partial_default_materialization() {
    let mut values = FakeOps::default();
    let mut context = ElephcEvalContext::new();
    let supplied = values.int(3).unwrap();
    let mut function = NativeFunction::new(std::ptr::null_mut(), fake_native_return_descriptor, 3);
    assert!(function.set_param_name(0, "first"));
    assert!(function.set_param_name(1, "second"));
    assert!(function.set_param_name(2, "third"));
    assert!(function.set_param_default(0, NativeCallableDefault::String("first".into())));
    assert!(function.set_param_default(1, NativeCallableDefault::Array(vec![
        crate::context::NativeCallableArrayDefaultElement::positional(NativeCallableDefault::Int(1)),
    ])));
    assert!(function.set_param_default(2, NativeCallableDefault::Int(3)));
    values.fail_array_set_call(0);
    let outcome = bind_evaluated_native_function_args(
        &function,
        vec![EvaluatedCallArg {
            evaluation_owner: None,
            name: Some("third".into()),
            value: supplied,
            ref_target: None,
        }],
        &mut context,
        &mut values,
    );
    assert!(matches!(outcome, Err(EvalStatus::UnsupportedConstruct)));
    assert_eq!(values.cell_owners[&(supplied.as_ptr() as usize)], 1);
    assert_eq!(values.cell_owners.values().sum::<usize>(), 1);
}

/// A named-only call over an earlier missing required slot retires every binding it already made.
///
/// `f(b: 1)` against `f($a, $b)` reaches the required-slot count through the NAMED slot alone, so
/// the refusal happens after slot `$b` is already bound. Both the bound regular slots and the
/// surplus list must be reclaimed there; the caller operand itself is borrowed and stays live.
#[test]
fn native_function_binding_releases_named_args_when_an_earlier_required_slot_is_missing() {
    let mut values = FakeOps::default();
    let mut context = ElephcEvalContext::new();
    let caller = values.string("second").unwrap();
    let mut function = NativeFunction::new(std::ptr::null_mut(), fake_native_return_descriptor, 2);
    assert!(function.set_param_name(0, "a"));
    assert!(function.set_param_name(1, "b"));
    let outcome = bind_evaluated_native_function_args(
        &function,
        vec![EvaluatedCallArg { evaluation_owner: None, name: Some("b".into()), value: caller, ref_target: None }],
        &mut context, &mut values,
    );
    assert!(matches!(outcome, Err(EvalStatus::UncaughtThrowable)));
    assert_argument_count_error(&mut context, &mut values);
    assert_eq!(values.cell_owners[&(caller.as_ptr() as usize)], 1);
    assert_eq!(values.cell_owners.values().sum::<usize>(), 1);
    assert!(!values.releases.contains(&caller), "a borrowed caller operand must not be released here");
}

#[test]
/// Verifies failed native variadic binding releases named-argument temporaries without releasing caller values.
fn variadic_native_function_binding_releases_named_args_with_an_earlier_required_hole() {
    let mut values = FakeOps::default();
    let mut context = ElephcEvalContext::new();
    let caller = values.string("second").unwrap();
    let mut function = NativeFunction::new(std::ptr::null_mut(), fake_native_return_descriptor, 3);
    assert!(function.set_param_name(0, "a"));
    assert!(function.set_param_name(1, "b"));
    assert!(function.set_param_name(2, "rest"));
    assert!(function.set_variadic_index(2));
    let outcome = bind_evaluated_native_function_args(
        &function,
        vec![EvaluatedCallArg { evaluation_owner: None, name: Some("b".into()), value: caller, ref_target: None }],
        &mut context,
        &mut values,
    );
    assert!(matches!(outcome, Err(EvalStatus::UncaughtThrowable)));
    assert_argument_count_error(&mut context, &mut values);
    assert_eq!(values.cell_owners[&(caller.as_ptr() as usize)], 1);
    assert_eq!(values.cell_owners.values().sum::<usize>(), 1);
    assert!(!values.releases.contains(&caller), "a borrowed caller operand must not be released here");
}

/// Takes the pending throw a refused native binding scheduled, checks it is PHP's
/// `ArgumentCountError`, and releases it so the ownership totals that follow count only the
/// caller's cells. The message is pinned end to end by `tests/eval_argument_count_tests.rs`.
fn assert_argument_count_error(context: &mut ElephcEvalContext, values: &mut FakeOps) {
    let thrown = context.take_pending_throw().expect("a refused binding schedules its error");
    let id = thrown.as_ptr() as usize;
    assert_eq!(values.object_classes.get(&id).map(String::as_str), Some("ArgumentCountError"));
    values.release(thrown).unwrap();
}

/// Failed marker allocation rolls back both earlier slots and the current raw or boxed lease.
#[test]
fn native_function_staging_releases_partial_markers_and_payloads() {
    for variant in [EvalParameterTypeVariant::String, EvalParameterTypeVariant::Array, EvalParameterTypeVariant::Mixed] {
        let mut values = FakeOps::default();
        let mut context = ElephcEvalContext::new();
        let mut scope = ElephcEvalScope::new();
        let mut function = NativeFunction::new(std::ptr::null_mut(), fake_native_return_descriptor, 2);
        let mut arguments = Vec::new();
        for position in 0..2 {
            let value = if matches!(variant, EvalParameterTypeVariant::Array) {
                values.array_new(0).unwrap()
            } else { values.string("keep").unwrap() };
            assert!(function.set_param_type(position, EvalParameterType::new(vec![variant.clone()], false)));
            assert!(function.set_param_by_ref(position, true));
            arguments.push(EvaluatedCallArg {
                evaluation_owner: None,
                name: None, value,
                ref_target: Some(EvalReferenceTarget::Variable { scope: &mut scope, name: position.to_string() }),
            });
        }
        let caller_values: Vec<_> = arguments.iter().map(|argument| argument.value).collect();
        values.fail_invoker_marker_call = Some(1);
        let outcome = bind_evaluated_native_function_args(&function, arguments, &mut context, &mut values);
        assert!(matches!(outcome, Err(EvalStatus::RuntimeFatal)));
        assert_eq!(values.invoker_marker_calls, 2);
        for caller in caller_values { assert_eq!(values.cell_owners[&(caller.as_ptr() as usize)], 1); }
        assert_eq!(values.cell_owners.values().sum::<usize>(), 2);
    }
}

/// A failing cleanup still retires all subsequent raw and boxed staging owners.
#[test]
fn native_ref_cleanup_consumes_every_slot_after_a_release_error() {
    for writeback in [false, true] {
        let mut values = FakeOps::default();
        let mut context = ElephcEvalContext::new();
        let string = values.string("staged").unwrap();
        let array = values.array_new(0).unwrap();
        let mixed = values.int(7).unwrap();
        let managed = values.array_new(0).unwrap();
        let caller = values.int(11).unwrap();
        let bound = BoundNativeFunctionArgs {
            evaluation_owners: Vec::new(),
            values: Vec::new(),
            named_keys: Vec::new(),
            ref_slots: vec![
                BoundNativeFunctionRefSlot::RawString {
                    original: [string.as_ptr() as u64, 6],
                    slot: Box::new([string.as_ptr() as u64, 6]), target: None,
                    force_writeback: false,
                },
                BoundNativeFunctionRefSlot::OwnedRawWord {
                    original: array.as_ptr() as u64,
                    slot: Box::new([array.as_ptr() as u64, 0]), target: None,
                },
                BoundNativeFunctionRefSlot::Mixed {
                    original: mixed, slot: Box::new(mixed.as_ptr()), target: None,
                },
                BoundNativeFunctionRefSlot::ManagedMixed {
                    original: caller, cell: managed.as_ptr() as u64,
                    pin: Box::new(std::cell::UnsafeCell::new([0; 4])),
                },
            ],
        };
        values.fail_release_call = Some(0);
        let result = if writeback {
            write_back_native_function_ref_args(&bound, &mut context, &mut values)
        } else {
            cleanup_native_function_ref_args(&bound, &mut values)
        };
        assert_eq!(result, Err(EvalStatus::UncaughtThrowable));
        assert_eq!(values.releases, vec![string, array, mixed, managed]);
        for value in [string, array, mixed, managed] {
            assert_eq!(values.cell_owners[&(value.as_ptr() as usize)], 0);
        }
        assert_eq!(values.cell_owners[&(caller.as_ptr() as usize)], 1,
            "a live shared reference needs no detached caller writeback");
    }
}

/// An error releasing displaced storage must not release the value already adopted by its scope.
#[test]
fn native_ref_writeback_preserves_published_values_and_finishes_later_slots() {
    let mut values = FakeOps::default();
    let mut context = ElephcEvalContext::new();
    let mut scope = ElephcEvalScope::new();
    let old_first = values.int(1).unwrap();
    let old_second = values.int(2).unwrap();
    let first = values.string("first").unwrap();
    let second = values.string("second").unwrap();
    scope.set("first", old_first, ScopeCellOwnership::Owned);
    scope.set("second", old_second, ScopeCellOwnership::Owned);
    let bound = BoundNativeFunctionArgs {
        evaluation_owners: Vec::new(),
        values: Vec::new(),
        named_keys: Vec::new(),
        ref_slots: vec![
            BoundNativeFunctionRefSlot::Mixed {
                original: old_first, slot: Box::new(first.as_ptr()),
                target: Some(EvalReferenceTarget::Variable { scope: &mut scope, name: "first".into() }),
            },
            BoundNativeFunctionRefSlot::Mixed {
                original: old_second, slot: Box::new(second.as_ptr()),
                target: Some(EvalReferenceTarget::Variable { scope: &mut scope, name: "second".into() }),
            },
        ],
    };
    values.fail_release_call = Some(0);
    let result = write_back_native_function_ref_args(&bound, &mut context, &mut values);
    assert_eq!(result, Err(EvalStatus::UncaughtThrowable));
    assert_eq!(scope.entry("first").unwrap().cell(), first);
    assert_eq!(scope.entry("second").unwrap().cell(), second);
    assert_eq!(values.releases, vec![old_first, old_second]);
    assert_eq!(values.cell_owners[&(first.as_ptr() as usize)], 1);
    assert_eq!(values.cell_owners[&(second.as_ptr() as usize)], 1);
}

/// A failed argument-array destructor discards a successful native result exactly once.
#[test]
fn native_function_discards_result_when_argument_cleanup_throws() {
    let mut values = FakeOps::default();
    let mut context = ElephcEvalContext::new();
    let value = values.string("result").unwrap();
    let function = NativeFunction::new(value.as_ptr().cast(), fake_native_return_descriptor, 0);
    let bound = BoundNativeFunctionArgs::default();
    values.fail_release_call = Some(0);
    let result = eval_native_function_with_values(function, bound, &mut context, &mut values);
    assert_eq!(result, Err(EvalStatus::UncaughtThrowable));
    assert_eq!(values.releases.len(), 2);
    assert_eq!(values.releases[1], value);
    assert_eq!(values.cell_owners[&(value.as_ptr() as usize)], 0);
}

/// Invalid caller storage releases the unpublished slot, later slots, the result, and arguments.
#[test]
fn native_function_discards_result_and_all_slots_when_writeback_fails() {
    let mut values = FakeOps::default();
    let mut context = ElephcEvalContext::new();
    let value = values.string("result").unwrap();
    let original = values.int(1).unwrap();
    let first = values.string("first").unwrap();
    let later = values.string("later").unwrap();
    let function = NativeFunction::new(value.as_ptr().cast(), fake_native_return_descriptor, 0);
    let bound = BoundNativeFunctionArgs {
        evaluation_owners: Vec::new(),
        values: Vec::new(),
        named_keys: Vec::new(),
        ref_slots: vec![
            BoundNativeFunctionRefSlot::Mixed {
                original, slot: Box::new(first.as_ptr()),
                target: Some(EvalReferenceTarget::Variable { scope: std::ptr::null_mut(), name: "missing".into() }),
            },
            BoundNativeFunctionRefSlot::Mixed {
                original: later, slot: Box::new(later.as_ptr()), target: None,
            },
        ],
    };
    let result = eval_native_function_with_values(function, bound, &mut context, &mut values);
    assert_eq!(result, Err(EvalStatus::RuntimeFatal));
    assert_eq!(&values.releases[..3], &[first, later, value]);
    assert_eq!(values.releases.len(), 4);
    for released in [first, later, value] {
        assert_eq!(values.cell_owners[&(released.as_ptr() as usize)], 0);
    }
    assert_eq!(values.cell_owners[&(original.as_ptr() as usize)], 1);
}

/// A retaining invoker-slot setter receives a borrow and does not keep the source staging owner.
#[test]
fn native_ref_writeback_retires_its_owner_after_a_retaining_setter() {
    let mut values = FakeOps::default();
    let mut context = ElephcEvalContext::new();
    let old = values.int(1).unwrap();
    let value = values.string("new").unwrap();
    let mut caller_slot = old.as_ptr();
    let bound = BoundNativeFunctionArgs {
        evaluation_owners: Vec::new(),
        values: Vec::new(),
        named_keys: Vec::new(),
        ref_slots: vec![BoundNativeFunctionRefSlot::Mixed {
            original: old, slot: Box::new(value.as_ptr()),
            target: Some(EvalReferenceTarget::InvokerSlot {
                slot: (&mut caller_slot as *mut *mut crate::value::RuntimeCell) as usize,
                source_tag: EVAL_TAG_MIXED,
            }),
        }],
    };
    write_back_native_function_ref_args(&bound, &mut context, &mut values).unwrap();
    assert_eq!(caller_slot, value.as_ptr());
    assert_eq!(values.retains, vec![value.borrowed()]);
    assert_eq!(values.releases, vec![old, value]);
    assert_eq!(values.cell_owners[&(value.as_ptr() as usize)], 1);
}

/// Native staging cannot modify a persistent typed alias before writeback validates its value.
#[test]
fn native_reference_staging_preserves_typed_alias_on_rejection() {
    let mut context = ElephcEvalContext::new();
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();
    let declaration = parse_fragment(b"array<int> $a = [1]; $b =& $a;").unwrap();
    let result = execute_program_with_context(&mut context, &declaration, &mut scope, &mut values).unwrap();
    values.release(result).unwrap();
    let original = scope.visible_cell("b").unwrap();
    assert!(values.is_reference(original).unwrap());
    let mut function = NativeFunction::new(std::ptr::null_mut(), fake_native_return_descriptor, 1);
    function.set_param_type(0, EvalParameterType::new(vec![EvalParameterTypeVariant::Array], false));
    function.set_param_by_ref(0, true);
    let mut bound = bind_evaluated_native_function_args(&function, vec![EvaluatedCallArg {
        evaluation_owner: None,
        name: None, value: original.borrowed(),
        ref_target: Some(EvalReferenceTarget::Variable { scope: &mut scope, name: "b".into() }),
    }], &mut context, &mut values).unwrap();
    let BoundNativeFunctionRefSlot::Mixed { slot, .. } = &mut bound.ref_slots[0] else {
        panic!("array reference must use boxed staging");
    };
    let staged = RuntimeCellHandle::from_raw(**slot);
    assert!(!values.is_reference(staged).unwrap());
    let bad = values.string("bad").unwrap();
    let replacement = values.alloc(FakeValue::Array(vec![bad]));
    **slot = replacement.as_ptr();
    values.release(staged).unwrap();
    assert_eq!(write_back_native_function_ref_args(&bound, &mut context, &mut values), Err(EvalStatus::UncaughtThrowable));
    assert_eq!(scope.visible_cell("a"), Some(original));
    assert_eq!(scope.visible_cell("b"), Some(original));
    let FakeValue::Array(items) = values.get(original) else { panic!("typed alias remains an array"); };
    assert_eq!(values.get(items[0]), FakeValue::Int(1));
    assert_eq!(values.cell_owners[&(replacement.as_ptr() as usize)], 0);
    let error = context.take_pending_throw().unwrap();
    eval_release_value(&mut context, &mut values, error).unwrap();
    for marker in bound.values { values.release(marker).unwrap(); }
}

/// Aliases passed to two native boxed reference parameters share one writeback owner.
#[test]
fn native_reference_staging_keeps_duplicate_persistent_aliases_shared() {
    let mut context = ElephcEvalContext::new();
    let mut scope = ElephcEvalScope::new();
    let mut values = FakeOps::default();
    let declaration = parse_fragment(b"array<int> $a = [1]; $b =& $a;").unwrap();
    let result = execute_program_with_context(&mut context, &declaration, &mut scope, &mut values).unwrap();
    values.release(result).unwrap();
    let original = scope.visible_cell("a").unwrap();
    let mut function = NativeFunction::new(std::ptr::null_mut(), fake_native_return_descriptor, 2);
    for index in 0..2 {
        function.set_param_type(index, EvalParameterType::new(vec![EvalParameterTypeVariant::Array], false));
        function.set_param_by_ref(index, true);
        function.set_param_boxed_ref(index, true);
    }
    let mut arguments = Vec::new();
    for name in ["a", "b"] {
        arguments.push(EvaluatedCallArg { evaluation_owner: None, name: None, value: original.borrowed(),
            ref_target: Some(EvalReferenceTarget::Variable { scope: &mut scope, name: name.into() }) });
    }
    let mut bound = bind_evaluated_native_function_args(&function, arguments, &mut context, &mut values).unwrap();
    assert_eq!(bound.ref_slots.len(), 1, "one owner and one writeback for the shared binding");
    assert_eq!(values.raw_value_word(bound.values[0]).unwrap(), values.raw_value_word(bound.values[1]).unwrap());
    let BoundNativeFunctionRefSlot::Mixed { slot, .. } = &mut bound.ref_slots[0] else {
        panic!("array reference must use boxed staging");
    };
    let staged = RuntimeCellHandle::from_raw(**slot);
    let item = values.int(2).unwrap();
    let replacement = values.alloc(FakeValue::Array(vec![item]));
    **slot = replacement.as_ptr();
    values.release(staged).unwrap();
    let peer = eval_invoker_slot_ref_target_value(values.raw_value_word(bound.values[1]).unwrap() as usize,
        EVAL_TAG_MIXED, &mut values).unwrap();
    assert_eq!(values.get(peer), FakeValue::Array(vec![item]));
    values.release(peer).unwrap();
    write_back_native_function_ref_args(&bound, &mut context, &mut values).unwrap();
    assert_eq!(values.get(scope.visible_cell("a").unwrap()), FakeValue::Array(vec![item]));
    assert_eq!(scope.visible_cell("a"), scope.visible_cell("b"));
    for marker in bound.values { values.release(marker).unwrap(); }
}

/// A scalar declaration does not select raw staging for a parameter compiled with boxed storage.
#[test]
fn native_reference_staging_follows_the_physical_layout_of_a_scalar_parameter() {
    for boxed in [false, true] {
        let mut context = ElephcEvalContext::new();
        let mut values = FakeOps::default();
        let original = values.int(7).unwrap();
        let mut function = NativeFunction::new(std::ptr::null_mut(), fake_native_return_descriptor, 1);
        function.set_param_type(0, EvalParameterType::new(vec![EvalParameterTypeVariant::Int], false));
        function.set_param_by_ref(0, true);
        function.set_param_boxed_ref(0, boxed);
        let bound = bind_evaluated_native_function_args_for_call_user_func("change", &function,
            vec![EvaluatedCallArg { evaluation_owner: None, name: None, value: original.borrowed(), ref_target: None }],
            &mut context, &mut values).unwrap();
        assert_eq!(matches!(bound.ref_slots[0], BoundNativeFunctionRefSlot::Mixed { .. }), boxed);
        assert_eq!(matches!(bound.ref_slots[0], BoundNativeFunctionRefSlot::RawWord { .. }), !boxed);
        cleanup_native_function_ref_args(&bound, &mut values).unwrap();
        for marker in bound.values { values.release(marker).unwrap(); }
    }
}

/// By-value callback degradation cannot retain a caller's writable persistent wrapper.
#[test]
fn native_by_value_reference_staging_detaches_persistent_caller() {
    let mut context = ElephcEvalContext::new();
    let mut values = FakeOps::default();
    let original = values.int(7).unwrap();
    let reference = values.reference_new(original).unwrap();
    let mut function = NativeFunction::new(std::ptr::null_mut(), fake_native_return_descriptor, 1);
    function.set_param_by_ref(0, true);
    let mut bound = bind_evaluated_native_function_args_for_call_user_func("change", &function,
        vec![EvaluatedCallArg { evaluation_owner: None, name: None, value: reference.borrowed(), ref_target: None }],
        &mut context, &mut values).unwrap();
    let BoundNativeFunctionRefSlot::Mixed { slot, target, .. } = &mut bound.ref_slots[0] else {
        panic!("untyped reference must use boxed staging");
    };
    assert!(target.is_none());
    let staged = RuntimeCellHandle::from_raw(**slot);
    assert!(!values.is_reference(staged).unwrap(), "a by-value call must detach reference identity");
    let replacement = values.int(2).unwrap();
    **slot = replacement.as_ptr();
    values.release(staged).unwrap();
    write_back_native_function_ref_args(&bound, &mut context, &mut values).unwrap();
    assert_eq!(values.get(reference), FakeValue::Int(7));
    assert_eq!(values.cell_owners[&(replacement.as_ptr() as usize)], 0);
    for marker in bound.values { values.release(marker).unwrap(); }
    values.release(reference).unwrap();
    values.release(original).unwrap();
}
