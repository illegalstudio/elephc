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
        let error = check_source(&source).expect_err(branch);
        assert!(error.contains("return type expects Service, got Service|null"), "{branch}: {error}");
    }
}

/// Keeps guarded union writes within the original contract and isolates contracts between function frames.
#[test]
fn test_guarded_union_assignment_preserves_declared_boundaries() {
    for source in [
        "<?php function update(array $fields): void { if (is_array($fields)) { $fields = mb_split(',', 'a,b'); } } update([]);",
        "<?php function update(array|false $fields): void { if (is_array($fields)) { $fields = 'wrong'; } } update([]);",
    ] { expect_error(source, "cannot reassign $fields"); }
}

/// Verifies the literal `false` parameter type rejects `true` rather than widening to bool.
#[test]
fn test_literal_false_parameter_rejects_true() {
    expect_error(
        "<?php function onlyFalse(false $value): void {} onlyFalse(true);",
        "Function 'onlyFalse' parameter $value expects false, got bool",
    );
}

/// Verifies the fallthrough after `$value === false` does not remove a full bool member because
/// `true` remains possible.
#[test]
fn test_strict_false_guard_keeps_full_bool_member() {
    expect_error(
        "<?php function requireInt(int|bool $value): int { if ($value === false) { throw new Exception('false'); } return $value; }",
        "Function 'requireInt' return type expects int, got int|bool",
    );
}

/// Verifies a direct property write clears a prior property narrowing before a later return.
#[test]
fn test_property_write_invalidates_narrowing() {
    expect_error(
        "<?php class W {} class Box { public function __construct(public ?W $value) {} } function read(Box $box): W { if (!$box->value instanceof W) { throw new Exception('missing'); } $box->value = null; return $box->value; }",
        "Function 'read' return type expects W, got W|null",
    );
}

/// Verifies rebinding the local receiver clears property facts tied to the old object.
#[test]
fn test_property_receiver_rebinding_invalidates_narrowing() {
    expect_error(
        "<?php class W {} class Box { public function __construct(public ?W $value) {} } function read(Box $box, Box $replacement): W { if (!$box->value instanceof W) { throw new Exception('missing'); } $box = $replacement; return $box->value; }",
        "Function 'read' return type expects W, got W|null",
    );
}

/// Verifies a hooked property is never treated as a stable flow binding across two reads.
#[test]
fn test_property_get_hook_is_not_persistently_narrowed() {
    expect_error(
        "<?php class W {} class Box { private ?W $stored; public function __construct(?W $stored) { $this->stored = $stored; } public ?W $value { get { $result = $this->stored; $this->stored = null; return $result; } } } function read(Box $box): W { if (!$box->value instanceof W) { throw new Exception('missing'); } return $box->value; }",
        "Function 'read' return type expects W, got W|null",
    );
}

/// Verifies an undeclared property served by `__get` is not treated as a stable flow binding.
#[test]
fn test_magic_get_property_is_not_persistently_narrowed() {
    expect_error(
        "<?php class W {} class Box { private ?W $stored; public function __construct(?W $stored) { $this->stored = $stored; } public function __get(string $name): ?W { $result = $this->stored; $this->stored = null; return $result; } } function read(Box $box): W { if (!$box->value instanceof W) { throw new Exception('missing'); } return $box->value; }",
        "Function 'read' return type expects W, got W|null",
    );
}

/// Verifies the post-guard narrowing is NOT kept when a nested branch inside the null guard can
/// fall through: the inner `if` has no `else`, so reaching the code after the guard does not imply
/// the guard was false and `?array` must stay a union (issue #590 negative case).
#[test]
fn test_no_narrow_when_nested_branch_falls_through() {
    expect_error(
        "<?php function consume(?array $entry, bool $flag): void { if ($entry === null) { if ($flag) { return; } } [$key, $value] = $entry; }",
        "List unpacking requires an array",
    );
}

/// Verifies the narrowing is NOT kept when a nested `switch` in the null guard has no `default`, so
/// a subject matching no case falls through to the code after the guard.
#[test]
fn test_no_narrow_when_switch_has_no_default() {
    expect_error(
        "<?php function consume(?array $entry, int $mode): void { if ($entry === null) { switch ($mode) { case 1: return; } } [$key, $value] = $entry; }",
        "List unpacking requires an array",
    );
}

/// Verifies a nested diverging call in only one arm does not make the enclosing `if` terminal.
#[test]
fn test_no_narrow_when_nested_exit_branch_falls_through() {
    expect_error(
        "<?php function consume(?array $entry, bool $flag): void { if ($entry === null) { if ($flag) { exit(1); } } [$key, $value] = $entry; }",
        "List unpacking requires an array",
    );
}

/// Verifies a literal-true loop that can break may still fall through to the code after the guard.
#[test]
fn test_no_narrow_when_literal_true_loop_can_break() {
    expect_error(
        "<?php function consume(?array $entry, bool $flag): void { if ($entry === null) { while (true) { if ($flag) { break; } } } [$key, $value] = $entry; }",
        "List unpacking requires an array",
    );
}

/// Verifies a static-property narrowing does not survive an intervening call that could reassign
/// it: PHP raises a `TypeError` for this program at runtime, so the compiler must keep rejecting it.
#[test]
fn test_static_property_narrowing_dropped_by_intervening_call() {
    expect_error(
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
        "Method 'S::get' return type expects S, got S|null",
    );
}

/// Verifies return-type validation is flow-sensitive: a `return` placed BEFORE the guard that
/// establishes the narrowing must not borrow that later fact.
#[test]
fn test_property_narrowing_does_not_leak_backwards_to_earlier_return() {
    expect_error(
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
        "Method 'A::f' return type expects A, got A|null",
    );
}

/// Verifies a nullable static property with no narrowing at all still fails the non-null return.
#[test]
fn test_unguarded_nullable_static_property_return_still_rejected() {
    expect_error(
        r#"<?php
class S {
    private static ?S $inst = null;
    public static function get(): S { return self::$inst; }
}
"#,
        "Method 'S::get' return type expects S, got S|null",
    );
}

/// Verifies `static::$p` is not narrowed: late static binding can select a subclass that
/// redeclares the property, so the guarded fact does not describe the storage a later read hits.
#[test]
fn test_late_static_bound_property_is_not_narrowed() {
    expect_error(
        r#"<?php
class S {
    protected static ?S $inst = null;
    public static function get(): S {
        if (static::$inst === null) { static::$inst = new S(); }
        return static::$inst;
    }
}
"#,
        "Method 'S::get' return type expects S, got S|null",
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

/// The limit of the rule: a value the BINDING cannot hold either is not the narrowing's doing,
/// and re-binding the name inside a branch is not safe — `Checker::local_binding_is_killable`
/// needs conditional depth 0 — so it stays the error it was.
#[test]
fn test_a_store_the_binding_cannot_hold_is_still_rejected() {
    expect_error(
        r#"<?php
function p(int $n): int|string { return $n === 0 ? 1 : "s"; }
$v = p($argc);
if (is_int($v)) { $v = new stdClass(); }
echo 1;
"#,
        "cannot reassign $v",
    );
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
    // The nested branch can leave either its float store or the enclosing string view.
    // Neither alternative permits the later integer store, in either locals mode.
    expect_error(source, "cannot reassign $a from string|float to int");
    expect_error_strict(source, "cannot reassign $a from string|float to int");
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
        expect_error(&format!("{READONLY_PLUGIN_CLASSES}{body}"), "Undefined method: Plugin::count");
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
        expect_error(&format!("{READONLY_PLUGIN_CLASSES}{classes}"), "Undefined method: Plugin::count");
    }
}

/// A store narrows a union binding only to what it stored: a wrong member is still rejected.
#[test]
fn test_union_store_narrowing_rejects_the_wrong_member() {
    for (body, got) in [
        ("$tz = 'UTC'; return $tz;", "got string"),
        ("if (\\is_string($tz)) { $tz = 'UTC'; } return $tz;", "got DateTimeZone|string"),
        ("if ($flag) { $tz = new \\DateTimeZone('UTC'); } return $tz;", "got DateTimeZone|string"),
        ("$tz = new \\DateTimeZone('UTC'); if ($flag) { $tz = 'UTC'; } return $tz;", "got DateTimeZone|string"),
    ] {
        let source = format!("<?php function z(\\DateTimeZone|string $tz, bool $flag): \\DateTimeZone {{ {body} }}");
        let error = check_source(&source).expect_err(body);
        assert!(error.contains(&format!("return type expects DateTimeZone, {got}")), "{body}: {error}");
    }
}

/// A store outside the union still fails, and a by-reference parameter keeps its declared union.
#[test]
fn test_union_store_narrowing_keeps_storage_and_reference_contracts() {
    expect_error(
        "<?php function z(\\DateTimeZone|string $tz): \\DateTimeZone { $tz = 5; return $tz; }",
        "return type expects DateTimeZone, got int",
    );
    expect_error(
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
        let error = check_source(&source).expect_err(body);
        assert!(error.contains("parameter $m expects string, got string|null"), "{body}: {error}");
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
        let error = check_source(&source).expect_err(body);
        assert!(error.contains("return type expects") && error.contains("DateTimeZone")
            && error.contains("got ") && error.contains('|'), "{body}: {error}");
    }
}

/// A store narrows only on a non-null proof: a missing array element reads null, which php
/// rejects at the `string` return, so the read keeps the binding's declared union.
#[test]
fn test_union_store_narrowing_needs_a_non_null_proof() {
    for body in ["$x = $a[99];", "$x = \\is_int($x) ? $a[99] : $x;"] {
        let source = format!("<?php function f(int|string $x): string {{ $a = ['ok']; {body} return $x; }}");
        let error = check_source(&source).expect_err(body);
        assert!(error.contains("return type expects string, got int|string"), "{body}: {error}");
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
        // A wider store after the chain.
        ("int|string|array $v",
            "if (\\is_int($v)) { $v = [$v]; } elseif (\\is_string($v)) { $v = [$v]; } $v = 'x';"),
    ] {
        let source = format!("<?php function f({params}): array {{ {body} return $v; }}");
        let error = check_source(&source).expect_err(body);
        assert!(error.contains("return type expects array, got "), "{body}: {error}");
    }
    // A by-reference parameter keeps its declared union: the caller can write it.
    expect_error(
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
        let error = check_source(&source).expect_err(body);
        assert!(error.contains("return type expects array, got "), "{body}: {error}");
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
        "if ($service === null) { $service = new Service(); } elseif ($flag) { $service->poke(); } $service = null;",
    ] {
        let source = format!("<?php class Service {{ public function poke(): void {{}} }}
function wipe(?Service &$x): void {{ $x = null; }}
function get(?Service $service, ?Service $replacement, bool $flag, bool $other): Service {{ {branch} return $service; }}");
        let error = check_source(&source).expect_err(branch);
        assert!(error.contains("return type expects Service, got Service|null"), "{branch}: {error}");
    }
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

/// `is_object()` proves nothing about a local that a reference or a captured variable can rewrite
/// before the read, and a failed guard keeps the array and string forms of a callable.
#[test]
fn test_is_object_guard_keeps_what_it_cannot_exclude() {
    for body in [
        "function f(array|A $d): int { $r = &$d; if (is_object($d)) { return 0; } $r = new A; return need($d); }",
        "function f(array|A $d): int { $set = function () use (&$d) { $d = new A; }; if (is_object($d)) { return 0; } $set(); return need($d); }",
        "function f(array|A &$d): int { if (is_object($d)) { return 0; } return need($d); }",
        "function f(array|A $d): int { if (is_object($d)) { return need($d); } return 0; }",
        "function f(callable $d): int { if (is_object($d)) { return 0; } return need($d); }",
        "function f(array|A $d): int { if (is_object($d) || rand(0, 1)) { return need($d); } return 0; }",
    ] {
        let source = format!("<?php class A {{}} function need(array $a): int {{ return count($a); }} {body}");
        let error = check_source(&source).expect_err(body);
        assert!(error.contains("parameter $a expects array"), "{body}: {error}");
    }
}

/// A truthiness guard proves nothing on its false side or about a local an alias can rewrite.
#[test]
fn test_truthy_guard_keeps_what_it_cannot_exclude() {
    for body in [
        "function f(?string $t): string { if ($t) { return 'x'; } return need($t); }",
        "function f(?string $t): string { $r = &$t; if ($t) { $r = null; return need($t); } return 'x'; }",
        "function f(?string $t): string { $clear = function () use (&$t) { $t = null; }; if ($t) { $clear(); return need($t); } return 'x'; }",
        "function f(?string &$t): string { if ($t) { return need($t); } return 'x'; }",
        "function f(?string $t, int $a): string { if ($t || $a) { return need($t); } return 'x'; }",
    ] {
        let source = format!("<?php function text(int $a): ?string {{ return $a ? 'a' : null; }} function need(string $s): string {{ return $s; }} {body}");
        let error = check_source(&source).expect_err(body);
        assert!(error.contains("parameter $s expects string"), "{body}: {error}");
    }
}

/// Joining the alternatives of an `||` guard states no more than their union: `array` alone does
/// not accept it, a scalar member keeps the value `mixed`, and so does an alias that can rewrite it.
#[test]
fn test_guard_alternatives_are_not_narrowed_to_one_member() {
    for (body, message) in [
        ("function f(mixed $v): array { if (is_array($v) || $v instanceof A) { return $v; } return []; }", "return type expects array"),
        ("function f(mixed $v): array|A|null { return is_array($v) || is_string($v) ? $v : null; }", "got mixed"),
        ("function f(mixed $v): array|A|null { return is_array($v) || $v instanceof A || $v === 1 ? $v : null; }", "got mixed"),
        ("function f(mixed $v): array|A|null { $r = &$v; if (is_array($v) || $v instanceof A) { $r = 5; return $v; } return null; }", "got mixed"),
        ("function f(mixed &$v): array|A|null { return is_array($v) || $v instanceof A ? $v : null; }", "got mixed"),
    ] {
        let source = format!("<?php class A {{}} {body}");
        let error = check_source(&source).expect_err(body);
        assert!(error.contains(message), "{body}: {error}");
    }
}

/// A loop that a `break` or a `goto` can leave, whose condition never fails, or whose local an
/// alias can rewrite, proves nothing about the value after it. Neither does one operand of a `&&`
/// condition, since the other may be the one that failed.
#[test]
fn test_loop_exit_condition_needs_to_be_the_only_way_out() {
    for body in [
        "$i = 0; do { $v = lists($i++); if ($i === 1) { break; } } while ($v === false); return need($v);",
        "$i = 0; do { $v = lists($i++); switch ($i) { case 1: break 2; } } while ($v === false); return need($v);",
        "$i = 0; do { $v = lists($i++); if ($i === 1) { goto out; } } while ($v === false); out: return need($v);",
        "$i = 0; do { $v = lists($i++); } while ($v === false && $i < 5); return need($v);",
        "$i = 0; do { $v = lists($i++); if ($i > 3) { break; } } while (true); return need($v);",
        "$i = 0; $v = lists(0); $r = &$v; do { $v = lists($i++); } while ($v === false); $r = false; return need($v);",
        "for ($i = 0, $v = lists(0); $v === false; $v = lists(++$i)) { if ($i === 1) { break; } } return need($v);",
        "for ($i = 0, $v = lists(0); $v === false && $i < 2; $v = lists(++$i)) { } return need($v);",
        "for ($i = 0, $v = lists(0); ; $v = lists(++$i)) { if ($i === 1) { break; } } return need($v);",
        "for ($i = 0, $v = lists(0); $v === false; $v = lists(++$i)) { while (true) { if ($i > 1) { break 2; } break; } } return need($v);",
        "for ($i = 0, $v = lists(0); $i < 2; $v = lists(++$i)) { if ($v === false) { continue; } } return need($v);",
    ] {
        let source = format!("<?php function lists(int $i): array|false {{ return $i > 1 ? [1] : false; }} function need(array $a): int {{ return count($a); }} function f(): int {{ {body} }}");
        let error = check_source(&source).expect_err(body);
        assert!(error.contains("parameter $a expects array"), "{body}: {error}");
    }
}

/// A local bound by a condition operand keeps its type once a reference or a by-reference
/// capture addresses it: storing another type there left the alias reading foreign storage.
#[test]
fn test_operand_binding_with_an_alias_cannot_change_type() {
    for body in [
        "if ($a && $t = s($a)) { $r = &$t; $t = 5; } return 0;",
        "if ($a && $t = s($a)) { } $r = &$t; $t = [1]; return 0;",
        "if ($a && $t = s($a)) { } $f = function () use (&$t) { return 1; }; $t = 5; return $f();",
    ] {
        let source = format!("<?php function s(int $a): string {{ return 's' . $a; }} function f(int $a): int {{ {body} }}");
        let error = check_source(&source).expect_err(body);
        assert!(error.contains("cannot reassign $t"), "{body}: {error}");
    }
}

/// Returns the line, column and message of every error the program is refused with, in order.
fn reported_errors(source: &str) -> Vec<(u32, u32, String)> {
    let mut errors: Vec<_> = check_source_full(source).expect_err(source).flatten().into_iter()
        .map(|error| (error.span.line as u32, error.span.col as u32, error.message)).collect();
    errors.sort();
    errors
}

/// A body that type-checks with some guard facts is not blamed for the errors it has with the
/// facts another, really wrong body was last checked with.
#[test]
fn test_refused_program_reports_only_the_real_errors() {
    // The errors expected in `source`: one at the argument of each `strlen([])`.
    let expected = |source: &str| -> Vec<(u32, u32, String)> {
        source.lines().zip(1..).filter_map(|(line, number)| {
            let column = line.find("strlen([])")? + "strlen(".len() + 1;
            Some((number, column as u32, "strlen(): Argument #1 ($string) must be of type string, array given".to_string()))
        }).collect()
    };
    let valid = "function ok(string|false $t, int $c): string|false { if ($t) { $y = $t; if ($c) { $y = false; } return $y; } return false; }";
    let single = format!("<?php\n{valid}\nfunction bad(): int {{ return strlen([]); }}\necho ok('a', 0);");
    assert_eq!(reported_errors(&single), expected(&single));

    // `raised` and `mixed` need the facts their guards prove, `ok` and `both` must not get them,
    // and each wrong call is reported alone.
    let several = format!("<?php\n{valid}\n\
function need(string $s): string {{ return $s; }}\n\
function raised(?string $t): string {{ if ($t) {{ return need($t); }} return ''; }}\n\
function both(string|false $t, int $c): string|false {{ if ($t) {{ $y = $t; if ($c) {{ $y = false; }} echo strlen([]); return $y; }} return false; }}\n\
class A {{ function mixed(?string $t): int {{ if ($t) {{ need($t); }} return strlen([]); }} }}\n\
echo ok('a', 0), raised('q'), both('a', 0);");
    assert_eq!(expected(&several).len(), 2);
    assert_eq!(reported_errors(&several), expected(&several));
}
