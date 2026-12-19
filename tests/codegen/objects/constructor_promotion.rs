//! Purpose:
//! Integration or regression tests for end-to-end codegen coverage of object constructor property promotion, including constructor promoted properties, constructor promoted readonly property, and constructor promoted by ref property reads source updates.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Inline PHP fixtures are compiled to native binaries and assertions compare stdout or expected failures.

use super::*;

/// Tests basic constructor property promotion: promoted parameters become properties.
///
/// Fixture: `User` class with `public int $id` and `private string $name = "Ada"` promoted
/// parameters. Verifies that promoted properties are accessible as `$obj->prop` and that
/// default values are applied correctly.
#[test]
fn test_constructor_promoted_properties() {
    let out = compile_and_run(
        r#"<?php
class User {
    public function __construct(public int $id, private string $name = "Ada") {}
    public function name() { return $this->name; }
}
$u = new User(7);
echo $u->id;
echo ":";
echo $u->name();
"#,
    );
    assert_eq!(out, "7:Ada");
}

/// Tests constructor property promotion with the `readonly` modifier.
///
/// Fixture: `Token` class with `public readonly int $id`. Verifies that readonly promoted
/// properties are initialized at construction and accessible via the object.
#[test]
fn test_constructor_promoted_readonly_property() {
    let out = compile_and_run(
        r#"<?php
class Token {
    public function __construct(public readonly int $id) {}
    public function id() { return $this->id; }
}
$token = new Token(42);
echo $token->id();
"#,
    );
    assert_eq!(out, "42");
}

/// Tests that by-reference promoted properties reflect updates to the source variable.
///
/// Fixture: `Box` class with `public int &$value`. After constructing `new Box($value)`,
/// assigning `$value = 2` causes `$box->value` to read as `2` because the property aliases
/// the caller's variable.
#[test]
fn test_constructor_promoted_by_ref_property_reads_source_updates() {
    let out = compile_and_run(
        r#"<?php
class Box {
    public function __construct(public int &$value) {}
}
$value = 1;
$box = new Box($value);
$value = 2;
echo $box->value;
"#,
    );
    assert_eq!(out, "2");
}

/// Tests that writes to a by-reference promoted property propagate back to the source variable.
///
/// Fixture: `Box` class with `public int &$value`. After construction, assigning
/// `$box->value = 3` writes back through the reference so the original `$value` becomes `3`.
#[test]
fn test_constructor_promoted_by_ref_property_writes_to_source() {
    let out = compile_and_run(
        r#"<?php
class Box {
    public function __construct(public int &$value) {}
}
$value = 1;
$box = new Box($value);
$box->value = 3;
echo $value;
"#,
    );
    assert_eq!(out, "3");
}

/// Tests that by-reference promotion works for string-typed properties.
///
/// Fixture: `Box` class with `public string &$name`. Verifies the by-reference aliasing
/// mechanism is not limited to integers.
#[test]
fn test_constructor_promoted_by_ref_string_property_writes_to_source() {
    let out = compile_and_run(
        r#"<?php
class Box {
    public function __construct(public string &$name) {}
}
$name = "Ada";
$box = new Box($name);
$box->name = "Grace";
echo $name;
"#,
    );
    assert_eq!(out, "Grace");
}

/// Tests that a by-reference promoted property with a default value uses an internal
/// reference cell when constructed without an argument.
///
/// Fixture: `Box` class with `public int &$value = 1`. When called as `new Box()` with no
/// argument, the property binds to an internal default cell initialized to `1`.
#[test]
fn test_constructor_promoted_by_ref_property_uses_default_reference_cell() {
    let out = compile_and_run(
        r#"<?php
class Box {
    public function __construct(public int &$value = 1) {}
}
$box = new Box();
echo $box->value;
$box->value = 4;
echo ":";
echo $box->value;
"#,
    );
    assert_eq!(out, "1:4");
}

/// Tests that a by-reference promoted property with a default value still aliases an
/// explicit variable argument when one is provided.
///
/// Fixture: `Box` class with `public int &$value = 1`. When called as `new Box($value)`,
/// the property aliases `$value` rather than using the default cell, so mutations to
/// `$box->value` write back through the original variable.
#[test]
fn test_constructor_promoted_by_ref_property_with_default_still_links_variable_arg() {
    let out = compile_and_run(
        r#"<?php
class Box {
    public function __construct(public int &$value = 1) {}
}
$value = 5;
$box = new Box($value);
$box->value = 7;
echo $value;
$value = 9;
echo ":";
echo $box->value;
"#,
    );
    assert_eq!(out, "7:9");
}

/// Verifies that an interface-typed promoted property accepts a concrete implementing-class
/// default after schema construction, and that the default instance dispatches normally.
#[test]
fn test_interface_promoted_property_accepts_object_default() {
    let out = compile_and_run(
        r#"<?php
interface I {
    public function v(): string;
}
final class N implements I {
    public function v(): string { return "n"; }
}
final class C {
    public function __construct(public I $x = new N()) {}
    public function read(I $x = new N()): string { return $x->v(); }
}
function read_value(I $x = new N()): string { return $x->v(); }
$c = new C();
echo $c->x->v();
echo ":";
echo $c->read();
echo ":";
echo read_value();
"#,
    );
    assert_eq!(out, "n:n:n");
}

/// Verifies ReflectionParameter reports constructor-promoted parameters.
#[test]
fn test_reflection_parameter_is_promoted() {
    let out = compile_and_run(
        r#"<?php
class ReflectPromotedParamUser {
    public function __construct(public int $id, string $name = "Ada") {
        echo "C";
    }
    public function run(int $id) {}
}
class ReflectPromotedParamFactory {
    public function make(): ReflectPromotedParamUser {
        echo "F";
        return new ReflectPromotedParamUser(2);
    }
}
$ctor = new ReflectionMethod(ReflectPromotedParamUser::class, "__construct");
$params = $ctor->getParameters();
echo $params[0]->isPromoted() ? "I" : "i";
echo $params[1]->isPromoted() ? "N" : "n";
$direct = new ReflectionParameter([ReflectPromotedParamUser::class, "__construct"], "id");
echo $direct->isPromoted() ? "D" : "d";
$run = new ReflectionParameter([ReflectPromotedParamUser::class, "run"], "id");
echo $run->isPromoted() ? "R" : "r";
$inline = new ReflectionParameter([new ReflectPromotedParamUser(1), "run"], 0);
echo ":" . $inline->getName();
$factory = new ReflectPromotedParamFactory();
$fromReturn = new ReflectionParameter([$factory->make(), "run"], 0);
echo ":" . $fromReturn->getName();
"#,
    );
    assert_eq!(out, "InDrC:idFC:id");
}

/// A parent constructor called through lexical static dispatch must keep its
/// promoted default alive until the child releases it.
#[test]
fn test_parent_constructor_by_ref_promoted_default_outlives_the_call() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class Base {
    public function __construct(public int &$value = 1) {}
}
class Child extends Base {
    public function __construct() { parent::__construct(); }
}
$c = new Child();
echo $c->value;
$c->value = 7;
echo ":", $c->value;
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "1:7");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// `new $cls($var)` — a DYNAMIC constructor call with a runtime class string — reaches the
/// by-reference argument stager through the receiver-REGISTER materializer
/// (`objects::dynamic_mixed_candidates::emit_dynamic_new_mixed_constructor_call`) rather than
/// the direct-call one, so it is the second constructor path whose promoted property borrows
/// the argument's cell for the object's whole life. The property must READ the caller's value
/// after the constructor returns; a caller-stack cell would leave it pointing into a released
/// frame and read garbage.
///
/// The binding is bidirectional: writing the promoted property after construction must update
/// the original caller variable as well. This distinguishes a durable shared reference cell
/// from a copied value that merely happened to survive the constructor frame.
#[test]
fn test_dynamic_new_binds_a_by_ref_promoted_property_to_the_caller_variable() {
    let out = compile_and_run(
        r#"<?php
class Box {
    public function __construct(public int &$value = 1) {}
}
$eager = new Box();
$shared = 42;
$cls = "Box";
$dynamic = new $cls($shared);
echo $dynamic->value, ":", $shared, ":";
$dynamic->value = 7;
echo $shared, ":", $eager->value;
"#,
    );
    assert_eq!(out, "42:42:7:1");
}

/// Dynamic construction retains a property argument and fixed construction retains
/// the omitted default. Both cells must retire with their respective objects.
#[test]
fn test_dynamic_new_by_ref_promoted_property_from_a_property_source_outlives_the_call() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class Box {
    public function __construct(public int &$value = 1) {}
}
final class Holder { public int $n = 42; }
$eager = new Box();
$holder = new Holder();
$cls = "Box";
$dynamic = new $cls($holder->n);
echo $dynamic->value, ":", $holder->n, ":", $eager->value;
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "42:42:1");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A default survives return, separates on clone, and retires even on constructor unwind.
#[test]
fn test_promoted_typed_reference_default_owners() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class TypedDefault {
    public function __construct(public int &$value = 42) {}
}
class ThrowingDefault {
    public function __construct(public int &$value = 9) { throw new Exception("caught"); }
}
function makeDefault(): TypedDefault { return new TypedDefault(); }
function makeLocal(): TypedDefault {
    $local = 48;
    return new TypedDefault($local);
}
function exerciseDefaults(): void {
    $escaped = makeLocal();
    gc_collect_cycles();
    echo $escaped->value, "|";
    $original = makeDefault();
    $copy = clone $original;
    $original->value = 43;
    echo $original->value, ":", $copy->value, "|";
    $n = 7;
    $alias = new TypedDefault($n);
    $other = clone $alias;
    $other->value = 8;
    echo $n, ":", $alias->value, "|";
    try { new ThrowingDefault(); } catch (Exception $e) { echo $e->getMessage(); }
}
exerciseDefaults();
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "48|43:42|8:8|caught");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Replacing a singleton property's string must leave the clone's bytes intact.
#[test]
fn test_promoted_typed_reference_clone_string_storage() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class StringDefault {
    public function __construct(public string &$value = "hello") {}
}
function cloneStringDefault(): void {
    $original = new StringDefault();
    $original->value = "value" . strval(strlen("x"));
    $copy = clone $original;
    $original->value = "changed";
    echo $copy->value, ":", $original->value;
}
cloneStringDefault();
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "value1:changed");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies a readonly by-reference promoted property compiles and throws PHP's catchable
/// `Error` when the constructor binds the reference (#2458): a program that never builds the
/// object runs, and the constructor body does not run. Covers `readonly` on the parameter, a `readonly class`, a readonly
/// anonymous class and a trait constructor, whose message names the using class.
#[test]
fn test_constructor_promoted_readonly_by_ref_property_throws_at_binding() {
    let out = compile_and_run(
        r#"<?php
class Box {
    public function __construct(public int $a, public readonly int &$v) { echo "body\n"; }
}
readonly class RBox {
    public function __construct(public int $a, public int &$v) { echo "body\n"; }
}
trait T {
    public function __construct(public readonly int &$v) { echo "body\n"; }
}
class UsesT { use T; }
echo "declared\n";
$x = 1;
try { new Box(5, $x); } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { new RBox(5, $x); } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { new UsesT($x); } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try {
    new readonly class($x) { public function __construct(public int &$w) {} };
} catch (Error $e) { echo str_contains($e->getMessage(), "Cannot indirectly modify readonly property class@anonymous") ? "anon\n" : $e->getMessage(); }
echo $x, "\n";
"#,
    );
    assert_eq!(
        out,
        "declared\n\
         Error: Cannot indirectly modify readonly property Box::$v\n\
         Error: Cannot indirectly modify readonly property RBox::$v\n\
         Error: Cannot indirectly modify readonly property UsesT::$v\n\
         anon\n\
         1\n"
    );
}
