//! Purpose:
//! Checks temporary-cell ownership in eval Core collection builders.
//!
//! Called from:
//! - The Magician interpreter unit-test harness.
//!
//! Key details:
//! - FakeOps records explicit releases; native codegen tests separately verify deep freeing.
//! - Failed value creation, key creation, and insertion must abandon the partial array safely.

use super::super::*;
use super::support::*;
use crate::interpreter::builtins::collection_builder::EvalArrayBuilder;

/// Array-key projection retires each produced key and index, including a failed insertion.
#[test]
fn array_keys_builder_releases_keys_indexes_and_partial_results() {
    for failed_insert in [None, Some(0), Some(1)] {
        let mut values = FakeOps::default();
        let mut context = ElephcEvalContext::new();
        let first = values.int(4).unwrap();
        let second = values.int(5).unwrap();
        let source = values.alloc(FakeValue::Assoc(vec![
            (FakeKey::String(b"first".to_vec()), first), (FakeKey::Int(7), second),
        ]));
        let existing = values.values.keys().copied().collect::<Vec<_>>();
        if let Some(index) = failed_insert { values.fail_array_set_call(index); }
        let result = eval_array_declared_values_result(
            "array_keys", &[source], None, &mut context, &mut values,
        );
        if failed_insert.is_some() {
            assert_eq!(result, Err(EvalStatus::UnsupportedConstruct));
        } else {
            let result = result.unwrap();
            assert!(matches!(values.get(result), FakeValue::Array(items) if items.len() == 2));
            values.release(result).unwrap();
        }
        for id in values.values.keys().filter(|id| !existing.contains(id)) {
            assert_eq!(values.cell_owners[id], 0, "failed={failed_insert:?}, cell={id}");
        }
        for source in [source, first, second] {
            assert_eq!(values.cell_owners[&(source.as_ptr() as usize)], 1);
        }
    }
}

/// Joining consumes traversal leases on success and even when operand retirement fails.
#[test]
fn implode_releases_traversal_keys_and_values_on_every_exit() {
    for fail_release in [false, true] {
        let mut values = FakeOps::default();
        let mut context = ElephcEvalContext::new();
        let first = values.string("first").unwrap();
        let second = values.string("second").unwrap();
        let separator = values.string("|").unwrap();
        let source = values.alloc(FakeValue::Array(vec![first, second]));
        let existing = values.values.keys().copied().collect::<Vec<_>>();
        if fail_release { values.fail_release_call = Some(0); }
        let result = eval_implode_result("implode", Some(separator), source, &mut context, &mut values);
        if fail_release {
            assert_eq!(result, Err(EvalStatus::UncaughtThrowable));
        } else {
            let result = result.unwrap();
            assert_eq!(values.get(result), FakeValue::String("first|second".to_string()));
            values.release(result).unwrap();
        }
        for id in values.values.keys().filter(|id| !existing.contains(id)) {
            assert_eq!(values.cell_owners[id], 0, "failed={fail_release}, cell={id}");
        }
        for source in [source, separator, first, second] {
            assert_eq!(values.cell_owners[&(source.as_ptr() as usize)], 1);
        }
    }
}

/// String splitting retires segment keys and values and abandons partially populated arrays.
#[test]
fn explode_builder_releases_segment_operands_and_failed_results() {
    for failed_insert in [None, Some(0), Some(1)] {
        let mut values = FakeOps::default();
        let separator = values.string("|").unwrap();
        let string = values.string("|middle|").unwrap();
        if let Some(index) = failed_insert { values.fail_array_set_call(index); }
        let result = eval_explode_result(separator, string, None, &mut values);
        let returned = if failed_insert.is_some() {
            assert_eq!(result, Err(EvalStatus::UnsupportedConstruct));
            None
        } else {
            let result = result.unwrap();
            assert!(matches!(values.get(result), FakeValue::Array(entries) if entries.len() == 3));
            Some(result)
        };
        for id in values.values.keys() {
            let cell = RuntimeCellHandle::from_raw(*id as *mut crate::value::RuntimeCell);
            let expected = usize::from(cell != separator && cell != string && Some(cell) != returned);
            assert_eq!(values.releases.iter().filter(|released| **released == cell).count(), expected,
                "failed insertion {failed_insert:?}, cell {id}");
        }
    }
}

/// Builtin exceptions own their object but release constructor arguments, including failed construction.
#[test]
fn builtin_throwable_construction_releases_argument_owners() {
    for class in ["Error", "FiberError", "TypeError", "ValueError", "DivisionByZeroError", "RuntimeException", "KnownFailingConstructor"] {
        let mut values = FakeOps::default();
        let mut context = ElephcEvalContext::new();
        let result: Result<(), _> = eval_throw_builtin_exception(class, "message", &mut context, &mut values);
        let thrown = context.take_pending_throw();
        if class == "KnownFailingConstructor" {
            assert_eq!(result, Err(EvalStatus::RuntimeFatal));
            assert!(thrown.is_none());
        } else {
            assert_eq!(result, Err(EvalStatus::UncaughtThrowable));
            assert!(thrown.is_some());
        }
        assert_eq!(values.values.len(), 3, "{class}");
        for id in values.values.keys() {
            let count = values.releases.iter().filter(|cell| cell.as_ptr() as usize == *id).count();
            assert_eq!(count, usize::from(thrown.is_none_or(|cell| cell.as_ptr() as usize != *id)), "{class}");
        }
    }
}

/// Class-method result construction releases keys and names, including a partially filled array on failure.
#[test]
fn metadata_array_builder_releases_temporary_and_unfinished_owners() {
    for fail in [false, true] {
        let mut values = FakeOps::default();
        if fail { values.fail_array_set_call(1); }
        let names = vec!["first".to_string(), "second".to_string()];
        let result = crate::interpreter::builtins::eval_indexed_string_array_result(&names, &mut values);
        let returned = if fail {
            assert_eq!(result, Err(EvalStatus::UnsupportedConstruct));
            None
        } else {
            let result = result.unwrap();
            assert!(matches!(values.get(result), FakeValue::Array(entries) if entries.len() == 2));
            Some(result)
        };
        for id in values.values.keys() {
            let count = values.releases.iter().filter(|cell| cell.as_ptr() as usize == *id).count();
            assert_eq!(count, usize::from(returned.is_none_or(|cell| cell.as_ptr() as usize != *id)));
        }
    }
}

/// Metadata decoding releases its keys and fetched cells on both success and invalid UTF-8.
#[test]
fn metadata_array_decoder_releases_temporary_owners() {
    for invalid in [false, true] {
        let mut values = FakeOps::default();
        let value = values.string_bytes_value(if invalid { &[0xff] } else { b"NativeParent" }).unwrap();
        let array = values.alloc(FakeValue::Array(vec![value]));
        let result = crate::interpreter::builtins::eval_runtime_string_array_to_vec(array, &mut values);
        if invalid {
            assert_eq!(result, Err(EvalStatus::RuntimeFatal));
        } else {
            assert_eq!(result.unwrap(), vec!["NativeParent"]);
        }
        assert_eq!(values.releases.len(), 2);
        assert!(values.releases.contains(&value));
        assert!(!values.releases.contains(&array));
    }
}

/// Owned metadata decoding also retires its source array on success and malformed data.
#[test]
fn owned_metadata_array_decoder_releases_container_on_every_exit() {
    for invalid in [false, true] {
        let mut values = FakeOps::default();
        let value = values
            .string_bytes_value(if invalid { &[0xff] } else { b"NativeParent" })
            .unwrap();
        let array = values.alloc(FakeValue::Array(vec![value]));
        let result =
            crate::interpreter::builtins::eval_owned_runtime_string_array_to_vec(
                array,
                &mut values,
            );
        assert_eq!(result.is_err(), invalid);
        assert!(values.releases.contains(&value));
        assert!(values.releases.contains(&array));
    }
}

/// Generated interface metadata decoding retires every boxed index and name cell, not just the container.
///
/// `eval_aot_method_names` reads reflection method names through this decoder, and a reader that
/// only consumed the container stranded one boxed index plus one fetched name cell per position.
/// Declaring a single eval class against one generated interface runs that walk twice, so a
/// one-method interface such as `Countable` leaked four Mixed cells and both name payloads.
#[test]
fn owned_metadata_array_decoder_releases_every_index_and_name_owner() {
    let mut values = FakeOps::default();
    let first = values.string_bytes_value(b"count").unwrap();
    let second = values.string_bytes_value(b"offsetGet").unwrap();
    let array = values.alloc(FakeValue::Array(vec![first, second]));
    let names =
        crate::interpreter::builtins::eval_owned_runtime_string_array_to_vec(array, &mut values)
            .unwrap();
    assert_eq!(names, vec!["count".to_string(), "offsetGet".to_string()]);
    // One boxed index and one fetched name per position, plus the container itself.
    assert_eq!(values.releases.len(), 5);
    assert!(values.releases.contains(&first));
    assert!(values.releases.contains(&second));
    assert!(values.releases.contains(&array));
}

/// Relation array construction retires decoded names and partial results after insertion errors.
#[test]
fn class_relation_array_builder_cleans_nonempty_results_on_failure() {
    for relation in ["class_implements", "class_parents", "class_uses"] {
        let mut values = FakeOps::default();
        let mut context = ElephcEvalContext::new();
        assert!(context.define_native_class_parent("KnownClass", "ParentClass"));
        let target = values.string("KnownClass").unwrap();
        values.fail_array_set_call(0);
        let result =
            eval_class_relation_result(relation, &[target], &mut context, &mut values);
        assert_eq!(result, Err(EvalStatus::UnsupportedConstruct), "{relation}");
        assert_eq!(values.cell_owners[&(target.as_ptr() as usize)], 1, "{relation}");
        for (id, owners) in &values.cell_owners {
            if *id != target.as_ptr() as usize {
                // FakeOps does not recursively retire the reflection fixture's array element.
                if matches!(values.values.get(id), Some(FakeValue::String(name)) if name == "KnownInterface" || name == "KnownTrait") {
                    continue;
                }
                assert_eq!(*owners, 0, "{relation} leaked cell {id}");
            }
        }
    }
}

/// Object-variable result construction abandons all new cells after any insertion fails.
#[test]
fn get_object_vars_builder_releases_declared_and_dynamic_partial_results() {
    for failed_insert in [0, 1] {
        let mut values = FakeOps::default();
        let mut context = ElephcEvalContext::new();
        let mut scope = ElephcEvalScope::new();
        let program = parse_fragment(
            br#"class ObjectVarsOwnershipProbe {
    public $declared = "declared";
}
$object = new ObjectVarsOwnershipProbe();
$object->dynamic = "dynamic";"#,
        )
        .unwrap();
        let result =
            execute_program_with_context(&mut context, &program, &mut scope, &mut values).unwrap();
        values.release(result).unwrap();
        let object = scope.visible_cell("object").unwrap();
        let preexisting = values.cell_owners.keys().copied().collect::<std::collections::HashSet<_>>();
        values.fail_array_set_call(failed_insert);

        let result = eval_symbols_values_result(
            "get_object_vars",
            &[object],
            &mut context,
            &mut values,
        );

        assert_eq!(result, Err(EvalStatus::UnsupportedConstruct));
        for (id, owners) in &values.cell_owners {
            if !preexisting.contains(id) {
                assert_eq!(*owners, 0, "insert {failed_insert} leaked cell {id}");
            }
        }
    }
}

/// Successful insertion releases temporary operands but transfers the finished array to its caller.
#[test]
fn collection_builder_releases_operands_without_releasing_finished_array() {
    let mut values = FakeOps::default();
    let mut result = EvalArrayBuilder::assoc(&mut values, 1).unwrap();
    result.string("key", |values| values.int(42)).unwrap();
    let result = result.finish();
    assert_eq!(values.values.len(), 3);
    assert_eq!(values.releases.len(), 2);
    assert!(!values.releases.contains(&result));
    assert!(matches!(values.get(result), FakeValue::Assoc(_)));
}

/// Every failure stage releases the unfinished array and any temporary operand already allocated.
#[test]
fn collection_builder_releases_partial_results_on_each_failure_stage() {
    for stage in 0..3 {
        let mut values = FakeOps::default();
        if stage == 2 { values.fail_array_set_call(0); }
        {
            let mut result = EvalArrayBuilder::indexed(&mut values, 1).unwrap();
            let status = result.entry(
                |values| if stage == 0 { Err(EvalStatus::UnsupportedConstruct) } else { values.int(42) },
                |values, _| if stage == 1 { Err(EvalStatus::UnsupportedConstruct) } else { values.int(0) },
            );
            assert_eq!(status, Err(EvalStatus::UnsupportedConstruct));
        }
        assert_eq!(values.values.len(), stage + 1);
        assert_eq!(values.releases.len(), values.values.len());
        for id in values.values.keys() {
            assert!(values.releases.iter().any(|cell| cell.as_ptr() as usize == *id));
        }
    }
}

/// Core inventories release each materialized operand, including completed nested category arrays.
#[test]
fn core_collection_builders_release_all_temporary_cells() {
    for name in ["get_defined_constants", "get_defined_functions", "get_included_files", "get_resources", "gc_status"] {
        let mut values = FakeOps::default();
        let mut context = ElephcEvalContext::new();
        let result = if name == "gc_status" {
            eval_gc_status_values_result(&[], &mut values)
        } else {
            eval_runtime_introspection_values_result(name, &[], &mut context, &mut values)
        }.unwrap();
        for id in values.values.keys() {
            if *id != result.as_ptr() as usize {
                assert!(values.releases.iter().any(|cell| cell.as_ptr() as usize == *id),
                    "{name} leaked temporary cell {id}");
            }
        }
        assert!(!values.releases.contains(&result), "{name} released its returned array");
    }
}

/// Numeric Core arguments release their cast boxes without consuming the caller's cells.
#[test]
fn core_integer_arguments_release_conversion_cells() {
    for (name, args) in [("error_reporting", vec![0]), ("debug_backtrace", vec![2, 1])] {
        let mut values = FakeOps::default();
        let mut context = ElephcEvalContext::new();
        let args = args.into_iter().map(|arg| values.int(arg).unwrap()).collect::<Vec<_>>();
        let result = eval_runtime_introspection_values_result(name, &args, &mut context, &mut values).unwrap();
        for id in values.values.keys() {
            let cell = RuntimeCellHandle::from_raw(*id as *mut crate::value::RuntimeCell);
            if cell == result || args.contains(&cell) {
                assert!(!values.releases.contains(&cell), "{name} consumed a live caller cell");
            } else {
                assert!(values.releases.contains(&cell), "{name} leaked its integer conversion");
            }
        }
    }
}

/// Reflection insertions consume operand leases and abandon a failed metadata array.
#[test]
fn reflection_metadata_insertion_releases_owned_operands() {
    for fail in [false, true] {
        let mut values = FakeOps::default();
        let array = values.array_new(1).unwrap();
        let key = values.int(0).unwrap();
        let value = values.string("metadata").unwrap();
        if fail { values.fail_array_set_call(0); }
        let result = crate::interpreter::reflection::owned_collections::insert_owned_element(
            &mut values, array, key, value,
        );
        assert_eq!(result, if fail { Err(EvalStatus::UnsupportedConstruct) } else { Ok(array) });
        assert_eq!(values.releases.iter().filter(|cell| **cell == key).count(), 1);
        assert_eq!(values.releases.iter().filter(|cell| **cell == value).count(), 1);
        assert_eq!(values.releases.iter().filter(|cell| **cell == array).count(), usize::from(fail));
    }
}

/// Array mutators retire iteration keys, element reads and partial results on every exit.
#[test]
fn array_mutators_release_rebuild_temporaries() {
    for (name, extra) in [
        ("sort", 0), ("rsort", 0), ("asort", 0), ("arsort", 0), ("ksort", 0), ("krsort", 0),
        ("natsort", 0), ("natcasesort", 0), ("shuffle", 0), ("array_push", 1),
        ("array_unshift", 1), ("array_pop", 0), ("array_shift", 0), ("array_splice", 1),
    ] {
        for failed_insert in [None, Some(0), Some(1)] {
            let mut values = FakeOps::default();
            let mut context = ElephcEvalContext::new();
            let mut scope = ElephcEvalScope::new();
            let elements = [3, 1, 2].map(|value| values.int(value).unwrap());
            let source = values.alloc(FakeValue::Assoc(vec![
                (FakeKey::String(b"b".to_vec()), elements[0]),
                (FakeKey::Int(4), elements[1]),
                (FakeKey::String(b"a".to_vec()), elements[2]),
            ]));
            let operand = values.int(1).unwrap();
            scope.set("items", source, ScopeCellOwnership::Owned);
            let target = EvalReferenceTarget::Variable {
                scope: &mut scope, name: "items".to_string(),
            };
            let argument = |value: RuntimeCellHandle, ref_target| EvaluatedCallArg {
                evaluation_owner: None, name: None, value: value.borrowed(), ref_target,
            };
            let mut args = vec![argument(source, Some(target))];
            args.extend((0..extra).map(|_| argument(operand, None)));
            let existing = values.values.keys().copied().collect::<Vec<_>>();
            if let Some(index) = failed_insert { values.fail_array_set_call(index); }

            let result = eval_array_mutating_builtin(name, &args, None, &mut context, &mut values);
            assert_eq!(result.is_err(), failed_insert.is_some(), "{name}: {failed_insert:?}");
            if let Ok(result) = result {
                values.release(result.expect("a variable target is writable")).unwrap();
                let replacement = scope.visible_cell("items").expect("replacement stays bound");
                assert_ne!(replacement, source, "{name} must install its replacement");
                values.release(replacement).unwrap();
            }
            for id in values.values.keys().filter(|id| !existing.contains(id)) {
                assert_eq!(values.cell_owners[id], 0, "{name}: failed={failed_insert:?}, cell={id}");
            }
        }
    }
}
