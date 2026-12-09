//! Purpose:
//! Integration or regression tests for end-to-end codegen coverage of object magic methods, including `__toString`, `__get`/`__set`, `__call`/`__callStatic`, `__isset`/`__unset`, and `__invoke`.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Inline PHP fixtures compile to native binaries while malformed or fatal cases assert captured failures.

use super::*;

/// Inaccessible declared names read their magic value while lexical reads keep the real slot.
#[test]
fn test_magic_get_reads_inaccessible_declared_property() {
    let source = r#"<?php
class HiddenMagicRead {
    private mixed $value = 'stored';
    public function __get(string $name): mixed { echo 'get|'; return 'visible'; }
    public function own(): mixed { return $this->value; }
}
function readHiddenMagic(HiddenMagicRead $object): mixed { return $object->value; }
$object = new HiddenMagicRead();
echo readHiddenMagic($object), '|', $object->own();
"#;
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "get|visible|stored");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies `__toString` result is usable in direct `echo`, string concatenation, and explicit `(string)` cast.
#[test]
fn test_magic_tostring_supports_echo_concat_and_cast() {
    let out = compile_and_run(
        r#"<?php
class User {
    public $name;
    public function __construct($name) { $this->name = $name; }
    public function __toString() { return "@" . $this->name; }
}
$u = new User("nahime");
echo $u;
echo "|" . $u;
echo "|" . (string)$u;
"#,
    );
    assert_eq!(out, "@nahime|@nahime|@nahime");
}

/// Verifies that a class without `__toString` causes a runtime fatal error when echoed.
#[test]
fn test_magic_tostring_missing_method_is_runtime_fatal() {
    let err = compile_and_run_expect_failure(
        r#"<?php
class Plain {}
$p = new Plain();
echo $p;
"#,
    );
    assert!(err.contains("could not be converted to string"), "{err}");
}

/// Verifies a value of the DECLARED type `object` reaches `__toString` in every string context,
/// and that a subclass's `__toString` binds through a parent-typed value.
///
/// `object` is spelled `PhpType::Object("")` in codegen, so the class-name lookup that binds
/// `__toString` found nothing and every one of these contexts wrote
/// `Object of class  could not be converted to string` — with an empty class name — and exited.
/// The parent-typed case failed the same lookup for the opposite reason: `Base` really has no
/// `__toString`, but the value is a `Child` that does, and PHP calls it.
///
/// Values are `php -n` 8.5.6 verbatim: `xL!|yL!|L!|L!|L!|L!|Z|pL!|xC!|C!|C!`.
#[test]
fn test_declared_object_type_and_subclass_reach_tostring_in_string_contexts() {
    let out = compile_and_run(
        r#"<?php
class Label { public function __toString(): string { return "L!"; } }
class Base { public $v = 1; }
class Child extends Base { public function __toString(): string { return "C!"; } }

function asObject(): object { return new Label(); }
function takeObject(object $o): string { return "p" . $o; }
function asBase(): Base { return new Child(); }

$o = asObject();
echo "x" . $o, "|", "y$o", "|", (string) $o, "|", strval($o), "|", sprintf('%s', $o), "|";
echo $o;
echo "|", str_replace("L!", "Z", $o), "|", takeObject(new Label()), "|";
$b = asBase();
echo "x" . $b, "|", (string) $b, "|";
echo $b;
"#,
    );
    assert_eq!(out, "xL!|yL!|L!|L!|L!|L!|Z|pL!|xC!|C!|C!");
}

/// Verifies the conversion failure NAMES the runtime class even when the static type is `object`,
/// and that output written before it survives.
///
/// The `object`-typed arm used to print an EMPTY class name, and the boxed-Mixed arm printed no
/// class at all (`Fatal error: Object could not be converted to string`), which is what a Symfony
/// `--web` request died with. Both now resolve the name from the object itself.
#[test]
fn test_declared_object_conversion_error_names_the_runtime_class() {
    let err = compile_and_run_expect_failure(
        r#"<?php
class Plain { public $v = 1; }
function asObject(): object { return new Plain(); }
echo "before\n";
echo "x" . asObject();
"#,
    );
    assert!(
        err.contains("Object of class Plain could not be converted to string"),
        "{err}"
    );
}

/// Verifies `__get` is invoked for undefined property reads, returning the intercepted name.
#[test]
fn test_magic_get_handles_missing_property_reads() {
    let out = compile_and_run(
        r#"<?php
class Bag {
    public function __get($name) {
        return "[" . $name . "]";
    }
}
$b = new Bag();
echo $b->title . "|" . $b->slug;
"#,
    );
    assert_eq!(out, "[title]|[slug]");
}

/// Verifies the type checker merges `__get` return types across top-level branches so that
/// concatenating two successive calls with different internal-state return types works correctly.
#[test]
fn test_magic_get_merges_return_types_across_top_level_branches() {
    let out = compile_and_run(
        r#"<?php
class Bag {
    public $flip = false;
    public function __get($name) {
        if ($this->flip) {
            return "[" . $name . "]";
        }
        $this->flip = true;
        return 123;
    }
}
$b = new Bag();
echo $b->id . "|" . $b->slug;
"#,
    );
    assert_eq!(out, "123|[slug]");
}

/// Verifies `__set` is invoked for undefined property writes, capturing the name and value.
#[test]
fn test_magic_set_handles_missing_property_writes() {
    let out = compile_and_run(
        r#"<?php
class Recorder {
    public $log = "";
    public function __set($name, $value) {
        $this->log = $this->log . $name . "=" . $value . ";";
    }
}
$r = new Recorder();
$r->count = 42;
$r->label = "ok";
echo $r->log;
"#,
    );
    assert_eq!(out, "count=42;label=ok;");
}

/// Verifies `__get` and `__set` interact correctly: a write via `__set` is readable via `__get`.
#[test]
fn test_magic_get_and_set_can_work_together() {
    let out = compile_and_run(
        r#"<?php
class Meta {
    public $last = "";
    public function __set($name, $value) { $this->last = $name . ":" . $value; }
    public function __get($name) { return $this->last . "|" . $name; }
}
$m = new Meta();
$m->answer = 99;
echo $m->answer;
"#,
    );
    assert_eq!(out, "answer:99|answer");
}

/// Verifies `__isset` is invoked for undefined property probes and its result is coerced to bool.
#[test]
fn test_magic_isset_handles_missing_property_probes() {
    let out = compile_and_run(
        r#"<?php
class Probe {
    public function __isset($name) {
        echo "check:" . $name . ";";
        if ($name === "enabled") {
            return "yes";
        }
        return "";
    }
}
$p = new Probe();
echo isset($p->enabled) ? "Y" : "N";
echo ":";
echo isset($p->disabled) ? "Y" : "N";
"#,
    );
    assert_eq!(out, "check:enabled;Y:check:disabled;N");
}

/// Verifies `isset()` does not read an undefined property through `__get`.
#[test]
fn test_magic_isset_missing_property_does_not_call_magic_get() {
    let out = compile_and_run(
        r#"<?php
class Probe {
    public function __get($name) {
        echo "get:" . $name . ";";
        return 1;
    }
}
$p = new Probe();
echo isset($p->missing) ? "Y" : "N";
"#,
    );
    assert_eq!(out, "N");
}

/// Verifies `__isset` is invoked for inaccessible property probes from outside the class.
#[test]
fn test_magic_isset_handles_inaccessible_property_probes() {
    let out = compile_and_run(
        r#"<?php
class Secret {
    private $token = 1;
    public function __isset($name) {
        echo "magic:" . $name . ";";
        return true;
    }
}
$s = new Secret();
echo isset($s->token) ? "Y" : "N";
"#,
    );
    assert_eq!(out, "magic:token;Y");
}

/// Verifies `__unset` is invoked for undefined property unsets.
#[test]
fn test_magic_unset_handles_missing_property_targets() {
    let out = compile_and_run(
        r#"<?php
class Probe {
    public function __unset($name) {
        echo "unset:" . $name . ";";
    }
}
$p = new Probe();
unset($p->missing);
echo "done";
"#,
    );
    assert_eq!(out, "unset:missing;done");
}

/// Verifies `unset()` does not read an undefined property through `__get`.
#[test]
fn test_magic_unset_missing_property_does_not_call_magic_get() {
    let out = compile_and_run(
        r#"<?php
class Probe {
    public function __get($name) {
        echo "get:" . $name . ";";
        return 1;
    }
}
$p = new Probe();
unset($p->missing);
echo "done";
"#,
    );
    assert_eq!(out, "done");
}

/// Verifies `__unset` is invoked for inaccessible property unsets from outside the class.
#[test]
fn test_magic_unset_handles_inaccessible_property_targets() {
    let out = compile_and_run(
        r#"<?php
class Secret {
    private $token = 1;
    public function __unset($name) {
        echo "magic:" . $name . ";";
    }
}
$s = new Secret();
unset($s->token);
echo "done";
"#,
    );
    assert_eq!(out, "magic:token;done");
}

/// Verifies unsetting an undefined property without `__unset` is a no-op.
#[test]
fn test_magic_unset_missing_property_without_magic_is_noop() {
    let out = compile_and_run(
        r#"<?php
class Plain {}
$p = new Plain();
unset($p->missing);
echo "done";
"#,
    );
    assert_eq!(out, "done");
}

/// Verifies `__invoke` is called when an object is invoked as a function via a variable holding the object.
#[test]
fn test_magic_invoke_handles_variable_object_call() {
    let out = compile_and_run(
        r#"<?php
class CallableObj {
    public function __invoke($x) { return $x * 2; }
}
$obj = new CallableObj();
echo $obj(21);
"#,
    );
    assert_eq!(out, "42");
}

/// Verifies `__invoke` is called when an object is invoked as a function via a loaded expression (`new`).
#[test]
fn test_magic_invoke_handles_loaded_object_expr_call() {
    let out = compile_and_run(
        r#"<?php
class CallableObj {
    public function __invoke($x) { return $x * 2; }
}
echo (new CallableObj())(21);
"#,
    );
    assert_eq!(out, "42");
}

/// Verifies `__call` is invoked for undefined methods, receiving the method name and argument list.
#[test]
fn test_magic_call_handles_missing_method() {
    let out = compile_and_run(
        r#"<?php
class Proxy {
    public function __call($method, $args) {
        return "called:" . $method . ":" . implode(",", $args);
    }
}
$p = new Proxy();
echo $p->doSomething(1, 2, 3);
"#,
    );
    assert_eq!(out, "called:doSomething:1,2,3");
}

/// Verifies a DIRECT `$obj->__call($name, $args)` invocation reads object elements of the
/// argument array. The magic-dispatch path specializes `__call`'s array parameter from the
/// call site, but a direct call used to leave the `Array(Never)` placeholder in place, so
/// every element read lowered as `Never` and returned null.
#[test]
fn test_magic_call_direct_invocation_reads_object_argument() {
    let out = compile_and_run(
        r#"<?php
class Proxy {
    public function __call(string $method, array $args): string {
        return $method . ":" . get_class($args[0]) . ":" . $args[1];
    }
}
$payload = new stdClass();
echo (new Proxy())->__call("handle", [$payload, "tail"]);
"#,
    );
    assert_eq!(out, "handle:stdClass:tail");
}

/// Verifies `__callStatic` is invoked for undefined static methods, receiving the
/// method name and argument list.
#[test]
fn test_magic_callstatic_handles_missing_static_method() {
    let out = compile_and_run(
        r#"<?php
class Router {
    public static function __callStatic($name, $args) {
        return "static:" . $name . "(" . implode(",", $args) . ")";
    }
}
echo Router::get("/home", "x");
"#,
    );
    assert_eq!(out, "static:get(/home,x)");
}

/// Verifies a parent's `__callStatic` handles undefined static calls made through
/// a subclass, including `count($args)` over the forwarded argument list.
#[test]
fn test_magic_callstatic_inherited_by_subclass() {
    let out = compile_and_run(
        r#"<?php
abstract class Model {
    public static function __callStatic($method, $args) {
        return $method . "(" . count($args) . ")";
    }
}
class User extends Model {}
echo User::where("active", 1), "|", User::first();
"#,
    );
    assert_eq!(out, "where(2)|first(0)");
}

/// Verifies `__callStatic` does not intercept an existing static method.
#[test]
fn test_magic_callstatic_leaves_existing_static_method_direct() {
    let out = compile_and_run(
        r#"<?php
class StaticProxy {
    public static function present() {
        return "present";
    }

    public static function __callStatic($method, $args) {
        return "static:" . $method . ":" . implode(",", $args);
    }
}
echo StaticProxy::present();
echo ":";
echo StaticProxy::doSomething(1, 2, 3);
"#,
    );
    assert_eq!(out, "present:static:doSomething:1,2,3");
}

/// Verifies `isset($obj->prop)` on an undeclared property dispatches to `__isset`
/// and uses its boolean result for both present and absent names.
#[test]
fn test_magic_isset_handles_undeclared_property() {
    let out = compile_and_run(
        r#"<?php
class Bag {
    public function __isset($name) {
        return $name === "present";
    }
}
$b = new Bag();
echo isset($b->present) ? "yes" : "no";
echo "|";
echo isset($b->absent) ? "yes" : "no";
"#,
    );
    assert_eq!(out, "yes|no");
}

/// Verifies a real dynamic entry precedes `__isset()`: a stored value, including a stored
/// `null` and `false`, answers from the instance hash, while only a missing name reaches the
/// accessor. `__get` is never consulted by an `isset()` probe.
#[test]
fn test_magic_isset_prefers_a_real_dynamic_entry() {
    let out = compile_and_run(
        r#"<?php
#[AllowDynamicProperties]
class HashBag {
    public function __isset($name) { echo "isset:", $name, "|"; return $name === "virtual"; }
    public function __get($name) { echo "get:", $name, "|"; return "value"; }
}
$bag = new HashBag();
$bag->stored = 5;
$bag->storedNull = null;
$bag->storedFalse = false;
echo isset($bag->stored) ? "stored" : "missing", "|";
echo isset($bag->storedNull) ? "stored" : "missing", "|";
echo isset($bag->storedFalse) ? "stored" : "missing", "|";
echo isset($bag->virtual) ? "virtual" : "missing", "|";
echo isset($bag->absent) ? "virtual" : "missing", "\n";
"#,
    );
    assert_eq!(
        out,
        "stored|missing|stored|isset:virtual|virtual|isset:absent|missing\n"
    );
}

/// Verifies a stored dynamic entry still wins on a class with `__get()` but no `__isset()`:
/// `isset()`/`empty()` must probe the hash instead of answering absent before the plan runs,
/// and `__get()` is never called for a probe on such a class.
#[test]
fn test_hash_probe_precedes_absent_probe_on_a_get_only_class() {
    let out = compile_and_run(
        r#"<?php
#[AllowDynamicProperties]
class GetOnlyBag {
    public function __get($name) { echo "get:", $name, "|"; return 7; }
}
$bag = new GetOnlyBag();
$bag->saved = 3;
echo isset($bag->saved) ? "saved" : "missing", "|";
echo isset($bag->virtual) ? "saved" : "missing", "|";
echo empty($bag->saved) ? "empty" : "set", "|";
echo empty($bag->virtual) ? "empty" : "set", "\n";
"#,
    );
    assert_eq!(out, "saved|missing|set|empty\n");
}

/// Verifies the same dynamic-entry precedence through a by-reference `__isset()` result.
#[test]
fn test_magic_isset_prefers_a_real_dynamic_entry_over_a_reference_accessor() {
    let out = compile_and_run(
        r#"<?php
#[AllowDynamicProperties]
class ReferenceHashBag {
    public bool $answer = true;
    public function &__isset(string $name): bool { echo "isset:", $name, "|"; return $this->answer; }
}
$bag = new ReferenceHashBag();
$bag->stored = 1;
echo isset($bag->stored) ? "stored" : "missing", "|";
echo isset($bag->virtual) ? "virtual" : "missing", "\n";
"#,
    );
    assert_eq!(out, "stored|isset:virtual|virtual\n");
}

/// Verifies `empty()` on a class with both `__get()` and `__isset()` probes a stored dynamic
/// entry before either accessor: a stored `0` is empty, a stored `5` is not, and only a missing
/// name runs `__isset` (then `__get` when present). A class without `__get()` still answers a
/// true `__isset` as an empty null value.
#[test]
fn test_empty_hash_probe_precedes_magic_accessors() {
    let out = compile_and_run(
        r#"<?php
#[AllowDynamicProperties]
class EmptyMagicBag {
    public function __isset($name) {
        echo "isset:", $name, "|";
        return $name === "virtual" || $name === "zeroVirtual";
    }
    public function __get($name) {
        echo "get:", $name, "|";
        return $name === "zeroVirtual" ? 0 : 7;
    }
}
$bag = new EmptyMagicBag();
$bag->saved = 0;
$bag->stored = 5;
echo empty($bag->saved) ? "empty" : "set", "|";
echo empty($bag->stored) ? "empty" : "set", "|";
echo empty($bag->virtual) ? "empty" : "set", "|";
echo empty($bag->zeroVirtual) ? "empty" : "set", "|";
echo empty($bag->{'saved'}) ? "empty" : "set", "|";
#[AllowDynamicProperties]
class EmptyIssetOnlyBag {
    public function __isset($name) { echo "only:", $name, "|"; return true; }
}
$only = new EmptyIssetOnlyBag();
$only->saved = 0;
echo empty($only->saved) ? "empty" : "set", "|";
echo empty($only->virtual) ? "empty" : "set", "\n";
"#,
    );
    assert_eq!(
        out,
        "empty|set|isset:virtual|get:virtual|set|isset:zeroVirtual|get:zeroVirtual|empty|empty|empty|only:virtual|empty\n"
    );
}

/// Verifies a stored dynamic entry wins over `__get` on plain reads and `??`, while a miss
/// still calls the accessor; a stored null remains null for a read and selects `??`'s default.
#[test]
fn test_hash_stored_entry_precedes_get_on_reads_and_coalesce() {
    let out = compile_and_run(
        r#"<?php
#[AllowDynamicProperties]
class ReadHashBag {
    public function __get($name) { echo "get:", $name, "|"; return 1; }
}
$bag = new ReadHashBag();
$bag->stored = 0;
var_dump($bag->stored);
var_dump($bag->stored ?? "default");
var_dump($bag->missing);
var_dump($bag->missing ?? "default");
"#,
    );
    assert_eq!(
        out,
        "int(0)\nint(0)\nget:missing|int(1)\nget:missing|int(1)\n"
    );
}

/// Verifies `empty()`/`isset()` answer a typed uninitialized slot even after the class has
/// reserved a dynamic-property hash.
#[test]
fn test_uninitialized_typed_property_probe_wins_over_dynamic_hash() {
    let out = compile_and_run(
        r#"<?php
class UninitializedWithHash { public int $value; }
$object = new UninitializedWithHash();
$object->dynamic = 1;
var_dump(empty($object->value), isset($object->value));
"#,
    );
    assert_eq!(out, "bool(true)\nbool(false)\n");
}

/// Verifies `unset($obj->prop)` on an undeclared property dispatches to `__unset`.
#[test]
fn test_magic_unset_handles_undeclared_property() {
    let out = compile_and_run(
        r#"<?php
class Bag {
    public function __unset($name) {
        echo "unset:" . $name;
    }
}
$b = new Bag();
unset($b->token);
"#,
    );
    assert_eq!(out, "unset:token");
}

/// Verifies `__get`/`__isset`/`__unset` cooperate over a scalar-backed virtual
/// property, mirroring PHP's interception of reads, existence checks, and removal.
#[test]
fn test_magic_isset_unset_get_virtual_property() {
    let out = compile_and_run(
        r#"<?php
class Session {
    private bool $tokenPresent = true;
    private string $tokenValue = "abc123";
    public function __get($k) { return $k === "token" ? $this->tokenValue : ""; }
    public function __isset($k) { return $k === "token" && $this->tokenPresent; }
    public function __unset($k) { if ($k === "token") { $this->tokenPresent = false; } }
}
$s = new Session();
echo isset($s->token) ? "has:" . $s->token : "none";
echo "|";
unset($s->token);
echo isset($s->token) ? "has:" . $s->token : "none";
"#,
    );
    assert_eq!(out, "has:abc123|none");
}

/// Verifies `empty($obj->prop)` on an overloaded (magic) property consults
/// `__isset` before `__get`, matching PHP. An unset virtual property is empty
/// without `__get` ever running; a set property reflects its value's emptiness
/// (including the `0` falsy case). Regression: `empty` previously evaluated
/// `__get` and checked only its truthiness, ignoring `__isset` entirely.
#[test]
fn test_empty_on_virtual_property_consults_isset() {
    let out = compile_and_run(
        r#"<?php
class Bag {
    public function __get($k) { return $k === "zero" ? 0 : 7; }
    public function __isset($k) { return $k !== "gone"; }
}
$b = new Bag();
var_dump(empty($b->seven));  // __isset true, __get 7 -> not empty
var_dump(empty($b->zero));   // __isset true, __get 0 -> empty
var_dump(empty($b->gone));   // __isset false -> empty, __get not called
"#,
    );
    assert_eq!(out, "bool(false)\nbool(true)\nbool(true)\n");
}

/// Verifies `isset()` and `empty()` evaluate to `bool` (not `int`), both on a
/// magic property and a plain variable, matching PHP's `var_dump` rendering.
#[test]
fn test_isset_empty_return_bool() {
    let out = compile_and_run(
        r#"<?php
class Bag {
    public function __get($k) { return 1; }
    public function __isset($k) { return $k === "set"; }
}
$b = new Bag();
$x = 5;
var_dump(isset($b->set));
var_dump(isset($b->nope));
var_dump(isset($x));
var_dump(empty($x));
"#,
    );
    assert_eq!(out, "bool(true)\nbool(false)\nbool(true)\nbool(false)\n");
}

/// Compiles and runs the checked-in `examples/magic-methods/main.php` fixture,
/// exercising every supported magic method end to end.
///
/// The expectation is the example's whole stdout, so editing the example without
/// editing this string fails here. The last four lines are the `__toString()`
/// contexts: `implode()` renders the object element through the same conversion
/// the interpolation, concatenation and `(string)` cast beside it use, which is
/// the shape the boxed-object cast fix restored. Verified byte-identical to host
/// PHP 8.5.10.
#[test]
fn test_example_magic_methods_compiles_and_runs() {
    let out = compile_and_run(include_str!("../../../examples/magic-methods/main.php"));
    assert_eq!(
        out,
        concat!(
            "@nahime\n",
            "[missing]\n",
            "role=admin;visits=3;\n",
            "nahime:active\n",
            "nahime:self\n",
            "missing displayName(short)\n",
            "active\n",
            "inactive\n",
            "static create(nahime)\n",
            "implode: plain, 42, @ada, 2.5, 1\n",
            "interp:  @ada\n",
            "concat:  @ada\n",
            "cast:    @ada\n",
        )
    );
}

// =============================================================================
// Non-class regression edge cases
// =============================================================================

/// Verifies `static::method()` resolves against the late-static class when only DESCENDANTS of the
/// calling class declare the method: a protected child-only static method is reachable from the
/// parent's scope, the lexical class that lacks it keeps `__callStatic`, `method_exists()` stays
/// false for it, and an instance without any fallback raises PHP's own undefined-method `Error`.
#[test]
fn test_static_call_reaches_protected_method_only_a_child_declares() {
    let out = compile_and_run(
        r#"<?php
abstract class Base {
    public static function run() { return static::hook() . "|" . static::name(); }
    public static function check() { return method_exists(static::class, 'hook') ? 'yes' : 'no'; }
    public static function withArgs($a, $b) { return static::combine($a, $b); }
    public static function __callStatic($m, $a) { return "callStatic:" . $m . count($a); }
    public static function name() { return "base"; }
}
class Child extends Base {
    protected static function hook() { return "child-hook"; }
    protected static function combine($a, $b) { return $a . "+" . $b . "@" . static::name(); }
    public static function name() { return "child"; }
}
class GrandChild extends Child {
    public static function name() { return "grand"; }
}
class Other extends Base {
}
echo Child::run(), "\n";
echo GrandChild::run(), "\n";
echo Other::run(), "\n";
echo Child::check(), " ", Other::check(), "\n";
echo Child::withArgs("x", "y"), "\n";
echo GrandChild::withArgs(1, 2), "\n";
echo Other::withArgs("p", "q"), "\n";

abstract class Plain {
    public static function go() { return static::missing(); }
}
class Impl extends Plain {
    protected static function missing() { return "impl"; }
}
class Empty_ extends Plain {}
echo Impl::go(), "\n";
try {
    echo Empty_::go(), "\n";
} catch (Error $e) {
    echo get_class($e), ": ", $e->getMessage(), "\n";
}
"#,
    );
    assert_eq!(
        out,
        "child-hook|child\nchild-hook|grand\ncallStatic:hook0|base\nyes no\nx+y@child\n1+2@grand\ncallStatic:combine2\nimpl\nError: Call to undefined method Empty_::missing()\n"
    );
}

/// `empty($o->p)` through `__isset`/`__get` releases the value `__get` returned once it has
/// been tested. A `mixed` return is boxed, and that box used to leak on every call.
#[test]
fn test_empty_through_magic_get_releases_the_read_value() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class M {
    public function __isset($n) { return true; }
    public function __get($n): mixed { return $n === 'a' ? str_repeat('x', 3) : 0; }
}
$m = new M();
$n = 0;
for ($i = 0; $i < 20; $i++) {
    if (empty($m->a)) { $n++; }
    if (empty($m->z)) { $n++; }
}
echo $n, "\n";
"#,
    );
    assert_eq!(out.stdout, "20\n", "stderr: {}", out.stderr);
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected clean heap, got: {}",
        out.stderr
    );
}

/// Which magic accessors each probe calls, measured on php 8.5: `isset()` and `empty()` on a
/// class with `__get` but no `__isset` report the name absent WITHOUT calling `__get`, while `??`
/// does call it; with `__isset`, every probe asks it first and only `??`/`empty()` go on to
/// `__get`. The ladder for a `mixed` receiver used to call `__get` for `isset()` and `empty()`,
/// and `??` on a known class skipped `__isset`.
#[test]
fn test_probes_call_the_magic_accessors_php_calls() {
    let out = compile_and_run(
        r#"<?php
class M { public function __get($n) { echo "get($n)\n"; return 1; } }
class N {
    public function __get($n) { echo "nget($n)\n"; return 0; }
    public function __isset($n) { echo "nisset($n)\n"; return true; }
}
$o = new M();
var_dump(isset($o->missing));
var_dump($o->missing ?? "dflt");
var_dump(empty($o->missing));
$n = new N();
var_dump(isset($n->missing));
var_dump($n->missing ?? "dflt");
var_dump(empty($n->missing));
$m = $argc > 0 ? new M() : 5;
var_dump(isset($m->missing));
var_dump($m->missing ?? "dflt");
var_dump(empty($m->missing));
$k = $argc > 0 ? new N() : 5;
var_dump(isset($k->missing));
var_dump($k->missing ?? "dflt");
var_dump(empty($k->missing));
"#,
    );
    assert_eq!(
        out,
        "bool(false)\nget(missing)\nint(1)\nbool(true)\n\
         nisset(missing)\nbool(true)\nnisset(missing)\nnget(missing)\nint(0)\nnisset(missing)\nnget(missing)\nbool(true)\n\
         bool(false)\nget(missing)\nint(1)\nbool(true)\n\
         nisset(missing)\nbool(true)\nnisset(missing)\nnget(missing)\nint(0)\nnisset(missing)\nnget(missing)\nbool(true)\n"
    );
}

/// Verifies `??` and a plain read of an undeclared name on a class with `__get` and no `__isset`
/// call `__get` and return its value, for a literal and a runtime name on a known class, whatever
/// scalar `__get` returns (the probe result used to keep a stale tag and read as null, or the
/// runtime name skipped `__get` and read as the null sentinel). Expected output is `php -n` 8.5.
#[test]
fn test_coalesce_and_runtime_name_read_call_get_without_isset_like_php() {
    let out = compile_and_run(
        r#"<?php
class M { public function __get($n) { echo "get($n)\n"; return 1; } }
class S { public function __get($n) { echo "get($n)\n"; return "s"; } }
class T { public function __get($n): int { echo "get($n)\n"; return 7; } }
class U { public function __get($n): mixed { echo "get($n)\n"; return 7; } }
$o = new M(); $x = $o->missing ?? "dflt"; var_dump($x);
$o = new S(); $x = $o->missing ?? "dflt"; var_dump($x);
$o = new T(); $x = $o->missing ?? "dflt"; var_dump($x);
$o = new U(); $x = $o->missing ?? "dflt"; var_dump($x);
$o = new U(); $n = 'zz'; $x = $o->$n ?? "dflt"; var_dump($x);
$o = new T(); $n = 'zz'; $x = $o->$n ?? "dflt"; var_dump($x);
$p = new M(); $n = 'missing';
var_dump($p->$n);
var_dump($p->$n ?? "dflt");
"#,
    );
    assert_eq!(
        out,
        concat!(
            "get(missing)\n",
            "int(1)\n",
            "get(missing)\n",
            "string(1) \"s\"\n",
            "get(missing)\n",
            "int(7)\n",
            "get(missing)\n",
            "int(7)\n",
            "get(zz)\n",
            "int(7)\n",
            "get(zz)\n",
            "int(7)\n",
            "get(missing)\n",
            "int(1)\n",
            "get(missing)\n",
            "int(1)\n",
        )
    );
}

/// A borrowed string parameter forwarded to a user function ahead of another argument is pinned
/// while that argument is evaluated. The pin used to be handed to the call as an owned operand,
/// and a callee returning `mixed` (a conservative return-alias summary) then never released it:
/// every `__get` relaying its `$name` leaked one string.
#[test]
fn test_forwarded_borrowed_string_before_another_argument_does_not_leak() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function relay(string $name, int $op): mixed { return strlen($name) + $op; }
class W {
    public function __get(string $name): mixed { return relay($name, 0); }
}
function cycle(int $n): int {
    $sum = 0;
    for ($i = 0; $i < $n; $i++) { $c = new W(); $sum += $c->label; }
    return $sum;
}
echo cycle(10), "\n";
"#,
    );
    assert_eq!(out.stdout, "50\n", "stderr: {}", out.stderr);
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected clean heap, got: {}",
        out.stderr
    );
}

/// Verifies `??` on an overloaded property evaluates its receiver once, before `__isset()` and
/// `__get()`, and releases it: `makeBag()->here ?? $d` calls `makeBag()` once, as PHP does.
#[test]
fn test_coalesce_magic_property_evaluates_its_receiver_once() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class Bag {
    public function __isset(string $name): bool { echo "isset;"; return $name === "here"; }
    public function __get(string $name): mixed { echo "get;"; return "v" . strlen($name); }
}
function makeBag(): Bag { echo "make;"; return new Bag(); }
echo makeBag()->here ?? "fallback", "\n";
echo makeBag()->gone ?? "fallback", "\n";
$bags = [new Bag()];
echo $bags[0]->here ?? "fallback", "\n";
"#,
    );
    assert_eq!(
        out.stdout,
        "make;isset;get;v4\nmake;isset;fallback\nisset;get;v4\n",
        "stderr: {}",
        out.stderr
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A `mixed` receiver reads through `__get` whatever its declared result: a `string`, `array` or
/// object result moves into the boxed answer with its owner. `isset()` on a class with `__isset`
/// but no `__get` takes `__isset`'s answer. Both used to fall through to the stdClass helper,
/// which warned "Undefined property" and answered null, or reported the name unset.
#[test]
fn test_mixed_receiver_reads_typed_get_results_and_get_less_isset() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class C { public function __get(string $k): string { return "hi-$k"; } }
class D {
    public function __isset(string $k): bool { return true; }
    public function __get(string $k): array { return [$k]; }
}
class E { public function __isset(string $k): bool { return $k === "x"; } }
class F { public function __get(string $k): C { return new C(); } }
function f(mixed $o) { return $o->cfg; }
function g(mixed $o) { return isset($o->x); }
function h(mixed $o) { return isset($o->y); }
var_dump(f(new C));
var_dump(f(new D));
var_dump(f(new F) instanceof C);
var_dump(g(new D), g(new E), h(new E), g(new C));
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        "string(6) \"hi-cfg\"\narray(1) {\n  [0]=>\n  string(3) \"cfg\"\n}\nbool(true)\n\
         bool(true)\nbool(true)\nbool(false)\nbool(false)\n"
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A method call on an UNKNOWN receiver (untyped parameter, array element, closure parameter)
/// reaches `__call()` when the object's class has it but not the method.
///
/// The class-id dispatch ladder behind such a call listed only the classes that declare the
/// method, so `fn ($carry, $e) => $e->getLength()` over Termwind elements died with "Call to
/// undefined method" instead of Element::__call() forwarding to its styles. Argument side effects
/// happen once and in order; an object without `__call()` still gets php's own error.
/// Expected output is real php 8.5 output.
#[test]
fn test_unknown_receiver_method_call_falls_back_to_magic_call() {
    let out = compile_and_run(
        r#"<?php
class A { public function __call($n, $a) { return "magic:$n(" . implode(",", $a) . ")"; } }
class B { public function foo($x = 0) { return "foo$x"; } }
class C extends A { public function bar() { return "bar"; } }
class D { }
function f($o, $x) { return $o->foo($x); }
function g($o) { return $o->bar(); }
echo f(new B, 5), "|", f(new A, 6), "|", f(new C, 7), "|", g(new C), "|", g(new A), "\n";
$items = [new A, new B, new C];
echo implode(",", array_map(fn ($e) => $e->foo(1), $items)), "\n";
echo array_reduce($items, fn ($carry, $e) => $carry . $e->foo(2), ''), "\n";
$n = 0;
function h($o, &$n) { return $o->foo(++$n, ++$n); }
echo h(new A, $n), " n=$n\n";
try { f(new D, 1); } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { f(null, 1); } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
"#,
    );
    assert_eq!(
        out,
        "foo5|magic:foo(6)|magic:foo(7)|bar|magic:bar()\n\
magic:foo(1),foo1,magic:foo(1)\n\
magic:foo(2)foo2magic:foo(2)\n\
magic:foo(1,2) n=2\n\
Error: Call to undefined method D::foo()\n\
Error: Call to a member function foo() on null\n"
    );
}

/// The `__call()` fallback helper is declared when the only `__call()` lives in an enum or in a
/// class declared inside a `try`; the declaration scan used to see top-level and
/// namespace/`if` classes only, so the call on an unknown receiver died with "undefined method".
/// Expected output is real php 8.5 output.
#[test]
fn test_magic_call_fallback_for_enum_and_try_declared_class() {
    let out = compile_and_run(
        r#"<?php
enum Unit { case A; public function __call($n, $a) { return $n; } }
function f($x) { return $x->label(); }
try { class Loc { public function __call($n, $a) { return "loc:$n"; } } } finally { }
echo f(Unit::A), "|", f(new Loc);
"#,
    );
    assert_eq!(out, "label|loc:label");
}

/// Nested calls on an UNKNOWN receiver evaluate each argument once, in order, whichever of the
/// plain method or `__call()` answers -- including a `void` call's null and a mixed argument list.
///
/// The `__call()` fallback spells the arguments in both of its branches; they are now evaluated
/// once into shared temporaries, so a chain no longer lowers its innermost argument 2^n times.
/// Expected output is real php 8.5 output.
#[test]
fn test_unknown_receiver_nested_calls_evaluate_arguments_once() {
    let out = compile_and_run(
        r#"<?php
class M { public function __call($n, $a) { echo "[$n:", count($a), "]"; return implode("+", array_map(fn ($v) => gettype($v) . ":" . $v, $a)); } }
class R { public function wrap($x) { echo "[wrap]"; return "R($x)"; } }
function v(): void { echo "[v]"; }
function s($t) { echo "[s$t]"; return $t; }
function pick($i) { return $i % 2 ? new M : new R; }
for ($i = 0; $i < 2; $i++) {
    $o = pick($i);
    echo $o->wrap($o->wrap($o->wrap(s("a")))), "\n";
    echo $o->wrap(v()), "\n";
    echo $o->wrap(s("x") . s("y"), 3), "\n";
}
"#,
    );
    assert_eq!(
        out,
        "[sa][wrap][wrap][wrap]R(R(R(a)))\n\
[v][wrap]R()\n\
[sx][sy][wrap]R(xy)\n\
[sa][wrap:1][wrap:1][wrap:1]string:string:string:a\n\
[v][wrap:1]NULL:\n\
[sx][sy][wrap:2]string:xy+integer:3\n"
    );
}

/// A property read through an UNKNOWN receiver reaches `__get()` and keeps php's access rules.
///
/// The class-id ladder behind `$untyped->name` listed only classes that declare the property, so a
/// class with `__get()` and no such slot fell into the miss arm and warned `Undefined property`.
/// `??` consults `__isset()` first when the class declares one and `__get()` otherwise, `isset()`
/// never calls `__get()`, and a protected slot read from outside the class still raises php's
/// catchable `Error`. The loop is scaled so a per-read leak cannot hide behind live-at-exit values.
/// Expected output is real php 8.5 output.
#[test]
fn test_unknown_receiver_property_read_reaches_magic_get() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class Plain { public $name = 'plain'; protected $secret = 's1'; }
class Plain2 { public $name = 'plain2'; }
class Magic { public function __get($n) { return "magic:$n"; } }
class SubMagic extends Magic {}
class Gated {
    public function __isset($n) { return $n === 'yes'; }
    public function __get($n) { return "gated:$n"; }
}
class Hidden {
    private $name = 'hidden';
    public function __get($n) { return "hidden-magic:$n"; }
    public function own($o) { return $o->name; }
}
function nameOf($o) { return $o->name; }
function nameOrDefault($o) { return $o->name ?? 'none'; }
function hasName($o) { return isset($o->name) ? 'y' : 'n'; }
function yesOrDefault($o) { return $o->yes ?? 'none'; }
function secretOf($o) {
    try { return $o->secret; } catch (Error $e) { return get_class($e) . ':' . $e->getMessage(); }
}
$objects = [new Plain, new Plain2, new Magic, new SubMagic, new Gated, new Hidden];
for ($i = 0; $i < 25; $i++) {
    $out = [];
    foreach ($objects as $o) {
        $out[] = nameOf($o) . '/' . nameOrDefault($o) . '/' . hasName($o) . '/' . yesOrDefault($o);
    }
    $out[] = secretOf(new Plain);
    $out[] = (new Hidden)->own(new Hidden);
}
echo implode("\n", $out), "\n";
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        "plain/plain/y/none\n\
plain2/plain2/y/none\n\
magic:name/magic:name/n/magic:yes\n\
magic:name/magic:name/n/magic:yes\n\
gated:name/none/n/gated:yes\n\
hidden-magic:name/hidden-magic:name/n/hidden-magic:yes\n\
Error:Cannot access protected property Plain::$secret\n\
hidden\n"
    );
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "{}",
        out.stderr
    );
}

/// Verifies `??` checks a stored dynamic hash entry before `__isset()`, so a saved `0` answers
/// from storage while a missing name still consults the accessor and falls back.
#[test]
fn test_coalesce_prefers_a_stored_dynamic_entry_over_isset() {
    let out = compile_and_run(
        r#"<?php
#[AllowDynamicProperties]
class CoalesceHashBag {
    public function __isset($n) { echo "isset(" . $n . ")|"; return false; }
    public function __get($n) { echo "get(" . $n . ")|"; return 1; }
}
$bag = new CoalesceHashBag;
$bag->saved = 0;
var_dump($bag->saved ?? 9);
var_dump($bag->missing ?? 9);
"#,
    );
    assert_eq!(out, "int(0)\nisset(missing)|int(9)\n");
}

/// Verifies `isset()`/`empty()` convert an unannotated `__isset()` return value with PHP
/// truthiness, including the string `"0"`, empty strings, and empty arrays, and release the
/// boxed accessor result.
#[test]
fn test_magic_isset_result_uses_php_truthiness_and_releases_it() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class TruthyIssetBag {
    public function __isset($name) {
        return match ($name) {
            "zero" => "0",
            "emptyString" => "",
            "emptyArray" => [],
            "fullArray" => [1],
            default => 5,
        };
    }
    public function __get($name) { return "value"; }
}
$bag = new TruthyIssetBag;
var_dump(isset($bag->zero), isset($bag->emptyString), isset($bag->emptyArray), isset($bag->fullArray), isset($bag->int));
var_dump(empty($bag->zero), empty($bag->emptyString), empty($bag->emptyArray), empty($bag->fullArray));
var_dump($bag->zero ?? "d", $bag->emptyArray ?? "d", $bag->fullArray ?? "d");
"#,
    );
    assert_eq!(
        out.stdout,
        "bool(false)\nbool(false)\nbool(false)\nbool(true)\nbool(true)\n\
         bool(true)\nbool(true)\nbool(true)\nbool(false)\n\
         string(1) \"d\"\nstring(1) \"d\"\nstring(5) \"value\"\n",
        "{}",
        out.stderr
    );
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected clean heap, got: {}",
        out.stderr
    );
}

/// Verifies a read of a declared property after `unset()` is answered by `__get`, for an untyped as
/// well as a typed property and through arithmetic on the result, while a class without `__get`
/// reports the property absent. Expected output is `php -n` 8.5.
#[test]
fn test_read_of_unset_declared_property_calls_get_like_php() {
    let out = compile_and_run(
        r#"<?php
class M { public $pub = 2; public $keep = 3;
  function __get($n) { echo "get($n)\n"; return 10; } }
class N { public $pub = 2; }
$m = new M; unset($m->pub);
var_dump($m->pub);
var_dump($m->keep);
$x = $m->pub + 1; var_dump($x);
$n = new N; unset($n->pub);
var_dump(isset($n->pub));
class T { public int $t = 1; function __get($n) { echo "get($n)\n"; return 5; } }
$t = new T; unset($t->t); var_dump($t->t);
"#,
    );
    assert_eq!(
        out,
        concat!(
            "get(pub)\n",
            "int(10)\n",
            "int(3)\n",
            "get(pub)\n",
            "int(11)\n",
            "bool(false)\n",
            "get(t)\n",
            "int(5)\n",
        )
    );
}


/// Verifies a write (`=`, `++`, `+=`, and as an expression) to an untyped declared property after
/// `unset()` is answered by `__set` (reads by `__get`), while a never-unset property stores directly.
/// Expected output is `php -n` 8.5.
#[test]
fn test_write_to_unset_declared_property_calls_set_like_php() {
    let out = compile_and_run(
        r#"<?php
class M { public $pub = 2; public $keep = 3; private $d = [];
  function __get($n) { echo "get($n)\n"; return $this->d[$n] ?? 10; }
  function __set($n, $v) { echo "set($n=", var_export($v, true), ")\n"; $this->d[$n] = $v; } }
$m = new M;
$m->pub = 1;
var_dump($m->pub);
unset($m->pub);
$m->pub = 5;
var_dump($m->pub);
$m->pub++;
$m->pub += 2;
$m->keep = 9; var_dump($m->keep);
$m->pub = 7; var_dump($m->pub);
$y = new M; unset($y->pub); $r = ($y->pub = 8); var_dump($r);
"#,
    );
    assert_eq!(
        out,
        concat!(
            "int(1)\n",
            "set(pub=5)\n",
            "get(pub)\n",
            "int(5)\n",
            "get(pub)\n",
            "set(pub=6)\n",
            "get(pub)\n",
            "set(pub=8)\n",
            "int(9)\n",
            "set(pub=7)\n",
            "get(pub)\n",
            "int(7)\n",
            "set(pub=8)\n",
            "int(8)\n",
        )
    );
}


/// Verifies a TYPED property emptied by `unset()` is answered by `__get`/`__set`/`__isset` for a read,
/// a write, `++`, `+=` and `isset()`, while a typed property nothing initialized yet keeps php's
/// "must not be accessed before initialization" Error and takes its first write ordinarily.
/// Expected output is `php -n` 8.5.
#[test]
fn test_write_read_and_isset_of_unset_typed_property_call_magic_like_php() {
    let out = compile_and_run(
        r#"<?php
class T {
  public int $a = 1; public ?string $s = "x"; public int $n; public array $arr = [1];
  private array $d = [];
  function __construct() { $this->n = 5; }
  function __get($k) { echo "get($k)\n"; return $k === "s" ? "q" : ($this->d[$k] ?? 7); }
  function __set($k, $v) { echo "set($k=", var_export($v, true), ")\n"; $this->d[$k] = $v; }
  function __isset($k) { echo "isset($k)\n"; return isset($this->d[$k]); }
}
$t = new T;
var_dump($t->a, $t->n);
$t->a = 2; var_dump($t->a);          // initialized: ordinary store
unset($t->a);
var_dump($t->a);                      // __get
$t->a = 9;                            // __set
var_dump($t->a);                      // __get again (still unset)
$t->a++;                              // get + set
$t->a += 3;                           // get + set
var_dump(isset($t->a));               // __isset
unset($t->s); var_dump($t->s); $t->s = "y"; var_dump($t->s);
// a never-initialized typed property: ordinary Error / first write
class U { public int $v; function __get($k) { echo "U::get\n"; return 1; } function __set($k, $x) { echo "U::set\n"; } }
$u = new U;
try { var_dump($u->v); } catch (\Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
$u->v = 4; var_dump($u->v);
unset($u->v); var_dump($u->v); $u->v = 6;
$w = new U; unset($w->v);  var_dump($w->v);
"#,
    );
    assert_eq!(
        out,
        concat!(
            "int(1)\n",
            "int(5)\n",
            "int(2)\n",
            "get(a)\n",
            "int(7)\n",
            "set(a=9)\n",
            "get(a)\n",
            "int(9)\n",
            "get(a)\n",
            "set(a=10)\n",
            "get(a)\n",
            "set(a=13)\n",
            "isset(a)\n",
            "bool(true)\n",
            "get(s)\n",
            "string(1) \"q\"\n",
            "set(s='y')\n",
            "get(s)\n",
            "string(1) \"q\"\n",
            "Error: Typed property U::$v must not be accessed before initialization\n",
            "int(4)\n",
            "U::get\n",
            "int(1)\n",
            "U::set\n",
            "U::get\n",
            "int(1)\n",
        )
    );
}


/// Verifies a RUNTIME-named write (`$o->$n = v`, `++`, `+=`) to a property `unset()` emptied, typed or
/// untyped, goes to `__set`, while a property that was never unset stores directly.
/// Expected output is `php -n` 8.5.
#[test]
fn test_runtime_named_write_to_unset_property_calls_set_like_php() {
    let out = compile_and_run(
        r#"<?php
class M { public $pub = 2; public int $ti = 3; public $keep = 4; private $d = [];
  function __get($n) { echo "get($n)\n"; return $this->d[$n] ?? 10; }
  function __set($n, $v) { echo "set($n=", var_export($v, true), ")\n"; $this->d[$n] = $v; } }
$m = new M;
$n = 'pub'; $k = 'ti'; $q = 'keep';
$m->$n = 5; var_dump($m->pub);          // initialized: ordinary store
unset($m->pub, $m->ti);
$m->$n = 6; var_dump($m->$n);
$m->$n++; $m->$n += 2;
$m->$k = 8; var_dump($m->$k);
$m->$k++; $m->$k += 1;
$m->$q = 9; var_dump($m->keep);
"#,
    );
    assert_eq!(
        out,
        concat!(
            "int(5)\n",
            "set(pub=6)\n",
            "get(pub)\n",
            "int(6)\n",
            "get(pub)\n",
            "set(pub=7)\n",
            "get(pub)\n",
            "set(pub=9)\n",
            "set(ti=8)\n",
            "get(ti)\n",
            "int(8)\n",
            "get(ti)\n",
            "set(ti=9)\n",
            "get(ti)\n",
            "set(ti=10)\n",
            "int(9)\n",
        )
    );
}

/// Verifies the value `__get` returns for an `unset()` typed property is bound to the property's type
/// like php: coerced when the declaration allows it, a `TypeError` naming the property otherwise.
/// Expected output is `php -n` 8.5.
#[test]
fn test_get_result_for_unset_typed_property_is_coerced_like_php() {
    let out = compile_and_run(
        r#"<?php
class A { public ?string $s; public int $i; public ?float $f; public bool $b;
  function __construct() { unset($this->s, $this->i, $this->f, $this->b); }
  function __get($n) { return match($n) { "s" => 7, "i" => "12", "f" => "3", "b" => 1 }; } }
$a = new A;
var_dump($a->s, $a->i, $a->f, $a->b);
class B { public int $i; function __construct() { unset($this->i); } function __get($n) { return "abc"; } }
try { var_dump((new B)->i); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#,
    );
    assert_eq!(
        out,
        concat!(
            "string(1) \"7\"\n",
            "int(12)\n",
            "float(3)\n",
            "bool(true)\n",
            "Value of type string returned from B::__get() must be compatible with unset property B::$i of type int\n",
        )
    );
}

/// Verifies a stored dynamic property keeps its assigned type even when the class declares a
/// typed `__get()`: only a missing entry answers the accessor, and its declared return type is
/// never applied to the stored value.
#[test]
fn test_dynamic_property_read_bypasses_typed_magic_get_return() {
    let out = compile_and_run(
        r#"<?php
#[AllowDynamicProperties]
class DynMagicBag {
    public function __get($name): int { echo "get:$name|"; return 7; }
}
$bag = new DynMagicBag();
$bag->saved = "text";
var_dump($bag->saved);
$bag->count = 42;
var_dump($bag->count);
var_dump($bag->missing);
"#,
    );
    assert_eq!(out, "string(4) \"text\"\nint(42)\nget:missing|int(7)\n");
}

/// Verifies a runtime-name read probes the receiver's dynamic-property hash before the
/// accessor fallback: a name that only a used subclass declares still enters the candidate
/// ladder, and the base class's stored entry must win over the deferred `__get`.
#[test]
fn test_runtime_name_read_probes_dynamic_storage_before_magic_fallback() {
    let out = compile_and_run(
        r#"<?php
#[AllowDynamicProperties]
class RuntimeDynBag {
    public function __get($name) { return "magic:$name"; }
}
class RuntimeDynBagChild extends RuntimeDynBag {
    public string $saved = "declared";
}
$bag = new RuntimeDynBag();
$bag->saved = 'text';
$bag->other = 42;
$name = 'saved';
var_dump($bag->{$name});
$name = 'other';
var_dump($bag->{$name});
$child = new RuntimeDynBagChild();
$name = 'saved';
var_dump($child->{$name});
"#,
    );
    assert_eq!(out, "string(4) \"text\"\nint(42)\nstring(8) \"declared\"\n");
}

/// A runtime property name still stores into a declared public slot before `__set` runs.
#[test]
fn test_dynamic_property_name_prefers_declared_public_slot_over_magic_set() {
    let out = compile_and_run(
        r#"<?php
class MagicPublicSlot {
    public $x = 1;
    public $log = [];
    public function __set($name, $value) {
        $this->log[] = $name;
    }
}
$object = new MagicPublicSlot();
$name = 'x';
$object->$name = 42;
var_dump($object->x, $object->log);
"#,
    );
    assert_eq!(out, "int(42)\narray(0) {\n}\n");
}

/// Verifies the lazy-initialization idiom (a constructor `unset()`s a typed property that `__get`/`__set`
/// fill) works for a receiver typed as the base class but built as a subclass with more properties, in a
/// program whose dynamic-name writes make every class hash name-addressable: the guarded `__set` call must
/// find the instance's own dynamic-property hash from its class, not from the static class's property count.
/// Expected output is `php -n` 8.5.
#[test]
fn test_lazy_unset_typed_property_through_base_class_receiver_with_subclass_layout() {
    let out = compile_and_run(
        r#"<?php
abstract class Base {
    public mixed $payload;
    public ?array $groups = null;
    public function __construct(?array $groups = null, mixed $payload = null) {
        unset($this->groups);
        if (null !== $groups) { $this->groups = $groups; }
        $this->payload = $payload;
    }
    public function __set(string $o, mixed $v): void { echo "set($o)\n"; if ('groups' === $o) { $this->groups = (array) $v; } }
    public function __get(string $o): mixed { echo "get($o)\n"; if ('groups' === $o) { $this->groups = ['Default']; return $this->groups; } return null; }
    public function __isset(string $o): bool { echo "isset($o)\n"; return 'groups' === $o; }
    public function add(string $g): void {
        if (null === $this->groups && \array_key_exists('groups', (array) $this)) { echo "null\n"; }
        if (\in_array('Default', $this->groups) && !\in_array($g, $this->groups, true)) { $this->groups[] = $g; }
    }
}
class Child extends Base {
    public int $first = 4660;
    public string $message = 'm';
    public bool $flag = false;
    public $extra;
    public function __construct(?string $message = null, ?array $groups = null) {
        parent::__construct($groups);
        $this->message = $message ?? $this->message;
    }
}
// Dynamic-name accesses make every class's property hash name-addressable, like a hydrator does.
function hydrate(object $obj, array $props): void { $h = \Closure::bind(static function ($properties, $object) {
    foreach ($properties as $name => $value) {
        if (null === $value && 'message' === $name) { unset($object->$name); continue; }
        $object->$name = $value;
    }
}, null, get_class($obj)); $h($props, $obj); }
$a = new Child();
$a->add('X');
echo json_encode($a->groups), "\n";
$b = new Child('hi', ['G']);
$b->add('X');
echo json_encode($b->groups), "\n";
$c = new Child();
hydrate($c, ['flag' => true]);
echo json_encode($c->groups), json_encode($c->flag), "\n";
$d = clone new Child();
$d->add('Y');
echo json_encode($d->groups), "\n";
function read($o) { return $o->groups; }
echo json_encode(read(new Child())), "\n";
"#,
    );
    assert_eq!(
        out,
        concat!(
            "get(groups)\n",
            "set(groups)\n",
            "[\"Default\",\"X\"]\n",
            "set(groups)\n",
            "[\"G\"]\n",
            "get(groups)\n",
            "set(groups)\n",
            "[\"Default\"]true\n",
            "get(groups)\n",
            "set(groups)\n",
            "[\"Default\",\"Y\"]\n",
            "get(groups)\n",
            "set(groups)\n",
            "[\"Default\"]\n",
        )
    );
}

/// A class whose typed property is reference-promoted (some function binds `&$o->groups`) and then
/// unset by the constructor, like Symfony's `Constraint::$groups` once a hydrator binds it.
const LAZY_UNSET_REFERENCE_PROPERTY_CLASS: &str = r#"<?php
class P {
    public ?array $groups = null;
    public function __construct() { unset($this->groups); }
    public function __get(string $o): mixed { echo "get($o)\n"; $this->groups = ['D']; return $this->groups; }
    public function __isset(string $o): bool { echo "isset($o)\n"; return false; }
    public function __set(string $o, mixed $v): void { echo "set($o)\n"; $this->groups = (array) $v; }
}
function bindRef(P $o) { $r = &$o->groups; $r[] = 'ref'; return $r; }
$w = new P(); $w->groups = ['w'];
echo json_encode(bindRef($w)), "\n";
"#;

#[test]
fn test_lazy_unset_reference_promoted_typed_property_read_goes_to_get() {
    let out = compile_and_run(&format!("{}{}", LAZY_UNSET_REFERENCE_PROPERTY_CLASS, r#"
$a = new P();
echo json_encode($a->groups), "\n";
echo json_encode($a->groups), "\n";
"#));
    assert_eq!(out, "set(groups)\n[\"w\",\"ref\"]\nget(groups)\nset(groups)\n[\"D\"]\n[\"D\"]\n");
}

#[test]
fn test_lazy_unset_reference_promoted_typed_property_isset_and_write() {
    let out = compile_and_run(&format!("{}{}", LAZY_UNSET_REFERENCE_PROPERTY_CLASS, r#"
$b = new P();
var_dump(isset($b->groups));
$c = new P();
$c->groups = ['c'];
echo json_encode($c->groups), "\n";
"#));
    assert_eq!(out, "set(groups)\n[\"w\",\"ref\"]\nisset(groups)\nbool(false)\nset(groups)\n[\"c\"]\n");
}

#[test]
fn test_lazy_unset_reference_promoted_typed_property_clone_and_absent_views() {
    let out = compile_and_run(&format!("{}{}", LAZY_UNSET_REFERENCE_PROPERTY_CLASS, r#"
$d = new P();
$e = clone $d;
echo json_encode($e->groups), "\n";
$f = new P();
var_dump((array) $f);
echo json_encode($f), "\n";
print_r(get_object_vars($f));
"#));
    assert_eq!(
        out,
        concat!(
            "set(groups)\n[\"w\",\"ref\"]\n",
            "get(groups)\nset(groups)\n[\"D\"]\n",
            "array(0) {\n}\n{}\nArray\n(\n)\n",
        )
    );
}

#[test]
fn test_lazy_unset_reference_promoted_typed_property_rebound_after_reassignment() {
    let out = compile_and_run(&format!("{}{}", LAZY_UNSET_REFERENCE_PROPERTY_CLASS, r#"
$g = new P();
$g->groups = ['again'];
echo json_encode(bindRef($g)), "\n";
"#));
    assert_eq!(out, "set(groups)\n[\"w\",\"ref\"]\nset(groups)\n[\"again\",\"ref\"]\n");
}
