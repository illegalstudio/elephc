//! Purpose:
//! Verifies eval reads values returned through native method reference cells.
//!
//! Called from:
//! - Executable codegen CI on every supported host target.
//!
//! Key details:
//! - Value copies outlive the receiver and retire the callee's transferred cell lease.

use crate::support::{compile_and_run, compile_and_run_with_heap_debug};

/// Exceptional cancellation retires the inner lease before the catch unsets its source binding.
#[test]
fn test_cancelled_reference_return_lease_retires_before_catch_side_unset() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class CancelledReturnLeaseNode {
    public string $id;
    public function __construct(string $id) { $this->id = $id; }
    public function __destruct() { echo 'drop:', $this->id, '|'; }
}
function &cancelledReturnLease(): CancelledReturnLeaseNode {
    $outer = new CancelledReturnLeaseNode('a'); $inner = new CancelledReturnLeaseNode('b');
    try { return $outer; }
    finally {
        try { try { return $inner; } finally { throw new Exception('cancel'); } }
        catch (Exception $error) { unset($inner); echo 'after|'; }
    }
}
$alias =& cancelledReturnLease(); echo $alias->id, '|'; unset($alias);
"#);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "drop:b|after|a|drop:a|");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Retiring an owned property receiver must preserve the newer fixed return-lease guard.
#[test]
fn test_pending_property_return_guard_survives_receiver_owner_retirement() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class GuardedPropertyReturnNode {
    public string $id;
    public function __construct(string $id) { $this->id = $id; }
    public function __destruct() { echo 'drop:', $this->id, '|'; }
}
class GuardedPropertyReturnHolder {
    public GuardedPropertyReturnNode $node;
    public function __construct() { $this->node = new GuardedPropertyReturnNode('temporary'); }
    public function __destruct() { echo 'holder|'; }
}
function guardedPropertyReturnHolder(): GuardedPropertyReturnHolder {
    return new GuardedPropertyReturnHolder();
}
function &guardedPropertyReturn(): GuardedPropertyReturnNode {
    $fallback = new GuardedPropertyReturnNode('fallback');
    try {
        try { return guardedPropertyReturnHolder()->node; }
        finally { echo 'finally|'; throw new Exception('cancel'); }
    } catch (Exception $error) { echo 'caught|'; }
    return $fallback;
}
$alias =& guardedPropertyReturn(); echo 'return:', $alias->id, '|'; unset($alias);
"#);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "holder|finally|drop:temporary|caught|return:fallback|drop:fallback|");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A cancelled inner reference return preserves the outer lease and releases superseded values.
#[test]
fn test_nested_pending_reference_returns_keep_independent_cell_leases() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class PendingReferenceLeaseNode {
    public string $id;
    public function __construct(string $id) { $this->id = $id; }
    public function __destruct() { echo 'drop:', $this->id, '|'; }
}
function &caughtInnerReferenceLease(): PendingReferenceLeaseNode {
    $outer = new PendingReferenceLeaseNode('outer'); $inner = new PendingReferenceLeaseNode('inner');
    try { return $outer; }
    finally {
        try { try { return $inner; } finally { throw new Exception('cancel inner'); } }
        catch (Exception $error) { echo 'caught|'; }
    }
}
function &supersededReferenceLease(): PendingReferenceLeaseNode {
    $outer = new PendingReferenceLeaseNode('old'); $inner = new PendingReferenceLeaseNode('new');
    try { return $outer; }
    finally { unset($outer); try { return $inner; } finally { echo 'inner-finally|'; } }
}
$first =& caughtInnerReferenceLease(); echo 'return:', $first->id, '|'; unset($first);
$second =& supersededReferenceLease(); echo 'return:', $second->id, '|'; unset($second);
"#);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "caught|drop:inner|return:outer|drop:outer|inner-finally|drop:old|return:new|drop:new|");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Consuming reference-return conversions preserve unique, shared and empty source containers.
#[test]
fn test_reference_return_container_conversions_own_their_input() {
    let out = compile_and_run_with_heap_debug(r#"<?php
function &uniqueContainerReference(): array<mixed> { $items = [1, 2]; return $items; }
function &sharedContainerReference(array<int> $input): array<mixed> {
    $items = $input; return $items;
}
function &emptyHashContainerReference(): array<string, int> { $items = []; return $items; }
$unique =& uniqueContainerReference(); $unique[] = 3;
$original = [4, 5]; $shared =& sharedContainerReference($original); $shared[] = 6;
$map =& emptyHashContainerReference(); $map['answer'] = 7;
echo count($unique), ':', json_encode($original), ':', count($shared), ':', json_encode($map);
unset($unique, $original, $shared, $map);
"#);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "3:[4,5]:3:{\"answer\":7}");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Eval native calls preserve nullable-integer reference tags, hidden argument reads and variadics.
#[test]
fn test_eval_native_nullable_integer_reference_arguments_preserve_both_words() {
    let out = compile_and_run_with_heap_debug(r#"<?php
function nativeMaybeReference(?int &$value, ?int $replacement): void {
    echo json_encode($value), ':'; $value = $replacement;
    echo json_encode(func_get_args()[0]), '|';
}
class NativeMaybeReferenceWriter {
    public function write(?int &$value, ?int $replacement): void {
        echo json_encode($value), ':'; $value = $replacement; echo json_encode($value), '|';
    }
}
function nativeMaybeReferenceVariadic(?int &...$values): void {
    $values[0] = null; $values['last'] = 9;
    echo json_encode($values[0]), ':', json_encode($values['last']), '|';
}
function runNativeMaybeReference(string $source): void {
    $value = null; $other = 4; $writer = new NativeMaybeReferenceWriter();
    eval($source);
    echo json_encode($value), ':', json_encode($other);
    unset($value, $other, $writer, $source);
}
$source = $argc > 0 ? 'nativeMaybeReference($value, 3); nativeMaybeReference($value, null); nativeMaybeReference($value, 7); $writer->write($value, null); $writer->write($value, 5); $writer->write($value, 6); nativeMaybeReferenceVariadic($value, last: $other);' : '';
runNativeMaybeReference($source); unset($source);
"#);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "null:3|3:null|null:7|7:null|null:5|5:6|null:9|null:9");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Typed reference payloads remain readable when nullable stores widen their original frame slot.
#[test]
fn test_concrete_reference_return_payloads_survive_final_frame_widening() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class WidenedReturnNode { public string $label = 'node'; }
class WidenedReturnHolder {
    public ?WidenedReturnNode $node = null;
    public ?string $text = null;
}
function &widenedReturnBefore(WidenedReturnHolder $holder): WidenedReturnNode {
    $value = $holder->node; $value = new WidenedReturnNode();
    if (!$value instanceof WidenedReturnNode) { throw new TypeError('node'); }
    return $value;
}
function &widenedReturnAfter(WidenedReturnHolder $holder, bool $first): WidenedReturnNode {
    $value = new WidenedReturnNode(); if ($first) { return $value; }
    $value = $holder->node; $value = new WidenedReturnNode();
    if (!$value instanceof WidenedReturnNode) { throw new TypeError('node'); }
    return $value;
}
function &widenedReturnText(WidenedReturnHolder $holder, bool $first): string {
    $value = 'early'; if ($first) { return $value; }
    $value = $holder->text; $value = 'late';
    if (!is_string($value)) { throw new TypeError('text'); }
    return $value;
}
$holder = new WidenedReturnHolder();
$before =& widenedReturnBefore($holder);
$early =& widenedReturnAfter($holder, $argc > 0);
$late =& widenedReturnAfter($holder, $argc < 0);
$textEarly =& widenedReturnText($holder, $argc > 0);
$textLate =& widenedReturnText($holder, $argc < 0);
$before->label = 'changed'; $textEarly .= '!';
echo $before->label, ':', $early->label, ':', $late->label, ':', $textEarly, ':', $textLate;
unset($before, $early, $late, $textEarly, $textLate, $holder);
"#);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "changed:node:node:early!:late");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// An arity-selected reference method returns an independent value to an erased receiver call.
#[test]
fn test_erased_reference_method_candidates_copy_payloads_before_cell_retirement() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class ErasedReferenceCandidate {
    public string $text = 'before';
    public array $items = [1, 2];
    public int $number = 7;
    public stdClass $object;
    public function __construct() { $this->object = new stdClass(); $this->object->label = 'before'; }
    public function &readText(): string { return $this->text; }
    public function &readItems(): array { return $this->items; }
    public function &readNumber(): int { return $this->number; }
    public function &readObject(): stdClass { return $this->object; }
    public function change(): void {
        $this->text = 'after'; $this->items = [9]; $this->number = 8; $this->object->label = 'after';
    }
}
class ErasedReferenceOtherArity {
    public function readText(int $unused): mixed { return null; }
    public function readItems(int $unused): mixed { return null; }
    public function readNumber(int $unused): mixed { return null; }
    public function readObject(int $unused): mixed { return null; }
}
function snapshotErasedReferenceCandidate(mixed $holder): void {
    $text = $holder->readText(); $items = $holder->readItems();
    $number = $holder->readNumber(); $object = $holder->readObject();
    $holder->change();
    echo $text, ':', $holder->text, ':', json_encode($items), ':', json_encode($holder->items),
        ':', $number, ':', $holder->number, ':', $object->label;
    unset($holder, $text, $items, $number, $object);
}
$holder = new ErasedReferenceCandidate(); snapshotErasedReferenceCandidate($holder); unset($holder);
"#);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "before:after:[1,2]:[9]:7:8:after");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Native method bridges update typed aliases even when they rewrite the imported box in place.
#[test]
fn test_eval_native_method_reference_writeback_dirties_typed_snapshots() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class NativeDirtySnapshotBox {
    public string $text = 'a';
    public array $items = [1];
    public function &textRef(): string { return $this->text; }
    public function &itemsRef(): array { return $this->items; }
}
class NativeDirtySnapshotWriter {
    public function append(string &$text, array &$items): void { $text .= 'b'; $items[] = 2; }
    public static function appendStatic(string &$text, array &$items): void { $text .= 'c'; $items[] = 3; }
}
function nativeDirtySnapshotRun(string $source): void {
    $box = new NativeDirtySnapshotBox();
    $text = &$box->textRef();
    $items = &$box->itemsRef();
    $writer = new NativeDirtySnapshotWriter();
    eval($source);
    echo $text, ':', $box->text, ':', json_encode($items), ':', json_encode($box->items);
    unset($text, $items, $writer, $box, $source);
}
$source = $argc > 0 ? '$writer->append($text, $items); NativeDirtySnapshotWriter::appendStatic($text, $items);' : '';
nativeDirtySnapshotRun($source);
unset($source);
"#);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "abc:abc:[1,2,3]:[1,2,3]");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Rejected assignments are catchable inside eval, and unset detaches typed property aliases.
#[test]
fn test_eval_typed_native_aliases_reject_invalid_values_and_detach_on_unset() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class CheckedNativeScopeAliases {
    public stdClass $node;
    public string $text = 'original';
    public int $number = 7;
    public function __construct() { $this->node = new stdClass(); $this->node->label = 'node'; }
    public function &nodeRef(): stdClass { return $this->node; }
    public function &textRef(): string { return $this->text; }
    public function &numberRef(): int { return $this->number; }
}
function checkedNativeScopeAliases(bool $run): void {
    $box = new CheckedNativeScopeAliases();
    $node =& $box->nodeRef();
    $text =& $box->textRef();
    $number =& $box->numberRef();
    $source = $run ? 'try { $node = null; } catch (TypeError $error) { echo "null|"; } try { $node = 5; } catch (TypeError $error) { echo "int|"; } unset($error);' : '';
    eval($source);
    echo $node->label, ':', $box->node->label, '|';
    $source = $run ? '$replacement = new stdClass(); $replacement->label = "rebound"; unset($node); $node = $replacement; unset($replacement);' : '';
    eval($source);
    echo $node->label, ':', $box->node->label, '|';
    $source = $run ? 'unset($node, $text, $number);' : '';
    eval($source);
    echo $box->node->label, ':', $box->text, ':', $box->number, '|';
    unset($node, $text, $number, $box, $source);
}
checkedNativeScopeAliases($argc > 0);
"#);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "null|int|node:node|rebound:node|node:original:7|");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Writes through aliases of typed properties that compiled code made convert and reject values
/// like PHP, on every later write of the same fragment and from a literal `eval()` too.
#[test]
fn test_eval_compiled_aliases_of_typed_properties_keep_the_declared_type() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class TypedAliasTarget {
    public int $number = 7;
    public int $direct = 1;
    public function &numberRef(): int { return $this->number; }
}
function typedAliasDynamic(bool $run): void {
    $box = new TypedAliasTarget();
    $number =& $box->numberRef();
    $direct =& $box->direct;
    $source = $run ? '$number = "5"; try { $number .= "x"; } catch (TypeError $error) { echo $error->getMessage(), "|"; } $number++; $direct = "6"; try { $direct = "q"; } catch (TypeError $error) { echo $error->getMessage(), "|"; } unset($error);' : '';
    eval($source);
    echo $box->number, ',', $box->direct, ',', gettype($box->number), gettype($box->direct), '|';
}
function typedAliasLiteral(): void {
    $box = new TypedAliasTarget();
    $number =& $box->numberRef();
    try { eval('$number = "abc";'); } catch (TypeError $error) { echo $error->getMessage(), "|"; }
    eval('$number = "12";');
    echo $box->number, ':', gettype($box->number), '|';
}
typedAliasDynamic($argc > 0);
typedAliasLiteral();
"#);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    let refused = "Cannot assign string to reference held by property TypedAliasTarget::$";
    assert_eq!(out.stdout, format!("{refused}number of type int|{refused}direct of type int|6,6,integerinteger|{refused}number of type int|12:integer|"));
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A typed property stops constraining a reference once it is unset or destroyed, and a
/// property assignment yields the value the declared type converted it to.
#[test]
fn test_eval_typed_property_assignments_and_released_references() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class ReleasedTyped {
    public int $number = 1;
    public ?float $ratio = null;
    public static int $shared = 1;
    public $plain;
    public function &numberRef(): int { return $this->number; }
}
function releasedTyped(bool $run): void {
    $box = new ReleasedTyped();
    $alias =& $box->numberRef();
    $source = $run ? 'var_dump($box->number = "12", $box->ratio = 3, ReleasedTyped::$shared = "4", $box->plain = "5");
        var_dump($copy = $box->number = 7.0);
        unset($box->number); $alias = "free"; var_dump($alias);
        $first = 0; $other = new ReleasedTyped(); $other->number = &$first; unset($other->number); $first = "two"; var_dump($first);
        $second = 0; $other->number = &$second; $next = 1; $other->number = &$next; $second = "three"; var_dump($second);
        $third = 0; $gone = new ReleasedTyped(); $gone->number = &$third; unset($gone); $third = "four"; var_dump($third);
        try { $next = "five"; } catch (TypeError $error) { echo "refused|"; }' : '';
    eval($source);
}
releasedTyped($argc > 0);
"#);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "int(12)\nfloat(3)\nint(4)\nstring(1) \"5\"\nint(7)\nstring(4) \"free\"\nstring(3) \"two\"\nstring(5) \"three\"\nstring(4) \"four\"\nrefused|");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Writes, defaults and promotion on a class declared by eval() convert or throw like PHP.
#[test]
fn test_eval_declared_class_typed_property_writes_follow_the_type() {
    let out = compile_and_run(
        r#"<?php
function f(bool $run): void {
    eval($run ? 'class D { public int $n = 1; public float $f = 1; public ?string $s = null; public static int $st = 0; public self|null $next = null; public array $a = [];
  public function __construct(public int $p = 0) {} }
function t($fn) { try { $fn(); } catch (TypeError $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; } }
$d = new D("7"); var_dump($d->p, $d->f);
t(function () use ($d) { $d->n = "abc"; }); t(function () use ($d) { $d->n = "5"; }); var_dump($d->n);
t(function () use ($d) { $d->f = 3; }); var_dump($d->f);
t(function () use ($d) { $d->s = 4; }); var_dump($d->s);
t(function () use ($d) { $d->n += 1.0; }); var_dump($d->n);
t(function () use ($d) { $d->n++; }); var_dump($d->n);
t(function () use ($d) { $d->next = new stdClass(); }); t(function () use ($d) { $d->next = $d; });
t(function () { D::$st = "12"; }); var_dump(D::$st); t(function () { D::$st = []; }); t(function () { D::$st += 3; }); var_dump(D::$st);
t(function () use ($d) { $d->a = 5; }); t(function () use ($d) { $d->a[] = 2; }); var_dump($d->a);' : '');
}
f($argc > 0);
"#,
    );
    assert_eq!(out, "int(7)\nfloat(1)\nTypeError: Cannot assign string to property D::$n of type int\nint(5)\nfloat(3)\nstring(1) \"4\"\nint(6)\nint(7)\nTypeError: Cannot assign stdClass to property D::$next of type ?self\nint(12)\nTypeError: Cannot assign array to property D::$st of type int\nint(15)\nTypeError: Cannot assign int to property D::$a of type array\narray(1) {\n  [0]=>\n  int(2)\n}\n");
}

/// A reference to a typed property of a class declared by eval() keeps the type until the property lets go.
#[test]
fn test_eval_declared_class_typed_property_references_follow_the_type() {
    let out = compile_and_run(
        r#"<?php
function f(bool $run): void {
    eval($run ? 'class D { public int $n = 1; public int $m = 2; public static int $s = 3; }
function t($fn) { try { $fn(); } catch (TypeError $e) { echo $e->getMessage(), "\n"; } }
function w(mixed &$x, mixed $v) { $x = $v; }
$d = new D(); $r = &$d->n; t(function () use (&$r) { $r = "abc"; }); t(function () use (&$r) { $r = "4"; }); var_dump($d->n, $r);
$x = 5; $d->m = &$x; t(function () use (&$x) { $x = []; }); var_dump($d->m);
t(function () use ($d) { w($d->n, "no"); }); w($d->n, "8"); var_dump($d->n);
unset($d->n); $r = "free"; var_dump($r); $y = &$d->m; unset($d); $y = "gone"; var_dump($y);' : '');
}
f($argc > 0);
"#,
    );
    assert_eq!(out, "Cannot assign string to reference held by property D::$n of type int\nint(4)\nint(4)\nCannot assign array to reference held by property D::$m of type int\nint(5)\nCannot assign string to reference held by property D::$n of type int\nint(8)\nstring(4) \"free\"\nstring(4) \"gone\"\n");
}

/// `$x = &Class::$name` in eval() shares the static property of a class eval() declared.
#[test]
fn test_eval_references_to_static_properties_of_declared_classes() {
    let out = compile_and_run(
        r#"<?php
function f(bool $run): void { eval($run ? '
class D { public static $s = 3; public static int $i = 1; public $o; public static ?D $self = null; }
$q = &D::$s; $q = 4; var_dump(D::$s); D::$s = 5; var_dump($q);
$r = &D::$i; $r = "7"; var_dump(D::$i); try { $r = "x"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
$d = new D(); $d->o = &D::$s; $d->o = 9; var_dump(D::$s);
$a = 2; D::$i = &$a; $a = "8"; var_dump($a, D::$i);
function g() { $q = &D::$s; $q = 11; } g(); var_dump(D::$s);
' : ''); }
f($argc > 0);
"#,
    );
    assert_eq!(out, "int(4)\nint(5)\nint(7)\nCannot assign string to reference held by property D::$i of type int\nint(9)\nint(8)\nint(8)\nint(11)\n");
}

/// Opaque eval mutates the same boxed array group while by-value snapshots keep their contents.
#[test]
fn test_eval_array_reference_snapshots_reload_in_place_writes() {
    let out = compile_and_run_with_heap_debug(r#"<?php
function mutateNativeArrayReference(bool $run): void {
    $items = [1, 2];
    $snapshot = $items;
    $alias =& $items;
    $source = $run ? '$items[0] = 4; $items[] = 3;' : '';
    eval($source);
    echo json_encode($items), ':', json_encode($alias), ':', json_encode($snapshot), '|';
    $source = $run ? '$alias[1] += 5; unset($alias[0]);' : '';
    eval($source);
    echo json_encode($items), ':', json_encode($alias), ':', json_encode($snapshot), '|';
    unset($items, $alias, $snapshot, $source);
}

mutateNativeArrayReference($argc > 0);
"#);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "[4,2,3]:[4,2,3]:[1,2]|{\"1\":7,\"2\":3}:{\"1\":7,\"2\":3}:[1,2]|");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Nullable integer aliases convert weak scalar assignments without retaining a borrowed string.
#[test]
fn test_eval_nullable_integer_alias_reload_preserves_only_integer_and_null_tags() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class EvalNullableIntegerAlias {
    public ?int $number = null;
    public function &numberRef(): ?int { return $this->number; }
}
$box = new EvalNullableIntegerAlias();
$number =& $box->numberRef();
$source = $argc > 0 ? '$number = "12";' : '';
eval($source);
echo $number + 1, ':', $box->number + 1, '|';
$source = $argc > 0 ? '$number = null;' : '';
eval($source);
var_dump($number, $box->number);
unset($number, $box, $source);
"#);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "13:13|NULL\nNULL\n");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Actual scope writes preserve raw locals and native aliases even with a full or colliding mask.
#[test]
fn test_eval_unaccessed_native_reference_aliases_keep_conditional_bindings() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class ConditionalNativeAlias {
    public mixed $value = 'before';
    public function &valueRef(): mixed { return $this->value; }
}
function exerciseConditionalNativeAlias(bool $bind, bool $run): void {
    $box = new ConditionalNativeAlias();
    $value = 'raw';
    if ($bind) { $value =& $box->valueRef(); }
    $source = $run ? '$box->value = "updated";' : '';
    $K = 0;
    eval($source);
    echo $value, ':', $box->value, '|';
    eval($source);
    echo $value, ':', $box->value, '|';
    $source = $run ? '$K++;' : '';
    eval($source);
    echo $value, ':', $box->value, ':', $K, '|';
    $source = $run ? '$value = "by-name";' : '';
    eval($source);
    echo $value, ':', $box->value, '|';
    unset($value, $box, $source, $K);
}
exerciseConditionalNativeAlias(false, $argc > 0);
exerciseConditionalNativeAlias(true, $argc > 0);
"#);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "raw:updated|raw:updated|raw:updated:1|by-name:updated|updated:updated|updated:updated|updated:updated:1|by-name:by-name|");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Eval writes preserve native aliases and snapshots, and unset detaches surviving aliases.
#[test]
fn test_eval_native_reference_property_payloads_and_aliases() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class NativeEvalReferencePayloads {
    public mixed $value = null;
    public string $text = 'old';
    public int $number = 1;
    public float $weight = 1.5;
    public ?int $maybe = null;
    public function &valueRef(): mixed { return $this->value; }
    public function &textRef(): string { return $this->text; }
    public function &numberRef(): int { return $this->number; }
    public function &weightRef(): float { return $this->weight; }
    public function &maybeRef(): ?int { return $this->maybe; }
}
$box = new NativeEvalReferencePayloads();
$value = &$box->valueRef(); $text = &$box->textRef();
$number = &$box->numberRef(); $weight = &$box->weightRef(); $maybe = &$box->maybeRef();
$source = $argc > 0 ? '
$box->value = [1, 2]; $box->text = "new";
$box->number = 7; $box->weight = 2.5; $box->maybe = 3;
$copy = $box->value; $copy[0] = 9;
echo json_encode($box->value), ":", json_encode($copy), "|";
echo $box->text, ":", $box->number, ":", $box->weight, ":", $box->maybe, "|";
unset($box->value);
echo isset($box->value) ? "present|" : "unset|";
$box->value = [8, 9];
echo json_encode($value), ":", json_encode($box->value), "|";
unset($copy);
' : '';
eval($source);
echo json_encode($value), ':', $text, ':', $number, ':', $weight, ':', $maybe;
$source = $argc > 0 ? '$text = "alias"; $number = 8; $weight = 3.5; $maybe = 4;' : '';
eval($source);
echo '|', $box->text, ':', $box->number, ':', $box->weight, ':', $box->maybe;
unset($box, $value, $text, $number, $weight, $maybe, $source);
"#);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "[1,2]:[9,2]|new:7:2.5:3|unset|[1,2]:[8,9]|[1,2]:new:7:2.5:3|alias:8:3.5:4");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Scalar, array and object reference returns become owned eval values, including static calls.
#[test]
fn test_eval_native_reference_method_returns_copy_and_release_cells_bundle() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class NativeEvalReferenceReturns {
    public int $number = 7;
    public float $decimal = 1.5;
    public string $text = 'text';
    public array $rows = [1, 2];
    public stdClass $node;
    public mixed $boxed;
    public static array $staticRows = [3, 4];
    public function __construct() {
        $this->node = new stdClass();
        $this->node->label = 'object';
        $this->boxed = $this->node;
    }
    public function &integerValue(): int { return $this->number; }
    public function &floatValue(): float { return $this->decimal; }
    public function &stringValue(): string { return $this->text; }
    public function &arrayValue(): array { return $this->rows; }
    public function &objectValue(): stdClass { return $this->node; }
    public function &mixedValue(): mixed { return $this->boxed; }
    public static function &staticValue(): array { $value = self::$staticRows; return $value; }
}
$receiver = new NativeEvalReferenceReturns();
$source = $argc > 0 ? '
$integer = $receiver->integerValue();
$float = $receiver->floatValue();
$string = $receiver->stringValue();
$array = $receiver->arrayValue();
$object = $receiver->objectValue();
$mixed = $receiver->mixedValue();
$static = NativeEvalReferenceReturns::staticValue();
unset($receiver);
echo $integer, "|", $float, "|", $string, "|", json_encode($array), "|";
echo $object->label, "|", $mixed->label, "|", json_encode($static), "|";
unset($integer, $float, $string, $array, $object, $mixed, $static);
' : '';
eval($source);
unset($source);
"#);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "7|1.5|text|[1,2]|object|object|[3,4]|");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A reference several typed properties hold keeps every one of their types: a write must
/// convert the same way for all of them, and binding one more must not need a conversion.
#[test]
fn test_eval_shared_references_keep_every_property_type() {
    let out = compile_and_run(
        r#"<?php
class SharedRefTypes { public int $n = 0; public int|string $wide = 0; public float $f = 0.0; public string $s = ""; public ?int $q = null; }
class SharedRefStatic { public static int $st = 0; }
$code = $argc > 0 ? '
class SharedRefEval { public int $n = 0; public static float $x = 0.0; }
function shared_ref_try($label, $fn) { try { $fn(); } catch (TypeError $e) { echo $label, ":", $e->getMessage(), "\n"; } }
shared_ref_try("a", function() { $p = new SharedRefTypes; $v = 1; $p->n = &$v; $p->wide = &$v; $v = "text"; });
shared_ref_try("b", function() { $p = new SharedRefTypes; $v = 1; $p->n = &$v; $p->wide = &$v; $v = "7"; });
shared_ref_try("c", function() { $p = new SharedRefTypes; $v = 1; $p->wide = &$v; $p->n = &$v; $v = "text"; });
shared_ref_try("d", function() { $p = new SharedRefTypes; $v = 1; $p->n = &$v; $p->f = &$v; });
shared_ref_try("e", function() { $p = new SharedRefTypes; $v = "5"; $p->s = &$v; $p->n = &$v; });
shared_ref_try("f", function() { $p = new SharedRefTypes; $v = "a"; $p->s = &$v; $p->n = &$v; });
shared_ref_try("g", function() { $p = new SharedRefTypes; $v = 1; $p->n = &$v; $p->q = &$v; $v = "9"; var_dump($p->q); $v = null; });
shared_ref_try("h", function() { $p = new SharedRefTypes; $v = 1; $p->n = &$v; $p->wide = &$v; unset($p->n); $v = "text"; var_dump($p->wide); });
shared_ref_try("i", function() { $e = new SharedRefEval; $p = new SharedRefTypes; $v = 1; $e->n = &$v; $p->wide = &$v; $v = "8"; });
shared_ref_try("j", function() { $v = 1; SharedRefStatic::$st = &$v; $v = "12"; var_dump($v, SharedRefStatic::$st); $v = "no"; });
shared_ref_try("k", function() { $x = "abc"; SharedRefStatic::$st = &$x; });
' : '';
eval($code);
"#,
    );
    assert_eq!(
        out,
        "a:Cannot assign string to reference held by property SharedRefTypes::$n of type int\nb:Cannot assign string to reference held by property SharedRefTypes::$n of type int and property SharedRefTypes::$wide of type string|int, as this would result in an inconsistent type conversion\nc:Cannot assign string to reference held by property SharedRefTypes::$wide of type string|int and property SharedRefTypes::$n of type int, as this would result in an inconsistent type conversion\nd:Reference with value of type int held by property SharedRefTypes::$n of type int is not compatible with property SharedRefTypes::$f of type float\ne:Reference with value of type string held by property SharedRefTypes::$s of type string is not compatible with property SharedRefTypes::$n of type int\nf:Cannot assign string to property SharedRefTypes::$n of type int\nint(9)\ng:Cannot assign null to reference held by property SharedRefTypes::$n of type int\nstring(4) \"text\"\ni:Cannot assign string to reference held by property SharedRefEval::$n of type int and property SharedRefTypes::$wide of type string|int, as this would result in an inconsistent type conversion\nint(12)\nint(12)\nj:Cannot assign string to reference held by property SharedRefStatic::$st of type int\nk:Cannot assign string to property SharedRefStatic::$st of type int\n"
    );
}

/// `unset()` or an overwrite inside eval() of a compiled variable holding the last reference to
/// an object runs its destructor at that statement, as PHP does, not after eval() returns.
#[test]
fn test_eval_displaced_compiled_objects_are_destroyed_at_once() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class EvalDropped { public function __construct(public string $n) {} public function __destruct() { echo "destruct ", $this->n, "\n"; } }
function eval_drops($argc) {
    $a = new EvalDropped("a"); $b = new EvalDropped("b"); $c = new EvalDropped("c"); $x = &$c;
    eval($argc > 0 ? 'unset($a); echo "after a\n"; $b = 5; echo "after b\n"; $c = null; echo "after c\n";' : '');
    echo "after eval\n";
}
eval_drops($argc);
$g = new EvalDropped("g");
eval($argc > 0 ? '$g = null; echo "after g\n";' : '');
echo "end\n";
"#,
    );
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(
        out.stdout,
        "destruct a\nafter a\ndestruct b\nafter b\ndestruct c\nafter c\nafter eval\ndestruct g\nafter g\nend\n"
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Compiled variables bound together with `=&` stay one variable inside eval(): a write through
/// any of the names is read through the others, both inside the fragment and after it.
#[test]
fn test_eval_compiled_reference_variables_stay_bound() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function eval_bound($argc) {
    $a = 1; $x = &$a; $y = &$x;
    eval($argc > 0 ? '$a = 2; echo $x, $y, " "; $x++; echo $a, $y, " "; unset($y); $y = 9; echo $a, " ";' : '');
    echo $a, $x, $y, " ";
    $s = "s"; $t = &$s;
    eval('$s = "u"; echo $t, " "; $t .= "v";');
    echo $s, $t;
}
eval_bound($argc);
eval_bound($argc);
"#,
    );
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "22 33 3 339 u uvuv".repeat(2));
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// `Compiled::$name = &$variable` inside eval() binds the compiled static to the variable: later
/// writes through either one are read through the other, by eval() and by compiled code.
#[test]
fn test_eval_compiled_static_references_follow_later_writes() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class EvalBoundStatic {
    public static mixed $m = 0;
    public static $u = 0;
    public static int $n = 0;
    public static function poke($v) { self::$m = $v; }
    public static function peek() { echo self::$m, self::$u, self::$n, " "; }
}
$code = $argc > 0 ? '
$a = 1; EvalBoundStatic::$m = &$a; $a = 2; EvalBoundStatic::peek();
EvalBoundStatic::poke(3); echo $a, EvalBoundStatic::$m, " ";
$b = 1; EvalBoundStatic::$u = &$b; $b = 4; EvalBoundStatic::$n = &$b; $b = 6; EvalBoundStatic::peek();
' : '';
eval($code);
EvalBoundStatic::peek();
"#,
    );
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "200 33 366 366 ");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Compiled variables bound with `=&` take a value of any type inside eval(), also when one of
/// them refers to a `global` or an eval-only variable joins them.
#[test]
fn test_eval_compiled_reference_variables_change_type() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function eval_retype($argc) {
    $a = 1; $x = &$a; eval($argc > 0 ? '$a = null;' : ''); echo gettype($a), gettype($x), " ";
    $s = "s"; $t = &$s; eval($argc > 0 ? '$t = 5;' : ''); echo gettype($s), " ";
    $b = 1; $c = &$b; eval($argc > 0 ? '$d = &$b; $d++;' : ''); eval($argc > 0 ? '$c = [1]; $b[] = 2;' : '');
    echo implode(",", $c), " ";
}
eval_retype($argc);
eval_retype($argc);
function eval_global_link($argc) {
    global $eval_linked; $l = &$eval_linked; $eval_linked = 1;
    eval($argc > 0 ? '$eval_linked = "two"; echo $l, " "; $l = 3.5;' : '');
    echo $l, " ", $eval_linked;
}
eval_global_link($argc);
"#,
    );
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(
        out.stdout,
        "NULLNULL integer 1,2 NULLNULL integer 1,2 two 3.5 3.5"
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A reference to a `parent` or `?self` property keeps accepting what the declaring class allows,
/// and a conversion interrupted by a throwing error handler is a chained `TypeError` that leaves
/// nothing behind.
#[test]
fn test_eval_shared_references_resolve_relative_types_and_chain_errors() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
$code = $argc > 0 ? '
class SharedRelP {} class SharedRelC extends SharedRelP { public parent $p; public ?self $s = null; }
$o = new SharedRelC; $o->p = new SharedRelP; $r = &$o->p; $r = new SharedRelP; echo get_class($r), "\n";
try { $r = 1; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
$q = &$o->s; $q = new SharedRelC;
try { $q = new SharedRelP; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
class SharedChained { public int $a = 0; public int $b = 0; }
set_error_handler(function ($n, $m) { throw new Exception($m); });
for ($i = 0; $i < 3; $i++) {
    $c = new SharedChained; $v = 0; $c->a = &$v; $c->b = &$v;
    try { $v = 1.5; } catch (TypeError $e) { echo $e->getMessage(), " | ", $e->getPrevious()->getMessage(), "\n"; }
    var_dump($v);
}
' : '';
eval($code);
"#,
    );
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    let chained = "Cannot assign float to reference held by property SharedChained::$a of type int | Implicit conversion from float 1.5 to int loses precision\nint(0)\n";
    assert_eq!(
        out.stdout,
        format!("SharedRelP\nCannot assign int to reference held by property SharedRelC::$p of type parent\nCannot assign SharedRelP to reference held by property SharedRelC::$s of type ?self\n{}", chained.repeat(3))
    );
}

/// A reference eval() creates to a compiled variable, property, static, element or `global` lasts
/// after eval() returns, by-reference parameters and captures included.
#[test]
fn test_eval_references_to_compiled_storage_outlive_the_fragment() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class Box { public $name = 0; public static $s = 0; public int $typed = 0; }
class Compiled { public static $s = 0; public static int $t = 0; }
class Box2 { public static $s = 0; public static $a = [1]; public static $t = "x"; public static function bump() { static::$s++; self::$a[] = 2; self::$t .= "y"; } }
function local_to_local($argc) { $a = 1; $b = 2; $ka = &$a; $kb = &$b; eval($argc > 0 ? '$a = &$b;' : ''); $b = 7; echo "$a "; $a = 9; echo "$b\n"; }
function to_property($argc) { $o = new Box; $w = 1; $keep = &$w; eval($argc > 0 ? '$o->name = &$w;' : ''); $w = 5; echo $o->name, " "; $o->name = 6; echo "$w\n"; }
function to_typed($argc) { $o = new Box; $w = 1; $keep = &$w; eval($argc > 0 ? '$o->typed = &$w;' : ''); $w = 5; echo $o->typed, " "; $o->typed = 6; echo "$w\n"; }
function to_static($argc) { $w = 1; $keep = &$w; eval($argc > 0 ? 'Compiled::$s = &$w;' : ''); $w = 5; echo Compiled::$s, " "; Compiled::$s = 6; echo "$w\n"; }
function from_property($argc) { $o = new Box; $w = 1; $keep = &$w; eval($argc > 0 ? '$w = &$o->name;' : ''); $w = 5; echo $o->name, " "; $o->name = 6; echo "$w\n"; }
function to_element($argc) { $arr = [1]; $w = 2; eval($argc > 0 ? '$arr[0] = &$w;' : ''); $w = 5; echo $arr[0], " "; $arr[0] = 6; echo "$w\n"; }
function new_local($argc) { $w = 1; $keep = &$w; eval($argc > 0 ? '$n = &$w;' : ''); $w = 5; eval($argc > 0 ? 'echo $n, " "; $n = 8;' : ''); echo "$w\n"; }
local_to_local($argc); to_property($argc); to_typed($argc); to_static($argc); from_property($argc); to_element($argc); new_local($argc);
$x = 1; $y = 2; eval($argc > 0 ? '$x = &$y;' : ''); $y = 7; echo "$x\n";
function byref_param(mixed &$p, $argc) { eval($argc > 0 ? '$q = &$p;' : ''); $q = 5; echo "$p "; $p = 6; echo "$q\n"; }
function byref_rebind(mixed &$p, $argc) { $z = 3; eval($argc > 0 ? '$p = &$z;' : ''); $p = 5; echo "$z "; }
function native_alias($argc) { $a = 1; $k = &$a; $b = 2; eval($argc > 0 ? '$a = &$b;' : ''); $a = 9; echo "$a $b $k\n"; }
function in_loop($argc) { for ($i = 0; $i < 3; $i++) { $a = $i; eval($argc > 0 ? '$b = &$a; $b += 10;' : ''); echo "$a "; } echo "\n"; }
function unset_after($argc) { $a = 1; $b = 2; eval($argc > 0 ? '$a = &$b;' : ''); unset($a); $a = 3; echo "$a $b\n"; }
function str_and_array($argc) { $s = "s"; $arr = [1,2]; eval($argc > 0 ? '$t = &$s; $u = &$arr;' : ''); $s .= "x"; $arr[] = 3; eval($argc > 0 ? 'echo $t, " ", count($u), "\n";' : ''); }
function obj_param(Box $o, array $arr, int $n, $argc) { eval($argc > 0 ? '$o2 = &$o; $n2 = &$n;' : ''); $n = 7; $o = null; eval($argc > 0 ? 'var_dump($o2, $n2);' : ''); }
function closure_case($argc) { $c = 1; $f = function() use (&$c, $argc) { eval($argc > 0 ? '$d = &$c;' : ''); $d = 4; }; $f(); echo "$c\n"; }
function gen_case($argc) { $a = 1; $b = 2; eval($argc > 0 ? '$a = &$b;' : ''); yield $a; $b = 8; yield $a; }
function glob_case($argc) { global $g; eval($argc > 0 ? '$l = &$g;' : ''); $l = 4; echo "$g\n"; }
$p = 1; byref_param($p, $argc); echo "$p\n";
$r = 1; byref_rebind($r, $argc); echo "$r\n";
native_alias($argc); in_loop($argc); unset_after($argc); str_and_array($argc); obj_param(new Box, [], 1, $argc); closure_case($argc);
foreach (gen_case($argc) as $v) echo "$v "; echo "\n";
$g = 1; glob_case($argc);
$m = [1]; $k = 0; eval($argc > 0 ? '$m2 = &$m; $k2 = &$k;' : ''); $m[] = 2; $k = 4; eval($argc > 0 ? 'echo count($m2), $k2, "\n";' : '');
function from_static($argc) { $w = 1; eval($argc > 0 ? '$w = &Box2::$s;' : ''); $w = 5; echo Box2::$s, " "; Box2::$s = 6; echo "$w\n"; Box2::bump(); echo "$w ", count(Box2::$a), " ", Box2::$t, "\n"; }
from_static($argc);
function global_link($argc) { global $gl; eval($argc > 0 ? '$lk = &$gl;' : ''); $lk = 4; echo "$gl "; $gl = 7; echo "$lk\n"; }
$gl = 1; global_link($argc); echo "$gl\n";
"#,
    );
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "7 9\n5 6\n5 6\n5 6\n5 6\n5 6\n5 8\n7\n5 6\n6\n5 1\n9 9 1\n10 11 12 \n3 2\nsx 3\nNULL\nint(7)\n4\n2 8 \n4\n24\n5 6\n7 2 xy\n4 7\n7\n");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Names eval() may bind live in cells: unsetting and rebinding them, on either side, keeps
/// PHP's values, destructor order and a clean heap.
#[test]
fn test_eval_reference_cells_survive_unset_and_rebinding() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class Dropped { public function __construct(public string $n) {} public function __destruct() { echo "destruct ", $this->n, "\n"; } }
function alias_unset($argc) { $x = 1; eval($argc > 0 ? '$alias =& $x; unset($alias); $alias = 9;' : ''); echo "$x:$alias\n"; }
function unset_in_eval($argc) { $a = new Dropped("a"); eval($argc > 0 ? 'unset($a); echo "after a\n";' : ''); echo "after eval\n"; }
function unset_between($argc) { $h = new Dropped("h"); $code = $argc > 0 ? 'echo isset($h) ? "set" : "unset", "\n";' : ''; eval($code); unset($h); eval($code); }
function bound_then_unset($argc) { $a = 1; eval($argc > 0 ? '$b = &$a;' : ''); eval($argc > 0 ? 'unset($a);' : ''); echo $b, isset($a) ? " set" : " unset", "\n"; }
alias_unset($argc); unset_in_eval($argc); unset_between($argc); bound_then_unset($argc);
"#,
    );
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "1:9\ndestruct a\nafter a\nafter eval\nset\ndestruct h\nunset\n1 unset\n");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// An assignment used as a value fetches its receiver once, and a prefix update of a typed
/// static property yields what the property holds.
#[test]
fn test_eval_assignment_values_read_receivers_once() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function assigned($code) { eval($code); }
assigned(str_repeat('class Inner { public int $n = 0; public $m = 0; } class Outer { public function __get($x) { echo "get "; return new Inner; } } class Holder { public static string $n = "5"; } $o = new Outer; $r = ($o->child->n = "12"); var_dump($r); $r = ($o->child->m .= "x"); var_dump($r); var_dump(++$o->child->n); var_dump(++Holder::$n, Holder::$n);', $argc));
"#,
    );
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(
        out.stdout,
        "get int(12)\nget string(2) \"0x\"\nget int(1)\nstring(1) \"6\"\nstring(1) \"6\"\n"
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Removing an element through a reference inside eval() releases the array it replaces.
#[test]
fn test_eval_element_unset_through_a_reference_releases_the_old_array() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function list_unset() { $items = [1, 2]; $alias =& $items; eval('unset($alias[0]);'); echo json_encode($items), "\n"; }
function hash_unset() { $items = ["a" => 1, "b" => 2]; $alias =& $items; eval('unset($alias["a"]);'); echo json_encode($items), "\n"; }
list_unset(); hash_unset();
"#,
    );
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "{\"1\":2}\n{\"b\":2}\n");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Binding a compiled typed static by reference inside eval() shares its storage, and every
/// later write through the reference or the property is converted or refused as PHP does.
#[test]
fn test_eval_binds_compiled_typed_statics_by_reference() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class TypedStatics {
    public static int $count = 1;
    public static int|string $either = 2;
    public static ?array $items = null;
}
function overwrite(&$slot, $value) { $slot = $value; }
function grow() {
    eval('$c = &TypedStatics::$count; $c = "42"; var_dump(TypedStatics::$count);
        try { overwrite($c, []); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
        try { TypedStatics::$count = "x"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
        try { TypedStatics::$either = []; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
        $list = &TypedStatics::$items; $list[] = 1;');
    return $c;
}
$kept = grow();
echo $kept, " ", TypedStatics::$count, " ", json_encode(TypedStatics::$items), "\n";
TypedStatics::$count += 8;
echo TypedStatics::$count, "\n";
"#,
    );
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(
        out.stdout,
        "int(42)\n\
Cannot assign array to reference held by property TypedStatics::$count of type int\n\
Cannot assign string to property TypedStatics::$count of type int\n\
Cannot assign array to property TypedStatics::$either of type string|int\n\
42 42 [1]\n50\n"
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}
