//! Purpose:
//! Producer/test evidence tables for supported `Op` variants in the WASM
//! capability inventory.
//!
//! Called from:
//! - `super::classify::op_row` to attach backend lowerer and test evidence to
//!   each supported `Op` row.
//!
//! Key details:
//! - Evidence is grouped by lowering family so the supported `Op` variants
//!   share compact, maintainable records instead of one row per producer.
#![allow(dead_code)]

use super::schema::SupportedEvidence;
use crate::codegen_wasm::capability::op_is_supported;
use crate::ir::Op;

/// Returns the evidence record for a supported `Op` variant, if it is supported.
pub(super) fn op_supported_evidence(op: Op) -> Option<SupportedEvidence> {
    if !op_is_supported(op) {
        return None;
    }
    let group = op_evidence_group(op);
    let mut evidence = supported_evidence_for_group(group);
    evidence.lowerer = op_lowerer(op);
    evidence.tests = op_tests(op);
    Some(evidence)
}

/// Returns PHP-source producer descriptions for one opcode without inventing
/// a generic fallback when the source mapping has not been audited yet.
pub(super) fn op_source_producers(op: Op) -> &'static [&'static str] {
    match op {
        Op::ConstI64 => &["integer literal"],
        Op::ConstF64 => &["float literal"],
        Op::ConstStr => &["string literal"],
        Op::ConstNull => &["null literal"],
        Op::ConstBool => &["true/false literal"],
        Op::LoadLocal => &["local variable read"],
        Op::StoreLocal => &["local variable assignment"],
        Op::UnsetLocal => &["unset($local)"],
        Op::ReleaseLocalSlot => &["scope exit for an owned local"],
        Op::FToStr => &["float in a string context"],
        Op::StrCharAt => &["$s[$i] string offset read"],
        Op::TypePredicate => &["is_int(), is_string(), and the rest of that family"],
        Op::ConstClassName => &["Foo::class and self::class"],
        Op::LoadCalledClassId => &["a closure created inside a class method (its static:: scope)", "static::CONST"],
        Op::IncludeOnceMark => &["require_once / include_once site bookkeeping"],
        Op::IncludeOnceGuard => &["require_once / include_once first-run test"],
        Op::IncludeOnceTest => &["include_once queried without being run (a read-only flag test)"],
        Op::FunctionVariantMark => &["a function whose body arrives from an include"],
        Op::FunctionVariantDispatch => &["a call to an include-loaded function name"],
        Op::LoadRefCell => &["read through a PHP reference"],
        Op::StoreRefCell => &["assignment through a PHP reference"],
        Op::PromoteLocalRefCell => &["first by-reference use of a local"],
        Op::AliasLocalRefCell => &["reference assignment (`$a =& $b`)"],
        Op::LoadPropRefCell => &["reference to a property (`$r = &$o->p`)"],
        Op::LoadArrayElemRefCell => &["reference to an array element (`$r = &$a[0]`)"],
        Op::BindRefCellPtr => &["binding a reference to an aliased address"],
        Op::ReleaseLocalRefCell => &["scope exit for a referenced local"],
        Op::RetainLocalRefCell => &["retaining a by-reference local's owner cell (a reference-returning call's incoming parameter)"],
        Op::ScalarParamGuard => &["a declared scalar boundary on a mixed value (the core prelude's append helper return)"],
        Op::CoreBuiltin => &["the call-site strict_types publish/read pair around a constructor call"],
        Op::LoadGlobal => &["superglobal/global variable read"],
        Op::StoreGlobal => &["top-level `const` and `global $x` assignment"],
        Op::IAdd | Op::ICheckedAdd => &["integer `+`"],
        Op::ISub | Op::ICheckedSub => &["integer `-`"],
        Op::IMul | Op::ICheckedMul => &["integer `*`"],
        Op::MixedNumericBinop => &["`+`, `-`, or `*` on operands typed only at runtime"],
        Op::IDiv => &["integer operands to PHP `/`"],
        Op::ISDiv => &["integer `intdiv()`"],
        Op::ISMod => &["integer `%`"],
        Op::INeg => &["unary integer `-`"],
        Op::IBitAnd => &["integer `&`"],
        Op::IBitOr => &["integer `|`"],
        Op::IBitXor => &["integer `^`"],
        Op::IBitNot => &["integer `~`"],
        Op::IShl => &["integer `<<`"],
        Op::IShrA => &["integer `>>`"],
        Op::FAdd => &["float `+`"],
        Op::FSub => &["float `-`"],
        Op::FMul => &["float `*`"],
        Op::FDiv => &["float `/`"],
        Op::FNeg => &["unary float `-`"],
        Op::ICmp => &["integer comparison"],
        Op::LooseEq => &["loose equality (`==`)"],
        Op::LooseNotEq => &["loose inequality (`!=`, `<>`)"],
        Op::PhpRelCmp => &["`<`, `<=`, `>` or `>=` with a boxed operand"],
        Op::Spaceship => &["the spaceship operator (`<=>`)"],
        Op::ObjectCloneShallow => &["`clone $obj`"],
        Op::ReturnBoundaryMixedToInt => &["a value reaching a declared `int` return"],
        Op::ReleaseUnlessAliases => &["releasing a nullsafe call argument the callee may have kept"],
        Op::ZeroLocalSlot => &["a local binding abandoned by a store of another type"],
        Op::PushCallOperandOwner | Op::PopCallOperandOwner => {
            &["a builtin call whose argument an owner slot holds, such as `array_sum($a)`"]
        }
        Op::PropInitialized => &["`isset($obj->typed)` on a declared property"],
        Op::StaticPropInitialized => &["`isset(C::$p)` on a declared static property"],
        Op::PropUnset => &["`unset($obj->typed)` on a declared typed property"],
        Op::DynamicPropGet => &["`$obj->$name` read with a computed name"],
        Op::GeneratorYield => &["`yield $v` in a generator body"],
        Op::GeneratorYieldFrom => &["`yield from $gen` delegating to another generator"],
        Op::DynamicPropSet => &["`$obj->$name = $v` write with a computed name"],
        Op::FCmp => &["float comparison"],
        Op::StrictEq => &["strict equality (`===`)", "`match` arm selection"],
        Op::StrictNotEq => &["strict inequality (`!==`)"],
        Op::IsNull => &["null comparison or `is_null()` lowering"],
        Op::IsTruthy => &["condition/boolean-context truthiness"],
        Op::InstanceOf => &["`instanceof` with a statically resolved class"],
        Op::IToF => &["implicit integer-to-float representation conversion"],
        Op::IToStr => &["integer or boolean string coercion"],
        Op::Cast => &["explicit or compiler-required scalar cast"],
        Op::MixedBox => &["boxing a concrete PHP value into Mixed"],
        Op::MixedUnbox => &["unboxing a boxed Mixed cell to a declared object type (a typed read after a null guard)"],
        Op::PropertyBoundaryCheckedToInt => &["reading a declared int property whose cell may hold the float an overflow promoted"],
        Op::TypedLocalCheckedToInt => &["storing a checked arithmetic result into a declared int local whose cell may hold the float an overflow promoted"],
        Op::MixedClone => &["a `mixed` parameter's private copy, a by-value copy of a boxed value"],
        Op::MixedArrayAppend => &["`$a[] = $v` where `$a` is a declared `array`"],
        Op::OffsetUnset => &["`unset($a[$k])` where `$a` is a declared `array`"],
        Op::PropGetForWrite => &["`$this->items[] = $v` on a declared `array` property"],
        Op::MixedTagOf => &["runtime type inspection of a Mixed value"],
        Op::StrConcat => &["string concatenation (`.`)"],
        Op::StrIncDec => &["`$value++` / `$value--` on a string-capable operand"],
        Op::StrLen => &["`strlen()`"],
        Op::StrPersist => &["returning a string from a function", "storing a computed string"],
        Op::StrNulGuard => {
            &["a filesystem builtin's path argument, which php rejects when it contains a NUL byte"]
        }
        Op::StrNulToEmpty => {
            &["a read-only filesystem query's path argument (`file_exists` on a NUL path)"]
        },
        Op::ConcatReset => &["reset of a compiler-managed concatenation chain"],
        Op::ErrorSuppressBegin => &["entering the `@` error-suppression operator"],
        Op::ErrorSuppressEnd => &["leaving the `@` error-suppression operator"],
        Op::ArrayNew => &["indexed array literal"],
        Op::ArrayLen => &["`count()` on an indexed array"],
        Op::ArrayGet => &["indexed array offset read"],
        Op::ArrayGetMixedKey | Op::ArrayGetMixedKeySilent => {
            &["indexed array read whose key is a string or boxed value"]
        }
        Op::ArrayGetSilent => &["silent indexed array offset read"],
        Op::ArraySet => &["indexed array offset assignment"],
        Op::ArrayPush => &["indexed array append (`$array[] = ...`)"],
        Op::ArrayToHash => &["indexed-to-associative array promotion"],
        Op::ArrayToMixed => &[
            "`$ints[] = \"s\"` pushing a string into an `array<int>`, widening its element storage to boxed cells",
        ],
        Op::ArrayUnion => &["indexed array union (`+`)"],
        Op::HashNew => &["associative array literal"],
        Op::HashGet => &["associative array offset read"],
        Op::HashGetSilent => &["silent associative array offset read"],
        Op::HashSet => &["associative array offset assignment"],
        Op::HashSetValue => &["associative array literal entry assignment (binding-replacing)"],
        Op::HashUnset => &["unset of an associative array key"],
        Op::HashIsset => &["isset($h[k]) over an associative array"],
        Op::ArrayIsset => &["isset($a[i]) over an indexed array"],
        Op::HashAppend => &["append to an associative array"],
        Op::HashUnion => &["associative array union (`+`)"],
        Op::HashSpread => &["associative array spread (`[...$assoc]`)"],
        Op::ArrayHashUnion => &["indexed-left/associative-right array union"],
        Op::HashArrayUnion => &["associative-left/indexed-right array union"],
        Op::IterStart => &["`foreach` initialization"],
        Op::IterCurrentKey => &["`foreach` key binding"],
        Op::IterCurrentValue => &["`foreach` value binding"],
        Op::IterCurrentValueRef => &["by-reference `foreach` value binding"],
        Op::IterNext => &["`foreach` loop advance"],
        Op::IterEnd => &["`foreach` loop completion"],
        Op::ObjectNew => &["object construction (`new ClassName(...)`)"],
        Op::DynamicObjectNew => &["late static binding (`new static()`)"],
        Op::PropGet => &["object property read"],
        Op::PropSet => &["object property assignment"],
        Op::NullsafePropGet => &["nullsafe property read (`?->property`)"],
        Op::MethodCall => &["instance method call"],
        Op::StaticMethodCall => &["static method call"],
        Op::NullsafeMethodCall => &["nullsafe method call (`?->method(...)`)"],
        Op::InstanceOfDynamic => &["`instanceof` with a runtime target"],
        Op::Call => &["user-defined function call"],
        Op::LanguageConstructCall => &["`exit`/`die` language construct"],
        Op::RuntimeCall => &["registry-backed PHP builtin call"],
        Op::ClosureNew => &["closure literal"],
        Op::ClosureCapture => &["closure `use (...)` capture"],
        Op::ClosureCall => &["closure invocation"],
        Op::FirstClassCallableNew => &["first-class callable syntax (`foo(...)`)"],
        Op::CallableDescriptorInvoke => &["runtime callable invocation"],
        Op::EchoValue => &["`echo`"],
        Op::PrintValue => &["`print`"],
        Op::Warn => &["PHP warning emitted by an admitted operation"],
        Op::ThrowError => &["PHP fatal `Error` emitted by an admitted operation"],
        Op::Acquire => &["compiler-inserted retain of a refcounted PHP value"],
        Op::Release => &["compiler-inserted release of a refcounted PHP value"],
        Op::GcCollect => &["the cycle-collection safe point unset(...) emits"],
        Op::LoadStaticLocal => &["a function's `static $x` read"],
        Op::StoreStaticLocal => &["assignment to a function's `static $x`"],
        Op::InitStaticLocal => &["the `= expr` half of `static $x = expr;`"],
        Op::StaticLocalUninitialized => &["the first-call test guarding `static $x = expr;`"],
        Op::LoadStaticProperty => &["Class::$prop read"],
        Op::ScopedConstantGet => &["Enum::Case read"],
        Op::StoreStaticProperty => &["Class::$prop = ... assignment"],
        Op::Move => &["compiler-inserted ownership move"],
        Op::Borrow => &["compiler-inserted ownership borrow"],
        Op::Nop => &["compiler-inserted no-op"],
        Op::TryPushHandler => &["entering a `try` block"],
        Op::TryPopHandler => &["leaving a `try` block"],
        Op::ThrowException => &["`throw`"],
        Op::ThrowErrorValue => &["`throw` of an `Error` instance"],
        Op::CatchCurrent => &["matching a `catch` clause against the exception in flight"],
        Op::CatchBind => &["binding the caught exception to a `catch` variable"],
        _ => &[],
    }
}

/// Returns tests that actually emit and lower the requested opcode.
fn op_tests(op: Op) -> &'static [&'static str] {
    match op {
        Op::LoadCalledClassId => &["codegen::cli::test_cli_wasm_closures_created_in_methods_match_php"],
        Op::IncludeOnceMark
        | Op::IncludeOnceGuard
        | Op::IncludeOnceTest
        | Op::FunctionVariantMark
        | Op::FunctionVariantDispatch => {
            &[
                "codegen_wasm::includes::tests::include_bookkeeping_opcodes_are_admitted_and_need_resolvable_labels",
                "codegen::cli::test_cli_wasm_include_loaded_function_variants_match_php",
            ]
        }
        Op::ConstI64 => &["codegen_wasm::tests::echo_integers_writes_to_stdout"],
        Op::ConstF64 => &["codegen_wasm::tests::echo_float_writes_to_stdout"],
        Op::ConstStr => &["codegen_wasm::tests::echo_string_literal_writes_to_stdout"],
        Op::ConstBool => &["codegen_wasm::tests::echo_booleans_writes_to_stdout"],
        Op::LoadLocal | Op::StoreLocal | Op::PromoteLocalRefCell => {
            &["codegen_wasm::tests::ref_cell_promotion_is_runtime_idempotent_across_branches"]
        }
        Op::LoadRefCell | Op::Acquire | Op::Release => {
            &["codegen_wasm::tests::acquired_ref_cell_return_survives_owner_epilogue"]
        }
        Op::GcCollect => &[
            "codegen_wasm::gc::tests::collect_cycles_reclaims_a_two_block_cycle",
            "codegen::cli::test_cli_wasm_unset_collects_reference_cycles",
        ],
        Op::LoadStaticLocal
        | Op::StoreStaticLocal
        | Op::InitStaticLocal
        | Op::StaticLocalUninitialized => &[
            "codegen_wasm::statics::tests::two_functions_declaring_the_same_static_name_get_two_cells",
            "codegen_wasm::statics::tests::static_locals_are_placed_after_the_static_properties",
            "codegen::cli::test_cli_wasm_static_locals_match_php",
        ],
        Op::LoadStaticProperty | Op::StoreStaticProperty => &[
            "codegen_wasm::statics::tests::inherited_statics_share_one_slot",
            "codegen::cli::test_cli_wasm_static_properties_match_php",
        ],
        Op::ScopedConstantGet => &[
            "codegen_wasm::statics::tests::enum_cases_get_one_singleton_slot_each",
            "codegen::cli::test_cli_wasm_enums_match_php",
        ],
        Op::StoreRefCell | Op::AliasLocalRefCell => {
            &["codegen_wasm::tests::ref_cell_alias_string_store_e2e"]
        }
        Op::LoadPropRefCell | Op::LoadArrayElemRefCell | Op::BindRefCellPtr => {
            &["codegen_wasm::tests::property_reference_writes_through_to_the_object"]
        }
        Op::LoadGlobal => &["codegen_wasm::tests::argc_reports_argument_count"],
        Op::StoreGlobal => &["codegen_wasm::statics::tests::global_slots_are_placed_by_name"],
        Op::IAdd | Op::ISub | Op::IMul | Op::IBitAnd | Op::ISDiv | Op::ISMod => {
            &["codegen_wasm::tests::int_arithmetic_invokes_correctly"]
        }
        Op::ICheckedAdd | Op::ICheckedSub | Op::ICheckedMul => {
            &["codegen_wasm::tests::checked_integer_arithmetic_promotes_overflow_to_float"]
        }
        Op::MixedNumericBinop => &[
            "codegen_wasm::tests::mixed_numeric_binop_matches_php_result_typing",
            "codegen::cli::test_cli_wasm_mixed_numeric_arithmetic_matches_php",
            "codegen::cli::test_cli_wasm_mixed_numeric_string_diagnostics",
        ],
        Op::IShl | Op::IShrA => {
            &["codegen_wasm::tests::integer_shifts_match_php_at_word_boundaries"]
        }
        Op::IDiv => &["codegen_wasm::tests::php_division_returns_float"],
        Op::ICmp => &["codegen_wasm::tests::int_compare_invokes_correctly"],
        Op::LooseEq | Op::LooseNotEq => &[
            "codegen_wasm::capability::tests::loose_equality_admits_only_measured_pairs",
            "codegen::cli::test_cli_wasm_loose_equality_matches_php",
        ],
        Op::PhpRelCmp => &[
            "codegen_wasm::capability::tests::php_rel_cmp_admits_only_the_boxed_pairs_it_orders",
            "codegen::cli::test_cli_wasm_relational_comparison_of_a_boxed_value_matches_php",
        ],
        Op::ReturnBoundaryMixedToInt => &[
            "codegen_wasm::capability::tests::return_boundary_int_admits_the_storage_it_verifies",
            "codegen::cli::test_cli_wasm_declared_int_return_coerces_like_php",
        ],
        Op::ReleaseUnlessAliases => &[
            "codegen_wasm::capability::tests::release_unless_aliases_admits_the_pointers_it_compares",
            "codegen::cli::test_cli_wasm_relational_comparison_of_a_boxed_value_matches_php",
        ],
        Op::PushCallOperandOwner | Op::PopCallOperandOwner => &[
            "codegen_wasm::capability::tests::call_operand_owner_scope_names_a_frame_slot",
            "codegen::cli::test_cli_wasm_builtin_call_with_an_owned_argument_runs",
        ],
        Op::ZeroLocalSlot => &[
            "codegen_wasm::capability::tests::zero_local_slot_names_a_slot_it_can_clear",
            "codegen::cli::test_cli_wasm_abandoned_binding_clears_its_slot",
        ],
        Op::PropInitialized => &[
            "codegen_wasm::capability::tests::prop_initialized_admits_only_a_proved_write",
            "codegen::cli::test_cli_wasm_nullsafe_chain_evaluates_its_arguments_once",
        ],
        Op::StaticPropInitialized => &[
            "codegen_wasm::capability::tests::static_prop_initialized_needs_a_declared_default",
            "codegen::cli::test_cli_wasm_isset_property_receivers_match_php",
        ],
        Op::PropUnset => &[
            "codegen_wasm::capability::tests::prop_unset_needs_a_declared_typed_slot",
            "codegen::cli::test_cli_wasm_prop_unset_matches_php",
        ],
        Op::DynamicPropGet | Op::DynamicPropSet => &[
            "codegen_wasm::capability::tests::dynamic_property_needs_a_hash_and_no_declared_slots",
            "codegen::cli::test_cli_wasm_dynamic_property_matches_php",
        ],
        Op::GeneratorYield => &[
            "codegen_wasm::generators::tests::a_block_splits_into_one_segment_per_yield",
            "codegen::cli::test_cli_wasm_generator_matches_php",
        ],
        Op::GeneratorYieldFrom => &[
            "codegen_wasm::generators::tests::a_delegation_gets_a_segment_of_its_own",
            "codegen::cli::test_cli_wasm_generator_delegation_matches_php",
        ],
        Op::StrictEq | Op::StrictNotEq => {
            &[
                "codegen_wasm::strict::tests::strict_scalar_equality_opcodes_lower_and_run",
                "codegen::cli::test_cli_wasm_strict_equality_executes_supported_profiles",
            ]
        }
        Op::IToStr => {
            &["codegen_wasm::tests::integer_and_boolean_to_string_lowering_matches_php"]
        }
        Op::IsNull => {
            &["codegen_wasm::tests::integer_null_sentinel_value_is_not_misclassified"]
        }
        Op::FMul => &["codegen_wasm::tests::closure_capture_float_e2e"],
        Op::MixedBox => &["codegen_wasm::tests::echo_mixed_float_writes_to_stdout"],
        Op::MixedUnbox => &["codegen_wasm::tests::mixed_unbox_lowers_object_arm_e2e"],
        Op::PropertyBoundaryCheckedToInt => {
            &["codegen_wasm::tests::property_boundary_checked_to_int_lowers_e2e"]
        }
        Op::TypedLocalCheckedToInt => {
            &["codegen_wasm::tests::typed_local_checked_to_int_lowers_e2e"]
        }
        Op::MixedClone => &[
            "codegen_wasm::capability::tests::mixed_clone_admits_only_a_cell_source",
            "codegen::cli::test_cli_wasm_mixed_copies_do_not_share_their_cell",
        ],
        Op::MixedArrayAppend | Op::PropGetForWrite => &[
            "codegen_wasm::capability::tests::declared_array_writes_need_a_declared_array_cell",
            "codegen::cli::test_cli_wasm_declared_array_writes_match_php",
        ],
        Op::OffsetUnset => &[
            "codegen_wasm::capability::tests::offset_unset_needs_a_declared_array_cell_and_a_plain_key",
            "codegen::cli::test_cli_wasm_boxed_array_unset_and_loop_entry_hash_match_php",
            "codegen::cli::test_cli_wasm_hash_random_churn_matches_php",
        ],
        Op::MixedTagOf => {
            &["codegen_wasm::tests::checked_integer_arithmetic_promotes_overflow_to_float"]
        }
        Op::StrConcat => &["codegen_wasm::tests::chained_concat_echoes_correctly"],
        Op::StrIncDec => &["codegen_wasm::tests::str_inc_dec_carries_and_wraps_like_php"],
        Op::ArrayGetMixedKey | Op::ArrayGetMixedKeySilent => {
            &["codegen_wasm::tests::mixed_key_reads_apply_php_key_coercion"]
        }
        Op::StrLen => &["codegen_wasm::tests::strlen_of_literal_invokes_correctly"],
        Op::StrNulGuard | Op::StrNulToEmpty => {
            &["codegen::cli::test_cli_wasm_str_nul_guards_match_php"]
        },
        Op::StrPersist => &[
            "codegen_wasm::tests::str_persist_copies_a_literal_into_owned_heap_bytes",
            "codegen::cli::test_cli_wasm_chr_and_ord_match_php",
        ],
        Op::ArrayNew | Op::ArrayPush | Op::ArrayGet => {
            &["codegen_wasm::tests::array_new_push_get_lowers"]
        }
        Op::ArrayLen => &["codegen_wasm::tests::array_len_lowers"],
        Op::ArraySet => &["codegen_wasm::tests::array_set_overwrite_lowers"],
        Op::ArrayUnion => &["codegen_wasm::tests::array_union_lowers"],
        Op::ArrayHashUnion => &["codegen_wasm::tests::array_hash_union_lowers"],
        Op::HashArrayUnion => &["codegen_wasm::tests::hash_array_union_lowers"],
        Op::HashNew | Op::HashGet | Op::HashSet => {
            &["codegen_wasm::tests::hash_set_get_int_lowers"]
        }
        Op::HashUnion => &["codegen_wasm::tests::hash_union_left_wins_lowers"],
        Op::HashSpread => &["codegen_wasm::tests::hash_spread_renumbers_int_keys"],
        Op::HashUnset => &["codegen_wasm::tests::hash_unset_removes_element_lowers"],
        Op::ObjectCloneShallow => &[
            "codegen_wasm::tests::clone_gives_the_copy_its_own_string_bytes",
            "codegen::cli::test_cli_wasm_clone_matches_php",
        ],
        Op::Spaceship => &[
            "codegen_wasm::tests::spaceship_of_two_longs_compares_them_as_longs",
            "codegen::cli::test_cli_wasm_spaceship_matches_php",
        ],
        Op::ArrayIsset => &[
            "codegen_wasm::tests::array_isset_answers_the_bounds_question",
            "codegen::cli::test_cli_wasm_indexed_isset_matches_php",
        ],
        Op::HashIsset => &[
            "codegen_wasm::tests::hash_isset_and_array_key_exists_lower",
            "codegen::cli::test_cli_wasm_assoc_foreach_and_key_tests_match_php",
        ],
        Op::IterStart
        | Op::IterCurrentKey
        | Op::IterCurrentValue
        | Op::IterNext => &[
            "codegen_wasm::tests::foreach_echoes_indexed_int_array",
            "codegen_wasm::tests::foreach_hash_string_keys",
        ],
        Op::IterCurrentValueRef => &["codegen_wasm::tests::ref_cell_foreach_ref_int_e2e"],
        Op::ObjectNew | Op::PropGet | Op::PropSet => {
            &["codegen_wasm::tests::object_prop_set_overwrites"]
        }
        Op::DynamicObjectNew => {
            &["codegen_wasm::tests::new_static_dispatches_on_the_called_class"]
        }
        Op::MethodCall => &["codegen_wasm::tests::method_direct_call_returns_value"],
        Op::StaticMethodCall => {
            &["codegen_wasm::tests::static_method_named_direct_call"]
        }
        Op::NullsafeMethodCall => {
            &["codegen_wasm::tests::nullsafe_on_object_receiver_dispatches"]
        }
        Op::NullsafePropGet => {
            &["codegen_wasm::tests::nullsafe_prop_get_object_reads_dyn_prop"]
        }
        Op::InstanceOf => &["codegen_wasm::tests::instanceof_union_receiver_returns_true"],
        Op::InstanceOfDynamic => &[
            "codegen_wasm::tests::instanceof_dynamic_string_target_matches",
            "codegen_wasm::tests::instanceof_dynamic_object_target_matches",
        ],
        Op::Call => &[
            "codegen_wasm::tests::ref_cell_promotion_is_runtime_idempotent_across_branches",
            "codegen_wasm::tests::acquired_ref_cell_return_survives_owner_epilogue",
        ],
        Op::RuntimeCall => &[
            "codegen_wasm::closures::tests::array_map_lowering_via_builtin_call_returns_4220",
            "codegen_wasm::tests::get_class_object_returns_class_name",
        ],
        Op::LanguageConstructCall => {
            &["codegen_wasm::tests::exit_with_code_sets_process_status"]
        }
        Op::ClosureNew | Op::ClosureCall => {
            &["codegen_wasm::tests::closure_capture_float_e2e"]
        }
        Op::FirstClassCallableNew => {
            &["codegen_wasm::tests::first_class_callable_free_fn_e2e"]
        }
        Op::EchoValue => &[
            "codegen_wasm::tests::echo_integers_writes_to_stdout",
            "codegen_wasm::tests::echo_float_writes_to_stdout",
            "codegen_wasm::tests::echo_string_literal_writes_to_stdout",
            "codegen_wasm::tests::echo_booleans_writes_to_stdout",
        ],
        Op::TryPushHandler
        | Op::TryPopHandler
        | Op::ThrowException
        | Op::ThrowErrorValue
        | Op::CatchCurrent
        | Op::CatchBind => &[
            "codegen_wasm::function::tests::exception_ops_lower_to_core_wasm_forms",
            "codegen::cli::test_cli_wasm_try_catch_lowers_to_core_exception_forms",
            "codegen::cli::test_cli_wasm_try_catch_dispatch_matches_php",
            "codegen::cli::test_cli_wasm_uncaught_exception_is_a_php_fatal",
        ],
        // The CLI probes below compile real PHP, assert the program's own EIR holds the opcode
        // (`wasm_inventory_run`), run it under Node and compare php-src's output.
        // `INeg` is pinned by a hand-built EIR instead: main lowers unary `-` to
        // `ICheckedSub`, so no compiled PHP program emits `INeg` any more.
        Op::INeg => &["codegen_wasm::tests::int_neg_invokes_correctly"],
        Op::ICheckedSub
        | Op::IBitOr
        | Op::IBitXor
        | Op::IBitNot
        | Op::FAdd
        | Op::FSub
        | Op::FDiv
        | Op::FNeg
        | Op::FCmp
        | Op::IToF
        | Op::Cast
        | Op::ConcatReset
        | Op::Nop => &["codegen::cli::test_cli_wasm_scalar_operators_match_php"],
        Op::ConstNull
        | Op::IsTruthy
        | Op::TypePredicate
        | Op::FToStr
        | Op::StrCharAt
        | Op::PrintValue
        | Op::ErrorSuppressBegin
        | Op::ErrorSuppressEnd
        | Op::UnsetLocal => {
            &["codegen::cli::test_cli_wasm_value_tests_and_suppression_match_php"]
        }
        Op::ArrayToHash | Op::HashAppend | Op::HashGetSilent | Op::ReleaseLocalSlot => {
            &["codegen::cli::test_cli_wasm_array_and_hash_storage_match_php"]
        }
        Op::ArrayGetSilent => {
            &["codegen::cli::test_cli_wasm_offset_on_null_warning_and_silent_read_match_php"]
        }
        // No source shape lowers to `warn` any more: a nullable read warns through the shared
        // boxed-null read. The opcode's lowering is still pinned at the capability boundary.
        Op::Warn => &[
            "codegen_wasm::capability::tests::accepts_exact_array_offset_on_null_warning_boundary",
        ],
        Op::ThrowError => {
            &["codegen::cli::test_cli_wasm_method_call_on_null_error_matches_php"]
        }
        Op::ArrayToMixed => &["codegen::cli::test_cli_wasm_array_widening_matches_php"],
        Op::ClosureCapture => {
            &["codegen::cli::test_cli_wasm_captured_closures_and_descriptor_calls_match_php"]
        }
        Op::CallableDescriptorInvoke => &[
            "codegen_wasm::closures::tests::descriptor_invoke_fcc_free_fn_returns_121",
            "codegen::cli::test_cli_wasm_captured_closures_and_descriptor_calls_match_php",
        ],
        Op::ConstClassName => {
            &["codegen::cli::test_cli_wasm_class_name_constants_and_lent_arguments_match_php"]
        }
        Op::Borrow => &[
            "codegen_wasm::tests::move_and_borrow_forward_their_operand",
            "codegen::cli::test_cli_wasm_class_name_constants_and_lent_arguments_match_php",
        ],
        // No PHP construct emits `Op::Move`: only EIR transforms may, so the hand-built form
        // is the evidence.
        Op::Move => &["codegen_wasm::tests::move_and_borrow_forward_their_operand"],
        // The by-reference `foreach` that emits `Op::IterEnd` is refused by name on WASM, and
        // the one PHP spelling of an alias (`$a = &$b`) that releases an owner is refused at
        // `retain_local_ref_cell`; the hand-built EIR is the evidence for both.
        Op::IterEnd => &["codegen_wasm::tests::ref_cell_foreach_ref_int_e2e"],
        Op::ReleaseLocalRefCell => {
            &["codegen_wasm::tests::release_local_ref_cell_clears_the_owner_before_the_epilogue"]
        }
        Op::RetainLocalRefCell => {
            &["codegen_wasm::tests::retain_local_ref_cell_shares_the_owner_e2e"]
        }
        Op::ScalarParamGuard => &["codegen_wasm::tests::scalar_param_guard_lowers_e2e"],
        Op::CoreBuiltin => &["codegen_wasm::tests::core_builtin_strictness_pair_lowers_e2e"],
        _ => &[],
    }
}

/// Returns the exact active dispatch lowerer for one admitted opcode.
fn op_lowerer(op: Op) -> &'static str {
    match op {
        Op::ConstI64 => "codegen_wasm::inst::lower_const_i64",
        Op::ConstF64 => "codegen_wasm::inst::lower_const_f64",
        Op::ConstBool => "codegen_wasm::inst::lower_const_bool",
        Op::ConstNull => "codegen_wasm::inst::lower_const_null",
        Op::ConstStr => "codegen_wasm::inst::lower_const_str",
        Op::StrIncDec => "codegen_wasm::inst::lower_str_inc_dec",
        Op::ArrayGetMixedKey | Op::ArrayGetMixedKeySilent => {
            "codegen_wasm::inst::lower_array_get"
        }
        Op::StrLen => "codegen_wasm::inst::lower_strlen",
        Op::StrPersist => "codegen_wasm::inst::lower_str_persist",
        Op::StrNulGuard => "codegen_wasm::inst::lower_str_nul_guard",
        Op::StrNulToEmpty => "codegen_wasm::inst::lower_str_nul_to_empty",
        Op::StrConcat => "codegen_wasm::inst::lower_str_concat",
        Op::Nop => "codegen_wasm::inst::lower_nop",
        Op::ConcatReset => "codegen_wasm::inst::lower_concat_reset",
        Op::ErrorSuppressBegin | Op::ErrorSuppressEnd => {
            "codegen_wasm::inst::lower_error_suppress"
        }
        Op::LoadLocal => "codegen_wasm::inst::lower_load_local",
        Op::StoreLocal => "codegen_wasm::inst::lower_store_local",
        Op::UnsetLocal => "codegen_wasm::inst::lower_unset_local",
        Op::ReleaseLocalSlot => "codegen_wasm::inst::lower_release_local_slot",
        Op::FToStr => "codegen_wasm::inst::lower_float_to_string",
        Op::StrCharAt => "codegen_wasm::inst::lower_str_char_at",
        Op::TypePredicate => "codegen_wasm::inst::lower_type_predicate",
        Op::ConstClassName => "codegen_wasm::inst::lower_const_class_name",
        Op::LoadCalledClassId => "codegen_wasm::inst::lower_load_called_class_id",
        Op::IncludeOnceMark => "codegen_wasm::includes::lower_include_once_mark",
        Op::IncludeOnceGuard => "codegen_wasm::includes::lower_include_once_guard",
        Op::IncludeOnceTest => "codegen_wasm::includes::lower_include_once_test",
        Op::FunctionVariantMark => "codegen_wasm::includes::lower_function_variant_mark",
        Op::FunctionVariantDispatch => "codegen_wasm::includes::emit_variant_dispatchers",
        Op::IAdd | Op::ISub | Op::IMul | Op::IBitAnd | Op::IBitOr | Op::IBitXor => {
            "codegen_wasm::inst::lower_int_binop"
        }
        Op::ICheckedAdd | Op::ICheckedSub | Op::ICheckedMul => {
            "codegen_wasm::inst::lower_checked_int_binop"
        }
        Op::MixedNumericBinop => "codegen_wasm::inst::lower_mixed_numeric_binop",
        Op::IShl | Op::IShrA => "codegen_wasm::inst::lower_int_shift",
        Op::ISDiv => "codegen_wasm::inst::lower_signed_int_div",
        Op::ISMod => "codegen_wasm::inst::lower_signed_int_mod",
        Op::INeg => "codegen_wasm::inst::lower_int_neg",
        Op::IBitNot => "codegen_wasm::inst::lower_int_bitnot",
        Op::IDiv => "codegen_wasm::inst::lower_int_div_to_float",
        Op::FAdd | Op::FSub | Op::FMul => "codegen_wasm::inst::lower_float_binop",
        Op::FDiv => "codegen_wasm::inst::lower_float_div",
        Op::FNeg => "codegen_wasm::inst::lower_float_neg",
        Op::ICmp => "codegen_wasm::inst::lower_int_cmp",
        Op::FCmp => "codegen_wasm::inst::lower_float_cmp",
        Op::StrictEq | Op::StrictNotEq => "codegen_wasm::strict::lower_strict_compare",
        Op::IToF => "codegen_wasm::inst::lower_itof",
        Op::IToStr => "codegen_wasm::inst::lower_int_like_to_string",
        Op::Cast => "codegen_wasm::inst::lower_cast",
        Op::IsTruthy => "codegen_wasm::inst::lower_is_truthy",
        Op::IsNull => "codegen_wasm::inst::lower_is_null",
        Op::Call => "codegen_wasm::inst::lower_call",
        Op::LoadGlobal => "codegen_wasm::inst::lower_load_global",
        Op::StoreGlobal => "codegen_wasm::inst::lower_store_global",
        Op::RuntimeCall => "codegen_wasm::inst::lower_runtime_call",
        Op::LanguageConstructCall => "codegen_wasm::inst::lower_language_construct_call",
        Op::EchoValue | Op::PrintValue => "codegen_wasm::inst::lower_echo",
        Op::Warn => "codegen_wasm::inst::lower_array_offset_on_null_warning",
        Op::ThrowError => "codegen_wasm::inst::lower_static_throw_error",
        Op::Acquire => "codegen_wasm::inst::lower_acquire",
        Op::Release => "codegen_wasm::inst::lower_release",
        Op::GcCollect => "codegen_wasm::inst::lower_gc_collect",
        Op::LoadStaticLocal => "codegen_wasm::inst::lower_load_static_local",
        Op::StoreStaticLocal => "codegen_wasm::inst::lower_store_static_local",
        Op::InitStaticLocal => "codegen_wasm::inst::lower_init_static_local",
        Op::StaticLocalUninitialized => "codegen_wasm::inst::lower_static_local_uninitialized",
        Op::LoadStaticProperty => "codegen_wasm::inst::lower_load_static_property",
        Op::ScopedConstantGet => "codegen_wasm::inst::lower_scoped_constant_get",
        Op::StoreStaticProperty => "codegen_wasm::inst::lower_store_static_property",
        Op::Move | Op::Borrow => "codegen_wasm::inst::lower_forward",
        Op::ArrayNew => "codegen_wasm::inst::lower_array_new",
        Op::ArrayLen => "codegen_wasm::inst::lower_array_len",
        Op::ArrayGet | Op::ArrayGetSilent => "codegen_wasm::inst::lower_array_get",
        Op::ObjectCloneShallow => "codegen_wasm::objects::lower_object_clone_shallow",
        Op::Spaceship => "codegen_wasm::inst::lower_spaceship",
        Op::ArrayIsset => "codegen_wasm::inst::lower_array_isset",
        Op::ArrayPush => "codegen_wasm::inst::lower_array_push",
        Op::ArraySet => "codegen_wasm::inst::lower_array_set",
        Op::ArrayToHash => "codegen_wasm::inst_hash::lower_array_to_hash",
        Op::HashNew => "codegen_wasm::inst_hash::lower_hash_new",
        Op::HashGet | Op::HashGetSilent => "codegen_wasm::inst_hash::lower_hash_get",
        Op::HashSet | Op::HashSetValue => "codegen_wasm::inst_hash::lower_hash_set",
        Op::HashUnset => "codegen_wasm::inst_hash::lower_hash_unset",
        Op::HashIsset => "codegen_wasm::inst_hash::lower_hash_isset",
        Op::HashAppend => "codegen_wasm::inst_hash::lower_hash_append",
        Op::HashUnion => "codegen_wasm::inst_hash::lower_hash_union",
        Op::HashSpread => "codegen_wasm::inst_hash::lower_hash_spread",
        Op::ArrayUnion => "codegen_wasm::inst_hash::lower_array_union",
        Op::ArrayHashUnion => "codegen_wasm::inst_hash::lower_array_hash_union",
        Op::HashArrayUnion => "codegen_wasm::inst_hash::lower_hash_array_union",
        Op::MixedBox => "codegen_wasm::inst::lower_mixed_box",
        Op::MixedUnbox => "codegen_wasm::inst::lower_mixed_unbox",
        Op::PropertyBoundaryCheckedToInt => "codegen_wasm::inst::lower_property_boundary_checked_to_int",
        Op::TypedLocalCheckedToInt => "codegen_wasm::inst::lower_property_boundary_checked_to_int",
        Op::MixedClone => "codegen_wasm::inst::lower_mixed_clone",
        Op::MixedArrayAppend => "codegen_wasm::inst::lower_mixed_array_append",
        Op::OffsetUnset => "codegen_wasm::inst::lower_mixed_array_unset",
        Op::PropGetForWrite => "codegen_wasm::objects::lower_prop_get_for_write",
        Op::MixedTagOf => "codegen_wasm::inst::lower_mixed_tag_of",
        Op::IterStart => "codegen_wasm::inst::lower_iter_start",
        Op::IterNext => "codegen_wasm::inst::lower_iter_next",
        Op::IterCurrentKey => "codegen_wasm::inst::lower_iter_current_key",
        Op::IterCurrentValue => "codegen_wasm::inst::lower_iter_current_value",
        Op::IterEnd => "codegen_wasm::inst::lower_instruction(no-op)",
        Op::ObjectNew => "codegen_wasm::objects::lower_object_new",
        Op::DynamicObjectNew => "codegen_wasm::objects::lower_dynamic_object_new",
        Op::PropGet => "codegen_wasm::objects::lower_prop_get",
        Op::PropSet => "codegen_wasm::objects::lower_prop_set",
        Op::MethodCall => "codegen_wasm::methods::lower_method_call",
        Op::StaticMethodCall => "codegen_wasm::methods::lower_static_method_call",
        Op::NullsafeMethodCall => "codegen_wasm::methods::lower_nullsafe_method_call",
        Op::NullsafePropGet => "codegen_wasm::objects::lower_nullsafe_prop_get",
        Op::InstanceOf => "codegen_wasm::classes::lower_instanceof",
        Op::InstanceOfDynamic => "codegen_wasm::classes::lower_instanceof_dynamic",
        Op::ClosureNew => "codegen_wasm::closures::lower_closure_new",
        Op::ClosureCall => "codegen_wasm::closures::lower_closure_call",
        Op::ClosureCapture => "codegen_wasm::closures::lower_closure_capture",
        Op::FirstClassCallableNew => "codegen_wasm::closures::lower_first_class_callable_new",
        Op::CallableDescriptorInvoke => {
            "codegen_wasm::closures::lower_callable_descriptor_invoke"
        }
        Op::LoadRefCell => "codegen_wasm::refcell::lower_load_ref_cell",
        Op::StoreRefCell => "codegen_wasm::refcell::lower_store_ref_cell",
        Op::PromoteLocalRefCell => "codegen_wasm::refcell::lower_promote_local_ref_cell",
        Op::AliasLocalRefCell => "codegen_wasm::refcell::lower_alias_local_ref_cell",
        Op::LoadPropRefCell => "codegen_wasm::refcell::lower_load_prop_ref_cell",
        Op::LoadArrayElemRefCell => "codegen_wasm::refcell::lower_load_array_elem_ref_cell",
        Op::BindRefCellPtr => "codegen_wasm::refcell::lower_bind_ref_cell_ptr",
        Op::ReleaseLocalRefCell => "codegen_wasm::refcell::lower_release_local_ref_cell",
        Op::RetainLocalRefCell => "codegen_wasm::refcell::lower_retain_local_ref_cell",
        Op::ScalarParamGuard => "codegen_wasm::inst::lower_scalar_param_guard",
        Op::CoreBuiltin => "codegen_wasm::inst::lower_core_builtin",
        Op::IterCurrentValueRef => "codegen_wasm::refcell::lower_iter_current_value_ref",
        Op::ArrayToMixed => "codegen_wasm::inst::lower_array_to_mixed",
        Op::LooseEq | Op::LooseNotEq => "codegen_wasm::inst::lower_loose_eq",
        Op::PhpRelCmp => "codegen_wasm::inst::lower_php_rel_cmp",
        Op::ReturnBoundaryMixedToInt => "codegen_wasm::inst::lower_return_boundary_int",
        Op::ReleaseUnlessAliases => "codegen_wasm::inst::lower_release_unless_aliases",
        Op::ZeroLocalSlot => "codegen_wasm::inst::lower_zero_local_slot",
        Op::PushCallOperandOwner | Op::PopCallOperandOwner => {
            "codegen_wasm::inst::lower_call_operand_owner_scope"
        }
        Op::PropInitialized => "codegen_wasm::inst::lower_prop_initialized",
        Op::StaticPropInitialized => "codegen_wasm::inst::lower_static_prop_initialized",
        Op::PropUnset => "codegen_wasm::objects::lower_prop_unset",
        Op::DynamicPropGet => "codegen_wasm::objects::lower_dynamic_prop_get",
        Op::GeneratorYield => "codegen_wasm::inst::lower_generator_yield",
        Op::GeneratorYieldFrom => "codegen_wasm::inst::lower_generator_yield_from",
        Op::DynamicPropSet => "codegen_wasm::objects::lower_dynamic_prop_set",
        Op::TryPushHandler => "codegen_wasm::inst::lower_try_push_handler",
        Op::TryPopHandler => "codegen_wasm::inst::lower_try_pop_handler",
        Op::ThrowException | Op::ThrowErrorValue => "codegen_wasm::inst::lower_throw",
        Op::CatchCurrent => "codegen_wasm::inst::lower_catch_current",
        Op::CatchBind => "codegen_wasm::inst::lower_catch_bind",
        _ => panic!(
            "supported opcode {} lacks an exact WASM lowerer inventory entry",
            op.name()
        ),
    }
}


/// Maps a supported `Op` to its shared evidence-group key.
pub(super) fn op_evidence_group(op: Op) -> &'static str {
    match op {
        Op::ConstI64 | Op::ConstF64 | Op::ConstStr | Op::ConstNull | Op::ConstBool => "const",
        Op::LoadLocal | Op::StoreLocal | Op::UnsetLocal | Op::ReleaseLocalSlot => {
            "transfer_local"
        }
        Op::LoadRefCell
        | Op::StoreRefCell
        | Op::PromoteLocalRefCell
        | Op::AliasLocalRefCell
        | Op::LoadPropRefCell
        | Op::LoadArrayElemRefCell
        | Op::BindRefCellPtr
        | Op::ReleaseLocalRefCell
        | Op::RetainLocalRefCell => "transfer_refcell",
        Op::ScalarParamGuard | Op::CoreBuiltin => "strict",
        Op::LoadGlobal => "transfer_global_load",
        Op::StoreGlobal => "transfer_global_load",
        Op::IAdd
        | Op::ISub
        | Op::IMul
        | Op::ICheckedAdd
        | Op::ICheckedSub
        | Op::ICheckedMul
        | Op::IDiv
        | Op::ISDiv
        | Op::ISMod
        | Op::INeg
        | Op::IBitAnd
        | Op::IBitOr
        | Op::IBitXor
        | Op::IBitNot
        | Op::IShl
        | Op::IShrA => "scalar_int",
        Op::FAdd | Op::FSub | Op::FMul | Op::FDiv | Op::FNeg => "float",
        Op::ICmp
        | Op::FCmp
        | Op::StrictEq
        | Op::StrictNotEq
        | Op::LooseEq
        | Op::LooseNotEq
        | Op::PhpRelCmp
        | Op::IsNull
        | Op::IsTruthy
        | Op::Spaceship => "compare",
        // The declared-`int` return boundary is a narrowing of a boxed value, not a comparison.
        Op::ReturnBoundaryMixedToInt => "mixed",
        Op::ReleaseUnlessAliases => "ownership",
        Op::ZeroLocalSlot => "transfer_local",
        Op::PushCallOperandOwner | Op::PopCallOperandOwner => "ownership",
        Op::PropInitialized
        | Op::PropUnset
        | Op::PropGetForWrite
        | Op::DynamicPropGet
        | Op::DynamicPropSet => "object",
        // A yield lowers in `inst` beside the dispatch loop it suspends, not in a module of its own.
        Op::GeneratorYield | Op::GeneratorYieldFrom => "transfer_local",
        // The probe lowers in `inst` beside the read it precedes, not in a module of its own.
        Op::StaticPropInitialized => "transfer_local",
        Op::InstanceOf => "instanceof",
        Op::IToF => "itof",
        Op::IToStr | Op::FToStr | Op::StrCharAt => "string",
        Op::TypePredicate => "mixed",
        Op::ConstClassName => "string",
        Op::LoadCalledClassId => "object",
        Op::IncludeOnceMark
        | Op::IncludeOnceGuard
        | Op::IncludeOnceTest
        | Op::FunctionVariantMark
        | Op::FunctionVariantDispatch => "ownership",
        Op::Cast => "cast",
        Op::MixedBox
        | Op::MixedClone
        | Op::MixedArrayAppend
        | Op::OffsetUnset
        | Op::MixedTagOf
        | Op::MixedUnbox
        | Op::PropertyBoundaryCheckedToInt
        | Op::TypedLocalCheckedToInt
        | Op::ArrayToMixed
        | Op::MixedNumericBinop
        | Op::HashToMixed => "mixed",
        Op::StrConcat
        | Op::ConcatReset
        | Op::StrLen
        | Op::StrPersist
        | Op::StrIncDec
        | Op::StrNulGuard
        | Op::StrNulToEmpty => "string",
        Op::ArrayGetMixedKey | Op::ArrayGetMixedKeySilent => "array_indexed",
        Op::ArrayNew
        | Op::ArrayLen
        | Op::ArrayGet
        | Op::ArrayGetSilent
        | Op::ArraySet
        | Op::ArrayPush
        | Op::ArrayUnion
        | Op::ArrayIsset
        | Op::ArrayToHash => "array_indexed",
        Op::HashNew
        | Op::HashGet
        | Op::HashGetSilent
        | Op::HashSet
        | Op::HashSetValue
        | Op::HashUnset
        | Op::HashAppend
        | Op::HashUnion
        | Op::HashSpread
        | Op::ArrayHashUnion
        | Op::HashArrayUnion
        | Op::HashLen
        | Op::HashIsset => "hash",
        Op::IterStart
        | Op::IterCurrentKey
        | Op::IterCurrentValue
        | Op::IterCurrentValueRef
        | Op::IterNext
        | Op::IterEnd => "iter",
        Op::ObjectNew
        | Op::DynamicObjectNew
        | Op::PropGet
        | Op::PropSet
        | Op::NullsafePropGet
        | Op::ObjectCloneShallow => "object",
        Op::MethodCall | Op::NullsafeMethodCall | Op::StaticMethodCall => "method",
        Op::InstanceOfDynamic => "instanceof_dynamic",
        Op::Call | Op::LanguageConstructCall | Op::RuntimeCall => "call",
        Op::ClosureNew | Op::ClosureCapture | Op::ClosureCall
        | Op::FirstClassCallableNew
        | Op::CallableDescriptorInvoke => "closure",
        Op::EchoValue | Op::PrintValue | Op::WriteStrStdout => "echo",
        // `@` decides whether a warning reaches stderr at all, so it is audited
        // with the warning it gates rather than as its own capability.
        Op::Warn | Op::ErrorSuppressBegin | Op::ErrorSuppressEnd => "warn",
        Op::ThrowError => "throw_error",
        Op::Acquire | Op::Release | Op::Move | Op::Borrow | Op::Nop | Op::GcCollect => "ownership",
        Op::LoadStaticProperty | Op::StoreStaticProperty | Op::ScopedConstantGet => "object",
        // A function's `static $x` is the same storage as a static property with a different
        // key, but it is a LANGUAGE construct rather than a class member, so it is inventoried
        // beside the other local-variable ops.
        Op::LoadStaticLocal
        | Op::StoreStaticLocal
        | Op::InitStaticLocal
        | Op::StaticLocalUninitialized => "transfer_local",
        Op::TryPushHandler
        | Op::TryPopHandler
        | Op::ThrowException
        | Op::ThrowErrorValue
        | Op::CatchCurrent
        | Op::CatchBind => "exception",
        _ => "other",
    }
}


/// Shared backend metadata for one lowering family.
struct EvidenceGroup {
    backend: &'static str,
}

/// Returns the shared backend record for a supported-group key.
fn evidence_for_group(group: &'static str) -> EvidenceGroup {
    let backend = match group {
        "const"
        | "transfer_local"
        | "transfer_global_load"
        | "scalar_int"
        | "float"
        | "compare"
        | "itof"
        | "cast"
        | "mixed"
        | "string"
        | "array_indexed"
        | "iter"
        | "call"
        | "echo"
        | "warn"
        | "throw_error"
        | "exception"
        | "ownership"
        | "strict" => "codegen_wasm::inst",
        "transfer_refcell" => "codegen_wasm::refcell",
        "hash" => "codegen_wasm::inst_hash",
        "instanceof" | "instanceof_dynamic" => "codegen_wasm::classes",
        "object" => "codegen_wasm::objects",
        "method" => "codegen_wasm::methods",
        "closure" => "codegen_wasm::closures",
        "other" => "",
        unknown => panic!("unknown WASM inventory evidence group {unknown:?}"),
    };
    EvidenceGroup { backend }
}

/// Returns the supported row evidence after exact lowerer/test overrides.
fn supported_evidence_for_group(group: &'static str) -> SupportedEvidence {
    let group = evidence_for_group(group);
    assert!(
        !group.backend.is_empty(),
        "supported opcode is missing an audited evidence group"
    );
    SupportedEvidence {
        backend: group.backend,
        lowerer: "",
        tests: &[],
    }
}
