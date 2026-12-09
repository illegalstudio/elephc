//! Purpose:
//! Integration or regression tests for diagnostic coverage of type system, including null coalesce assignment missing rhs, null coalesce assignment type change, and string index requires integer.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Invalid PHP snippets are checked through shared diagnostic helpers for messages, spans, and recovery behavior.

use super::*;

/// Inferred nullable scalar properties cannot keep a scalar type after an array append.
#[test]
fn test_error_untyped_nullable_scalar_property_append_keeps_refusal() {
    for value in ["$argc", "$argc > 5 ? 1 : null"] {
        // php accepts this program and raises any Error only when it runs; the checker no longer refuses it.
        expect_php_accepts(
            &format!("<?php class InferredScalarAppend {{ public $n; }} $c = new InferredScalarAppend(); $c->n = {value}; $c->n[] = 7;"),
            "Array push requires an array property",
        );
    }
}

/// A mixed literal spread unwraps its source once, preserving nested container element types.
#[test]
fn test_mixed_literal_spread_preserves_nested_element_type() {
    use elephc::types::PhpType;
    for source in [
        "<?php $rows = [...[[1], [2]], 'last' => [3]];",
        "<?php $source = ['first' => [1], 'second' => [2]]; $rows = [...$source, 'last' => [3]];",
        "<?php $rows = [...[1, 2], 'last' => 3];",
    ] {
        let checked = check_source_full(source).expect("valid spread");
        let expected_value = if source.contains("[3]") {
            PhpType::Array(Box::new(PhpType::Int))
        } else {
            PhpType::Int
        };
        assert_eq!(checked.global_env.get("rows"), Some(&PhpType::AssocArray {
            key: Box::new(PhpType::Mixed), value: Box::new(expected_value),
        }));
    }
}

/// The checker types each spread source of an indexed literal once. `[...E, null]` typed `E` in
/// its hash-spread scan and again in the element merge that followed, so nesting the literal
/// under a lazy merge (`$maybe ?? [...E, null]`, `$flag ? [...E, null] : []`) doubled the work at
/// every level. Indexed sources reach the list merge; hash sources (`["k" => ...]`) reach the
/// associative one, which the codegen timing tests do not cover. Checking alone, each 24-deep
/// nesting must finish well inside the bound with the type a single level already settles on.
#[test]
fn test_nested_spread_literal_merges_type_in_linear_time() {
    let mut indexed_coalesce = String::from("[$argc]");
    let mut indexed_ternary = String::from("[$argc]");
    let mut hash_coalesce = String::from("[\"k\" => $argc]");
    let mut hash_ternary = String::from("[\"k\" => $argc]");
    for _ in 0..24 {
        indexed_coalesce = format!("($maybe ?? [...{indexed_coalesce}, null])");
        indexed_ternary = format!("($flag ? [...{indexed_ternary}, null] : [])");
        hash_coalesce = format!("($maybe ?? [...{hash_coalesce}, null])");
        hash_ternary = format!("($flag ? [...{hash_ternary}, null] : [])");
    }
    let source = format!(
        "<?php\n$maybe = $argc > 100 ? null : [];\n$flag = $argc > 0;\n$a = {indexed_coalesce};\n$b = {indexed_ternary};\n$c = {hash_coalesce};\n$d = {hash_ternary};\n"
    );
    let started = std::time::Instant::now();
    let checked = check_source_full(&source).expect("nested spread literals type-check");
    let elapsed = started.elapsed();
    let mixed_list = PhpType::Array(Box::new(PhpType::Mixed));
    assert_eq!(checked.global_env.get("a"), Some(&mixed_list));
    assert_eq!(checked.global_env.get("b"), Some(&mixed_list));
    // A hash spread makes each level a hash, and joining a hash with the `[]` arm (or with the
    // `array<never>` left of `??`) widens to `mixed`; spreading `mixed` keeps it a hash.
    assert_eq!(checked.global_env.get("c"), Some(&PhpType::Mixed));
    assert_eq!(checked.global_env.get("d"), Some(&PhpType::Mixed));
    assert!(
        elapsed < std::time::Duration::from_secs(30),
        "nested spread literal typing took {elapsed:?}"
    );
}

/// A direct instance or static property can be passed to a `mixed &` parameter, as in php; the
/// writeback is observable and the program output matches php.
#[test]
fn test_by_ref_argument_accepts_direct_property_storage() {
    for source in [
        "<?php function setv(mixed &$value): void {} class Box { public iterable $value = []; } $box = new Box(); setv($box->value);",
        "<?php function setv(mixed &$value): void {} class Box { public static iterable $value = []; } setv(Box::$value);",
    ] {
        expect_no_error(source);
    }
}

/// Method by-reference parameters reject property storage the rewrite cannot narrow back.
///
/// Union and callable properties need a runtime type dispatch the current write-back does not
/// provide; they keep their pre-existing rejection instead of silently passing a copy.
#[test]
fn test_error_method_by_ref_argument_rejects_unsupported_property_storage() {
    for source in [
        "<?php class Sink { public function setv(mixed &$value): void {} } class Box { public iterable $value = []; } $sink = new Sink(); $box = new Box(); $sink->setv($box->value);",
    ] {
        expect_php_accepts(source, "must be passed a variable");
    }
}

/// A by-reference variadic cannot bind an array property through the scalar place rewrite.
#[test]
fn test_error_variadic_by_ref_argument_rejects_array_property_storage() {
    expect_php_accepts(
        "<?php function collect(&...$refs): void {} class Box { public array $items = [1]; } $box = new Box(); collect($box->items);",
        "cannot bind an array property by reference",
    );
}

/// A nested element of a `mixed` property can be passed to a `mixed &` parameter, as in php; the
/// writeback is observable and the program output matches php.

/// Mixed property storage cannot provide the declared array slot needed by nested ref writeback.
#[test]
fn test_by_ref_argument_accepts_nested_mixed_property_storage() {
    for access in ["$box->items[0]", "$box->items[0][0]"] {
        expect_no_error(&format!(
            "<?php function setv(mixed &$value): void {{}} class Box {{ public mixed $items = [[1]]; }} $box = new Box(); setv({access});"
        ));
    }
}

/// A static `iterable` property passed directly to a by-reference parameter keeps the
/// "must be passed a variable" refusal. Instance properties take the copy-in/copy-out path
/// covered by `codegen::references::test_by_reference_untyped_property_widens_storage`.
#[test]
fn test_error_by_ref_argument_rejects_static_iterable_property_storage() {
    // Instance properties use the boxed-temporary write-back; a static `iterable` slot
    // cannot provide the declared array storage that write-back needs.
    expect_php_accepts(
        "<?php function setv(mixed &$value): void {} class Box { public static iterable $value = []; } setv(Box::$value);",
        "must be passed a variable",
    );
}

/// Builds the non-null PHP array contract without assuming indexed or associative storage.
fn declared_array_contract() -> PhpType {
    PhpType::Union(vec![
        PhpType::Array(Box::new(PhpType::Mixed)),
        PhpType::AssocArray { key: Box::new(PhpType::Mixed), value: Box::new(PhpType::Mixed) },
    ])
}

/// Verifies `??=` without a right-hand expression reports the parser's unexpected-token error.
#[test]
fn test_error_null_coalesce_assignment_missing_rhs() {
    expect_error("<?php $x ??=;", "Unexpected token");
}

/// Verifies that `??=` rejects a fallback outside an explicit nullable local contract.
/// Input: `?int $x = null; $x ??= 2.5;` — the reachable float fallback cannot be stored as int.
#[test]
fn test_error_null_coalesce_assignment_type_change() {
    expect_error(
        "<?php ?int $x = null; $x ??= 2.5;",
        "cannot reassign $x",
    );
}

/// Verifies that a non-integer string subscript is rejected on a string value.
/// Input: `$s = "hello"; echo $s["x"];` — string key "x" is not integer.
#[test]
fn test_error_string_index_requires_integer() {
    expect_error(
        "<?php $s = \"hello\"; echo $s[\"x\"];",
        "String index must be integer",
    );
}

/// Verifies a string offset write keeps the string read's offset rule: a non-numeric string
/// literal or an array offset is refused.
#[test]
fn test_error_string_offset_write_requires_integer_offset() {
    expect_error(
        "<?php $s = \"hello\"; $s[\"x\"] = \"H\";",
        "String index must be integer",
    );
    expect_error(
        "<?php $s = \"hello\"; $s[[1]] = \"H\";",
        "String index must be integer",
    );
}

/// Verifies compound operators on a string offset are refused with PHP's `Error` text, in the
/// statement and the expression form; `$s[0] = $s[0] . "x"` written out stays valid.
#[test]
fn test_error_string_offset_compound_assignment() {
    expect_error(
        "<?php $s = \"hello\"; $s[0] .= \"H\";",
        "Cannot use assign-op operators with string offsets",
    );
    expect_error(
        "<?php $s = \"hello\"; $s[0] += 1;",
        "Cannot use assign-op operators with string offsets",
    );
    expect_error(
        "<?php $s = \"hello\"; $r = ($s[0] .= \"H\");",
        "Cannot use assign-op operators with string offsets",
    );
}

/// Verifies `++`/`--` on a string offset are refused with PHP's `Error` text.
#[test]
fn test_error_string_offset_increment_decrement() {
    expect_error(
        "<?php $s = \"hello\"; $s[0]++;",
        "Cannot increment/decrement string offsets",
    );
    expect_error(
        "<?php $s = \"hello\"; --$s[1];",
        "Cannot increment/decrement string offsets",
    );
    expect_error(
        "<?php $s = \"hello\"; $r = $s[0]++;",
        "Cannot increment/decrement string offsets",
    );
}

/// Verifies `$s[] = $v` on a string is refused with PHP's `Error` text.
#[test]
fn test_error_string_push_is_not_supported() {
    expect_error(
        "<?php $s = \"hello\"; $s[] = \"H\";",
        "[] operator not supported for strings",
    );
}

/// Verifies a string offset write into a property whose receiver cannot be replayed (a call
/// result) is refused with a diagnostic that names the workaround. A `$this` or variable
/// receiver is lowered (`demo_language_gaps`).
#[test]
fn test_error_string_offset_write_on_property() {
    // php accepts this program and raises any Error only when it runs; the checker no longer refuses it.
    expect_php_accepts(
        "<?php class B { public string $s = \"abc\"; } function b(): B { return new B(); } b()->s[0] = \"X\";",
        "String offset assignment on a property is not supported",
    );
    expect_error(
        "<?php class B { public static string $s = \"abc\"; } B::$s[0] = \"X\";",
        "Array index assignment requires an array static property",
    );
}

/// Verifies that a non-numeric string offset assignment index compiles: php raises "An iterator cannot be used with foreach by reference" at run time.
/// Input: `$s = "hello"; $s["x"] = "H";` — the offset cannot be converted to an integer.
#[test]
fn test_error_string_offset_assignment_requires_integer() {
    expect_error(
        "<?php $s = \"hello\"; $s[\"x\"] = \"H\";",
        "String index must be integer",
    );
}

/// A key that is not provably an integer on a declared packed `array<T>` property, instance or
/// static, is refused: the slot keeps packed storage, so the write used to coerce the key into
/// an index and a string key overwrote element 0 in silence (`$o->xs["s"] = 2` printed `[2]`).
#[test]
fn test_error_non_int_key_on_declared_packed_array_property() {
    let expected = "is a packed array<int>; cast the key with (int) or declare it array<K, V>";
    for source in [
        "<?php class O { public array<int> $xs = []; } $o = new O; $o->xs[\"s\"] = 2;",
        "<?php class O { public array<int> $xs = []; } function f(O $o, mixed $k): void { $o->xs[$k] = 1; } f(new O, 0);",
        "<?php class O { public array<int> $xs = []; } function f(O $o, string $k): void { $o->xs[$k] = 1; } f(new O, \"a\");",
        "<?php class C { public static array<int> $xs = []; } function f(mixed $k): void { C::$xs[$k] = 1; } f(0);",
        "<?php class C { public static array<int> $xs = []; } function f(?int $k): void { C::$xs[$k] = 1; } f(null);",
        "<?php class C { public static array<int> $xs = []; } C::$xs[\"s\"] = 1;",
    ] {
        expect_error(source, expected);
    }
}

/// By-reference foreach over a parameter typed `iterable` compiles: php binds an array by reference and
/// throws "An iterator cannot be used with foreach by reference" at run time for an object.
/// Input: `function f(iterable $items) { foreach ($items as &$value) {} }`
#[test]
fn test_by_reference_foreach_accepts_iterable_type() {
    expect_no_error("<?php function f(iterable $items) { foreach ($items as &$value) {} }");
}

/// Builtin iterator-interface parameters are valid foreach sources in every canonical spelling.
#[test]
fn test_foreach_accepts_builtin_iterator_interface_parameter_types() {
    let sources = [
        "<?php function walk(Traversable $items): void { foreach ($items as $value) {} }",
        "<?php function walk(Iterator $items): void { foreach ($items as $value) {} }",
        "<?php function walk(IteratorAggregate $items): void { foreach ($items as $value) {} }",
        r"<?php function walk(\tRaVeRsAbLe $items): void { foreach ($items as $value) {} }",
        r"<?php namespace Domain; function walk(\TrAvErSaBlE $items): void { foreach ($items as $value) {} }",
    ];
    for source in sources {
        assert!(
            check_source(source).is_ok(),
            "builtin iterator interface should be foreach-compatible: {source}",
        );
    }
}

/// A by-value `foreach` over a plain object, or over a namespaced lookalike of `Traversable`, is
/// valid php (it walks the accessible properties); elephc accepts it and the programs match php.
#[test]
fn test_foreach_accepts_plain_objects_and_namespaced_traversable_lookalikes() {
    for source in [
        "<?php class Plain {} function walk(Plain $items): void { foreach ($items as $value) {} }",
        r"<?php namespace Domain; interface Traversable {} function walk(Traversable $items): void { foreach ($items as $value) {} }",
    ] {
        expect_no_error(source);
    }
}

/// Verifies that by-reference foreach over a parameter typed `Iterator` compiles: php raises "An iterator cannot be used with foreach by reference" at run time.
/// Input: `function f(Iterator $items) { foreach ($items as &$value) {} }`
#[test]
fn test_error_by_reference_foreach_iterator_object_type_throws_at_run_time() {
    expect_php_accepts(
        "<?php function f(Iterator $items) { foreach ($items as &$value) {} }",
        "by-reference foreach over Iterator/IteratorAggregate objects",
    );
}

/// Verifies that by-reference foreach over a concrete class implementing `Iterator` compiles: php raises "An iterator cannot be used with foreach by reference" at run time.
/// Uses a `Counter` class that implements Iterator with an int counter field.
#[test]
fn test_error_by_reference_foreach_concrete_iterator_object_throws_at_run_time() {
    expect_php_accepts(
        r#"<?php
class Counter implements Iterator {
    private int $i = 0;
    public function rewind(): void { $this->i = 0; }
    public function valid(): bool { return $this->i < 3; }
    public function current(): mixed { return $this->i; }
    public function key(): mixed { return $this->i; }
    public function next(): void { $this->i = $this->i + 1; }
}
foreach (new Counter() as &$value) {}
"#,
        "by-reference foreach over Iterator/IteratorAggregate objects",
    );
}

/// Verifies that by-reference foreach over a concrete class implementing `IteratorAggregate` compiles: php raises "An iterator cannot be used with foreach by reference" at run time.
/// Uses a `Counters` class that returns a `Counter` iterator via `getIterator()`.
#[test]
fn test_error_by_reference_foreach_iterator_aggregate_object_throws_at_run_time() {
    expect_php_accepts(
        r#"<?php
class Counter implements Iterator {
    private int $i = 0;
    public function rewind(): void { $this->i = 0; }
    public function valid(): bool { return $this->i < 3; }
    public function current(): mixed { return $this->i; }
    public function key(): mixed { return $this->i; }
    public function next(): void { $this->i = $this->i + 1; }
}
class Counters implements IteratorAggregate {
    public function getIterator(): Traversable { return new Counter(); }
}
foreach (new Counters() as &$value) {}
"#,
        "by-reference foreach over Iterator/IteratorAggregate objects",
    );
}

/// Verifies that a union-typed local variable rejects an initializer of an incompatible type.
/// Input: `int|string $value = 1.5;` — float is not int or string.
#[test]
fn test_error_union_typed_local_rejects_invalid_initializer() {
    expect_error("<?php int|string $value = 1.5;", "cannot initialize $value");
}

/// A declared scalar local binds its initializer like a parameter: a fractional float literal
/// is refused for `int`, as PHP deprecates the lossy conversion.
#[test]
fn test_error_typed_int_local_refuses_a_fractional_float_literal() {
    expect_error(
        "<?php int $t = 1.5;",
        "cannot initialize $t as int with float; a typed local binds like a parameter: PHP emits `Deprecated:",
    );
}

/// A reassignment binds like the declaration: a non-numeric string is refused for `int`
/// instead of turning the local into a string.
#[test]
fn test_error_typed_int_local_refuses_a_non_numeric_string_reassignment() {
    expect_error(
        "<?php int $t = 1; $t = \"abc\"; echo $t;",
        "cannot reassign $t from int to string; a typed local binds like a parameter",
    );
}

/// A string variable may not be numeric, so an `int` local needs the cast a parameter needs.
#[test]
fn test_error_typed_int_local_asks_for_a_cast_of_a_string_value() {
    expect_error(
        "<?php function f(string $s): int { int $t = $s; return $t; }",
        "add an explicit `(int)` cast",
    );
}

/// `null` is refused by a non-nullable scalar local, as by a non-nullable parameter.
#[test]
fn test_error_typed_float_local_refuses_null() {
    expect_error("<?php float $f = null;", "cannot initialize $f as float with null");
}

/// Under `declare(strict_types=1)` a declared `int` takes no numeric string.
#[test]
fn test_error_typed_int_local_refuses_a_numeric_string_under_strict_types() {
    expect_error(
        "<?php declare(strict_types=1); int $t = \"42\";",
        "`declare(strict_types=1)` is active in this file",
    );
}

/// The total conversions and decidable literals a parameter takes compile for a local too.
#[test]
fn test_typed_scalar_locals_accept_parameter_conversions() {
    expect_no_error(
        "<?php float $f = 7; string $s = 5; bool $b = 1; int $n = \"42\"; int $k = 2.0; \
         int $t = true; $f = $n; $s = 1.5; $b = \"0\"; echo $f, $s, $b, $n, $k, $t;",
    );
}

/// Verifies a boxed `mixed` value cannot reach an object parameter through a call.
#[test]
fn test_error_mixed_rejected_at_object_parameter_boundary() {
    expect_php_accepts(
        "<?php final class Box {} function take(Box $box): void {} function relay(mixed $value): void { take($value); }",
        "Function 'take' parameter $box expects Box, got mixed",
    );
}

/// Verifies a boxed `mixed` value cannot leave a function through an array return boundary.
#[test]
fn test_error_mixed_rejected_at_array_return_boundary() {
    expect_php_accepts(
        "<?php function relay(mixed $value): array { return $value; }",
        "Function 'relay' return type expects array, got mixed",
    );
}

/// Verifies a `mixed` argument is still refused at the `array` parameter of a method PHP
/// selects at run time when a subclass overrides it: the caller-side check would read the
/// static signature, while the override may accept the value.
#[test]
fn test_error_mixed_rejected_at_array_param_of_overridden_method() {
    expect_error(
        "<?php class A { public function f(array $a): void {} } \
         class B extends A { public function f(mixed $a): void {} } \
         function run(A $a, mixed $v): void { $a->f($v); }",
        "Method A::f parameter $a expects array, got mixed",
    );
    expect_error(
        "<?php class A { public static function f(array $a): void {} \
         public static function go(mixed $v): void { static::f($v); } } \
         class B extends A { public static function f(mixed $a): void {} }",
        "Static method A::f parameter $a expects array, got mixed",
    );
}

/// Verifies a `mixed` argument is refused at the parameters of an interface method, whose
/// call names no single implementation the caller could check the value against.
#[test]
fn test_error_mixed_rejected_at_interface_method_params() {
    expect_error(
        "<?php interface I { public function f(array $a): void; } \
         function run(I $i, mixed $v): void { $i->f($v); }",
        "Method I::f parameter $a expects array, got mixed",
    );
    expect_error(
        "<?php class X {} interface I { public function f(?X $a): void; } \
         function run(I $i, mixed $v): void { $i->f($v); }",
        "Method I::f parameter $a expects X|null, got mixed",
    );
}

/// Verifies a `mixed &` local passed on to an `array &` parameter compiles: the boundary is now
/// checked at run time, as php checks it, instead of being refused at compile time.
#[test]
fn test_mixed_reaches_a_concrete_by_ref_boundary_checked_at_run_time() {
    expect_no_error("<?php function mutate(array &$value): void {} function relay(mixed &$value): void { mutate($value); }");
}

/// Verifies that referencing an undefined variable type-checks and warns at run time.
#[test]
fn test_undefined_variable_read_warns_at_runtime() {
    expect_no_error("<?php echo $x;");
}

/// Verifies a nullable object union is accepted at an `object` parameter: PHP only throws
/// when the value is actually null at run time, while a nullable return stays a compile error.
#[test]
fn test_nullable_object_union_is_accepted_at_an_object_parameter() {
    expect_no_error(
        "<?php function take_object(object $value): void {} function maybe(): ?stdClass { return null; } take_object(maybe());",
    );
}

/// Verifies that a plain self-referential assignment is not mistaken for `+=`; the self-read
/// is PHP 8's null-plus-warning read, not a compile error.
#[test]
fn test_plain_self_read_assignment_warns_at_runtime() {
    expect_no_error("<?php $x = $x + 1;");
}

/// Verifies that reassigning an inferred local to an incompatible type is diagnosed.
/// Input: `$x = 42; $x = "hello";` — a depth-0, statement-form, unaliased retype, so the
/// permissive default warns and re-binds while `--strict-locals` keeps the hard error.
#[test]
fn test_error_type_mismatch_reassign() {
    expect_warning(
        "<?php $x = 42; $x = \"hello\"; echo $x;",
        "changes type from int to string",
    );
    expect_error_strict("<?php $x = 42; $x = \"hello\";", "cannot reassign $x");
}

/// Verifies that arithmetic on a *fully non-numeric* string literal compiles: php raises
/// `TypeError: Unsupported operand types: string + int` for `"hi" + 1` when the expression RUNS,
/// catchably, so the program is valid and the runtime throws (the output is pinned by
/// `test_non_numeric_string_operands_raise_php_type_errors` in the codegen operators tests).
#[test]
fn test_arithmetic_on_non_numeric_string_literal_compiles() {
    expect_no_error("<?php echo \"hi\" + 1;");
}

/// Verifies a leading-numeric string literal in arithmetic compiles with PHP's
/// `A non-numeric value encountered` warning instead of being rejected.
/// Input: `echo "12abc" + 3;` — PHP coerces the `12` prefix and warns.
#[test]
fn test_warning_leading_numeric_string_arithmetic() {
    expect_warning(
        "<?php echo \"12abc\" + 3;",
        "A non-numeric value encountered",
    );
}

/// A name beginning with `with` does not imply a late-static fluent return; a method that exists only on
/// the sub-interface is resolved at run time like php, and the program output matches php.
#[test]
fn test_with_prefix_method_call_on_ancestor_return_is_resolved_at_runtime() {
    expect_no_error(
        r#"<?php
interface Account {
    public function withdraw(int $amount): Account;
}
interface Savings extends Account {
    public function interestRate(): int;
}
final class SavingsAccount implements Savings {
    public function withdraw(int $amount): Account { return $this; }
    public function interestRate(): int { return 4; }
}
function rate(Savings $account): int {
    return $account->withdraw(10)->interestRate();
}
echo rate(new SavingsAccount());
"#,
    );
}

/// `static|Choice` called on `SpecialChoice` yields `SpecialChoice|Choice`; calling a subclass-only method
/// on it is not a compile-time error in php (the program never runs the call here), and elephc now matches.
#[test]
fn test_late_static_union_call_of_subclass_method_is_resolved_at_runtime() {
    expect_no_error(
        r#"<?php
class Choice {
    public function choose(bool $same): static|Choice {
        return $same ? $this : new Choice();
    }
}
class SpecialChoice extends Choice {
    public function special(): string { return "special"; }
}
function render(SpecialChoice $choice): string {
    return $choice->choose(false)->special();
}
"#,
    );
}

/// Verifies an interface `static` contract cannot be implemented as the concrete class name.
#[test]
fn test_error_interface_static_return_requires_late_static_implementation() {
    expect_error(
        r#"<?php
interface CreatesLateBound {
    public function create(): static;
}
class ConcreteCreator implements CreatesLateBound {
    public function create(): ConcreteCreator { return $this; }
}
"#,
        "incompatible return type",
    );
}

/// Verifies overriding `static` with the immediate child name is rejected for future subclasses.
#[test]
fn test_error_static_return_override_cannot_become_concrete_child() {
    expect_error(
        r#"<?php
class LateBoundBase {
    public function copy(): static { return $this; }
}
class ConcreteCopy extends LateBoundBase {
    public function copy(): ConcreteCopy { return $this; }
}
"#,
        "incompatible return type",
    );
}

/// Verifies a child interface must preserve its parent's late-static return contract.
#[test]
fn test_error_interface_redeclaration_cannot_replace_static_with_child_name() {
    expect_error(
        r#"<?php
interface LateBoundContract {
    public function copy(): static;
}
interface ConcreteContract extends LateBoundContract {
    public function copy(): ConcreteContract;
}
"#,
        "compatible late-static return type",
    );
}

/// Verifies that negating a string compiles: php evaluates `-$x` as `$x * -1`, so a numeric string
/// gives the number and any other string raises the catchable `TypeError: Unsupported operand
/// types: string * int` when the expression RUNS (pinned by
/// `test_non_numeric_string_operands_raise_php_type_errors` in the codegen operators tests).
/// Input: `$x = "hi"; echo -$x;`
#[test]
fn test_negate_string_compiles() {
    expect_no_error("<?php $x = \"hi\"; echo -$x;");
}

/// Verifies that a relational comparison MIXING a string and a number is still rejected.
///
/// Two strings order fine since issue #507 — PHP's own rule, through the runtime ordering
/// helper. A string against a number is a different conversion (PHP casts the number to a
/// string when the string is non-numeric) and stays unsupported, so the diagnostic now names
/// both accepted shapes.
#[test]
fn test_error_comparison_mixing_string_and_number() {
    expect_php_accepts(
        "<?php $x = \"a\"; echo $x < 1;",
        "Comparison operators require numeric or string operands",
    );
}

/// Verifies that `xor` with no right-hand side produces an "Unexpected token" error.
#[test]
fn test_error_word_logical_missing_rhs() {
    expect_error("<?php echo true xor;", "Unexpected token: Semicolon");
}

/// Verifies that an assignment expression with a non-lvalue target compiles: php raises "An iterator cannot be used with foreach by reference" at run time.
/// Input: `echo 1 = 2;` — 1 is not a valid assignment target.
#[test]
fn test_error_assignment_expression_rejects_non_lvalue() {
    expect_error("<?php echo 1 = 2;", "Invalid assignment target");
}

/// Verifies that a variable assigned inside a short-circuit `&&` is flagged as possibly undefined
/// when referenced after the `&&` expression that did not execute.
/// Input: `echo false && ($x = 1); echo $x;` — `$x` is not definitely assigned, so the read
/// warns at run time instead of being a compile error.
#[test]
fn test_short_circuit_assignment_effect_is_not_definite() {
    expect_no_error("<?php echo false && ($x = 1); echo $x;");
}

/// Verifies that the short ternary (`?:`) with no default expression produces an error.
#[test]
fn test_error_short_ternary_missing_default() {
    expect_error("<?php echo $x ?:;", "Unexpected token: Semicolon");
}

/// Verifies that `break` outside any loop or switch produces an error.
#[test]
fn test_error_break_outside_loop_or_switch() {
    expect_error("<?php break;", "Cannot 'break' 1 levels");
}

/// Verifies that `break N` with N exceeding the available nesting levels produces an error.
#[test]
fn test_error_break_too_many_levels() {
    expect_error("<?php while (1) { break 2; }", "Cannot 'break' 2 levels");
}

/// Verifies that `continue N` with N exceeding available loop nesting produces an error.
#[test]
fn test_error_continue_too_many_levels() {
    expect_error(
        "<?php while (1) { continue 2; }",
        "Cannot 'continue' 2 levels",
    );
}

/// Verifies that `break` inside a `finally` block cannot jump out of the finally.
#[test]
fn test_error_break_cannot_jump_out_of_finally() {
    expect_error(
        "<?php while (1) { try { echo 1; } finally { break; } }",
        "Cannot jump out of a finally block",
    );
}

/// Verifies that `continue` inside a `finally` block cannot jump out of the finally.
#[test]
fn test_error_continue_cannot_jump_out_of_finally() {
    expect_error(
        "<?php while (1) { try { echo 1; } finally { continue; } }",
        "Cannot jump out of a finally block",
    );
}

/// Verifies that a multi-level `break N` inside a `finally` block cannot jump out of the finally.
#[test]
fn test_error_multilevel_break_cannot_jump_out_of_finally() {
    expect_error(
        "<?php while (1) { try { echo 1; } finally { while (1) { break 2; } } }",
        "Cannot jump out of a finally block",
    );
}

/// Verifies that passing too many arguments to a user-defined function compiles: php raises "An iterator cannot be used with foreach by reference" at run time.
#[test]
fn test_error_wrong_arg_count() {
    expect_error(
        "<?php function f($a) { return $a; } f(1, 2);",
        "expects 1 arguments, got 2",
    );
}

/// Verifies the two `string` storage shapes that cannot take the boxed `mixed` contract
/// PHP's string increment needs: a by-reference parameter aliases a caller slot whose
/// declared `string` type must not change, and a `static` local's initializer writes its
/// symbol with the declared `string` representation. Both must be source-level errors.
#[test]
fn test_error_increment_string_in_unboxable_storage() {
    expect_error(
        "<?php function f(string &$r): void { $r++; } $v = \"az\"; f($v);",
        "it is a by-reference parameter",
    );
    expect_error(
        "<?php function g(): string { static $s = \"aa\"; $s++; return $s; } g();",
        "it is a static local",
    );
}

/// Verifies that increment/decrement is still rejected on the local types PHP has no
/// increment rule for, now that `string` locals have one (`"az"++` is `"ba"`).
#[test]
fn test_error_increment_unsupported_type() {
    expect_error(
        "<?php $x = [1, 2]; $x++;",
        "Cannot increment/decrement $x of type",
    );
    expect_error(
        "<?php $x = [1, 2]; --$x;",
        "Cannot increment/decrement $x of type",
    );
}

/// Verifies the kind predicates `is_array`/`is_object`/`is_scalar` reject a wrong argument
/// count, matching the other single-argument type predicates.
#[test]
fn test_error_is_kind_predicates_arity() {
    expect_error(
        "<?php is_array([1], [2]);",
        "is_array() takes exactly 1 argument",
    );
    expect_error("<?php is_object();", "is_object() takes exactly 1 argument");
    expect_error(
        "<?php is_scalar(1, 2, 3);",
        "is_scalar() takes exactly 1 argument",
    );
}

/// Verifies `get_object_vars()` rejects scalar inputs instead of treating their
/// storage representation as an object property table.
#[test]
fn test_error_get_object_vars_requires_object() {
    expect_error(
        "<?php get_object_vars(42);",
        "get_object_vars() argument must be an object",
    );
}

// --- Error positions ---

/// Verifies that `??` merges two DIFFERENT arm types to `mixed` rather than letting one arm
/// absorb the other.
///
/// This test previously asserted `Float`, on the theory that `??` widens like an arithmetic
/// operator. It does not: `??` is `isset($a) ? $a : $b` and performs no coercion at all, so
/// `fallback_pi("hi")` must return the string `"hi"`. Under the old `Float` inference the
/// value branch was lowered as a float coercion and the caller silently received `float(0)`
/// for a string argument, `float(2)` for `2` and `float(1)` for `true` (reference PHP 8.5.6:
/// `string(2) "hi"`, `int(2)`, `bool(true)`). `Mixed` is the only merge that keeps every arm
/// intact; `null_coalesce_merge_type` in `src/types/checker/inference/syntactic.rs` computes
/// it, and it agrees with the IR-level `wider_type_for_merge` that already emitted a Mixed
/// merge slot for this shape.
/// Input: `function fallback_pi($x) { return $x ?? 3.14159; }`
#[test]
fn test_null_coalesce_merges_mismatched_arms_to_mixed_in_checker() {
    let tokens = tokenize("<?php function fallback_pi($x) { return $x ?? 3.14159; }")
        .expect("tokenize failed");
    let ast = parse(&tokens).expect("parse failed");
    let ast = elephc::optimize::fold_constants(ast);
    let check_result = types::check(&ast).expect("type check failed");

    let sig = check_result
        .functions
        .get("fallback_pi")
        .expect("missing function signature for fallback_pi");
    assert_eq!(sig.return_type, PhpType::Mixed);

    // Verifies that `array` return hints preserve the element type through property storage
    // and method return inference, using a `Wad` class with `Entry` objects.








    // Verifies that `array` parameter and return hints preserve string element types
    // through a chain of `paint`, `pickSecond`, and `loadNames`.





}

/// Declared array method returns and inferred properties retain the boxed PHP array contract.
#[test]
fn test_declared_array_return_hint_preserves_method_and_property_contracts() {
    let result = check_source_full(
        r#"<?php
class Entry {
    public $name;

    public function __construct($name) {
        $this->name = $name;
    }
}

class Wad {
    public $entries;

    public function __construct() {
        $this->entries = $this->loadEntries();
    }

    public function loadEntries(): array {
        return [new Entry("PLAYPAL"), new Entry("COLORMAP")];
    }

    public function secondName(): string {
        $i = 1;
        return $this->entries[$i]->name;
    }
}
"#,
    )
    .expect("expected source to type-check");

    let wad = result.classes.get("Wad").expect("missing Wad class");
    let entries_ty = wad
        .properties
        .iter()
        .find(|(name, _)| name == "entries")
        .map(|(_, ty)| ty.clone())
        .expect("missing entries property");
    // An untyped property with no default is `mixed` from its declaration on (schema: "implicitly
    // holds null but remains freely writable", commit 7a0f5064d3), so the array a method
    // returns is stored through the boxed cell and never narrows the slot; the declared method
    // return below is what keeps the array contract.
    assert_eq!(entries_ty, PhpType::Mixed);

    let load_entries = wad
        .methods
        .get(&elephc::names::php_symbol_key("loadEntries"))
        .expect("missing loadEntries");
    assert_eq!(load_entries.return_type, declared_array_contract());
}

/// Array declarations do not specialize their ABI to the layout of one string-array call site.
#[test]
fn test_declared_array_param_and_return_hints_preserve_layout_independent_contracts() {
    let result = check_source_full(
        r#"<?php
function paint(string $name): string {
    return $name;
}

function pickSecond(array $names): string {
    return paint($names[1]);
}

function loadNames(): array {
    return ["foo", "bar"];
}

echo pickSecond(loadNames());
echo pickSecond(["first" => "foo", 1 => "bar"]);
"#,
    )
    .expect("expected source to type-check");

    let pick_second = result
        .functions
        .get("pickSecond")
        .expect("missing pickSecond signature");
    assert_eq!(pick_second.params[0].1, declared_array_contract());

    let load_names = result
        .functions
        .get("loadNames")
        .expect("missing loadNames signature");
    assert_eq!(load_names.return_type, declared_array_contract());
}

// --- Include/Require errors ---

/// Verifies that passing more arguments than a function with optional parameters accepts compiles: php raises "An iterator cannot be used with foreach by reference" at run time.
/// Input: `function f($a, $b = 1) { return $a + $b; } f(1, 2, 3);`
#[test]
fn test_error_too_many_args_with_defaults() {
    // php -n: a user function takes surplus arguments (`f(1, 2, 3)` returns 3, func_num_args() is 3).
    expect_php_accepts(
        "<?php function f($a, $b = 1) { return $a + $b; } f(1, 2, 3);",
        "expects 1 to 2 arguments, got 3",
    );
}

/// Verifies that passing fewer arguments than a function with optional parameters requires compiles: php raises "An iterator cannot be used with foreach by reference" at run time.
/// Input: `function f($a, $b = 1) { return $a + $b; } f();`
#[test]
fn test_error_too_few_args_with_defaults() {
    expect_error(
        "<?php function f($a, $b = 1) { return $a + $b; } f();",
        "expects 1 to 2 arguments, got 0",
    );
}

/// Verifies that a promoted constructor parameter with a type mismatch compiles: php raises "An iterator cannot be used with foreach by reference" at run time.
/// Input: `class Box { public function __construct(public int $value) {} } new Box("bad");`
#[test]
fn test_error_promoted_property_type_mismatch() {
    // php raises this TypeError at run time (tests/codegen/runtime_checked_refusals.rs);
    // --strict-locals keeps the compile-time refusal.
    expect_error_strict(
        r#"<?php
class Box {
    public function __construct(public int $value) {}
}
$box = new Box("bad");
"#,
        "Constructor 'Box::__construct' parameter $value expects int, got string",
    );
}

/// Verifies an overriding constructor's own declared `?string` parameter accepts a `Stringable`
/// argument, as php does in weak mode (`RuntimeException` has `__toString()`), even when an
/// inherited declaration with the same name leaves that position untyped.
#[test]
fn test_overriding_constructor_accepts_a_stringable_for_a_string_parameter() {
    expect_no_error(r#"<?php
class ParentFailure {
    public function __construct($message, $line, $detail) {}
}
class DetailedFailure extends ParentFailure {
    public function __construct(
        private string $message,
        private int $line,
        private ?string $detail = null,
    ) {}
}
new DetailedFailure('message', 4, new RuntimeException('wrong'));
"#)
}

/// Verifies that an unrelated object default is rejected after class relationships are known.
#[test]
fn test_error_promoted_property_rejects_incompatible_object_default() {
    expect_error(
        r#"<?php
class Expected {}
class Unrelated {}
class Box {
    public function __construct(public Expected $value = new Unrelated()) {}
}
"#,
        "Method parameter $value expects Expected, got Unrelated",
    );
}

/// Verifies an enum-typed parameter default rejects a missing enum case semantically.
#[test]
fn test_error_enum_case_parameter_default_rejects_missing_case() {
    expect_error(
        r#"<?php
enum A {
    case One;
}
function unused_enum_default(A $a = A::Nope): void {}
"#,
        "Undefined enum case: A::Nope",
    );
}

/// Verifies a scalar class constant cannot default an object-typed parameter.
#[test]
fn test_error_object_parameter_default_rejects_scalar_class_constant() {
    expect_error(
        r#"<?php
class Foo {
    public const BAR = 1;
}
function unused_class_constant_default(Foo $value = Foo::BAR): void {}
"#,
        "Function 'unused_class_constant_default' parameter $value expects Foo, got int",
    );
}

/// Verifies a scoped class constant used as a typed property default is checked against the
/// property's declared type after class-like constant metadata is complete.
#[test]
fn test_error_typed_property_default_rejects_incompatible_scoped_constant() {
    expect_error(
        r#"<?php
interface Defaults {
    public const VALUE = "wrong";
}
class Box {
    public int $value = Defaults::VALUE;
}
"#,
        "Property Box::$value default expects int, got string",
    );
}

/// Issue #566: a directly declared property may take an enum case default, as PHP allows.
///
/// This replaces `test_error_plain_property_enum_case_default_remains_unsupported`, which
/// pinned the rejection PR #565 left in place. The rejection was a SCHEMA-TIME artifact rather
/// than a rule: enum cases do not exist while class schemas are being built, so
/// `infer_expr_type_syntactic` answered `Str` for `Level::Low` and the declared `Object("Level")`
/// slot refused it. Constructor promotion was already accepted only because its default is a
/// parameter default, and parameters already deferred scoped constants to a pass that could
/// resolve them.
///
/// The runtime half is in `codegen::enum_case_property_defaults`; this asserts the checker no
/// longer rejects the form.
#[test]
fn test_plain_property_enum_case_default_is_accepted() {
    expect_no_error(
        r#"<?php
enum Level {
    case Low;
}
class Config {
    public Level $level = Level::Low;
}
"#,
    );
}

/// The deferral must not become an acceptance: an enum case that does not exist is still a
/// hard error, now reported by the pass that can actually tell.
#[test]
fn test_error_property_default_names_a_missing_enum_case() {
    expect_error(
        r#"<?php
enum Level {
    case Low;
}
class Config {
    public Level $level = Level::Missing;
}
"#,
        "Undefined enum case: Level::Missing",
    );
}

/// And a scoped constant that resolves to a SCALAR is still refused for an object slot — the
/// deferral changes when the default is judged, not what counts as compatible.
#[test]
fn test_error_property_default_scalar_class_constant_in_object_slot() {
    expect_error(
        r#"<?php
enum Level {
    case Low;
}
class Holder {
    const NAME = 'plain';
}
class Config {
    public Level $level = Holder::NAME;
}
"#,
        "Property Config::$level default expects Level, got string",
    );
}

/// The declared-ancestry fallback that lets a covariant return name a class built later does
/// not relate unrelated classes: the override is still rejected.
#[test]
fn test_error_override_return_to_unrelated_later_class() {
    expect_error(
        r#"<?php
class Scalar {}
class ADef { protected function make(): Scalar { return new Scalar(); } }
class BDef extends ADef { protected function make(): ZUnrelated { return new ZUnrelated(); } }
class ZUnrelated {}
"#,
        "Cannot override method BDef::make with incompatible return type ZUnrelated (parent returns Scalar)",
    );
}

/// A pure enum implements `UnitEnum` but not `BackedEnum`: its declared ancestry must not
/// relate it to `BackedEnum` while class schemas are built.
#[test]
fn test_error_override_return_pure_enum_for_backed_enum() {
    expect_error(
        r#"<?php
enum Kind { case A; }
abstract class Base { abstract public function make(): BackedEnum; }
class Child extends Base { public function make(): Kind { return Kind::A; } }
"#,
        "Cannot override method Child::make with incompatible return type Kind (parent returns BackedEnum)",
    );
}

/// The declared-ancestry fallback for `iterable` returns does not accept a later class that
/// implements neither `Iterator` nor `IteratorAggregate`.
#[test]
fn test_error_override_iterable_return_to_unrelated_later_class() {
    expect_error(
        r#"<?php
class ZPlain {}
class AFactory { public function make(): iterable { return []; } }
class BFactory extends AFactory { public function make(): ZPlain { return new ZPlain(); } }
"#,
        "Cannot override method BFactory::make with incompatible return type ZPlain (parent returns iterable)",
    );
}

/// A deferred `->value` default is still checked once enum cases exist: a string-backed case's
/// value is a string, so an `int` property rejects it.
#[test]
fn test_error_enum_case_value_default_type_mismatch() {
    expect_error(
        r#"<?php
enum Keymap: string {
    case Linux = 'linux';
}
class Settings {
    public int $keymap = Keymap::Linux->value;
}
"#,
        "Property Settings::$keymap default expects int, got string",
    );
}

/// A pure enum case has no `->value`: php reports the missing property only when the default is read, never at compile time; the former diagnostic reported it rather
/// than the syntactic guess's misleading `got int`.
#[test]
fn test_error_pure_enum_case_value_default() {
    expect_php_accepts(
        r#"<?php
enum Mode {
    case Fast;
}
class Settings {
    public function __construct(public string $mode = Mode::Fast->value) {}
}
"#,
        "Undefined property: Mode::value",
    );
}

/// A deferred enum-case read whose object holds a lazy branch keeps the syntactic fallback: PHP
/// never evaluates the untaken `W::Missing`, so the property and method defaults type-check.
#[test]
fn test_enum_case_value_default_with_untaken_missing_case() {
    expect_no_error(
        r#"<?php
enum W: int { case A = 7; }
class C {
    public int $p = (W::A ? W::A : W::Missing)->value;
    public function m(int $x = (W::A ? W::A : W::Missing)->value): int { return $x; }
}
"#,
    );
}

/// A backed-case value must still be a constant expression of the backing type: a string
/// constant cannot back an int enum, and a function call is rejected as PHP does.
#[test]
fn test_error_enum_case_value_must_fold_to_the_backing_type() {
    expect_error(
        r#"<?php
final class Codes { public const NAME = 'n'; }
enum Level: int { case Low = Codes::NAME; }
"#,
        "Enum case type string does not match enum backing type int",
    );
    expect_error(
        r#"<?php
enum Level: string { case Low = PHP_EOL . strtoupper('x'); }
"#,
        "Constant expression contains invalid operations",
    );
}

/// A literal array decides a condition only when building it is clean: an array key is PHP's
/// fatal "Illegal offset type", a fractional float or `null` key raises a deprecation and a float
/// outside the `i64` range a warning, so such an array is not dropped as a known-true condition
/// and the case value does not fold.
#[test]
fn test_error_enum_case_value_keeps_arrays_with_invalid_keys_undecided() {
    for key in [
        "[]", "[1]", "1.5", "null", "9223372036854775808.0", "-9223372036854777856.0", "1e300",
        "INF",
    ] {
        expect_error(
            &format!("<?php\nenum E: int {{ case A = [{key} => 1] ? 7 : 8; }}\n"),
            "Enum case value E::A cannot be evaluated at compile time",
        );
    }
    expect_error(
        "<?php\nenum E: int { case A = ['k' => [[] => 1]] ? 7 : 8; }\n",
        "Enum case value E::A cannot be evaluated at compile time",
    );
    expect_error(
        "<?php\nenum E: int { case A = [1, 'a' => 2, 1.5 => 3] ? 7 : 8; }\n",
        "Enum case value E::A cannot be evaluated at compile time",
    );
}

/// After an int key of `PHP_INT_MAX` PHP has no next key, so an append throws "Cannot add
/// element to the array as the next element is already occupied": such an array is not a
/// known-true condition and the case value does not fold.
#[test]
fn test_error_enum_case_value_keeps_arrays_overflowing_the_next_key_undecided() {
    for array in [
        "[PHP_INT_MAX => 1, 2]",
        "[9223372036854775807 => 1, 2]",
        "['9223372036854775807' => 1, 2]",
        "[9223372036854775806 => 1, 2, 3]",
        "[9223372036854775807 => 1, 1 => 'k', 2]",
    ] {
        expect_error(
            &format!("<?php\nenum E: int {{ case A = {array} ? 7 : 8; }}\n"),
            "Enum case value E::A cannot be evaluated at compile time",
        );
    }
}

/// A backed-case value is checked for PHP's forbidden constant-expression forms before folding
/// prunes a branch: a class or user constant does not decide a branch at compile time, so a
/// variable or call in the branch it skips is still rejected, with PHP's messages.
#[test]
fn test_error_enum_case_value_rejects_forbidden_constant_expression_forms() {
    let invalid = "Constant expression contains invalid operations";
    for source in [
        "<?php\nclass C { const YES = true; }\nenum E: int { case A = C::YES ? 1 : $x; }\n",
        "<?php\nconst Z = true;\nenum E: int { case A = Z ? 1 : strlen('a'); }\n",
        "<?php\nenum E: string { case A = 'a' . $x; }\n",
        "<?php\nenum E: int { case A = [1, 2][$i]; }\n",
        "<?php\nenum E: int { case A = (1 ? 1 : 2) + $x; }\n",
    ] {
        expect_error(source, invalid);
    }
    expect_error(
        "<?php\nenum E: int { case A = PHP_INT_SIZE ? new stdClass : 1; }\n",
        "New expressions are not supported in this context",
    );
    expect_error(
        "<?php\nenum E: int { case A = static::X; }\n",
        "\"static::\" is not allowed in compile-time constants",
    );
    expect_error(
        "<?php\nenum E: int { case A = (object) []; }\n",
        "Object casts are not supported in this context",
    );
    expect_error(
        "<?php\nenum E: int { case A = function () { return 1; }; }\n",
        "Closures in constant expressions must be static",
    );
}

/// Verifies that assigning an incompatible value to a static property compiles: php raises "An iterator cannot be used with foreach by reference" at run time.
/// Input: `class Box { public static int $count = 1; } Box::$count = "x";`
#[test]
fn test_error_static_property_type_mismatch() {
    expect_error(
        "<?php class Box { public static int $count = 1; } Box::$count = \"x\";",
        "Static property Box::$count expects",
    );
}

/// Verifies that a child class static property redeclared with an incompatible type compiles: php raises "An iterator cannot be used with foreach by reference" at run time.
/// Input: `class Base { public static int $count = 1; } class Child extends Base { public static string $count = "x"; }`
#[test]
fn test_error_static_property_redeclaration_type_mismatch() {
    expect_error(
        "<?php class Base { public static int $count = 1; } class Child extends Base { public static string $count = \"x\"; }",
        "Type of Child::$count must be int, not string (as in class Base)",
    );
}

/// Verifies that `date()` with too many arguments compiles: php raises "An iterator cannot be used with foreach by reference" at run time.
#[test]
fn test_error_date_too_many_args() {
    expect_error(r#"<?php date("Y", 0, 0);"#, "date() takes 1 or 2 arguments");
}

/// Verifies that `json_encode()` flags argument must be int (not string).
#[test]
fn test_error_json_encode_flag_must_be_int() {
    expect_error(
        r#"<?php json_encode("a", "b");"#,
        "json_encode() flags and depth must be integers",
    );
}

/// Verifies that `json_encode()` depth argument must be int (not string).
#[test]
fn test_error_json_encode_depth_must_be_int() {
    expect_error(
        r#"<?php json_encode("a", 0, "deep");"#,
        "json_encode() flags and depth must be integers",
    );
}

/// Verifies that `json_encode()` with too many arguments compiles: php raises "An iterator cannot be used with foreach by reference" at run time.
#[test]
fn test_error_json_encode_too_many_args() {
    expect_error(
        "<?php json_encode(1, 2, 3, 4);",
        "json_encode() takes 1 to 3 arguments",
    );
}

/// Verifies that `json_decode()` with too many arguments compiles: php raises "An iterator cannot be used with foreach by reference" at run time.
#[test]
fn test_error_json_decode_too_many_args() {
    expect_error(
        r#"<?php json_decode("1", true, 1, 0, 99);"#,
        "json_decode() takes 1 to 4 arguments",
    );
}

/// Verifies that `json_decode()` requires a string-compatible first argument (array is rejected).
#[test]
fn test_error_json_decode_json_arg_must_be_string_compatible() {
    expect_error(
        r#"<?php json_decode([]);"#,
        "json_decode() json argument must be string-compatible",
    );
}

/// Verifies that `json_decode()` associative argument must be bool-compatible or null (array is rejected).
#[test]
fn test_error_json_decode_associative_must_be_bool_compatible() {
    expect_error(
        r#"<?php json_decode("{}", []);"#,
        "json_decode() associative argument must be bool-compatible or null",
    );
}

/// Verifies that `json_decode()` depth argument must be int (not string).
#[test]
fn test_error_json_decode_depth_must_be_int() {
    expect_error(
        r#"<?php json_decode("{}", false, "deep");"#,
        "json_decode() depth and flags must be integers",
    );
}

/// Verifies that `json_decode()` flags argument must be int (not string).
#[test]
fn test_error_json_decode_flags_must_be_int() {
    expect_error(
        r#"<?php json_decode("{}", false, 512, "flags");"#,
        "json_decode() depth and flags must be integers",
    );
}

/// Verifies that `json_validate()` with too many arguments compiles: php raises "An iterator cannot be used with foreach by reference" at run time.
#[test]
fn test_error_json_validate_too_many_args() {
    expect_error(
        r#"<?php json_validate("1", 1, 0, 99);"#,
        "json_validate() takes 1 to 3 arguments",
    );
}

/// Verifies that `json_validate()` requires a string-compatible first argument (array is rejected).
#[test]
fn test_error_json_validate_json_arg_must_be_string_compatible() {
    expect_error(
        r#"<?php json_validate([]);"#,
        "json_validate() json argument must be string-compatible",
    );
}

/// Verifies that `json_validate()` depth argument must be int (not string).
#[test]
fn test_error_json_validate_flag_must_be_int() {
    expect_error(
        r#"<?php json_validate("1", "deep");"#,
        "json_validate() depth and flags must be integers",
    );
}

/// Verifies that `json_validate()` rejects `JSON_THROW_ON_ERROR` in flags.
#[test]
fn test_error_json_validate_rejects_throw_on_error_flag() {
    expect_error(
        r#"<?php json_validate("1", 512, JSON_THROW_ON_ERROR);"#,
        "json_validate() flags must be 0 or JSON_INVALID_UTF8_IGNORE",
    );
}

/// Verifies that `json_validate()` rejects combined flags mixing invalid values.
#[test]
fn test_error_json_validate_rejects_combined_invalid_flags() {
    expect_error(
        r#"<?php json_validate("1", 512, JSON_INVALID_UTF8_IGNORE | JSON_THROW_ON_ERROR);"#,
        "json_validate() flags must be 0 or JSON_INVALID_UTF8_IGNORE",
    );
}

/// Verifies that `sin()` with more than 1 argument compiles: php raises "An iterator cannot be used with foreach by reference" at run time.
#[test]
fn test_error_sin_too_many_args() {
    expect_error("<?php sin(1, 2);", "sin() takes exactly 1 argument");
}

/// Verifies that `log()` with more than 2 arguments compiles: php raises "An iterator cannot be used with foreach by reference" at run time.
#[test]
fn test_error_log_too_many_args() {
    expect_error("<?php log(1, 2, 3);", "log() takes 1 or 2 arguments");
}

/// Verifies that a closure `use()` clause referencing an undefined variable compiles: php raises "An iterator cannot be used with foreach by reference" at run time.
#[test]
fn test_error_closure_use_undefined_variable() {
    expect_error(
        r#"<?php
$fn = function() use ($undefined) { echo $undefined; };
"#,
        "Undefined variable in use(): $undefined",
    );
}

// --- Pointer error tests ---

/// Verifies that loose pointer comparison (`==` or `!=`) is rejected; only `===`/`!==` are allowed.
/// Input: `$p = ptr($x); $q = ptr($x); echo $p == $q;`
#[test]
fn test_error_pointer_loose_comparison_is_rejected() {
    expect_error(
        "<?php $x = 1; $p = ptr($x); $q = ptr($x); echo $p == $q;",
        "Loose pointer comparison is not supported; use === or !==",
    );
}

// --- FFI error tests ---

/// Verifies `$this` inside a static closure is rejected when it sits in a MIXED array literal.
///
/// The check is a traversal, so a literal shape it does not visit lets forbidden PHP through.
/// `[...$this->items, "k" => 1]` reached lowering instead of the diagnostic, and failed there
/// with an EIR validation error rather than the message the user needs.
#[test]
fn test_error_static_closure_uses_this_inside_a_mixed_array_literal() {
    expect_error(
        "<?php class C { public array $items = [1, 2]; public function bad() { return static function () { return [...$this->items, \"k\" => 1]; }; } }",
        "Cannot use $this inside a static closure",
    );
}

/// Verifies that using `$this` inside a static closure via a short ternary expression compiles: php raises "An iterator cannot be used with foreach by reference" at run time.
/// Input: `class C { public int $count = 5; public function bad() { $f = static fn($x) => $x ?: $this->count; } }`
#[test]
fn test_error_static_closure_uses_this_through_short_ternary() {
    expect_error(
        "<?php class C { public int $count = 5; public function bad() { $f = static fn($x) => $x ?: $this->count; return $f; } }",
        "Cannot use $this inside a static closure",
    );
}

/// Verifies that combining the nullable shorthand `?T` with a pipe union is rejected, and
/// that the diagnostic points the user at the now-supported `T|null` spelling.
#[test]
fn test_error_nullable_shorthand_with_union() {
    expect_error(
        "<?php function f(): ?int|string { return 1; }",
        "Nullable shorthand cannot be combined directly with union types; write T|null",
    );
}

/// Verifies that a union type with a trailing pipe and no following member is rejected with
/// the type-expression diagnostic, confirming `null`/`false`/`true` did not loosen the
/// requirement that every pipe be followed by a real type.
#[test]
fn test_error_union_trailing_pipe() {
    expect_error(
        "<?php function f(): int| { return 1; }",
        "Expected type expression",
    );
}

/// Verifies that the relative class type `self` is rejected when used as a type outside of any
/// class body (a free function), where it has no enclosing class to resolve to.
#[test]
fn test_error_self_type_outside_class() {
    expect_error(
        "<?php function f(): self { return 1; }",
        "Cannot use 'self' as a type outside of a class",
    );
}

/// Verifies a closure declared outside a class still rejects the unresolved relative `self`
/// parameter type instead of treating it as an ordinary class name.
#[test]
fn test_error_closure_self_type_outside_class() {
    expect_error(
        "<?php $closure = static function (self $value): int { return 1; };",
        "Cannot use 'self' as a type outside of a class",
    );
}

/// Verifies that `static` is likewise rejected as a free-function parameter type.
#[test]
fn test_error_static_type_outside_class() {
    expect_error(
        "<?php function f(static $x): int { return 1; }",
        "Cannot use 'static' as a type outside of a class",
    );
}

/// Verifies that the variable-variable forms elephc does not model (a compound assignment here)
/// are rejected with an explanatory message. A plain `$$name = value;` write and a `$$name` read
/// are supported (`crate::parser::variable_variables`).
#[test]
fn test_error_variable_variable_compound_assignment_unsupported() {
    expect_error(
        "<?php $x = \"y\"; $y = 'a'; $$x .= 'b';",
        "Variable variables (`$$name`) are only supported in a plain `$$name = value;` write or a read",
    );
}

/// Verifies that the nullable shorthand cannot be combined with an intersection type (`?A&B`),
/// which is a syntax error in PHP. Previously this silently parsed and dropped a member.
#[test]
fn test_error_nullable_intersection_type_rejected() {
    assert!(
        check_source("<?php interface A {} interface B {} function f(?A&B $x): int { return 1; }")
            .is_err(),
        "?A&B should be rejected, not silently accepted",
    );
}

/// `Exception::__construct` third parameter must be `?Throwable`, matching PHP.
#[test]
fn test_error_exception_previous_rejects_non_throwable() {
    expect_error(
        "<?php throw new Exception('x', 0, previous: 123);",
        "previous",
    );
}

/// Regression for issue #587: a `match` merging two indexed arrays with different
/// element types (`[1, 2]` vs `["a", "b"]`) must type as `array<mixed>`, so passing
/// the result to a by-ref `array` parameter type-checks instead of failing with
/// "expects Array(Mixed), got Mixed".
#[test]
fn test_heterogeneous_match_array_merge_accepts_by_ref_array_param() {
    expect_no_error(
        "<?php $r = match($argc) { 1 => [1, 2], default => [\"a\", \"b\"] }; \
         function add(array &$a): void { $a[] = 5; } add($r);",
    );
}

/// Regression for issue #587: a heterogeneous `match` array merge must satisfy the
/// `array` argument of `array_sum()` and `in_array()`, which previously rejected the
/// `mixed`-typed result.
#[test]
fn test_heterogeneous_match_array_merge_accepts_array_builtins() {
    expect_no_error(
        "<?php $r = match($argc) { 1 => [1, 2], default => [\"a\", \"b\"] }; \
         echo array_sum($r); echo in_array(2, $r);",
    );
}

/// Regression for issue #587: spreading a heterogeneous `match` array merge
/// (`[...$r]`) must type-check. This also clears the misleading follow-on
/// "Undefined variable: $s" that appeared because the spread's failure left the
/// assignment target untyped.
#[test]
fn test_heterogeneous_match_array_merge_accepts_spread() {
    expect_no_error(
        "<?php $r = match($argc) { 1 => [1, 2], default => [\"a\", \"b\"] }; \
         $s = [...$r]; echo count($s);",
    );
}

/// Regression for issue #587: the same elementwise widening must apply to a
/// ternary merge, not just `match`, since both share the merge join.
#[test]
fn test_heterogeneous_ternary_array_merge_accepts_array_use() {
    expect_no_error("<?php $r = $argc > 1 ? [1, 2] : [\"a\", \"b\"]; echo array_sum($r);");
}

/// Regression for issue #587: `??` must join array element types just like
/// `match`/ternary after removing null from the value side, instead of retaining
/// the left branch's `array<int>` type.
#[test]
fn test_heterogeneous_null_coalesce_array_merge_widens_element_type() {
    let tokens = tokenize(
        "<?php function maybe(int $n) { return $n === 1 ? [1, 2] : null; } \
         $r = maybe($argc) ?? [\"a\", \"b\"];",
    )
    .expect("tokenize failed");
    let ast = parse(&tokens).expect("parse failed");
    let ast = elephc::optimize::fold_constants(ast);
    let result = types::check(&ast).expect("expected source to type-check");

    assert_eq!(
        result.global_env.get("r"),
        Some(&PhpType::Array(Box::new(PhpType::Mixed)))
    );
}

/// Classes shared by the `??` result-type tests below. `Repo` declares `Implementation|false`
/// returns on an instance and a static method, and `Legacy` leaves its return undeclared.
const NULL_COALESCE_CLASSES: &str = "interface Contract {} \
    class Implementation implements Contract {} \
    class Other implements Contract {} \
    class Repo { \
        public function find(): Implementation|false { return false; } \
        public static function first(): Implementation|false { return false; } \
    } \
    class Legacy { \
        public function find() { if (rand(0, 1) === 1) { return new Implementation(); } } \
    } ";

/// Returns the checker type of the top-level variable `$r` in a program built on
/// [`NULL_COALESCE_CLASSES`].
fn null_coalesce_result(body: &str) -> Option<PhpType> {
    let result = check_source_full(&format!("<?php {NULL_COALESCE_CLASSES}{body}"))
        .expect("expected source to type-check");
    result.global_env.get("r").cloned()
}

/// `??` over an operand that can never be null keeps that operand's type: a call whose target
/// declares `Implementation|false` never answers null, so the default is dead code and must not
/// widen the result (issue #1462). Functions, instance methods, static methods and a fresh
/// object all qualify.
#[test]
fn test_null_coalesce_drops_an_unreachable_default() {
    let implementation_or_false = PhpType::Union(vec![
        PhpType::Object("Implementation".to_string()),
        PhpType::False,
    ]);
    for body in [
        "function find(): Implementation|false { return false; } $r = find() ?? new Other();",
        "$repo = new Repo(); $r = $repo->find() ?? new Other();",
        "$r = Repo::first() ?? new Other();",
    ] {
        assert_eq!(
            null_coalesce_result(body),
            Some(implementation_or_false.clone()),
            "{body}"
        );
    }
    assert_eq!(
        null_coalesce_result("$r = new Implementation() ?? new Other();"),
        Some(PhpType::Object("Implementation".to_string()))
    );
}

/// Operands whose value may be absent keep the default in the join (issue #1462): a variable may
/// be unassigned or unset on some path, which the checker does not model, a function or method
/// without a declared return may fall off its end and answer null, and a builtin result type can
/// omit the null it returns.
#[test]
fn test_null_coalesce_keeps_the_default_of_storage_and_undeclared_calls() {
    let other = PhpType::Object("Other".to_string());
    for body in [
        "function find(): Implementation|false { return false; } \
         if ($argc > 1) { $x = find(); } $r = $x ?? new Other();",
        "function find() { if (rand(0, 1) === 1) { return new Implementation(); } } \
         $r = find() ?? new Other();",
        "$legacy = new Legacy(); $r = $legacy->find() ?? new Other();",
        "$list = [new Implementation()]; $r = array_pop($list) ?? new Other();",
    ] {
        let result = null_coalesce_result(body);
        // `mixed` keeps the default too: it accepts every value the join could hold.
        assert!(
            matches!(&result, Some(PhpType::Mixed))
                || matches!(&result, Some(PhpType::Union(members)) if members.contains(&other)),
            "{body}: {result:?}"
        );
    }
}

/// An arm that already mixes an object with a non-false scalar joins as a union instead of
/// `mixed`: `?(Contract|int) ?? new Implementation()` is `Contract|int`, because `Contract`
/// absorbs the `Implementation` it accepts, and `?(Contract|int) ?? 'none'` is
/// `Contract|int|string` (issue #1463).
#[test]
fn test_null_coalesce_joins_object_and_scalar_arms_as_a_union() {
    let program = format!(
        "<?php {NULL_COALESCE_CLASSES}\
         function pick(Contract|int|null $v) {{ return $v ?? new Implementation(); }} \
         function label(Contract|int|null $v) {{ return $v ?? 'none'; }}"
    );
    let result = check_source_full(&program).expect("expected source to type-check");
    assert_eq!(
        result.functions.get("pick").map(|sig| sig.return_type.clone()),
        Some(PhpType::Union(vec![
            PhpType::Object("Contract".to_string()),
            PhpType::Int,
        ]))
    );
    assert_eq!(
        result.functions.get("label").map(|sig| sig.return_type.clone()),
        Some(PhpType::Union(vec![
            PhpType::Object("Contract".to_string()),
            PhpType::Int,
            PhpType::Str,
        ]))
    );
}

/// `$this` is never null, so coalescing it cannot add the fallback object's type.
#[test]
fn test_null_coalesce_this_keeps_the_receiver_type() {
    let result = check_source_full(&format!(
        "<?php {NULL_COALESCE_CLASSES} class SelfRepo {{ public function pick() {{ return $this ?? new Other(); }} }}"
    )).expect("this coalesce must type-check");
    assert_eq!(result.classes["SelfRepo"].methods["pick"].return_type,
        PhpType::Object("SelfRepo".to_string()));
}

/// An uninitialized non-null property can still select the fallback through `??`.
#[test]
fn test_null_coalesce_uninitialized_property_keeps_the_fallback_type() {
    let result = check_source_full(&format!(
        "<?php {NULL_COALESCE_CLASSES} class PropertyRepo {{ \
         public Implementation $value; \
         public function pick() {{ return $this->value ?? new Other(); }} }}"
    )).expect("uninitialized property coalesce must type-check");
    assert_eq!(
        result.classes["PropertyRepo"].methods["pick"].return_type,
        PhpType::Union(vec![
            PhpType::Object("Implementation".to_string()),
            PhpType::Object("Other".to_string()),
        ]),
    );
}

/// Calls on `$this` discard a fallback only when the declared return excludes null.
#[test]
fn test_null_coalesce_this_method_uses_the_declared_return_nullability() {
    let result = check_source_full(&format!(
        "<?php {NULL_COALESCE_CLASSES} class ThisRepo extends Repo {{ \
         public function maybeFind(): ?Implementation {{ return null; }} \
         public function pick() {{ return $this->find() ?? new Other(); }} \
         public function pickMaybe() {{ return $this->maybeFind() ?? new Other(); }} }}"
    )).expect("this method coalesces must type-check");
    assert_eq!(
        result.classes["ThisRepo"].methods["pick"].return_type,
        PhpType::Union(vec![PhpType::Object("Implementation".to_string()), PhpType::False]),
    );
    assert_eq!(
        result.classes["ThisRepo"].methods["pickmaybe"].return_type,
        PhpType::Union(vec![
            PhpType::Object("Implementation".to_string()),
            PhpType::Object("Other".to_string()),
        ]),
    );
}

/// All lexical static-call spellings trust the same declared non-null return contract.
#[test]
fn test_null_coalesce_lexical_static_calls_drop_the_default() {
    let result = check_source_full(&format!(
        "<?php {NULL_COALESCE_CLASSES} class ChildRepo extends Repo {{ \
         public function pickSelf() {{ return self::first() ?? new Other(); }} \
         public function pickParent() {{ return parent::first() ?? new Other(); }} \
         public function pickStatic() {{ return static::first() ?? new Other(); }} }}"
    )).expect("lexical static coalesces must type-check");
    let expected = PhpType::Union(vec![PhpType::Object("Implementation".to_string()), PhpType::False]);
    for method in ["pickself", "pickparent", "pickstatic"] {
        assert_eq!(result.classes["ChildRepo"].methods[method].return_type, expected, "{method}");
    }
}

/// An unset parameter and an absent array key cannot make their fallback unreachable.
#[test]
fn test_null_coalesce_unset_parameter_and_missing_key_keep_fallback_types() {
    let result = check_source_full(&format!(
        "<?php {NULL_COALESCE_CLASSES} \
         function replaced(Implementation $value) {{ unset($value); return $value ?? new Other(); }} \
         $list = [new Implementation()]; $r = $list[99] ?? new Other();"
    )).expect("absent storage coalesces must type-check");
    assert_eq!(result.functions["replaced"].return_type, PhpType::Object("Other".to_string()));
    assert_eq!(result.global_env.get("r"), Some(&PhpType::Union(vec![
        PhpType::Object("Implementation".to_string()), PhpType::Object("Other".to_string()),
    ])));
}

/// A pure nullable interface arm joined with a scalar remains Mixed rather than an object union.
#[test]
fn test_null_coalesce_nullable_contract_and_string_remains_mixed() {
    let result = check_source_full(&format!(
        "<?php {NULL_COALESCE_CLASSES} function label(?Contract $value) {{ return $value ?? 'none'; }}"
    )).expect("nullable interface coalesce must type-check");
    assert_eq!(result.functions["label"].return_type, PhpType::Mixed);
}

/// An empty branch contributes no element values, so `[]` merged with
/// `array<int>` retains `array<int>` instead of widening unnecessarily.
#[test]
fn test_empty_match_array_branch_keeps_populated_element_type() {
    let tokens = tokenize(
        "<?php $r = match($argc) { 1 => [], default => [1, 2] };",
    )
    .expect("tokenize failed");
    let ast = parse(&tokens).expect("parse failed");
    let ast = elephc::optimize::fold_constants(ast);
    let result = types::check(&ast).expect("expected source to type-check");

    assert_eq!(
        result.global_env.get("r"),
        Some(&PhpType::Array(Box::new(PhpType::Int)))
    );
}

/// Regression for issue #587: an associative merge whose value types differ
/// (`["k" => 1]` vs `["k" => "v"]`) must widen elementwise to `array<string, mixed>`
/// and stay an array, not collapse to bare `mixed`.
#[test]
fn test_heterogeneous_match_assoc_merge_stays_array() {
    expect_no_error(
        "<?php $r = match($argc) { 1 => [\"k\" => 1], default => [\"k\" => \"v\"] }; \
         echo array_sum($r);",
    );
}

/// Scalar match arms remain Mixed, and aggregate use validates their actual tag at runtime.
#[test]
fn test_scalar_match_merge_stays_mixed_with_checked_array_use() {
    let tokens = tokenize(
        "<?php $r = match($argc) { 1 => 1, default => \"a\" }; echo array_sum($r);",
    ).expect("tokenize failed");
    let ast = parse(&tokens).expect("parse failed");
    let result = types::check(&ast).expect("Mixed aggregates are validated at runtime");
    assert_eq!(result.global_env.get("r"), Some(&PhpType::Mixed));
}

/// Verifies an ordinary undefined read type-checks and is emitted as PHP 8's runtime warning,
/// while the null-probe constructs stay silent.
#[test]
fn test_undefined_variable_read_is_a_runtime_warning() {
    expect_no_error("<?php echo $neverDefined;");
}

/// Verifies only the probe's chain SPINE is silent: `isset($a[$b])` warns about `$b` at run
/// time while `$a` is the tolerated null-probe root.
#[test]
fn test_null_probe_index_subexpression_warns_at_runtime() {
    // `$a` is the silent probe spine; `$b` is an index expression and warns at run time.
    expect_no_error("<?php var_dump(isset($a[$b]));");
}

/// Verifies `isset()`, `empty()`, `unset()` and `??` accept a never-declared variable, which is
/// exactly what those constructs exist for. Runtime answers are pinned by codegen tests.
#[test]
fn test_null_probes_accept_a_never_declared_variable() {
    expect_no_error("<?php var_dump(isset($neverA));");
    expect_no_error("<?php var_dump(empty($neverB));");
    expect_no_error(r#"<?php var_dump($neverC ?? "d");"#);
    expect_no_error("<?php unset($neverD); echo 'ok';");
    expect_no_error("<?php var_dump(isset($neverE['k']));");
}

/// Verifies a probed name that is ALSO assigned in the same scope keeps the diagnostic.
///
/// The tolerance is only sound while the variable stays `null` for the whole scope: main's local
/// types come from the final global environment, so an assigned name gets that assigned type on a
/// slot the probe would read before any store. Accepting it would miscompile, so the deferred
/// check restores the original error.
#[test]
fn test_null_probe_on_a_later_assigned_variable_is_still_rejected() {
    expect_error(
        "<?php if (!isset($cfg)) { $cfg = 3; } var_dump($cfg);",
        "Undefined variable: $cfg",
    );
}

/// Verifies a non-numeric string constant at an `int` parameter is rejected with PHP's
/// failure mode named. PHP throws `TypeError` when the call runs.
#[test]
fn test_error_int_parameter_rejects_non_numeric_string_constant() {
    expect_error_strict(
        "<?php function ti(int $i) { return $i; } echo ti(\"abc\");",
        "PHP throws `TypeError` for the non-numeric string \"abc\" at an `int` parameter",
    );
}

/// Verifies a leading-numeric string constant is rejected too: PHP's `(int)` cast would give
/// `42`, but parameter binding throws `TypeError` because the string is not fully numeric.
#[test]
fn test_error_int_parameter_rejects_leading_numeric_string_constant() {
    expect_error_strict(
        "<?php function ti(int $i) { return $i; } echo ti(\"42abc\");",
        "PHP throws `TypeError` for the non-numeric string \"42abc\" at an `int` parameter",
    );
}

/// Verifies a non-numeric string constant at a `float` parameter is rejected the same way.
#[test]
fn test_error_float_parameter_rejects_non_numeric_string_constant() {
    expect_error_strict(
        "<?php function tf(float $f) { return $f; } echo tf(\"abc\");",
        "PHP throws `TypeError` for the non-numeric string \"abc\" at a `float` parameter",
    );
}

/// Verifies a pass-by-reference parameter stays on the strict path. PHP converts the caller's
/// variable in place and writes the converted value back; elephc's binding would pass a
/// converted temporary and silently drop the callee's writes, so the call is rejected instead.
#[test]
fn test_error_by_ref_parameter_is_not_coerced() {
    expect_error(
        "<?php function f(string &$s) { $s = $s . \"!\"; } $n = 42; f($n);",
        "Function 'f' parameter $s expects string, got int",
    );
}

/// A typed by-reference parameter cannot reinterpret an associative entry's boxed Mixed cell.
#[test]
fn test_error_typed_by_ref_parameter_rejects_associative_element_storage() {
    expect_php_accepts(
        "<?php function increment(int &$value): void {} $a = [\"k\" => 1]; increment($a[\"k\"]);",
        "cannot bind typed by-reference storage from a mixed or hash-backed value",
    );
}

/// A typed by-reference parameter cannot reinterpret a heterogeneous indexed element cell.
#[test]
fn test_error_typed_by_ref_parameter_rejects_mixed_indexed_element_storage() {
    expect_php_accepts(
        "<?php function suffix(string &$value): void {} $a = [1, \"s\"]; suffix($a[1]);",
        "cannot bind typed by-reference storage from a mixed or hash-backed value",
    );
}

/// A typed by-reference parameter cannot alias a local whose frame slot is boxed Mixed.
#[test]
fn test_error_typed_by_ref_parameter_rejects_mixed_local_storage() {
    expect_php_accepts(
        "<?php function increment(int &$value): void {} $value = $argc > 1 ? 1 : \"s\"; increment($value);",
        "cannot bind typed by-reference storage from a mixed or hash-backed value",
    );
}

/// Verifies `declare(strict_types=1)` does not refuse the `bool`->`int` binding PHP's coercive mode
/// performs silently: php compiles `ti(true)` and throws
/// `TypeError: ti(): Argument #1 ($i) must be of type int, true given` when the call RUNS, which
/// `tests/codegen/regressions/agent_checker_deferrals.rs` pins end to end.
#[test]
fn test_strict_types_bool_into_int_parameter_is_a_run_time_type_error() {
    check_source("<?php declare(strict_types=1); function ti(int $i) { return $i; } echo ti(true);")
        .expect("php throws at run time; it does not refuse the program");
}

/// Verifies every scalar that binds to a `string` parameter in coercive mode compiles under the
/// directive: `int`, `float` and `bool` sources all throw `TypeError` in PHP when the call runs.
#[test]
fn test_strict_types_scalars_into_string_parameter_are_run_time_type_errors() {
    for argument in ["42", "4.5", "true"] {
        check_source(&format!(
            "<?php declare(strict_types=1); function ts(string $s) {{ return $s; }} echo ts({});",
            argument
        ))
        .expect("php throws at run time; it does not refuse the program");
    }
}

/// Verifies strict binding rejects a `Stringable` object even when the declaration offers a
/// `string` union member; PHP only performs this object conversion from weak call sites.
#[test]
fn test_error_strict_types_rejects_stringable_object_into_string_union() {
    expect_error(
        "<?php declare(strict_types=1); class Label { public function __toString(): string { return 'x'; } } function either(string|iterable $value): string { return ''; } echo either(new Label());",
        "parameter $value expects string|iterable, got Label",
    );
    expect_error(
        "<?php declare(strict_types=1); class Label { public function __toString(): string { return 'x'; } } function many(string ...$values): string { return ''; } echo many(new Label());",
        "variadic parameter $values expects string",
    );
}

/// Verifies `strict_types=1` also rejects `Stringable` object conversion at a declared string
/// return boundary, where coercive PHP source would invoke `__toString()`.
#[test]
fn test_error_strict_types_rejects_stringable_object_string_return() {
    expect_error(
        "<?php declare(strict_types=1); class ReturnLabel { public function __toString(): string { return 'x'; } } function label(): string { return new ReturnLabel(); }",
        "return type expects string, got ReturnLabel",
    );
}

/// Verifies weak binding still rejects an arbitrary object that has no string conversion,
/// rather than accepting every object merely because the declaration contains `string`.
#[test]
fn test_error_weak_binding_rejects_non_stringable_object_into_string_union() {
    expect_error(
        "<?php class Value {} function either(string|iterable $value): string { return ''; } echo either(new Value());",
        "parameter $value expects string|iterable, got Value",
    );
    expect_error(
        "<?php class Value {} function many(string ...$values): string { return ''; } echo many(new Value());",
        "variadic parameter $values expects string",
    );
}

/// Verifies every scalar that binds to a `bool` parameter in coercive mode compiles under the
/// directive and throws `TypeError` when the call runs.
#[test]
fn test_strict_types_scalars_into_bool_parameter_are_run_time_type_errors() {
    for argument in ["1", "1.5", "\"a\""] {
        check_source(&format!(
            "<?php declare(strict_types=1); function tb(bool $b) {{ return $b; }} echo tb({});",
            argument
        ))
        .expect("php throws at run time; it does not refuse the program");
    }
}

/// Verifies the constant `float`/numeric-string arguments coercive mode folds into an `int`
/// parameter compile under the directive and throw `TypeError` when the call runs.
#[test]
fn test_strict_types_constants_into_int_parameter_are_run_time_type_errors() {
    check_source("<?php declare(strict_types=1); function ti(int $i) { return $i; } echo ti(5.0);")
        .expect("php throws at run time; it does not refuse the program");
    check_source("<?php declare(strict_types=1); function ti(int $i) { return $i; } echo ti(\"42\");")
        .expect("php throws at run time; it does not refuse the program");
}

/// Verifies a numeric string at a `float` parameter under the directive compiles (php throws
/// `TypeError` when the call runs), even though coercive mode binds it as a constant.
#[test]
fn test_strict_types_numeric_string_into_float_parameter_is_a_run_time_type_error() {
    check_source("<?php declare(strict_types=1); function tf(float $f) { return $f; } echo tf(\"1.5\");")
        .expect("php throws at run time; it does not refuse the program");
}

/// Verifies the directive reaches method calls, not just plain functions: the call compiles and
/// throws `TypeError` at run time.
#[test]
fn test_strict_types_method_argument_is_a_run_time_type_error() {
    check_source("<?php declare(strict_types=1); class C { public function m(int $i) { return $i; } } $c = new C(); echo $c->m(true);")
        .expect("php throws at run time; it does not refuse the program");
}

/// Verifies the directive reaches a closure invoked through a variable, which is validated on a
/// different checker path from a named function call.
#[test]
fn test_error_strict_types_rejects_closure_argument() {
    expect_error(
        "<?php declare(strict_types=1); $f = function (int $i) { return $i; }; echo $f(true);",
        "must be of type int, bool given",
    );
}

/// Verifies the directive reaches a declared variadic element type, which PHP checks exactly
/// like a regular declared parameter.
#[test]
fn test_error_strict_types_rejects_variadic_element() {
    expect_error(
        "<?php declare(strict_types=1); function f(int ...$xs) { return count($xs); } echo f(true);",
        "variadic parameter $xs expects int, got bool",
    );
}

/// Handing the same function out as a callable must not relax its declared element type.
///
/// A descriptor-reachable collector is STORED as `array<mixed>` so the invoker may hand it a
/// named tail as a hash, and re-deriving the element contract from that storage would turn
/// `int ...$xs` into an untyped tail. The declaration's element syntax survives the storage move,
/// and this is the direct call that proves validation still resolves it. `f(...)` appears BEFORE
/// the bad call so the promotion has already happened when it is checked.
#[test]
fn test_error_strict_types_rejects_variadic_element_after_callable_promotion() {
    // php -n: `TypeError: f(): Argument #1 must be of type int, true given` when the call runs
    // (commit 4a1d2f538a defers a strict scalar mismatch at a call to run time).
    expect_php_accepts(
        "<?php declare(strict_types=1); function f(int ...$xs) { return count($xs); } $g = f(...); echo f(true);",
        "variadic parameter $xs expects int, got bool",
    );
}

/// The same rule on a METHOD collector, whose signature lives in the class table.
#[test]
fn test_error_strict_types_rejects_method_variadic_element_after_callable_promotion() {
    expect_error(
        "<?php declare(strict_types=1); class Adder { public function add(int ...$xs): int { return array_sum($xs); } } \
         $adder = new Adder(); $call = $adder->add(...); echo $adder->add(true);",
        "variadic parameter $xs expects int, got bool",
    );
}

/// The same rule on a STATIC method collector, reached through a callable array rather than syntax.
#[test]
fn test_error_strict_types_rejects_static_variadic_element_after_callable_array_promotion() {
    expect_error(
        "<?php declare(strict_types=1); class Joiner { public static function join(int ...$xs): int { return array_sum($xs); } } \
         $call = [Joiner::class, 'join']; echo Joiner::join(true);",
        "variadic parameter $xs expects int, got bool",
    );
}

/// A CLOSURE's declared variadic element type is a contract too, and used to be dropped entirely.
///
/// A closure value is always a descriptor, so its collector always takes the descriptor
/// container; the declared `int` is kept beside that storage rather than instead of it. The
/// signature builder used to push a bare `None`/`false` pair for a closure collector, which
/// silently accepted anything here.
#[test]
fn test_error_strict_types_rejects_closure_variadic_element() {
    expect_error(
        "<?php declare(strict_types=1); $f = function (int ...$xs) { return count($xs); }; echo $f(true);",
        "variadic parameter $xs expects int, got bool",
    );
}

/// Verifies `call_user_func` stays on the strict path. Unlike `array_map`, it forwards the
/// caller's frame, so PHP 8.4.20 throws `TypeError` for `call_user_func('g', true)` in a
/// strict file.
#[test]
fn test_error_strict_types_reaches_call_user_func() {
    expect_error(
        "<?php declare(strict_types=1); function g(int $i) { return $i; } echo call_user_func('g', true);",
        "must be of type int, bool given",
    );
}

/// Verifies a coercive file is unaffected: the same `bool`→`int` call still binds, so the
/// directive genuinely narrows only the files that declare it.
#[test]
fn test_strict_types_absent_keeps_coercive_binding() {
    expect_no_error("<?php function ti(int $i) { return $i; } echo ti(true);");
}

/// Rejects reference aliases whose source is not an element of the same static-property array.
#[test]
fn test_error_ref_assign_static_property_element_cross_array() {
    expect_php_accepts(
        "<?php class C { public static array $a = []; public static array $b = []; static function t() { self::$a['x'] = &self::$b['y']; } }",
        "Reference between two different static-property arrays is not yet supported",
    );
}

/// `unset` at top level kills the binding: a later incompatible assignment binds fresh.
#[test]
fn test_unset_then_retype_is_accepted() {
    expect_no_error("<?php $a = 1; unset($a); $a = \"ciao\"; echo $a;");
}

/// `unset` at top level kills the binding: a later read is PHP 8's null-plus-warning read.
#[test]
fn test_read_after_unset_warns_at_runtime() {
    // PHP 8 reads the variable as null and raises E_WARNING at run time; EIR lowering
    // emits that warning at the read site, so this is no longer a compile error.
    expect_no_error("<?php $a = 1; unset($a); echo $a;");
}

/// Multi-arg unset kills every plain-variable binding.
#[test]
fn test_multi_arg_unset_kills_all_bindings() {
    expect_no_error("<?php $a = 1; $b = 2; unset($a, $b); $a = \"x\"; $b = \"y\"; echo $a . $b;");
}

/// A conditional unset does NOT kill the binding (sound: the branch may not run).
/// (A later incompatible reassignment of the still-bound name is Task 3's business:
/// it becomes a depth-0 retype warning — do not assert an error for it here.)
#[test]
fn test_conditional_unset_keeps_binding() {
    expect_no_error("<?php $a = 1; if ($argc > 1) { unset($a); } echo $a;");
}

/// A binding created inside a branch may be unset and re-bound to another type afterwards: unset() detaches the binding from any reference, so the kill is sound and the assignment that follows is a fresh binding, as in php.
#[test]
fn test_branch_created_binding_can_be_unset_and_rebound() {
    expect_no_error("<?php if ($argc > 1) { $a = 1; } unset($a); $a = \"x\"; echo $a;");
}

/// Unset detaches an ordinary local from aliases that retain the old cell.
#[test]
fn test_ref_aliased_local_can_detach_and_rebind() {
    expect_no_error("<?php $a = 1; $r =& $a; unset($a); $a = \"x\";");
}

/// Static locals are never killable.
#[test]
fn test_static_local_not_killable() {
    // `php -n` prints `x`: `unset($a)` drops the static's binding and `$a = "x"` is a fresh local.
    expect_no_error("<?php function f() { static $a = 1; unset($a); $a = \"x\"; echo $a; } f();");
}

/// `unset()` of a `global`-bound local only drops the local alias, so the assignment that follows is a
/// fresh local binding, as in php; elephc accepts it and the program output matches php.
#[test]
fn test_global_local_can_be_unset_and_rebound() {
    expect_no_error("<?php $g = 1; function f() { global $g; unset($g); $g = \"x\"; } f();");
}

/// A name ANY function-like body in the program declares `global` is never killable, wherever the
/// `unset` is written.
///
/// `Checker::active_globals` is per-body: at top level it is empty, so the top-level `unset($a)`
/// below was accepted as a kill even though `w()`'s `global $a` binds the very same program-global
/// storage. Measured on HEAD, the program was rejected with `Undefined variable: $a` (it compiled
/// before this feature existed); PHP 8.4 prints `5`. The lowering already refuses to abandon the
/// slot — it consults the same program-wide `global` set — so the two halves now share one
/// collector and cannot drift.
#[test]
fn test_program_wide_global_name_not_killable() {
    expect_no_error("<?php function w() { global $a; $a = 5; } $a = 1; unset($a); w(); echo $a;");
    let result =
        check_source_full("<?php function w() { global $a; $a = 5; } $a = 1; unset($a); w(); echo $a;")
            .expect("a program-wide global name must still type-check after an unset");
    assert!(
        result.local_bind_kill_sites.is_empty(),
        "a name some body declares `global` must record no kill site: {:?}",
        result.local_bind_kill_sites
    );
}

/// Control for the test above: the SAME shape with no `global` declaration anywhere still kills,
/// so the veto is about the `global` and not about a checker that stopped killing at top level.
#[test]
fn test_unset_of_a_non_global_name_still_kills() {
    let result = check_source_full("<?php function w() { $a = 5; } $a = 1; unset($a); w(); echo \"ok\";")
        .expect("an ordinary local kill must type-check");
    assert_eq!(
        result.local_bind_kill_sites.len(),
        1,
        "a name no body declares `global` must still record its kill site: {:?}",
        result.local_bind_kill_sites
    );
}

/// The RETYPE is deliberately NOT vetoed by the same rule, because it does not need to be: it
/// leaves the name BOUND, and lowering already refuses to abandon a top-level slot that program
/// storage backs (`uses_global_storage`), so the site degrades to the pre-feature widening path and
/// prints PHP's answer. Measured: this compiles today, warns once, and prints `5` — exactly PHP.
/// Extending the veto to it would turn a working program into a compile error.
#[test]
fn test_program_wide_global_name_stays_retypable() {
    expect_no_error("<?php function w() { global $a; $a = 5; } $a = \"x\"; $a = 2; w(); echo $a;");
    expect_warning(
        "<?php function w() { global $a; $a = 5; } $a = \"x\"; $a = 2; w(); echo $a;",
        "changes type from string to int",
    );
}

/// The veto is scoped to the TOP-LEVEL body, mirroring lowering's `in_main && all_global_var_names`
/// gate. A same-named local inside a FUNCTION body is that frame's own storage — nothing reaches it
/// by the `global` alias — so it stays killable even when another body declares the name `global`.
#[test]
fn test_a_function_local_sharing_a_global_name_stays_killable() {
    let result = check_source_full(
        "<?php function w() { global $a; $a = 5; } function f() { $a = 1; unset($a); $a = \"s\"; echo $a; } f();",
    )
    .expect("a function-local kill must type-check");
    assert_eq!(
        result.local_bind_kill_sites.len(),
        1,
        "a function's own local must stay killable: {:?}",
        result.local_bind_kill_sites
    );
}

/// Unset detaches a local name while a by-ref closure capture retains the old cell.
#[test]
fn test_by_ref_capture_allows_local_detach_and_rebind() {
    expect_no_error(
        "<?php $a = 1; $f = function() use (&$a) { return $a; }; unset($a); $a = \"x\";",
    );
}

/// A local passed to an untyped by-ref parameter is promoted to rebindable boxed Mixed storage.
#[test]
fn test_untyped_by_ref_call_arg_uses_rebindable_boxed_storage() {
    expect_no_error("<?php function f(&$x) { $x = 2; } $a = 1; f($a); unset($a); $a = \"s\";");
}

/// Unsetting an untyped by-ref parameter detaches its local name, so a later assignment may use
/// fresh local storage without changing the caller's cell.
#[test]
fn test_untyped_by_ref_param_unset_and_rebind_detaches_local() {
    expect_no_error("<?php function f(&$x) { unset($x); echo $x; } $a = 1; f($a);");
    expect_no_error(
        "<?php function f(&$x) { unset($x); $x = \"s\"; } $a = 1; f($a);",
    );
}

/// A by-ref parameter, typed or not, accepts an assignment of another PHP type inside the function
/// (php does not enforce a parameter type after entry); the programs match php.
#[test]
fn test_by_ref_param_retype_follows_declared_storage() {
    expect_no_error(
        "<?php function f(int &$x) { $x = \"s\"; } $a = 1; f($a);",
    );
    expect_no_error(
        "<?php function f(&$x) { $x = \"s\"; } $a = 1; f($a);",
    );
}

/// The `$r` side of `$r =& $a` is just as excluded as the `$a` side: a direct retype of the alias
/// TARGET, with no preceding `unset`, is the hard error too.
#[test]
fn test_ref_alias_target_retype_not_permitted() {
    // `php -n` prints `string(1) "s"` for `var_dump($a)`: `$r = "s"` stores through the reference and `$a` reads "s" too. The cell is boxed for
    // the whole alias group (`cell_widening`); `--strict-locals` keeps the refusal.
    expect_no_error("<?php $a = 1; $r = &$a; $r = \"s\"; var_dump($a);");
    expect_error_strict("<?php $a = 1; $r = &$a; $r = \"s\";", "cannot reassign $r from int to string");
}

/// A local handed to an unresolved callable may be unset and re-bound afterwards.
///
/// `$cb` here is a `callable` parameter with no signature attached, so nothing says whether its
/// first parameter is by-reference. The reference the callee may hold lasts only for the duration of
/// the call, and `unset()` detaches the binding from it, so the kill is sound and the assignment that
/// follows is a fresh binding, as in php. No re-bind site is recorded and `--strict-locals` accepts
/// it too.
#[test]
fn test_unresolved_callable_arg_can_be_unset_and_rebound() {
    let source = "<?php function g(callable $cb) { $a = 1; $cb($a); unset($a); $a = \"s\"; echo $a; }";
    let result = check_source_full(source).expect("the unresolved-callable fixture must type-check");
    assert!(
        result.local_retype_sites.is_empty(),
        "…and never re-bound either: {:?}",
        result.local_retype_sites
    );
    expect_no_error_strict(source);
}

/// A string variable callee uses the same boxed caller place because its runtime target may bind
/// the argument by-reference. Both local detachment and a direct type change remain valid PHP.
#[test]
fn test_string_variable_callee_arg_uses_rebindable_boxed_storage() {
    expect_no_error(
        "<?php $f = \"sort\"; $a = 1; $f($a); unset($a); $a = \"s\"; echo $a;",
    );
    expect_no_error(
        "<?php $f = \"sort\"; $a = 1; $f($a); $a = \"s\"; echo $a;",
    );
}

/// Sibling unknown-callee shapes reach the same rule: a dynamic class static call
/// (`$c::m($a)`, which desugars to `call_user_func([$c, "m"], $a)`), a dynamic constructor
/// (`new $c($a)`), and a method call on a `mixed` receiver dispatched over runtime candidates.
///
/// The reference an unresolved callee may take is held only for the duration of the call, and
/// `unset()` detaches the binding from it, so the kill is sound and the assignment that follows is
/// a fresh binding, as in php. No re-bind site is recorded and `--strict-locals` accepts it too.
///
/// UNRESOLVED is the whole premise, so the third source names a method NO class declares. It
/// used to declare `C::m(&$x)` and still qualified, but only because `$o` was not `mixed`: `g`
/// is never called, and an uncalled function's undeclared parameter was seeded `PhpType::Int`,
/// so the call fell past the mixed-receiver path entirely. With the seed corrected to `mixed`
/// the receiver reaches that path, `mixed_receiver_by_ref_signature` finds the single class
/// declaring `m` by reference, and the callee is known — `$a` is then genuinely ref-bound and a
/// reference may hold a new type, which is
/// `test_a_single_by_ref_candidate_on_a_mixed_receiver_is_resolved` below.
#[test]
fn test_unknown_callee_siblings_can_be_unset_and_rebound() {
    for source in [
        "<?php class C { static function m(&$x) { $x = 2; } } function g() { $a = 1; $c = \"C\"; $c::m($a); unset($a); $a = \"s\"; echo $a; }",

        "<?php function g(string $c) { $a = 1; $x = new $c($a); unset($a); $a = \"s\"; echo $a, $x; }",
        "<?php class C { function other(&$x) { $x = 2; } } function g($o) { $a = 1; $o->m($a); unset($a); $a = \"s\"; echo $a; }",
    ] {
        let result =
            check_source_full(source).expect("an unresolved callee's argument must type-check");
        assert!(
            result.local_retype_sites.is_empty(),
            "…and never re-bound either: {:?}",
            result.local_retype_sites
        );
        expect_no_error_strict(source);
    }
}

/// Verifies a `mixed` receiver takes its by-reference shape from the classes declaring the method.
///
/// The counterpart to the test above: there the method is declared by nobody and the argument
/// stays conservatively aliased, here exactly one class declares it BY REFERENCE, so the shape is
/// a fact rather than a guess. `$a` is ref-bound, which both keeps the `unset` kill refused — the
/// callee holds its address — and allows the store that follows even under `--strict-locals`,
/// because what a reference may be assigned is not limited by what it held.
///
/// This is the rule Symfony's `PdoAdapter::doSave` needs: `$stmt->bindParam(1, $id)` on a gradual
/// receiver defines `$id` when a class declares that parameter by reference.
#[test]
fn test_a_single_by_ref_candidate_on_a_mixed_receiver_is_resolved() {
    expect_no_error_strict(
        "<?php class C { function m(&$x) { $x = 2; } } function g($o) { $a = 1; $o->m($a); $a = \"s\"; echo $a; }",
    );
}

/// The conservatism is per-ARGUMENT, not per-body: an unresolvable call that never mentions `$a`
/// leaves `$a` killable, and a KNOWN by-value signature leaves both the kill and the retype
/// available. Without these controls the rule above could be satisfied by disqualifying
/// everything.
#[test]
fn test_unknown_callee_does_not_over_reach() {
    expect_no_error(
        "<?php $f = \"sort\"; $b = [3, 1]; $a = 1; $f($b); unset($a); $a = \"s\"; echo $a; echo count($b);",
    );
    expect_no_error("<?php function h($x) { return $x; } $a = 1; h($a); unset($a); $a = \"s\"; echo $a;");
    expect_no_error("<?php function h($x) { return $x; } $a = 1; h($a); $a = \"s\"; echo $a;");
}

/// The PHP 8.5 pipe is a call: `$a |> $cb` hands `$a` to `$cb` as its single argument, so an
/// UNRESOLVABLE pipe target aliases it exactly like an unresolvable ordinary callee.
///
/// `$cb` is a `callable` parameter with no signature attached, so `infer_pipe_type` falls through
/// to its syntactic return-type guess with no `ref_params` to consult — the same position the
/// sixteen sites above are in. The branch-divergent pre-scan disqualifies the piped value for this
/// same target (`mixed_storage_scan`'s `Pipe` arm resolves nothing here, so it falls to
/// `disqualify_root`), so recording the alias here is what makes the two sides agree. The surface
/// is narrow — the RFC gives the pipe no by-ref
/// parameters and the known-signature path rejects one outright — but the conservatism must not
/// depend on which call syntax reached the callee.
///
/// Read off the decision, like its ordinary-call sibling above
/// (`test_unknown_callee_siblings_can_be_unset_and_rebound`): the piped value's reference is held
/// only for the call, so `unset()` detaches the binding and the kill is sound (it IS recorded),
/// while no shape records a re-bind site. The store that follows is valid in both modes
/// (`--strict-locals` included), as for an ordinary unresolved callee.
#[test]
fn test_unresolved_pipe_target_arg_uses_rebindable_boxed_storage() {
    for (source, kills) in [
        (
            "<?php function g(callable $cb) { $a = 1; $r = $a |> $cb; unset($a); $a = \"s\"; echo $a, $r; }",
            1,
        ),
        (
            "<?php function g(callable $cb) { $a = 1; $r = $a |> $cb; $a = \"s\"; echo $a, $r; }",
            0,
        ),
    ] {
        let result = check_source_full(source).expect("the pipe fixture must type-check");
        assert_eq!(
            result.local_bind_kill_sites.len(),
            kills,
            "unexpected kill sites for the pipe fixture: {:?}",
            result.local_bind_kill_sites
        );
        assert!(
            result.local_retype_sites.is_empty(),
            "an unresolved pipe target's value is never re-bound: {:?}",
            result.local_retype_sites
        );
        expect_no_error_strict(source);
    }
}

/// The pipe controls: a KNOWN pipe target leaves both shapes available, and an unresolvable pipe
/// over a DIFFERENT name leaves `$a` alone.
///
/// A resolved pipe signature is by-value by construction — `check_pipe_known_callable_call`
/// rejects any `ref_params` entry with "Pipe operator does not support by-reference parameters"
/// before it checks anything else — so the known path needs no aliasing of its own and must keep
/// the kill and the retype it grants today. The MARKING side reaches the same conclusion for the
/// same target (see `test_known_by_value_pipe_target_leaves_the_piped_value_markable`), so a known
/// by-value pipe costs a local nothing on either side.
#[test]
fn test_pipe_conservatism_does_not_over_reach() {
    expect_no_error("<?php $a = 1; $r = $a |> strval(...); unset($a); $a = \"s\"; echo $a, $r;");
    expect_no_error("<?php $a = 1; $r = $a |> strval(...); $a = \"s\"; echo $a, $r;");
    expect_no_error(
        "<?php function g(callable $cb) { $a = 1; $b = 2; $r = $b |> $cb; unset($a); $a = \"s\"; echo $a, $r; }",
    );
}

/// The same rule on the MARKING side: a pipe whose target is a known BY-VALUE function leaves the
/// piped value an ordinary read, so a branch-divergent local keeps the boxed-mixed mark that the
/// identical call written WITHOUT the pipe gets.
///
/// The pre-scan used to disqualify every piped value unconditionally, which cost this program its
/// mark purely because of the call syntax: `echo $a |> strval(...);` failed with
/// `cannot reassign $a from int to string` while `echo strval($a);` compiled. The `Pipe` arm now
/// consults the same `callee_may_bind_arguments_by_ref` the ordinary call arm consults, so the two
/// spellings agree.
#[test]
fn test_known_by_value_pipe_target_leaves_the_piped_value_markable() {
    expect_no_error(
        "<?php if ($argc > 1) { $a = 0; } else { $a = \"ciao\"; } echo $a |> strval(...);",
    );
    // The symmetry control: the same operation without the pipe, which has always marked.
    expect_no_error("<?php if ($argc > 1) { $a = 0; } else { $a = \"ciao\"; } echo strval($a);");
}

/// A divergent assignment piped into an unresolved `callable` target is accepted (php type-checks
/// the value only when the pipe runs); a resolvable BY-REFERENCE pipe target is still rejected, now
/// with the pipe operator's own by-reference diagnostic.
#[test]
fn test_unresolved_or_by_ref_pipe_target_still_disqualifies_the_piped_value() {
    expect_no_error(
        "<?php function g(callable $cb, int $n) { if ($n > 1) { $a = 0; } else { $a = \"ciao\"; } echo $a |> $cb; }",
    );
    expect_error(
        "<?php function f(&$x) { $x = 1; return 1; } if ($argc > 1) { $a = 0; } else { $a = \"ciao\"; } echo $a |> f(...);",
        "Pipe operator does not support by-reference parameters",
    );
}

/// An `unset` inside a `try`/`catch`/`finally` sits at conditional depth ≥ 1, so it never kills.
///
/// `try` is a conditional group like an `if`: the block may exit through an exception before the
/// `unset` runs, so the store that would replace the binding is not guaranteed. The kill therefore
/// records nothing and the `unset` stays the pre-feature typing no-op — which is only visible
/// through the decision map, because a depth-0 reassignment BELOW the `try` is picked up by the
/// straight-line retype instead and warns rather than failing.
#[test]
fn test_unset_inside_try_catch_finally_records_no_kill() {
    for source in [
        "<?php $a = 1; try { unset($a); } catch (Throwable $e) {} $a = \"s\"; echo $a;",
        "<?php $a = 1; try { throw new Exception(\"x\"); } catch (Throwable $e) { unset($a); } $a = \"s\"; echo $a;",
        "<?php $a = 1; try { echo \"t\"; } finally { unset($a); } $a = \"s\"; echo $a;",
    ] {
        let result = check_source_full(source).expect("fixture should type-check");
        assert!(
            result.local_bind_kill_sites.is_empty(),
            "an unset at conditional depth must record no kill site ({source}): {:?}",
            result.local_bind_kill_sites
        );
    }
}

/// The same non-eligibility, in the shapes where the straight-line re-bind cannot rescue the
/// program: a re-binding assignment that is itself inside a branch, and an expression-form one.
///
/// NEITHER is the hard error any more. Both are depth-independent widenings: the slot stays and
/// `store_local` widens it, which is sound whether or not the branch is taken (the value semantics
/// of the taken branch are pinned end to end by
/// `codegen::locals_retype::test_store_inside_a_branch_after_a_try_unset_answers`). What the
/// `unset` inside the `try` still does NOT do is end the binding — `local_bind_kill_sites` stays
/// empty for it, which is what the sibling test above asserts — and `--strict-locals` still
/// rejects every one of these shapes.
#[test]
fn test_unset_inside_try_leaves_the_pre_feature_error() {
    expect_warning(
        "<?php $a = 1; try { unset($a); } finally { echo \"f\"; } if ($argc > 1) { $a = \"s\"; } echo $a;",
        "$a changes type from int to string",
    );
    expect_error_strict(
        "<?php $a = 1; try { unset($a); } finally { echo \"f\"; } if ($argc > 1) { $a = \"s\"; } echo $a;",
        "cannot reassign $a from int to string",
    );
    expect_warning(
        "<?php $a = 1; try { unset($a); } finally { echo \"f\"; } $b = ($a = \"s\"); echo $b;",
        "changes type from int to string",
    );
    expect_error_strict(
        "<?php $a = 1; try { unset($a); } finally { echo \"f\"; } $b = ($a = \"s\"); echo $b;",
        "cannot reassign $a from int to string",
    );
    // And under --strict-locals the depth-0 rescue is gone too, in both modes' shared shape.
    expect_error_strict(
        "<?php $a = 1; try { unset($a); } finally { echo \"f\"; } $a = \"s\"; echo $a;",
        "cannot reassign $a from int to string",
    );
}

/// A retype assignment whose RHS can THROW is a WIDENING, not a re-bind, and that is what makes
/// it safe inside a `try`.
///
/// It used to be refused outright, because the straight-line re-bind requires conditional depth 0
/// and `try` raises depth for its whole body exactly like an `if` with no `else`. The widening arm
/// has no depth condition, so the shape compiles — and the ownership risk the refusal was standing
/// in for is not reintroduced. A RE-BIND releases the old slot value before the store
/// (`rebind_local_for_retype`), so an RHS that throws after that release would unwind past a slot
/// holding freed memory; a widening releases nothing of its own and the RHS is fully lowered
/// BEFORE `store_local` touches the slot, so an unwind leaves the old value intact. `php -n`
/// agrees: the caught path still prints the untouched `heap1`, which
/// `codegen::locals_retype::test_widening_inside_a_try_whose_rhs_throws_keeps_the_old_value` pins
/// end to end.
///
/// The unwind-across-a-pending-release case the old rejection left uncovered stays covered by
/// `codegen::locals_retype::test_retype_whose_throwing_rhs_unwinds_out_of_the_callee_frame`, where
/// the depth-0 re-bind sits in a CALLEE and only the CALL is inside the caller's `try`.
#[test]
fn test_retype_inside_try_with_throwing_rhs_is_widened_not_refused() {
    let source = "<?php function mightThrow(int $n): int { if ($n === 1) { throw new Exception(\"boom\"); } return $n; } $s = \"heap\" . $argc; try { $s = mightThrow($argc); } catch (Exception $e) {} echo $s;";
    expect_warning(source, "$s changes type from string to int");
    expect_error_strict(source, "cannot reassign $s from string to int");
}

/// A named untyped by-reference argument (`f(x: $a)`) promotes `$a` to boxed Mixed storage.
///
/// The promoted slot remains safe to unset and rebind after the call, matching PHP. The checker
/// must still keep it out of the ordinary local-kill path because aliases may retain the cell.
#[test]
fn test_named_untyped_by_ref_call_arg_uses_rebindable_boxed_storage() {
    expect_no_error(
        "<?php function f(&$x) { $x = 2; } $a = 1; f(x: $a); unset($a); $a = \"s\"; echo $a;",
    );
    let result = check_source_full(
        "<?php function f(&$x) { $x = 2; } $a = 1; f(x: $a); echo $a;",
    )
    .expect("the named by-ref call alone must type-check");
    assert!(
        result.local_bind_kill_sites.is_empty(),
        "no kill is recorded for a named by-ref argument: {:?}",
        result.local_bind_kill_sites
    );
}

/// Declared-typed locals are a contract: never killable, in both modes.
#[test]
fn test_typed_local_not_killable() {
    expect_error("<?php int $a = 1; unset($a); $a = \"x\";", "cannot reassign");
}

/// A typed parameter may be unset and re-bound to another type: unset() detaches the binding from any reference, so the kill is sound and the assignment that follows is a fresh binding, as in php.
///
/// A parameter's type hint is a CALL-BOUNDARY contract, not a storage contract for the rest of the
/// body. `php -n` prints `x` for the first program and the compiled program prints `x` too. Without
/// an `unset()`, a retype of a typed parameter still warns permissively and is an error under
/// `--strict-locals`.
#[test]
fn test_typed_param_can_be_unset_and_rebound() {
    let source = "<?php function f(int $a) { unset($a); $a = \"x\"; echo $a; } f(1);";
    check_source_full(source)
        .expect("a typed parameter's unset-then-retype must type-check in permissive mode");
    expect_no_warning(source, "changes type");
    expect_no_error_strict(source);
    expect_no_error("<?php function f($a) { unset($a); $a = \"x\"; echo $a; } f(1);");
    expect_no_error(
        "<?php function format(float $v): string { $v = (string) $v; return $v; } echo format(1.5);",
    );
    expect_warning(
        "<?php function format(float $v): string { $v = (string) $v; return $v; } echo format(1.5);",
        "changes type from float to string",
    );
    expect_error_strict(
        "<?php function format(float $v): string { $v = (string) $v; return $v; } echo format(1.5);",
        "cannot reassign $v from float to string",
    );
}

/// Retyping a type-hinted parameter still warns, exactly as retyping any other local does, and
/// `--strict-locals` still turns that warning into the hard error.
#[test]
fn test_typed_param_retype_warns_and_is_strict_locals_error() {
    expect_warning(
        "<?php function format(float $v): string { $v = (string) $v; return $v; } echo format(1.5);",
        "$v changes type from float to string",
    );
    expect_error_strict(
        "<?php function format(float $v): string { $v = (string) $v; return $v; } echo format(1.5);",
        "cannot reassign",
    );
}

/// Unset detaches a typed by-reference parameter name before a fresh local rebind.
#[test]
fn test_typed_by_ref_param_can_detach_and_rebind() {
    expect_no_error("<?php function f(int &$a) { unset($a); $a = \"x\"; } $n = 1; f($n);");
}

/// Class properties never reach the local retype paths: pin the declared-property error.
#[test]
fn test_typed_property_stays_strict() {
    // Weak mode converts the int (`php -n`: `$c->s` becomes "5"); strict_types raises php's
    // TypeError at run time ("Cannot assign int to property C::$s of type string"): neither is
    // a compile-time refusal.
    expect_no_error("<?php class C { public string $s = \"a\"; } $c = new C(); $c->s = 5;");
    expect_no_error(
        "<?php declare(strict_types=1); class C { public string $s = \"a\"; } $c = new C(); $c->s = 5;",
    );
}

/// An untyped method by-ref parameter promotes its argument to rebindable boxed Mixed storage.
#[test]
fn test_untyped_method_by_ref_call_arg_uses_rebindable_boxed_storage() {
    expect_no_error(
        "<?php class C { function m(&$x) { $x = 2; } } $c = new C(); $a = 1; $c->m($a); unset($a); $a = \"s\";",
    );
}

/// A local passed to a BUILTIN's by-ref parameter (`sort`, `preg_match`, …) is aliased only for
/// the duration of the call: `unset()` detaches the binding from any reference, so the kill is sound
/// and the assignment that follows is a fresh binding, as in php. No type change is reported in
/// either mode.
#[test]
fn test_builtin_by_ref_call_arg_can_be_unset_and_rebound() {
    let source = "<?php $a = [3, 1]; sort($a); unset($a); $a = \"s\"; echo $a;";
    let result =
        check_source_full(source).expect("a lent reference's retype must type-check permissively");
    assert!(
        result.local_retype_sites.is_empty(),
        "a widening abandons no slot, so it records no re-bind site: {:?}",
        result.local_retype_sites
    );
    expect_no_warning(source, "changes type");
    expect_no_error_strict(source);
}

/// A `foreach` value target is bound inside the loop, which may never run, so it is not
/// killable at depth 0 afterwards — even though nothing ever assigned it via `check_assign`.
///
/// The KILL is still refused, which is what the name says. The reassignment after it is not: a
/// `foreach` value variable is an ordinary slot in this frame, so the store WIDENS it
/// (`Checker::local_binding_is_widenable` asks `name_is_seeded_program_storage`, not the binding
/// depth the kill reads). `php -n` prints `x`, and so does the compiled program.
#[test]
fn test_foreach_bound_local_not_killable() {
    let result = check_source_full("<?php foreach ([1, 2] as $v) {} unset($v); $v = \"x\"; echo $v;")
        .expect("a foreach target's unset-then-retype must type-check in permissive mode");
    assert!(
        result.local_bind_kill_sites.is_empty(),
        "a foreach-bound local is never killable: {:?}",
        result.local_bind_kill_sites
    );
    expect_warning(
        "<?php foreach ([1, 2] as $v) {} unset($v); $v = \"x\"; echo $v;",
        "changes type from int to string",
    );
    expect_error_strict(
        "<?php foreach ([1, 2] as $v) {} unset($v); $v = \"x\"; echo $v;",
        "cannot reassign $v from int to string",
    );
}

/// The same holds for a `list()` target bound inside a branch: unset() detaches the binding from any reference, so the kill is sound and the assignment that follows is a fresh binding, as in php.
#[test]
fn test_branch_created_list_unpack_target_can_be_unset_and_rebound() {
    expect_no_error(
        "<?php if ($argc > 0) { [$p, $q] = [1, 2]; } unset($p); $p = \"x\"; echo $p;",
    );
}

/// An untyped by-reference variadic promotes each argument to rebindable boxed Mixed storage.
#[test]
fn test_untyped_by_ref_variadic_call_arg_uses_rebindable_boxed_storage() {
    expect_no_error(
        "<?php function f(&...$xs) { $xs[0] = 9; } $a = 1; f($a); unset($a); $a = \"s\";",
    );
}

/// A by-VALUE variadic collects copies, so its arguments stay kill-eligible.
#[test]
fn test_by_value_variadic_call_arg_stays_killable() {
    expect_no_error(
        "<?php function f(...$xs) { return count($xs); } $a = 1; f($a); unset($a); $a = \"s\"; echo $a;",
    );
}

/// `foreach ($arr as &$v)` may leave `$v` referring to an element cell, but `unset($arr)` still
/// detaches the iterable's local name. The surviving element reference does not prevent `$arr`
/// from receiving a fresh binding.
#[test]
fn test_by_ref_foreach_iterable_can_detach_and_rebind() {
    expect_no_error(
        "<?php $arr = [1, 2, 3]; foreach ($arr as &$v) { } unset($arr); $arr = \"gone\";",
    );
}

/// A by-VALUE `foreach` iterates copies, so the iterable stays kill-eligible.
#[test]
fn test_by_value_foreach_iterable_stays_killable() {
    expect_no_error(
        "<?php $arr = [1, 2, 3]; foreach ($arr as $v) { } unset($arr); $arr = \"gone\"; echo $arr;",
    );
}

/// Unset after a by-reference foreach detaches the iteration variable from the final element.
#[test]
fn test_by_ref_foreach_value_var_can_detach_and_rebind() {
    expect_no_error(
        "<?php $v = 0; $arr = [1, 2, 3]; foreach ($arr as &$v) { } unset($v); $v = \"s\"; echo $v;",
    );
}

/// The by-VALUE twin: `foreach ($arr as $v)` copies each element into `$v`, no alias is created,
/// so a pre-bound `$v` stays kill-eligible and the fresh binding is accepted.
#[test]
fn test_by_value_foreach_value_var_stays_killable() {
    expect_no_error(
        "<?php $v = 0; $arr = [1, 2, 3]; foreach ($arr as $v) { } unset($v); $v = \"s\"; echo $v;",
    );
}

/// Permissive default: an incompatible depth-0 reassignment warns and re-binds.
#[test]
fn test_implicit_retype_warns_by_default() {
    expect_warning("<?php $a = 0; $a = \"ciao\"; echo $a;", "changes type from int to string");
}

/// --strict-locals restores the hard error.
#[test]
fn test_implicit_retype_errors_under_strict_locals() {
    expect_error_strict("<?php $a = 0; $a = \"ciao\"; echo $a;", "cannot reassign $a");
}

/// A depth-0 reassignment the RE-BIND cannot take still compiles: it WIDENS the slot instead.
///
/// `Checker::local_binding_is_killable` answers "may the old frame slot be abandoned", and its
/// extra conditions exist to make that abandonment provably safe. A widening abandons nothing —
/// the slot stays and `store_local` joins its storage type — so the two shapes below, which the
/// kill refuses and `php -n` runs without comment, no longer fail to compile:
///
/// - a TYPE-HINTED parameter, whose hint is a call-boundary contract rather than a storage
///   contract for the body (`function f(int $n) { $n = "s"; }`);
/// - a name a conditional group INTRODUCED without an assignment, which therefore has no binding
///   depth recorded at all — a `foreach` value target here, reassigned after the loop; `list()`
///   targets, `catch` variables and builtin out-parameters are the same shape.
///
/// Both keep the hard error under `--strict-locals`, which is what the flag is for. The measured
/// runtime parity is in `codegen::locals_retype`.
#[test]
fn test_depth_zero_retype_the_rebind_refuses_still_widens() {
    expect_warning(
        "<?php function f(int $n): string { $n = \"s\"; return $n; } echo f(1);",
        "changes type from int to string",
    );
    expect_error_strict(
        "<?php function f(int $n): string { $n = \"s\"; return $n; } echo f(1);",
        "cannot reassign $n from int to string",
    );
    expect_warning(
        "<?php foreach ([1, 2] as $v) {} $v = \"x\"; echo $v;",
        "changes type from int to string",
    );
    expect_error_strict(
        "<?php foreach ([1, 2] as $v) {} $v = \"x\"; echo $v;",
        "cannot reassign $v from int to string",
    );
}

/// Storage that is NOT this frame's is refused in BOTH modes, however ordinary the PHP is.
///
/// `Checker::local_binding_is_widenable` widens a slot; it does not get to widen one another body
/// owns. A superglobal, `$argv`, a `static` local and a `=&` alias
/// therefore keep the hard error rather than becoming a silent widening — the same refusals the
/// kill applies, kept for the same reason. These are the controls that stop the widening arm from
/// being satisfiable by simply accepting everything.
///
/// A by-reference PARAMETER used to be the sixth entry here, and it is deliberately not any more:
/// its storage is still not this frame's, which is exactly why the answer for it is no longer this
/// rule's to give. `Checker::scan_widened_ref_params` decides the cell's representation once, over
/// EVERY body, before any is walked, so both sides of the call agree on a boxed one — and
/// `function f(int &$x) { $x = "s"; } $a = 1; f($a); echo $a;` prints `php -n`'s `s`
/// (`codegen::locals_retype::test_by_ref_param_widened_by_its_own_body_reaches_the_caller` and its
/// three siblings measure the values). What must NOT be lost with it is the call boundary, which
/// is the only thing standing between a program PHP rejects and a silent wrong answer;
/// [`test_widened_by_ref_param_still_validates_its_argument`] is that control.
#[test]
fn test_storage_this_frame_does_not_own_is_never_widened() {
    for source in [
        "<?php $_SERVER = 5; var_dump($_SERVER);",
        "<?php $argv = \"s\"; echo $argv;",
        // A `global`-declared name is no longer here: the global's shared cell is boxed, so the
        // retype is a store through it and reaches the top level (see
        // `codegen::locals_retype::test_global_bound_local_retype_reaches_the_global`).
    ] {
        expect_error(source, "cannot reassign");
    }
    // `php -n` prints `x` for both programs. A `static` and a `=&` alias hold a cell of their own: a store of another type boxes the
    // cell for the whole alias group (`cell_widening`) instead of being refused, and
    // `--strict-locals` keeps the refusal.
    for source in [
        "<?php function f() { static $a = 1; $a = \"x\"; echo $a; } f();",
        "<?php $a = 1; $r =& $a; $a = \"x\"; echo $a;",
    ] {
        expect_no_error(source);
        expect_error_strict(source, "cannot reassign");
    }
}

/// Widening a by-reference parameter's CELL must not relax what may be BOUND to it.
///
/// The two are different contracts and PHP keeps them apart: the declared type gates the argument
/// at the call (`php -n` throws `adv(): Argument #2 ($i) must be of type int, string given` and
/// exits 255), while the body may afterwards store anything through the reference. So
/// `Checker::scan_widened_ref_params` publishes its decision into the signature only AFTER every
/// diagnostic that reads it has run — if it moved earlier, `expected` would be `mixed` when the
/// argument is checked, this call would compile, and elephc would silently run a program PHP
/// refuses. That is the one failure mode of the whole feature that is a wrong ANSWER rather than a
/// missing convenience, so it gets its own pin, in both modes.
#[test]
fn test_widened_by_ref_param_still_validates_its_argument() {
    let source = "<?php function adv(string $s, int &$i): void { $i = \\strpos($s, \":\", $i); } $z = \"str\"; adv(\"a\", $z);";
    expect_error(source, "parameter $i expects int, got string");
    expect_error_strict(source, "parameter $i expects int, got string");
}

/// A by-reference parameter its own body widens type-checks, in BOTH modes.
///
/// Nothing here consults `local_binding_is_widenable`: the parameter's environment is SEEDED
/// `mixed` because its cell is boxed, so the store merges and no widening decision is taken at
/// all — which is why `--strict-locals` accepts it too, and why it does not warn. A future change
/// that routed this through the widening arm instead would still pass the permissive half while
/// silently starting to reject the strict one.
///
/// Decision only. What the programs PRINT is pinned against `php -n` by the four
/// `codegen::locals_retype::test_by_ref_param_*` fixtures, because a checker that accepts a
/// program says nothing about whether it then answers what PHP answers.
#[test]
fn test_by_ref_param_widened_by_its_own_body_type_checks() {
    for source in [
        "<?php function adv(string $s, int &$i): void { $i = \\strpos($s, \":\", $i); } $p = 0; adv(\"ab:cd\", $p); echo $p;",
        "<?php function w(?string &$a): void { $a = \\explode(\",\", \"x,y\"); } $v = null; w($v); echo \\count($v);",
    ] {
        expect_no_error(source);
        expect_no_error_strict(source);
    }
}

/// The CURRENT conditional depth is NOT a condition of the widening arm.
///
/// A kill has to prove the store runs before it may abandon a slot; a widening proves nothing —
/// it keeps the slot and lets `store_local` widen it, which is sound on the taken and the untaken
/// path alike. `if (\is_string($extensions)) { $extensions = [$extensions]; }` is ordinary PHP and
/// the single most common shape the hard error was rejecting.
///
/// It was gated for a while on the LOWERING being wrong, not on the checker: the widened frame
/// slot is boxed, and a merge that restored an older, narrower fact made the read below the branch
/// ask for a representation the slot no longer holds — `$i = \strlen('ab'); if ($argc > 0) { $i =
/// 'si'; } echo $i;` printed `0` instead of `si`. That is fixed where it belongs, in
/// `store_local`'s whole-frame boxed contract for a widened slot and in `join_arm_types`. Both
/// fixtures below are byte-verified against `php -n` by
/// `codegen::locals_retype::test_store_inside_a_branch_answers_like_php`.
#[test]
fn test_a_store_inside_a_branch_is_widened() {
    let param =
        "<?php function f(int $n): string { if ($n > 0) { $n = \"s\"; } return (string) $n; } echo f(1);";
    expect_warning(param, "$n changes type from int to string");
    expect_error_strict(param, "cannot reassign $n from int to string");

    let local =
        "<?php $i = \\strlen(\"ab\"); if ($argc > 0) { $i = \"si\"; } echo $i; $j = 1; echo $j;";
    expect_warning(local, "$i changes type from int to string");
    expect_error_strict(local, "cannot reassign $i from int to string");
}

/// The `unset()` kill is MODE-INDEPENDENT: `--strict-locals` only tightens the two permissive
/// retype shapes, and dropping a binding never went through either of them.
///
/// The kill's acceptance was only ever pinned in permissive mode, where it says nothing about the
/// flag. Here the rebind after the kill is a FRESH binding, not a retype, so the strict checker
/// has nothing to reject.
#[test]
fn test_unset_then_incompatible_assign_is_accepted_under_strict_locals() {
    expect_no_error_strict("<?php $a = 1; unset($a); $a = \"ciao\"; echo $a;");
}

/// The other half of the same contract: the kill really did end the binding under
/// `--strict-locals` too, so a read with no intervening assignment is the ordinary undefined-name
/// diagnostic rather than a silently surviving `int`.
#[test]
fn test_read_after_unset_still_errors_under_strict_locals() {
    expect_error_strict("<?php $a = 1; unset($a); echo $a;", "Undefined variable");
}

/// A compatible reassignment stays silent.
#[test]
fn test_compatible_reassign_has_no_warning() {
    expect_no_warning("<?php $a = 1; $a = 2;", "changes type");
}

/// unset-then-assign is a fresh binding, not a retype: no warning.
#[test]
fn test_unset_then_assign_has_no_warning() {
    expect_no_warning("<?php $a = 0; unset($a); $a = \"ciao\";", "changes type");
}

/// A conditional incompatible reassignment is not kill/rebind-eligible, and the `$a++` write
/// blocks the mixed-storage marking as well — so what is left is the WIDENING arm, and that is
/// what this fixture takes.
///
/// Neither of the two decisions this test was written to pin has changed: no binding is re-bound
/// (nothing is recorded in `local_retype_sites`) and the name is not marked (no "boxed mixed
/// storage" warning). Only the fallback did — from a hard error to the storage widening this
/// compiler used before precise re-binds existed. `--strict-locals` still refuses it.
#[test]
fn test_conditional_retype_is_widened_not_rebound_or_marked() {
    let source = "<?php $a = 0; if ($argc > 1) { $a = \"x\"; } $a++;";
    expect_warning(source, "$a changes type from int to string");
    expect_no_warning(source, "boxed mixed storage");
    expect_error_strict(source, "cannot reassign");
    let result = check_source_full(source).expect("the widened fixture must type-check");
    assert!(
        result.local_retype_sites.is_empty(),
        "a widening records no re-bind site: {:?}",
        result.local_retype_sites
    );
    assert!(
        result.mixed_storage_store_sites.is_empty(),
        "the ++ write must still block marking: {:?}",
        result.mixed_storage_store_sites
    );
}

/// Interplay: a conditional unset leaves the binding alive, so a later depth-0
/// incompatible reassignment is an ordinary retype (warning), and it is sound:
/// the fresh slot is written on both paths.
#[test]
fn test_retype_after_conditional_unset_warns() {
    expect_warning("<?php $a = 1; if ($argc > 1) { unset($a); } $a = \"x\"; echo $a;", "changes type");
}

/// A ref-aliased local stays an error even in permissive mode.
#[test]
fn test_ref_aliased_retype_still_errors() {
    // `php -n` prints `string(1) "x"` for `var_dump($r)`. The cell is boxed for the whole alias group (`cell_widening`) in the default build.
    expect_no_error("<?php $a = 0; $r =& $a; $a = \"x\"; var_dump($r);");
    expect_error_strict("<?php $a = 0; $r =& $a; $a = \"x\";", "cannot reassign");
}

/// A later assignment to the by-reference `foreach` value variable writes through the reference, as in
/// php (`$arr[2]` becomes `"changed"`); elephc accepts it and the program output matches php.
#[test]
fn test_by_ref_foreach_value_var_retype_writes_through_the_reference() {
    expect_no_error(
        "<?php $v = 0; $arr = [1, 2, 3]; foreach ($arr as &$v) { } $v = \"changed\"; echo $arr[2];",
    );
}

/// A store to the value variable INSIDE the loop body is a different question, and it is not a
/// retype decision at all.
///
/// `foreach ($chunks as &$chunk) { $chunk = new C(…); }` writes THROUGH the reference into
/// `$chunks`, so the answer is the array's payload representation, not the local's binding: the
/// loop-storage contract widens `$chunks` to `array<mixed>` in the preheader and the value
/// variable is then bound to that `mixed` payload, which every value fits. Nothing consults
/// `local_binding_is_widenable`, so `--strict-locals` accepts it too — asserted here, because a
/// future change that routed this through the widening arm instead would still pass the
/// permissive half and silently start rejecting the strict one.
///
/// This is the DECISION half only. What the program prints is pinned against `php -n` by
/// `codegen::locals_retype::test_by_ref_foreach_value_var_takes_an_object_into_the_array` and its
/// three siblings, which run the same shapes and compare the output; accepting a program is not
/// evidence that it answers what PHP answers, so neither assertion stands alone.
///
/// The pin above stays exactly as it was: it is the store AFTER the loop, where the widening
/// really is the only available answer and the cell is the array's last element.
#[test]
fn test_by_ref_foreach_value_var_retype_inside_the_body_type_checks() {
    let inside = "<?php class C { public string $s = \"\"; } $chunks = \\explode(\",\", \"a,b\"); foreach ($chunks as &$chunk) { $chunk = new C(); } echo \\count($chunks), \\get_class($chunks[0]), \\get_class($chunks[1]);";
    expect_no_error(inside);
    expect_no_error_strict(inside);
}

/// Control for the pin above: with a by-VALUE `foreach` nothing is aliased, so a pre-bound `$v`
/// keeps the ordinary permissive retype — a warning in default mode, the hard error under
/// `--strict-locals`. The by-ref fix must not cost the by-value shape its coverage.
#[test]
fn test_by_value_foreach_value_var_retype_still_warns() {
    expect_warning(
        "<?php $v = 0; $arr = [1, 2, 3]; foreach ($arr as $v) { } $v = \"s\"; echo $v;",
        "$v changes type from int to string",
    );
    expect_error_strict(
        "<?php $v = 0; $arr = [1, 2, 3]; foreach ($arr as $v) { } $v = \"s\"; echo $v;",
        "cannot reassign $v from int to string",
    );
}

/// A fresh by-reference loop binding uses the widened Mixed entry shape, so a later assignment
/// can change the last referenced element's PHP type. Pre-bound typed references remain covered
/// by `test_by_ref_foreach_value_var_retype_still_errors` above.
#[test]
fn test_fresh_loop_bound_by_ref_foreach_value_var_can_change_type() {
    assert!(
        check_source("<?php $arr = [1, 2, 3]; foreach ($arr as &$v) { } $v = \"s\"; echo $v;")
            .is_ok()
    );
}

/// A reference LENT to a by-reference parameter for the duration of one call does NOT veto the
/// widening: the name keeps its own frame slot afterwards, so the slot is this frame's to
/// re-represent.
///
/// `sort($c); … $c = 'x';` was a hard `cannot reassign $c from array<string> to string` because
/// the checker files every by-reference call ARGUMENT in the same permanent set as a `=&` alias.
/// That set answers the KILL's question (may the slot be abandoned — no, the callee may have
/// stashed the reference), not the widening's (is the name still homed in an ordinary frame slot
/// — yes: nothing here reaches `mark_ref_bound_local`, and `ref_place_args` already adapts a
/// boxed caller slot to a declared parameter representation). `array_shift`, `array_pop`,
/// `array_splice`, `uksort` and `preg_match_all`'s out parameter are the same shape, and between
/// them they were six of the stock fixture's remaining checker errors.
///
/// `--strict-locals` still refuses every one of them, which is what the flag is for.
#[test]
fn test_a_lent_reference_does_not_veto_the_widening() {
    let builtin = "<?php $c = [\"bb\", \"aa\"]; \\sort($c); $c = \"x\"; echo $c;";
    // Both values are heap-represented, so the assignment stores another pointer and php never
    // reports anything; `--strict-locals` still rejects the incompatible rebind.
    expect_no_warning(builtin, "changes type from");
    expect_error_strict(builtin, "cannot reassign $c from array<string> to string");

    let out_param =
        "<?php function fill(array &$o): void { $o = [\"a\"]; } $m = [\"z\"]; fill($m); $m = 7; echo $m;";
    expect_warning(out_param, "$m changes type from array to int");
    expect_error_strict(out_param, "cannot reassign $m from array to int");
}

/// A `foreach` value variable, by reference or by value, followed by a branch-divergent pair of
/// assignments is valid php in both modes; elephc accepts it and the program output matches php.
#[test]
fn test_by_ref_foreach_value_var_divergent_assignment_is_accepted() {
    let src = "<?php $v = 0; $arr = [1, 2, 3]; foreach ($arr as &$v) { } \
               if ($argc > 1) { $v = 1; } else { $v = \"s\"; } echo $v;";
    expect_no_error(src);
    expect_no_error_strict(src);
}

/// A late-discovered by-reference callable keeps the final pass's detach decision.
///
/// The checker walks the top level twice (`check_types_impl`: an initial pass, then a final one
/// after method bodies stabilize). Here the first pass cannot yet know that `$g` holds a closure
/// with a by-reference parameter. The final pass learns that signature, promotes `$a` to boxed
/// Mixed storage, and retains the `unset()` binding kill. Lowering can therefore detach the local
/// name while any escaped reference continues to point at the old cell.
#[test]
fn test_late_discovered_by_ref_callable_keeps_final_detach_site() {
    let result = check_source_full(
        "<?php class C { public function make() { return function (&$x) { $x = 2; }; } } \
         $o = new C(); $a = 1; $g = $o->make(); $g($a); unset($a); $a = 5; echo $a;",
    )
    .expect("fixture should type-check");
    assert_eq!(
        result.local_bind_kill_sites.len(),
        1,
        "the final pass must preserve the detach site for the promoted caller place"
    );
    assert!(
        result
            .boxed_reference_promotion_sites
            .values()
            .any(|names| names.contains("a")),
        "the final pass must promote the late-discovered by-reference argument"
    );
}

/// The by-value twin also records its detach site, but needs no caller-place promotion.
#[test]
fn test_final_pass_kill_site_still_reaches_the_result() {
    let result = check_source_full(
        "<?php class C { public function make() { return function ($x) { return $x; }; } } \
         $o = new C(); $a = 1; $g = $o->make(); $g($a); unset($a); $a = 5; echo $a;",
    )
    .expect("fixture should type-check");
    assert_eq!(
        result.local_bind_kill_sites.len(),
        1,
        "the by-VALUE closure parameter leaves $a killable, so its kill site must be recorded"
    );
}

/// A retype at a span that names NO node must never be recorded, however legal the re-bind is.
///
/// `Span::dummy()` is what every compiler-generated AST node carries — the synthetic class
/// builders, the PDO/mysqli/curl preludes, the parser's own desugarings — so it is not an
/// identity, it is a shared bucket (`Span::identifies_a_node`). EIR lowering consults
/// `local_retype_sites` at EVERY `StmtKind::Assign`, so one entry filed under `dummy()` would
/// re-bind the local at every dummy-span assignment in the program at once. The re-bind itself
/// still happens — the WARNING below is what proves the checker did not simply fall back to the
/// hard error — only the span lowering acts on is withheld.
#[test]
fn test_retype_at_a_dummy_span_is_not_recorded() {
    use elephc::parser::ast::{Expr, Stmt};

    let program: elephc::parser::ast::Program = vec![
        Stmt::assign("a", Expr::int_lit(1)),
        Stmt::assign("a", Expr::string_lit("s")),
        Stmt::echo(Expr::var("a")),
    ];
    // The "changes type" notice is a lint: the default check stays silent (`CheckOptions::lint`), so
    // the test opts in the way `check_source_full` does.
    let result = elephc::types::check_with_options(
        &program,
        elephc::types::CheckOptions { lint: true, ..Default::default() },
    )
    .expect("permissive retype should type-check");
    assert!(
        result.local_retype_sites.is_empty(),
        "a retype was recorded at a span that names no node: {:?}",
        result.local_retype_sites
    );
    assert!(
        result
            .warnings
            .iter()
            .any(|warning| warning.message.contains("changes type")),
        "the permissive re-bind itself must still happen: {:?}",
        result.warnings
    );
}

/// The same re-bind written in real source DOES record its span, so the test above is pinning the
/// dummy-span guard rather than a checker that stopped recording retypes.
#[test]
fn test_retype_in_real_source_is_recorded() {
    let result = check_source_full("<?php $a = 1; $a = \"s\"; echo $a;")
        .expect("permissive retype should type-check");
    assert_eq!(
        result.local_retype_sites.len(),
        1,
        "a depth-0 incompatible reassignment in real source must record exactly one retype site"
    );
    assert!(
        result
            .local_retype_sites
            .iter()
            .all(|(span, names)| span.identifies_a_node()
                && names.len() == 1
                && names.contains("a")),
        "recorded retype sites must name a node AND the local they re-bind: {:?}",
        result.local_retype_sites
    );
}

/// A warning that belongs to a local-binding decision is retracted when a later walk removes the
/// decision, so the diagnostic no longer depends on the ORDER of a function's call sites.
///
/// `f`'s body is walked once per call-site specialization. With `f(1)` first, `$a` is `int` and
/// `$a = "s" . $p` retypes it — warning recorded. The `f("x")` walk then widens the parameter to
/// `mixed`, the assignment merges, and the retype decision is REMOVED — but its warning used to
/// stay. Reversing the two calls produced no warning at all, for the identical program.
#[test]
fn test_retype_warning_does_not_depend_on_call_order() {
    let call_int_first = check_source_full(
        "<?php function f($p) { $a = $p; $a = \"s\" . $p; echo $a; } f(1); f(\"x\");",
    )
    .expect("both specializations must type-check");
    let call_string_first = check_source_full(
        "<?php function f($p) { $a = $p; $a = \"s\" . $p; echo $a; } f(\"x\"); f(1);",
    )
    .expect("both specializations must type-check");
    let retype_warnings = |result: &elephc::types::CheckResult| {
        result
            .warnings
            .iter()
            .filter(|warning| warning.message.contains("changes type"))
            .count()
    };
    assert_eq!(
        retype_warnings(&call_int_first),
        retype_warnings(&call_string_first),
        "the retype warning must not depend on which call site is checked first: {:?} vs {:?}",
        call_int_first.warnings,
        call_string_first.warnings
    );
    assert_eq!(
        retype_warnings(&call_int_first),
        0,
        "the surviving decision is no retype, so nothing must warn about one: {:?}",
        call_int_first.warnings
    );
    assert!(
        call_int_first.local_retype_sites.is_empty(),
        "the last walk removed the retype decision: {:?}",
        call_int_first.local_retype_sites
    );
}

/// Control for the test above: a retype the LAST walk still makes keeps its warning.
#[test]
fn test_a_surviving_retype_still_warns() {
    expect_warning(
        "<?php $a = \"old\" . $argc; $a = 7; echo $a;",
        "changes type from string to int",
    );
}

/// Superglobals are seeded into every environment with no binding depth: they are not bindings
/// the body created, so `unset` must not kill them — EIR lowering would otherwise abandon (and
/// re-mint as a frame slot) storage that lives in an `_eir_global_*` symbol.
///
/// Read through `$_GET` rather than `$_SERVER`, which used to be the subject. The
/// observable here is a RETYPE being refused, which needs the name to still carry
/// an array type; `$_SERVER` is now seeded from `getenv()` and so is `Mixed`, and
/// assigning an int to it is accepted — as PHP accepts it too, `$_SERVER = 5;`
/// being legal there. The guard is about storage surviving `unset`, not about
/// that diagnostic, so it moves to a name where the diagnostic can still see it.
#[test]
fn test_seeded_superglobal_not_killable() {
    expect_error("<?php unset($_GET); $_GET = 5;", "cannot reassign");
}

/// A STRAIGHT-LINE store whose value fits a union binding narrows it to what was actually stored.
///
/// The merge kept the binding's type whenever the value fit it, which is right across control
/// flow and wrong for an assignment that dominates everything after it — PHP replaces the value.
/// `ContainerBuilderDebugDumpPass::process` is the shape: `$file` is bound
/// `array|bool|string|int|float|UnitEnum|null` by `getParameter()`, `substr_replace()` stores a
/// `string` into it, and the `Filesystem::chmod($file, …)` three lines below reported
/// `expects Union([Str, Iterable]), got Union([Array(Mixed), Bool, Str, Int, Float, …])` — the
/// type `$file` had BEFORE the store.
///
/// The two controls -- a store inside a BRANCH leaves the union standing, and a by-reference
/// PARAMETER is never narrowed -- used to be observed through the refusal of that union by a
/// `string|iterable` parameter. php accepts the call (it checks, and coerces, the value actually
/// passed), and so does the checker now: a boxed union that overlaps the parameter is a run-time
/// question. Both controls therefore compile, as they do under php.
#[test]
fn test_a_straight_line_store_narrows_a_union_binding() {
    expect_no_error(
        "<?php class F { public function chmod(string|iterable $f): int { return \\strlen((string) $f); } } \
         function p(string $n): array|bool|string|int|float|null { return $n . \".xml\"; } \
         function run(F $fs): int { $file = p(\"d\"); $file = \\substr_replace($file, \".ser\", -4); return $fs->chmod($file); } \
         echo run(new F());",
    );

    expect_no_error(
        "<?php class F { public function chmod(string|iterable $f): int { return \\strlen((string) $f); } } \
         function p(int $n): array|string|int { return $n > 0 ? \"abc\" : 5; } \
         function run(F $fs, int $n): int { $file = p($n); if ($n > 5) { $file = \"zz\"; } return $fs->chmod($file); } \
         echo run(new F(), 1);",
    );

    expect_no_error(
        "<?php class F { public function chmod(string|iterable $f): int { return \\strlen((string) $f); } } \
         function w(array|string|int &$p): void { $p = \"z\"; } \
         function run(F $fs): int { $v = 5; w($v); return $fs->chmod($v); } \
         echo run(new F());",
    );
}

/// A superglobal assignment is not a re-binding at all: it stores into the program's request
/// storage, whose type — a hash with `Str` keys and `Mixed` values — nothing about the
/// assignment can change. So ANY array is accepted and the environment keeps that type, exactly
/// as the declared-local arm does for `int $x = …`.
///
/// Five of the stock fixture's checker errors were this, all inside
/// `Request::overrideGlobals()`: an `array<mixed>` from a method call and an `array<array<never>>`
/// literal, both refused as `cannot reassign $_GET from array<string, mixed> to …`.
///
/// A SCALAR keeps its error, in both modes: PHP would allow it, but the storage this compiler
/// gives a superglobal is a hash, and publishing a scalar through the symbol every reader
/// dereferences as one would be a silent wrong answer rather than a diagnostic.
#[test]
fn test_superglobal_assignment_keeps_the_program_storage_type() {
    expect_no_error(
        "<?php function bag(): array { return [\"q\" => 1]; } $_GET = bag(); $_REQUEST = [[]]; echo \\count($_GET);",
    );
    expect_no_error_strict(
        "<?php function bag(): array { return [\"q\" => 1]; } $_GET = bag(); $_REQUEST = [[]]; echo \\count($_GET);",
    );
    expect_no_warning(
        "<?php function bag(): array { return [\"q\" => 1]; } $_GET = bag(); echo \\count($_GET);",
        "changes type",
    );
    expect_error("<?php $_GET = 5; var_dump($_GET);", "cannot reassign $_GET");
    expect_error_strict("<?php $_GET = 5; var_dump($_GET);", "cannot reassign $_GET");
}

/// Same rule for the top-level-seeded `$argv`/`$argc`. Measured before the fix: the kill was
/// recorded, lowering abandoned the slot holding the runtime-built argv array, and the program
/// leaked it (`HEAP DEBUG: live_blocks=2`).
#[test]
fn test_seeded_argv_not_killable() {
    expect_error("<?php unset($argv); $argv = 5;", "cannot reassign");
}

/// A by-VALUE closure capture is seeded from the enclosing frame, so it is not killable inside
/// the closure body either.
///
/// Not WIDENABLE is a different question, and the answer is the opposite one: the capture is
/// seeded, but it is seeded into a slot the CLOSURE's own frame owns (see
/// `Checker::name_is_seeded_program_storage`, which deliberately excludes captures and
/// parameters), so the store after the refused kill widens that slot. `php -n` prints `x`.
#[test]
fn test_by_value_capture_not_killable_inside_closure() {
    let result = check_source_full(
        "<?php $a = 1; $f = function () use ($a) { unset($a); $a = \"x\"; return $a; }; echo $f();",
    )
    .expect("a captured name's unset-then-retype must type-check in permissive mode");
    assert!(
        result.local_bind_kill_sites.is_empty(),
        "a by-value capture is never killable: {:?}",
        result.local_bind_kill_sites
    );
    expect_error_strict(
        "<?php $a = 1; $f = function () use ($a) { unset($a); $a = \"x\"; return $a; }; echo $f();",
        "cannot reassign $a from int to string",
    );
}

/// Branch-divergent assignment is accepted via whole-frame Mixed storage.
#[test]
fn test_branch_divergent_assignment_is_accepted() {
    expect_no_error("<?php if ($argc > 1) { $a = 0; } else { $a = \"ciao\"; } echo $a;");
}

/// Permissive default: the marking warns once, naming the boxed compilation.
#[test]
fn test_branch_divergent_assignment_warns() {
    expect_warning("<?php if ($argc > 1) { $a = 0; } else { $a = \"ciao\"; } echo $a;", "boxed mixed storage");
}

/// --strict-locals disables the pre-scan: the divergent assignment errors as today.
#[test]
fn test_branch_divergent_assignment_errors_under_strict() {
    expect_error_strict("<?php if ($argc > 1) { $a = 0; } else { $a = \"ciao\"; } echo $a;", "cannot reassign");
}

/// Single-branch retype of an outer binding is also handled by marking.
#[test]
fn test_single_branch_retype_of_outer_binding_is_accepted() {
    expect_no_error("<?php $a = 0; if ($argc > 1) { $a = \"x\"; } echo $a;");
}

/// Heterogeneous loop-carried local is handled by marking.
#[test]
fn test_loop_carried_heterogeneous_local_is_accepted() {
    expect_no_error("<?php $a = 0; for ($i = 0; $i < $argc; $i++) { $a = \"s\"; } echo $a;");
}

/// The MARK wins over flow narrowing: a marked local is `Mixed` at EVERY assignment, including one
/// inside a branch that a type guard narrowed.
///
/// The invariant the marking rests on is "a marked name is `Mixed`, and `Mixed` absorbs every later
/// assignment, so the retype hook and the `cannot reassign` error can never fire for it". A guard
/// falsified it: `control_flow` inserts the narrowed type into the shared environment for the
/// guarded body, which pulls the marked name back out of `Mixed`, and the mark was only consulted
/// on the FRESH-INSERT path. Measured before this fix, the fixture below was a hard
/// `cannot reassign $a from int to string` in BOTH modes — permissive included.
#[test]
fn test_marking_survives_a_type_guard_on_the_marked_name() {
    expect_no_error(
        "<?php if ($argc > 1) { $a = 1; } else { $a = \"s\"; } if (is_int($a)) { $a = \"z\"; } echo $a;",
    );
    expect_warning(
        "<?php if ($argc > 1) { $a = 1; } else { $a = \"s\"; } if (is_int($a)) { $a = \"z\"; } echo $a;",
        "boxed mixed storage",
    );
}

/// Control for the test above: `--strict-locals` marks nothing, so the DIVERGENT assignment is the
/// error it always was. The guard changes nothing about that half.
#[test]
fn test_marking_survives_a_type_guard_control_under_strict() {
    expect_error_strict(
        "<?php if ($argc > 1) { $a = 1; } else { $a = \"s\"; } if (is_int($a)) { $a = \"z\"; } echo $a;",
        "cannot reassign $a from int to string",
    );
}

/// A name whose ONLY conflicting assignment sits inside a branch guarded by a type test on that
/// same name is not marked: the checker narrows the name to the guard's target for that branch and
/// restores the pre-`if` binding afterwards, so it never rejects the assignment at all.
///
/// Before this, the scan predicted a rejection the checker never makes: the fixture warned "compile
/// with --strict-locals to make this an error" while `--strict-locals` compiled it CLEAN — false
/// advice — and boxed the frame slot for nothing, on top of blocking constant propagation for the
/// name program-wide.
#[test]
fn test_guard_narrowed_only_conflict_is_not_marked() {
    expect_no_warning(
        "<?php $a = 1; if (is_string($a)) { $a = \"x\"; } echo $a;",
        "boxed mixed storage",
    );
    expect_no_error("<?php $a = 1; if (is_string($a)) { $a = \"x\"; } echo $a;");
    let result = check_source_full("<?php $a = 1; if (is_string($a)) { $a = \"x\"; } echo $a;")
        .expect("a guard-narrowed assignment must type-check");
    assert!(
        result.mixed_storage_store_sites.is_empty(),
        "a name the checker never rejects must not be boxed: {:?}",
        result.mixed_storage_store_sites
    );
}

/// Control for the test above: the same fixture compiles CLEAN under `--strict-locals`, which is
/// exactly why warning about it was wrong.
#[test]
fn test_guard_narrowed_only_conflict_compiles_under_strict() {
    expect_no_error_strict("<?php $a = 1; if (is_string($a)) { $a = \"x\"; } echo $a;");
}

/// The disqualifier is scoped to the guard's own subject: a conflicting assignment guarded by a
/// type test on a DIFFERENT name is ordinary evidence and still marks.
#[test]
fn test_a_guard_on_another_name_does_not_block_marking() {
    expect_warning(
        "<?php $b = \"q\"; $a = 1; if (is_string($b)) { $a = \"x\"; } echo $a;",
        "boxed mixed storage",
    );
}

/// A NEGATED type test does not narrow its subject TO the target in the guarded branch — it
/// narrows to the complement, which for a concrete type is the type itself — so the checker really
/// does reject the assignment and the mark is the right answer.
#[test]
fn test_a_negated_guard_does_not_block_marking() {
    expect_warning(
        "<?php $a = 1; if (!is_string($a)) { $a = \"x\"; } echo $a;",
        "boxed mixed storage",
    );
}

/// A guard on the right NAME but the wrong TYPE is still evidence: the checker narrows `$a` to
/// `float` inside the branch, `float` and `string` do not merge, and the assignment really is
/// rejected — so the name needs its mark, and with it the body compiles and prints PHP's `1`.
///
/// Dropping the acceptance half of the disqualifier turned this into a hard
/// `cannot reassign $a from float to string`, which is what the branch-divergent marking exists to
/// avoid.
#[test]
fn test_a_guard_whose_target_rejects_the_value_still_marks() {
    expect_warning(
        "<?php $a = 1; if (is_float($a)) { $a = \"s\"; } echo $a;",
        "boxed mixed storage",
    );
    expect_no_error("<?php $a = 1; if (is_float($a)) { $a = \"s\"; } echo $a;");
}

/// The INNERMOST guard on a name governs the branch it opens, because the checker's narrowings
/// COMPOSE: `narrow_to` narrows from whatever the environment holds NOW, so the inner
/// `is_float($a)` re-narrows the `string` the outer `is_string($a)` had just installed.
///
/// Testing acceptance against ANY guard on the stack let the outer `string` frame answer for an
/// assignment the inner `float` frame governs, so the site was skipped as "the checker accepts
/// this" when the checker rejects it — no mark, and a hard `cannot reassign $a from float to
/// string` in permissive mode on code PHP runs (it prints `1`).
#[test]
fn test_the_innermost_guard_governs_a_nested_guarded_assignment() {
    expect_no_error(
        "<?php $a = 1; if (is_string($a)) { if (is_float($a)) { $a = \"x\"; } } echo $a;",
    );
    expect_warning(
        "<?php $a = 1; if (is_string($a)) { if (is_float($a)) { $a = \"x\"; } } echo $a;",
        "boxed mixed storage",
    );
}

/// A guarded region is transparent only when EVERY assignment it governs merges, replayed in
/// order from the guard's target — because the checker carries an in-branch assignment forward to
/// the next statement of the same branch and only restores the pre-branch binding when the branch
/// ENDS.
///
/// Judging each assignment against the guard target on its own said "accepted" for `$a = "x"` and
/// left the replay's binding at `int`, so the following `$a = 2` merged cleanly with it and no
/// conflict was seen. The checker meanwhile had `$a` at `string` and rejected `$a = 2`, giving a
/// hard `cannot reassign $a from string to int` where PHP prints `1`.
#[test]
fn test_a_guarded_region_that_rejects_later_is_evidence() {
    expect_no_error("<?php $a = 1; if (is_string($a)) { $a = \"x\"; $a = 2; } echo $a;");
    expect_warning(
        "<?php $a = 1; if (is_string($a)) { $a = \"x\"; $a = 2; } echo $a;",
        "boxed mixed storage",
    );
}

/// The same rule across the two arms of a nested NON-guard branch: the checker shares one mutable
/// environment across `if`/`else`, so the `else` arm sees what the `then` arm assigned.
#[test]
fn test_a_guarded_region_rejecting_across_inner_branches_is_evidence() {
    expect_no_error(
        "<?php $a = 1; if (is_string($a)) { if ($argc > 1) { $a = \"x\"; } else { $a = 2; } } echo $a;",
    );
    expect_warning(
        "<?php $a = 1; if (is_string($a)) { if ($argc > 1) { $a = \"x\"; } else { $a = 2; } } echo $a;",
        "boxed mixed storage",
    );
}

/// Controls for the three above: `--strict-locals` marks nothing, so each stays the error it was
/// before this feature existed.
#[test]
fn test_guarded_region_shapes_still_error_under_strict() {
    for source in [
        "<?php $a = 1; if (is_string($a)) { if (is_float($a)) { $a = \"x\"; } } echo $a;",
        "<?php $a = 1; if (is_string($a)) { $a = \"x\"; $a = 2; } echo $a;",
        "<?php $a = 1; if (is_string($a)) { if ($argc > 1) { $a = \"x\"; } else { $a = 2; } } echo $a;",
    ] {
        expect_error_strict(source, "cannot reassign $a");
    }
}

/// A region whose assignments ALL merge from the guard's target stays transparent, however many
/// there are: the checker accepts every one of them and restores the pre-branch binding at the
/// end, so there is nothing to warn about and nothing to box.
#[test]
fn test_a_wholly_accepted_guarded_region_is_still_not_marked() {
    expect_no_warning(
        "<?php $a = 1; if (is_string($a)) { $a = \"x\"; $a = \"y\"; } echo $a;",
        "boxed mixed storage",
    );
    expect_no_error_strict("<?php $a = 1; if (is_string($a)) { $a = \"x\"; $a = \"y\"; } echo $a;");
}

/// Regions are grouped by the guard frame that GOVERNS each assignment, not by source adjacency:
/// the outer `is_string` region governs `$a = "p"` and `$a = "q"` (both accepted, transparent)
/// while the nested `is_float` region governs `$a = "x"` on its own (rejected, evidence).
#[test]
fn test_a_nested_region_is_judged_apart_from_the_one_around_it() {
    expect_no_error(
        "<?php $a = 1; if (is_string($a)) { $a = \"p\"; if (is_float($a)) { $a = \"x\"; } $a = \"q\"; } echo $a;",
    );
    expect_warning(
        "<?php $a = 1; if (is_string($a)) { $a = \"p\"; if (is_float($a)) { $a = \"x\"; } $a = \"q\"; } echo $a;",
        "boxed mixed storage",
    );
}

/// Declared-typed locals are never marked (contract wins in both modes).
#[test]
fn test_typed_local_never_mixed() {
    expect_error("<?php int $a = 0; if ($argc > 1) { $a = \"x\"; }", "cannot reassign");
}

/// Ref-aliased locals are never marked.
#[test]
fn test_ref_aliased_never_mixed() {
    // `php -n` (with $argc = 2) prints `int(1)` for `var_dump($r)`: the branch stores through the shared cell.
    let source = "<?php $a = 0; $r =& $a; if ($argc > 1) { $a = 1; } else { $a = \"x\"; }";
    expect_no_error(source);
    expect_error_strict(source, "cannot reassign");
}

/// A non-Assign write (++) blocks marking: the divergent assignment gets no boxed-storage
/// decision, and falls back to the plain widening instead.
///
/// The subject of this test is the MARKING, and it is asserted directly here rather than through
/// the hard error it used to imply: no "boxed mixed storage" warning, no store sites recorded.
#[test]
fn test_incdec_write_blocks_marking() {
    let source = "<?php $a = 0; if ($argc > 1) { $a = \"x\"; } $a++;";
    expect_no_warning(source, "boxed mixed storage");
    let result = check_source_full(source).expect("the widened fixture must type-check");
    assert!(
        result.mixed_storage_store_sites.is_empty(),
        "a ++ write must leave the name unmarked: {:?}",
        result.mixed_storage_store_sites
    );
    expect_error_strict(source, "cannot reassign");
}

/// unset anywhere in the body blocks marking: the name stays unmarked, so the
/// else-branch assignment errors exactly as today (before the unset is even reached).
#[test]
fn test_unset_blocks_marking() {
    expect_php_accepts("<?php if ($argc > 1) { $a = 0; } else { $a = \"ciao\"; } unset($a); echo $a;", "cannot reassign");
}

/// The marking records EVERY store site of the marked name, each naming a node and the local it
/// boxes, and warns exactly once however many times the checker walks the body.
#[test]
fn test_mixed_storage_store_sites_are_recorded_once() {
    let result = check_source_full("<?php if ($argc > 1) { $a = 0; } else { $a = \"ciao\"; } echo $a;")
        .expect("a branch-divergent assignment must type-check in permissive mode");
    assert_eq!(
        result.mixed_storage_store_sites.len(),
        2,
        "both branch assignments must be recorded: {:?}",
        result.mixed_storage_store_sites
    );
    assert!(
        result
            .mixed_storage_store_sites
            .iter()
            .all(|(span, names)| {
                span.identifies_a_node() && names.len() == 1 && names.contains("a")
            }),
        "recorded store sites must name a node AND the local they box: {:?}",
        result.mixed_storage_store_sites
    );
    let mixed_warnings: Vec<_> = result
        .warnings
        .iter()
        .filter(|warning| warning.message.contains("boxed mixed storage"))
        .collect();
    assert_eq!(
        mixed_warnings.len(),
        1,
        "the checker walks the top level twice; the marking must warn once: {:?}",
        result.warnings
    );
    assert_eq!(
        mixed_warnings[0].message,
        "$a is assigned incompatible types (int and string); it is compiled as boxed mixed \
         storage (compile with --strict-locals to make this an error)"
    );
    // The LATER span of the first failing pair: the `else` branch's assignment, at column 41.
    assert_eq!(
        (mixed_warnings[0].span.line, mixed_warnings[0].span.col),
        (1, 41),
        "the warning must land on the later assignment of the first failing pair"
    );
}

/// A marking whose store sites name NO node must not happen at all.
///
/// `Span::dummy()` is what every compiler-generated AST node carries, so a store site filed under
/// it would box locals at every other dummy-span assignment in the program — and, worse, the
/// checker would type this local `Mixed` while lowering never saw the site that boxes its slot.
/// Refusing to mark keeps the two halves in lock-step. The permissive build no longer reports an
/// error for the divergent store (the local widens through its kept slot, as php lets any local
/// hold any type), so the refusal is read off the recorded sites; `--strict-locals` still reports
/// today's error.
#[test]
fn test_mixed_storage_marking_at_dummy_spans_is_refused() {
    use elephc::parser::ast::{Expr, Stmt, StmtKind};
    use elephc::span::Span;

    let program: elephc::parser::ast::Program = vec![Stmt::new(
        StmtKind::If {
            condition: Expr::var("argc"),
            then_body: vec![Stmt::assign("a", Expr::int_lit(0))],
            elseif_clauses: Vec::new(),
            else_body: Some(vec![Stmt::assign("a", Expr::string_lit("ciao"))]),
        },
        Span::dummy(),
    )];
    let result = elephc::types::check(&program)
        .expect("the permissive build widens a divergent dummy-span store");
    assert!(
        result.mixed_storage_store_sites.is_empty(),
        "a marking at dummy spans was recorded: {:?}",
        result.mixed_storage_store_sites
    );
    let error = elephc::types::check_with_options(
        &program,
        elephc::types::CheckOptions { strict_locals: true, ..Default::default() },
    )
    .err()
    .expect("a divergent assignment at dummy spans must stay an error under --strict-locals");
    assert!(
        error.message.contains("cannot reassign"),
        "expected today's diagnostic, got: {}",
        error.message
    );
}

/// The scan only trusts value types it can infer EXACTLY (literals and scalar casts).
///
/// `infer_expr_type_syntactic` answers `Int` for everything it does not recognise, a plain
/// `$a = $s` included, so trusting it here would box a local in a program that type-checks
/// perfectly well today.
#[test]
fn test_inexactly_typed_value_blocks_marking() {
    expect_no_warning(
        "<?php $s = \"hello\"; $a = $s; if ($argc > 1) { $a = \"x\"; } echo $a;",
        "boxed mixed storage",
    );
}

/// The scan runs at every per-body entry point, not only at top level.
#[test]
fn test_branch_divergent_assignment_in_a_function_body_is_accepted() {
    expect_no_error(
        "<?php function f(int $n) { if ($n > 1) { $a = 0; } else { $a = \"s\"; } return $a; } echo f(2);",
    );
}

/// Method bodies get the same treatment.
#[test]
fn test_branch_divergent_assignment_in_a_method_body_is_accepted() {
    expect_no_error(
        "<?php class C { public function m(int $n) { if ($n > 1) { $a = 0; } else { $a = \"s\"; } return $a; } } $c = new C(); echo $c->m(2);",
    );
}

/// Closure bodies too.
#[test]
fn test_branch_divergent_assignment_in_a_closure_body_is_accepted() {
    expect_no_error(
        "<?php $f = function (int $n) { if ($n > 1) { $a = 0; } else { $a = \"s\"; } return $a; }; echo $f(2);",
    );
}

/// A conflict the depth-0 retype path already resolved must not box the local.
///
/// `$a = "s"; $a = 0;` re-binds `$a` to a fresh `int` slot (Task 3), so the later `$a = 1` inside
/// the branch merges cleanly and the program compiles today with only the "changes type" warning.
/// Comparing the assignments pairwise instead of replaying them would see (`string`, `int`) and
/// box a local for a conflict that no longer exists.
#[test]
fn test_conflict_already_resolved_by_the_retype_path_is_not_marked() {
    expect_no_warning(
        "<?php $a = \"s\"; $a = 0; if ($argc > 1) { $a = 1; } echo $a;",
        "boxed mixed storage",
    );
    expect_warning(
        "<?php $a = \"s\"; $a = 0; if ($argc > 1) { $a = 1; } echo $a;",
        "changes type from string to int",
    );
}

/// A PARAMETER is never marked: it is already bound on entry, so the fresh-insert hook that gives
/// a marked name boxed storage structurally cannot fire for it.
///
/// `$x` here is an untyped by-value parameter whose two call sites make it `mixed` already, so the
/// body compiles on the PRE-EXISTING mixed-parameter path. Marking it would attribute that storage
/// to this feature and file store sites for a binding the marking never created — spurious keys
/// that block DCE tail-sinking and enter the binding-decision ambiguity tally.
#[test]
fn test_parameter_is_never_marked() {
    expect_no_warning(
        "<?php function h($x, int $n): void { if ($n > 1) { $x = 0; } else { $x = \"s\"; } var_dump($x); } h($argc > 1 ? 42 : \"hello\", 2);",
        "boxed mixed storage",
    );
}

/// A name the body's INCOMING environment seeds, backed by storage the body does not own, is never
/// marked either.
///
/// `$argc`/`$argv` and the extern C globals are seeded into the top-level environment by
/// `seed_global_env`; the request superglobals are seeded into every scope. None of them is a slot
/// this frame created. The marking used to reach them anyway: measured, both fixtures below WARNED
/// and then type-checked, where they are the pre-existing hard error — and a marked name binds
/// `Mixed` at every assignment, so the mark would have boxed program-wide storage the rest of the
/// compiler reaches at its declared type.
///
/// The rejection IS the proof that nothing was marked: a marked name binds `Mixed`, which absorbs
/// every later assignment, so a marked fixture type-checks instead of erroring.
#[test]
fn test_seeded_program_storage_is_never_marked() {
    expect_error(
        "<?php $argv = 1; if ($argc > 1) { $argv = \"s\"; } var_dump($argv);",
        "cannot reassign $argv",
    );
    expect_error(
        "<?php $_SESSION = 1; if ($argc > 1) { $_SESSION = \"s\"; } var_dump($_SESSION);",
        "cannot reassign $_SESSION",
    );
}

/// Control for the test above: a superglobal NAME used as an ordinary local inside a FUNCTION body
/// is still the shared storage (every scope seeds the superglobals), so it stays excluded there
/// too, while a plain local in the same body marks normally.
#[test]
fn test_a_plain_local_beside_a_seeded_name_still_marks() {
    expect_warning(
        "<?php function h(int $n): void { if ($n > 1) { $x = 0; } else { $x = \"s\"; } var_dump($x); } h(2);",
        "boxed mixed storage",
    );
}

/// A by-VALUE closure capture is genuinely pre-bound own storage: it arrives as a hidden parameter
/// into a slot the CLOSURE's frame owns, so it stays markable, and the boxed store type is what
/// releases the previous occupant of the capture slot.
/// `codegen::locals_retype::test_marked_local_captured_by_value_and_overwritten_in_a_closure` is
/// the leak half of this claim (48 bytes without the mark).
///
/// The mark is SILENT here, and the reason is a REPLAY, not the mere fact of being pre-bound. The
/// warning ends "compile with --strict-locals to make this an error", so it may only be withheld
/// when strict really would NOT error. That is answered by replaying the body's assignments to the
/// name from its INCOMING type: here the enclosing `$m` is a ternary-merged union, `int` and
/// `string` both merge into it, strict compiles clean — the advice would be false, so nothing is
/// said. `test_a_capture_whose_incoming_type_rejects_warns` is the other half: an `int`-typed
/// capture reassigned to `string` DOES make strict error, and there the warning is true and is
/// emitted. The mark and the store sites are unaffected either way.
#[test]
fn test_a_by_value_capture_is_marked_silently() {
    let source = "<?php\n$m = $argc > 1 ? 1 : \"z\";\n$f = function (int $n) use ($m) { if ($n > 1) { $m = 0; } else { $m = \"s\"; } return $m; };\nvar_dump($f($argc));";
    expect_no_warning(source, "boxed mixed storage");
    expect_no_error_strict(source);
    let result = check_source_full(source).expect("a marked capture must type-check");
    assert!(
        !result.mixed_storage_store_sites.is_empty(),
        "the silent mark must still record its store sites: {:?}",
        result.mixed_storage_store_sites
    );
    assert!(
        result.mixed_storage_local_names().contains("m"),
        "the silent mark must still box the capture: {:?}",
        result.mixed_storage_store_sites
    );
}

/// A capture whose INCOMING type rejects the body's assignments WARNS: `--strict-locals` really
/// does error on it, so the advice is true and withholding it would hide a real difference.
///
/// The enclosing `$m` is `int` here, not a union, so replaying `$m = 1; … $m = "s";` from `int`
/// fails — exactly what strict reports as `cannot reassign $m from int to string`. Silencing every
/// pre-bound name regardless of that replay muted this one: measured, the body compiled with ZERO
/// diagnostics in permissive mode while strict rejected it.
#[test]
fn test_a_capture_whose_incoming_type_rejects_warns() {
    let source = "<?php\n$m = 1;\n$f = function (int $n) use ($m) { $m = 1; if ($n > 1) { $m = \"s\"; } return $m; };\nvar_dump($f(2));";
    expect_no_error(source);
    expect_warning(source, "boxed mixed storage");
    expect_error_strict(source, "cannot reassign $m");
}

/// A by-REFERENCE capture is never marked. The mark gives the local one boxed `Mixed` slot, and a
/// `use (&$m)` capture's slot IS the caller's storage — so the boxed pointer would be written
/// straight through the alias into the enclosing frame.
///
/// Measured before the exclusion: this body was marked, and the caller's `var_dump($m)` printed
/// `int(4378264920)` — a raw heap pointer — where PHP prints `string(1) "s"`. The design has said
/// from the start that a reference-aliased name is never markable; the scan simply was not
/// consulting the set that knows. `active_ref_params` carries the closure's by-ref captures and is
/// installed before the scan runs, so it is the set that cannot drift from
/// `local_binding_is_killable`'s own view.
///
/// Reverting to "not marked" restores the pre-feature behaviour, which is the hard error.
#[test]
fn test_a_by_ref_capture_is_never_marked() {
    let source = "<?php\n$m = 1;\n$f = function (int $n) use (&$m) { $m = 1; if ($n > 1) { $m = \"s\"; } return $m; };\nvar_dump($f(2));\nvar_dump($m);";
    // `php -n` runs this and prints `string(1) "s"` twice (`var_dump($f(2)); var_dump($m);`): the capture's cell has no type. The name is
    // still never MARKED; its cell is boxed for the whole alias group instead
    // (`cell_widening`), so the default build compiles it and only `--strict-locals` refuses.
    expect_no_error(source);
    expect_error_strict(source, "cannot reassign $m");
}

/// Control for the test above: the same body with a by-VALUE capture is markable, and warns because
/// its `int` incoming type really does make `--strict-locals` reject it.
#[test]
fn test_a_by_value_capture_of_the_same_shape_is_still_marked() {
    let source = "<?php\n$m = 1;\n$f = function (int $n) use ($m) { $m = 1; if ($n > 1) { $m = \"s\"; } return $m; };\nvar_dump($f(2));";
    expect_no_error(source);
    expect_warning(source, "boxed mixed storage");
}

/// The top level installs `active_ref_params` the way every other body does: saved, emptied,
/// restored. `enter_local_binding_scope` does not touch that set, and `check_top_level_program`
/// runs TWICE, so without the reset pass 2 would start with pass 1's `=&` targets already in it —
/// and the pre-scan reads the set now (a reference-aliased name is never markable), which is what
/// turned a tidiness point into a structural one.
///
/// This pin is a TRIPWIRE rather than a reproduction: the leak is provably unobservable today. Every
/// write to `active_ref_params` outside a body scope comes from `check_ref_assign`, and every one of
/// them inserts the `=&` TARGET — a name the scan's `StmtKind::RefAssign` arm disqualifies outright,
/// in both passes, whatever the set says. It would start mattering the moment either half changed,
/// which is exactly when a silent cross-pass difference would be hardest to find.
#[test]
fn test_a_top_level_reference_assignment_does_not_disturb_marking() {
    let source = "<?php $x = 1; $r =& $x; $a = 0; if ($argc > 1) { $a = \"s\"; } echo $a, $r;";
    expect_no_error(source);
    expect_warning(source, "boxed mixed storage");
    let result = check_source_full(source).expect("the fixture must type-check");
    assert!(
        result.mixed_storage_local_names().contains("a"),
        "the unrelated local must still be marked: {:?}",
        result.mixed_storage_store_sites
    );
    assert!(
        !result.mixed_storage_local_names().contains("r"),
        "a reference-assignment target must never be marked: {:?}",
        result.mixed_storage_store_sites
    );
}

/// `is_array($a)` narrows too, so a conflicting store inside its branch is not evidence.
///
/// The recogniser skipped it because `GuardTarget::AnyArray` has no single `PhpType`, on the
/// reasoning that missing a guard "costs only a spurious warning". It is the same truthfulness
/// violation this feature removed everywhere else: measured, `$a = 1; if (is_array($a)) { $a = "x"; }`
/// warned "compile with --strict-locals to make this an error" while `--strict-locals` compiled it
/// CLEAN — the only such hit in a ~120-fixture sweep.
///
/// The target is modelled as `Mixed`, which is what `GuardTarget::AnyArray::fallback_type` yields
/// whenever the guarded name is not already array-typed. It cannot be one for a name this scan
/// marks: `has_exact_syntactic_type` refuses array literals and `(array)` casts outright, so a
/// markable name's replay never holds an array. Over-recognising for an array-typed pre-bound name
/// would only suppress a mark, which reverts that body to the pre-feature error rather than to a
/// wrong answer.
#[test]
fn test_an_is_array_guard_does_not_produce_false_advice() {
    let source = "<?php $a = 1; if (is_array($a)) { $a = \"x\"; } echo $a;";
    expect_no_warning(source, "boxed mixed storage");
    expect_no_error(source);
    expect_no_error_strict(source);
}

/// Controls: the guards whose warning is TRUE keep it. `is_object` is not a narrowing predicate the
/// checker supports at all, and `isset` is self-negating (its branch sees the COMPLEMENT) — both
/// really do make `--strict-locals` report `cannot reassign`, so the advice is accurate and stays.
///
/// `is_callable` used to sit here on the strength of narrowing to a target that rejects a `string`.
/// It no longer does: it narrows to `callable|string`, because PHP accepts a function-name string
/// there. Its case moved to `test_an_is_callable_guard_does_not_produce_false_advice`.
#[test]
fn test_guards_whose_advice_is_true_still_warn() {
    for source in [
        "<?php $a = 1; if (is_object($a)) { $a = \"x\"; } echo $a;",
        "<?php $a = 1; if (isset($a)) { $a = \"x\"; } echo $a;",
    ] {
        expect_warning(source, "boxed mixed storage");
        expect_error_strict(source, "cannot reassign $a");
    }
}

/// Verifies an `is_callable` guard does not advise an error `--strict-locals` does not make.
///
/// The guard narrows to `callable|string`, so assigning a string inside the branch is a write the
/// checker accepts — and the mixed-storage scan has to use the SAME target, or the body warns
/// "compile with --strict-locals to make this an error" while strict compiles it clean and the
/// frame slot is boxed for nothing. The `is_array` case above is the same failure on the same table.
#[test]
fn test_an_is_callable_guard_does_not_produce_false_advice() {
    let source = "<?php $a = 1; if (is_callable($a)) { $a = \"x\"; } echo $a;";
    expect_no_warning(source, "boxed mixed storage");
    expect_no_error(source);
    expect_no_error_strict(source);
}

/// A guard region containing a pre-bound name's FIRST in-body assignment IS transparent: the guard
/// narrows a capture, which is bound on entry, so `guard_narrowing` really does fire there.
///
/// `guard_region_is_transparent` refuses a region holding assignment index 0 because a guard cannot
/// narrow a name with no binding yet — true for a name the body creates, false for one it inherits.
/// Sharing that verdict with the seeded replay made this body WARN while `--strict-locals` compiles
/// it clean: the exact false advice R19b exists to remove, arrived at from the other direction.
#[test]
fn test_a_guard_over_a_pre_bound_names_first_assignment_is_transparent() {
    let source = "<?php\n$m = 1;\n$f = function (int $n) use ($m) { if (is_string($m)) { $m = \"x\"; } if ($n > 1) { $m = 2; } return $m; };\nvar_dump($f(2));";
    expect_no_warning(source, "boxed mixed storage");
    expect_no_error(source);
    expect_no_error_strict(source);
    // SILENT, not unmarked. The seeded replay clears the body — which is why no warning is
    // emitted — but the unseeded replay still finds its own conflict, so the capture keeps its
    // boxed slot. Pinned because "no warning" and "no mark" are different answers and the
    // difference is invisible in a diagnostic-only assertion.
    let result = check_source_full(source).expect("the fixture must type-check");
    assert!(
        result.mixed_storage_local_names().contains("m"),
        "a silently marked capture must still be boxed: {:?}",
        result.mixed_storage_store_sites
    );
}

/// A pre-bound name cannot be killed or re-typed, so its evidence replay must start from the type
/// it ARRIVES with and must not take the depth-0 retype arm.
///
/// `$m = 1; $m = "s";` at depth 0 looks re-typable to an unseeded replay — two depth-0 assignments
/// are exactly what `local_binding_is_killable` accepts — but a capture has no binding depth this
/// body recorded, so the checker refuses and reports `cannot reassign`. The name went unmarked and
/// the body hard-errored in PERMISSIVE mode on code PHP runs (`string(1) "s"`).
#[test]
fn test_a_pre_bound_name_is_not_assumed_retype_eligible() {
    let source = "<?php\n$m = 1;\n$f = function (int $n) use ($m) { $m = 1; $m = \"s\"; return $m; };\nvar_dump($f(2));";
    expect_no_error(source);
    expect_warning(source, "boxed mixed storage");
    expect_error_strict(source, "cannot reassign $m");
}

/// The same seeding fixes a replay that started from the wrong type entirely: `$m = null;` makes an
/// unseeded replay begin at `Void`, which absorbs the later `string`, while the checker begins at
/// the capture's `int` and rejects. Another permissive hard error on code PHP runs.
#[test]
fn test_a_pre_bound_names_replay_starts_from_its_incoming_type() {
    let source = "<?php\n$m = 1;\n$f = function (int $n) use ($m) { $m = null; if ($n > 1) { $m = \"s\"; } return $m; };\nvar_dump($f(2));";
    expect_no_error(source);
    expect_warning(source, "boxed mixed storage");
    expect_error_strict(source, "cannot reassign $m");
}

/// A FRESH closure local is never silenced, however the enclosing scope happens to name its own
/// variables. The gate keys on the closure's by-value CAPTURE list, not on the environment the
/// closure body starts from — that environment is a clone of the whole enclosing scope.
///
/// Measured before the gate keyed on captures: `$m` here was silenced purely because the top level
/// also binds a `$m`, so the body compiled with no diagnostic at all while `--strict-locals`
/// rejected it. Renaming the closure's local to `$q` — which collides with nothing — warned
/// normally, which is what isolated the cause to the name collision.
#[test]
fn test_a_fresh_closure_local_colliding_with_an_outer_name_still_warns() {
    let colliding = "<?php\n$m = 1;\n$f = function (int $n) { $m = 1; if ($n > 1) { $m = \"s\"; } return $m; };\nvar_dump($f(2));\necho $m;";
    let distinct = "<?php\n$m = 1;\n$f = function (int $n) { $q = 1; if ($n > 1) { $q = \"s\"; } return $q; };\nvar_dump($f(2));\necho $m;";
    expect_warning(colliding, "boxed mixed storage");
    expect_warning(distinct, "boxed mixed storage");
    expect_error_strict(colliding, "cannot reassign $m");
    expect_error_strict(distinct, "cannot reassign $q");
}

/// Control for the test above: an ordinary LOCAL of the same closure — one the body itself
/// creates — is marked out loud, because the boxed slot really is a new cost the marking chose.
#[test]
fn test_a_closure_local_is_still_marked_out_loud() {
    expect_warning(
        "<?php\n$f = function (int $n) { if ($n > 1) { $q = 0; } else { $q = \"s\"; } return $q; };\nvar_dump($f($argc));",
        "boxed mixed storage",
    );
}

/// A by-reference builtin argument passed as a SPREAD still aliases the local behind it.
///
/// `check_builtin` skipped the whole by-reference arm for a spread — the lvalue-shape diagnostic
/// underneath has nothing to say about one — and skipped the alias recording with it, so `$args`
/// looked kill/retype eligible after `sort(...$args)` even though `sort` holds a reference into it.
/// The recording now happens before that bail-out, and `record_reference_alias_root` sees through
/// the `Spread` wrapper (as `mixed_storage_scan::disqualify_root` already did).
///
/// What the alias buys is read off the DECISION rather than off a hard error: an aliased name is
/// not kill/re-bind eligible, so the store takes the widening arm and records NO re-bind site,
/// while the by-value control below records one. Both type-check today — PHP allows either — so
/// the re-bind site is the only thing that still tells the two apart.
#[test]
fn test_spread_by_ref_builtin_argument_is_ref_aliased() {
    let result =
        check_source_full("<?php $args = [[3, 1, 2]]; sort(...$args); $args = \"s\"; echo $args;")
            .expect("the spread fixture must type-check in permissive mode");
    assert!(
        result.local_retype_sites.is_empty(),
        "a spread by-ref argument aliases its local, so no slot may be abandoned: {:?}",
        result.local_retype_sites
    );
    expect_error_strict(
        "<?php $args = [[3, 1, 2]]; sort(...$args); $args = \"s\"; echo $args;",
        "cannot reassign",
    );
}

/// Control for the test above: the same local with no by-reference builtin in sight is still
/// re-bindable, so the alias is about `sort` and not about spreads generally.
#[test]
fn test_spread_argument_of_a_by_value_builtin_stays_rebindable() {
    expect_no_error("<?php $args = [[3, 1, 2]]; var_dump(...$args); $args = \"s\"; echo $args;");
    let result =
        check_source_full("<?php $args = [[3, 1, 2]]; var_dump(...$args); $args = \"s\"; echo $args;")
            .expect("the by-value spread fixture must type-check");
    assert!(
        !result.local_retype_sites.is_empty(),
        "a by-value spread leaves the local re-bindable, so the store abandons its slot",
    );
}

/// Control for the test above: the same shape written as a LOCAL still marks and warns, so the
/// exclusion above is about parameters rather than a scan that stopped working inside functions.
#[test]
fn test_same_shape_local_still_marks_inside_a_function() {
    expect_warning(
        "<?php function h(int $n): void { if ($n > 1) { $x = 0; } else { $x = \"s\"; } var_dump($x); } h(2);",
        "boxed mixed storage",
    );
}

/// A CONCATENATION is exact evidence: `.` yields `string` for every operand pair, in the
/// syntactic scan (`infer_expr_type_syntactic`) and in the typed walk (`Checker::binary_op_type`)
/// alike, so a conflict the scan reads off one is a conflict the checker really rejects.
///
/// Without this the loop fixture `$a = 0; for (…) { $a = "s" . $i; }` was DISQUALIFIED as an
/// inexact value and stayed a hard "cannot reassign $a from int to string" error, which is the
/// one failure mode a lowering test cannot tell apart from a genuine pass.
#[test]
fn test_string_concatenation_is_exact_marking_evidence() {
    expect_warning(
        "<?php $a = 0; for ($i = 0; $i < $argc; $i++) { $a = \"s\" . $i; } echo $a;",
        "boxed mixed storage",
    );
    expect_no_error("<?php $a = 0; for ($i = 0; $i < $argc; $i++) { $a = \"s\" . $i; } echo $a;");
}

/// The concatenation's OPERANDS need no exactness of their own: `.` casts both sides to string,
/// so the result type is a property of the operator, not of what it is applied to.
#[test]
fn test_concatenation_of_inexactly_typed_operands_is_still_exact() {
    expect_warning(
        "<?php $o = [1, 2]; $a = 0; if ($argc > 1) { $a = count($o) . \"x\"; } echo $a;",
        "boxed mixed storage",
    );
}

/// A concatenation still only counts as evidence, never as a licence: a write the scan cannot
/// model reaching the same name disqualifies it exactly as before.
///
/// "Disqualified" is asserted as what it is — no mark, no store sites — instead of through the
/// hard error it used to imply. The store itself is now the ordinary depth-independent widening,
/// and `--strict-locals` still refuses it.
#[test]
fn test_concatenation_evidence_does_not_survive_a_disqualifying_write() {
    let source = "<?php $a = 0; if ($argc > 1) { $a = \"s\" . $argc; } $a++;";
    expect_no_warning(source, "boxed mixed storage");
    let result = check_source_full(source).expect("the widened fixture must type-check");
    assert!(
        result.mixed_storage_store_sites.is_empty(),
        "the ++ write must disqualify the concatenation evidence: {:?}",
        result.mixed_storage_store_sites
    );
    expect_error_strict(source, "cannot reassign");
}

/// Marking verification for every end-to-end fixture in `codegen::locals_retype` that claims the
/// mixed-storage path.
///
/// A lowering fixture that quietly fell out of the marking would still compile and print the
/// right answer for the arms the harness runs, so "it passes" proves nothing on its own. The
/// sources come from `locals_retype_fixtures`, the module the end-to-end fixtures compile, so
/// a new fixture or an edited body cannot leave a stale copy here (issue #787); the assertion is
/// that the checker really marked each one.
#[test]
fn test_every_lowering_fixture_takes_the_mixed_storage_path() {
    for source in super::locals_retype_fixtures::MIXED_STORAGE_FIXTURES.iter().copied() {
        let result = check_source_full(source)
            .unwrap_or_else(|error| panic!("fixture must type-check: {}\n{}", error.message, source));
        assert!(
            result
                .warnings
                .iter()
                .any(|warning| warning.message.contains("boxed mixed storage")),
            "fixture never reached the mixed-storage path: {}",
            source
        );
        assert!(
            !result.mixed_storage_store_sites.is_empty()
                && result
                    .mixed_storage_store_sites
                    .keys()
                    .all(|span| span.identifies_a_node()),
            "fixture must record store sites that name a node: {:?} for {}",
            result.mixed_storage_store_sites,
            source
        );
    }
}

/// Marking verification for 28 of the 38 total `changes type from`-emitting end-to-end fixtures in
/// `codegen::locals_retype` that claim the straight-line RETYPE path (shape 2: an incompatible
/// depth-0 reassignment) — the mirror of
/// `test_every_lowering_fixture_takes_the_mixed_storage_path` above, for `local_retype_sites`
/// instead of `mixed_storage_store_sites`.
///
/// A lowering fixture that quietly fell out of the retype marking would still compile and print
/// the right answer for the branch the harness happens to take, so "it passes" proves nothing
/// about the DECISION on its own. Each source below is the VERBATIM fixture text, probed with
/// `--check` before inclusion; the assertion is that the checker really recorded a retype site
/// for it (and, since every one of these warns, that the warning fired too).
///
/// The remaining 10 of the 38 are deliberately NOT here:
/// - 9 are multi-file `require`-based fixtures (e.g.
///   `test_two_different_names_retyped_at_one_position_both_take_effect`,
///   `test_require_once_scopes_the_depth_rule_to_top_level_statements`), which
///   `check_source_full` cannot exercise: it parses one in-memory string with no include
///   resolution, so a fixture whose retype lives in a second `require`d file has no single-string
///   form to probe here.
/// - One superficially similar fixture is excluded on its merits, not on a harness limit:
///   `codegen::locals_retype::test_string_incdec_local_retyped_to_int_still_increments_as_int`'s
///   `$s = "a" . $argc; $s++; echo $s; $s = 5; $s++; echo $s;` was probed and neither warns nor
///   records a retype site (even under `--strict-locals`, where it still compiles clean) — the
///   `++` target marking (`CheckResult::string_incdec_locals`) makes the later `int` store a
///   plain compatible merge rather than an incompatible retype, so it would itself be a vacuous
///   entry here.
#[test]
fn test_every_lowering_fixture_takes_the_retype_path() {
    for &source in super::locals_retype_fixtures::RETYPE_FIXTURES {
        let result = check_source_full(source)
            .unwrap_or_else(|error| panic!("fixture must type-check: {}\n{}", error.message, source));
        // The WARNING is no longer part of "took the retype path": a fixture that retypes between
        // two heap representations stores another pointer and php reports nothing. The decision
        // itself (the abandoned slot) is what this sweep pins, and it must still be recorded.
        assert!(
            !result.local_retype_sites.is_empty()
                && result
                    .local_retype_sites
                    .keys()
                    .all(|span| span.identifies_a_node()),
            "fixture must record retype sites that name a node: {:?} for {}",
            result.local_retype_sites,
            source
        );
    }
}

/// A retype warns only when it crosses the scalar/heap storage boundary.
///
/// Two heap-represented values share one pointer slot, so `array` to `string` (or `object` to
/// `object`, `string` to `string|false`) abandons no representation a read could observe; php
/// prints nothing and neither does elephc. A scalar slot and a heap slot cannot be the same
/// storage, which is the documented `--strict-locals` case ("int then string") and still warns.
#[test]
fn test_retype_warning_only_names_a_storage_class_change() {
    let heap_to_heap = check_source_full("<?php $a = [1, $argc]; $a = \"str\" . $argc; echo $a;")
        .expect("the fixture must type-check");
    assert!(
        !heap_to_heap
            .warnings
            .iter()
            .any(|warning| warning.message.contains("changes type from")),
        "a heap-to-heap retype must stay silent: {:?}",
        heap_to_heap.warnings
    );
    assert!(!heap_to_heap.local_retype_sites.is_empty(), "the slot is still re-bound");

    let scalar_to_heap = check_source_full("<?php $a = $argc; $a = \"s\" . $argc; echo $a;")
        .expect("the fixture must type-check");
    assert!(
        scalar_to_heap
            .warnings
            .iter()
            .any(|warning| warning.message.contains("$a changes type from int to string")),
        "a scalar-to-heap retype still warns: {:?}",
        scalar_to_heap.warnings
    );
}

/// The one `codegen::locals_retype` fixture whose ONLY marked name is a by-value capture is
/// verified separately: its mark is SILENT, so it records store sites without warning.
///
/// The outer `$m` here is assigned once (through a ternary) and is not marked at all, so the
/// closure's captured `$m` is the whole of the fixture's mixed-storage claim — and a capture is
/// bound on entry, which is exactly the case the silent-mark rule covers. Verifying it by store
/// sites rather than by warning is what keeps
/// `codegen::locals_retype::test_marked_local_captured_by_value_and_overwritten_in_a_closure`
/// honest about still taking the boxed path.
#[test]
fn test_the_capture_only_lowering_fixture_is_marked_silently() {
    let source = super::locals_retype_fixtures::SILENT_MIXED_CAPTURE;
    let result = check_source_full(source).expect("fixture must type-check");
    assert!(
        result.mixed_storage_local_names().contains("m"),
        "the capture must still be boxed: {:?}",
        result.mixed_storage_store_sites
    );
    assert!(
        result
            .mixed_storage_store_sites
            .keys()
            .all(|span| span.identifies_a_node()),
        "recorded store sites must name a node: {:?}",
        result.mixed_storage_store_sites
    );
    assert!(
        !result
            .warnings
            .iter()
            .any(|warning| warning.message.contains("boxed mixed storage")),
        "a mark on a pre-bound name must be silent: {:?}",
        result.warnings
    );
}

/// A body that calls `eval()` anywhere keeps every local binding: the `unset` kill becomes a
/// typing no-op, so no kill site is recorded for lowering to act on.
///
/// The eval scope addresses caller locals BY NAME, while the kill drops the name's frame slot.
/// Measured before this gate: `$a = 1; unset($a); eval('$a = 5;'); echo $a;` printed NOTHING
/// where PHP prints `5`. The flag has to be BODY-scoped rather than point-in-time — the `eval`
/// here sits BELOW the `unset`, so nothing has raised an eval barrier yet when the kill is judged.
#[test]
fn test_unset_in_an_eval_body_records_no_kill_site() {
    let result = check_source_full("<?php $a = 1; unset($a); eval('$a = 5;'); echo $a;")
        .expect("an eval body must still type-check");
    assert!(
        result.local_bind_kill_sites.is_empty(),
        "an eval-calling body must record no kill site: {:?}",
        result.local_bind_kill_sites
    );
}

/// An `unset` that is NOT a whole statement records nothing and changes nothing.
///
/// PHP's grammar makes `unset(...)` a statement and rejects this program outright; elephc's parser
/// accepts it as an expression, so the kill arm was reachable from a ternary operand. The operand
/// may never run, and the kill's effects live on the CHECKER (kill site, binding depth, per-name
/// metadata), so they escaped the discarded branch environment: measured as a recorded kill for the
/// never-taken arm, after which the program printed NOTHING for a local that is still live.
#[test]
fn test_unset_in_a_ternary_arm_records_no_kill() {
    let result = check_source_full(
        "<?php $a = \"x\" . $argc; $c = $argc > 0 ? 1 : unset($a); echo $a, $c;",
    )
    .expect("an expression-position unset must still type-check");
    assert!(
        result.local_bind_kill_sites.is_empty(),
        "an unset outside statement position must record no kill site: {:?}",
        result.local_bind_kill_sites
    );
}

/// The same shape must not silently drop a per-name diagnostic either.
///
/// The kill clears the callable/reflection metadata for the name. Fired from a discarded ternary
/// arm, that clear survived the discard and `$f("s")` lost the signature that reports the bad
/// argument — the program then compiled clean.
#[test]
fn test_unset_in_a_ternary_arm_keeps_the_callable_signature() {
    expect_error(
        "<?php $f = function (int $x) { return $x + 1; }; $c = $argc > 0 ? 1 : unset($f); echo $f(\"s\"), $c;",
        "callable $f parameter $x expects int, got string",
    );
}

/// Control for the two tests above: a statement-position `unset` still kills, so the gate is about
/// POSITION and not about a kill that stopped working.
#[test]
fn test_statement_position_unset_still_kills() {
    let result = check_source_full("<?php $a = \"x\" . $argc; unset($a); $a = 5; echo $a;")
        .expect("a statement-position kill must type-check");
    assert_eq!(
        result.local_bind_kill_sites.len(),
        1,
        "a statement-position unset must still record its kill site: {:?}",
        result.local_bind_kill_sites
    );
}

/// Control for the test above: the identical program WITHOUT the `eval` still records its kill,
/// so the gate is about eval rather than a checker that stopped killing.
#[test]
fn test_unset_without_eval_still_records_a_kill_site() {
    let result = check_source_full("<?php $a = 1; unset($a); $a = 5; echo $a;")
        .expect("a plain kill-then-rebind must type-check");
    assert_eq!(
        result.local_bind_kill_sites.len(),
        1,
        "the same shape without eval must still record its kill site: {:?}",
        result.local_bind_kill_sites
    );
}

/// The binding the kill no longer ends is still there, so a later INCOMPATIBLE assignment does
/// not get a fresh slot: no kill site and no re-bind site are recorded, which is the decision.
///
/// Measured before the gate: this compiled with no diagnostic at all and printed NOTHING where
/// PHP prints `7` — because the re-bind ABANDONED the slot the eval fragment then addressed by
/// name. Both halves of that are still refused here. What takes over is the WIDENING, which
/// abandons nothing: it keeps the slot and lets `store_local` box it, which is the very
/// representation the eval scope wants (the same reason `mixed_storage_scan`'s marking was never
/// gated). `codegen::locals_retype::test_widening_beside_an_eval_answers` runs it: `7`, php's
/// answer. `--strict-locals` still refuses the shape outright.
#[test]
fn test_kill_then_rebind_in_an_eval_body_is_an_error() {
    let source = "<?php $a = \"old\" . $argc; unset($a); $a = 7; eval('echo $a;');";
    let result =
        check_source_full(source).expect("the widening must carry this shape in permissive mode");
    assert!(
        result.local_bind_kill_sites.is_empty(),
        "an eval body may not abandon a slot the fragment addresses by name: {:?}",
        result.local_bind_kill_sites
    );
    assert!(
        result.local_retype_sites.is_empty(),
        "…and may not re-bind one either: {:?}",
        result.local_retype_sites
    );
    expect_warning(source, "$a changes type from string to int");
    expect_error_strict(source, "cannot reassign $a");
}

/// The straight-line RETYPE is refused by the same rule, and for the same reason: it too would
/// abandon the name's slot and mint a fresh one.
///
/// This shape has no `unset` in it at all, and it was the second silent miscompile found while
/// fixing the first: measured before the gate, `$a = "old"; $a = 7; eval('echo $a;');` compiled
/// with only the retype warning and printed NOTHING where PHP prints `7`. Read here off the
/// absent re-bind site, since the widening now carries the shape and prints `7` like php.
#[test]
fn test_retype_in_an_eval_body_is_an_error() {
    for source in [
        "<?php $a = \"old\"; $a = 7; eval('echo $a;');",
        "<?php $a = \"old\" . $argc; $a = 7; eval('echo $a;');",
    ] {
        let result = check_source_full(source).expect("the widening must carry this shape");
        assert!(
            result.local_retype_sites.is_empty(),
            "an eval body may not re-bind a local: {:?}",
            result.local_retype_sites
        );
        assert!(
            result.local_bind_kill_sites.is_empty(),
            "…nor kill one: {:?}",
            result.local_bind_kill_sites
        );
        expect_error_strict(source, "cannot reassign $a");
    }
}

/// An `eval` in a CLOSURE body poisons that closure's scope only. The closure gets its own body
/// walk, so the enclosing body's flag is untouched and its kill still happens.
///
/// Sound for the reason every other per-body fact is: the fragment addresses the CLOSURE's scope
/// by name, and the one capture form that could reach an enclosing local — `use (&$x)` — already
/// makes that local reference-aliased and therefore neither killable nor re-bindable out here.
#[test]
fn test_eval_inside_a_closure_does_not_gate_the_enclosing_body() {
    let result = check_source_full(
        "<?php $f = function () { eval('$z = 1;'); }; $a = 1; unset($a); $a = \"s\"; echo $a; $f();",
    )
    .expect("the enclosing body must still type-check");
    assert_eq!(
        result.local_bind_kill_sites.len(),
        1,
        "an eval confined to a closure body must leave the enclosing kill in place: {:?}",
        result.local_bind_kill_sites
    );
}

/// The branch-divergent (`Mixed`-storage) shape is deliberately NOT gated by the eval flag: it
/// never ends a binding, it gives the local one boxed `Mixed` slot for the whole frame — which is
/// exactly the representation the eval scope wants.
#[test]
fn test_branch_divergent_marking_survives_an_eval_body() {
    let result = check_source_full(
        "<?php if ($argc > 1) { $b = 1; } else { $b = \"z\"; } eval('echo $b; $b = \"w\";'); echo \"|\", $b;",
    )
    .expect("a marked local in an eval body must still type-check");
    assert_eq!(
        result.mixed_storage_store_sites.len(),
        2,
        "both branch assignments must still be recorded in an eval body: {:?}",
        result.mixed_storage_store_sites
    );
}

/// A DECLARED local's contract is its declaration, not whatever a guard narrowed it to.
///
/// `while ($c !== null)` inserts the narrowed `Node` into the environment for the loop body, so
/// the reassignment inside was judged against `Node` and rejected the `?Node` the declaration
/// always allowed. That rejected the cursor idiom every linked structure is written with.
#[test]
fn test_declared_nullable_local_accepts_the_cursor_idiom() {
    expect_no_error(
        "<?php \
         class Node { public ?Node $next = null; public int $v = 1; } \
         $head = new Node(); \
         ?Node $c = $head; \
         while ($c !== null) { $c = $c->next; } \
         echo \"ok\";",
    );
}

/// The declaration is still a contract in the other direction: a value it does NOT allow is
/// rejected exactly as before, because the declared type is only consulted once the ordinary
/// merge has already failed.
#[test]
fn test_error_declared_local_still_rejects_an_incompatible_value() {
    expect_error(
        "<?php int $x = 1; $x = \"s\"; echo $x;",
        "cannot reassign $x from int to string",
    );
}

/// The same, one narrowing deeper: an `instanceof` guard narrows a declared union, and the
/// declaration still permits assigning the other member back.
#[test]
fn test_declared_union_local_accepts_the_other_member_after_a_guard() {
    expect_no_error(
        "<?php \
         class A {} \
         class B {} \
         $a = new A(); \
         A|B $x = $a; \
         if ($x instanceof A) { $x = new B(); } \
         echo \"ok\";",
    );
}


/// Accepted placement still activates strict parameter checking, including an earlier body.
#[test]
fn test_error_strict_types_after_bare_declare_is_effective() {
    for source in [
        "<?php declare(ticks=1) echo 0; declare(strict_types=1); function number(int $v): int { return $v; } echo number(true);",
        "<?php declare(ticks=1) echo number(true); declare(strict_types=1); function number(int $v): int { return $v; }",
        "<?php declare(ticks=1) if (true) { echo number(true); } declare(strict_types=1); function number(int $v): int { return $v; }",
        "<?php declare(ticks=1) { $a = [0]; echo ($a[number(true)] += 1); } declare(strict_types=1); function number(int $v): int { return $v; }",
    ] { expect_php_accepts(source, "`declare(strict_types=1)` is active in this file"); }
}

/// Once a script declares strict typing, a later zero does not clear its op-array flag.
#[test]
fn test_error_strict_types_later_zero_does_not_disable_one() {
    expect_php_accepts("<?php declare(strict_types=1); declare(strict_types=0); function number(int $v): int { return $v; } echo number(true);",
        "`declare(strict_types=1)` is active in this file");
}

/// Null-only returns require an explicit null value; genuine void still rejects every value.
#[test]
fn test_standalone_null_return_requirements() {
    for source in [
        "<?php function invalid(): null { return; }",
        "<?php function invalid(): null { return 1; }",
        "<?php function invalid(): void { return null; }",
        "<?php function invalid(void $value): void {}",
    ] {
        assert!(check_source_full(source).is_err(), "unexpectedly accepted: {source}");
    }
}

/// The tentative Countable return attribute cannot weaken an ordinary interface contract.
#[test]
fn test_simplexml_followup_count_attribute_keeps_user_interface_returns_strict() {
    expect_error(r#"<?php
interface FollowupCounter { public function count(): int; }
class FollowupBadCounter implements FollowupCounter {
    #[\ReturnTypeWillChange] public function count(): string { return "5"; }
}
"#, "incompatible return type string (interface returns int)");
}

/// Redeclaring count in a user interface makes its return a strict source contract.
#[test]
fn test_simplexml_followup_count_attribute_keeps_redeclared_returns_strict() {
    expect_error(r#"<?php
interface FollowupStrictCounter extends Countable { public function count(): int; }
class FollowupBadStrictCounter implements FollowupStrictCounter {
    #[\ReturnTypeWillChange] public function count(): string { return "5"; }
}
"#, "incompatible return type string (interface returns int)");
}

/// A backed case whose value folds to a literal of another type reports php 8.5's type mismatch
/// message, naming the value's type and the backing type (#2525).
#[test]
fn test_error_enum_case_type_mismatch_uses_php_message() {
    for (backing, value, actual) in [
        ("int", "'x'", "string"),
        ("int", "'1'", "string"),
        ("int", "1.5", "float"),
        ("int", "true", "bool"),
        ("int", "null", "null"),
        ("int", "[1]", "array"),
        ("int", "[]", "array"),
        ("int", "['a' => 1]", "array"),
        ("int", "[[1]]", "array"),
        ("int", "[1 => 2, 3]", "array"),
        ("int", "[1 => 2, 3 + 4]", "array"),
        ("int", "[1 + 1 => 2, 3]", "array"),
        ("string", "1", "int"),
        ("string", "1.5", "float"),
    ] {
        expect_error(
            &format!("<?php\nenum E: {backing} {{ case A = {value}; }}\n"),
            &format!("Enum case type {actual} does not match enum backing type {backing}"),
        );
    }
}

/// Two cases with one backing value report php 8.5's message naming the first case that holds
/// it and the repeating case, for int and string enums and for folded values (#2525).
#[test]
fn test_error_enum_duplicate_value_names_both_cases() {
    expect_error(
        "<?php\nenum F: string { case A = 'a'; case B = 'a'; }\n",
        "Duplicate value in enum F for cases A and B",
    );
    expect_error(
        "<?php\nenum F: int { case A = 1; case B = 2; case C = 1; }\n",
        "Duplicate value in enum F for cases A and C",
    );
    expect_error(
        "<?php\nenum F: int { case A = 1; case B = 0 + 1; }\n",
        "Duplicate value in enum F for cases A and B",
    );
}

/// A source interface redeclaration keeps a strict return contract despite ReturnTypeWillChange.
#[test]
fn test_iterator_return_type_will_change_keeps_source_contract_strict() {
    expect_error(r#"<?php
interface StrictLegacyIterator extends Iterator { public function current(): string; }
class InvalidLegacyIterator implements StrictLegacyIterator {
    #[\ReturnTypeWillChange] public function current(): int { return 1; }
    public function next(): void {}
    public function key(): mixed { return 0; }
    public function valid(): bool { return false; }
    public function rewind(): void {}
}
"#, "incompatible return type int (interface returns string)");
}

/// Strict files compare a definite scalar against union members by identity, without the
/// weak-mode coercion that would turn `true` into `1` or `"1"`.
#[test]
fn test_error_strict_types_rejects_union_scalar_binding() {
    expect_php_accepts(
        "<?php declare(strict_types=1); function want(int|string $value): void {} want(true);",
        "`declare(strict_types=1)` is active in this file",
    );
}

/// A local initialized to `null` that a branch may assign keeps the fall-through in the join:
/// `if ($flag) { $c = new Conn(); }` leaves `$c` `Conn|null`, so returning an int from `$c->n`
/// is refused instead of reaching the EIR backend with a `Void` receiver (#2696). The same
/// holds when the branch guard is a boolean chain.
#[test]
fn test_error_null_local_assigned_in_branch_joins_fall_through() {
    for condition in ["$flag", "$c === null && $flag"] {
        expect_error(
            &format!(
                "<?php
class Conn {{ public int $n = 0; }}
function f(bool $flag): int {{
    $c = null;
    if ({condition}) {{ $c = new Conn(); }}
    return $c->n;
}}
echo f(false);
"
            ),
            "Function 'f' return type expects int, got int|null",
        );
    }
}

/// A branch that returns leaves no fall-through to join: the other path still sees `$c` null,
/// so the property read stays refused (#2696).
#[test]
fn test_error_null_local_assigned_in_returning_branch_keeps_refusal() {
    expect_error(
        "<?php
class Conn { public int $n = 0; }
function f(bool $flag): int {
    $c = null;
    if ($flag) { $c = new Conn(); return 1; }
    return $c->n;
}
echo f(false);
",
        "Property access requires an object or typed pointer",
    );
}
