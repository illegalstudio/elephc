//! Purpose:
//! Regressions for readonly initialization permissions and overwrite diagnostics.
//!
//! Called from:
//! - The native object-oriented codegen suite.
//!
//! Key details:
//! - AOT, eval declarations, and native objects accessed by eval share PHP error precedence.
//! - Heap-debug checks cover normal initialization and catchable write failures.

use crate::support::compile_and_run_with_heap_debug;

/// Explicit public setters initialize through boxed object unions without an eager value read.
#[test]
fn test_readonly_fourth_review_union_public_coalesce() {
    verify(r#"<?php
class PublicBox { public public(set) readonly int $id; }
function box(bool $found): PublicBox|false { echo 'B'; if ($found) { return new PublicBox(); } return false; }
function fallback(): int { echo 'R'; return 9; }
$value = box($argc > 0);
$value->id ??= fallback();
$value->id ??= fallback();
echo $value->id, '|';
$missing = box($argc > 100);
try { $missing->id ??= fallback(); } catch (Error $error) { echo $error->getMessage(); }
echo '|'; box($argc > 0)->id ??= fallback();
"#, "BR9|BRAttempt to assign property \"id\" on false|BR");
}

/// Restricted union setters evaluate one fallback before rejecting initialization and stay unset.
#[test]
fn test_readonly_fourth_review_union_implicit_coalesce() {
    verify(r#"<?php
class Box { public readonly int $id; }
function box(bool $found): Box|false { echo 'B'; if ($found) { return new Box(); } return false; }
function fallback(): int { echo 'R'; return 9; }
$value = box($argc > 0);
try { $value->id ??= fallback(); } catch (Error $error) { echo $error->getMessage(), '|'; }
echo isset($value->id) ? 'set' : 'unset';
echo '|';
try { box($argc > 0)->id ??= fallback(); } catch (Error $error) { echo $error->getMessage(); }
"#, "BRCannot modify protected(set) readonly property Box::$id from global scope|unset|BRCannot modify protected(set) readonly property Box::$id from global scope");
}

/// Silent union probes do not bypass a virtual getter to inspect its uninitialized backing slot.
#[test]
fn test_readonly_fourth_review_union_hook_control() {
    verify(r#"<?php
class Hooked { public int $id { get { echo 'G'; return 7; } } }
function hooked(bool $found): Hooked|false { if ($found) { return new Hooked(); } return false; }
$hooked = hooked($argc > 0);
echo $hooked->id ?? 9;
$missing = hooked($argc > 100);
echo '|', $missing->id ?? 9, '|', hooked($argc > 0)->id ?? 9;
"#, "G7|9|G7");
}

/// False union receivers throw before readonly initialization or setter permission checks.
#[test]
fn test_readonly_oct9_false_receiver_error_precedence() {
    for setter in ["", "public(set)"] {
        let source = format!(r#"<?php
class Box {{ public {setter} readonly int $id; }}
function receiver(bool $found): Box|false {{ if ($found) {{ return new Box(); }} return false; }}
function value(): int {{ echo 'rhs|'; return 9; }}
$box = receiver($argc > 100);
try {{ $box->id = value(); echo 'bad'; }}
catch (Error $error) {{ echo $error->getMessage(); }}
"#);
        verify(&source, "rhs|Attempt to assign property \"id\" on false");
    }
}

/// Rejecting a non-object receiver retires a fresh refcounted RHS before the catch.
#[test]
fn test_readonly_oct9_false_receiver_rhs_ownership() {
    verify(r#"<?php
class Box { public public(set) readonly array $id; }
function receiver(bool $found): Box|false { if ($found) { return new Box(); } return false; }
function value(): array { echo 'rhs|'; return [str_repeat('x', 24)]; }
$box = receiver($argc > 100);
try { $box->id = value(); echo 'bad'; }
catch (Error $error) { echo $error->getMessage(); }
"#, "rhs|Attempt to assign property \"id\" on false");
}

/// Checks observable output and balanced heap ownership for one readonly fixture.
fn verify(source: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, expected, "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Legacy untyped readonly extensions retain constructor initialization and reject external writes.
#[test]
fn test_readonly_initialization_legacy_untyped_constructor() {
    verify(r#"<?php
class LegacyBox {
    public readonly $id;
    public function __construct($id) {
        $this->id = $id;
    }
}
readonly class LegacyReadonly {
    public $id;
    public function __construct($id) { $this->id = $id; }
}
$box = new LegacyBox(7);
$readonly = new LegacyReadonly(42);
echo $box->id, ':', $readonly->id, '|';
try { $box->id = 8; } catch (Error $error) { echo $error->getMessage(); }
"#, "7:42|Cannot modify readonly property LegacyBox::$id");
}

/// Boxed factory unions probe the object's state before rejecting an overwrite or allowing initialization.
#[test]
fn test_readonly_initialization_union_receiver_state() {
    verify(r#"<?php
class Box {
    public readonly int $id;
    public function __construct(int $id) { $this->id = $id; }
}
class PublicBox { public public(set) readonly int $id; }
function box(bool $found): Box|false { if ($found) { return new Box(7); } return false; }
function publicBox(bool $found): PublicBox|false { if ($found) { return new PublicBox(); } return false; }
$box = box($argc > 0);
try { $box->id = 8; } catch (Error $error) { echo $error->getMessage(), ':', $box->id, '|'; }
$public = publicBox($argc > 0);
$public->id = 9;
try { $public->id = 8; } catch (Error $error) { echo $error->getMessage(), ':', $public->id; }
"#, "Cannot modify readonly property Box::$id:7|Cannot modify readonly property PublicBox::$id:9");
}

/// An implicit setter rejects first global writes only after evaluating their RHS.
#[test]
fn test_readonly_initialization_global_direct_and_coalesce() {
    verify(r#"<?php
class Box { public readonly int $id; }
function replacement(): int { echo 'R'; return 2; }
$box = new Box();
try { $box->id = replacement(); } catch (Error $error) { echo $error->getMessage(), '|'; }
try { $box->id ??= replacement(); } catch (Error $error) { echo $error->getMessage(), '|'; }
echo isset($box->id) ? 'set' : 'empty';
"#, "RCannot modify protected(set) readonly property Box::$id from global scope|RCannot modify protected(set) readonly property Box::$id from global scope|empty");
}

/// Inherited protected setters permit child initialization once and name the declaring owner.
#[test]
fn test_readonly_initialization_child_constructor_once() {
    verify(r#"<?php
class Base { public readonly int $id; }
class Child extends Base {
    public function __construct() {
        $this->id = 7;
        try { $this->id = 8; } catch (Error $error) { echo $error->getMessage(), ':'; }
    }
}
$box = new Child();
echo $box->id, '|';
try { $box->id = 9; } catch (Error $error) { echo $error->getMessage(), ':', $box->id; }
"#, "Cannot modify readonly property Base::$id:7|Cannot modify readonly property Base::$id:7");
}

/// The declaring constructor follows the same one-shot rule as an inherited initializer.
#[test]
fn test_readonly_initialization_declaring_constructor_once() {
    verify(r#"<?php
class Box {
    public readonly int $id;
    public function __construct() {
        $this->id = 7;
        try { $this->id = 8; } catch (Error $error) { echo $error->getMessage(), ':'; }
    }
}
$box = new Box();
echo $box->id;
"#, "Cannot modify readonly property Box::$id:7");
}

/// Explicit public setters permit one global initialization without permitting an overwrite.
#[test]
fn test_readonly_initialization_public_set_once() {
    verify(r#"<?php
class Box { public public(set) readonly int $id; }
$box = new Box();
$box->id = 7;
try { $box->id = 8; } catch (Error $error) { echo $error->getMessage(), ':', $box->id; }
"#, "Cannot modify readonly property Box::$id:7");
}

/// Eval first writes report implicit and explicit protected readonly setter diagnostics.
#[test]
fn test_readonly_initialization_eval_uninitialized_setter_errors() {
    verify(r#"<?php
eval('class EvalBox {
    public readonly int $implicit;
    public protected(set) readonly int $explicit;
    public private(set) readonly int $private;
}
$box = new EvalBox();
try { $box->implicit = 2; } catch (Error $error) { echo $error->getMessage(), "|"; }
try { $box->explicit = 2; } catch (Error $error) { echo $error->getMessage(), "|"; }
try { $box->private = 2; } catch (Error $error) { echo $error->getMessage(); }');
"#, "Cannot modify protected(set) readonly property EvalBox::$implicit from global scope|Cannot modify protected(set) readonly property EvalBox::$explicit from global scope|Cannot modify private(set) property EvalBox::$private from global scope");
}

/// Eval inherited and public setters initialize once under their effective write permissions.
#[test]
fn test_readonly_initialization_eval_authorized_initializers() {
    verify(r#"<?php
eval('class EvalBase { public readonly int $id; }
class EvalChild extends EvalBase { public function __construct() { $this->id = 7; } }
class EvalPublic { public public(set) readonly int $id; }
$child = new EvalChild();
$public = new EvalPublic();
$public->id = 9;
echo $child->id, ":", $public->id, "|";
try { $child->id = 8; } catch (Error $error) { echo $error->getMessage(), "|"; }
try { $public->id = 8; } catch (Error $error) { echo $error->getMessage(); }');
"#, "7:9|Cannot modify readonly property EvalBase::$id|Cannot modify readonly property EvalPublic::$id");
}

/// Native objects accessed by eval reject overwrites before restricted setter access.
#[test]
fn test_readonly_initialization_native_eval_error_precedence() {
    verify(r#"<?php
class Box { public readonly int $id; public function __construct() { $this->id = 7; } }
$box = new Box();
eval('try { $box->id = 8; } catch (Error $error) { echo $error->getMessage(), ":", $box->id; }');
"#, "Cannot modify readonly property Box::$id:7");
}

/// Native uninitialized storage accessed by eval uses the same first-write setter diagnostic.
#[test]
fn test_readonly_initialization_native_eval_uninitialized_error() {
    verify(r#"<?php
class Box { public readonly int $id; }
$box = new Box();
eval('try { $box->id = 8; } catch (Error $error) { echo $error->getMessage(); }');
"#, "Cannot modify protected(set) readonly property Box::$id from global scope");
}

/// Eval subclasses initialize inherited native slots and retain native declaring-owner errors.
#[test]
fn test_readonly_initialization_eval_child_native_parent() {
    verify(r#"<?php
class NativeBase { public readonly int $id; }
eval('class EvalChild extends NativeBase {
    public function initialize() { $this->id = 7; }
}
$box = new EvalChild();
$box->initialize();
try { $box->id = 8; } catch (Error $error) { echo $error->getMessage(), ":", $box->id; }');
"#, "Cannot modify readonly property NativeBase::$id:7");
}

/// Runtime eval consumes a readonly clone lease on the first initialization, with balanced owners.
#[test]
fn test_readonly_clone_third_review_uninitialized_hook_once() {
    verify(r#"<?php
$source = 'class EvalCloneEmptyHook {
    public readonly int $id;
    public function __clone() {
        $this->id = 2;
        try { $this->id = 3; echo "bad"; }
        catch (Error $error) { echo $error->getMessage(), "|"; }
    }
}
$original = new EvalCloneEmptyHook();
$copy = clone $original;
echo $copy->id;
unset($copy, $original);' . ' // ' . $argc;
eval($source);
"#, "Cannot modify readonly property EvalCloneEmptyHook::$id|2");
}

/// The clone override phase rejects a second write after a setter initializes an empty slot.
#[test]
fn test_readonly_clone_third_review_uninitialized_override_once() {
    verify(r#"<?php
$source = 'class EvalCloneEmptyOverride {
    public public(set) readonly int $id;
    public int $trigger { set { $this->id = $value; } }
}
$original = new EvalCloneEmptyOverride();
try { clone($original, ["trigger" => 4, "id" => 5]); echo "bad"; }
catch (Error $error) { echo $error->getMessage(); }
unset($original);' . ' // ' . $argc;
eval($source);
"#, "Cannot modify readonly property EvalCloneEmptyOverride::$id");
}

/// The post-hook override receives its own lease even when the hook first initialized the property.
#[test]
fn test_readonly_clone_third_review_uninitialized_independent_phases() {
    verify(r#"<?php
$source = 'class EvalCloneEmptyPhases {
    public public(set) readonly int $id;
    public function __clone() { $this->id = 2; }
}
$original = new EvalCloneEmptyPhases();
$copy = clone($original, ["id" => 3]);
echo $copy->id, "|";
try { $copy->id = 4; echo "bad"; }
catch (Error $error) { echo $error->getMessage(); }
unset($copy, $original);' . ' // ' . $argc;
eval($source);
"#, "3|Cannot modify readonly property EvalCloneEmptyPhases::$id");
}

/// Dynamic names must still enforce readonly writes and `unset()` rules by scope and state.
#[test]
fn test_readonly_dynamic_names_enforce_scope_and_initialization() {
    verify(r#"<?php
class DynamicReadonly {
    public readonly int $x;
    public function init(string $name): void {
        try { $this->$name = 1; echo "init ok\n"; }
        catch (\Error $error) { echo "init: ", $error->getMessage(), "\n"; }
    }
    public function overwrite(string $name): void {
        try { $this->$name = 2; }
        catch (\Error $error) { echo "overwrite: ", $error->getMessage(), "\n"; }
    }
    public function unsetInside(string $name): void {
        try { unset($this->$name); echo "inside unset ok\n"; }
        catch (\Error $error) { echo "inside unset: ", $error->getMessage(), "\n"; }
    }
}
class DynamicReadonlyWriter {
    public static function write(DynamicReadonly $object, string $name): void {
        try { $object->$name = 1; }
        catch (\Error $error) { echo "scope write: ", $error->getMessage(), "\n"; }
    }
}
$name = "x";
$instance = new DynamicReadonly();
try { $instance->$name = 1; }
catch (\Error $error) { echo "outside write: ", $error->getMessage(), "\n"; }
$instance->init("x");
$instance->overwrite("x");
$instance->unsetInside("x");
$fresh = new DynamicReadonly();
$fresh->unsetInside("x");
try { unset($instance->$name); }
catch (\Error $error) { echo "outside unset: ", $error->getMessage(), "\n"; }
DynamicReadonlyWriter::write(new DynamicReadonly(), "x");
class DynamicReadonlyBase {
    public readonly int $x;
    public function __construct() { $this->x = 1; }
}
class DynamicReadonlyChild extends DynamicReadonlyBase {}
$child = new DynamicReadonlyChild();
try { $child->$name = "bad"; }
catch (\Error $error) { echo "child write: ", $error->getMessage(), "\n"; }
try { unset($child->$name); }
catch (\Error $error) { echo "child unset: ", $error->getMessage(), "\n"; }
"#, "outside write: Cannot modify protected(set) readonly property DynamicReadonly::$x from global scope\ninit ok\noverwrite: Cannot modify readonly property DynamicReadonly::$x\ninside unset: Cannot unset readonly property DynamicReadonly::$x\ninside unset ok\noutside unset: Cannot unset readonly property DynamicReadonly::$x\nscope write: Cannot modify protected(set) readonly property DynamicReadonly::$x from scope DynamicReadonlyWriter\nchild write: Cannot modify readonly property DynamicReadonlyBase::$x\nchild unset: Cannot unset readonly property DynamicReadonlyBase::$x\n");
}
