//! Purpose:
//! Regression tests for sound flow-sensitive narrowing diagnostics.
//!
//! Called from:
//! - `cargo test --test error_tests` through Rust's test harness.
//!
//! Key details:
//! - Negative fixtures ensure literal-false and property facts are not retained beyond mutations,
//!   receiver rebindings, or user-code property getters.

use super::*;

/// A nullable local stays nullable when either conditional exit can still carry null.
#[test]
fn test_nullable_object_lazy_local_join_rejects_nullable_exits() {
    for branch in [
        "if ($service === null) {}",
        "if ($service === null) { if ($flag) { $service = new Service(); } }",
        "if ($service === null) { $service = new Service(); } else { $service = null; }",
        "if ($service === null) { $service = new Service(); } else { $service = new Service(); $service = null; }",
        "if ($service === null) { $service = new Service(); } else { $service = new Service(); $service = $replacement; }",
        "if ($service === null) { $service = new Service(); } else { $service = new Service(); if ($flag) { $service = null; } }",
        "if ($service === null) { $service = $replacement; }",
        "if ($service === null) { $service = new Service(); $service = null; }",
        "if ($service === null) { $service = new Service(); } $service = null;",
    ] {
        let source = format!("<?php final class Service {{}} function get(?Service $service, ?Service $replacement, bool $flag): Service {{ {branch} return $service; }}");
        let error = check_source_strict(&source).expect_err(branch);
        // A store of the literal `null` after the guard leaves the local definitely null, which
        // the refusal names as `got null`; every other shape may still be a `Service`.
        let definitely_null = branch.ends_with("} $service = null;");
        assert!(
            error.contains("return type expects Service, got Service|null")
                || (definitely_null && error.contains("return type expects Service, got null")),
            "{branch}: {error}"
        );
    }
}

/// Guarded union writes are accepted in permissive mode, as in php, and still reported by
/// `--strict-locals`; they stay within the original contract, and contracts are isolated
/// between function frames.
#[test]
fn test_guarded_union_assignment_preserves_declared_boundaries() {
    for source in [
        "<?php function update(array $fields): void { if (is_array($fields)) { $fields = mb_split(',', 'a,b'); } } update([]);",
        "<?php function update(array|false $fields): void { if (is_array($fields)) { $fields = 'wrong'; } } update([]);",
    ] {
        expect_no_error(source);
        expect_error_strict(source, "cannot reassign $fields");
    }
}

/// Verifies the literal `false` parameter type rejects `true` rather than widening to bool.
#[test]
fn test_literal_false_parameter_rejects_true() {
    expect_error(
        "<?php function onlyFalse(false $value): void {} onlyFalse(true);",
        "Function 'onlyFalse' parameter $value expects false, got bool",
    );
}

/// The fallthrough after `$value === false` keeps the `true` member, so returning `int|bool` from a function
/// declared `: int` is checked at run time (weak mode coerces `true` to 1), as in php.
#[test]
fn test_strict_false_guard_bool_member_return_is_checked_at_runtime() {
    expect_no_error(
        "<?php function requireInt(int|bool $value): int { if ($value === false) { throw new Exception('false'); } return $value; }",
    );
}

/// A direct property write clears a prior narrowing; returning the (now null) property from a function
/// declared `: W` is a TypeError at run time in php, and in elephc too (checked against php).
#[test]
fn test_property_write_return_is_checked_at_runtime() {
    expect_no_error(
        "<?php class W {} class Box { public function __construct(public ?W $value) {} } function read(Box $box): W { if (!$box->value instanceof W) { throw new Exception('missing'); } $box->value = null; return $box->value; }",
    );
}

/// Rebinding the local receiver clears property facts tied to the old object; the nullable return is
/// checked at run time, as in php.
#[test]
fn test_property_receiver_rebinding_return_is_checked_at_runtime() {
    expect_no_error(
        "<?php class W {} class Box { public function __construct(public ?W $value) {} } function read(Box $box, Box $replacement): W { if (!$box->value instanceof W) { throw new Exception('missing'); } $box = $replacement; return $box->value; }",
    );
}

/// A hooked property is never a stable flow binding across two reads; returning it from a function
/// declared `: W` is checked at run time, as in php.
#[test]
fn test_property_get_hook_return_is_checked_at_runtime() {
    expect_no_error(
        "<?php class W {} class Box { private ?W $stored; public function __construct(?W $stored) { $this->stored = $stored; } public ?W $value { get { $result = $this->stored; $this->stored = null; return $result; } } } function read(Box $box): W { if (!$box->value instanceof W) { throw new Exception('missing'); } return $box->value; }",
    );
}

/// An undeclared property served by `__get` is not a stable flow binding; returning it from a function
/// declared `: W` is checked at run time, as in php.
#[test]
fn test_magic_get_property_return_is_checked_at_runtime() {
    expect_no_error(
        "<?php class W {} class Box { private ?W $stored; public function __construct(?W $stored) { $this->stored = $stored; } public function __get(string $name): ?W { $result = $this->stored; $this->stored = null; return $result; } } function read(Box $box): W { if (!$box->value instanceof W) { throw new Exception('missing'); } return $box->value; }",
    );
}

/// When a nested branch inside the null guard can fall through, `?array` stays a union and the list unpack
/// is checked at run time, as in php (issue #590 negative case).
#[test]
fn test_list_unpack_after_nested_fallthrough_branch_is_checked_at_runtime() {
    expect_no_error(
        "<?php function consume(?array $entry, bool $flag): void { if ($entry === null) { if ($flag) { return; } } [$key, $value] = $entry; }",
    );
}

/// A nested diverging call in only one arm does not make the enclosing `if` terminal, so the list unpack
/// of `?array` is checked at run time, as in php.
#[test]
fn test_list_unpack_after_nested_exit_branch_is_checked_at_runtime() {
    expect_no_error(
        "<?php function consume(?array $entry, bool $flag): void { if ($entry === null) { if ($flag) { exit(1); } } [$key, $value] = $entry; }",
    );
}

/// A literal-true loop that can break may fall through to the code after the guard, so the list unpack
/// of `?array` is checked at run time, as in php.
#[test]
fn test_list_unpack_after_breakable_literal_true_loop_is_checked_at_runtime() {
    expect_no_error(
        "<?php function consume(?array $entry, bool $flag): void { if ($entry === null) { while (true) { if ($flag) { break; } } } [$key, $value] = $entry; }",
    );
}

/// A static-property narrowing does not survive an intervening call that reassigns it; php raises a
/// TypeError for this program when `get()` runs and elephc raises the same TypeError at run time (checked
/// against php).
#[test]
fn test_static_property_return_after_intervening_call_is_checked_at_runtime() {
    expect_no_error(
        r#"<?php
class S {
    private static ?S $inst = null;
    private static function wipe(): void { self::$inst = null; }
    public static function get(): S {
        if (self::$inst === null) { self::$inst = new S(); }
        self::wipe();
        return self::$inst;
    }
}
"#,
    );
}

/// A `return` placed before the guard that narrows `$this->p` does not borrow that later fact; the nullable
/// return is checked at run time, as in php (a null there is a TypeError raised when the call runs).
#[test]
fn test_property_narrowing_does_not_leak_backwards_return_is_checked_at_runtime() {
    expect_no_error(
        r#"<?php
class A {
    public ?A $p = null;
    public function f(bool $c): A {
        if ($c) { return $this->p; }
        if ($this->p === null) { throw new Exception("x"); }
        return $this->p;
    }
}
"#,
    );
}

/// Returning a nullable static property from a function declared `: S` is checked at run time, as in php
/// (a null is a TypeError raised when the call runs).
#[test]
fn test_unguarded_nullable_static_property_return_is_checked_at_runtime() {
    expect_no_error(
        r#"<?php
class S {
    private static ?S $inst = null;
    public static function get(): S { return self::$inst; }
}
"#,
    );
}

/// Returning `static::$inst` from a function declared `: S` is not a compile-time error: a possible null is
/// checked at run time, as in php.
#[test]
fn test_late_static_bound_property_return_is_checked_at_runtime() {
    expect_no_error(
        r#"<?php
class S {
    protected static ?S $inst = null;
    public static function get(): S {
        if (static::$inst === null) { static::$inst = new S(); }
        return static::$inst;
    }
}
"#,
    );
}

/// Verifies an `instanceof` guard narrows bare `$this` to the proven interface in its branch.
#[test]
fn test_this_instanceof_narrows_to_subinterface_method() {
    expect_no_error(
        "<?php interface Base { public function base(): string; } interface Kid extends Base { public function kids(): int; } abstract class NodeBase implements Base { public function go(): int { if ($this instanceof Kid) { return $this->kids(); } return 0; } }",
    );
}

/// Verifies bare-`$this` narrowing still rejects methods absent from the proven interface.
#[test]
fn test_this_instanceof_rejects_method_absent_from_interface() {
    expect_error(
        "<?php interface Base { public function base(): string; } interface Kid extends Base { public function kids(): int; } abstract class NodeBase implements Base { public function go(): int { if ($this instanceof Kid) { return $this->notOnKid(); } return 0; } }",
        "Undefined method: Kid::notOnKid",
    );
}


/// Verifies an undefined method with no `method_exists()` test in the body is still refused.
///
/// The capability guard exists for code that says out loud it does not know whether a method is
/// there. A plain misspelling says nothing, so it keeps the diagnostic.
#[test]
fn test_undefined_method_without_a_guard_is_still_refused() {
    expect_error(
        "<?php interface ParserInterface { public function getName(): string; } class Plain implements ParserInterface { public function getName(): string { return 'plain'; } } function tokensFor(ParserInterface $parser): array { return [$parser->getNmae()]; }",
        "Undefined method: ParserInterface::getNmae",
    );
}

/// Verifies a `method_exists()` guard admits only the receiver it actually tested.
///
/// The fact is keyed by the same place key the type guards use, so testing `$a` says nothing about
/// `$b` — otherwise one guard anywhere in a body would admit every undefined call in it.
#[test]
fn test_method_exists_guard_does_not_admit_a_different_receiver() {
    expect_error(
        "<?php interface ParserInterface { public function getName(): string; } class Plain implements ParserInterface { public function getName(): string { return 'plain'; } } function tokensFor(ParserInterface $a, ParserInterface $b): array { if (method_exists($a, 'getOperatorTokens')) { return $b->getOperatorTokens(); } return [$a->getName()]; }",
        "Undefined method: ParserInterface::getOperatorTokens",
    );
}

/// Issue #509: a store inside a guarded region is measured against the BINDING, not against the
/// guard's view of the value, so the universal PHP fallback idiom type-checks.
///
/// `glob()` returns `array<string>|false`; the guard narrows `$g` to `false` for its branch, and
/// merging an empty array with `false` is what produced
/// `cannot reassign $g from false to array<never>`. The binding holds an empty array perfectly
/// well and no slot is abandoned, so the rule holds under `--strict-locals` too.
#[test]
fn test_false_fallback_store_inside_the_guard_is_accepted() {
    let source = r#"<?php
$g = glob("*.meta");
if ($g === false) { $g = []; }
echo count($g);
"#;
    expect_no_error(source);
    expect_no_error_strict(source);
}

/// The complement an `if`/`else` chain publishes is a guard fact in its own right, so the same
/// idiom with the fallback in the `else` is accepted the same way.
#[test]
fn test_false_fallback_store_on_the_complement_side_is_accepted() {
    let source = r#"<?php
$g = glob("*.meta");
if ($g !== false) { echo count($g); } else { $g = []; }
echo count($g);
"#;
    expect_no_error(source);
    expect_no_error_strict(source);
}

/// The origin is the BINDING's type, not the enclosing guard's view: an inner guard narrows
/// further, and a store inside it is still judged against `int|string`.
#[test]
fn test_nested_guard_store_is_judged_against_the_binding() {
    let source = r#"<?php
function p(int $n): int|string { return $n === 0 ? 1 : "s"; }
$v = p($argc);
if (is_scalar($v)) { if (is_int($v)) { $v = "s"; } }
echo $v;
"#;
    expect_no_error(source);
    expect_no_error_strict(source);
}

/// A value the narrowed binding cannot hold is accepted in permissive mode, as in php (the name is re-bound
/// to the new value); `--strict-locals` still rejects the conflicting store.
#[test]
fn test_a_store_the_binding_cannot_hold_is_accepted_but_strict_rejected() {
    let source = r#"<?php
function p(int $n): int|string { return $n === 0 ? 1 : "s"; }
$v = p($argc);
if (is_int($v)) { $v = new stdClass(); }
echo 1;
"#;
    expect_no_error(source);
    expect_error_strict(source, "cannot reassign $v");
}

/// The guard stops governing a name once the region has bound it: the SECOND store measures
/// itself against what the first one left behind. That is what keeps
/// `$a = 1; if (is_string($a)) { $a = "x"; $a = 2; }` on the branch-divergent `Mixed`-storage
/// path (`type_system::test_guarded_region_shapes_still_error_under_strict`) instead of being
/// waved through on the strength of `$a`'s original `int`.
#[test]
fn test_the_guard_stops_governing_after_the_region_stores() {
    expect_warning(
        "<?php $a = 1; if (is_string($a)) { $a = \"x\"; $a = 2; } echo $a;",
        "boxed mixed storage",
    );
    expect_error_strict(
        "<?php $a = 1; if (is_string($a)) { $a = \"x\"; $a = 2; } echo $a;",
        "cannot reassign $a",
    );
}

/// Raised in review on #509: a store in a NESTED guard must end the enclosing guard's authority
/// too, or nesting becomes a way around the rule above.
///
/// The inner region's entry is the one `record_store_over_flow_narrowing` clears, and the outer
/// entry is restored when that region closes — so the outer view came back intact and the later
/// `$a = 2` was accepted against `$a`'s original `int`. The enclosing region CONTAINS the inner
/// one, so a store the inner one made is a store the enclosing one made:
/// `NarrowedLocalOrigin::stored_in_region` travels outward at `exit_flow_narrowing` and the two
/// spellings agree again.
///
/// Written with `$a = 1.5` rather than `$a = "x"` on purpose: `"x"` does not fit the `int`
/// binding either, so it is rejected at the inner store and never reaches the shape under test.
#[test]
fn a_store_in_a_nested_guard_ends_the_enclosing_guards_authority() {
    let source =
        "<?php $a = 1; if (is_string($a)) { if (is_float($a)) { $a = 1.5; } $a = 2; } echo $a;";
    // Permissive mode accepts the program, as php does (`$a` is an int throughout at run time);
    // `--strict-locals` still reports the conflicting stores.
    expect_no_error(source);
    // The two union members come out in either order depending on which guard narrowed first.
    let error = check_source_strict(source).expect_err("strict mode reports the conflicting stores");
    assert!(
        error.contains("cannot reassign $a from float|string to int")
            || error.contains("cannot reassign $a from string|float to int"),
        "{error}"
    );
}

/// Shared classes for the readonly-narrowing fixtures: `Box::$plugin` is readonly, and only
/// `Sold` declares `count()`, so a dropped `instanceof Sold` fact reports `Plugin::count`.
const READONLY_PLUGIN_CLASSES: &str = "<?php
interface Plugin { public function name(): string; }
final class Sold implements Plugin { public function name(): string { return 'sold'; } public function count(): int { return 7; } }
final class Other implements Plugin { public function name(): string { return 'other'; } }
final class Box { public function __construct(public readonly Plugin $plugin) {} }
";

/// Verifies a call still drops a readonly property's narrowing whenever the call can rebind the
/// object it is read through: a local (a `=&` alias or a by-reference closure capture can
/// replace it) and a global. PHP then calls `count()` on whatever object
/// the local holds after the call, so keeping the `Sold` fact compiled the wrong call.
#[test]
fn test_readonly_property_narrowing_drops_for_a_rebindable_root() {
    for body in [
        "function f(Box $box): string { if ($box->plugin instanceof Sold) { $box->plugin->name(); return (string) $box->plugin->count(); } return ''; }",
        "function f(Box $box): void { $alias = &$box; if ($box->plugin instanceof Sold) { $swap = function () use (&$alias): void { $alias = new Box(new Other()); }; $swap(); echo $box->plugin->count(); } }",
        "$box = new Box(new Sold());
function swap(): void { global $box; $box = new Box(new Other()); }
function g(): void { global $box; if ($box->plugin instanceof Sold) { swap(); echo $box->plugin->count(); } }",
    ] {
        expect_php_accepts(&format!("{READONLY_PLUGIN_CLASSES}{body}"), "Undefined method: Plugin::count");
    }
}

/// Verifies a call drops a `$this` readonly narrowing when the hierarchy declares `__clone`
/// (PHP 8.3+ can reinitialize a readonly property while cloning, from `__clone` or any method
/// it calls), and when the property is not readonly at all.
#[test]
fn test_this_property_narrowing_drops_when_the_property_can_change() {
    for classes in [
        "class Holder { public function __construct(protected readonly Plugin $plugin) {}
    public function line(): string { if ($this->plugin instanceof Sold) { $this->plugin->name(); return (string) $this->plugin->count(); } return ''; } }
final class Copy extends Holder { public function __clone() {} }",
        "final class Holder { public function __construct(private Plugin $plugin) {}
    public function line(): string { if ($this->plugin instanceof Sold) { $this->plugin->name(); return (string) $this->plugin->count(); } return ''; } }",
    ] {
        expect_php_accepts(&format!("{READONLY_PLUGIN_CLASSES}{classes}"), "Undefined method: Plugin::count");
    }
}

/// A store narrows a union binding only to what it stored: a wrong member is still rejected.
#[test]
fn test_union_store_narrowing_rejects_the_wrong_member() {
    for (body, got) in [
        ("$tz = 'UTC'; return $tz;", "got string"),
    ] {
        let source = format!("<?php function z(\\DateTimeZone|string $tz, bool $flag): \\DateTimeZone {{ {body} }}");
        let error = check_source(&source).expect_err(body);
        assert!(error.contains(&format!("return type expects DateTimeZone, {got}")), "{body}: {error}");
    }
    // A union that may still hold the wrong member is php's run-time `TypeError`, not a refusal.
    for body in [
        "if (\\is_string($tz)) { $tz = 'UTC'; } return $tz;",
        "if ($flag) { $tz = new \\DateTimeZone('UTC'); } return $tz;",
        "$tz = new \\DateTimeZone('UTC'); if ($flag) { $tz = 'UTC'; } return $tz;",
    ] {
        let source = format!("<?php function z(\\DateTimeZone|string $tz, bool $flag): \\DateTimeZone {{ {body} }}");
        expect_php_accepts(&source, "return type expects DateTimeZone, got DateTimeZone|string");
    }
}

/// A store outside the union still fails, and a by-reference parameter keeps its declared union.
#[test]
fn test_union_store_narrowing_keeps_storage_and_reference_contracts() {
    expect_error(
        "<?php function z(\\DateTimeZone|string $tz): \\DateTimeZone { $tz = 5; return $tz; }",
        "return type expects DateTimeZone, got int",
    );
    expect_php_accepts(
        "<?php function z(\\DateTimeZone|string &$tz): \\DateTimeZone { $tz = new \\DateTimeZone('UTC'); return $tz; }",
        "return type expects DateTimeZone, got DateTimeZone|string",
    );
}

/// A nested chain narrows the outer join only when every arm that falls through stores a string.
#[test]
fn test_nested_store_narrowing_rejects_a_path_that_keeps_null() {
    for body in [
        "if (null === $path) { $m = 'x'; } else { }",
        "if (null === $path) { $m = 'x'; }",
        "if (null === $path) { $m = 'x'; } elseif ($path === '') { $m = 'y'; }",
        "if (null === $path) { $m = 'x'; } else { $m = null; }",
    ] {
        let source = format!("<?php function takes(string $m): string {{ return $m; }}
function f(?string $m, ?string $path): string {{ if (null === $m) {{ {body} }} return takes($m); }}");
        expect_php_accepts(&source, "parameter $m expects string, got string|null");
    }
}

/// The last arm's narrowed store must not stand for the whole `if`/`else` join.
#[test]
fn test_if_else_join_does_not_keep_the_last_arm_store() {
    for (body, returns) in [
        ("if ($flag) { $tz = new \\DateTimeZone('UTC'); } else { $tz = 'x'; } return $tz;", "string"),
        ("if ($flag) { $tz = 'x'; } else { $tz = new \\DateTimeZone('UTC'); } return $tz;", "\\DateTimeZone"),
        ("if ($flag) { $tz = 'x'; } elseif ($tz === 'y') { $tz = 'z'; } else { $tz = new \\DateTimeZone('UTC'); } return $tz;",
            "\\DateTimeZone"),
    ] {
        let source = format!("<?php function z(\\DateTimeZone|string $tz, bool $flag): {returns} {{ {body} }}");
        expect_php_accepts(&source, "return type expects ... got DateTimeZone|string");
    }
}

/// A store narrows only on a non-null proof: a missing array element reads null, which php
/// rejects at the `string` return, so the read keeps the binding's declared union.
#[test]
fn test_union_store_narrowing_needs_a_non_null_proof() {
    for body in ["$x = $a[99];", "$x = \\is_int($x) ? $a[99] : $x;"] {
        let source = format!("<?php function f(int|string $x): string {{ $a = ['ok']; {body} return $x; }}");
        expect_php_accepts(&source, "return type expects string, got int|string");
    }
}

/// An `elseif` chain without `else` narrows only when every exit that reaches the code after
/// it, the fall-through included, holds the narrower type (issue #2320).
#[test]
fn test_elseif_chain_join_rejects_an_exit_that_keeps_a_wider_member() {
    for (params, body) in [
        // The fall-through still holds `string`: no guard excluded it.
        ("int|string|array $v", "if (\\is_int($v)) { $v = [$v]; } elseif (\\is_float($v)) { $v = [$v]; }"),
        // A clause that skips its store on one path leaves `string` there.
        ("int|string|array $v, bool $flag",
            "if (\\is_int($v)) { $v = [$v]; } elseif (\\is_string($v)) { if ($flag) { $v = [$v]; } }"),
        // A clause that stores another wide member.
        ("int|string|array $v", "if (\\is_int($v)) { $v = [$v]; } elseif (\\is_string($v)) { $v = 5; }"),
        // Guards on another variable say nothing about this one's fall-through.
        ("int|string|array $v, int|string $w",
            "if (\\is_int($w)) { $v = [1]; } elseif (\\is_string($w)) { $v = [2]; }"),
        // A condition that is not a type guard leaves the complement of the first guard only.
        ("int|string|array $v, bool $flag",
            "if (\\is_int($v)) { $v = [$v]; } elseif ($flag) { $v = [1]; }"),
        // A condition that rebinds the local replaces the value the earlier guard tested.
        ("int|string|array $v, int|string $w",
            "if (\\is_int($v)) { $v = [$v]; } elseif (\\is_string($v = $w)) { echo 1; }"),
        // A write through a reference after the store.
        ("int|string|array $v",
            "if (\\is_int($v)) { $v = [$v]; } elseif (\\is_string($v)) { $v = [$v]; $r = &$v; $r = 5; }"),
    ] {
        let source = format!("<?php function f({params}): array {{ {body} return $v; }}");
        expect_php_accepts(&source, "return type expects array, got ");
    }
    // A wider store after the chain is a definite mismatch at the return: still refused.
    let source = "<?php function f(int|string|array $v): array { if (\\is_int($v)) { $v = [$v]; } elseif (\\is_string($v)) { $v = [$v]; } $v = 'x'; return $v; }";
    let error = check_source(source).expect_err("a wider store after the chain");
    assert!(error.contains("return type expects array, got "), "{error}");
    // A by-reference parameter keeps its declared union: the caller can write it.
    expect_php_accepts(
        "<?php function f(int|string|array &$v): array { if (\\is_int($v)) { $v = [$v]; } elseif (\\is_string($v)) { $v = [$v]; } return $v; }",
        "return type expects array, got ",
    );
}

/// Only the exact `Traversable` test leaves the array half of an `iterable` union member: a
/// failed `instanceof` of a narrower class still admits every other `Traversable` object.
#[test]
fn test_elseif_chain_join_keeps_the_traversable_half_of_iterable() {
    for body in [
        "if ($v instanceof \\ArrayIterator) { $v = iterator_to_array($v, false); } elseif (\\is_string($v)) { $v = [$v]; }",
        "if (\\is_string($v)) { $v = [$v]; } elseif ($v instanceof \\ArrayIterator) { $v = iterator_to_array($v, false); }",
    ] {
        let source = format!("<?php function f(string|iterable $v): array {{ {body} return $v; }}");
        expect_php_accepts(&source, "return type expects array, got ");
    }
}

/// A lazily initialized nullable local stays nullable through an `elseif` chain when any exit
/// that reaches the code after it can still carry null.
#[test]
fn test_nullable_lazy_local_elseif_join_rejects_nullable_exits() {
    for branch in [
        "if ($service === null) { $service = new Service(); } elseif ($flag) { $service = null; }",
        "if ($service === null) { $service = new Service(); } elseif ($flag) { $service = $replacement; }",
        "if ($service === null) { $service = new Service(); } elseif ($flag) { if ($other) { $service = null; } }",
        "if ($service === null) { $service = new Service(); } elseif ($flag) { $service->poke(); } elseif ($other) { $service = null; }",
        "if ($service === null) { $service = new Service(); } elseif (($service = $replacement) === null) { echo 1; }",
        "if ($service === null) { $service = new Service(); } elseif (($service = $replacement) !== null && $flag) { echo 1; }",
        "if ($service === null) { if ($other) { $service = new Service(); } } elseif ($flag) { echo 1; }",
        "if ($service === null) { } elseif ($flag) { $service->poke(); }",
        // The null guard sits on a later clause: the first clause's exit keeps null.
        "if ($flag) { echo 1; } elseif ($service === null) { $service = new Service(); }",
        "if ($service === null) { $service = new Service(); } elseif ($flag) { $r = &$service; $r = null; }",
        "if ($service === null) { $service = new Service(); } elseif ($flag) { wipe($service); }",
        "if ($service === null) { $service = new Service(); } elseif (wipe($service) === null) { echo 1; }",
        "if ($service === null) { $service = new Service(); } elseif ($flag) { unset($service); }",
        "if ($service === null) { $service = new Service(); } elseif ($flag) { $f = function () use (&$service) { $service = null; }; $f(); }",
    ] {
        let source = format!("<?php class Service {{ public function poke(): void {{}} }}
function wipe(?Service &$x): void {{ $x = null; }}
function get(?Service $service, ?Service $replacement, bool $flag, bool $other): Service {{ {branch} return $service; }}");
        expect_php_accepts(&source, "return type expects Service, got Service|null");
    }
    // A null store after the chain is a definite mismatch at the return: still refused.
    let source = "<?php class Service { public function poke(): void {} }
function get(?Service $service, bool $flag): Service { if ($service === null) { $service = new Service(); } elseif ($flag) { $service->poke(); } $service = null; return $service; }";
    let error = check_source(source).expect_err("a null store after the chain");
    assert!(error.contains("return type expects Service, got null"), "{error}");
}

/// A later `&&` / `||` operand that only READS the guarded local keeps the earlier guard, even
/// though it calls a builtin, a user function, a method or a constructor. Each fixture used to
/// lose the guard at the call and report the unnarrowed type.
#[test]
fn test_compound_guard_survives_an_operand_that_only_reads_the_local() {
    for source in [
        // `||` with a negated builtin check and an early return.
        "<?php declare(strict_types=1); function take(string $p): string { return $p; } function g(?string $x): string { if ($x === null || !is_dir($x)) { return 'no'; } return take($x); }",
        // The `string|false` shape of realpath() with a throwing branch.
        "<?php declare(strict_types=1); function resolve(string $p): string { $r = realpath($p); if ($r === false || !is_dir($r)) { throw new RuntimeException('bad'); } return $r; }",
        // `&&` with a builtin: the body assigns the narrowed value to another binding.
        "<?php declare(strict_types=1); function pick(?string $directory): string { if ($directory === null) { $configured = getenv('ELEPHC_GUARD_REPRO'); if ($configured !== false && str_starts_with($configured, '/')) { $directory = $configured; } else { $directory = '/fallback'; } } return $directory; }",
        // `&&` with a user function taking the local by value.
        "<?php declare(strict_types=1); function len(string $s): int { return strlen($s); } function h(string|false $v): string { if ($v !== false && len($v) > 2) { return $v; } return 'short'; }",
        // `&&` with a method call taking the local by value.
        "<?php declare(strict_types=1); final class Rule { public function accepts(string $s): bool { return $s !== ''; } } function h(?string $v, Rule $rule): string { if ($v !== null && $rule->accepts($v)) { return $v; } return 'none'; }",
        // A static method and a constructor taking the local by value.
        "<?php declare(strict_types=1); final class Rule { public function __construct(public string $s) {} public static function accepts(string $s): bool { return $s !== ''; } } function h(?string $v): string { if ($v !== null && Rule::accepts($v) && (new Rule($v))->s !== '') { return $v; } return 'none'; }",
        // A by-reference call that writes ANOTHER local leaves this local's guard alone.
        "<?php declare(strict_types=1); function other(?string &$o): bool { $o = null; return true; } function h(?string $v, ?string $w): string { if ($v === null || !other($w)) { return 'none'; } return $v; }",
    ] {
        expect_no_error(source);
    }
}

/// A later operand that CAN rebind the guarded place still discards the earlier guard: a
/// by-reference argument (function, named argument, method, static method, constructor), an
/// assignment inside the operand, a reference alias, a by-reference closure capture, and any
/// call when the guarded place is a property.
#[test]
fn test_compound_guard_is_dropped_when_the_operand_can_write_the_place() {
    for source in [
        "<?php declare(strict_types=1); function clobber(?string &$x): bool { $x = null; return true; } function g(?string $x): string { if ($x === null || !clobber($x)) { return ''; } return $x; }",
        "<?php declare(strict_types=1); function clobber(int $n, ?string &$x): bool { $x = null; return true; } function g(?string $x): string { if ($x === null || !clobber(x: $x, n: 1)) { return ''; } return $x; }",
        "<?php declare(strict_types=1); final class W { public function wipe(?string &$x): bool { $x = null; return true; } } function g(?string $x, W $w): string { if ($x === null || !$w->wipe($x)) { return ''; } return $x; }",
        "<?php declare(strict_types=1); final class W { public static function wipe(?string &$x): bool { $x = null; return true; } } function g(?string $x): string { if ($x === null || !W::wipe($x)) { return ''; } return $x; }",
        "<?php declare(strict_types=1); final class W { public bool $ok = true; public function __construct(?string &$x) { $x = null; } } function g(?string $x): string { if ($x === null || !(new W($x))->ok) { return ''; } return $x; }",
        "<?php declare(strict_types=1); function maybe(): ?string { return null; } function g(?string $x): string { if ($x === null || !is_string($x = maybe())) { return ''; } return $x; }",
        "<?php declare(strict_types=1); function maybe(): ?string { return null; } function ok(?string $s): bool { return true; } function g(?string $x): string { if ($x === null || !ok($x = maybe())) { return ''; } return $x; }",
        "<?php declare(strict_types=1); function g(?string $x): string { $alias = &$x; if ($x === null || !is_dir($x)) { return ''; } return $x; }",
        "<?php declare(strict_types=1); function g(?string $x): string { $f = function () use (&$x): bool { $x = null; return true; }; if ($x === null || !$f()) { return ''; } return $x; }",
        "<?php declare(strict_types=1); final class Box { public ?string $v = null; } function poke(Box $b): bool { $b->v = null; return true; } function g(Box $b): string { if ($b->v === null || !poke($b)) { return ''; } return $b->v; }",
    ] {
        expect_error(source, "return type expects string, got string|null");
    }
}

/// `unset` is a language construct whose signature has no by-reference parameter, yet it ends
/// the binding of every place it names. elephc accepts it in expression position, so a later
/// `||` operand can unset the guarded local: the guard is dropped for that local, including an
/// element unset and a differently cased or qualified name, and kept for the other locals.
#[test]
fn test_compound_guard_is_dropped_when_the_operand_unsets_the_local() {
    for source in [
        "<?php declare(strict_types=1); function g(?string $x): string { if ($x === null || unset($x)) { return ''; } return $x; }",
        "<?php declare(strict_types=1); function g(?string $x): string { if ($x === null || \\UNSET($x)) { return ''; } return $x; }",
        "<?php declare(strict_types=1); function g(?string $x, ?string $y): string { if ($x === null || $y === null || unset($y)) { return ''; } return $y; }",
    ] {
        expect_error(source, "return type expects string, got string|null");
    }
    expect_error(
        "<?php declare(strict_types=1); function g(?array $x): array { if ($x === null || unset($x['k'])) { return []; } return $x; }",
        "return type expects array, got array<mixed>|array<mixed, mixed>|null",
    );
    expect_no_error(
        "<?php declare(strict_types=1); function g(?string $x, ?string $y): string { if ($x === null || $y === null || unset($y)) { return ''; } return $x; }",
    );
}

/// A callee named by a value can be `eval`: the compiler resolves a callable string, and `eval`
/// rebinds any local of the calling scope. A call through a variable, through an expression, or
/// through `call_user_func` / `call_user_func_array` with a callback that is not a harmless
/// literal name drops every earlier guard. A literal name of an ordinary function keeps it.
#[test]
fn test_compound_guard_is_dropped_when_the_callee_is_named_by_a_value() {
    for (setup, operand) in [
        ("$f = 'eval';", "$f('$x = null; return false;')"),
        ("", "('eval')('$x = null; return false;')"),
        ("$c = ['eval'];", "$c[0]('$x = null; return false;')"),
        ("", "call_user_func('eval', '$x = null; return false;')"),
        ("", "call_user_func('\\EVAL', '$x = null; return false;')"),
        ("$f = 'eval';", "call_user_func($f, '$x = null; return false;')"),
        ("", "call_user_func_array('eval', ['$x = null; return false;'])"),
        ("", "call_user_func(callback: 'eval', code: '$x = null; return false;')"),
    ] {
        let source = format!(
            "<?php declare(strict_types=1); function g(?string $x): string {{ {setup} if ($x === null || {operand}) {{ return ''; }} return $x; }}"
        );
        expect_error(&source, "return type expects string, got string|null");
    }
    for operand in ["call_user_func('ok', $x)", "call_user_func_array('ok', [$x])"] {
        let source = format!(
            "<?php declare(strict_types=1); function ok(?string $s): bool {{ return $s === 'a'; }} function g(?string $x): string {{ if ($x === null || {operand}) {{ return ''; }} return $x; }}"
        );
        expect_no_error(&source);
    }
}

/// A reference element of an array literal aliases the local it is taken from, and the array
/// carries that alias into any function it is passed to, by value or by reference. The guard
/// on such a local is dropped across a calling operand: `poke($bucket)` can store `null`
/// through the element. Covered: a positional, keyed and nested element, a literal with a
/// spread, `array()` syntax, a by-reference parameter, and `$bucket[0] = &$x`. An array that
/// only copies the value keeps the guard.
#[test]
fn test_compound_guard_is_dropped_for_a_local_aliased_by_a_reference_element() {
    for (poke, alias) in [
        ("function poke(array $b): bool { $b[0] = null; return true; }", "$bucket = [&$x];"),
        ("function poke(array $b): bool { $b['k'] = null; return true; }", "$bucket = ['k' => &$x];"),
        ("function poke(array $b): bool { $b[0][0] = null; return true; }", "$bucket = [[&$x]];"),
        ("function poke(array $b): bool { $b[1] = null; return true; }", "$bucket = [1, &$x, ...[2]];"),
        ("function poke(array $b): bool { $b[0] = null; return true; }", "$bucket = array(&$x);"),
        ("function poke(array &$b): bool { $b[0] = null; return true; }", "$bucket = [&$x];"),
        ("function poke(array $b): bool { $b[0] = null; return true; }", "$bucket = []; $bucket[0] = &$x;"),
    ] {
        let source = format!(
            "<?php declare(strict_types=1); {poke} function g(?string $x): string {{ {alias} if ($x === null || !poke($bucket)) {{ return ''; }} return $x; }}"
        );
        expect_error(&source, "return type expects string, got string|null");
    }
    expect_no_error(
        "<?php declare(strict_types=1); function poke(array $b): bool { return count($b) > 0; } function g(?string $x): string { $bucket = [$x]; if ($x === null || !poke($bucket)) { return ''; } return $x; }",
    );
}

/// A regex output rebound in one `if` arm keeps its capture type in the sibling arm. The shared
/// environment used to carry the rebound `mixed` into the `else`, where the capture then passed
/// for a `string` argument.
#[test]
fn test_regex_output_rebound_in_one_arm_keeps_its_capture_in_the_sibling_arm() {
    for (body, capture) in [
        (r#"preg_match_all("/(a+)/", "aba", $m); if ($c) { $m = "x"; } else { return need($m); }"#, "array<array<string>>"),
        (r#"preg_match_all("/(a+)/", "aba", $m); if ($c) { $m = $m[1][0]; } else { return need($m); }"#, "array<array<string>>"),
        (r#"preg_match_all("/(a+)/", "aba", $m, PREG_PATTERN_ORDER); if ($c) { $m = $v; } else { return need($m); }"#, "array<mixed>"),
        (r#"preg_match("/(a+)/", "aba", $m); if ($c) { $m = $v; } elseif ($v === 1) { return need($m); }"#, "array<string>"),
    ] {
        let source = format!("<?php declare(strict_types=1); function need(string $s): int {{ return strlen($s); }} function f(bool $c, mixed $v): int {{ {body} return 0; }} echo f(false, 1);");
        let error = check_source(&source).expect_err(body);
        assert!(error.contains(&format!("parameter $s expects string, got {capture}")), "{body}: {error}");
    }
    // The sibling arm can still rebind the capture it kept.
    expect_no_error(r#"<?php function f(bool $c): int { preg_match_all("/(a+)/", "aba", $m); if ($c) { $m = "x"; } else { $m = $m[0]; return count($m); } return 0; } echo f(false);"#);
}
