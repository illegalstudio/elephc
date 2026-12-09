//! Purpose:
//! Regression tests for AST-to-EIR lowering of indexed array expressions.
//!
//! Called from:
//! - `crate::ir_lower::tests`.
//!
//! Key details:
//! - Callable fixtures declare `Closure`, which keeps the descriptor ABI these tests pin; a
//!   declared `callable` keeps the PHP value it receives instead (`PhpType::DeclaredCallable`).
//! - Array access result metadata must come from the lowered array value, not
//!   from syntactic fallback inference that lacks local type facts.

use crate::ir::print_module;

/// Released nested-append property probes are independently acquired or boxed owned results.
#[test]
fn nested_property_append_probe_ownership_on_all_targets() {
    use crate::ir::{Op, ValueDef};
    let source = r#"<?php
class Box { public array $items = [[1]]; }
$box = new Box(); $box->items[0][] = 2; echo $box->items[0][1]; unset($box);
class ObjectBox {
    public ArrayObject $items;
    public function __construct() { $this->items = new ArrayObject([[1]]); }
}
$object = new ObjectBox(); $object->items[0][] = 2;
echo json_encode($object->items[0]); unset($object);
"#;
    for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let module = super::lower_source_at_for_target(source,
            std::path::Path::new("main.php"), std::path::Path::new("."),
            crate::codegen::platform::Target::parse(target).unwrap());
        let main = module.functions.iter().find(|function| function.flags.is_main).unwrap();
        let mut probes = 0;
        for release in main.instructions.iter().filter(|inst| inst.op == Op::Release) {
            let value = main.value(release.operands[0]).unwrap();
            let ValueDef::Instruction { inst, .. } = value.def else { continue; };
            let origin = main.instruction(inst).unwrap();
            if origin.op == Op::PropGet {
                probes += 1;
                assert!(!value.ownership.may_require_release()
                    || matches!(value.php_type.codegen_repr(), crate::types::PhpType::Mixed),
                    "{target}: raw property release without a retained box\n{}", print_module(&module));
            } else if origin.op == Op::Acquire {
                let parent = main.value(origin.operands[0]).unwrap();
                if let ValueDef::Instruction { inst, .. } = parent.def {
                    if main.instruction(inst).unwrap().op == Op::PropGet { probes += 1; }
                }
            }
        }
        assert!(probes > 0, "{target}: expected retained property probes\n{}", print_module(&module));
        crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap();
    }
}

/// A property's array layout must reach inferred forwarding returns and their callers.
#[test]
fn inferred_array_property_forwarding_uses_canonical_storage_on_every_target() {
    use crate::codegen_support::platform::Target;
    use crate::types::PhpType;
    use std::path::Path;

    let source = r#"<?php
class EntrySource {
    private $entries = ['one', 'two'];
    public function values() { return $this->entries; }
}
class NullEntrySource {
    private $entries = null;
    public function __construct() { $this->entries = ['three', 'four']; }
    public function values() { return $this->entries; }
}
function entries(EntrySource $source) { return $source->values(); }
function relay(EntrySource $source) { return entries($source); }
function nullEntries(NullEntrySource $source) { return $source->values(); }
function literalEntries() { return ['independent']; }
function walk(EntrySource $source): void {
    $entries = relay($source);
    foreach ($entries as $value) { echo $value; }
}
walk(new EntrySource());
foreach (nullEntries(new NullEntrySource()) as $value) { echo $value; }
echo count(literalEntries());
"#;
    for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let module = super::lower_source_at_for_target(
            source, Path::new("main.php"), Path::new("."), Target::parse(name).unwrap(),
        );
        for function_name in ["entries", "relay", "nullEntries"] {
            let function = module.functions.iter().find(|function| function.name.eq_ignore_ascii_case(function_name))
                .unwrap_or_else(|| panic!("{name}: missing {function_name}"));
            assert!(matches!(function.return_php_type, PhpType::AssocArray { .. }),
                "{name}: {function_name} has stale return storage {:?}", function.return_php_type);
        }
        for class in ["EntrySource", "NullEntrySource"] {
            assert!(matches!(module.class_infos[class].methods["values"].return_type, PhpType::AssocArray { .. }),
                "{name}: {class} getter must expose its property layout");
        }
        let literal = module.functions.iter().find(|function| function.name.eq_ignore_ascii_case("literalEntries")).unwrap();
        assert_eq!(literal.return_php_type, PhpType::Array(Box::new(PhpType::Str)),
            "{name}: an unrelated literal return must retain its packed storage");
        crate::codegen::generate_user_asm_from_ir(&module, false, false)
            .unwrap_or_else(|error| panic!("{name}: {error:?}"));
    }
}

/// A dynamic callable may widen an object local without making its array property unwritable.
#[test]
fn widened_object_property_array_push_rewrites_through_a_local_on_every_target() {
    let source = r#"<?php
class ValueReferenceHolder { public array $items = [1]; }
function &valueReference(ValueReferenceHolder $holder): array { return $holder->items; }
function &otherValueReference(ValueReferenceHolder $holder): array { return $holder->items; }
function referenceValueCopies(int $choice): void {
    $holder = new ValueReferenceHolder();
    $direct = valueReference($holder);
    $callback = $choice > 0 ? 'valueReference' : 'otherValueReference';
    $dynamic = $callback($holder);
    $firstClass = valueReference(...);
    $first = $firstClass($holder);
    array_push($holder->items, 2);
}
referenceValueCopies($argc);
"#;
    for target in [
        "macos-aarch64",
        "ios-arm64",
        "ios-sim-arm64",
        "linux-aarch64",
        "linux-x86_64",
    ] {
        let module = super::lower_source_at_for_target(
            source,
            std::path::Path::new("main.php"),
            std::path::Path::new("."),
            crate::codegen::platform::Target::parse(target).unwrap(),
        );
        crate::codegen::generate_user_asm_from_ir(&module, false, false)
            .unwrap_or_else(|error| panic!("{target}: {error:?}"));
    }
}

/// Runtime hash promotion keeps the append receiver live across heap-kind classification.
#[test]
fn promoted_array_push_spills_its_receiver_on_every_target() {
    let source = r#"<?php
function appendWhileIterating(array $values): void {
    foreach ($values as &$value) {
        $values[] = $value + 1;
        break;
    }
}
appendWhileIterating([1]);
"#;
    for target in [
        "macos-aarch64",
        "ios-arm64",
        "ios-sim-arm64",
        "linux-aarch64",
        "linux-x86_64",
    ] {
        let module = super::lower_source_at_for_target(
            source,
            std::path::Path::new("main.php"),
            std::path::Path::new("."),
            crate::codegen::platform::Target::parse(target).unwrap(),
        );
        let asm = crate::codegen::generate_user_asm_from_ir(&module, false, false)
            .unwrap_or_else(|error| panic!("{target}: {error:?}"));
        // A boxed receiver is appended through ONE runtime helper, `__rt_mixed_array_append`, which
        // classifies the heap kind (packed or promoted hash) and appends inside its own frame; the
        // inline `__rt_heap_kind` ... `__rt_hash_append` sequence whose receiver spill this test
        // pinned is no longer emitted at the call site.
        let call = if target == "linux-x86_64" { "call" } else { "bl" };
        let start = asm.find("_fn_appendWhileIterating:").unwrap_or_else(|| panic!("{target}: {asm}"));
        let body = &asm[start..];
        let body = &body[..body[1..].find("@fn name=").map_or(body.len(), |end| end + 1)];
        assert!(body.contains(&format!("{call} __rt_mixed_array_append")), "{target}: {body}");
        assert!(!body.contains("__rt_hash_append"), "{target}: {body}");
    }
}

/// Declared array walks select the boxed COW and descriptor path on every supported target.
#[test]
fn declared_array_walks_use_boxed_callback_storage_on_every_target() {
    let source = r#"<?php
function walkDeclared(array $values): void {
    $walked = $values;
    Array_Walk($walked, static function (mixed &$value, mixed $key): void {
        $value = $value;
    });
    $recursive = $values;
    $recursiveCallback = static function (mixed &$value, mixed $key): void {
        $value = $value;
    };
    ARRAY_WALK_RECURSIVE($recursive, $recursiveCallback);
    $single = $values;
    array_walk($single, static function (mixed &$value): void {
        $value = $value;
    });
}
walkDeclared(["outer" => ["leaf" => 1], 2]);
"#;
    for target in [
        "macos-aarch64",
        "ios-arm64",
        "ios-sim-arm64",
        "linux-aarch64",
        "linux-x86_64",
    ] {
        let module = super::lower_source_at_for_target(
            source,
            std::path::Path::new("main.php"),
            std::path::Path::new("."),
            crate::codegen::platform::Target::parse(target).unwrap(),
        );
        let asm = crate::codegen::generate_user_asm_from_ir(&module, false, false)
            .unwrap_or_else(|error| panic!("{target}: {error:?}"));
        // `array_walk()` / `array_walk_recursive()` are AST preludes (`array_walk_prelude`): each
        // call site is a direct call of the helper, which takes the receiver by reference and
        // separates it itself, so the old `__rt_array_cell_ensure_unique` + `__rt_array_walk_boxed`
        // pair is gone from the caller. Two plain walks and one recursive walk remain. Since
        // eee6f63087 an operand held in boxed storage (a local walked by reference) takes the
        // `_dynamic` walker, which dispatches array/object/Traversable at run time.
        let call = if target == "linux-x86_64" { "call" } else { "bl" };
        let label = "_fn_walkDeclared:";
        let start = asm.find(label).unwrap_or_else(|| panic!("{target}: {asm}"));
        let body = &asm[start..];
        let body = &body[..body[1..].find("@fn name=").map_or(body.len(), |end| end + 1)];
        let count = |symbol: &str| {
            let wanted = format!("{call} {symbol}");
            body.lines().filter(|line| line.trim() == wanted).count()
        };
        assert_eq!(count("_fn__u__u_elephc_u_array_u_walk_u_dynamic"), 2, "{target}: {body}");
        assert_eq!(count("_fn__u__u_elephc_u_array_u_walk_u_recursive_u_dynamic"), 1, "{target}: {body}");
    }
}

/// Declared array inputs select column extraction that understands both container layouts.
#[test]
fn declared_array_columns_use_boxed_row_lookup_on_every_target() {
    let source = r#"<?php
function readDeclaredColumn(array $rows, string $key): array {
    return array_column($rows, $key);
}
echo readDeclaredColumn([["id" => 17]], "id")[0];
echo readDeclaredColumn(["row" => ["id" => 23]], "id")[0];
"#;
    for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let module = super::lower_source_at_for_target(
            source, std::path::Path::new("main.php"), std::path::Path::new("."),
            crate::codegen::platform::Target::parse(target).unwrap(),
        );
        let asm = crate::codegen::generate_user_asm_from_ir(&module, false, false)
            .unwrap_or_else(|error| panic!("{target}: {error:?}"));
        assert!(asm.contains("__rt_array_column_boxed"), "{target}");
    }
}

/// Declared array splice results remain boxed arrays at the caller and return boundaries.
#[test]
fn declared_array_splice_results_keep_the_boxed_contract_on_every_target() {
    let source = r#"<?php
function removeDeclaredRange(array &$values, int $offset, int $length): array {
    return array_splice($values, $offset, $length);
}
$values = [["x"], ["y"]];
$removed = removeDeclaredRange($values, 0, 1);
echo $removed[0][0], count($values);
"#;
    for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let module = super::lower_source_at_for_target(
            source, std::path::Path::new("main.php"), std::path::Path::new("."),
            crate::codegen::platform::Target::parse(target).unwrap(),
        );
        let function = module.functions.iter()
            .find(|function| function.name == "removeDeclaredRange").unwrap();
        // The call is routed to the `array_splice_prelude` helper (boxed receiver, not the native
        // dense-slot splice), and the `: array` return boundary still proves the PHP array result.
        assert!(function.instructions.iter().any(|inst| {
            inst.op == crate::ir::Op::RuntimeCall
                && inst.result_php_type.is_php_array()
        }), "{target}: splice must preserve the PHP array result proof");
        assert_eq!(
            user_calls_named(function, &module, crate::array_splice_prelude::ARRAY_SPLICE_GRADUAL_NAME),
            1, "{target}"
        );
    }
}

/// Loop storage boxes physical arrays without erasing the PHP array contract needed by later calls.
#[test]
fn loop_carried_php_arrays_keep_their_checked_contract_on_every_target() {
    let source = r#"<?php
function writeLoopArray(array $array, mixed $key, mixed $value): array {
    $array[$key] = $value;
    return $array;
}
$result = [];
for ($i = 0; $i < 3; $i++) {
    $result = writeLoopArray([], "name", $i);
    $result = writeLoopArray($result, 0, $i);
}
echo $result["name"], ":", $result[0];
"#;
    for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let module = super::lower_source_at_for_target(
            source, std::path::Path::new("main.php"), std::path::Path::new("."),
            crate::codegen::platform::Target::parse(target).unwrap(),
        );
        crate::codegen::generate_user_asm_from_ir(&module, false, false)
            .unwrap_or_else(|error| panic!("{target}: {error:?}"));
    }
}

/// Literal storage follows the boxed nullsafe-chain result instead of guessing scalar metadata.
#[test]
fn nullsafe_literal_results_use_mixed_slots_on_every_target() {
    use crate::ir::Op;
    use crate::types::PhpType;
    let source = r#"<?php
class ArrayProbeLeaf { public function __construct(public string $name) {} }
class ArrayProbeFactory { public function leaf(): ArrayProbeLeaf { return new ArrayProbeLeaf("leaf"); } }
class ArrayProbeHolder { public function __construct(public ?ArrayProbeFactory $factory) {} }
function nullsafeListProbe(?ArrayProbeHolder $holder): array { return [$holder?->factory?->leaf()]; }
function nullsafeMapProbe(?ArrayProbeHolder $holder): array { return ["leaf" => $holder?->factory?->leaf()]; }
echo count(nullsafeListProbe(null)), count(nullsafeMapProbe(null));
"#;
    for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let module = super::lower_source_at_for_target(
            source, std::path::Path::new("main.php"), std::path::Path::new("."),
            crate::codegen::platform::Target::parse(target).unwrap(),
        );
        for name in ["nullsafeListProbe", "nullsafeMapProbe"] {
            let function = module.functions.iter().find(|function| function.name.as_str() == name).unwrap();
            let literal = function.instructions.iter().find(|inst| matches!(inst.op, Op::ArrayNew | Op::HashNew)).unwrap();
            let element = match literal.result_php_type.codegen_repr() {
                PhpType::Array(element) => element,
                PhpType::AssocArray { value, .. } => value,
                other => panic!("{target}: {name}: {other:?}"),
            };
            assert_eq!(element.codegen_repr(), PhpType::Mixed, "{target}: {name}");
        }
        crate::codegen::generate_user_asm_from_ir(&module, false, false)
            .unwrap_or_else(|error| panic!("{target}: {error:?}"));
    }
}

/// Boxed slices retain before conversion and retire their private payload without source writeback.
#[test]
fn boxed_array_slice_owns_normalization_without_mutating_sources_on_every_target() {
    let source = r#"<?php
function sliceBoxedSnapshot(mixed $values): array { return array_slice($values, 1, 2); }
echo count(sliceBoxedSnapshot([1, 2, 3, 4]));
"#;
    for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let module = super::lower_source_at_for_target(
            source, std::path::Path::new("main.php"), std::path::Path::new("."),
            crate::codegen::platform::Target::parse(target).unwrap(),
        );
        let asm = crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap();
        let converted = asm.find("__rt_array_to_mixed").unwrap();
        let unboxed = asm[..converted].rfind("__rt_mixed_unbox").unwrap();
        assert!(asm[unboxed..converted].contains("__rt_incref"), "{target}");
        let sliced = converted + asm[converted..].find("__rt_array_slice_refcounted").unwrap();
        let retired = sliced + asm[sliced..].find("__rt_decref_array").unwrap();
        assert!(converted < sliced && sliced < retired, "{target}");
        let old_writeback = if target == "linux-x86_64" {
            "mov QWORD PTR [r10 + 8], rax"
        } else {
            "str x0, [x10, #8]"
        };
        assert!(!asm[converted..sliced].contains(old_writeback), "{target}");
    }
}

/// Nullable integer lengths inspect the tag and preserve plain length payloads on every ABI.
#[test]
fn slice_and_splice_accept_tagged_nullable_lengths_on_every_target() {
    let source = r#"<?php
function optionalSlice(mixed $items, ?int $length): array { return array_slice($items, 1, $length); }
function optionalSplice(array &$items, ?int $length): array { return array_splice($items, 1, $length); }
$items = [1, 2, 3, 4];
echo count(optionalSlice($items, null));
echo count(optionalSplice($items, -1));
"#;
    for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let module = super::lower_source_at_for_target(
            source, std::path::Path::new("main.php"), std::path::Path::new("."),
            crate::codegen::platform::Target::parse(name).unwrap(),
        );
        for function_name in ["optionalSlice", "optionalSplice"] {
            let function = module.functions.iter().find(|f| f.name == function_name).unwrap();
            assert!(function.params.iter().any(|param| param.php_type.codegen_repr() == crate::types::PhpType::TaggedScalar),
                "{name}: the fixture must retain its two-word nullable ABI");
        }
        let asm = crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap();
        let tag_to_result = if name == "linux-x86_64" { "mov rax, rdx" } else { "mov x0, x1" };
        assert!(asm.contains(tag_to_result), "{name}: presence depends on the tag word");
    }
}

/// Splice separates the outer cell before consuming and mutating its packed payload owner.
#[test]
fn boxed_array_splice_separates_receiver_before_payload_on_every_target() {
    let source = r#"<?php
function spliceBoxed(array &$values): array { return array_splice($values, 1, 2, ["x"]); }
$values = [1, 2, 3, 4];
echo count(spliceBoxed($values));
"#;
    for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let module = super::lower_source_at_for_target(
            source, std::path::Path::new("main.php"), std::path::Path::new("."),
            crate::codegen::platform::Target::parse(target).unwrap(),
        );
        // A by-reference `array` receiver is boxed, so `array_splice` is routed to the key-aware
        // `array_splice_prelude` helper, which takes the receiver as `mixed &$array` and separates
        // and rewrites it itself; the native dense-slot splice (`__rt_array_splice_refcounted`)
        // would drop a boxed hash receiver, so the caller no longer reaches it.
        let function = module.functions.iter().find(|f| f.name == "spliceBoxed").unwrap();
        assert_eq!(
            user_calls_named(function, &module, crate::array_splice_prelude::ARRAY_SPLICE_GRADUAL_NAME),
            1,
            "{target}: {}", crate::ir::print_function(function)
        );
        let asm = crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap();
        let user_start = asm.find("_fn_spliceBoxed:").unwrap();
        let body = &asm[user_start..];
        let body = &body[..body[1..].find("@fn name=").map_or(body.len(), |end| end + 1)];
        assert!(!body.contains("__rt_array_splice_refcounted"), "{target}");
    }
}

/// Declared PHP array sorts normalize both layouts and retain scalar guards on every target.
#[test]
fn boxed_array_sorts_emit_normalization_and_comparison_on_every_target() {
    let source = r#"<?php
function sortBoxed(array &$values): void { sort($values); rsort($values); }
$values = ["last" => 3, 7 => 1, "middle" => 2];
sortBoxed($values);
echo implode(",", $values);
"#;
    for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let module = super::lower_source_at_for_target(
            source, std::path::Path::new("main.php"), std::path::Path::new("."),
            crate::codegen::platform::Target::parse(target).unwrap(),
        );
        let asm = crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap();
        for helper in ["__rt_array_cell_ensure_unique", "__rt_array_to_mixed", "__rt_array_ensure_unique",
            "__rt_mixed_sort_require_scalars", "__rt_sort_mixed"]
        {
            assert!(asm.contains(helper), "{target}: {helper}");
        }
    }
}

/// Boxed prepends retain a prefix before COW and publish a merged payload on every target.
#[test]
fn boxed_array_unshift_emits_owned_prefix_and_merge_on_every_target() {
    let source = r#"<?php
function prependBoxed(array &$values): int { return array_unshift($values, $values, "prefix", 1.25); }
$values = [1, 2];
echo prependBoxed($values), count($values);
"#;
    for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let module = super::lower_source_at_for_target(
            source, std::path::Path::new("main.php"), std::path::Path::new("."),
            crate::codegen::platform::Target::parse(target).unwrap(),
        );
        let asm = crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap();
        let prefix = asm.find("__rt_array_push_refcounted").expect("retained prefix");
        let split = asm.find("__rt_array_cell_ensure_unique").expect("boxed receiver COW");
        let merge = asm.find("__rt_array_merge_boxed").expect("PHP key renumbering");
        assert!(prefix < split && split < merge, "{target}");
        assert!(asm[merge..].contains("__rt_decref_any"), "{target}");
    }
}

/// Concrete string pop/shift transfer the removed slot instead of retaining it through borrowed boxing.
#[test]
fn concrete_array_take_transfers_removed_strings_on_every_target() {
    let source = r#"<?php
function popConcreteString(int $length): mixed {
    $items = [str_repeat('x', $length)];
    return array_pop($items);
}
function shiftConcreteString(int $length): mixed {
    $items = [str_repeat('y', $length)];
    return array_shift($items);
}
echo popConcreteString($argc), shiftConcreteString($argc);
"#;
    for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let module = super::lower_source_at_for_target(
            source, std::path::Path::new("main.php"), std::path::Path::new("."),
            crate::codegen::platform::Target::parse(target).unwrap(),
        );
        let asm = crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap();
        for empty_branch in ["array_pop_empty", "array_shift_empty"] {
            let removed_slot = asm.split(empty_branch).nth(1).unwrap_or_else(|| panic!("{target}: {asm}"));
            assert!(removed_slot.contains("__rt_heap_alloc"), "{target}: {removed_slot}");
            assert!(!removed_slot.contains("__rt_mixed_from_value"), "{target}: {removed_slot}");
        }
    }
}

/// Nullable integer keys use their inline tag for hash reads and probes on every ABI.
#[test]
fn nullable_integer_hash_keys_lower_on_every_target() {
    let source = r#"<?php
function nullableKeyProbe(array $items, ?int $key): bool { return isset($items[$key]); }
function nullableKeyRead(array $items, ?int $key): mixed { return $items[$key]; }
$items = ['' => 9, 0 => 10];
echo nullableKeyProbe($items, $argc > 1 ? null : 0), nullableKeyRead($items, null);
"#;
    for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let module = super::lower_source_at_for_target(
            source, std::path::Path::new("main.php"), std::path::Path::new("."),
            crate::codegen::platform::Target::parse(target).unwrap(),
        );
        let asm = crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap();
        assert!(asm.contains("tagged_hash_key_null"), "{target}");
    }
}

/// Scalar and descriptor writes stamp the post-COW array returned by the shared word helpers.
#[test]
fn indexed_array_word_writes_preserve_semantic_tags_on_every_target() {
    use crate::codegen::platform::Target;
    use std::path::Path;

    let source = r#"<?php
function appendFloatMetadata(float $value): array { $items = []; $items[] = $value; return $items; }
function appendBoolMetadata(bool $value): array { $items = []; $items[] = $value; return $items; }
function appendCallableMetadata(Closure $value): array { $items = []; $items[] = $value; return $items; }
function setFloatMetadata(float $value): array { $items = []; $items[0] = $value; return $items; }
function metadataIdentity(int $value): int { return $value; }
echo count(appendFloatMetadata($argc / 2.0));
echo count(appendBoolMetadata($argc > 0));
echo count(appendCallableMetadata(metadataIdentity(...)));
echo count(setFloatMetadata($argc / 4.0));
"#;
    for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let module = super::lower_source_at_for_target(
            source, Path::new("main.php"), Path::new("."), Target::parse(name).unwrap(),
        );
        let assembly = crate::codegen::generate_user_asm_from_ir(&module, false, false)
            .unwrap_or_else(|error| panic!("{name}: {error:?}"));
        let lines = assembly.lines().collect::<Vec<_>>();
        for (helper, tag) in [
            ("__rt_array_push_int", 2), ("__rt_array_push_int", 3),
            ("__rt_array_push_int", 10), ("__rt_array_set_int", 2),
        ] {
            let stamp = format!("__rt_array_stamp_{tag}");
            assert!(lines.iter().enumerate().any(|(index, line)| {
                line.contains(helper) && lines.iter().skip(index + 1).take(12)
                    .any(|line| line.contains(&stamp))
            }), "{name}: missing tag {tag} after {helper}");
        }
    }
}

/// Generic array spreads use an owned hash boundary instead of raw array operations on boxed cells.
#[test]
fn php_array_literal_spreads_use_typed_hash_boundary_on_every_target() {
    use crate::codegen::platform::Target;
    use std::path::Path;

    let source = r#"<?php
function spreadPhpArray(array $items): array { return [0, ...$items, "tail"]; }
function spreadMixedArray(mixed $items): array { return [...$items]; }
class SpreadPhpArraySource {
    public function none(): array { return []; }
    public function combined(): array { $local = []; return [...$local, ...$this->none()]; }
}
$spread = function(array $items, mixed $tail) { return [...$items, $tail]; };
echo count(spreadPhpArray([$argc]));
echo count(spreadMixedArray(["key" => $argc]));
echo count($spread(["key" => $argc], "last"));
echo count((new SpreadPhpArraySource())->combined());
"#;
    for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let module = super::lower_source_at_for_target(
            source, Path::new("main.php"), Path::new("."), Target::parse(name).unwrap(),
        );
        let ir = print_module(&module);
        assert!(ir.contains("array.unpack_to_hash"), "{name}: {ir}");
        let assembly = crate::codegen::generate_user_asm_from_ir(&module, false, false)
            .unwrap_or_else(|error| panic!("{name}: {error:?}"));
        assert!(assembly.contains("__rt_mixed_clone"), "{name}");
        assert!(assembly.contains("__rt_mixed_cell_promote_to_hash"), "{name}");
        assert!(assembly.contains("__rt_hash_spread"), "{name}");
        assert!(assembly.contains("__rt_decref_mixed"), "{name}");
    }
}

/// Boxed pop and shift publish separated receivers before removal on every supported target.
#[test]
fn php_array_pop_shift_use_boxed_receiver_helpers_on_every_target() {
    use crate::codegen::platform::Target;
    use std::path::Path;

    let source = r#"<?php
function takeArrayEdges(array &$items): void {
    $pop = array_pop(...);
    echo $pop($items), ':', array_shift(array: $items);
}
$items = [1, 2, 3];
takeArrayEdges($items);
"#;
    for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let module = super::lower_source_at_for_target(
            source, Path::new("main.php"), Path::new("."), Target::parse(name).unwrap(),
        );
        let assembly = crate::codegen::generate_user_asm_from_ir(&module, false, false)
            .unwrap_or_else(|error| panic!("{name}: {error:?}"));
        assert!(assembly.matches("__rt_array_cell_ensure_unique").count() >= 2, "{name}");
        assert!(assembly.matches("__rt_array_take_boxed").count() >= 2, "{name}");
    }
}

/// Boxed callback resolution, null identity and descriptor cleanup are emitted for all supported ABIs.
#[test]
fn php_array_map_boxed_callbacks_use_owned_descriptor_envs_on_every_target() {
    use crate::codegen::platform::Target;
    use std::path::Path;

    let source = r#"<?php
function callbacksForMap(string $prefix): array {
    return [function(string $name) use ($prefix): string { return $prefix . $name; }];
}
function mapDynamicCallback(mixed $callback, array $items): array {
    return array_map($callback, $items);
}
$callbacks = callbacksForMap("old");
$callback = $callbacks[0];
echo array_map($callback, ["Ada"])[0];
echo mapDynamicCallback(null, ["key" => "kept"])["key"];
"#;
    for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let module = super::lower_source_at_for_target(
            source, Path::new("main.php"), Path::new("."), Target::parse(name).unwrap(),
        );
        let assembly = crate::codegen::generate_user_asm_from_ir(&module, false, false)
            .unwrap_or_else(|error| panic!("{name}: {error:?}"));
        assert!(assembly.contains("__rt_cleanup_call_operand_descriptor"), "{name}");
        assert!(assembly.contains("__rt_array_map_boxed"), "{name}");
        assert!(assembly.contains("array_map_null_callback"), "{name}");
        assert!(assembly.contains("array_map(): Argument #1 ($callback) must be a valid callback or null"), "{name}");
        // The environment pointer is the stack slot +48 (past the cleanup record); AArch64 now
        // forms it straight from `sp` instead of adding to a copied base register.
        let env = if name == "linux-x86_64" { "lea rdx, [rsp + 48]" } else { "add x2, sp, #48" };
        assert!(assembly.contains(env), "{name}: descriptor environment excludes its cleanup record");
    }
}

/// Rebinding declared arrays keeps boxed storage for later native reads and reference writeback.
#[test]
fn php_array_reassignment_keeps_the_declared_storage_contract() {
    use crate::codegen::platform::Target;
    use crate::ir::Op;
    use crate::types::PhpType;
    use std::path::Path;

    let source = r#"<?php
function replaceArrayValue(array $items): array {
    $items = ["A", "B"];
    return $items;
}
function replaceArrayReference(array &$items): void { $items = ["C", "D"]; }
$items = replaceArrayValue([$argc]);
replaceArrayReference($items);
echo implode(",", $items);
"#;
    for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let module = super::lower_source_at_for_target(
            source, Path::new("main.php"), Path::new("."), Target::parse(name).unwrap(),
        );
        let function = module.functions.iter().find(|function| {
            function.name.as_str() == "replaceArrayReference"
        }).expect("reference function");
        let store = function.instructions.iter().find(|inst| inst.op == Op::StoreRefCell)
            .expect("boxed reference store");
        assert_eq!(store.result_php_type.codegen_repr(), PhpType::Mixed, "{name}");
        assert!(function.instructions.iter().any(|inst| inst.op == Op::MixedBox), "{name}");
        crate::codegen::generate_user_asm_from_ir(&module, false, false)
            .unwrap_or_else(|error| panic!("{name}: {error:?}"));
    }
}

/// Computed unset keys retain concrete string storage and a scoped owner on every supported ABI.
#[test]
fn php_array_unset_computed_string_key_keeps_a_concrete_unwind_root() {
    use crate::codegen::platform::Target;
    use crate::ir::{Immediate, Op};
    use crate::types::PhpType;
    use std::path::Path;

    let source = r#"<?php
function removeComputedArrayOffset(array &$items): void { unset($items[str_repeat("d", 8)]); }
$items = ["dddddddd" => 10];
removeComputedArrayOffset($items);
echo count($items);
"#;
    for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let module = super::lower_source_at_for_target(
            source, Path::new("main.php"), Path::new("."), Target::parse(name).unwrap(),
        );
        let function = module.functions.iter().find(|f| f.name == "removeComputedArrayOffset").unwrap();
        let remove = function.instructions.iter().position(|inst| inst.op == Op::OffsetUnset).unwrap();
        // Other owners (notably the array receiver) can be pushed after the key expression, so
        // select the concrete-string owner that is actually retired after the removal.
        let (push, slot) = function.instructions[..remove].iter().enumerate().rev().find_map(|(index, inst)| {
            let Some(Immediate::LocalSlot(slot)) = inst.immediate else { return None };
            if inst.op != Op::PushCallOperandOwner
                || function.locals[slot.as_raw() as usize].php_type != PhpType::Str
            {
                return None;
            }
            let retired = function.instructions[remove + 1..].iter().any(|after| {
                after.op == Op::PopCallOperandOwner
                    && after.immediate == Some(Immediate::LocalSlot(slot))
            });
            retired.then_some((index, slot))
        }).expect("computed key needs a scoped concrete-string root");
        let pop = function.instructions[remove + 1..].iter().position(|inst| {
            inst.op == Op::PopCallOperandOwner
                && inst.immediate == Some(Immediate::LocalSlot(slot))
        }).map(|index| remove + 1 + index).expect("computed key root must be detached after removal");
        assert!(push < remove && remove < pop, "{name}: guard key across destructor execution");
        assert_eq!(function.locals[slot.as_raw() as usize].php_type, PhpType::Str,
            "{name}: retiring the key must not widen it to Mixed");
        assert!(function.instructions[pop + 1..].iter().any(|inst| {
            inst.op == Op::ReleaseLocalSlot && inst.immediate == Some(Immediate::LocalSlot(slot))
        }), "{name}: normal removal retires the same root");
        crate::codegen::generate_user_asm_from_ir(&module, false, false).unwrap();
    }
}

/// Native declared-array removal reaches installed sparse storage on all supported ABIs.
#[test]
fn php_array_unset_uses_installed_sparse_storage_on_every_target() {
    use crate::codegen::platform::Target;
    use crate::ir::{Effects, Op};
    use std::path::Path;

    let source = r#"<?php
function removeDeclaredArrayOffset(array &$items): void { unset($items[1]); }
$items = [10, 20, 30];
removeDeclaredArrayOffset($items);
echo count($items);
"#;
    for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let module = super::lower_source_at_for_target(
            source, Path::new("main.php"), Path::new("."), Target::parse(name).unwrap(),
        );
        let operations = module.functions.iter().flat_map(|function| &function.instructions)
            .filter(|instruction| instruction.op == Op::OffsetUnset).collect::<Vec<_>>();
        assert_eq!(operations.len(), 1, "{name}");
        assert!(operations[0].effects.contains(Effects::MAY_THROW | Effects::ALLOC_HEAP));
        let assembly = crate::codegen::generate_user_asm_from_ir(&module, false, false)
            .unwrap_or_else(|error| panic!("{name}: {error:?}"));
        let promote = assembly.find("__rt_mixed_cell_promote_to_hash").unwrap();
        let remove = assembly.find("__rt_hash_unset").unwrap();
        assert!(promote < remove, "publish sparse storage before removal on {name}");
    }
}

/// Declared PHP array sources reach boxed map traversal for direct and descriptor callbacks on all ABIs.
#[test]
fn php_array_map_uses_boxed_traversal_on_every_target() {
    use crate::codegen::platform::Target;
    use std::path::Path;

    let source = r#"<?php
function mapPhpArray(array $items, Closure $callback): array { return array_map($callback, $items); }
function directMapPhpArray(array $items): array { return array_map(fn(mixed $value): mixed => $value, $items); }
function labelPhpArrayValue(mixed $value): string { return "v:" . $value; }
echo count(mapPhpArray([$argc], labelPhpArrayValue(...)));
echo count(directMapPhpArray(["key" => $argc]));
"#;
    for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let module = super::lower_source_at_for_target(
            source, Path::new("main.php"), Path::new("."), Target::parse(name).unwrap(),
        );
        let assembly = crate::codegen::generate_user_asm_from_ir(&module, false, false)
            .unwrap_or_else(|error| panic!("{name}: {error:?}"));
        assert!(assembly.matches("__rt_array_map_boxed").count() >= 2, "{name}");
    }
}

/// Counts the user-function calls in `function` whose callee name contains `needle`.
fn user_calls_named(
    function: &crate::ir::Function,
    module: &crate::ir::Module,
    needle: &str,
) -> usize {
    function.instructions.iter().filter(|instruction| {
        instruction.op == crate::ir::Op::Call
            && matches!(&instruction.immediate, Some(crate::ir::Immediate::Data(id))
                if module.data.function_names.get(id.as_raw() as usize).is_some_and(|name| name.contains(needle)))
    }).count()
}

/// Mixed/concrete operand pairs in either order and two boxed sources share the merge ABI on all targets.
#[test]
fn php_array_merge_uses_boxed_result_storage_on_every_target() {
    use crate::codegen::platform::Target;
    use crate::ir::{Immediate, RuntimeCallTarget, RuntimeFnId};
    use std::path::Path;

    let source = r#"<?php
function appendPhpArray(array $items): array { return array_merge($items, ["tail"]); }
function prependPhpArray(array $items): array { return array_merge(["head" => 1], $items); }
function mergePhpArrays(array $left, array $right): array { return array_merge($left, $right); }
echo count(appendPhpArray([$argc]));
echo count(prependPhpArray(["key" => $argc]));
echo count(mergePhpArrays([$argc], ["key" => $argc]));
"#;
    for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let module = super::lower_source_at_for_target(
            source, Path::new("main.php"), Path::new("."), Target::parse(name).unwrap(),
        );
        // Operands declared `array` are boxed packed-or-hash values, and `array_merge` over them
        // is routed to the key-aware `__elephc_array_merge_gradual` helper (`array_merge_prelude`),
        // which renumbers integer keys and keeps string keys; the native slot-copy merge never
        // sees a boxed operand. Each of the three functions makes exactly one helper call.
        let mut helper_calls = 0;
        for function in &module.functions {
            for instruction in &function.instructions {
                assert!(
                    !matches!(instruction.immediate,
                        Some(Immediate::RuntimeCall(RuntimeCallTarget::Function(RuntimeFnId::ArrayMerge)))
                        | Some(Immediate::RuntimeCall(RuntimeCallTarget::ProfiledFunction {
                            target: RuntimeFnId::ArrayMerge, ..
                        }))),
                    "{name}: boxed operands must not reach the native merge"
                );
            }
            if ["appendPhpArray", "prependPhpArray", "mergePhpArrays"].contains(&function.name.as_str()) {
                helper_calls += user_calls_named(function, &module, "__elephc_array_merge_gradual");
            }
        }
        assert_eq!(helper_calls, 3, "{name}");
    }
}

/// Variadic merge descriptors validate their pack and emit exactly two boxed backend operands.
#[test]
fn php_array_merge_callable_unpacks_backend_operands_on_every_target() {
    use crate::codegen::platform::Target;
    use crate::ir::{Immediate, RuntimeCallTarget, RuntimeFnId};
    use std::path::Path;

    let source = r#"<?php
function mergeDescriptor(Closure $callback, array $left, array $right): mixed {
    return $callback($left, $right);
}
$callback = array_merge(...);
echo count(mergeDescriptor($callback, [$argc], ["key" => $argc]));
"#;
    for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let mut module = super::lower_source_at_for_target(
            source, Path::new("main.php"), Path::new("."), Target::parse(name).unwrap(),
        );
        let signature = crate::types::first_class_callable_builtin_sig("array_merge").unwrap();
        let wrapper = crate::ir_lower::lower_array_merge_callable(
            &mut module, "test_merge_wrapper", &signature, false,
        );
        crate::ir::validate_function(&wrapper).unwrap();
        // `array_merge(...)` is variadic in php, so the descriptor wrapper spreads its argument
        // pack into the gradual helper (`__elephc_array_merge_gradual_only_spread`) instead of the
        // old two-operand native merge that refused any other arity.
        assert!(!wrapper.instructions.iter().any(|instruction| matches!(
            instruction.immediate,
            Some(Immediate::RuntimeCall(RuntimeCallTarget::Function(RuntimeFnId::ArrayMerge)))
            | Some(Immediate::RuntimeCall(RuntimeCallTarget::ProfiledFunction {
                target: RuntimeFnId::ArrayMerge, ..
            }))
        )), "{name}");
        assert_eq!(
            user_calls_named(&wrapper, &module, "__elephc_array_merge_gradual_only_spread"), 1,
            "{name}: {}", crate::ir::print_function(&wrapper)
        );
    }
}

/// Runtime key-preservation flags on PHP array declarations use the boxed reversal ABI on all targets.
#[test]
fn php_array_reverse_uses_boxed_result_storage_on_every_target() {
    use crate::codegen::platform::Target;
    use crate::ir::{Immediate, RuntimeCallTarget, RuntimeFnId};
    use crate::types::PhpType;
    use std::path::Path;

    let source = r#"<?php
function reversePhpArray(array $items, bool $preserve): array {
    return array_reverse($items, preserve_keys: $preserve);
}
echo count(reversePhpArray([$argc], $argc > 1));
echo count(reversePhpArray(["key" => $argc], $argc > 1));
"#;
    for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let module = super::lower_source_at_for_target(
            source, Path::new("main.php"), Path::new("."), Target::parse(name).unwrap(),
        );
        let mut calls = 0;
        for function in &module.functions {
            for instruction in &function.instructions {
                if matches!(instruction.immediate,
                    Some(Immediate::RuntimeCall(RuntimeCallTarget::Function(RuntimeFnId::ArrayReverse)))
                    | Some(Immediate::RuntimeCall(RuntimeCallTarget::ProfiledFunction {
                        target: RuntimeFnId::ArrayReverse, ..
                    })))
                {
                    calls += 1;
                    assert_eq!(instruction.result_php_type.codegen_repr(), PhpType::Mixed, "{name}");
                }
            }
        }
        assert!(calls > 0, "{name}");
        let assembly = crate::codegen::generate_user_asm_from_ir(&module, false, false)
            .unwrap_or_else(|error| panic!("{name}: {error:?}"));
        assert!(assembly.contains("__rt_array_reverse_boxed"), "{name}");
    }
}

/// Boxed key sorts publish unique hash payloads before relinking on every supported target.
#[test]
fn boxed_array_key_sorts_keep_cell_types_on_every_target() {
    use crate::codegen::platform::Target;
    use std::path::Path;

    let source = r#"<?php
function orderBoxedKeys(array &$items): void { krsort($items); ksort($items); }
$items = [$argc, 2];
orderBoxedKeys($items);
echo implode(',', array_keys($items));
"#;
    for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let module = super::lower_source_at_for_target(
            source, Path::new("main.php"), Path::new("."), Target::parse(name).unwrap(),
        );
        let assembly = crate::codegen::generate_user_asm_from_ir(&module, false, false)
            .unwrap_or_else(|error| panic!("{name}: {error:?}"));
        assert!(assembly.contains("__rt_hash_ksort"), "{name}");
        assert!(assembly.contains("__rt_hash_krsort"), "{name}");
        assert!(assembly.matches("__rt_mixed_cell_promote_to_hash").count() >= 2, "{name}");
    }
}

/// Static declared-array key sorts write the work cell back, never the boolean call result.
#[test]
fn boxed_static_property_key_sort_writes_back_mixed_cell_on_every_target() {
    use crate::codegen::platform::Target;
    use crate::ir::{Immediate, Op, RuntimeCallTarget, RuntimeFnId};
    use crate::types::PhpType;
    use std::path::Path;

    let source = r#"<?php
class BoxedStaticKeySort {
    public static array $items = ['b' => 2, 'a' => 1];
}
ksort(BoxedStaticKeySort::$items);
echo implode(',', array_keys(BoxedStaticKeySort::$items));
"#;
    for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let module = super::lower_source_at_for_target(
            source, Path::new("main.php"), Path::new("."), Target::parse(name).unwrap(),
        );
        let function = module.functions.iter().find(|function| {
            function.instructions.iter().any(|inst| matches!(inst.immediate,
                Some(Immediate::RuntimeCall(RuntimeCallTarget::Function(RuntimeFnId::Ksort)))
                | Some(Immediate::RuntimeCall(RuntimeCallTarget::ProfiledFunction {
                    target: RuntimeFnId::Ksort, ..
                }))))
        }).expect("main function containing ksort");
        let call_index = function.instructions.iter().position(|inst| matches!(inst.immediate,
            Some(Immediate::RuntimeCall(RuntimeCallTarget::Function(RuntimeFnId::Ksort)))
            | Some(Immediate::RuntimeCall(RuntimeCallTarget::ProfiledFunction {
                target: RuntimeFnId::Ksort, ..
            }))))
            .expect("ksort call");
        let write = function.instructions[call_index + 1..]
            .iter()
            .find(|inst| inst.op == Op::StoreStaticProperty)
            .expect("sorted static property writeback");
        let value = function.value(write.operands[0]).expect("writeback value");
        assert_eq!(
            value.php_type.codegen_repr(),
            PhpType::Mixed,
            "{name}: the sorted array cell, not ksort's bool, must be stored",
        );
        crate::codegen::generate_user_asm_from_ir(&module, false, false)
            .unwrap_or_else(|error| panic!("{name}: {error:?}"));
    }
}

/// Declared PHP array children use writable Mixed temporaries and guarded key sorting on every target.
#[test]
fn boxed_nested_array_key_sorts_use_guarded_writeback_on_every_target() {
    use crate::codegen::platform::Target;
    use crate::ir::{Immediate, Op, RuntimeCallTarget, RuntimeFnId, ValueDef};
    use crate::types::PhpType;
    use std::path::Path;

    let source = r#"<?php
class DeclaredNestedSortTarget {
    public array $rows = [["b" => 2, "a" => 1], 7];
    public static array $shared = ["row" => [1, 2]];
    public function sort(): void { ksort($this->rows[0]); }
}
function reverseDeclaredNestedTarget(array &$items): void { krsort($items["row"]); }
$owner = new DeclaredNestedSortTarget();
$owner->sort();
krsort(DeclaredNestedSortTarget::$shared["row"]);
$items = ["row" => [1, $argc]];
reverseDeclaredNestedTarget($items);
"#;
    for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let module = super::lower_source_at_for_target(
            source, Path::new("main.php"), Path::new("."), Target::parse(name).unwrap(),
        );
        let mut sorts = 0;
        for function in module.functions.iter().chain(&module.class_methods) {
            for (index, inst) in function.instructions.iter().enumerate() {
                if !matches!(inst.immediate, Some(Immediate::RuntimeCall(RuntimeCallTarget::Function(
                    RuntimeFnId::Ksort | RuntimeFnId::Krsort,
                )))) { continue; }
                sorts += 1;
                let receiver = function.value(inst.operands[0]).unwrap();
                assert_eq!(receiver.php_type.codegen_repr(), PhpType::AssocArray {
                    key: Box::new(PhpType::Int),
                    value: Box::new(PhpType::Mixed),
                }, "{name}");
                let ValueDef::Instruction { inst: producer, .. } = receiver.def else { panic!("{name}"); };
                let promotion = &function.instructions[producer.as_raw() as usize];
                assert!(matches!(promotion.immediate,
                    Some(Immediate::RuntimeCall(RuntimeCallTarget::MixedCellPromoteAttachedToHash(_)))
                ), "{name}: sortable children must publish their promoted hash");
                let cell = function.value(promotion.operands[0]).unwrap();
                assert_eq!(cell.php_type.codegen_repr(), PhpType::Mixed, "{name}");
                let ValueDef::Instruction { inst: cell_producer, .. } = cell.def else { panic!("{name}"); };
                let load = &function.instructions[cell_producer.as_raw() as usize];
                assert_eq!(load.op, Op::LoadLocal, "{name}: sortable children need a writable slot");
                assert!(function.instructions[index + 1..].iter().any(|candidate| {
                    candidate.op == Op::ReleaseLocalSlot && candidate.immediate == load.immediate
                }), "{name}: retire the work cell after write-back");
            }
        }
        assert_eq!(sorts, 3, "{name}");
        let assembly = crate::codegen::generate_user_asm_from_ir(&module, false, false)
            .unwrap_or_else(|error| panic!("{name}: {error:?}"));
        assert!(assembly.matches("__rt_mixed_cell_promote_to_hash").count() >= 3, "{name}");
    }
}

/// Shared Mixed children are promoted into their published cell before key sorting on every target.
#[test]
fn shared_mixed_child_key_sorts_skip_unpublishable_second_cow_on_every_target() {
    use crate::codegen::platform::Target;
    use crate::ir::{Immediate, RuntimeCallTarget, RuntimeFnId, ValueDef};
    use std::path::Path;

    let source = r#"<?php
$grid = [["b" => 2, "a" => 1], "sentinel"];
$gridCopy = $grid;
ksort($grid[0]);
ksort($grid[9]);
$matrix = ["left" => [3, 1, 2], "right" => [9, 8, 7]];
krsort($matrix["left"]);
$matrixCopy = $matrix;
krsort($matrix["right"]);
"#;
    for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let module = super::lower_source_at_for_target(
            source, Path::new("main.php"), Path::new("."), Target::parse(name).unwrap(),
        );
        let main = module
            .functions
            .iter()
            .find(|function| function.flags.is_main)
            .expect("main function");
        let mut shared_promotions = 0;
        for call in &main.instructions {
            if !matches!(
                call.immediate,
                Some(Immediate::RuntimeCall(RuntimeCallTarget::Function(
                    RuntimeFnId::Ksort | RuntimeFnId::Krsort,
                )))
            ) {
                continue;
            }
            let receiver = main.value(call.operands[0]).expect("key-sort receiver");
            let ValueDef::Instruction { inst: producer, .. } = receiver.def else {
                continue;
            };
            let promotion = main
                .instruction(producer)
                .expect("key-sort receiver producer");
            if matches!(
                promotion.immediate,
                Some(Immediate::RuntimeCall(
                    RuntimeCallTarget::MixedCellPromoteToHash(_)
                ))
            ) {
                shared_promotions += 1;
            }
        }
        assert!(shared_promotions >= 3, "{name}: expected shared and missing child promotions");
        crate::codegen::generate_user_asm_from_ir(&module, false, false)
            .unwrap_or_else(|error| panic!("{name}: {error:?}"));
    }
}

/// Boxed user sorts use a private working array and an exception finalizer on every target.
#[test]
fn boxed_usort_publishes_private_arrays_on_every_target() {
    use crate::codegen::platform::Target;
    use crate::ir::{Immediate, LocalKind, Op, RuntimeCallTarget, RuntimeFnId, ValueDef};
    use crate::types::PhpType;
    use std::path::Path;

    let source = r#"<?php
class TargetSortBag { public array $items = ['b' => 2, 'a' => 1]; }
function targetBoxedSort(array &$items): void { usort($items, fn(int $a, int $b): int => $a <=> $b); }
function dynamicBoxedSort(Closure $sort, array &$items): void {
    $sort($items, fn(int $a, int $b): int => $a <=> $b);
}
$bag = new TargetSortBag();
$items = [2, 1];
targetBoxedSort($items);
$sort = usort(...);
dynamicBoxedSort($sort, $items);
usort($bag->items, fn(int $a, int $b): int => $b <=> $a);
usort(callback: fn(int $a, int $b): int => $a <=> $b, array: $bag->items);
echo implode(',', $bag->items);
"#;
    for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let module = super::lower_source_at_for_target(
            source, Path::new("main.php"), Path::new("."), Target::parse(name).unwrap(),
        );
        let mut sorts = 0;
        let mut rooted_references = 0;
        for function in &module.functions {
            for inst in &function.instructions {
                if inst.op == Op::LoadPropRefCell {
                    let receiver = inst.operands[0];
                    let ValueDef::Instruction { inst: producer, .. } = function.value(receiver).unwrap().def else {
                        continue;
                    };
                    let producer = &function.instructions[producer.as_raw() as usize];
                    if producer.op == Op::LoadLocal {
                        if let Some(Immediate::LocalSlot(slot)) = producer.immediate {
                            if function.locals[slot.as_raw() as usize].kind == LocalKind::HiddenTemp {
                                rooted_references += 1;
                                assert!(!function.instructions.iter().any(|candidate| {
                                    candidate.op == Op::Release && candidate.operands == [receiver]
                                }), "{name}: the reference capture borrows its rooted object receiver");
                            }
                        }
                    }
                }
                // A boxed sort goes through the `__elephc_zs_sorted` helper (php's own zend_sort
                // order) rather than the native `Usort` runtime call; both end in a private working
                // array that the call publishes back.
                if inst.op == Op::Call && matches!(inst.immediate, Some(Immediate::Data(data))
                    if module.data.function_names.get(data.as_raw() as usize)
                        .is_some_and(|name| name == "__elephc_zs_sorted"))
                {
                    sorts += 1;
                }
                if matches!(inst.immediate,
                    Some(Immediate::RuntimeCall(RuntimeCallTarget::Function(RuntimeFnId::Usort)
                        | RuntimeCallTarget::ProfiledFunction { target: RuntimeFnId::Usort, .. })))
                {
                    sorts += 1;
                    let array = function.value(inst.operands[0]).unwrap();
                    assert_eq!(array.php_type, PhpType::Array(Box::new(PhpType::Mixed)),
                        "{name}: positional and named sorts must consume a dense working array");
                }
            }
        }
        assert!(sorts >= 3, "{name}: both planner forms reach the private-array lowering");
        assert!(rooted_references >= 2, "{name}: both property sorts capture a rooted reference");
        let signature = crate::builtins::registry::first_class_callable_sig("usort").unwrap();
        let wrapper = crate::ir_lower::lower_boxed_usort_callable(
            &mut module.clone(), "boxed_usort_probe", &signature, false,
        );
        crate::ir::validate_function(&wrapper).unwrap();
        assert!(wrapper.instructions.iter().any(|inst| inst.op == Op::TryPushHandler), "{name}");
        assert!(wrapper.instructions.iter().any(|inst| inst.op == Op::CatchBind), "{name}");
        // The boxed wrapper sorts through the zend_sort order helper, like the call sites above.
        let wrapper_sorts = wrapper.instructions.iter().filter(|inst| inst.op == Op::Call
            && matches!(inst.immediate, Some(Immediate::Data(data))
                if module.data.function_names.get(data.as_raw() as usize)
                    .is_some_and(|name| name == "__elephc_zs_sorted"))
        ).count();
        assert_eq!(wrapper_sorts, 1, "{name}");
        let assembly = crate::codegen::generate_user_asm_from_ir(&module, false, false)
            .unwrap_or_else(|error| panic!("{name}: {error:?}"));
        assert!(assembly.contains("__elephc_zs_sorted"), "{name}: the sort goes through the zend_sort helper");
        // Separation of the private working array now lives inside the zend_sort helper, so the
        // call sites no longer reference `__rt_array_ensure_unique` themselves.
        assert!(assembly.contains("usort(): Argument #1 ($array) must be of type array"), "{name}");
    }
}

/// Boxed property push validates and separates its receiver before appending on every target.
#[test]
fn boxed_array_push_properties_publish_separated_cells_on_every_target() {
    use crate::codegen::platform::Target;
    use std::path::Path;

    let source = r#"<?php
class BoxedPushEmitter {
    public array $items = [1];
    public static array $shared = [2];
}
function pushIntoBoxedProperty(BoxedPushEmitter $owner, int $value): void {
    array_push($owner->items, $value);
}
$owner = new BoxedPushEmitter();
array_push($owner->items, $argc);
array_push(BoxedPushEmitter::$shared, $argc);
pushIntoBoxedProperty($owner, $argc);
echo count($owner->items), count(BoxedPushEmitter::$shared);
"#;
    for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let module = super::lower_source_at_for_target(
            source, Path::new("main.php"), Path::new("."), Target::parse(name).unwrap(),
        );
        let assembly = crate::codegen::generate_user_asm_from_ir(&module, false, false)
            .unwrap_or_else(|error| panic!("{name}: {error:?}"));
        assert_eq!(assembly.matches("__rt_array_cell_ensure_unique").count(), 3, "{name}");
        assert_eq!(assembly.matches("__rt_mixed_array_append").count(), 3, "{name}");
    }
}

/// Every target boxes scalar and nested array slots before exposing addresses to boxed ref parameters.
#[test]
fn php_array_reference_elements_use_boxed_parent_slots_on_every_target() {
    use crate::codegen::platform::Target;
    use crate::ir::{IrType, Op, Ownership};
    use crate::types::PhpType;
    use std::path::Path;

    let source = r#"<?php
function mutateNestedPhpArray(array &$items): void { $items["key"] = 7; }
function replaceScalarArraySlot(mixed &$value): void { $value = "updated"; }
$items = [[$argc]];
mutateNestedPhpArray($items[0]);
echo count($items[0]);
$scalars = [$argc];
replaceScalarArraySlot($scalars[0]);
echo $scalars[0];
"#;
    for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let module = super::lower_source_at_for_target(
            source, Path::new("main.php"), Path::new("."), Target::parse(name).unwrap(),
        );
        // Both element arguments reach the callee through the parent's boxed slots. A nested
        // array slot exposes its interior address; a scalar slot is promoted to a managed
        // reference cell first, which is the same guarantee with an owner attached.
        let mut addresses = 0;
        for function in &module.functions {
            for instruction in &function.instructions {
                if matches!(
                    instruction.op,
                    Op::ArrayElemAddr | Op::LoadArrayElemRefCell | Op::LoadArrayElemRefCellExisting
                ) {
                    addresses += 1;
                    assert_eq!(instruction.result_php_type, PhpType::Pointer(None), "{name}");
                    assert_eq!(instruction.result_type, IrType::I64, "{name}");
                    assert_eq!(instruction.result_ownership, Ownership::NonHeap, "{name}");
                    let receiver = function.value(instruction.operands[0]).unwrap();
                    assert_eq!(receiver.php_type.codegen_repr(), PhpType::Array(Box::new(PhpType::Mixed)), "{name}");
                }
            }
        }
        assert!(addresses >= 2, "{name}");
        crate::codegen::generate_user_asm_from_ir(&module, false, false)
            .unwrap_or_else(|error| panic!("{name}: {error:?}"));
    }
}

/// Boxed PHP array value extraction reaches both physical layouts on all supported targets.
#[test]
fn php_array_values_emit_packed_and_hash_paths_for_every_target() {
    use crate::codegen::platform::Target;
    use std::path::Path;

    let source = r#"<?php
function projectPhpArray(array $items): array { return array_values($items); }
echo count(projectPhpArray([$argc])), count(projectPhpArray(["key" => $argc]));
"#;
    for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let module = super::lower_source_at_for_target(
            source, Path::new("main.php"), Path::new("."), Target::parse(name).unwrap(),
        );
        let assembly = crate::codegen::generate_user_asm_from_ir(&module, false, false)
            .unwrap_or_else(|error| panic!("{name}: {error:?}"));
        assert!(assembly.contains("__rt_mixed_unbox"), "{name}");
        // A boxed array (packed or hash) is first detached into an owned hash by
        // `__rt_mixed_to_owned_hash` (lowering of `array_values` in `codegen/lower_inst/arrays.rs`),
        // and the entries are then walked with `__rt_hash_iter_next`; since 10159dd6d6 each one
        // reaches the list through `__rt_ref_marker_from_hash_cell`, so a reference entry keeps
        // its shared cell as php's array_values does.
        assert!(assembly.contains("__rt_mixed_to_owned_hash"), "{name}");
        assert!(assembly.contains("__rt_hash_iter_next"), "{name}");
        assert!(assembly.contains("__rt_ref_marker_from_hash_cell"), "{name}");
    }
}

/// Boxed array property writes separate storage and keep the property's cell borrowed on every ABI.
#[test]
fn php_array_property_mutations_use_borrowed_separated_cells() {
    use crate::codegen::platform::Target;
    use crate::ir::{Op, Ownership};
    use std::path::Path;

    let source = r#"<?php
class PhpArrayWrites {
    public array $items = [1];
    public static array $shared = [2];
    public function write(int $value): void {
        $this->items[] = $value;
        $this->items["key"] = $value;
        self::$shared[] = $value;
        self::$shared["key"] = $value;
    }
}
$owner = new PhpArrayWrites();
$owner->write($argc);
echo count($owner->items), count(PhpArrayWrites::$shared);
"#;
    for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let module = super::lower_source_at_for_target(
            source, Path::new("main.php"), Path::new("."), Target::parse(name).unwrap(),
        );
        let instructions = module.class_methods.iter()
            .filter(|function| function.name == "PhpArrayWrites::write")
            .flat_map(|function| &function.instructions)
            .collect::<Vec<_>>();
        let fetches = instructions.iter().filter(|inst| inst.op == Op::PropGetForWrite)
            .collect::<Vec<_>>();
        assert_eq!(fetches.len(), 2, "{name}");
        assert!(fetches.iter().all(|inst| inst.result_ownership == Ownership::Borrowed), "{name}");
        assert_eq!(instructions.iter().filter(|inst| inst.op == Op::MixedArrayAppend).count(), 2, "{name}");
        assert_eq!(instructions.iter().filter(|inst| inst.op == Op::MixedClone).count(), 2, "{name}");
        // Typed receivers must also reach a supported emitter, including on both iOS targets.
        crate::codegen::generate_user_asm_from_ir(&module, false, false)
            .unwrap_or_else(|error| panic!("{name}: {error:?}"));
    }
}

/// PHP array declarations retain packed-or-hash boxed storage across defaults and call sites.
#[test]
fn php_array_declarations_share_boxed_parameter_property_and_return_storage() {
    use crate::codegen::platform::Target;
    use crate::types::PhpType;
    use std::path::Path;

    let source = r#"<?php
class PhpArrayShape {
    public array $items = [1, 2];
    public static array $shared = [3, 4];
    public function __construct(array $items) { $this->items = $items; }
    public function replace(array $items): array { $this->items = $items; return $this->items; }
}
function keepPhpArray(array $items): array { return $items; }
$owner = new PhpArrayShape([$argc]);
echo count($owner->replace(keepPhpArray(["key" => $argc])));
"#;
    for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let module = super::lower_source_at_for_target(
            source, Path::new("main.php"), Path::new("."), Target::parse(name).unwrap(),
        );
        let class = &module.class_infos["PhpArrayShape"];
        for (_, ty) in class.properties.iter().chain(&class.static_properties) {
            assert!(ty.is_php_array(), "{name}: {ty:?}");
            assert_eq!(ty.codegen_repr(), PhpType::Mixed, "{name}");
        }
        for method in ["__construct", "replace"] {
            assert!(class.methods[method].params[0].1.is_php_array(), "{name}:{method}");
        }
        assert!(class.methods["replace"].return_type.is_php_array(), "{name}");
        let function = module.functions.iter().find(|function| function.name.eq_ignore_ascii_case("keepPhpArray")).unwrap();
        assert!(function.params[0].php_type.is_php_array(), "{name}");
    }
}

/// Class-method inventories use constant-size result construction EIR on all supported targets.
#[test]
fn class_method_inventory_does_not_expand_one_push_per_name() {
    use crate::codegen::platform::Target;
    use crate::ir::{Immediate, Op, RuntimeCallTarget, RuntimeFnId};
    use std::path::Path;

    // A literal COMPILED class keeps the plain `GetClassMethods` runtime call (visibility follows
    // the calling scope at run time), so the constant-size projection is exercised on an
    // interface, which is still answered from the static method list.
    let methods = (0..40).map(|index| format!("public function method{index}(): void;"))
        .collect::<Vec<_>>().join("\n");
    let source = format!("<?php interface CompactMethods {{ {methods} }} echo count(get_class_methods(CompactMethods::class));");
    let expected = (0..40).map(|index| format!("method{index}"))
        .collect::<Vec<_>>().join("\0");
    for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let module = super::lower_source_at_for_target(
            &source, Path::new("main.php"), Path::new("."), Target::parse(name).unwrap(),
        );
        let main = module.functions.iter().find(|function| function.flags.is_main).unwrap();
        assert!(!main.instructions.iter().any(|inst| inst.op == Op::ArrayPush), "{name}");
        assert_eq!(main.instructions.iter().filter(|inst| matches!(
            inst.immediate,
            Some(Immediate::RuntimeCall(RuntimeCallTarget::Function(RuntimeFnId::Explode)))
        )).count(), 1, "{name}");
        assert!(module.data.strings.contains(&expected), "{name}");
    }
}

/// Verifies indexed array access preserves string and float element metadata.
/// The indices are runtime-unknown (`$argc`) so the accesses survive AST-level
/// array-fact propagation, which folds constant-index reads of literal-backed
/// locals before lowering.
#[test]
fn indexed_array_access_uses_array_element_type() {
    let module = super::lower_source(
        r#"<?php
$strings = ["a", "b"];
echo $strings[$argc];
$floats = [1.5, 2.5];
echo $floats[$argc];
"#,
    );
    let text = print_module(&module);
    assert!(
        text.contains(": Str php=string own=maybe_owned = array_get"),
        "missing string array_get metadata in {text}"
    );
    assert!(
        text.contains(": F64 php=float = array_get"),
        "missing float array_get metadata in {text}"
    );
}

/// An array local RE-BOUND to an incompatible type inside an array-representation fixed-point
/// region keeps its old slot at the old representation, and the new value gets a fresh one.
///
/// The ternary makes this statement a conversion-HIDING region, so `lower_region_at_type_fixpoint`
/// runs its speculative discovery pass over it while `$a` is still a convertible `array<int>`
/// candidate. Two things have to come out of that:
///
/// - nothing is canonicalized at the region entry. Canonicalization emits `Op::ArrayToMixed` /
///   `Op::ArrayToHash` against the binding live at region ENTRY, and this region ENDS that
///   binding; a conversion belonging to the fresh slot must not be hoisted onto the old one.
/// - the old slot is not widened. The rebind releases and nulls it through the ordinary overwrite
///   path, and that path widens the slot to whatever type it stores — a whole-frame property, so
///   nulling at `Void` would re-type every load of that slot the body already lowered.
#[test]
fn retype_in_a_conversion_region_rebinds_without_widening_the_old_slot() {
    let module = super::lower_source(
        r#"<?php
$a = [1, $argc];
$a = $argc > 0 ? "s" . $argc : "t";
echo $a;
"#,
    );
    let text = print_module(&module);
    assert!(
        !text.contains("array_to_mixed") && !text.contains("array_to_hash"),
        "the fixed point canonicalized a binding the region re-binds: {text}"
    );
    let main = module.functions.iter().find(|function| function.flags.is_main).unwrap();
    let retired = main.instructions.iter().find(|inst| inst.op == crate::ir::Op::ReleaseLocalSlot)
        .expect("rebinding must retire the old array owner atomically");
    let Some(crate::ir::Immediate::LocalSlot(slot)) = retired.immediate else {
        panic!("the retirement must identify the abandoned local slot");
    };
    let local = main.locals.iter().find(|local| local.id == slot).unwrap();
    assert_eq!(local.php_type, crate::types::PhpType::Array(Box::new(crate::types::PhpType::Int)),
        "the abandoned slot lost its concrete array<int> storage type: {text}");
    assert!(!main.instructions.iter().any(|inst| {
        inst.op == crate::ir::Op::StoreLocal
            && inst.immediate == Some(crate::ir::Immediate::LocalSlot(slot))
            && main.value(inst.operands[0]).unwrap().php_type == crate::types::PhpType::Str
    }), "the re-bound string was stored through the old slot instead of a fresh one: {text}");
}

/// A local the checker marked as branch-divergently assigned gets a boxed `mixed` slot before its
/// FIRST store and keeps it through the array-representation fixed point.
///
/// The `if` here is a conversion-hiding region (`$b[0] = "x"` promotes `$b` to `array<mixed>`), so
/// `lower_region_at_type_fixpoint` lowers the whole statement SPECULATIVELY, reads the discovered
/// conversions, rolls everything back and lowers it again. `$a`'s first store — and therefore the
/// `declare_local(.., Mixed)` that precedes it — happens inside that region, so this is the shape
/// that pins the marked slot's stability under the pass:
///
/// - the marked name is never a canonicalization CANDIDATE: `convertible_array_locals` only picks
///   names whose `local_types` entry is an `Array(_)`, and a marked name's is `Mixed` from its
///   first store onwards, so no `Op::ArrayToMixed`/`Op::ArrayToHash` is ever hoisted onto it;
/// - the rollback (`LoweringContext::restore`) puts back `local_slots`, `local_types` and the whole
///   function, so the discarded pass leaves no slot behind and the real pass re-declares the same
///   `Mixed` one from the same recorded span;
/// - and no later store can narrow it: `widened_local_storage_type` answers `Mixed` for every
///   `(Mixed, other)` pair, so the `int` arm's store widens nothing.
///
/// Both arms therefore read slot 2 as `mixed`, which is what makes the two dynamic outcomes share
/// one binding.
#[test]
fn mixed_storage_local_keeps_its_boxed_slot_through_the_fixed_point() {
    let module = super::lower_source(
        r#"<?php
$b = [1, $argc];
if ($argc > 1) { $a = 0; $b[0] = "x"; } else { $a = "ciao"; }
echo $a, "|", $b[0];
"#,
    );
    let main = module.functions.iter().find(|function| function.flags.is_main).unwrap();
    let text = crate::ir::print_function(main);
    assert_eq!(
        text.matches("php=mixed own=maybe_owned = load_local slot[2]")
            .count(),
        2,
        "both arms must read the marked local out of one boxed slot: {text}"
    );
    assert!(
        !text.contains("php=int = load_local slot[2]")
            && !text.contains("php=string own=maybe_owned = load_local slot[2]"),
        "the marked local's slot was narrowed to a concrete representation: {text}"
    );
    assert_eq!(
        text.matches("array_to_mixed").count(),
        1,
        "exactly one conversion belongs here — `$b`'s, hoisted to the region entry; a second one \
         would mean the marked local was canonicalized as if it were a convertible array: {text}"
    );
}

/// Cross-layout array unions retire owned literal operands after the borrowing runtime call.
#[test]
fn cross_layout_array_unions_release_owned_sources_on_every_target() {
    use crate::ir::{Op, Ownership};

    let source = r#"<?php
$promoted = [1, 2];
foreach ($promoted as &$value) {
}
unset($value);
$hashLeft = $promoted + [9, 9, 3];
$arrayLeft = [7, 8, 9] + $promoted;
echo count($hashLeft), count($arrayLeft);
"#;
    for target in [
        "macos-aarch64",
        "ios-arm64",
        "ios-sim-arm64",
        "linux-aarch64",
        "linux-x86_64",
    ] {
        let module = super::lower_source_at_for_target(
            source,
            std::path::Path::new("main.php"),
            std::path::Path::new("."),
            crate::codegen::platform::Target::parse(target).unwrap(),
        );
        let main = module
            .functions
            .iter()
            .find(|function| function.flags.is_main)
            .expect("main function");
        for op in [Op::HashArrayUnion, Op::ArrayHashUnion] {
            let (index, union) = main
                .instructions
                .iter()
                .enumerate()
                .find(|(_, instruction)| instruction.op == op)
                .unwrap_or_else(|| panic!("{target}: missing {op:?}"));
            let result = union.result.expect("union result");
            assert_eq!(main.value(result).unwrap().ownership, Ownership::Owned, "{target}: {op:?}");
            let temporary = match op {
                Op::HashArrayUnion => union.operands[1],
                Op::ArrayHashUnion => union.operands[0],
                _ => unreachable!(),
            };
            assert_eq!(main.value(temporary).unwrap().ownership, Ownership::Owned, "{target}: {op:?}");
            // An optimization pass can leave a `Nop` in place of an instruction it removed, so
            // the release is the next instruction that still does something.
            let release = main.instructions[index + 1..]
                .iter()
                .find(|instruction| instruction.op != Op::Nop)
                .unwrap_or_else(|| panic!("{target}: {op:?} has no following instruction"));
            assert_eq!(release.op, Op::Release, "{target}: {op:?}");
            assert_eq!(release.operands, [temporary], "{target}: {op:?}");
        }
        crate::codegen::generate_user_asm_from_ir(&module, false, false)
            .unwrap_or_else(|error| panic!("{target}: {error:?}"));
    }
}

/// Rebinding an element that already holds a reference writes the hash entry in place.
///
/// PHP replaces the element binding instead of writing through its old cell, so lowering must
/// promote the source local and emit the entry-set runtime call, never a remove-and-reinsert.
#[test]
fn array_element_reference_rebinding_binds_the_entry_in_place() {
    use crate::ir::{Immediate, Op, RuntimeCallTarget};
    let source = r#"<?php
$x = 1;
$y = 2;
$a = [&$y];
$a[0] = &$x;
"#;
    for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let module = super::lower_source_at_for_target(
            source,
            std::path::Path::new("main.php"),
            std::path::Path::new("."),
            crate::codegen::platform::Target::parse(target).unwrap(),
        );
        let main = module.functions.iter().find(|function| function.flags.is_main).expect("main");
        assert!(
            main.instructions.iter().any(|inst| inst.op == Op::LoadLocalRefCellPtr),
            "{target}: missing managed source cell load\n{}",
            print_module(&module)
        );
        assert!(
            main.instructions.iter().any(|inst| inst.op == Op::RuntimeCall
                && inst.immediate
                    == Some(Immediate::RuntimeCall(RuntimeCallTarget::HashEntrySetReference))),
            "{target}: missing in-place entry bind\n{}",
            print_module(&module)
        );
        assert!(
            !main.instructions.iter().any(|inst| inst.op == Op::HashUnset),
            "{target}: rebinding must not remove the key\n{}",
            print_module(&module)
        );
    }
}

/// A spread of a copied reference-entry hash reads its values as the variadic's scalar.
///
/// The copy holds boxed entries while the variadic is `int ...`, so lowering asks
/// `array_values()` for an `array<int>` and every target's backend converts each boxed entry
/// through `__rt_mixed_cast_int` instead of copying the cell address.
#[test]
fn reference_entry_hash_spread_converts_boxed_values_on_every_target() {
    use crate::ir::{Immediate, Op, RuntimeCallTarget, RuntimeFnId};
    use crate::types::PhpType;
    let source = r#"<?php
function typed(int ...$values) { return count($values); }
$x = 5;
$b = [2 => 30, 0 => 10, 1 => 20];
$b[0] =& $x;
$c = $b;
echo typed(...$c);
"#;
    for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let module = super::lower_source_at_for_target(
            source,
            std::path::Path::new("main.php"),
            std::path::Path::new("."),
            crate::codegen::platform::Target::parse(target).unwrap(),
        );
        let main = module.functions.iter().find(|function| function.flags.is_main).expect("main");
        let converted = main.instructions.iter().any(|inst| {
            inst.op == Op::RuntimeCall
                && inst.immediate
                    == Some(Immediate::RuntimeCall(RuntimeCallTarget::Function(RuntimeFnId::ArrayValues)))
                && inst.result_php_type == PhpType::Array(Box::new(PhpType::Int))
        });
        assert!(converted, "{target}: missing int values copy\n{}", print_module(&module));
        let asm = crate::codegen::generate_user_asm_from_ir(&module, false, false)
            .unwrap_or_else(|error| panic!("{target}: {error:?}"));
        assert!(asm.contains("avals_assoc_boxed_entry"), "{target}: no tag-aware append");
        assert!(asm.contains("__rt_mixed_cast_int"), "{target}: no int conversion");
    }
}
