//! Purpose:
//! Keeps escaped eval parameter references independent of temporary object receivers.
//!
//! Called from:
//! - The executable runtime ownership CI suite.
//!
//! Key details:
//! - Arrays, instance/static properties and closures retain persistent reference cells.
//! - Surviving receivers and ordinary variables continue to observe writes in both directions.

use crate::support::*;

/// Native numeric and named variadic markers publish immediately into one eval reference.
#[test]
fn test_eval_native_mixed_variadic_markers_keep_shared_reference_bundle() {
    let source = r#"<?php
function nativeMixedVariadicMarkers(callable $reader, &...$values): void {
    $values[0] = 'first';
    echo $reader(), '|';
    $values['named'] = 'last';
    echo $reader(), '|';
}
eval('class NativeVariadicStagingEvalMarker {}
$value = "before";
$reader = function () use (&$value): mixed { return $value; };
nativeMixedVariadicMarkers($reader, $value, named: $value);
echo $value, "|";
unset($reader, $value);');
"#;
    let expected = "first|last|last|";
    let (output, assembly) = compile_and_run_with_heap_debug_and_asm(source);
    preserve_stdout_mismatches(source, &assembly, std::slice::from_ref(&output), &[expected]);
    assert!(output.success, "stdout={} stderr={}", output.stdout, output.stderr);
    assert_eq!(output.stdout, expected);
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
    assert!(!output.stderr.contains("Warning:"), "{}", output.stderr);
}

/// Native reference returns can retain a Mixed argument staged from an existing eval PHPRef.
#[test]
fn test_eval_native_mixed_reference_return_owns_staging_cell() {
    let source = r#"<?php
function &nativeMixedStagingIdentity(mixed &$value): mixed { return $value; }
eval('class NativeMixedStagingEvalMarker {}
$fresh = "fresh";
echo nativeMixedStagingIdentity($fresh), "|";
$value = "before";
$alias =& $value;
echo nativeMixedStagingIdentity($value), ":";
$value = "after";
echo $alias, "|";
unset($alias, $value, $fresh);');
"#;
    let expected = "fresh|before:after|";
    let (output, assembly) = compile_and_run_with_heap_debug_and_asm(source);
    preserve_stdout_mismatches(source, &assembly, std::slice::from_ref(&output), &[expected]);
    assert!(output.success, "stdout={} stderr={}", output.stdout, output.stderr);
    assert_eq!(output.stdout, expected);
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
    assert!(!output.stderr.contains("Warning:"), "{}", output.stderr);
}

/// A native output builtin publishes before a reentrant eval reader observes the shared reference.
#[test]
fn test_eval_native_mixed_signal_output_keeps_reference_identity() {
    let source = r#"<?php
function nativeMixedSignalOutput(mixed &$output, callable $reader): void {
    pcntl_sigprocmask(SIG_BLOCK, [SIGKILL], $output);
    echo (int)is_array($reader()), '|';
}
eval('class NativeSignalStagingEvalMarker {}
$value = "before";
$alias =& $value;
$reader = function () use (&$value): mixed { return $value; };
nativeMixedSignalOutput($value, $reader);
echo (int)is_array($value), ":", (int)is_array($alias), "|";
unset($reader, $alias, $value);');
"#;
    let expected = "1|1:1|";
    let (output, assembly) = compile_and_run_with_heap_debug_and_asm(source);
    preserve_stdout_mismatches(source, &assembly, std::slice::from_ref(&output), &[expected]);
    assert!(output.success, "stdout={} stderr={}", output.stdout, output.stderr);
    assert_eq!(output.stdout, expected);
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
    assert!(!output.stderr.contains("Warning:"), "{}", output.stderr);
}

/// Array-property writes separate orphan references while retaining genuinely shared elements.
#[test]
fn test_eval_property_array_clone_separates_orphan_references() {
    let source = r#"<?php
class NativeOrphanArrayClone { public array $items = []; }
$source = $argc > 0 ? '
class EvalOrphanArrayClone { public array $items = []; }
function exerciseOrphanArrayClone($original, $key, bool $shared): void {
    $value = "before";
    $original->items = [$key => &$value];
    if (!$shared) { unset($value); }
    $copy = clone $original;
    $copy->items[$key] = "after";
    echo $original->items[$key], ":", $copy->items[$key];
    if ($shared) { echo ":", $value; }
    echo "|";
    unset($value, $copy, $original);
}
foreach ([0, "key\\0part"] as $key) {
    exerciseOrphanArrayClone(new NativeOrphanArrayClone(), $key, false);
    exerciseOrphanArrayClone(new NativeOrphanArrayClone(), $key, true);
    exerciseOrphanArrayClone(new EvalOrphanArrayClone(), $key, false);
    exerciseOrphanArrayClone(new EvalOrphanArrayClone(), $key, true);
}
unset($key);
' : '';
eval($source); unset($source);
"#;
    let (out, assembly) = compile_and_run_with_heap_debug_and_asm(source);
    let expected = "before:after|after:after:after|".repeat(4);
    preserve_stdout_mismatches(source, &assembly, std::slice::from_ref(&out), &[&expected]);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, expected);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
    assert!(!out.stderr.contains("Warning:"), "{}", out.stderr);
}

/// Escaped property references outlive temporary receivers and retain caller alias identities.
#[test]
fn test_eval_property_reference_escape_owners_bundle() {
    let source = r#"<?php
$source = $argc > 0 ? '
class EscBox { public $value = "old"; public $ref; }
class EscHolder { public static $ref; }
function escFresh(): EscBox { return new EscBox(); }
function escArray(&$value) { return [&$value]; }
function escProperty(EscBox $holder, &$value) { $holder->ref = &$value; }
function escStatic(&$value) { EscHolder::$ref = &$value; }
function escClosure(&$value) { return function () use (&$value) { $value .= "+c"; return $value; }; }
$a = escArray(escFresh()->value); $f1 = new EscBox(); $f1->value = "filler";
echo $a[0], "|"; $a[0] = "a"; echo $a[0], "|";
$holder = new EscBox(); escProperty($holder, escFresh()->value); $f2 = new EscBox(); $f2->value = "filler";
echo $holder->ref, "|"; $holder->ref = "p"; echo $holder->ref, "|";
escStatic(escFresh()->value); $f3 = new EscBox(); $f3->value = "filler";
echo EscHolder::$ref, "|"; EscHolder::$ref = "s"; echo EscHolder::$ref, "|";
$closure = escClosure(escFresh()->value); echo $closure(), "|", $closure(), "|";
EscHolder::$ref = null; unset($a, $holder, $closure, $f1, $f2, $f3);
$box = new EscBox(); $a = escArray($box->value);
$box->value = "b1"; echo $a[0], "|"; $a[0] = "a1"; echo $box->value, "|";
$holder = new EscBox(); escProperty($holder, $box->value);
$box->value = "b2"; echo $holder->ref, "|"; $holder->ref = "h2"; echo $box->value, "|";
escStatic($box->value); $box->value = "b3"; echo EscHolder::$ref, "|";
EscHolder::$ref = "s3"; echo $box->value, "|";
$x = "x0"; $control = escArray($x); $x = "x1"; echo $control[0], "|";
EscHolder::$ref = null; unset($box, $a, $holder, $x, $control);
function escNoEscape(&$value): void { $value = "non-escaping"; }
$plain = new EscBox(); escNoEscape($plain->value);
$copy = clone $plain; $copy->value = "copy"; echo $plain->value, "|";
$shared = escArray($plain->value); $copy = clone $plain;
$copy->value = "shared"; echo $plain->value, "|";
unset($plain, $copy, $shared);
$orphan = "before"; $original = [&$orphan]; unset($orphan);
$copy = $original; $copy[0] = "copied";
echo $original[0], ":", $copy[0], "|";
unset($original); echo $copy[0], "|"; unset($copy);
' : '';
eval($source); unset($source);
"#;
    let (out, assembly) = compile_and_run_with_heap_debug_and_asm(source);
    let expected = "old|a|old|p|old|s|old+c|old+c+c|b1|a1|b2|h2|b3|s3|x1|non-escaping|shared|before:copied|copied|";
    preserve_stdout_mismatches(source, &assembly, std::slice::from_ref(&out), &[expected]);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, expected);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
    assert!(!out.stderr.contains("Warning:"), "{}", out.stderr);
}

/// A by-reference loop over a temporary array releases it, and rebinding a `global` name only
/// rebinds the local.
///
/// `foreach ([10, 20] as &$c)` leaked the temporary and every element cell read from it; the
/// loop variable keeps the last element. `$G =& $o` inside a function that declared `global $G`
/// left the name resolving to the global, so the local never saw `$o` and the global was written.
#[test]
fn test_eval_reference_loop_temporaries_and_global_rebind_are_heap_clean() {
    let source = r#"<?php
eval(<<<'PHP'
foreach ([10, 20] as &$c) { $c++; }
$x = [7, 7, 7];
echo $c, json_encode($x), "|";
$a = [1, 2, 3]; $d =& $a;
foreach ([30, 40] as &$d) { }
$y = [5, 5];
echo json_encode([$a, $d, $y]), "|";
function mk() { return [1, 2, 3]; }
foreach (mk() as $k => &$e) { if ($k == 1) { break; } }
echo $e, "|";
function rebound() {
    global $G; $h =& $G; $o = [8, 8]; $G =& $o; $z = [7, 7, 7];
    return json_encode([$h, $G, $z]);
}
$G = [1, 2];
echo rebound(), json_encode($G), "|";
PHP);
"#;
    // php -n prints exactly this.
    let expected = "21[7,7,7]|[[1,2,3],40,[5,5]]|2|[[1,2],[8,8],[7,7,7]][1,2]|";
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, expected);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A `static` slot owns its initializer's value once: retaining the plain result on top of the
/// owned cell gave the slot two references and the request-end release returned only one.
#[test]
fn test_eval_static_initializer_is_released_once_at_request_end() {
    let source = r#"<?php
eval(<<<'PHP'
function a() { static $s = "abc"; $s .= "x"; return $s; }
function b() { static $s = [1]; $s[] = 2; return json_encode($s); }
function c() { static $s = 1; return ++$s; }
echo a(), a(), b(), b(), c(), c(), "\n";
PHP);
"#;
    // php -n prints exactly this.
    let expected = "abcxabcxx[1,2][1,2,2]23\n";
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, expected);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A property bound by reference to an array element, through a by-reference argument or
/// directly, owns the element's value once. The bind read the element as an OWNED value, handed
/// it to the property storage (which retained its own) and never gave its own reference back.
#[test]
fn test_eval_property_reference_to_an_array_element_is_heap_clean() {
    let source = r#"<?php
eval(<<<'PHP'
class Bag {
    protected array $attributes = [];
    public int $n = 0;
    public function initialize(array &$attributes): void { $this->attributes = &$attributes; }
    public function set(string $n, mixed $v): void { $this->attributes[$n] = $v; }
}
$s = ['k' => []];
$bag = new Bag(); $bag->initialize($s['k']); $bag->set('a', 1);
echo json_encode($s), "|";
$t = ['k' => 5];
$bag->n = &$t['k']; $t['k'] = 6;
echo $bag->n, "\n";
PHP);
"#;
    // php -n prints exactly this.
    let expected = "{\"k\":{\"a\":1}}|6\n";
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, expected);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A bag keeping `&$session[$key]` through a `$session = &$_SESSION` alias writes through to
/// `$_SESSION` after the binding method returned, and releases everything it held.
#[test]
fn test_eval_reference_to_a_session_slot_is_heap_clean() {
    let source = r#"<?php
eval(<<<'PHP'
class Bag {
    protected array $attributes = [];
    public function __construct(private string $key) {}
    public function getStorageKey(): string { return $this->key; }
    public function initialize(array &$attributes): void { $this->attributes = &$attributes; }
    public function set(string $n, mixed $v): void { $this->attributes[$n] = $v; }
    public function get(string $n): mixed { return $this->attributes[$n] ?? null; }
}
class Storage {
    private array $bags = [];
    public function register(Bag $bag): void { $this->bags[$bag->getStorageKey()] = $bag; }
    public function load(?array &$session = null): void {
        if (null === $session) {
            $session = &$_SESSION;
        }
        foreach ($this->bags as $bag) {
            $key = $bag->getStorageKey();
            $session[$key] = isset($session[$key]) && \is_array($session[$key]) ? $session[$key] : [];
            $bag->initialize($session[$key]);
        }
    }
}
$_SESSION = ['_attrs' => ['old' => 1]];
$bag = new Bag('_attrs');
$meta = new Bag('_meta');
$st = new Storage();
$st->register($bag);
$st->register($meta);
$st->load();
$bag->set('new', 2);
$meta->set('t', 3);
echo json_encode($_SESSION), ' ', $bag->get('old'), "\n";
PHP);
"#;
    // php -n prints exactly this.
    let expected = "{\"_attrs\":{\"old\":1,\"new\":2},\"_meta\":{\"t\":3}} 1\n";
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, expected);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A property passed by reference is a plain value again once the call returns: php keeps a
/// property a reference only while another holder of the reference set exists, so a clone made
/// after the call copies the value, and writing the clone leaves the original alone. A reference
/// that did escape (`return [&$v]`) stays shared.
#[test]
fn test_eval_by_reference_argument_property_is_plain_after_the_call_heap_clean() {
    let source = r#"<?php
eval(<<<'PHP'
class Box { public $value = "old"; public $list = [1]; }
class Setter { function set(&$v) { $v = "set"; } function push(&$v) { $v[] = 2; } }
function plain(&$v) { $v = "plain"; }
function elem(&$v) { $v[0] = 5; }
function keep(&$v) { return [&$v]; }
$a = new Box(); plain($a->value);
$b = clone $a; $b->value = "clone"; echo $a->value, "|", $b->value, "|";
$s = new Setter(); $c = new Box(); $s->set($c->value); $s->push($c->list);
$d = clone $c; $d->value = "d"; $d->list[] = 9;
echo $c->value, "|", json_encode($c->list), "|", json_encode($d->list), "|";
$g = new Box(); elem($g->list);
$h = clone $g; $h->list[] = 9;
echo json_encode($g->list), "|", json_encode($h->list), "|";
$e = new Box(); $kept = keep($e->value); $f = clone $e; $f->value = "shared";
echo $e->value, "|", $kept[0], "\n";
PHP);
"#;
    // php -n prints exactly this.
    let expected = "plain|clone|set|[1,2]|[1,2,9]|[5]|[5,9]|shared|shared\n";
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, expected);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A by-reference write whose destructor runs a by-reference call of its own decides each
/// writeback on its own: the nested call's phase must not leak into the outer one, nor the
/// outer one into the nested call.
#[test]
fn test_eval_nested_by_reference_writeback_in_a_destructor_is_heap_clean() {
    let source = r#"<?php
eval(<<<'PHP'
class Box { public $value = "old"; public $list = [1]; }
class D { function __destruct() { global $other; setIt($other->value); $other->list[] = 3; } }
function setIt(&$v) { $v = "inner"; }
function outer(&$v) { $d = new D; $v[0] = 5; $d = null; $v[1] = 6; }
$main = new Box(); $other = new Box();
outer($main->list);
$c1 = clone $main; $c1->list[] = 9; $c2 = clone $other; $c2->value = "c2"; $c2->list[] = 8;
echo json_encode($main->list), "|", json_encode($c1->list), "|", $other->value, "|", $c2->value, "|", json_encode($other->list), "|", json_encode($c2->list), "\n";
PHP);
"#;
    // php -n prints exactly this.
    let expected = "[5,6]|[5,6,9]|inner|c2|[1,3]|[1,3,8]\n";
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, expected);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// The reload after an `eval()` barrier stores an owned value (null for a name the fragment
/// never defined, the fragment's own value otherwise) into every synchronized local. A
/// reference bind of such a name used to overwrite that slot with the cell address and lose the
/// value: one boxed block leaked per bound name.
#[test]
fn test_reference_bind_after_an_eval_barrier_is_heap_clean() {
    let source = r#"<?php
class R { public mixed $value = [1]; }
function run(): void {
    eval('function f($a) { return $a; }');
    eval('$defined = 5;');
    $arr = [1, 2];
    $t =& $arr;
    $t[] = 3;
    $o = new R();
    $p =& $o->value;
    $p[] = 4;
    $defined =& $arr;
    echo count($arr), "|", count($o->value), "|", count($defined), "\n";
}
run();
"#;
    // php -n prints exactly this.
    let expected = "3|2|3\n";
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, expected);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}
