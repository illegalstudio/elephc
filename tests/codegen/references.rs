//! Purpose:
//! End-to-end tests for PHP reference machinery: aliasing a local to an object
//! property (`$x = &$obj->prop`) with write-through in both directions, by-reference
//! function/method returns (`function &f()`, `function &m()`), capturing them with
//! `$x = &call()`, object properties passed to by-reference method/constructor parameters,
//! and the constant-propagation soundness fix for reference-bound locals.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - A reference property's slot holds a pointer to a 16-byte ref-cell; reads and writes
//!   on either the local alias or the property dereference the shared cell, so a write
//!   through one side is observed through the other.
//! - Resolved by-reference returns transfer a managed cell owner to `$x = &call()`;
//!   borrowed cells remain non-owning. Ordinary value calls copy the referenced value.
//! - Every raw cell pointer travels in the integer result register, including cells
//!   containing a string pair or a float, without using string/float result registers.

use crate::support::*;

/// `$s = &$_SESSION` must alias the superglobal itself, in a function and at top level.
///
/// A superglobal has no frame slot, and the local-to-local alias used to bind the target to a
/// stray, empty slot named `_SESSION`: reads through the alias saw null and writes never reached
/// the superglobal (Symfony's session storage binds its bags this way). Expected output is
/// `php -n` 8.5.10's.
#[test]
fn test_reference_alias_of_superglobal_writes_through() {
    let out = compile_and_run(
        r#"<?php
function load(): void {
    $session = &$_SESSION;
    $r = &$session["a"];
    echo $r["x"], "|";
    $session["b"] = str_repeat("cd", 2);
}
$_SESSION = ["a" => ["x" => str_repeat("ab", 3)]];
load();
echo json_encode($_SESSION), "|";
$s2 = &$_SESSION;
$s2["c"] = 1;
echo json_encode($_SESSION);
"#,
    );
    assert_eq!(
        out,
        r#"ababab|{"a":{"x":"ababab"},"b":"cdcd"}|{"a":{"x":"ababab"},"b":"cdcd","c":1}"#
    );
}

/// A property and an array element can take a reference to a superglobal, and writes through
/// either reach the superglobal itself, as in php.
///
/// `$this->serverData = &$_SERVER` (Monolog's `WebProcessor`) bound a stray frame slot named
/// `_SERVER` and left the property a copy, and `['q' => &$_GET]` threw on the CLI and dropped a
/// nested write (`$box['q']['hit'] = ...`) everywhere. The superglobal's shared cell now holds a
/// boxed Mixed in every mode, which properties, elements and locals all share. Expected output
/// is `php -n` 8.5.10's; the heap must end clean.
#[test]
fn test_property_and_element_references_to_superglobals_write_through() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class WebProcessor {
    protected $serverData;
    public function __construct() { $this->serverData = &$_SERVER; }
    public function uri() { return $this->serverData['REQUEST_URI'] ?? 'none'; }
    public function set($k, $v) { $this->serverData[$k] = $v; }
}
$_SERVER['REQUEST_URI'] = '/before';
$p = new WebProcessor();
echo $p->uri(), "|";
$_SERVER['REQUEST_URI'] = '/after';
echo $p->uri(), "|";
$p->set('ADDED', 'yes');
echo $_SERVER['ADDED'] ?? 'missing', "|";
$_GET['seed'] = 's';
$box = ['q' => &$_GET];
$box['q']['hit'] = 'x';
echo $_GET['hit'] ?? 'missing', ":", count($_GET), "|";
function local_alias() { $s = &$_SERVER; $s['LOCAL'] = 'l'; }
local_alias();
echo $_SERVER['LOCAL'] ?? 'missing';
unset($p, $box);
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "/before|/after|yes|x:2|l");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A by-reference parameter forwarded to another by-reference parameter after an update keeps
/// the caller's cell representation.
///
/// `$c = $c + 1` (or `++$c`) types `$c` gradual, and the forwarding call site then re-stored the
/// PARAMETER's slot as boxed `Mixed`, while the cell is the caller's raw `int`: the body unboxed
/// the integer as a pointer and segfaulted. Symfony's `FlattenException::flattenArgs(array
/// $args, int $level = 0, int &$count = 0)` has this shape and killed every error page.
/// Expected output is `php -n` 8.5.10's.
#[test]
fn test_updated_by_ref_param_forwarded_by_reference_keeps_caller_cell() {
    let out = compile_and_run(
        r#"<?php
function h(int &$c): void { ++$c; }
function g(int &$c): int { $c = $c + 1; h($c); return $c; }
function flatten(array $args, int $level = 0, int &$count = 0): int {
    foreach ($args as $value) {
        ++$count;
        if (is_array($value)) { flatten($value, $level + 1, $count); }
    }
    return $count;
}
$x = 5;
echo g($x), "|", $x, "|", flatten([1, [2, [3, 4]], 5]);
"#,
    );
    assert_eq!(out, "7|7|7");
}

/// A local bound to a newly appended nested slot must share writes with that slot.
#[test]
fn test_reference_to_nested_array_append_slot_writes_through() {
    let out = compile_and_run(
        r#"<?php
$items = ["event" => []];
$prior = "keep";
$slot = &$prior;
$slot = &$items["event"][];
$slot = "ready";
echo $prior, "|", $items["event"][0];
"#,
    );
    assert_eq!(out, "keep|ready");
}

/// A fresh by-reference foreach value must be canonical null when the source is empty.
/// Capturing it by reference immediately afterwards exercises the raw-to-ref-cell path,
/// which previously promoted an uninitialized frame word when the loop ran zero times.
#[test]
fn test_empty_foreach_initializes_fresh_by_ref_value_before_capture() {
    let out = compile_and_run(
        r#"<?php
$items = [1];
array_pop($items);
foreach ($items as &$value) {
}
$read = function () use (&$value): mixed {
    return $value;
};
echo is_null($read()) ? "null" : "not-null";
$value = "updated";
echo "|", $read();
"#,
    );
    assert_eq!(out, "null|updated");
}

/// `$x = &$obj->prop` aliases a scalar property: writing the local updates the property
/// and writing the property updates the local (write-through in both directions).
#[test]
fn test_reference_to_scalar_property_writes_through_both_ways() {
    let out = compile_and_run(
        "<?php
        class C { public int $v = 1; }
        $o = new C();
        $r = &$o->v;
        $r = 5;
        echo $o->v, \"\\n\";
        $o->v = 9;
        echo $r, \"\\n\";",
    );
    assert_eq!(out, "5\n9\n");
}

/// A later local alias promotes the unbound path after a conditional property reference.
#[test]
fn test_conditional_property_reference_then_local_alias() {
    let out = compile_and_run(
        r#"<?php
class ConditionalRefBox { public int $value = 1; }
function update_conditional_ref(bool $bind): int {
    $local = 1;
    $box = new ConditionalRefBox();
    if ($bind) {
        $local =& $box->value;
    }
    $alias =& $local;
    $alias = 7;
    return $local;
}
echo update_conditional_ref(false) . '|' . update_conditional_ref(true);
"#,
    );
    assert_eq!(out, "7|7");
}

/// `$x = &$obj->prop` aliases an array property: appends through the alias are observed
/// through the property, and clearing the alias to `[]` empties the property (the shape
/// used by `$instanceof = []` after capturing a reference).
#[test]
fn test_reference_to_array_property_appends_and_clears() {
    let out = compile_and_run(
        "<?php
        class C { public array $v = []; }
        $o = new C();
        $r = &$o->v;
        $r[] = 1;
        $r[] = 2;
        echo implode(',', $o->v), \"\\n\";
        $r = [];
        echo count($o->v), \"\\n\";
        $r[] = 9;
        echo $o->v[0], \"\\n\";",
    );
    assert_eq!(out, "1,2\n0\n9\n");
}

/// Two declared properties bound by reference share one cell and observe writes both ways.
#[test]
fn test_property_to_property_reference_assignment_writes_through() {
    let out = compile_and_run(
        "<?php
        class RefPropertyBox {
            public array $refs = [];
            public function bind(RefPropertyBox $source): void {
                $this->refs = &$source->refs;
            }
        }
        $source = new RefPropertyBox();
        $target = new RefPropertyBox();
        $target->bind($source);
        $source->refs[] = 'source';
        echo $target->refs[0], \"\\n\";
        $target->refs[] = 'target';
        echo $source->refs[1], \"\\n\";",
    );
    assert_eq!(out, "source\ntarget\n");
}

/// Reassigning the reference to a non-empty, differently-typed array literal boxes the
/// literal's elements so the property's `Array(Mixed)` reads stay valid (regression: the
/// raw `Array(Int)`/`Array(Str)` payload was stored unboxed and read back as garbage).
#[test]
fn test_reference_array_reassigned_to_typed_literal_boxes_elements() {
    let out = compile_and_run(
        "<?php
        class C { public array $v = []; }
        $o = new C();
        $r = &$o->v;
        $r[] = 1;
        echo implode(',', $o->v), \"\\n\";
        $r = [42, 43];
        echo implode(',', $o->v), \"\\n\";
        echo $o->v[0], \"\\n\";
        echo count($o->v), \"\\n\";
        $r = ['a', 'b', 'c'];
        echo implode('-', $o->v), \"\\n\";",
    );
    assert_eq!(out, "1\n42,43\n42\n2\na-b-c\n");
}

/// The property keeps its declared default until the reference writes through it.
#[test]
fn test_reference_property_keeps_default_until_written() {
    let out = compile_and_run(
        "<?php
        class C { public int $v = 7; }
        $o = new C();
        echo $o->v, \"\\n\";
        $r = &$o->v;
        echo $r, \"\\n\";
        $r = 11;
        echo $o->v, \"\\n\";",
    );
    assert_eq!(out, "7\n7\n11\n");
}

/// A side-effecting receiver in a target-direction property bind is evaluated once, and the
/// resulting object reference property survives main-frame cleanup.
#[test]
fn test_target_reference_to_temporary_receiver_evaluates_once() {
    let out = compile_and_run(
        r#"<?php
class TmpReceiver { public $value; }
function index_once(): int { global $calls; $calls++; return 0; }
$calls = 0;
$items = [new TmpReceiver];
$source = 1;
$items[index_once()]->value =& $source;
$source = 5;
var_dump($items[0]->value, $calls);
"#,
    );
    assert_eq!(out, "int(5)\nint(1)\n");
}

/// `isset()` probes the owner-slot marker and dereferenced value without triggering a typed
/// uninitialized-property read, including properties promoted to reference-cell storage.
#[test]
fn test_isset_reference_properties_respects_initialization_and_null() {
    let out = compile_and_run(
        r#"<?php
class ReferenceIssetBox {
    public int $typed;
    public mixed $nullable = null;
    public int $zero = 0;

    public function &typedRef(): int { return $this->typed; }
    public function &nullableRef(): mixed { return $this->nullable; }
    public function &zeroRef(): int { return $this->zero; }
}
$box = new ReferenceIssetBox();
var_dump(isset($box->typed), isset($box->nullable), isset($box->zero));
$box->typed = 7;
$alias =& $box->nullable;
$alias = "set";
var_dump(isset($box->typed), isset($box->nullable));
"#,
    );
    assert_eq!(
        out,
        "bool(false)\nbool(false)\nbool(true)\nbool(true)\nbool(true)\n"
    );
}

/// Unsetting an element through an array by-reference parameter publishes a relocated sparse hash
/// through the shared cell, so string and integer-key removals are both visible to the caller.
#[test]
fn test_unset_array_element_through_by_ref_parameter() {
    let out = compile_and_run(
        r#"<?php
function remove_ref_key(array &$values, mixed $key): void {
    unset($values[$key]);
}
$assoc = ["keep" => 1, "drop" => 2];
$copy = $assoc;
remove_ref_key($assoc, "drop");
echo count($assoc), ":", isset($assoc["drop"]) ? "bad" : "assoc", ":", count($copy), "|";
$list = [10, 20, 30];
remove_ref_key($list, 1);
echo count($list), ":", array_is_list($list) ? "list" : "assoc", ":", $list[2];
"#,
    );
    assert_eq!(out, "1:assoc:2|2:assoc:30");
}

/// A by-reference free function returns a reference to a property; `$x = &f()` aliases it
/// and a write through `$x` updates the property.
#[test]
fn test_by_reference_function_return_aliases_property() {
    let out = compile_and_run(
        "<?php
        class C { public int $v = 10; }
        function &getv(C $o) { return $o->v; }
        $o = new C();
        $r = &getv($o);
        $r = 77;
        echo $o->v, \"\\n\";",
    );
    assert_eq!(out, "77\n");
}

/// A by-reference method returns a reference to `$this->prop`; `$x = &$o->m()` aliases it
/// and appends through the alias update the property's array.
#[test]
fn test_by_reference_method_return_aliases_property() {
    let out = compile_and_run(
        "<?php
        class Box {
            public array $items = [];
            public function &ref() { return $this->items; }
        }
        $b = new Box();
        $r = &$b->ref();
        $r[] = 'x';
        $r[] = 'y';
        echo implode(',', $b->items), \"\\n\";",
    );
    assert_eq!(out, "x,y\n");
}

/// Plain local-to-local aliasing writes through in both directions, even when a write
/// goes through the other alias between reads (regression: reference-bound locals must
/// not carry stale propagated constants).
#[test]
fn test_local_alias_write_through_not_constant_folded() {
    let out = compile_and_run(
        "<?php
        $a = 1;
        $b = &$a;
        $b = 5;
        $a = 7;
        echo $b, \"\\n\";",
    );
    assert_eq!(out, "7\n");
}

/// A by-reference closure returning a captured object's property, called through a variable,
/// aliases the property so appends through the captured reference reach it.
#[test]
fn test_by_reference_closure_return_via_variable() {
    let out = compile_and_run(
        "<?php
        class C { public array $items = []; }
        $o = new C();
        $f = function &() use ($o) { return $o->items; };
        $ref = &$f();
        $ref[] = 'a';
        $ref[] = 'b';
        echo implode(',', $o->items), \"\\n\";",
    );
    assert_eq!(out, "a,b\n");
}

/// An immediately-invoked by-reference closure returning a captured object's property
/// aliases that property.
#[test]
fn test_by_reference_closure_immediate_invoke() {
    let out = compile_and_run(
        "<?php
        class C { public array $items = []; }
        $o = new C();
        $ref = &(function &() use ($o) { return $o->items; })();
        $ref[] = 'x';
        echo implode(',', $o->items), \"\\n\";",
    );
    assert_eq!(out, "x\n");
}

/// Binds an arrow closure that returns a reference to `$this->prop`, captures the reference,
/// mutates it through the alias, and clears it through the same shared property cell.
#[test]
fn test_closure_bind_by_reference_return_writes_through() {
    let out = compile_and_run(
        "<?php
        class Loader { public array $instanceof = []; }
        $loader = new Loader();
        $instanceof = &\\Closure::bind(fn &() => $this->instanceof, $loader, $loader)();
        $instanceof[] = 'RouteA';
        echo implode(',', $loader->instanceof), \"\\n\";
        $instanceof = [];
        echo count($loader->instanceof), \"\\n\";",
    );
    assert_eq!(out, "RouteA\n0\n");
}

/// Verifies an immediate by-reference bind inside an unrelated method resolves `$this` against
/// the receiver object and writes through the returned property cell.
#[test]
fn test_closure_bind_by_reference_inside_method_uses_bound_receiver() {
    let out = compile_and_run(
        r#"<?php
class BoundStore { public array $items = []; }
class StoreWriter {
    public function write(BoundStore $store): string {
        $items = &\Closure::bind(fn &() => $this->items, $store, $store)();
        $items[] = "written";
        return implode(",", $store->items);
    }
}
echo (new StoreWriter())->write(new BoundStore());
"#,
    );
    assert_eq!(out, "written");
}

/// `$x = &$obj->prop` aliases a `string` property: the cell pointer is one word, so the
/// write-through works despite the string ABI normally using a `{ptr,len}` register pair.
#[test]
fn test_reference_to_string_property_writes_through_both_ways() {
    let out = compile_and_run(
        "<?php
        class C { public string $s = \"init\"; }
        $o = new C();
        $r = &$o->s;
        $r = \"viaref\";
        echo $o->s, \"\\n\";
        $o->s = \"viaprop\";
        echo $r, \"\\n\";",
    );
    assert_eq!(out, "viaref\nviaprop\n");
}

/// `$x = &$obj->prop` aliases a `float` property: the cell pointer is one word, so the
/// write-through works despite floats normally returning in a floating-point register.
#[test]
fn test_reference_to_float_property_writes_through_both_ways() {
    let out = compile_and_run(
        "<?php
        class C { public float $f = 1.5; }
        $o = new C();
        $r = &$o->f;
        $r = 3.25;
        echo $o->f, \"\\n\";
        $o->f = 9.75;
        echo $r, \"\\n\";",
    );
    assert_eq!(out, "3.25\n9.75\n");
}

/// A by-reference free function returning a `string` property: the caller binds the cell
/// pointer (one word) and a write through the alias updates the property.
#[test]
fn test_by_reference_function_returns_string_property() {
    let out = compile_and_run(
        "<?php
        class C { public string $s = \"init\"; }
        function &slot(C $o): string { return $o->s; }
        $o = new C();
        $r = &slot($o);
        $r = \"viafunc\";
        echo $o->s, \"\\n\";",
    );
    assert_eq!(out, "viafunc\n");
}

/// A by-reference free function returning a `float` property aliases it through the cell
/// pointer rather than the float result register.
#[test]
fn test_by_reference_function_returns_float_property() {
    let out = compile_and_run(
        "<?php
        class C { public float $f = 1.5; }
        function &slot(C $o): float { return $o->f; }
        $o = new C();
        $r = &slot($o);
        $r = 9.75;
        echo $o->f, \"\\n\";",
    );
    assert_eq!(out, "9.75\n");
}

/// A by-reference method returning a `string` property aliases `$this->prop`; the method
/// call result is stored single-word so the alias dereferences the right cell.
#[test]
fn test_by_reference_method_returns_string_property() {
    let out = compile_and_run(
        "<?php
        class Holder {
            public string $tag = \"h0\";
            public function &tagSlot(): string { return $this->tag; }
        }
        $h = new Holder();
        $t = &$h->tagSlot();
        $t = \"viamethod\";
        echo $h->tag, \"\\n\";",
    );
    assert_eq!(out, "viamethod\n");
}

/// An immediately invoked `Closure::bind` over a string property returns a reference to
/// `$this->prop`, which remains shared when captured and mutated through the alias.
#[test]
fn test_closure_bind_by_reference_string_property() {
    let out = compile_and_run(
        "<?php
        class C { public string $s = \"init\"; }
        $c = new C();
        $ref = &\\Closure::bind(fn &() => $this->s, $c, $c)();
        $ref = \"bound\";
        echo $c->s, \"\\n\";
        $c->s = \"viaprop\";
        echo $ref, \"\\n\";",
    );
    assert_eq!(out, "bound\nviaprop\n");
}

/// A by-reference `Closure::bind` stored in a variable and called separately (not invoked
/// immediately) still aliases the bound property: the assignment tracks the bound closure as a
/// static callable so `$bound()` lowers to a direct call carrying the cell pointer, instead of
/// the generic descriptor invoker which would box the result.
#[test]
fn test_closure_bind_by_reference_stored_in_variable() {
    let out = compile_and_run(
        "<?php
        class C { public array $items = []; }
        $o = new C();
        $bound = \\Closure::bind(fn &() => $this->items, $o, $o);
        $ref = &$bound();
        $ref[] = 'x';
        $ref[] = 'y';
        echo implode(',', $o->items), \"\\n\";
        $ref = [];
        echo count($o->items), \"\\n\";",
    );
    assert_eq!(out, "x,y\n0\n");
}

/// The same variable-stored by-reference `Closure::bind` over a `string` property: the cell
/// pointer survives the call boundary and write-through works both ways.
#[test]
fn test_closure_bind_by_reference_stored_in_variable_string() {
    let out = compile_and_run(
        "<?php
        class C { public string $s = \"init\"; }
        $o = new C();
        $bound = \\Closure::bind(fn &() => $this->s, $o, $o);
        $ref = &$bound();
        $ref = \"changed\";
        echo $o->s, \"\\n\";
        $o->s = \"viaprop\";
        echo $ref, \"\\n\";",
    );
    assert_eq!(out, "changed\nviaprop\n");
}

/// Two locals aliasing the same property both observe a write through either side.
#[test]
fn test_two_locals_aliasing_same_property() {
    let out = compile_and_run(
        "<?php
        class C { public int $v = 0; }
        $o = new C();
        $a = &$o->v;
        $b = &$o->v;
        $a = 3;
        echo $b, \"\\n\";
        $b = 8;
        echo $o->v, \"\\n\";",
    );
    assert_eq!(out, "3\n8\n");
}

/// `$b =& $a[0]` aliases an indexed-array int element: writing the local updates the array
/// element in place (write-through from the alias to the array).
#[test]
fn test_ref_alias_array_element_int() {
    let out = compile_and_run(r#"<?php $a = [1, 2]; $b =& $a[0]; $b = 9; echo $a[0];"#);
    assert_eq!(out, "9");
}

/// `$b =& $a[0]` aliases an indexed-array int element: reading the local after the array is
/// mutated through another path reflects the change (write-through from the array to the alias).
#[test]
fn test_ref_alias_array_element_int_readback() {
    let out = compile_and_run(
        r#"<?php $a = [1, 2]; $b =& $a[0]; $a[0] = 7; echo $b;"#,
    );
    assert_eq!(out, "7");
}

/// `$b =& $a[0]` aliases an indexed-array string element: writing the local updates the array
/// element's pointer and length in place.
#[test]
fn test_ref_alias_array_element_string() {
    let out = compile_and_run(
        r#"<?php $a = ["hello", "world"]; $b =& $a[0]; $b = "HEY"; echo $a[0];"#,
    );
    assert_eq!(out, "HEY");
}

/// `$b =& $a[1]` aliases a non-zero indexed-array int element: the address computation must
/// scale by the element size and skip the header correctly.
#[test]
fn test_ref_alias_array_element_nonzero_index() {
    let out = compile_and_run(
        r#"<?php $a = [10, 20, 30]; $b =& $a[1]; $b = 99; echo $a[1];"#,
    );
    assert_eq!(out, "99");
}

/// A reference assignment expression vivifies a static hash entry and returns its aliased value.
#[test]
fn test_ref_assignment_expression_static_hash_element() {
    let out = compile_and_run(
        "<?php
        class C {
            private static array $cache = [];
            public static function read(string $key) {
                if (null !== $value = &self::$cache[$key]) {
                    echo $value;
                    return;
                }
                $value = 7;
            }
        }
        C::read('key');
        C::read('key');",
    );
    assert_eq!(out, "7");
}

/// A reference-vivified static hash keeps the relocated container published after growth.
#[test]
fn test_ref_assignment_expression_static_hash_element_growth_writeback() {
    let out = compile_and_run(
        "<?php
        class C {
            private static array $cache = [];
            public static function remember(string $key, int $newValue): int {
                if (null !== $value = &self::$cache[$key]) {
                    return $value;
                }
                return $value = $newValue;
            }
        }
        for ($i = 0; $i < 40; $i++) {
            C::remember('key-'.$i, $i);
        }
        echo C::remember('key-0', -1), ':', C::remember('key-39', -1);",
    );
    assert_eq!(out, "0:39");
}

/// A static-property post-increment expression returns the old value and stores the increment.
#[test]
fn test_static_property_post_increment_expression() {
    let out = compile_and_run(
        "<?php
        class C {
            private static int $level = 0;
            public static function enter() {
                if (!self::$level++) {
                    echo 'first';
                }
            }
        }
        C::enter();
        C::enter();",
    );
    assert_eq!(out, "first");
}

/// A runtime-named property reference aliases the suffix-constrained declared array slot.
#[test]
fn test_dynamic_property_reference_with_known_suffix() {
    let out = compile_and_run(
        "<?php
        class C {
            private array $beforePasses = [[1]];
            private array $afterPasses = [[3]];
            public function append(string $type, int $value) {
                $property = $type.'Passes';
                $passes = &$this->$property;
                $passes[0][] = $value;
            }
            public function printBefore() {
                echo $this->beforePasses[0][0], $this->beforePasses[0][1];
            }
        }
        $passes = new C();
        $passes->append('before', 2);
        $passes->printBefore();",
    );
    assert_eq!(out, "12");
}

/// A dynamic property reference replaces raw array storage without reading it as a Mixed marker.
#[test]
fn test_dynamic_property_reference_replaces_raw_element_with_array() {
    let out = compile_and_run(
        "<?php
        class C {
            private array $beforePasses = [4];
            public function replace(string $type): void {
                $property = $type.'Passes';
                $passes = &$this->$property;
                $passes[0] = [];
                $passes[0][] = 'ready';
            }
            public function result(): string {
                return $this->beforePasses[0][0];
            }
        }
        $passes = new C();
        $passes->replace('before');
        echo $passes->result();",
    );
    assert_eq!(out, "ready");
}

/// A dynamic-property reference retains distinct signed integer map keys on an empty array.
///
/// The referenced property starts as `[]`, then receives nested appends under positive and
/// negative priorities. These keys must promote the storage to an associative map and keep the
/// dynamic-property reference attached to that same map.
#[test]
fn test_dynamic_property_reference_preserves_signed_priority_map_keys() {
    let out = compile_and_run(
        r#"<?php
class PassStore {
    private array $beforePasses = [];

    public function append(string $type, int $priority, string $pass): void {
        $property = $type.'Passes';
        $passes = &$this->$property;
        if (!isset($passes[$priority])) {
            $passes[$priority] = [];
        }
        $passes[$priority][] = $pass;
    }

    public function values(): array {
        return $this->beforePasses;
    }
}

$store = new PassStore();
$store->append('before', 200, 'first');
$store->append('before', -32, 'second');
$passes = $store->values();
echo $passes[200][0].':'.$passes[-32][0];
"#,
    );
    assert_eq!(out, "first:second");
}

/// A nested array append by reference retains the promoted local cell after its frame returns.
#[test]
fn test_nested_array_reference_append_outlives_source_frame() {
    let out = compile_and_run(
        "<?php
        function append_ref(array &$loops): void {
            $path = [1];
            $loops[0][] = &$path;
            $path[] = 2;
        }
        function print_ref(mixed $loops): void {
            echo $loops[0][0][0], $loops[0][0][1];
        }
        $loops = [[]];
        append_ref($loops);
        print_ref($loops);",
    );
    assert_eq!(out, "12");
}

/// A loop back-edge can promote a local after the nested mutation was lowered. Its next
/// iteration must not retire the referenced value twice when publishing the new container.
#[test]
fn test_nested_array_reference_loop_mutation_preserves_shared_paths() {
    let out = compile_and_run(
        r#"<?php
function createPaths(array &$loops): void {
    $path = ['a', []];
    foreach (['b', 'c'] as $key) {
        $path[1][$key] = true;
        $loops[$key][] = &$path;
    }
}
$loops = [];
createPaths($loops);
echo json_encode($loops);
"#,
    );
    assert_eq!(out, r#"{"b":[["a",{"b":true,"c":true}]],"c":[["a",{"b":true,"c":true}]]}"#);
}

#[test]
fn test_nested_array_reference_loop_mutation_has_single_owner_cleanup() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function createPaths(array &$loops): void {
    $path = ['a', []];
    foreach (['b', 'c'] as $key) {
        $path[1][$key] = true;
        $loops[$key][] = &$path;
    }
}
$loops = [];
createPaths($loops);
echo json_encode($loops);
unset($loops);
"#,
    );
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, r#"{"b":[["a",{"b":true,"c":true}]],"c":[["a",{"b":true,"c":true}]]}"#);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

#[test]
fn test_nested_array_reference_loop_mutation_handles_hash_and_dynamic_keys() {
    let out = compile_and_run(
        r#"<?php
function hashPaths(array &$out): void {
    $items = ['slot' => []];
    foreach (['a', 'b'] as $key) {
        $items['slot'][$key] = true;
        $out[] = &$items;
    }
}
function dynamicPaths(array &$out, $index): void {
    $items = ['seed', []];
    foreach (['a', 'b'] as $key) {
        $items[$index][$key] = true;
        $out[] = &$items;
    }
}
$hash = [];
hashPaths($hash);
echo json_encode($hash), "\n";
$dynamic = [];
dynamicPaths($dynamic, 1);
echo json_encode($dynamic);
"#,
    );
    assert_eq!(out, concat!(
        "[{\"slot\":{\"a\":true,\"b\":true}},{\"slot\":{\"a\":true,\"b\":true}}]\n",
        "[[\"seed\",{\"a\":true,\"b\":true}],[\"seed\",{\"a\":true,\"b\":true}]]",
    ));
}

/// Escaping paths are mutated inside a recursive walk and destructured after their frame returns.
#[test]
fn test_nested_array_reference_loop_mutation_recursive_paths() {
    let out = compile_and_run(
        r#"<?php
function visit(string $source, array $graph, array &$checked, array &$loops = [], array $path = []): void {
    $path[$source] = true;
    $checked[$source] = true;
    foreach ($graph[$source] as $id) {
        if (isset($path[$id])) {
            $loop = null;
            $pathInLoop = [$id, []];
            foreach ($path as $key => $byConstructor) {
                if (null !== $loop) {
                    $loop[] = $key;
                    $pathInLoop[1][$key] = $byConstructor;
                    $loops[$key][] = &$pathInLoop;
                } elseif ($key === $id) {
                    $loop = [];
                }
            }
        } elseif (!isset($checked[$id])) {
            visit($id, $graph, $checked, $loops, $path);
        } elseif (isset($loops[$id])) {
            foreach ($loops[$id] as [$first, $loopPath]) {
                if (!isset($path[$first])) { continue; }
                $fillPath = null;
                foreach ($loopPath as $key => $byConstructor) {
                    if (null !== $fillPath) { $fillPath[$key] = $byConstructor; }
                    elseif ($key === $id) { $fillPath = $path; $fillPath[$key] = $byConstructor; }
                }
                $loop = null;
                foreach ($fillPath as $key => $byConstructor) {
                    if (null !== $loop) { $loop[] = $key; }
                    elseif ($key === $first) { $loop = []; }
                }
                echo 'reuse:', $first, ':', implode(',', $loop), "\n";
                break;
            }
        }
    }
    unset($path[$source]);
}
$graph = ['a' => ['b', 'd'], 'b' => ['c'], 'c' => ['a'], 'd' => ['b']];
$checked = [];
$loops = [];
visit('a', $graph, $checked, $loops);
echo json_encode($loops);
"#,
    );
    assert_eq!(out, concat!(
        "reuse:a:d,b,c\n",
        "{\"b\":[[\"a\",{\"b\":true,\"c\":true}]],\"c\":[[\"a\",{\"b\":true,\"c\":true}]]}",
    ));
}

/// A local array element bound to a local variable shares one promoted cell in both directions;
/// unsetting the local alias leaves the array-owned marker alive and writable.
#[test]
fn test_local_array_element_reference_assignment_writes_through() {
    let out = compile_and_run(
        "<?php
        $values = [1];
        $stub = 5;
        $values[0] = &$stub;
        $stub = 7;
        echo $values[0];
        $values[0] = 8;
        echo $stub;
        unset($stub);
        $values[0] = 9;
        echo $values[0];",
    );
    assert_eq!(out, "789");
}

/// A nested associative element retains a local reference cell in
/// both directions, including dynamically concatenated keys and an autovivified parent hash.
#[test]
fn test_nested_assoc_array_element_reference_assignment_writes_through() {
    let out = compile_and_run(
        "<?php
        $data = [];
        $prefix = 'p:';
        $key = 'item';
        $value = 5;
        $data[$prefix.'use']['$'.$key] = &$value;
        $value = 7;
        echo $data['p:use']['$item'];
        $data['p:use']['$item'] = 9;
        echo $value;",
    );
    assert_eq!(out, "79");
}

/// A static-property hash element bound by reference observes a later scalar write through its alias.
#[test]
fn test_ref_static_property_array_element_scalar_write_through() {
    let out = compile_and_run(
        "<?php
        class C { public static array $a = []; }
        C::$a['source'] = 1;
        C::$a['alias'] = &C::$a['source'];
        C::$a['alias'] = 9;
        echo C::$a['source'];",
    );
    assert_eq!(out, "9");
}

/// The DebugClassLoader-shaped heterogeneous array entry remains shared after reference binding.
#[test]
fn test_ref_static_property_array_element_nested_array_alias() {
    let out = compile_and_run(
        "<?php
        class C { public static array $a = []; }
        C::$a['source'] = ['X', []];
        C::$a['alias'] = &C::$a['source'];
        C::$a['source'][0] = 'MUT';
        echo C::$a['source'][0], C::$a['alias'][0];",
    );
    assert_eq!(out, "MUTMUT");
}

/// An untyped by-reference parameter materializes an undefined caller variable as writable
/// mixed storage before the call and exposes the assigned value afterwards.
#[test]
fn test_undefined_variable_can_be_initialized_through_by_ref_parameter() {
    let out = compile_and_run(
        "<?php
        function initialize(&$destination): void {
            $destination = ['ready'];
        }
        initialize($result);
        echo $result[0];",
    );
    assert_eq!(out, "ready");
}

/// By-reference output discovery follows callable signatures for named arguments as well as
/// positional calls, without relying on a particular function name.
#[test]
fn test_named_by_ref_argument_can_initialize_undefined_variable() {
    let out = compile_and_run(
        "<?php
        function initialize_named($prefix, &$destination): void {
            $destination = $prefix.'done';
        }
        initialize_named(destination: $result, prefix: 'all-');
        echo $result;",
    );
    assert_eq!(out, "all-done");
}

/// A nullable declared by-reference parameter widens an existing compatible array local to the
/// full writable parameter storage contract before a static method call.
#[test]
fn test_nullable_array_by_ref_parameter_accepts_existing_array_variable() {
    let out = compile_and_run(
        "<?php
        final class OutputWriter {
            public static function populate(?array &$destination = null): void {
                $destination = ['ready'];
            }
        }
        $result = [];
        OutputWriter::populate($result);
        echo $result[0];",
    );
    assert_eq!(out, "ready");
}

/// A static call through `self` creates writable caller storage for an undefined variable passed
/// to a declared nullable by-reference parameter.
#[test]
fn test_self_static_by_ref_call_initializes_undefined_variable() {
    let out = compile_and_run(
        "<?php
        final class OutputWriter {
            public static function populate(?array &$destination = null): void {
                $destination = ['ready'];
            }
            public static function render(): string {
                self::populate($result);
                return $result[0];
            }
        }
        echo OutputWriter::render();",
    );
    assert_eq!(out, "ready");
}

/// A by-reference output produced by the right side of `&&` is available in the true branch.
#[test]
fn test_short_circuit_by_ref_output_is_visible_in_true_branch() {
    let out = compile_and_run(
        "<?php
        final class OutputWriter {
            public static function populate(?array &$destination = null): int {
                $destination = ['ready'];
                return 1;
            }
            public static function render(): string {
                if (true && self::populate($result)) {
                    return $result[0];
                }
                return 'missing';
            }
        }
        echo OutputWriter::render();",
    );
    assert_eq!(out, "ready");
}

/// A successful null probe publishes a branch-local fact for an output that is created on only
/// one side of an earlier short-circuit expression.
#[test]
fn test_isset_guards_conditionally_initialized_by_ref_output() {
    let out = compile_and_run(
        "<?php
        final class OutputWriter {
            public static function populate(?array &$destination = null): int {
                $destination = ['value' => 'ready'];
                return 1;
            }
            public static function render(bool $lead, bool $skip): void {
                if ($lead && ($skip || self::populate($result))) {
                    if (isset($result['value']) && $result['value'] === 'ready') {
                        echo $result['value'];
                    }
                }
            }
        }
        OutputWriter::render(true, false);",
    );
    assert_eq!(out, "ready");
}

/// An unresolved direct call throws before evaluating its arguments, so an undefined variable
/// argument does not cause a stale follow-on diagnostic in code after the non-returning call.
#[test]
fn test_late_bound_call_undefined_argument_does_not_cascade() {
    let out = compile_and_run(
        "<?php
        try {
            unavailable_runtime_function('key', $result);
            echo $result;
        } catch (Error $error) {
            echo 'caught';
        }",
    );
    assert_eq!(out, "caught");
}

/// Capturing an undefined local by reference creates a writable null cell in the outer scope.
#[test]
fn test_by_ref_closure_capture_initializes_undefined_variable() {
    let out = compile_and_run(
        "<?php
        $writer = static function () use (&$result): void {
            $result = 'ready';
        };
        $writer();
        echo $result;",
    );
    assert_eq!(out, "ready");
}

/// A by-reference array parameter the body writes string keys into holds a hash in the CALLER's
/// cell, and an element assignment whose right-hand side grows that array by reference must
/// write into the grown array. Both went wrong in Symfony's recursive
/// `DefinitionErrorExceptionPass::isErrorForRuntime(string $id, array &$visitedIds)`: the next
/// entry re-promoted the hash as a list, and the write went into the block the call had replaced.
#[test]
fn test_by_ref_array_param_promoted_to_hash_survives_recursion_and_growth() {
    let out = compile_and_run(
        r#"<?php
function rec(int $d, array &$v): bool {
    $v['d' . $d] = true;
    if ($d > 0) {
        $v['r' . $d] = rec($d - 1, $v);
    }
    return true;
}
function grow(array &$a, int $d): int {
    for ($i = 0; $i < 20; $i++) { $a["k$d-$i"] = $i; }
    return $d;
}
function memo(array &$a): void { $a['y'] ?? $a['y'] = grow($a, 7); }
$v = [];
rec(30, $v);
$a = [];
$a['x'] = grow($a, 5);
$c = [];
memo($c);
echo count($v), ' ', count($a), ' ', $a['x'], ' ', count($c), ' ', $c['y'];
"#,
    );
    assert_eq!(out, "61 21 5 21 7");
}


/// A by-reference parameter forwarded into a widened by-reference parameter is widened too, so
/// both sides agree the shared cell is boxed. `ContainerBuilder::doGet(?array &$inline)` forwards
/// its cell to `createService(array &$inline)` exactly like this.
#[test]
fn test_forwarded_by_ref_array_param_follows_the_callee_widening() {
    let out = compile_and_run(
        r#"<?php
function writer(array &$a, string $id): void { $a[$id] = strtoupper($id); }
function forwarder(?array &$a, string $id): void { $a ??= []; writer($a, $id); }
function outer(?array &$a): void { forwarder($a, 'x'); forwarder($a, 'y'); }
$v = null;
outer($v);
echo json_encode($v);
"#,
    );
    assert_eq!(out, r#"{"x":"X","y":"Y"}"#);
}

/// A concrete by-reference parameter forwarded into a by-reference parameter whose DECLARED type
/// is already boxed (`?array &`) is widened too. Without it the callee read the caller's raw
/// array pointer as a box and raised "Value must be of type array, int given" -- Symfony's
/// `createService(array &$inlineServices)` recursing into `doGet(?array &$inlineServices)`.
#[test]
fn test_forwarded_by_ref_array_param_into_declared_nullable_cell() {
    let out = compile_and_run(
        r#"<?php
function nullable(?array &$cell): void { $cell[] = count($cell ?? []); }
function forward(array &$cell): void { nullable($cell); nullable($cell); }
$c = [];
forward($c);
echo json_encode($c);
"#,
    );
    assert_eq!(out, "[0,1]");
}

/// An UNDEFINED variable passed by reference is created by the call, and the callee may vivify it
/// with an element write; destructuring a null element afterwards is silent. Symfony's
/// `PhpDumper::dump()` calls `addServices($services)` with a fresh `$services`, which
/// `addServices(?array &$services = null)` fills with `$services[$id] = …`, then destructures
/// `[$file, $code] = $services[$id]` where a synthetic service stored null.
#[test]
fn test_undefined_by_ref_argument_is_vivified_through_its_cell() {
    let out = compile_and_run(
        r#"<?php
function add(?array &$services = null): string {
    foreach (['b' => 1, 'a' => 0] as $id => $kind) {
        $services[$id] = $kind ? [null, "code-$id"] : null;
    }
    $out = '';
    foreach (['a', 'b'] as $id) {
        if (!([$file, $code] = $services[$id]) || null !== $file) {
            continue;
        }
        $out .= $code;
    }
    return $out;
}
function untyped(&$s): void { $s['k'] = 1; }
echo add($services), ' ', json_encode($services), "\n";
untyped($fresh);
echo json_encode($fresh);
"#,
    );
    assert_eq!(out, "code-b {\"b\":[null,\"code-b\"],\"a\":null}\n{\"k\":1}");
}

/// A by-reference parameter a closure binds with `use (&$param)` shares one boxed cell with
/// every caller, and an OMITTED one gets a cell that outlives the call. The closure's write used
/// to store a box the caller read as a raw array, and the omitted default lived in the caller's
/// frame -- Symfony's `doResolveServices(mixed $value, array &$inlineServices = [])` returning a
/// `RewindableGenerator` over such a closure that runs long after the call.
#[test]
fn test_by_ref_param_captured_by_closure_shares_and_outlives_its_cell() {
    let out = compile_and_run(
        r#"<?php
function writes(array &$inline): string {
    $f = function () use (&$inline) { $inline['k'] = 1; return 'w'; };
    return $f() . count($inline);
}
final class Maker {
    public function mk(array &$inline = []): Closure {
        return function (string $k) use (&$inline) {
            $inline[$k] = strtoupper($k);
            return count($inline);
        };
    }
    public function outer(): Closure { return $this->mk(); }
}
function clobber(): string { return str_repeat(' ', 64) . strtolower('XX'); }
$x = [1];
echo writes($x), json_encode($x), "\n";
$f = (new Maker())->outer();
clobber();
echo $f('a'), $f('b'), "\n";
"#,
    );
    assert_eq!(out, "w2{\"0\":1,\"k\":1}\n12\n");
}

/// A by-reference parameter returned after a builtin mutated it keeps the caller's variable
/// alive whether the caller keeps the result or discards it.
#[test]
fn test_returned_by_ref_parameter_survives_a_discarded_result() {
    let out = compile_and_run(
        r#"<?php
function f1(array &$t) { $t['x'] = 1; return $t; }
function f2(array &$t) { sort($t); return $t; }
function f3(&$t) { sort($t); return $t; }
$e = [];
f1($e);
echo json_encode($e), "\n";
$g = [3, 1];
f2($g);
echo json_encode($g), "\n";
$h = [3, 1];
f3($h);
echo json_encode($h), "\n";
$i = [5, 4];
$r = f2($i);
echo json_encode($i), json_encode($r), "\n";
"#,
    );
    assert_eq!(out, "{\"x\":1}\n[1,3]\n[1,3]\n[4,5][4,5]\n");
}

/// An element of a gradual by-reference container, and a property named at run time, pass by
/// reference: the callee's writes reach the caller's storage, a missing element is created
/// silently, and a recursive dot-path setter (Laravel's `data_set` shape) builds nested arrays.
#[test]
fn test_by_ref_elements_of_gradual_containers_and_dynamic_properties() {
    let out = compile_and_run(
        r#"<?php
if (! function_exists('path_set')) {
    function path_set(&$target, $key, $value)
    {
        $segments = is_array($key) ? $key : explode('.', $key);
        $segment = array_shift($segments);
        if (is_array($target)) {
            if ($segments) {
                if (! array_key_exists($segment, $target)) {
                    $target[$segment] = [];
                }
                path_set($target[$segment], $segments, $value);
            } else {
                $target[$segment] = $value;
            }
        } elseif (is_object($target)) {
            if ($segments) {
                if (! isset($target->{$segment})) {
                    $target->{$segment} = [];
                }
                path_set($target->{$segment}, $segments, $value);
            } else {
                $target->{$segment} = $value;
            }
        }
        return $target;
    }
}
function put(&$t, $k, $v) { $t[$k] = $v; }
function nest(&$t, $keys, $v) { $k = array_shift($keys); if ($keys) { nest($t[$k], $keys, $v); } else { $t[$k] = $v; } }
$a = ['x' => ['y' => 1]];
path_set($a, 'x.z', 2);
echo json_encode($a), "\n";
$o = new stdClass();
path_set($o, 'p.q', 3);
echo json_encode($o), "\n";
$b = [];
put($b, 'k', 'v');
nest($b, ['m', 'n'], 4);
echo json_encode($b), "\n";
"#,
    );
    assert_eq!(
        out,
        "{\"x\":{\"y\":1,\"z\":2}}\n{\"p\":{\"q\":3}}\n{\"k\":\"v\",\"m\":{\"n\":4}}\n"
    );
}

/// Keeps a captured reference and its originally typed array on the same boxed storage representation.
#[test]
fn test_ref_alias_array_element_capture_retyping() {
    let out = compile_and_run(r#"<?php
$a = [1, 2];
$copy = $a;
$b =& $a[0];
$set = function (mixed $value) use (&$b): void { $b = $value; };
$set(9);
echo $a[0], ":", $b, "\n";
$set("updated");
echo $a[0], ":", $b, "\n";
$set(null);
echo is_null($a[0]) ? "null" : "wrong", ":", is_null($b) ? "null" : "wrong", "\n";
echo $copy[0], ":", $copy[1], "\n";
"#);
    assert_eq!(out, "9:9\nupdated:updated\nnull:null\n1:2\n");
}

/// An object property may be passed to a user method's by-reference parameter.
///
/// The call is lowered as a hidden temporary plus a write-back, so the callee's mutation
/// reaches the property without evaluating the receiver twice.
#[test]
fn test_property_argument_binds_to_method_by_reference_parameter() {
    let out = compile_and_run(
        r#"<?php
class Value { public function __construct(public int $number) {} }
class Box { public function __construct(public Value $value) {} }
class Ops {
    public function bump(Value &$value): void {
        $value = new Value($value->number + 1);
    }
    public function swap(Value &$left, Value &$right): void {
        $temp = $left;
        $left = $right;
        $right = $temp;
    }
}
$first = new Box(new Value(1));
$second = new Box(new Value(3));
$ops = new Ops();
$ops->bump($first->value);
$ops->swap($first->value, $second->value);
echo $first->value->number, ",", $second->value->number, "\n";
"#,
    );
    assert_eq!(out, "3,2\n");
}

/// A constructor by-reference parameter accepts an object property place too.
#[test]
fn test_property_argument_binds_to_constructor_by_reference_parameter() {
    let out = compile_and_run(
        r#"<?php
class Value { public function __construct(public int $number) {} }
class Box { public Value $value; }
class Reset { public function __construct(Value &$value) { $value = new Value(9); } }
$box = new Box();
$box->value = new Value(1);
new Reset($box->value);
echo $box->value->number, "\n";
"#,
    );
    assert_eq!(out, "9\n");
}

/// A union holding the declared class plus `false`/`null` is guarded at the call boundary.
#[test]
fn test_object_union_arguments_throw_type_error_for_non_object_alternative() {
    let out = compile_and_run(
        r#"<?php
class Marker {}
class Provider {
    public function absent(): Marker|false { return false; }
    public function nullValue(): ?Marker { return null; }
    public function present(): Marker|false { return new Marker(); }
}
class Sink {
    public function __construct(Marker $value) {}
    public function take(Marker $value): string { return "taken"; }
}
$sink = new Sink(new Marker());
$provider = new Provider();
try {
    $sink->take($provider->absent());
} catch (TypeError $error) {
    $message = $error->getMessage();
    echo str_starts_with($message, 'Sink::take(): Argument #1 ($value) must be of type Marker, false given, called in ') ? "prefix-ok" : $message;
    echo str_contains($message, " on line ") ? ":line-ok\n" : ":no-line\n";
}
try {
    $sink->take($provider->nullValue());
} catch (TypeError $error) {
    $message = $error->getMessage();
    echo str_starts_with($message, 'Sink::take(): Argument #1 ($value) must be of type Marker, null given, called in ') ? "prefix-ok" : $message;
    echo str_contains($message, " on line ") ? ":line-ok\n" : ":no-line\n";
}
try {
    new Sink($provider->absent());
} catch (TypeError $error) {
    $message = $error->getMessage();
    echo str_starts_with($message, 'Sink::__construct(): Argument #1 ($value) must be of type Marker, false given, called in ') ? "prefix-ok" : $message;
    echo str_contains($message, " on line ") ? ":line-ok\n" : ":no-line\n";
}
echo $sink->take($provider->present()), "\n";
"#,
    );
    assert_eq!(
        out,
        "prefix-ok:line-ok\nprefix-ok:line-ok\nprefix-ok:line-ok\ntaken\n"
    );
}

/// Guards a union-typed local even after its storage widened to a boxed Mixed cell.
///
/// The checker accepted `Marker|false`, but lowering saw only Mixed and skipped the guard,
/// then passed `false` as a raw object pointer. The catch block must also stay reachable:
/// the callee is pure, so the exception analysis has to treat the guard as a throw site.
#[test]
fn test_object_union_locals_throw_catchable_type_error() {
    let out = compile_and_run(
        r#"<?php
class Marker {}
function take(Marker $m): string { return "taken"; }
$w = $argc > 5 ? new Marker() : false;
try {
    take($w);
} catch (TypeError $error) {
    $message = $error->getMessage();
    echo str_starts_with($message, 'take(): Argument #1 ($m) must be of type Marker, false given, called in ') ? "prefix-ok" : $message;
    echo str_contains($message, " on line ") ? ":line-ok\n" : ":no-line\n";
}
$v = (function (): Marker|false { return false; })();
try {
    take($v);
} catch (TypeError $error) {
    echo str_starts_with($error->getMessage(), 'take(): Argument #1 ($m) must be of type Marker, false given, called in ') ? "prefix-ok\n" : $error->getMessage();
}
$ok = $argc < 5 ? new Marker() : false;
echo take($ok), "\n";
"#,
    );
    assert_eq!(out, "prefix-ok:line-ok
prefix-ok
taken
");
}

/// A nullsafe method call rewrites object-property by-reference arguments in its call branch.
#[test]
fn test_property_argument_binds_through_nullsafe_method_call() {
    let out = compile_and_run(
        r#"<?php
class Value { public function __construct(public int $number) {} }
class Box { public function __construct(public Value $value) {} }
class Ops {
    public function swap(Value &$left, Value &$right): void {
        $temp = $left;
        $left = $right;
        $right = $temp;
    }
}
$ops = new Ops();
$first = new Box(new Value(1));
$second = new Box(new Value(2));
$ops?->swap($first->value, $second->value);
echo $first->value->number, ",", $second->value->number, "\n";
"#,
    );
    assert_eq!(out, "2,1\n");
}

/// Scalar, string, array, and mixed properties bind by reference through a method call.
#[test]
fn test_scalar_and_array_property_arguments_bind_by_reference() {
    let out = compile_and_run(
        r#"<?php
class Box {
    public int $number = 1;
    public string $label = "a";
    public array $items = [1];
    public mixed $mixed = 0;
}
class Ops {
    public function bump(int &$number): void { $number++; }
    public function append(string &$label): void { $label .= "!"; }
    public function addItem(array &$items): void { $items[] = 9; }
    public function setMixed(mixed &$mixed): void { $mixed = "x"; }
}
$box = new Box();
$ops = new Ops();
$ops->bump($box->number);
$ops->append($box->label);
$ops->addItem($box->items);
$ops->setMixed($box->mixed);
echo $box->number, ",", $box->label, ",", count($box->items), ",", $box->mixed, "\n";
"#,
    );
    assert_eq!(out, "2,a!,2,x\n");
}

/// Union and nullable properties bind by reference with their runtime type preserved.
#[test]
fn test_union_and_nullable_property_arguments_bind_by_reference() {
    let out = compile_and_run(
        r#"<?php
class Box { public int|string $value = 1; public ?int $maybe = 1; }
class Ops {
    public function setUnion(int|string &$value): void { $value = "x"; }
    public function setNullable(?int &$value): void { $value = 5; }
}
$box = new Box();
$ops = new Ops();
$ops->setUnion($box->value);
$ops->setNullable($box->maybe);
var_dump($box->value, $box->maybe);
"#,
    );
    assert_eq!(out, "string(1) \"x\"\nint(5)\n");
}

/// A free function accepts an object property as a by-reference argument.
#[test]
fn test_property_argument_binds_to_free_function_by_reference_parameter() {
    let out = compile_and_run(
        r#"<?php
class Box { public int $number = 1; }
function bump(int &$number): void { $number++; }
$box = new Box();
bump($box->number);
echo $box->number, "\n";
"#,
    );
    assert_eq!(out, "2\n");
}

/// A static property binds to a static method's by-reference parameter.
#[test]
fn test_static_property_argument_binds_to_static_method_by_reference_parameter() {
    let out = compile_and_run(
        r#"<?php
class Box { public static int $number = 1; public static array $items = [1]; }
class Ops {
    public static function bump(int &$number): void { $number++; }
    public static function addItem(array &$items): void { $items[] = 9; }
}
Ops::bump(Box::$number);
Ops::addItem(Box::$items);
echo Box::$number, ",", count(Box::$items), "\n";
"#,
    );
    assert_eq!(out, "2,2\n");
}

/// Fixture for a reference assignment from an interface call whose enum implementations differ
/// (one adds a reference return, one copies): the previous binding of the target has another type.
const ENUM_INTERFACE_REFERENCE_FIXTURE: &str = r#"<?php
error_reporting(0);
class P { public function __construct(public string $label) {} public function __destruct() { echo $this->label; } }
class S { public P $value; public function __construct() { $this->value = new P('H'); } }
class Q { public function __destruct() { echo 'q'; } }
interface R { public function f(S $s): P; }
enum Added implements R { case A; public function &f(S $s): P { return $s->value; } }
enum Plain implements R { case A; public function f(S $s): P { return new P('N'); } }
function objectBefore(R $t, S $s): void { $result = new Q(); $result = &$t->f($s); echo 'T:', $result->label, '|'; }
function intBefore(R $t, S $s): void { $result = 5; $result = &$t->f($s); echo 'T:', $result->label, '|'; }
function nullBefore(R $t, S $s): void { $result = null; $result = &$t->f($s); echo 'T:', $result->label, '|'; }
function warm(R $t): void { echo get_class($t), ':'; }
WARM$s = new S();
objectBefore(Plain::A, $s); echo "\n";
intBefore(Plain::A, $s); echo "\n";
nullBefore(Plain::A, $s); echo "\n";
objectBefore(Added::A, $s); echo "\n";
unset($s);
echo "\n";
"#;

/// A copied enum result bound by reference over a differently typed local keeps one owner: the
/// copy's destructor runs when the function returns and the heap ends clean (php prints `N`).
#[test]
fn test_enum_interface_reference_assignment_releases_the_copied_cell() {
    let source = ENUM_INTERFACE_REFERENCE_FIXTURE.replace("WARM", "warm(Added::A); warm(Plain::A); echo '|';\n");
    let out = compile_and_run_with_heap_debug(&source);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "Added:Plain:|qT:N|N\nT:N|N\nT:N|N\nqT:H|\nH\n");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// The same fixture without any case materialized first lowers the same calls as plain values.
#[test]
fn test_enum_interface_reference_assignment_without_a_warmed_case() {
    let source = ENUM_INTERFACE_REFERENCE_FIXTURE.replace("WARM", "");
    let out = compile_and_run_with_heap_debug(&source);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "qT:N|N\nT:N|N\nT:N|N\nqT:H|\nH\n");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A `foreach ($refs as &$r)` over a by-reference variadic writes through to a property place,
/// whether or not another call promoted the property (php prints "v0" for each).
#[test]
fn test_variadic_by_ref_foreach_reference_writes_through_property_places() {
    let out = compile_and_run(
        r#"<?php
class P { public mixed $m = 0; public mixed $n = 0; }
function col(&...$refs) { foreach ($refs as $k => &$r) { $r = "v$k"; } }
function one(&$r) { $r = "w"; }
$o = new P; col($o->m); echo $o->m, "\n";
$p = new P; one($p->n); col($p->n, $p->m); echo $p->n, $p->m, "\n";
"#,
    );
    assert_eq!(out, "v0\nv0v1\n");
}

/// A local bound with `=&` shares one cell with its partner, so a by-reference call that stores
/// another type through either name boxes the whole group: the partner reads the new value
/// instead of the box pointer (php prints each pair as written).
#[test]
fn test_alias_group_is_boxed_when_a_by_reference_parameter_stores_another_type() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function one(&$r) { $r = "w"; }
function many(&...$rs) { $rs[0] = "v"; }
class K {
    public function m(&$r) { $r = "m"; }
    public static function s(&$r) { $r = "s"; }
}
$a = 0; $b = &$a; one($b); echo $a, $b, "\n";
$c = 1; $d = &$c; many($d); echo $c, $d, "\n";
$e = 2; $f = &$e; (new K)->m($f); echo $e, $f, "\n";
$g = 3; $h = &$g; K::s($h); echo $g, $h, "\n";
$cl = function (&$r) { $r = "c"; };
$i = 4; $j = &$i; $cl($j); echo $i, $j, "\n";
$k = 5; $l = &$k; one($k); echo $k, $l, "\n";
$n = 6; $o = &$n; call_user_func_array('one', [&$o]); echo $n, $o, "\n";
function inner() { $x = 7; $y = &$x; one($y); echo $x, $y, "\n"; }
inner();
$p = 8; $q = &$p; one($p); $p = $p . "!"; echo $p, $q, "\n";
"#,
    );
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "ww\nvv\nmm\nss\ncc\nww\nww\nww\nw!w!\n");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A property that another call promoted to a reference property is handed to a by-reference
/// variadic as its own cell: the callee's write reaches the property (php prints "x" / "y").
#[test]
fn test_variadic_by_ref_promoted_property_argument_writes_through() {
    let out = compile_and_run(
        r#"<?php
class Box { public mixed $mixed = 0; }
function collect(&...$refs): void { $refs[0] = "x"; }
function one(&$r): void { $r = "y"; }
$box = new Box();
collect($box->mixed);
var_dump($box->mixed);
$other = new Box();
one($other->mixed);
var_dump($other->mixed);
"#,
    );
    assert_eq!(out, "string(1) \"x\"\nstring(1) \"y\"\n");
}

/// A bare `array &$items` parameter accepts associative storage and forwards it to another
/// by-reference declaration without requiring a packed array contract.
#[test]
fn test_array_reference_parameters_forward_associative_storage() {
    let out = compile_and_run(
        r#"<?php
class Store {
    public static function inner(array &$items): void { $items["k"] = 1; }
}
function forward(array &$items): void { Store::inner($items); }
$items = ["k" => 0, "other" => 2];
forward($items);
echo $items["k"], "|", $items["other"], "\n";
"#,
    );
    assert_eq!(out, "1|2\n");
}

/// By-reference variadics accept scalar, string, mixed, object, static, union, and nullable
/// property places through the same hidden write-back.
#[test]
fn test_variadic_by_ref_property_arguments() {
    let out = compile_and_run(
        r#"<?php
class Value { public function __construct(public int $number) {} }
class Box {
    public int $integer = 1;
    public string $label = "a";
    public mixed $mixed = 0;
    public Value $value;
    public int|string $union = 1;
    public ?int $nullable = 1;
    public static int $static = 1;
}
function collect(&...$refs): void {
    $refs[0] = 9;
    $refs[1] = "b";
    $refs[2] = "x";
    $refs[3] = new Value(7);
    $refs[4] = "u";
    $refs[5] = 5;
    $refs[6] = 6;
}
$box = new Box();
$box->value = new Value(1);
collect(
    $box->integer,
    $box->label,
    $box->mixed,
    $box->value,
    $box->union,
    $box->nullable,
    Box::$static,
);
var_dump($box->integer, $box->label, $box->mixed, $box->value->number, $box->union, $box->nullable, Box::$static);
"#,
    );
    assert_eq!(
        out,
        "int(9)\nstring(1) \"b\"\nstring(1) \"x\"\nint(7)\nstring(1) \"u\"\nint(5)\nint(6)\n"
    );
}

/// Rejects a variadic by-reference write that violates the target property's declared type.
///
/// The callee receives boxed Mixed ref cells, so the write-back must apply php-src's typed
/// property check before unboxing; otherwise an int assigned through a `Value` property is
/// stored as a raw object pointer.
#[test]
fn test_by_reference_variadic_property_writeback_rejects_mismatched_types() {
    let out = compile_and_run(
        r#"<?php
class Value { public function __construct(public int $number) {} }
class Box { public Value $v; public int $n = 0; function __construct() { $this->v = new Value(0); } }
function setIdx(&...$refs): void { $refs[0] = 7; }
function setStr(&...$refs): void { $refs[0] = "abc"; }
function setVal(&...$refs): void { $refs[0] = new Value(5); }
function setInt(&...$refs): void { $refs[0] = 7; }
$b = new Box();
try { setIdx($b->v); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
$d = new Box();
try { setStr($d->n); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
setVal($b->v); echo $b->v->number, "\n";
setInt($d->n); echo $d->n, "\n";
"#,
    );
    assert_eq!(
        out,
        "Cannot assign int to reference held by property Box::$v of type Value\n\
Cannot assign string to reference held by property Box::$n of type int\n\
5\n\
7\n"
    );
}

/// Writes back through property receivers nested below another property or an array element.
#[test]
fn test_by_reference_nested_property_receivers_write_back() {
    let out = compile_and_run(
        r#"<?php
class Box { public int $n = 1; }
class Outer { public Box $box; function __construct() { $this->box = new Box(); } }
function inc(int &$x): void { $x++; }
$o = new Outer(); inc($o->box->n); echo $o->box->n, "\n";
$arr = [new Box()]; inc($arr[0]->n); echo $arr[0]->n, "\n";
"#,
    );
    assert_eq!(out, "2\n2\n");
}

/// Verifies property references bind at their source position and honor later property writes.
#[test]
fn test_by_reference_property_source_order_and_callee_mutation() {
    let out = compile_and_run(
        r#"<?php
class Box { public int $n = 1; }
$holder = null;
function noise(): int { global $holder; $holder->n = 50; return 2; }
function g(int $a, int &$b): void { $b = $b + 1; }
$box = new Box(); $holder = $box;
g(noise(), $box->n);
echo $box->n, "\n";

class Bump { public int $n = 1; public function bump(int &$v): void { $v = 9; $this->n = 7; } }
$bump = new Bump(); $bump->bump($bump->n);
echo $bump->n, "\n";

class Grab { public int $v = 5; }
function &grab(int &$x): int { return $x; }
$grab = new Grab(); $r = &grab($grab->v); $r = 99;
echo $grab->v, "\n";
"#,
    );
    assert_eq!(out, "51\n7\n99\n");
}

/// Verifies a numeric string outside the i64 range is rejected by a typed property reference.
#[test]
fn test_by_reference_property_writeback_rejects_out_of_range_numeric_strings() {
    let out = compile_and_run(
        r#"<?php
class C { public int $n = 0; }
$payload = null;
function set(&...$refs): void { global $payload; $refs[0] = $payload; }
$c = new C();
foreach (["42", "999999999999999999999999", "9223372036854775807", "-9223372036854775809", 1e30] as $v) {
    $payload = $v;
    try { set($c->n); echo "ok ", $c->n, "\n"; }
    catch (Throwable $e) { echo "err ", $e->getMessage(), "\n"; }
}
"#,
    );
    assert_eq!(
        out,
        "ok 42\n\
err Cannot assign string to reference held by property C::$n of type int\n\
ok 9223372036854775807\n\
ok -9223372036854775808\n\
err Cannot assign float to reference held by property C::$n of type int\n"
    );
}

/// A by-value string parameter passed on to a `string &` parameter is overwritten by the inner
/// callee, which releases the value it replaces. That value is the caller's argument, held by
/// the frame only as a borrow, so the outer frame must own its parameter first. Without the
/// prologue retain the replaced string was freed twice (Symfony's `ErrorHandler::handleError()`
/// passing `$file` to `cleanTrace(..., string &$file, ...)` died under `lint:container`).
#[test]
fn test_by_value_parameter_passed_by_reference_is_owned_by_its_frame() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function rewrite(string &$file): void {
    $file = strtoupper($file) . '!';
}
function handle(string $file, $cb): string {
    rewrite($file);
    $cb($file);
    return $file;
}
$cb = static function ($f = null) {};
for ($i = 0; $i < 3; $i++) {
    echo handle("a$i.php", $cb), "|";
}
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "A0.PHP!|A1.PHP!|A2.PHP!|");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A later `($this->cb)($file)` may bind `$file` by reference, so the checker authorizes boxing
/// it, and that widens the slot to `Mixed` for the whole frame — including an EARLIER
/// `$this->rewrite($file)` into a `string &` parameter, which then received the boxed slot as a
/// raw string cell and printed empty strings. The earlier call must go through the gradual
/// adapter (a temporary of the declared type, written back after the call).
#[test]
fn test_by_reference_argument_before_its_boxing_promotion_keeps_the_declared_cell() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class H {
    public $cb;
    public function __construct() { $this->cb = static function ($f = null) {}; }
    private function rewrite(string &$file): void {
        $file = strtoupper($file) . '!';
    }
    public function handle(string $file): string {
        $this->rewrite($file);
        ($this->cb)($file);
        return $file;
    }
}
$h = new H();
for ($i = 0; $i < 3; $i++) {
    echo $h->handle("a$i.php"), "|";
}
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "A0.PHP!|A1.PHP!|A2.PHP!|");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A by-reference parameter handed on to another by-reference callable. What the parameter holds
/// is the caller's address: inside the Mixed box of a promoted local, inside an object. The marker
/// retained and released it as if it were an allocation, which rewrote the box's header, then ran
/// a hash release on it. Symfony's `AbstractAdapter::doGet()` forwards `bool &$save` this way, and
/// every cache miss took the worker down.
#[test]
fn test_a_forwarded_by_ref_parameter_is_not_owned_by_its_marker() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class Item { public bool $flag = true; }
class P {
    public function go(callable $c) {
        return $this->run(function (bool &$s) use ($c) { return $c($s); });
    }
    public function goText(callable $c) {
        return $this->runText(function (string &$s) use ($c) { return $c($s); });
    }
    private function run(callable $cb) { $s = true; $r = $cb($s); var_dump($s); return $r; }
    private function runText(callable $cb) { $s = 'a'; $r = $cb($s); var_dump($s); return $r; }
}
echo (new P())->go(function (bool &$s) { $s = false; return 'bool'; }), "\n";
echo (new P())->goText(function (string &$s) { $s .= 'b'; return 'text'; }), "\n";
function forward(bool &$p, callable $c) { return $c($p); }
$item = new Item();
echo forward($item->flag, function (bool &$v) { $v = false; return 'prop'; }), "\n";
var_dump($item->flag);
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        "bool(false)\nbool\nstring(2) \"ab\"\ntext\nprop\nbool(false)\n"
    );
}

/// A typed by-reference parameter bound to an element whose reference cell owns a boxed Mixed
/// writes a raw value, so it must land inside the box and not over the box pointer. Reading the
/// element back then jumped through 7.
#[test]
fn test_a_typed_by_ref_parameter_writes_inside_the_elements_box() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function setInt(int &$p) { $p = 7; }
function setText(string &$p) { $p .= 'b'; }
function forward(int &$p, callable $c) { return $c($p); }
$h = ['k' => 1];
setInt($h['k']);
var_dump($h);
$t = ['k' => 'a'];
setText($t['k']);
var_dump($t);
$m = ['k' => 1];
echo forward($m['k'], function (int &$v) { $v = 9; return 'z'; }), "\n";
echo $m['k'], "\n";
$c = function (int &$v) { $v = 4; };
$c($h['k']);
echo $h['k'], "\n";
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        "array(1) {\n  [\"k\"]=>\n  int(7)\n}\narray(1) {\n  [\"k\"]=>\n  string(2) \"ab\"\n}\nz\n9\n4\n"
    );
}

/// A write made before the callee throws has already reached the caller's variable, which a
/// bridge copying the value back after the call would lose.
#[test]
fn test_a_forwarded_by_ref_parameter_keeps_a_write_made_before_a_throw() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function forward(int &$p, callable $c) { return $c($p); }
$n = 1;
try {
    forward($n, function (int &$v) { $v = 2; throw new Exception('stop'); });
} catch (Exception $e) {
    var_dump($n);
}
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "int(2)\n");
}

/// An object built by name, by reflection or by cloning such a prototype takes the path that
/// parks the object on the stack, and that path wrote each default over the slot of a property
/// held in a reference cell. The first read then followed the value as a cell. Doctrine's cached
/// `ClassMetadata` is rebuilt this way, so its first entity load took the worker down.
#[test]
fn test_a_default_of_a_cell_backed_property_survives_a_dynamic_allocation() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class M {
    public array $list = [];
    public bool $flag = false;
    public int $n = 3;
    public ?string $s = null;
    public array $map = ['k' => 1];
}
function bind(M $m) { $a = &$m->list; $b = &$m->flag; $c = &$m->n; $d = &$m->s; $e = &$m->map; $a[] = 1; }
function show($o) {
    echo count($o->list), var_export($o->flag, true), $o->n, var_export($o->s, true), $o->map['k'], "\n";
    foreach ($o->list as $k => $v) { echo $k, "\n"; }
}
$name = 'M';
show(new $name());
$byReflection = (new ReflectionClass($name))->newInstanceWithoutConstructor();
show($byReflection);
show(clone $byReflection);
$o = new M();
bind($o);
show($o);
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "0false3NULL1\n0false3NULL1\n0false3NULL1\n1false3NULL1\n0\n");
}

/// `ReflectionProperty::setValue()` initializes a readonly property from the property's own scope.
/// Its body is compiled in `ReflectionProperty`, which the readonly guard took for the caller's
/// scope, so Doctrine could not hydrate `App\\Entity\\Tag::$name`.
#[test]
fn test_reflection_initializes_a_readonly_property_from_its_own_scope() {
    let out = compile_and_run(
        r#"<?php
class T { public readonly string $name; private readonly int $n; public function n() { return $this->n; } }
$o = (new ReflectionClass('T'))->newInstanceWithoutConstructor();
$name = new ReflectionProperty('T', 'name');
$name->setValue($o, 'x');
(new ReflectionProperty('T', 'n'))->setValue($o, 5);
echo $o->name, $o->n(), "\n";
try { $name->setValue($o, 'y'); } catch (Error $e) { echo $e->getMessage(), "\n"; }
"#,
    );
    assert_eq!(out, "x5\nCannot modify readonly property T::$name\n");
}

/// An element write creates the array in a typed property that is still uninitialized, whatever
/// the slot's storage. A property boxed as `mixed` was read first, and the read refused it:
/// Doctrine's `$this->table['name'] = ...` on a new `ClassMetadata` failed every mapping lookup.
#[test]
fn test_an_element_write_initializes_a_typed_boxed_property() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class C {
    public mixed $m;
    public mixed $l;
    public int $i;
    public function fill() { $this->m['name'] = strtolower('N'); $this->l[] = 2; return $this; }
    public function read() { return $this->m['name']; }
}
$c = (new C())->fill();
var_dump($c->m, $c->l);
try { (new C())->read(); } catch (Error $e) { echo $e->getMessage(), "\n"; }
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        "array(1) {\n  [\"name\"]=>\n  string(1) \"n\"\n}\narray(1) {\n  [0]=>\n  int(2)\n}\nTyped property C::$m must not be accessed before initialization\n"
    );
}

/// `IteratorIterator` accepts any `Traversable` and follows an aggregate to its iterator, also
/// through `parent::__construct()`. Symfony's form tree walks an `OrderedHashMap` that way.
#[test]
fn test_iterator_iterator_follows_an_aggregate_through_its_subclass() {
    let out = compile_and_run(
        r#"<?php
class Map implements IteratorAggregate {
    public function getIterator(): Traversable { return new ArrayIterator(['a' => 1, 'b' => 2]); }
}
class Outer implements IteratorAggregate {
    public function getIterator(): Traversable { return new Map(); }
}
class Walk extends IteratorIterator {
    public function __construct(Traversable $t) { parent::__construct($t); }
}
foreach (new Walk(new Map()) as $k => $v) { echo $k, $v, "\n"; }
foreach (new Walk(new Outer()) as $k => $v) { echo $k, $v, "\n"; }
foreach (new IteratorIterator(new Map()) as $k => $v) { echo $k, $v, "\n"; }
"#,
    );
    assert_eq!(out, "a1\nb2\na1\nb2\na1\nb2\n");
}

/// A return type's `string` arm is the last resort: an object another member accepts stays an
/// object, also when that member is its parent. The comparison was by class name, so a subclass
/// with `__toString()` came back as its string form and Doctrine wrote an AST dump into its SQL.
#[test]
fn test_a_return_union_keeps_a_subclass_object_over_its_string_arm() {
    let out = compile_and_run(
        r#"<?php
abstract class Node { public function __toString(): string { return 'dump'; } }
interface Marker {}
class Path extends Node implements Marker {}
class Plain { public function __toString(): string { return 'plain'; } }
function path(): Path { return new Path(); }
function byParent(): Node|string { return path(); }
function nullable(): Node|string|null { return new Path(); }
function byInterface(): Marker|string { return new Path(); }
function exact(): Path|string { return new Path(); }
function fallback(): Node|string { return new Plain(); }
function show($v) { echo is_string($v) ? 'string ' . $v : 'object ' . get_class($v), "\n"; }
show(byParent());
show(nullable());
show(byInterface());
show(exact());
show(fallback());
"#,
    );
    assert_eq!(out, "object Path\nobject Path\nobject Path\nobject Path\nstring plain\n");
}


/// A property handed to a by-reference constructor parameter is bound, not copied and written back:
/// the object keeps the reference after the call. Symfony's `OrderedHashMap` passes its cursor table
/// this way, and each iterator removes itself from it in `__destruct()`.
#[test]
fn test_a_constructor_keeps_a_reference_to_a_property_argument() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class Cursor {
    public function __construct(private array &$cursors, private int &$total) { $this->cursors[] = 1; }
    public function bump() { $this->total = 5; }
    public function __destruct() { array_splice($this->cursors, 0, 1); }
}
class Plain {
    private array $list;
    public function __construct(array &$list) { $this->list = &$list; }
    public function add() { $this->list[] = 1; }
}
class Map {
    private array $cursors = [];
    private int $total = 1;
    private array $items = [];
    public function cursor() { return new Cursor($this->cursors, $this->total); }
    public function plain() { return new Plain($this->items); }
    public function counts() { return count($this->cursors) . ':' . $this->total . ':' . count($this->items); }
}
$map = new Map();
$cursor = $map->cursor();
$plain = $map->plain();
echo $map->counts(), "\n";
$cursor->bump();
$plain->add();
echo $map->counts(), "\n";
unset($cursor);
echo $map->counts(), "\n";
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "1:1:0\n1:5:1\n0:5:1\n");
}

/// A property boxed as `mixed` keeps its box when a typed by-reference parameter writes it. The
/// cell itself would take the raw value, as `LinkStub::$inVendor` did: the next read of the
/// property jumped through a bare 1.
#[test]
fn test_a_typed_by_ref_parameter_converts_through_a_boxed_property() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class S {
    public mixed $flag = false;
    public mixed $number = 0;
    public mixed $text = 'a';
    public mixed $list = [];
    private function setFlag(bool &$x) { $x = true; }
    private function setNumber(int &$x) { $x = 7; }
    private function setText(string &$x) { $x .= 'b'; }
    private function setList(array &$x) { $x[] = 1; }
    public function go() {
        $this->setFlag($this->flag);
        $this->setNumber($this->number);
        $this->setText($this->text);
        $this->setList($this->list);
        var_dump($this->flag, $this->number, $this->text, count($this->list));
    }
}
(new S())->go();
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "bool(true)\nint(7)\nstring(2) \"ab\"\nint(1)\n");
}

/// A value narrowed to an interface can still be the class a parent constructor declares. Past a
/// few implementers the narrowing keeps the interface alone, which the checker took for a proved
/// mismatch: it compiled an unconditional `TypeError`, and `lint:twig` met it on every `default`.
#[test]
fn test_a_constructor_argument_narrowed_to_an_interface_is_checked_at_run_time() {
    let implementers: String = (0..40)
        .map(|n| format!("class Named{n} extends Node implements Marked {{ public function mark(): void {{}} }}\n"))
        .collect();
    let source = format!(
        r#"<?php
class Node {{}}
interface Marked {{ public function mark(): void; }}
{implementers}
class Base {{ public function __construct(public Node $node) {{}} }}
class Child extends Base {{
    public function __construct(Node $node) {{
        if (!$node instanceof Marked) {{ throw new Exception('unmarked'); }}
        $node->mark();
        parent::__construct($node);
    }}
}}
echo get_class((new Child(new Named7()))->node), "\n";
"#
    );
    assert_eq!(compile_and_run(&source), "Named7\n");
}

/// A word list holding `clone` is not a callable. It used to plan one override applicator per class
/// and scope profile: 237 MB of code in the Symfony Demo, for Doctrine's list of SQL keywords.
#[test]
fn test_a_list_holding_the_word_clone_generates_no_override_applicators() {
    let (out, asm) = compile_and_run_with_heap_debug_and_asm(
        r#"<?php
class A { public int $n = 1; }
class B { public string $s = 'x'; }
function words() { return ['ALTER', 'CLONE', 'SELECT']; }
$hash = ['first' => 'clone'];
echo count(words()), $hash['first'], (new A())->n, (new B())->s, "\n";
"#,
    );
    assert_eq!(out.stdout, "3clone1x\n");
    assert!(!asm.contains("clone_u_apply"), "applicators were generated");
}

/// A string that really is the callable still reaches the applicators.
#[test]
fn test_clone_called_by_name_with_overrides_still_applies_them() {
    let out = compile_and_run(
        r#"<?php
class A { public int $n = 1; }
$f = 'clone';
echo $f(new A(), ['n' => 5])->n, "\n";
"#,
    );
    assert_eq!(out, "5\n");
}

/// A superglobal passed by reference to a user function is written: it has no frame slot,
/// so the argument used to be a copy of its storage and the write was lost (`$_GET` kept its
/// keys). The callee now aliases the superglobal's shared cell. Output from php 8.5 `php -n`.
#[test]
fn test_superglobal_passed_by_reference_to_a_function_is_written() {
    let out = compile_and_run(
        r#"<?php
function f(&$a) { $a = ["x" => 9]; }
function g(array &$a) { $a["y"] = 8; }
f($_GET); echo implode(",", array_keys($_GET)), "|";
g($_POST); echo implode(",", array_keys($_POST)), "|";
$_SERVER["zz"] = 1; f($_SERVER); echo implode(",", array_keys($_SERVER));
"#,
    );
    assert_eq!(out, "x|y|x");
}

/// A by-reference output reached through the right operand of `&&` in an `if` condition is
/// promoted again by the `elseif` that follows.
///
/// `'-' === $l[0] && pm(.., $values)` skips the call (and the promotion of `$values` to a
/// reference cell) when the line is not a sequence item; the `elseif` call then read a cell
/// that was never created, so the match was lost and `$values` was undefined (Symfony Yaml's
/// `Parser::doParse`). The right operand is a branch: what it initializes must not leak to the
/// edge the left operand short-circuited.
#[test]
fn test_by_ref_output_after_short_circuited_condition_operand() {
    let out = compile_and_run(
        r#"<?php
class P {
    public static function pm(string $pattern, string $subject, ?array &$matches = null): int
    {
        return preg_match($pattern, $subject, $matches);
    }
    public function run(array $lines) {
        $data = [];
        foreach ($lines as $l) {
            if ('-' === $l[0] && self::pm('#^-(?P<value>.+)$#', $l, $values)) {
                $data[] = $values['value'];
            } elseif (self::pm('#^(?P<key>[a-z]+)=(?P<value>.+)$#', $l, $values)) {
                if ('&' === $values['value'][0]) { $values['value'] = 'z'; }
                $data[$values['key']] = $values['value'];
            }
        }
        return $data;
    }
}
echo json_encode((new P)->run(["a=1", "-x", "b=&2"])), "\n";
"#,
    );
    assert_eq!(out, "{\"a\":\"1\",\"0\":\"x\",\"b\":\"z\"}\n");
}

/// Binding a variable to a by-reference parameter defines it, even for a local whose element
/// writes (`$values['value'] = ...`) gave it an entry-block seed, and when the first call that
/// binds it sits in a skipped `&&` operand.
#[test]
fn test_by_ref_bound_seeded_array_local_is_defined_after_call() {
    let out = compile_and_run(
        r#"<?php
class P {
    const REF = '#^&(?P<ref>[^ ]+) *(?P<value>.*)#u';
    public static function pm(string $pattern, string $subject, ?array &$matches = null, int $flags = 0): int
    {
        if (false === $ret = preg_match($pattern, $subject, $matches, $flags)) {
            throw new Exception("x");
        }
        return $ret;
    }
    public function run(array $lines) {
        $data = [];
        foreach ($lines as $l) {
            $isRef = false;
            if ('-' === $l[0] && self::pm('#^\-((?P<ls>\s+)(?P<value>.+))?$#u', rtrim($l), $values)) {
                $data[] = $values['value'];
            } elseif (
                self::pm('#^(?P<key>[^ ]+) *\:(( |\t)++(?P<value>.+))?$#u', rtrim($l), $values)
                && (!str_contains($values['key'], ' #') || \in_array($values['key'][0], ['"', "'"], true))
            ) {
                $key = $values['key'];
                if ('<<' === $key && !isset($values['value'])) {
                    $data[] = 1;
                } elseif ('<<' !== $key && isset($values['value']) && '&' === $values['value'][0] && self::pm(self::REF, $values['value'], $matches)) {
                    $isRef = $matches['ref'];
                    $values['value'] = $matches['value'];
                }
                $data[$key] = $values['value'] ?? null;
            }
        }
        return $data;
    }
}
echo json_encode((new P)->run(["a: 1", "- x", "b: 2", "c: &r 3"])), "\n";
"#,
    );
    assert_eq!(out, "{\"a\":\"1\",\"0\":\"x\",\"b\":\"2\",\"c\":\"3\"}\n");
}

/// What the right operand of `||` initializes holds on the false edge, which only the right
/// operand reaches: the code after `if (A || !($s = f())->ok()) { return; }` may rely on `$s`
/// (Symfony's `SameOriginCsrfListener`), and the `&&` mirror and a nested negation hold on the
/// matching edges.
#[test]
fn test_condition_initializations_hold_on_the_edge_only_the_right_operand_reaches() {
    let out = compile_and_run(
        r#"<?php
interface SI { public function isStarted(): bool; public function set(string $k, mixed $v): void; }
class Sess implements SI {
    private int $usageIndex = 3;
    public function isStarted(): bool { return true; }
    public function set(string $k, mixed $v): void { echo "set $k idx={$this->usageIndex}\n"; }
    public function &getUsageIndex(): int { return $this->usageIndex; }
    public function idx(): int { return $this->usageIndex; }
}
class Req { public function getSession(): SI { return new Sess(); } public function hasSession(bool $b): bool { return true; } }
function orForm(Req $request): void {
    if (!$request->hasSession(true) || !($session = $request->getSession())->isStarted()) {
        return;
    }
    $value = $session instanceof Sess ? $reference = &$session->getUsageIndex() : 0;
    $reference = \PHP_INT_MIN;
    $session->set('or', 1);
    $reference = $value;
    echo $session instanceof Sess ? $session->idx() : -1, "\n";
}
function andMirror(Req $request): void {
    if ($request->hasSession(true) && ($session = $request->getSession())->isStarted()) {
        $value = $session instanceof Sess ? $reference = &$session->getUsageIndex() : 0;
        $reference = \PHP_INT_MIN;
        $session->set('and', 1);
        $reference = $value;
        echo $session instanceof Sess ? $session->idx() : -1, "\n";
    }
}
function nested(Req $request): void {
    if (!(!$request->hasSession(true) || !($session = $request->getSession())->isStarted()) && $request->hasSession(false)) {
        $value = $session instanceof Sess ? $reference = &$session->getUsageIndex() : 0;
        $reference = \PHP_INT_MIN;
        $session->set('nested', 1);
        $reference = $value;
        echo $session instanceof Sess ? $session->idx() : -1, "\n";
    }
}
orForm(new Req());
andMirror(new Req());
nested(new Req());
"#,
    );
    assert_eq!(
        out,
        "set or idx=-9223372036854775808\n3\nset and idx=-9223372036854775808\n3\nset nested idx=-9223372036854775808\n3\n"
    );
}

/// A declared property passed to a `mixed` by-reference parameter is validated against its
/// declared type after the call: an incompatible write raises PHP's reference-held `TypeError`
/// and leaves the property unchanged, while a compatible write is stored back.
#[test]
fn test_by_reference_typed_property_write_is_validated() {
    let out = compile_and_run(
        r#"<?php
class TypedPropertyReference { public string $value = "old"; }
function write_array(mixed &$slot): void { $slot = ["new"]; }
function write_string(mixed &$slot): void { $slot = "new"; }
$object = new TypedPropertyReference();
try {
    write_array($object->value);
} catch (TypeError $error) {
    echo $error->getMessage(), "\n";
}
echo $object->value, "\n";
write_string($object->value);
echo $object->value, "\n";
"#,
    );
    assert_eq!(
        out,
        "Cannot assign array to reference held by property TypedPropertyReference::$value of type string\nold\nnew\n"
    );
}

/// A by-reference array element of a declared property still binds the property's reference
/// cell: the callee replaces the element in place.
#[test]
fn test_by_reference_property_array_element_writes_through() {
    let out = compile_and_run(
        r#"<?php
class ReferenceArrayBox { public array $items = [1]; }
function replace_element(mixed &$slot): void { $slot = 99; }
$box = new ReferenceArrayBox();
replace_element($box->items[0]);
var_dump($box->items);
"#,
    );
    assert_eq!(out, "array(1) {\n  [0]=>\n  int(99)\n}\n");
}

/// Nested and nullable property receivers resolve to a single declared property, so the
/// boxed-temporary write-back reaches them instead of dropping the callee's write.
#[test]
fn test_by_reference_nested_and_nullable_property_write_back() {
    let out = compile_and_run(
        r#"<?php
class ReferenceInner { public string $value = "inner"; }
class ReferenceOuter { public ReferenceInner $inner; public function __construct() { $this->inner = new ReferenceInner(); } }
function replace_text(mixed &$slot): void { $slot = "changed"; }
$outer = new ReferenceOuter();
replace_text($outer->inner->value);
echo $outer->inner->value, "\n";
function replace_nullable(?ReferenceInner $inner): void {
    replace_text($inner->value);
    echo $inner->value, "\n";
}
replace_nullable(new ReferenceInner());
"#,
    );
    assert_eq!(out, "changed\nchanged\n");
}

/// The reference-held diagnostic names the class that DECLARES the property, not the
/// receiver's subclass.
#[test]
fn test_by_reference_typed_property_names_declaring_class() {
    let out = compile_and_run(
        r#"<?php
class ReferenceBase { public string $value = "base"; }
class ReferenceSubclass extends ReferenceBase {}
function replace_with_array(mixed &$slot): void { $slot = []; }
$value = new ReferenceSubclass();
try {
    replace_with_array($value->value);
} catch (TypeError $error) {
    echo $error->getMessage(), "\n";
}
echo $value->value, "\n";
"#,
    );
    assert_eq!(
        out,
        "Cannot assign array to reference held by property ReferenceBase::$value of type string\nbase\n"
    );
}

/// Verifies a by-reference parameter rooted in a concretely typed property writes back to the
/// declared property slot, preserving the property's int, string, and array types.
#[test]
fn test_by_reference_concretely_typed_property_parameter_write_back() {
    let out = compile_and_run(
        r#"<?php
class TypedReferenceBox { public int $number = 1; public string $text = "a"; public array $items = [1]; }
function increment_reference(int &$number): void { $number++; }
function extend_reference(string &$text): void { $text .= "!"; }
function append_reference(array &$items): void { $items[] = 2; }
$box = new TypedReferenceBox();
increment_reference($box->number);
extend_reference($box->text);
append_reference($box->items);
var_dump($box->number, $box->text, $box->items);
"#,
    );
    assert_eq!(
        out,
        concat!(
            "int(2)\n",
            "string(2) \"a!\"\n",
            "array(2) {\n  [0]=>\n  int(1)\n  [1]=>\n  int(2)\n}\n",
        )
    );
}

/// An untyped property is widened to boxed Mixed storage when passed by reference: a user
/// function and a re-typing builtin both write through the temporary back into the slot.
#[test]
fn test_by_reference_untyped_property_widens_storage() {
    let out = compile_and_run(
        r#"<?php
class UntypedReference { public $text = "x"; public $missing; }
function set_text(mixed &$slot): void { $slot = "42"; }
$box = new UntypedReference();
set_text($box->text);
var_dump($box->text);
settype($box->text, "int");
var_dump($box->text);
set_text($box->missing);
var_dump($box->missing);
"#,
    );
    assert_eq!(out, "string(2) \"42\"\nint(42)\nstring(2) \"42\"\n");
}

/// An untyped property's array element can also be passed by reference: the property is
/// widened and promoted so the element cell is published back into the property array.
#[test]
fn test_by_reference_untyped_property_array_element_write_back() {
    let out = compile_and_run(
        r#"<?php
class UntypedArrayReference { public $items = [1, 2]; public $missing; }
function bump_element(mixed &$element): void { $element = 99; }
$box = new UntypedArrayReference();
bump_element($box->items[0]);
var_dump($box->items);
$box->missing = [7];
bump_element($box->missing[0]);
var_dump($box->missing);
"#,
    );
    assert_eq!(
        out,
        concat!(
            "array(2) {\n  [0]=>\n  int(99)\n  [1]=>\n  int(2)\n}\n",
            "array(1) {\n  [0]=>\n  int(99)\n}\n",
        )
    );
}

/// A property passed to an untyped by-reference parameter shares its live cell during the call,
/// so another view of the same object observes the callee's write immediately.
#[test]
fn test_property_reference_argument_is_live_during_the_call() {
    let out = compile_and_run_capture(
        r#"<?php
class RefLiveOwner { public $value = 1; }
function ref_live_bump(&$slot, RefLiveOwner $same): void {
    $slot = 3;
    echo "inside=", $same->value, "\n";
}
$owner = new RefLiveOwner();
ref_live_bump($owner->value, $owner);
echo "after=", $owner->value, "\n";
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "inside=3\nafter=3\n", "{}", out.stderr);
    assert!(out.stderr.is_empty(), "{}", out.stderr);
}

/// A typed property whose storage cannot satisfy a declared by-reference parameter raises PHP's
/// call-site `TypeError` at runtime; the property keeps its previous value and no compile error
/// is reported for the call.
#[test]
fn test_property_reference_argument_type_error_is_raised_at_call_entry() {
    let out = compile_and_run_capture(
        r#"<?php
class RefTypedMismatch { public string $text = "x"; }
function ref_typed_int(int &$slot): void { $slot = 1; echo "not reached\n"; }
$owner = new RefTypedMismatch();
try {
    ref_typed_int($owner->text);
} catch (TypeError $error) {
    echo $error->getMessage(), "\n";
}
var_dump($owner->text);
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        "ref_typed_int(): Argument #1 ($slot) must be of type int, string given\nstring(1) \"x\"\n",
        "{}",
        out.stderr
    );
}

/// A callee that writes through an untyped property reference and then throws publishes the
/// write. Typed slots instead use the typed-reference cell path, whose guarded write-back runs
/// on normal return.
#[test]
fn test_property_reference_argument_write_survives_a_throw() {
    let out = compile_and_run_capture(
        r#"<?php
class RefThrowUntyped { public $value = 1; }
function ref_throw_untyped(&$slot): void {
    $slot = 5;
    throw new Exception("untyped");
}
$untyped = new RefThrowUntyped();
try { ref_throw_untyped($untyped->value); } catch (Exception $error) { echo $error->getMessage(), "\n"; }
echo "untyped=", $untyped->value, "\n";
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "untyped\nuntyped=5\n", "{}", out.stderr);
}

/// Method receivers and by-reference variadics share the same live property cell as direct
/// function calls.
#[test]
fn test_property_reference_arguments_stay_live_through_methods_and_variadics() {
    let out = compile_and_run_capture(
        r#"<?php
class RefLiveTarget { public $value = 1; }
class RefLiveMethods {
    public function bump(&$slot): void { $slot = 11; }
    public function bumpAll(&...$slots): void { $slots[0] = 13; }
}
$owner = new RefLiveTarget();
$methods = new RefLiveMethods();
$methods->bump($owner->value);
echo "method=", $owner->value, "\n";
$methods->bumpAll($owner->value);
echo "variadic=", $owner->value, "\n";
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        "method=11\nvariadic=13\n",
        "{}",
        out.stderr
    );
}

/// A union-typed property is checked by its CURRENT value at the by-reference call boundary:
/// a compatible member reaches the callee, while an incompatible member raises PHP's argument
/// `TypeError` with the runtime type and leaves the property unchanged.
#[test]
fn test_union_property_reference_argument_checks_the_current_value() {
    let out = compile_and_run_capture(
        r#"<?php
class RefUnionIntString { public int|string $value = 1; }
class RefUnionIntFloat { public int|float $value = 1; }
class RefStaticMismatch {
    public array $items = [];
    public static function set(int &$slot): void {}
}
function ref_union_inc(int &$slot): void { $slot++; }
$ints = new RefUnionIntString();
ref_union_inc($ints->value);
echo "int-string=", $ints->value, "\n";
$ints->value = "x";
try { ref_union_inc($ints->value); } catch (TypeError $error) { echo $error->getMessage(), "\n"; }
echo "int-string-after=", $ints->value, "\n";
$floats = new RefUnionIntFloat();
ref_union_inc($floats->value);
echo "int-float=", $floats->value, "\n";
$floats->value = 1.5;
try { ref_union_inc($floats->value); } catch (TypeError $error) { echo $error->getMessage(), "\n"; }
echo "int-float-after=", $floats->value, "\n";
$static = new RefStaticMismatch();
try { RefStaticMismatch::set($static->items); } catch (TypeError $error) { echo $error->getMessage(), "\n"; }
echo "static-after=", count($static->items), "\n";
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        "int-string=2\nref_union_inc(): Argument #1 ($slot) must be of type int, string given\nint-string-after=x\nint-float=2\nref_union_inc(): Argument #1 ($slot) must be of type int, float given\nint-float-after=1.5\n\
RefStaticMismatch::set(): Argument #1 ($slot) must be of type int, array given\n\
static-after=0\n",
        "{}",
        out.stderr
    );
}

/// An UNTYPED property is PHP's ordinary writable zval: a weak call coerces its current value
/// to the declared by-reference parameter and the callee's result is written back. A value the
/// weak predicate refuses raises the call-site `TypeError` without changing the property.
/// A declared `mixed` property is different and keeps its strict current-value check.
#[test]
fn test_untyped_property_reference_argument_weakly_coerces_the_current_value() {
    let out = compile_and_run_capture(
        r#"<?php
class RefUntypedScalar { public $value; }
class RefUntypedInitialized { public $value = "7"; }
function ref_untyped_inc(int &$slot): void { $slot++; }
function ref_untyped_append(string &$slot): void { $slot .= "x"; }
$item = new RefUntypedScalar();
$item->value = "42";
ref_untyped_inc($item->value);
echo "int=", $item->value, "\n";
$item->value = "abc";
try { ref_untyped_inc($item->value); } catch (TypeError $error) { echo $error->getMessage(), "\n"; }
echo "after=", $item->value, "\n";
$item->value = 42;
ref_untyped_append($item->value);
echo "string=", $item->value, "\n";
$initialized = new RefUntypedInitialized();
ref_untyped_inc($initialized->value);
echo "initialized=", $initialized->value, "\n";
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        "int=43\nref_untyped_inc(): Argument #1 ($slot) must be of type int, string given\nafter=abc\nstring=42x\ninitialized=8\n",
        "{}",
        out.stderr
    );
}

/// Verifies a property by-reference `TypeError` is raised at the call boundary: every later
/// argument still runs (and its output is visible) before the callee entry check fires.
/// The property keeps its previous value in both the concrete-disjoint and untyped cases.
#[test]
fn test_property_reference_type_error_waits_for_later_arguments() {
    let out = compile_and_run_capture(
        r#"<?php
class RefDeferredBox { public string $text = "old"; }
class RefDeferredUntyped { public $value; }
function ref_deferred_take(int &$slot, int $other): void { echo "body|"; }
function ref_deferred_later(): int { echo "later|"; return 2; }
$box = new RefDeferredBox();
try { ref_deferred_take($box->text, ref_deferred_later()); } catch (TypeError $error) { echo $error->getMessage(), "|"; }
echo $box->text, "\n";
$untyped = new RefDeferredUntyped();
$untyped->value = "abc";
try { ref_deferred_take($untyped->value, ref_deferred_later()); } catch (TypeError $error) { echo $error->getMessage(), "|"; }
echo $untyped->value, "\n";
$untyped->value = "42";
ref_deferred_take($untyped->value, ref_deferred_later());
echo $untyped->value, "\n";
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        "later|ref_deferred_take(): Argument #1 ($slot) must be of type int, string given|old\nlater|ref_deferred_take(): Argument #1 ($slot) must be of type int, string given|abc\nlater|body|42\n",
        "{}",
        out.stderr
    );
}

/// Verifies a typed by-reference property argument accepts the current value when the
/// parameter is a union that contains it, and when a related class is involved in either
/// direction. PHP checks the live value at the call boundary; a representation difference
/// alone must not refuse the call.
#[test]
fn test_reference_property_related_and_union_parameters_use_the_current_value() {
    let out = compile_and_run(
        r#"<?php
class RefRelatedBase { }
class RefRelatedChild extends RefRelatedBase { }
class RefRelatedHolder {
    public int|string $union = 3;
    public RefRelatedChild $child;
    public RefRelatedBase $base;
    function __construct() { $this->child = new RefRelatedChild; $this->base = new RefRelatedChild; }
}
function ref_related_union(int|string &$slot) { $slot = 9; }
function ref_related_base(RefRelatedBase &$slot) { echo "base|"; }
function ref_related_child(RefRelatedChild &$slot) { echo "child|"; }
$holder = new RefRelatedHolder;
ref_related_union($holder->union);
echo $holder->union, "\n";
ref_related_base($holder->child);
ref_related_child($holder->base);
echo "\n";
"#,
    );
    assert_eq!(out, "9\nbase|child|\n");
}

/// Verifies a declared `mixed` or union property holding an int does not bind to `float &`:
/// PHP disables the int-to-float widening for typed references, while an untyped slot still
/// weakly coerces its current value.
#[test]
fn test_reference_float_parameter_rejects_int_in_typed_slots() {
    let out = compile_and_run(
        r#"<?php
class RefFloatMixed { public mixed $value = 3; }
class RefFloatUnion { public int|float $value = 3; }
class RefFloatUntyped { public $value = 3; }
function ref_float_take(float &$slot) { $slot = 3.5; }
$mixed = new RefFloatMixed;
try { ref_float_take($mixed->value); echo "ran|"; } catch (TypeError $error) { echo "typed|"; }
var_dump($mixed->value);
$union = new RefFloatUnion;
try { ref_float_take($union->value); echo "ran|"; } catch (TypeError $error) { echo "typed|"; }
var_dump($union->value);
$untyped = new RefFloatUntyped;
ref_float_take($untyped->value);
var_dump($untyped->value);
"#,
    );
    assert_eq!(
        out,
        "typed|int(3)\ntyped|int(3)\nfloat(3.5)\n"
    );
}

/// Verifies weak coercion of an untyped property into a `bool &` parameter uses PHP truthiness
/// rather than the merge-temp integer cast: `"x"` is true and `"0.0"` is false.
#[test]
fn test_reference_bool_parameter_coerces_untyped_property_truthiness() {
    let out = compile_and_run(
        r#"<?php
class RefBoolBox { public $value; }
function ref_bool_take(bool &$slot) { var_dump($slot); }
foreach (["x", "0.0", "a", " ", "", "0"] as $value) {
    $box = new RefBoolBox;
    $box->value = $value;
    ref_bool_take($box->value);
}
"#,
    );
    assert_eq!(out, "bool(true)\nbool(true)\nbool(true)\nbool(true)\nbool(false)\nbool(false)\n");
}

/// Verifies the deferred check re-reads the property at the call boundary, so a later
/// argument that rewrites the same property decides both the TypeError and the callee value.
#[test]
fn test_reference_property_guard_observes_later_argument_writes() {
    let out = compile_and_run(
        r#"<?php
class RefGuardBox { public $value; }
function ref_guard_one(int &$slot, int $other) { echo $slot, ":", $other, "\n"; }
function ref_guard_two(int &$slot, $other) { echo gettype($slot), ":"; var_dump($slot); }
$first = new RefGuardBox;
$first->value = "bad";
try { ref_guard_one($first->value, $first->value = 5); } catch (TypeError $error) { echo "bad|"; }
var_dump($first->value);
$second = new RefGuardBox;
$second->value = 5;
try { ref_guard_two($second->value, $second->value = "bad"); } catch (TypeError $error) { echo "bad|"; }
var_dump($second->value);
"#,
    );
    assert_eq!(out, "5:5\nint(5)\nbad|string(3) \"bad\"\n");
}

/// Verifies a trait body's by-reference argument guard is resolved for each using class,
/// even though the body's source spans are shared by every class that uses the trait.
#[test]
fn test_reference_trait_body_uses_each_using_class_property() {
    let out = compile_and_run(
        r#"<?php
function ref_trait_take(int &$slot) { $slot++; }
trait RefTraitBody { function run() { ref_trait_take($this->value); var_dump($this->value); } }
class RefTraitInt { use RefTraitBody; public int $value = 1; }
class RefTraitString { use RefTraitBody; public string $value = "s"; }
class RefTraitMixed { use RefTraitBody; public mixed $value = 5; }
(new RefTraitInt)->run();
try { (new RefTraitString)->run(); } catch (TypeError $error) { echo "typed|"; }
(new RefTraitMixed)->run();
"#,
    );
    assert_eq!(out, "int(2)\ntyped|int(6)\n");
}

/// Verifies widening an untyped property for a by-reference argument covers subclasses that
/// redeclare it, so inherited methods and later accesses see one consistent slot.
#[test]
fn test_reference_untyped_property_widening_covers_redeclaring_subclass() {
    let out = compile_and_run(
        r#"<?php
function ref_widen_take(int &$slot) { $slot++; }
function ref_widen_mixed(mixed &$slot) { $slot .= "!"; }
class RefWidenBase { public $value = "5"; function show() { var_dump($this->value); } function append() { $this->value .= "z"; } }
class RefWidenChild extends RefWidenBase { public $value = "abcdefgh"; }
$child = new RefWidenChild;
$child->show();
$child->append();
var_dump($child->value);
$base = new RefWidenBase;
ref_widen_take($base->value);
var_dump($base->value);
ref_widen_mixed($base->value);
var_dump($base->value);
$child = new RefWidenChild;
$child->value = "7";
ref_widen_take($child->value);
var_dump($child->value);
"#,
    );
    assert_eq!(
        out,
        "string(8) \"abcdefgh\"\nstring(9) \"abcdefghz\"\nint(6)\nstring(2) \"6!\"\nint(8)\n"
    );
}

/// Verifies taking a nested property by reference when an intermediate hop is null raises
/// PHP's modification Error before the callee, instead of warning and running the callee.
#[test]
fn test_reference_nested_null_receiver_raises_modify_error() {
    let out = compile_and_run(
        r#"<?php
class RefNullNode { public ?RefNullNode $next = null; public int $value = 0; }
function ref_null_take(&$slot) { echo "callee|"; }
$node = new RefNullNode;
try { ref_null_take($node->next->value); } catch (Error $error) { echo $error->getMessage(), "\n"; }
"#,
    );
    assert_eq!(out, "Attempt to modify property \"value\" on null\n");
}

/// Verifies a rejected by-reference property argument raises the argument TypeError without
/// converting the refreshed value first, so an array/object never emits a conversion warning
/// or runs `__toString()` before the throw.
#[test]
fn test_reference_rejected_refreshed_value_is_not_converted() {
    let out = compile_and_run(
        r#"<?php
class RefConvertBox { public mixed $value = "start"; }
class RefConvertStringable { public function __toString(): string { echo "tostring|"; return "x"; } }
function ref_convert_later(RefConvertBox $box): int { $box->value = new RefConvertStringable; return 1; }
function ref_convert_take(string &$slot, int $ignored): void { echo "body|"; }
$box = new RefConvertBox;
try { ref_convert_take($box->value, ref_convert_later($box)); }
catch (TypeError $error) { echo $error->getMessage(), "\n"; }
"#,
    );
    assert_eq!(
        out,
        "ref_convert_take(): Argument #1 ($slot) must be of type string, RefConvertStringable given\n"
    );
}

/// Verifies a later argument that reassigns the receiver variable does not retarget the
/// by-reference binding, the call-boundary guard, or the write-back: PHP keeps the original
/// object, even when the replacement holds a different current type.
#[test]
fn test_reference_property_binding_keeps_the_original_receiver() {
    let out = compile_and_run(
        r#"<?php
class RefReceiverBox { public mixed $value; function __construct($value) { $this->value = $value; } }
function ref_receiver_take(int &$slot, $other) { $slot = 7; }
$box = new RefReceiverBox(1);
$original = $box;
$replacement = new RefReceiverBox("bad");
ref_receiver_take($box->value, $box = $replacement);
var_dump($original->value, $box->value);
"#,
    );
    assert_eq!(out, "int(7)\nstring(3) \"bad\"\n");
}

/// Verifies a by-reference property argument that needs a runtime guard evaluates its
/// receiver expression once, and uses that same object for both the guard and write-back.
#[test]
fn test_reference_property_guard_evaluates_the_receiver_once() {
    let out = compile_and_run(
        r#"<?php
class RefOnceBox {
    public static array $created = [];
    public mixed $value;
    public function __construct($value) { $this->value = $value; self::$created[] = $this; }
}
function ref_once_make(): RefOnceBox { echo "make|"; return new RefOnceBox(count(RefOnceBox::$created) + 1); }
function ref_once_take(int &$slot, $other) { $slot = 7; }
ref_once_take(ref_once_make()->value, ref_once_make());
echo RefOnceBox::$created[0]->value, "|", RefOnceBox::$created[1]->value, "\n";
"#,
    );
    assert_eq!(out, "make|make|7|2\n");
}

/// Verifies a named argument still receives the object-union runtime guard and unbox.
#[test]
fn test_named_object_union_argument_throws_and_unboxes() {
    let out = compile_and_run(
        r#"<?php
class Marker {}
function take(Marker $m): string { return get_class($m); }
function id(Marker|false $v): Marker|false { return $v; }
$v = id(false);
try { take(m: $v); } catch (TypeError $e) {
    $message = $e->getMessage();
    echo str_starts_with($message, 'take(): Argument #1 ($m) must be of type Marker, false given, called in ') ? "prefix-ok" : $message;
    echo str_contains($message, " on line ") ? ":line-ok\n" : ":no-line\n";
}
$ok = id(new Marker());
echo take(m: $ok), "\n";
"#,
    );
    assert_eq!(out, "prefix-ok:line-ok\nMarker\n");
}

/// Verifies a by-reference variadic binds and mutates an array property.
#[test]
fn test_variadic_by_ref_array_property_binds_by_reference() {
    let out = compile_and_run(
        r#"<?php
class Box { public array $items = [1]; }
function f(&...$refs): void { $refs[0][0] = 9; }
$box = new Box();
f($box->items);
var_export($box->items);
"#,
    );
    assert_eq!(out, "array (\n  0 => 9,\n)");
}

/// Verifies the plain typed-property reference path rejects a mismatched callee write.
#[test]
fn test_by_reference_typed_property_writeback_rejects_a_mismatched_callee_write() {
    let out = compile_and_run(
        r#"<?php
class C { public int $n = 0; }
function w(int &$x, mixed $v): void { $x = $v; }
$c = new C();
try { w($c->n, "abc"); } catch (TypeError $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
var_dump($c->n);
$d = new C();
w($d->n, "42");
var_dump($d->n);
"#,
    );
    assert_eq!(
        out,
        "TypeError: Cannot assign string to reference held by property C::$n of type int\nint(0)\nint(42)\n"
    );
}

/// Verifies the typed-property reference guard classifies numeric strings by value: PHP's six
/// leading-whitespace bytes, float forms, and the asymmetric `i64` overflow boundary where
/// `-9223372036854775809` rounds to `-2^63` but positive `2^63` is rejected.
#[test]
fn test_by_reference_typed_property_numeric_string_range_and_whitespace() {
    let out = compile_and_run(
        r#"<?php
class C { public int $n = 0; }
class F { public float $f = 0.0; }
function w(int &$x, mixed $v): void { $x = $v; }
function wf(float &$x, mixed $v): void { $x = $v; }
$cases = [
    "999999999999999999999999",
    "9223372036854775808",
    "9223372036854775807",
    "-9223372036854775808",
    "-9223372036854775809",
    "1e2",
    "1e18",
    "1e19",
    "\t42",
    "\n42\t",
];
foreach ($cases as $i => $text) {
    $c = new C();
    try {
        w($c->n, $text);
        echo $i, "=", $c->n, "\n";
    } catch (TypeError $e) {
        echo $i, "=TypeError\n";
    }
}
$f = new F();
wf($f->f, "1e30");
echo $f->f > 1e29 ? "float-big\n" : "float-small\n";
"#,
    );
    assert_eq!(
        out,
        "0=TypeError\n1=TypeError\n2=9223372036854775807\n3=-9223372036854775808\n\
         4=-9223372036854775808\n5=100\n6=1000000000000000000\n7=TypeError\n\
         8=42\n9=42\nfloat-big\n"
    );
}

/// Verifies a raw scalar reference cell converts between PHP's int and float representations
/// instead of publishing the source register that belongs to the other type.
#[test]
fn test_typed_reference_numeric_representation_conversion() {
    let out = compile_and_run(
        r#"<?php
class C { public int $n = 0; public float $f = 0.0; }
function w(int &$x, float &$y): void { $x = 2.5; $y = 3; }
$c = new C();
w($c->n, $c->f);
var_dump($c->n, $c->f);
$n = 0;
$f = 0.0;
w($n, $f);
var_dump($n, $f);
"#,
    );
    // A by-reference parameter's type constrains only the value at call entry; a plain local
    // keeps whatever the callee stores (php -n: float(2.5), int(3)).
    assert_eq!(out, "int(2)\nfloat(3)\nfloat(2.5)\nint(3)\n");
}

/// Verifies the string, bool, false, and float typed-property reference guards accept PHP's
/// weak scalar conversions and reject container/null sources with the reference-form message.
#[test]
fn test_typed_property_reference_scalar_guard_matrix() {
    let out = compile_and_run(
        r#"<?php
class S { public string $s = "x"; }
class B { public bool $b = false; }
class Fal { public false $flag = false; }
class F { public float $f = 0.0; }
class Str { public function __toString(): string { return "ok"; } }
function ws(string &$x, mixed $v): void { $x = $v; }
function wb(bool &$x, mixed $v): void { $x = $v; }
function wf(false &$x, mixed $v): void { $x = $v; }
function wl(float &$x, mixed $v): void { $x = $v; }
$s = new S();
ws($s->s, 42); echo $s->s, ":";
ws($s->s, true); echo $s->s, ":";
ws($s->s, new Str()); echo $s->s, ":";
try { ws($s->s, []); } catch (TypeError $e) { echo $e->getMessage(), ":"; }
try { ws($s->s, null); } catch (TypeError $e) { echo $e->getMessage(), ":"; }
$b = new B();
wb($b->b, 2); var_dump($b->b);
wb($b->b, ""); var_dump($b->b);
try { wb($b->b, []); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
$fal = new Fal();
wf($fal->flag, false); var_dump($fal->flag);
try { wf($fal->flag, true); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
$f = new F();
wl($f->f, 3); var_dump($f->f);
wl($f->f, "2.5"); var_dump($f->f);
try { wl($f->f, "abc"); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
    );
    assert_eq!(
        out,
        "42:1:ok:\
Cannot assign array to reference held by property S::$s of type string:\
Cannot assign null to reference held by property S::$s of type string:\
bool(true)\n\
bool(false)\n\
Cannot assign array to reference held by property B::$b of type bool\n\
bool(false)\n\
Cannot assign true to reference held by property Fal::$flag of type false\n\
float(3)\n\
float(2.5)\n\
Cannot assign string to reference held by property F::$f of type float\n"
    );
}

/// Verifies `settype()` on a typed by-reference parameter with the matching native payload is
/// accepted: the cell already has the requested representation, so the write goes through it
/// instead of failing as an unsupported retype.
#[test]
fn test_settype_matching_typed_reference_payload_writes_through() {
    let out = compile_and_run(
        r#"<?php
function keep_int(int &$x): void { var_dump(settype($x, 'int')); var_dump($x); }
function keep_float(float &$f): void { settype($f, 'float'); var_dump($f); }
function keep_string(string &$s): void { settype($s, 'string'); var_dump($s); }
function keep_bool(bool &$b): void { settype($b, 'bool'); var_dump($b); }
$n = 7; keep_int($n); var_dump($n);
$f = 1.5; keep_float($f); var_dump($f);
$s = 'x'; keep_string($s); var_dump($s);
$b = true; keep_bool($b); var_dump($b);
"#,
    );
    assert_eq!(
        out,
        "bool(true)\nint(7)\nint(7)\nfloat(1.5)\nfloat(1.5)\nstring(1) \"x\"\nstring(1) \"x\"\nbool(true)\nbool(true)\n"
    );
}

/// Verifies `settype(..., "string")` through a `mixed` reference publishes persisted storage:
/// scalar-to-string conversions may start in `_concat_buf`, which later string work reuses.
#[test]
fn test_settype_string_reference_persists_concat_scratch() {
    let out = compile_and_run(
        r#"<?php
function ref_string(mixed &$slot): void { var_dump(settype($slot, 'string')); }
$int = 42;
ref_string($int);
for ($i = 0; $i < 4000; $i++) { $scratch = (string) $i; }
var_dump($int);
$float = 1.5;
ref_string($float);
$scratch = str_repeat("z", 100) . "tail";
var_dump($float);
$bool = true;
ref_string($bool);
$scratch = "a" . "b" . "c";
var_dump($bool);
"#,
    );
    assert_eq!(
        out,
        "bool(true)\nstring(2) \"42\"\nbool(true)\nstring(3) \"1.5\"\nbool(true)\nstring(1) \"1\"\n"
    );
}

/// Verifies a declared `mixed` property passed to a scalar union by reference keeps the
/// call-boundary check: both sides use Mixed storage, but the union admits fewer values than
/// the property. The array must raise before the callee runs and leave the property unchanged.
#[test]
fn test_mixed_property_to_scalar_union_reference_checks_before_the_call() {
    let out = compile_and_run(
        r#"<?php
class RefUnionLiveBox { public mixed $value = []; }
function ref_union_live(int|string &$slot): void { echo "entered|"; }
$box = new RefUnionLiveBox();
try { ref_union_live($box->value); } catch (TypeError $error) { echo "TypeError|"; }
var_dump($box->value);
$box->value = "ok";
ref_union_live($box->value);
var_dump($box->value);
"#,
    );
    assert_eq!(
        out,
        "TypeError|array(0) {\n}\nentered|string(2) \"ok\"\n"
    );
}

/// Verifies reference-property widening walks through a parent that only inherits the slot:
/// `A` declares it, `B` inherits it, `C` redeclares it, and inherited methods in both `A` and
/// `B` must read the widened `C` slot instead of a stale narrow representation.
#[test]
fn test_reference_property_widening_passes_through_inheriting_parent() {
    let out = compile_and_run(
        r#"<?php
class WidenChainA {
    public $value = "a";
    public function showA(): void { var_dump($this->value); }
}
class WidenChainB extends WidenChainA {
    public function showB(): void { var_dump($this->value); }
}
class WidenChainC extends WidenChainB { public $value = "c"; }
function widen_chain_bump(int &$slot): void { $slot++; }
$c = new WidenChainC();
$c->value = "7";
widen_chain_bump($c->value);
$c->showA();
$c->showB();
$b = new WidenChainB();
$b->value = "9";
widen_chain_bump($b->value);
$b->showA();
$b->showB();
"#,
    );
    assert_eq!(out, "int(8)\nint(8)\nint(10)\nint(10)\n");
}

/// Verifies reference-property widening does not cross a private declaration: `A`'s private
/// `$p` and `B`'s public `$p` are separate slots, so widening `B`'s slot leaves `A::show()`
/// reading its own private string.
#[test]
fn test_reference_property_widening_stops_at_private_declarations() {
    let out = compile_and_run(
        r#"<?php
class WidenPrivateA { private $p = "old"; public function show(): void { var_dump($this->p); } }
class WidenPrivateB extends WidenPrivateA { public $p = 1; }
function widen_private_bump(int &$slot): void { $slot++; }
$b = new WidenPrivateB();
$b->p = "7";
widen_private_bump($b->p);
var_dump($b->p);
$b->show();
"#,
    );
    assert_eq!(out, "int(8)\nstring(3) \"old\"\n");
}

/// Verifies `Class::$property =& $local` shares one reference cell in both directions.
#[test]
fn static_property_reference_assignment_shares_the_local_cell() {
    let out = compile_and_run(
        r#"<?php
class Box { public static array $value; }
$array = ["a", "b"];
Box::$value = &$array;
$array[] = "c";
echo count(Box::$value), ":", Box::$value[2], "\n";
Box::$value[] = "d";
echo count($array), ":", $array[3], "\n";
"#,
    );
    assert_eq!(out, "3:c\n4:d\n");
}

/// Verifies an object with a reference property marks the property value, not the object.
#[test]
fn object_reference_property_var_dump_marks_the_property() {
    let out = compile_and_run(
        r#"<?php
class RefDumpBox { public string $value = "a"; }
$box = new RefDumpBox;
$alias =& $box->value;
$alias = "4";
var_dump($box);
"#,
    );
    assert_eq!(
        out,
        "object(RefDumpBox)#1 (1) {\n  [\"value\"]=>\n  &string(1) \"4\"\n}\n"
    );
}

/// Verifies `$object->property =& $local` shares one reference cell in both directions.
#[test]
fn instance_property_reference_assignment_shares_the_local_cell() {
    let out = compile_and_run(
        r#"<?php
class PropRefBox { public mixed $value; }
$value = [1, 2];
$box = new PropRefBox;
$box->value =& $value;
$value[] = 3;
var_dump($box->value);
$box->value[] = 4;
var_dump($value);
"#,
    );
    assert_eq!(
        out,
        "array(3) {\n  [0]=>\n  int(1)\n  [1]=>\n  int(2)\n  [2]=>\n  int(3)\n}\n\
array(4) {\n  [0]=>\n  int(1)\n  [1]=>\n  int(2)\n  [2]=>\n  int(3)\n  [3]=>\n  int(4)\n}\n"
    );
}

/// Verifies `$object->property =& $local` replaces the property's existing cell instead of
/// writing through it, and reuses a source local that is already a reference.
#[test]
fn instance_property_reference_assignment_detaches_existing_alias() {
    let out = compile_and_run(
        r#"<?php
class PropRefDetach { public mixed $value = 1; }
$box = new PropRefDetach;
$alias =& $box->value;
$local = 5;
$box->value =& $local;
$alias = 9;
var_dump($box->value, $local, $alias);
"#,
    );
    assert_eq!(out, "int(5)\nint(5)\nint(9)\n");
}

/// Verifies a property reference keeps the object that owned the slot when the receiver
/// variable is reassigned before a by-reference write-back.
#[test]
fn property_reference_alias_keeps_original_receiver() {
    let out = compile_and_run(
        r#"<?php
class AliasCell { public mixed $p = 1; }
function bump_alias(&$x) { $x = 9; }
$first = new AliasCell();
$second = new AliasCell();
$second->p = 2;
$alias =& $first->p;
$first = $second;
bump_alias($alias);
var_dump($second->p, $alias);
"#,
    );
    assert_eq!(out, "int(2)\nint(9)\n");
}

/// Two string writebacks in one call must emit distinct persistence labels.
#[test]
fn two_string_reference_writebacks_use_distinct_labels() {
    let out = compile_and_run(
        r#"<?php
class StringWritebackTarget {
    public string $first = "a";
    public string $second = "b";
}
function fill_two(mixed &$first, mixed &$second): void {
    $first = 1;
    $second = 2;
}
$target = new StringWritebackTarget();
$first =& $target->first;
$second =& $target->second;
fill_two($first, $second);
var_dump($target);
"#,
    );
    assert_eq!(
        out,
        "object(StringWritebackTarget)#1 (2) {\n  [\"first\"]=>\n  &string(1) \"1\"\n  [\"second\"]=>\n  &string(1) \"2\"\n}\n"
    );
}

/// A readonly property reference bind must throw without clearing the old value.
#[test]
fn readonly_property_reference_bind_keeps_the_old_value() {
    let out = compile_and_run(
        r#"<?php
class R { public readonly int $p; function __construct(){ $this->p = 1; } }
$r = new R;
$y = 9;
try { $r->p =& $y; } catch (Error $e) { echo $e->getMessage(), "\n"; }
var_dump($r->p);
"#,
    );
    assert_eq!(out, "Cannot indirectly modify readonly property R::$p\nint(1)\n");
}

/// A reference bound to a declared typed property judges every write through it against the
/// property's type, as php-src does for a reference with typed sources (`ZEND_REF_HAS_TYPE_SOURCES`).
/// php -n prints, for the rejected write, "Cannot assign string to reference held by property
/// C::$n of type int", and a numeric string is coerced to the property's `int`.
#[test]
fn test_alias_of_a_typed_property_checks_every_write_at_run_time() {
    let out = compile_and_run(
        r#"<?php
class C { public int $n = 0; }
$c = new C();
$x =& $c->n;
try { $x = "abc"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
$x = "42";
var_dump($c->n);
"#,
    );
    assert_eq!(
        out,
        "Cannot assign string to reference held by property C::$n of type int\nint(42)\n"
    );
}

/// A by-reference property argument nested inside another call's arguments binds the property of
/// the object that was there: php -n prints "after|after", "before", "after|after" for this program.
#[test]
fn test_nested_by_reference_property_arguments_do_not_leak_a_discarded_guard() {
    let out = compile_and_run(
        r#"<?php
class P { public mixed $value = 'before'; }
function w(mixed &$value, P $copy): void {
    $value = 'after'; echo $copy->value, '|';
}
function n(mixed &$value, P $object): P {
    return clone $object;
}
function m(mixed &$value, P $object): P {
    unset($value); return clone $object;
}
$a = new P();
w($a->value, n($a->value, $a));
echo $a->value, "\n";
$b = new P();
$c = m($b->value, $b);
echo $b->value, "\n";
$d = new P();
w($d->value, m($d->value, $d));
echo $d->value, "\n";
"#,
    );
    assert_eq!(out, "after|after\nbefore\nafter|after\n");
}

/// The same rule holds when the reference is a by-reference argument bound to the typed
/// property: php -n prints "TypeError: Cannot assign string to reference held by property C::$n
/// of type int", leaves `$c->n` at 0 and lets a numeric string coerce to 42.
#[test]
fn test_by_reference_argument_of_a_typed_property_checks_every_write_at_run_time() {
    let out = compile_and_run(
        r#"<?php
class C { public int $n = 0; }
function w(int &$x, mixed $v): void { $x = $v; }
$c = new C();
try { w($c->n, "abc"); } catch (TypeError $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
var_dump($c->n);
$d = new C();
w($d->n, "42");
var_dump($d->n);
"#,
    );
    assert_eq!(
        out,
        "TypeError: Cannot assign string to reference held by property C::$n of type int\nint(0)\nint(42)\n"
    );
}

/// A by-reference constructor parameter that the object keeps stays typed by the property: a
/// later write through the kept reference is checked against `int`, as php checks every type
/// source of the reference (php -n: int(7), the TypeError, int(7), the direct-write TypeError, int(7)).
#[test]
fn test_a_kept_typed_property_reference_checks_later_writes() {
    let out = compile_and_run(
        r#"<?php
class Cursor {
    public function __construct(private int &$total) {}
    public function bad() { $this->total = "abc"; }
    public function ok() { $this->total = "7"; }
}
class Map {
    public int $total = 1;
    public function cursor() { return new Cursor($this->total); }
}
$m = new Map();
$c = $m->cursor();
$c->ok();
var_dump($m->total);
try { $c->bad(); } catch (TypeError $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
var_dump($m->total);
try { $m->total = "zzz"; } catch (TypeError $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
var_dump($m->total);
"#,
    );
    assert_eq!(
        out,
        "int(7)\nTypeError: Cannot assign string to property Cursor::$total of type int\nint(7)\n\
         TypeError: Cannot assign string to property Map::$total of type int\nint(7)\n"
    );
}

/// A `?int` reference parameter over an `int` property shares the property's own cell: the keeper
/// increments through it (php -n: int(0), then int(2)). This is the Symfony SessionBagProxy shape
/// (`Session::$usageIndex`); the shared cell once lost the increments after the merge adopted
/// main's typed-temporary path over f20fe58a3f's exact-type exemption.
#[test]
fn test_a_nullable_reference_parameter_over_a_typed_property_shares_its_cell() {
    let out = compile_and_run(
        r#"<?php
interface BagI { public function getName(): string; }
class Bag implements BagI { public function getName(): string { return "attributes"; } }
class Proxy {
    private ?int $usageIndex;
    private $usageReporter;
    private array $data;
    public function __construct(private BagI $bag, array &$data, ?int &$usageIndex, ?callable $usageReporter) {
        $this->bag = $bag;
        $this->data = &$data;
        $this->usageIndex = &$usageIndex;
        $this->usageReporter = null === $usageReporter ? null : $usageReporter(...);
    }
    public function getBag(): BagI {
        ++$this->usageIndex;
        return $this->bag;
    }
}
class Session {
    private array $data = [];
    private int $usageIndex = 0;
    private $usageReporter = null;
    public function reg(BagI $bag): Proxy {
        return new Proxy($bag, $this->data, $this->usageIndex, $this->usageReporter);
    }
    public function used(): int { return $this->usageIndex; }
}
$s = new Session();
$p = $s->reg(new Bag());
var_dump($s->used());
$p->getBag();
$p->getBag();
var_dump($s->used());
"#,
    );
    assert_eq!(out, "int(0)\nint(2)\n");
}

/// The keeper of a `?int &` over an `int` property cannot store null through that cell: php
/// checks the write against the property's type source (php -n output pinned below).
#[test]
fn test_a_null_write_through_a_nullable_reference_to_an_int_property_throws() {
    let out = compile_and_run(
        r#"<?php
class Keeper {
    private ?int $i;
    public function __construct(?int &$i) { $this->i = &$i; }
    public function bump() { ++$this->i; }
    public function nullI() { $this->i = null; }
}
class Owner {
    public int $n = 0;
    public function keeper() { return new Keeper($this->n); }
}
$o = new Owner();
$k = $o->keeper();
$k->bump(); $k->bump();
var_dump($o->n);
try { $k->nullI(); } catch (TypeError $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
var_dump($o->n);
$o->n = 9;
$k->bump();
var_dump($o->n);
"#,
    );
    assert_eq!(
        out,
        "int(2)\nTypeError: Cannot assign null to reference held by property Owner::$n of type int\nint(2)\nint(10)\n"
    );
}

/// A local bound by `=&` to the result of an untyped by-reference method reads the method's
/// real return type, not the placeholder `int` the first pass sees before the body is walked:
/// storing an object, a string or an array through it is the ordinary PHP write.
#[test]
fn test_reference_bound_to_an_untyped_reference_getter_takes_any_stored_value() {
    let out = compile_and_run(
        r#"<?php
class Node { public $v = 1; }
class Holder {
    public ?Node $node = null;
    public $loose = null;
    function &getNode() { return $this->node; }
    function &getLoose() { return $this->loose; }
}
function run(): void {
    $h = new Holder();
    $n =& $h->getNode();
    $n = new Node();
    $n->v = 7;
    echo $h->node->v, "|";
    $l =& $h->getLoose();
    $l = "text";
    echo $h->loose, "|";
    $l = [1, 2];
    echo count($l), "\n";
}
run();
"#,
    );
    // php -n prints exactly this.
    assert_eq!(out, "7|text|2\n");
}

/// `$GLOBALS["value"] =& $local` aliases the global to the local, so a later write through the
/// local is visible through `$value`. `php -n` prints 7, also from inside a function.
#[test]
fn test_global_target_reference_assignment_aliases_the_local() {
    let out = compile_and_run(
        r#"<?php
$local = 1;
$GLOBALS["value"] =& $local;
$local = 7;
echo $value, "\n";
function bind() { $v = 1; $GLOBALS["k"] = &$v; $v = 9; }
bind();
echo $k, "\n";
"#,
    );
    assert_eq!(out, "7\n9\n");
}

/// Verifies `array_flip()` of a local a by-reference method call fills inside a loop: the checker
/// types the flip `mixed` while the local's slot stays a typed empty list, and the backend refused
/// `array_flip result PHP type Mixed for value element PHP type Void` (Symfony's
/// `PhpDumper::generateProxyClasses`). php -n prints `xaxc`.
#[test]
fn test_array_flip_of_a_local_filled_by_a_by_ref_method_in_a_loop() {
    let out = compile_and_run(
        r#"<?php
class P {
    private function collect(string $class, array &$lineage): void {
        $lineage[$class] = "x" . $class;
    }
    public function run(array $defs): string {
        $out = '';
        foreach ($defs as $d) {
            $lineage = [];
            $this->collect($d, $lineage);
            foreach (array_flip($lineage) as $file => $c) { $out .= $file; }
        }
        return $out;
    }
}
echo (new P)->run(["a", "c"]), "\n";
"#,
    );
    assert_eq!(out, "xaxc\n");
}

/// Verifies a by-reference return of a property read off an untyped receiver compiles when the
/// interpreter is linked and the FFI class is present: the CData field-view helper then carries a
/// hidden `func_get_args()` collector, and the backend refused the hand-built call with
/// `static method call to FFI::__elephc_field_view with 2 operands for 3 params` (the Symfony
/// `fn &() => $this->instanceof` closures). php -n prints `2`.
#[test]
fn test_by_ref_property_return_on_an_untyped_receiver_with_the_interpreter_linked() {
    let _eval = with_eval();
    let out = compile_and_run(
        r#"<?php
class Loader { public array $inst = ['a']; }
function &viaMixed($o) { return $o->inst; }
$k = new Loader();
$a = &viaMixed($k);
$a[] = 'b';
echo count($k->inst), "\n";
class_exists("FFI");
if ($argc > 5) { eval($argv[1]); }
"#,
    );
    assert_eq!(out, "2\n");
}

/// Verifies `$r = &$recv->m()` adopts the returned reference when the receiver's static type is
/// erased by a nullable class parameter: the callee is resolved by the declared class, so the
/// write through `$r` must reach the object's own property instead of a detached copy, and a
/// by-value method on the same receiver kind still binds a fresh value.
#[test]
fn test_reference_assignment_from_a_by_ref_method_on_a_boxed_receiver_adopts_the_cell() {
    let out = compile_and_run(
        r#"<?php
class Slots {
    private array $d = ['a' => 1];
    public function &slot(): array { return $this->d; }
    public function copy(): array { return $this->d; }
    public function get(): array { return $this->d; }
}
function viaNullable(?Slots $s) { $r = &$s->slot(); $r['a'] = 5; return $s->get()['a']; }
function byValue(?Slots $s) { $r = $s->copy(); $r['a'] = 9; return $s->get()['a']; }
$o = new Slots();
echo viaNullable($o), byValue($o), "\n";
"#,
    );
    assert_eq!(out, "55\n");
}
