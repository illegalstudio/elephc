//! Purpose:
//! Regression tests for the owners an `ArrayAccess` subscript creates: the string `offsetGet()`
//! returns, and the offset or value passed to a method that returns or throws.
//!
//! Called from:
//! - The runtime-GC codegen integration suite.
//!
//! Key details:
//! - `$obj[$key]` lowers to an untyped runtime call, not to a method call, so its ownership rules
//!   are separate from those of `$obj->offsetGet($key)`.
//! - Offsets cover literals, concat scratch, owned strings, scalars, objects and boxed values.

use crate::support::*;

/// Classes and helpers shared by the fixtures: `Bag` returns, `Bad` throws from every method.
const PRELUDE: &str = r#"<?php
class Key { public int $v = 3; }
class Bag implements ArrayAccess {
    public function offsetExists(mixed $o): bool { return true; }
    public function offsetGet(mixed $o): string { return "off-" . (is_scalar($o) ? $o : gettype($o)); }
    public function offsetSet(mixed $o, mixed $v): void { echo gettype($o), "=", gettype($v), "|"; }
    public function offsetUnset(mixed $o): void { echo "unset ", gettype($o), "|"; }
}
class Bad implements ArrayAccess {
    public function offsetExists(mixed $o): bool { throw new Exception("exists " . gettype($o)); }
    public function offsetGet(mixed $o): string { throw new Exception("get " . gettype($o)); }
    public function offsetSet(mixed $o, mixed $v): void { throw new Exception("set " . gettype($o)); }
    public function offsetUnset(mixed $o): void { throw new Exception("unset " . gettype($o)); }
}
function boxed(mixed $v): mixed { return $v; }
function owned(int $n): string { return str_repeat("k", $n); }
"#;

/// Runs `body` after the shared prelude and requires `expected` output with no live heap block.
fn assert_clean(body: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(&format!("{PRELUDE}{body}"));
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, expected);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Every offset kind releases the returned string and any offset the caller owns.
#[test]
fn test_array_access_read_releases_result_and_offset() {
    assert_clean(
        r#"$b = new Bag();
var_dump($b["i"]);
for ($i = 0; $i < 3; $i++) { echo $b["i"], $b[$i], $b["k" . $i], $b[owned(3)], $b[boxed("m")], $b[boxed($i)], "|"; }
$key = boxed("loc"); $str = owned(2);
echo $b[$key], $b[$str], $key, $str, $b[new Key()], $b[[$argc]], $b[null], $b[1.5], $b[true];
"#,
        "string(5) \"off-i\"\n\
         off-ioff-0off-k0off-kkkoff-moff-0|\
         off-ioff-1off-k1off-kkkoff-moff-1|\
         off-ioff-2off-k2off-kkkoff-moff-2|\
         off-locoff-kklockkoff-objectoff-arrayoff-NULLoff-1.5off-1",
    );
}

/// A read result survives storage, return and boxing, and is discarded without a leak.
#[test]
fn test_array_access_read_result_consumers_are_balanced() {
    assert_clean(
        r#"class Holder { public string $s = ""; public mixed $m = null; }
function typed(Bag $b, int $n): string { return $b[$n]; }
function untyped(Bag $b, int $n): mixed { return $b[$n]; }
$b = new Bag(); $h = new Holder();
$b["dropped"];
$x = $b[1]; $y = $x; $x = "x"; $h->s = $b[2]; $h->m = $b[3];
$list = [$b[4], $b[5]]; $list[] = $b[6]; $map = ["k" => $b[7]];
echo $y, $h->s, $h->m, implode("", $list), $map["k"], typed($b, 8), untyped($b, 9);
echo $b["c"] . $b["d"], strlen($b["e"]), $b["f"] ?? "none", (new Bag())["g"], $b["h"][4];
$b2 = $argc > 0 ? $b["t"] : "no"; $b2 .= $b["u"]; echo $b2;
"#,
        "off-1off-2off-3off-4off-5off-6off-7off-8off-9off-coff-d5off-foff-ghoff-toff-u",
    );
}

/// `offsetGet()` may hand back storage the object or the caller still owns.
#[test]
fn test_array_access_read_does_not_free_shared_strings() {
    assert_clean(
        r#"class Shared implements ArrayAccess {
    private string $kept;
    public function __construct(int $n) { $this->kept = "keep" . $n; }
    public function offsetExists(mixed $o): bool { return true; }
    public function offsetGet(mixed $o): string { return is_int($o) ? $this->kept : $o; }
    public function offsetSet(mixed $o, mixed $v): void {}
    public function offsetUnset(mixed $o): void {}
}
$s = new Shared($argc); $key = owned(4); $box = boxed(owned(5));
for ($i = 0; $i < 3; $i++) { echo $s[$i], $s[$key], $s[$box], $s[owned(2)], $s["lit"], "|"; }
$copy = $s[0]; $copy .= "!"; echo $copy, $s[0], $key, $box;
"#,
        "keep1kkkkkkkkkkklit|keep1kkkkkkkkkkklit|keep1kkkkkkkkkkklit|keep1!keep1kkkkkkkkk",
    );
}

/// Interface-typed and nullable receivers return a boxed cell, which must be read as one.
#[test]
fn test_array_access_read_through_interface_and_nullable_receivers() {
    assert_clean(
        r#"function iface(ArrayAccess $a): void { echo $a["i"], $a[owned(2)], $a[boxed(3)], "|"; }
function nullable(?Bag $a): void { var_dump($a["i"]); echo $a[owned(2)], $a[boxed(3)], $a["n"] ?? "none", "|"; }
$b = new Bag(); iface($b); nullable($b);
"#,
        "off-ioff-kkoff-3|string(5) \"off-i\"\noff-kkoff-3off-n|",
    );
}

/// A throwing `offsetGet()` releases string, integer, object and boxed offsets.
#[test]
fn test_throwing_offset_get_releases_offset() {
    assert_clean(
        r#"function read(Bad $b, int $kind): string {
    return match ($kind) {
        0 => $b["i"], 1 => $b[7], 2 => $b["k" . $kind], 3 => $b[owned(40)],
        4 => $b[boxed("m")], 5 => $b[boxed(5)], 6 => $b[new Key()], default => $b[[$kind]],
    };
}
function iface(ArrayAccess $b): mixed { return $b[boxed("m")]; }
function nullable(?Bad $b): mixed { return $b[owned(40)]; }
$b = new Bad();
for ($kind = 0; $kind < 8; $kind++) {
    try { echo read($b, $kind); } catch (Exception $e) { echo $e->getMessage(), "|"; }
}
try { echo iface($b); } catch (Exception $e) { echo $e->getMessage(), "|"; }
try { echo nullable($b); } catch (Exception $e) { echo $e->getMessage(), "|"; }
$key = boxed("loc");
try { echo $b[$key]; } catch (Exception $e) { echo $e->getMessage(), $key; }
unset($e);
"#,
        "get string|get integer|get string|get string|get string|get integer|get object|get array|\
         get string|get string|get stringloc",
    );
}

/// Writes, `isset()`, `empty()` and `unset()` release their operands on normal return.
#[test]
fn test_array_access_write_isset_unset_release_operands() {
    assert_clean(
        r#"$b = new Bag();
$b["i"] = 1; $b[boxed("m")] = boxed("v"); $b[owned(40)] = owned(50); $b[$argc] = new Key(); $b[] = owned(30);
echo isset($b["i"]), isset($b[$argc]), isset($b[owned(40)]), isset($b[boxed("m")]), (int) empty($b[boxed("m")]), "|";
unset($b["i"]); unset($b[$argc]); unset($b[owned(40)]); unset($b[boxed("m")]);
$b[owned(2)] .= "x";
"#,
        "string=integer|string=string|string=string|integer=object|NULL=string|11110|\
         unset string|unset integer|unset string|unset string|string=string|",
    );
}

/// Throwing write, append, `isset()` and `unset()` methods leave no operand behind.
#[test]
fn test_throwing_array_access_write_isset_unset_release_operands() {
    assert_clean(
        r#"function run(Bad $b, int $kind): void {
    switch ($kind) {
        case 0: $b[boxed("m")] = boxed("v"); break;
        case 1: $b[owned(40)] = owned(50); break;
        case 2: $b[] = owned(30); break;
        case 3: echo isset($b[owned(40)]); break;
        case 4: echo isset($b[boxed("m")]); break;
        case 5: unset($b[owned(40)]); break;
        case 6: unset($b[boxed("m")]); break;
    }
}
function iface(ArrayAccess $b): void { $b[] = owned(30); }
function erased(mixed $b): void { $b[] = owned(30); }
$b = new Bad();
for ($kind = 0; $kind < 7; $kind++) {
    try { run($b, $kind); } catch (Exception $e) { echo $e->getMessage(), "|"; }
}
try { iface($b); } catch (Exception $e) { echo $e->getMessage(), "|"; }
try { erased($b); } catch (Exception $e) { echo $e->getMessage(); }
unset($e);
"#,
        "set string|set string|set NULL|exists string|exists string|unset string|unset string|set NULL|set NULL",
    );
}

/// A setter that saves the appended value before throwing keeps it alive for every receiver type.
///
/// Boxed receivers move an object or array into the argument box, so a caller-side unwind owner
/// would free the saved value. The heap summary stays clean in that case: the payload is read back.
#[test]
fn test_throwing_offset_set_keeps_the_value_it_saved() {
    assert_clean(
        r#"class Item { public int $v = 3; public function __destruct() { echo "drop|"; } }
class Keep extends Bag {
    public mixed $kept = null;
    public function offsetSet(mixed $o, mixed $v): void { $this->kept = $v; throw new Exception("set"); }
}
function append(int $kind, Keep $k, ArrayAccess $i, ?Keep $n, mixed $m): void {
    switch ($kind) {
        case 0: $k[] = new Item(); break;
        case 1: $i[] = new Item(); break;
        case 2: $n[] = new Item(); break;
        case 3: $m[] = new Item(); break;
        case 4: $n[] = [1, owned(3)]; break;
        case 5: $m[] = [1, owned(3)]; break;
        case 6: $n[] = owned(4); break;
        case 7: $m[] = owned(4); break;
        case 8: $n[] = boxed(new Item()); break;
        case 9: $m[] = boxed(new Item()); break;
    }
}
$k = new Keep();
for ($kind = 0; $kind < 10; $kind++) {
    try { append($kind, $k, $k, $k, $k); } catch (Exception $e) { echo $e->getMessage(), ":"; }
    unset($e);
    $reuse = [owned(3), owned(30), new Key()];
    $v = $k->kept;
    echo $v instanceof Item ? $v->v : (is_array($v) ? implode(",", $v) : $v), "|";
    unset($v);
    $k->kept = null;
}
"#,
        "set:3|drop|set:3|drop|set:3|drop|set:3|drop|set:1,kkk|set:1,kkk|set:kkkk|set:kkkk|set:3|drop|set:3|drop|",
    );
}
