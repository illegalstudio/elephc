//! Purpose:
//! Integration or regression tests for end-to-end codegen coverage of object classes, including class empty, class object aliasing, and class constructor calls method.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Inline PHP fixtures are compiled to native binaries and assertions compare stdout or expected failures.

use super::*;

/// Verifies that PHP 8 semi-reserved keywords are usable as member names end-to-end: an
/// instance method (`self`), a static method (`new`), an instance method via `->parent()`,
/// a property accessed as `->list`, and a class constant `FN` accessed via `::`. Mirrors PHP,
/// which outputs "3|7|9|11|5".
#[test]
fn test_keyword_named_members() {
    let out = compile_and_run(
        r#"<?php
class Widget {
    public $list = 7;
    const FN = 5;
    public function self() { return 3; }
    public function parent() { return 9; }
    public static function new() { return 11; }
}
$w = new Widget();
echo $w->self(), "|";
echo $w->list, "|";
echo $w->parent(), "|";
echo Widget::new(), "|";
echo Widget::FN;
"#,
    );
    assert_eq!(out, "3|7|9|11|5");
}

/// Verifies that the semi-reserved rule also holds when the `::` receiver is dynamic. The
/// named-class form (`Widget::new()`, covered above) is parsed by the prefix parser, while
/// `$cls::do()` goes through the postfix loop — which used to accept only a plain identifier
/// and rejected every keyword with "Expected method name after '::'". Symfony's generated DI
/// container dispatches every service factory through exactly that shape
/// (`$class::do($this, $lazyLoad)` in `Container::load()`), so the two paths must agree.
/// PHP outputs "do:1|list:2|print:3|for:4".
#[test]
fn test_keyword_named_static_members_via_dynamic_class() {
    let out = compile_and_run(
        r#"<?php
class K {
    public static function do($n) { return "do:$n"; }
    public static function list($n) { return "list:$n"; }
    public static function print($n) { return "print:$n"; }
    public static function for($n) { return "for:$n"; }
}
$cls = 'K';
echo $cls::do(1), "|";
echo $cls::list(2), "|";
echo $cls::print(3), "|";
echo $cls::for(4);
"#,
    );
    assert_eq!(out, "do:1|list:2|print:3|for:4");
}

/// Verifies that an empty class (no properties or methods) can be instantiated and
/// emits the expected "ok" output, confirming object allocation works for minimal classes.
#[test]
fn test_class_empty() {
    let out = compile_and_run(
        r#"<?php
class Blank {}
$e = new Blank();
echo "ok";
"#,
    );
    assert_eq!(out, "ok");
}

/// Verifies `get_class()` preserves valid object lookup and throws PHP's catchable
/// `TypeError` for a statically known string argument.
#[test]
fn test_get_class_rejects_static_non_object_with_type_error() {
    let out = compile_and_run(
        r#"<?php
class StaticClassLookup {}
echo get_class(new StaticClassLookup()), "\n";
try {
    get_class("not-an-object");
} catch (TypeError $error) {
    echo get_class($error), ": ", $error->getMessage();
}
"#,
    );
    assert_eq!(
        out,
        "StaticClassLookup\nTypeError: get_class(): Argument #1 ($object) must be of type object, string given"
    );
}

/// Verifies a runtime-selected non-object in a `mixed` cell raises a catchable
/// `TypeError` instead of taking the old empty-string branch.
#[test]
fn test_get_class_rejects_runtime_mixed_non_object_with_type_error() {
    let out = compile_and_run(
        r#"<?php
class RuntimeClassLookup {}
function runtime_class_subject(int $selector): mixed {
    return $selector > 1 ? new RuntimeClassLookup() : "not-an-object";
}
try {
    get_class(runtime_class_subject($argc));
} catch (TypeError $error) {
    echo get_class($error), ": ", $error->getMessage();
}
"#,
    );
    assert_eq!(
        out,
        "TypeError: get_class(): Argument #1 ($object) must be of type object, string given"
    );
}

/// Verifies `get_parent_class()` shares the corrected TypeError behavior while
/// retaining object and runtime class-string lookup for valid child classes.
#[test]
fn test_get_parent_class_rejects_invalid_static_and_mixed_arguments() {
    let out = compile_and_run(
        r#"<?php
class ParentLookupBase {}
class ParentLookupChild extends ParentLookupBase {}
function runtime_parent_subject(bool $valid): mixed {
    return $valid ? "ParentLookupChild" : 42;
}
echo get_parent_class(new ParentLookupChild()), "|";
echo get_parent_class(runtime_parent_subject(true)), "\n";
try {
    get_parent_class(42);
} catch (TypeError $error) {
    echo get_class($error), ": ", $error->getMessage(), "\n";
}
try {
    get_parent_class(runtime_parent_subject(false));
} catch (TypeError $error) {
    echo get_class($error), ": ", $error->getMessage(), "\n";
}
"#,
    );
    assert_eq!(
        out,
        "ParentLookupBase|ParentLookupBase\n\
TypeError: get_parent_class(): Argument #1 ($object_or_class) must be an object or a valid class name, int given\n\
TypeError: get_parent_class(): Argument #1 ($object_or_class) must be an object or a valid class name, int given\n"
    );
}

/// Verifies PHP's `$object->staticMethod()` shape resolves statically: the receiver is
/// evaluated for side effects but never passed as `$this`, and the call returns the
/// static method's value. Regression for the tidy `repairString()` instance-form fixture.
#[test]
fn test_static_method_through_an_instance_expression() {
    let out = compile_and_run(
        r#"<?php
class StaticOnly {
    public static function value(): string { return "ok"; }
}
$object = new StaticOnly;
echo $object->value(), "\n";
echo (new StaticOnly)->value();
"#,
    );
    assert_eq!(out.trim_end(), "ok\nok");
}

/// A private/protected static method reached through an object still throws the recorded
/// access `Error`; the static-only reroute never runs it. The nullsafe form applies the
/// same check to a non-null receiver and still yields null without evaluating it on null.
#[test]
fn test_inaccessible_static_method_through_instance_throws_access_error() {
    let out = compile_and_run(
        r#"<?php
class StaticAccessBox {
    private function hidden(): string { return "hidden"; }
    private static function secret(): string { return "secret"; }
    protected static function guarded(): string { return "guarded"; }
}
try {
    echo (new StaticAccessBox)->secret();
} catch (Error $error) {
    echo $error->getMessage(), "\n";
}
try {
    echo (new StaticAccessBox)->guarded();
} catch (Error $error) {
    echo $error->getMessage(), "\n";
}
try {
    echo (new StaticAccessBox)?->hidden();
} catch (Error $error) {
    echo $error->getMessage(), "\n";
}
try {
    echo (new StaticAccessBox)?->secret();
} catch (Error $error) {
    echo $error->getMessage(), "\n";
}
$null = null;
var_dump($null?->secret());
"#,
    );
    assert_eq!(
        out,
        "Call to private method StaticAccessBox::secret() from global scope\n\
Call to protected method StaticAccessBox::guarded() from global scope\n\
Call to private method StaticAccessBox::hidden() from global scope\n\
Call to private method StaticAccessBox::secret() from global scope\n\
NULL\n"
    );
}

/// `$object->staticMethod()` binds `static` to the object's runtime class and dispatches
/// an override declared by a subclass, even when the receiver is a base-typed parameter.
#[test]
fn test_static_method_through_instance_binds_runtime_class() {
    let out = compile_and_run(
        r#"<?php
class StaticDispatchBase {
    public static function value(): string { return "base:" . static::class; }
}
class StaticDispatchChild extends StaticDispatchBase {
    public static function value(): string { return "child:" . static::class; }
}
function callStaticThroughBase(StaticDispatchBase $object): string {
    return $object->value();
}
$base = new StaticDispatchBase;
$child = new StaticDispatchChild;
echo callStaticThroughBase($base), "\n";
echo callStaticThroughBase($child), "\n";
echo $child?->value(), "\n";
"#,
    );
    assert_eq!(out, "base:StaticDispatchBase\nchild:StaticDispatchChild\nchild:StaticDispatchChild\n");
}

/// Verifies a named class can be instantiated without constructor parentheses.
#[test]
fn test_class_instantiation_without_constructor_parentheses() {
    let out = compile_and_run(
        r#"<?php
class B {
    public string $tag = "ok";
}
$b = new B;
echo $b->tag;
"#,
    );
    assert_eq!(out, "ok");
}

/// Verifies that assigning an object to a second variable shares the same instance.
/// Both variables reference the same heap object, so mutating via one is visible via the other.
#[test]
fn test_class_dynamic_instantiation() {
    // `new $variable()` dispatches known class names through the same AOT
    // allocation path as `new ClassName()`. Known names yield object Mixed cells.
    let out = compile_and_run(
        r#"<?php
class Foo {}
class Bar {}
$cls = "Foo";
$obj = new $cls();
$cls2 = "Bar";
$obj2 = new $cls2();
echo gettype($obj) . "|" . gettype($obj2);
"#,
    );
    assert_eq!(out, "object|object");
}

/// Verifies a class-string variable can be instantiated without constructor parentheses.
#[test]
fn test_class_dynamic_instantiation_without_constructor_parentheses() {
    let out = compile_and_run(
        r#"<?php
class DynamicBox {
    public int $n = 7;
}
$cls = "DynamicBox";
$o = new $cls;
echo $o->n;
"#,
    );
    assert_eq!(out, "7");
}

/// Verifies compiled PHP output for class dynamic instantiation runs property defaults.
#[test]
fn test_class_dynamic_instantiation_runs_property_defaults() {
    // `new $var()` must apply declared property defaults through the same
    // allocation path as `new ClassName()`. Previously these read back as
    // 0/null.
    let out = compile_and_run(
        r#"<?php
class C {
    public int $n = 7;
    public string $s = "hi";
    public float $f = 1.5;
    public bool $b = true;
    public array $a = [1, 2, 3];
}
$cls = "C";
$o = new $cls();
echo $o->n . "|" . $o->s . "|" . $o->f . "|" . ($o->b ? "T" : "F") . "|" . count($o->a);
"#,
    );
    assert_eq!(out, "7|hi|1.5|T|3");
}

/// Verifies that a by-name allocation gives every object-owned reference property its ref-cell.
///
/// A property that has a reference taken to it anywhere in the program (`$r = &$this->second`)
/// stops holding a value: its slot holds a POINTER to a 16-byte cell the object owns, and every
/// read and every write dereferences it — including the `$this->second = false` that the
/// property-default thunk runs. The direct allocator allocates those cells right after zeroing
/// the layout; `__rt_new_by_name` did not, so the FIRST property default stored through the null
/// the zero-fill left behind and the process died on SIGSEGV with no PHP-level diagnostic. The
/// `$direct` half is the matched control: it takes the direct allocator and always worked.
///
/// Both defaults are asserted, not just the reference one: the fault was a store through a null
/// pointer, so a test that only read the reference property back would pass on an object whose
/// cell was allocated but never given its default.
#[test]
fn test_class_dynamic_instantiation_allocates_owned_reference_property_cells() {
    let out = compile_and_run(
        r#"<?php
class RefDefaults {
    private bool $first = true;
    private bool $second = false;
    public function bind(): void { $r = &$this->second; $r = true; }
    public function show(): string {
        return ($this->first ? "T" : "F") . ($this->second ? "T" : "F");
    }
}
$direct = new RefDefaults();
$cls = "RefDefaults";
$byname = new $cls();
echo $direct->show() . "|" . $byname->show() . "|";
$byname->bind();
echo $byname->show();
"#,
    );
    assert_eq!(out, "TF|TF|TT");
}

/// Verifies a by-name allocation ZEROES the reference cells it creates, not just allocates them.
///
/// A refcounted default goes through `release_previous_referenced_value` first: it loads whatever
/// the cell currently holds and hands it to `__rt_heap_free_safe`. A cell that exists but carries
/// the allocator's leftover bytes therefore frees a garbage pointer on the very first store, so
/// allocating the cell is only half the contract — it must arrive zeroed, exactly as the direct
/// allocator's `emit_owned_reference_property_cell` leaves it.
#[test]
fn test_class_dynamic_instantiation_zeroes_owned_reference_property_cells() {
    let out = compile_and_run(
        r#"<?php
class RefStringDefault {
    private string $text = "hello";
    public function bind(): void { $r = &$this->text; $r = "bye"; }
    public function show(): string { return $this->text; }
}
$cls = "RefStringDefault";
$o = new $cls();
echo $o->show() . "|";
$o->bind();
echo $o->show();
"#,
    );
    assert_eq!(out, "hello|bye");
}

/// Verifies that dynamic instantiation forwards constructor arguments.
#[test]
fn test_class_dynamic_instantiation_runs_constructor_args() {
    let out = compile_and_run(
        r#"<?php
class C {
    public int $x = 1;
    public function __construct(int $x) { $this->x = $x; }
}
$cls = "C";
$o = new $cls(7);
echo $o->x;
"#,
    );
    assert_eq!(out, "7");
}

/// Verifies planned dynamic construction keeps the class-name value alive while constructor
/// arguments mutate the associative array from which that class name was read.
#[test]
fn test_dynamic_instantiation_keeps_class_name_alive_across_argument_mutation() {
    let out = compile_and_run(
        r#"<?php
class RuntimeFactory {
    public function __construct($options) { echo $options['project_dir']; }
}
$state = ['runtime' => 'RuntimeFactory', 'options' => []];
echo 'before|';
$runtime = new $state['runtime']($state['options'] += ['project_dir' => 'ctor']);
echo '|after';
"#,
    );
    assert_eq!(out, "before|ctor|after");
}

/// Verifies a dynamic constructor accepts a sole spread from a declared `array` property in
/// both runtime storage shapes. Associative keys are intentionally reversed relative to the
/// constructor parameters so the descriptor planner must bind names instead of insertion order.
#[test]
fn test_dynamic_constructor_spreads_declared_array_property_by_runtime_shape() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class SpreadTarget {
    public string $value;
    public function __construct(string $first, string $second) {
        $this->value = $first . ":" . $second;
    }
}
class SpreadHolder { public array $args = []; }
class ThrowSpreadTarget {
    public function __construct(string $value) {
        global $escaped;
        $escaped = $this;
        throw new RuntimeException($value);
    }
    public function __destruct() { echo "|unexpected-destructor"; }
}
function runtimeArgs(): array {
    echo "|source";
    return ["value" => "caught"];
}

$class = SpreadTarget::class;
$holder = new SpreadHolder();
$holder->args = ["left", "right"];
$indexed = new $class(...$holder->args);
$holder->args = ["second" => "B", "first" => "A"];
$assoc = new $class(...$holder->args);
echo $indexed->value . "|" . $assoc->value;
$class = ThrowSpreadTarget::class;
$escaped = null;
try {
    new $class(...runtimeArgs());
} catch (Throwable $error) {
    echo "|" . $error->getMessage();
}
echo $escaped instanceof ThrowSpreadTarget ? "|escaped" : "|missing-escape";
$escaped = null;
echo "|after";
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "left:right|A:B|source|caught|escaped|after");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected spread argument containers to be released, got: {}",
        out.stderr
    );
}

/// Verifies dynamic constructors merge explicit prefixes and multiple declared-array spreads.
/// The large packed segment forces accumulator growth, while the second construction proves that
/// positional entries bind before out-of-parameter-order names from a later associative source.
#[test]
fn test_dynamic_constructor_merges_multiple_declared_array_spreads() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class MultiSpreadHolder { public array $args = []; }
class PackedSpreadTarget {
    public string $value;
    public function __construct(string $prefix, ...$rest) {
        $this->value = $prefix . ":" . count($rest) . ":" . $rest[0] . ":" . $rest[19];
    }
}
class OrderedSpreadTarget {
    public string $value;
    public function __construct(string $first, string $second, string $third) {
        $this->value = $first . ":" . $second . ":" . $third;
    }
}
function readSpread(string $marker, MultiSpreadHolder $holder): array {
    echo $marker;
    return $holder->args;
}

$packed = new MultiSpreadHolder();
$packed->args = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19];
$class = PackedSpreadTarget::class;
$large = new $class("prefix", ...readSpread("p", $packed));
echo "|" . $large->value . "|";

$named = new MultiSpreadHolder();
$named->args = ["third" => "C", "second" => "B"];
$positional = new MultiSpreadHolder();
$positional->args = ["A"];
$empty = new MultiSpreadHolder();
$class = OrderedSpreadTarget::class;
$ordered = new $class(
    ...readSpread("i", $positional),
    ...readSpread("n", $named),
    ...readSpread("e", $empty),
);
echo $ordered->value;
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "p|prefix:20:0:19|ineA:B:C");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected multi-spread argument owners to be released, got: {}",
        out.stderr
    );
}

/// Verifies runtime call unpacking rejects duplicate names and positional entries after a named
/// entry before evaluating later arguments. Every diagnostic remains a catchable PHP `Error`.
#[test]
fn test_dynamic_constructor_rejects_invalid_multiple_spreads_at_source_order_point() {
    let source = r#"<?php
class InvalidSpreadHolder { public array $args = []; }
class InvalidSpreadTarget {
    public function __construct(...$values) {}
}
function invalidSpread(string $marker, InvalidSpreadHolder $holder): array {
    echo $marker;
    return $holder->args;
}
function skippedSpreadArgument(): string {
    echo "L";
    return "later";
}
function explicitDuplicateValue(): string {
    echo "v";
    return "again";
}

$first = new InvalidSpreadHolder();
$first->args = [
    "n0" => 0, "n1" => 1, "n2" => 2, "n3" => 3, "n4" => 4, "n5" => 5,
    "n6" => 6, "n7" => 7, "n8" => 8, "n9" => 9, "n10" => 10,
    "n11" => 11, "n12" => 12, "second" => "B",
];
$duplicate = new InvalidSpreadHolder();
$duplicate->args = ["second" => "again"];
$class = InvalidSpreadTarget::class;
try {
    new $class(
        ...invalidSpread("a", $first),
        ...invalidSpread("b", $duplicate),
        third: skippedSpreadArgument(),
    );
} catch (Throwable $error) {
    echo "|" . get_class($error) . "|" . $error->getMessage();
}

$longName = "LONG_DYNAMIC_ARGUMENT_NAME";
$longFirst = new InvalidSpreadHolder();
$longFirst->args = [$longName => "first"];
$longDuplicate = new InvalidSpreadHolder();
$longDuplicate->args = [$longName => "again"];
try {
    new $class(
        ...invalidSpread("|l", $longFirst),
        ...invalidSpread("m", $longDuplicate),
        third: skippedSpreadArgument(),
    );
} catch (Throwable $error) {
    echo "|" . get_class($error) . "|" . (strlen($error->getMessage()) > 65536 ? "long" : "short");
}

$explicit = new InvalidSpreadHolder();
$explicit->args = ["second" => "B"];
try {
    new $class(...invalidSpread("|e", $explicit), second: explicitDuplicateValue());
} catch (Throwable $error) {
    echo "|" . get_class($error) . "|" . $error->getMessage();
}

$namedFirst = new InvalidSpreadHolder();
$namedFirst->args = ["second" => "B"];
$numericLater = new InvalidSpreadHolder();
$numericLater->args = [0 => "A", "second" => "again"];
try {
    new $class(
        ...invalidSpread("|x", $namedFirst),
        ...invalidSpread("y", $numericLater),
        third: skippedSpreadArgument(),
    );
} catch (Throwable $error) {
    echo "|" . get_class($error) . "|" . $error->getMessage();
}

$invalid = new InvalidSpreadHolder();
$invalid->args = ["second" => "B", 0 => "A"];
try {
    new $class(...invalidSpread("|i", $invalid), third: skippedSpreadArgument());
} catch (Throwable $error) {
    echo "|" . get_class($error) . "|" . $error->getMessage();
}
"#
    .replace("LONG_DYNAMIC_ARGUMENT_NAME", &"k".repeat(65_537));
    let out = compile_and_run_with_heap_debug(&source);
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        "ab|Error|Named parameter $second overwrites previous argument\
         |lm|Error|long\
         |ev|Error|Named parameter $second overwrites previous argument\
         |xy|Error|Cannot use positional argument after named argument during unpacking\
         |i|Error|Cannot use positional argument after named argument during unpacking"
    );
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected rejected spread sources and errors to be released, got: {}",
        out.stderr
    );
}

/// Releases converted variadic values after normal and throwing dynamic construction.
#[test]
fn test_dynamic_constructor_multiple_spreads_release_variadic_tail_on_throw() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class MultiSpreadThrowTarget {
    public function __construct(string $prefix, bool $shouldThrow, ...$rest) {
        echo $prefix, ':', count($rest), ':', $rest[0], ':', $rest[2], '|';
        if ($shouldThrow) {
            throw new Exception('stop');
        }
    }
}
$class = 'MultiSpreadThrowTarget';
new $class('n', false, ...[4, 5], ...[6]);
try {
    new $class('p', true, ...[1, 2], ...[3]);
} catch (Exception $error) {
    echo $error->getMessage(), '|after';
}
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "n:3:4:6|p:3:1:3|stop|after");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected the exceptional variadic tail owner to be released, got: {}",
        out.stderr
    );
}

/// Verifies that dynamic instantiation uses SPL-specific runtime storage initialization.
#[test]
fn test_class_dynamic_instantiation_uses_spl_storage() {
    let out = compile_and_run(
        r#"<?php
$cls = "SplFixedArray";
$a = new $cls(2);
$a[0] = "x";
echo count($a) . ":" . $a[0];
"#,
    );
    assert_eq!(out, "2:x");
}

/// Verifies that dynamic class-string lookup follows PHP's case-insensitive class rules.
#[test]
fn test_class_dynamic_instantiation_is_case_insensitive() {
    let out = compile_and_run(
        r#"<?php
function pick_class(): string {
    return "mixedcase";
}
class MixedCase {
    public int $x = 0;
    public function __construct(int $x) { $this->x = $x; }
}
$cls = pick_class();
$o = new $cls(12);
echo gettype($o) . ":" . $o->x;
"#,
    );
    assert_eq!(out, "object:12");
}

/// Verifies dynamic allocation resolves a global constant used by an instance-property default.
#[test]
fn test_dynamic_instantiation_resolves_global_constant_property_default() {
    let out = compile_and_run(
        r#"<?php
const DYNAMIC_DEFAULT_VALUE = 3;
class DynamicDefaultValue {
    public int $value = DYNAMIC_DEFAULT_VALUE;
}
$class = "DynamicDefaultValue";
$object = new $class();
echo $object->value;
"#,
    );
    assert_eq!(out, "3");
}

/// Verifies `new ClassName();` is valid as a standalone expression statement and preserves
/// constructor side effects.
#[test]
fn test_new_object_expression_statement_runs_constructor() {
    let out = compile_and_run(
        r#"<?php
class SideEffectNew {
    public function __construct() { echo "constructed"; }
}
new SideEffectNew();
"#,
    );
    assert_eq!(out, "constructed");
}

/// Verifies `new $className();` is valid as a standalone expression statement and preserves
/// constructor side effects.
#[test]
fn test_dynamic_new_expression_statement_runs_constructor() {
    let out = compile_and_run(
        r#"<?php
class DynamicSideEffectNew {
    public function __construct() { echo "dynamic"; }
}
$className = "DynamicSideEffectNew";
new $className();
"#,
    );
    assert_eq!(out, "dynamic");
}

/// Verifies `new $c(...)` fills in a builtin constructor's DEFAULT arguments.
///
/// The checker pads a constructor call with its declared defaults only when it can see which
/// constructor it is; `new $c(["a" => 1])` names its class in a string, so it cannot. Codegen knows
/// the class at run time, but by then the arguments are materialized values rather than
/// expressions, and it used to refuse any candidate whose arity did not match exactly — the site
/// fell to the generic allocation path and came back with the constructor never run: `ArrayObject`
/// answered a count of `0` where PHP answers `1`. A padding thunk lowered per (class, argc) pair
/// closes that gap.
///
/// Both arities are here because they fail differently. The zero-argument form has to synthesise
/// EVERY argument, and calling the two-parameter constructor with none of them left `$flags`
/// holding whatever the register happened to carry — a fatal about an impossible array size.
///
/// The reads go through the METHODS, not `count($o)` and `$o["a"]`: those two dispatch through a
/// `mixed` value, which does not reach a synthetic class's `Countable`/`ArrayAccess` at all, and a
/// statically built `ArrayObject` fails them identically. That is a separate defect, and pinning it
/// here would tie this test to it.
#[test]
fn test_dynamic_new_pads_builtin_constructor_defaults() {
    let out = compile_and_run(
        r#"<?php
$c = "ArrayObject";
$one = new $c(["a" => 1]);
echo $one->count(), ":", $one->offsetGet("a"), "
";
$none = new $c();
$none->append(7);
echo $none->count(), ":", $none->offsetGet(0), "
";
"#,
    );
    assert_eq!(out, "1:1
1:7
");
}

/// Verifies dynamic instantiation of an unknown class exits with PHP's class-not-found fatal.
#[test]
fn test_dynamic_instantiation_missing_class_is_fatal() {
    let err = compile_and_run_expect_failure(
        r#"<?php
class Has { public int $x = 9; }
$missing = "Nope";
$bad = new $missing();
"#,
    );
    assert!(err.contains("Fatal error: Uncaught Error: Class \"Nope\" not found"), "{err}");
}

/// Verifies a standalone dynamic-new statement uses the same class-not-found fatal.
#[test]
fn test_dynamic_new_expression_statement_missing_class_is_fatal() {
    let err = compile_and_run_expect_failure(
        r#"<?php
$missing = "Nope";
new $missing();
"#,
    );
    assert!(err.contains("Fatal error: Uncaught Error: Class \"Nope\" not found"), "{err}");
}

/// Verifies `new $c()` reaches an SPL class the program never spells.
///
/// The SPL surface is registered pay-for-use, and the gate used to ask only whether some name in
/// the program REFERENCED one of those classes. `new $c` carries its class in a value, so nothing
/// was referenced, nothing was registered, and the program compiled and then died with
/// `Class "ArrayObject" not found` where php constructs the object.
///
/// The name is assembled out of an array so no constant fold can put the literal `ArrayObject`
/// back into the program: with the literal present the gate opens for the OLD reason and the test
/// passes without exercising the fix.
#[test]
fn test_dynamic_new_reaches_unspelled_spl_class() {
    let out = compile_and_run(
        r#"<?php
$parts = ["Array", "Object"];
$c = $parts[0] . $parts[1];
$o = new $c(["a" => 1]);
echo get_class($o), ":", $o->count(), "
";
"#,
    );
    assert_eq!(out, "ArrayObject:1\n");
}

/// Verifies `new $c()` refuses a USER constructor it cannot satisfy, with php's wording.
///
/// A static `new K()` is a compile error, but `new $c()` cannot be checked that way, and the site
/// fell through to the runtime fallback — which allocates by name and never runs the constructor.
/// The object came back built out of its property defaults, so this answered `K v='defaut'` where
/// php raises `ArgumentCountError`: no diagnostic, wrong object.
#[test]
fn test_dynamic_new_too_few_arguments_is_argument_count_error() {
    let err = compile_and_run_expect_failure(
        r#"<?php
class K { public $v = "defaut"; function __construct($x) { $this->v = $x; } }
$c = "K";
$o = new $c();
echo $o->v, "
";
"#,
    );
    assert!(
        err.contains(
            "Fatal error: Uncaught ArgumentCountError: Too few arguments to function \
             K::__construct(), 0 passed in"
        ),
        "{err}"
    );
    assert!(err.contains("and exactly 1 expected"), "{err}");
}

/// Verifies the same refusal for a BUILTIN constructor, which php words differently.
///
/// php prints `expects at least 1 argument, 0 given` for an internal class and
/// `Too few arguments to function …` for a user one, so both shapes are reproduced rather than
/// one being used for everything. `at least` rather than `exactly` because `IteratorIterator`
/// declares an optional second parameter.
#[test]
fn test_dynamic_new_too_few_arguments_builtin_uses_internal_wording() {
    let err = compile_and_run_expect_failure(
        r#"<?php
$parts = ["Iterator", "Iterator"];
$c = $parts[0] . $parts[1];
$o = new $c();
"#,
    );
    assert!(
        err.contains(
            "Fatal error: Uncaught ArgumentCountError: \
             IteratorIterator::__construct() expects at least 1 argument, 0 given"
        ),
        "{err}"
    );
}

/// Verifies `new $c(...)` RUNS a variadic constructor, at every arity.
///
/// A variadic collector is the signature's final parameter and the lowered callee takes it as ONE
/// array — `int ...$r` becomes a single `array<int>` parameter — while the site passes N separate
/// arguments. No site arity ever matched that frame, so the class dropped out of the dynamic-new
/// ladder entirely and `__rt_new_by_name` allocated it with the constructor NEVER RUN: the object
/// came back holding its property defaults, silently. Measured wrong at 11 of 12 shape/arity
/// combinations, against a static `new V(...)` that works.
///
/// The fix routes every arity through the padding thunk, whose body is PHP the normal call
/// lowering handles — the same path the working static call takes.
#[test]
fn test_dynamic_new_runs_a_variadic_constructor() {
    let out = compile_and_run(
        r#"<?php
class V { public $s = "JAMAIS"; function __construct(...$r) { $this->s = "n=" . count($r); } }
$c = "V";
$a = new $c();
$b = new $c(1);
$d = new $c(1, 2);
$e = new $c(1, 2, 3);
echo $a->s, "|", $b->s, "|", $d->s, "|", $e->s, "
";
"#,
    );
    assert_eq!(out, "n=0|n=1|n=2|n=3\n");
}

/// Verifies the regular parameters keep their own values when a collector follows them.
///
/// The thunk pads only up to the last REGULAR parameter; the collector takes what is left rather
/// than a default. Padding it too would have passed a default expression as the first collected
/// element.
#[test]
fn test_dynamic_new_variadic_keeps_regular_parameters() {
    let out = compile_and_run(
        r#"<?php
class V {
    public $s = "JAMAIS";
    function __construct($a = 5, ...$r) { $this->s = "a=$a n=" . count($r); }
}
$c = "V";
$none = new $c();
$one = new $c(9);
$three = new $c(9, 8, 7);
echo $none->s, "|", $one->s, "|", $three->s, "
";
"#,
    );
    assert_eq!(out, "a=5 n=0|a=9 n=0|a=9 n=2\n");
}

/// Verifies a TYPED collector still collects when the site supplies its element type.
///
/// The guard that stops a mismatched argument reaching the collector is deliberately about the
/// SITE's types, not the declaration's: refusing every typed collector would give up
/// `new $c(7)` on `int ...$r`, which is exactly right. An earlier cut placed the guard where only
/// the declaration was visible and lost this; a second cut compared representations without
/// exempting `Mixed` and lost four more rows, because `Mixed` is the one slot codegen BOXES into
/// rather than reinterpreting.
#[test]
fn test_dynamic_new_typed_variadic_collects_matching_arguments() {
    let out = compile_and_run(
        r#"<?php
class V {
    public $s = "JAMAIS";
    function __construct(int ...$r) { $this->s = "n=" . count($r) . " v0=" . ($r[0] ?? "rien"); }
}
$c = "V";
$none = new $c();
$two = new $c(7, 8);
echo $none->s, "|", $two->s, "
";
"#,
    );
    assert_eq!(out, "n=0 v0=rien|n=2 v0=7\n");
}

/// Verifies a TYPED collector COERCES what php coerces and refuses what php refuses.
///
/// Three answers were wrong here in turn. Materializing an overflow argument AS the declared
/// element type performs no conversion, so `new $c("x")` on `int ...$r` came back holding
/// `4370954896` — the string's ADDRESS read as an integer. Dropping the class from the ladder
/// stopped that but left the site building an object from its property defaults with the
/// constructor never run. Refusing every mismatch reported it, but also refused `new $c("7")` and
/// `new $c(1.5)`, which php CONSTRUCTS.
///
/// The overflow now crosses as `Mixed` — the one slot codegen boxes rather than reinterprets — and
/// the padding thunk casts it down in PHP, where php's coercion rules can be spelled out: anything
/// numeric or boolean reaches an `int` collector, and a value php cannot read as a number raises a
/// `TypeError`, the class php raises too.
///
/// php also prints `Deprecated: Implicit conversion from float 1.5 to int loses precision` for the
/// lossy cases. elephc emits no runtime deprecation notice ANYWHERE, so that is a gap of its own
/// and not of this path; the constructed value matches.
#[test]
fn test_dynamic_new_typed_variadic_refuses_a_mismatched_argument() {
    // The arity where nothing reaches the collector is unaffected and still runs.
    let out = compile_and_run(
        r#"<?php
class V {
    public $s = "SANS-CONSTRUCTEUR";
    function __construct(string $a = "d", int ...$r) { $this->s = "a=$a n=" . count($r); }
}
$c = "V";
$safe = new $c("x");
echo $safe->s, "
";
"#,
    );
    assert_eq!(out, "a=x n=0\n");

    // What php COERCES, this coerces: a numeric string, a lossy float, a bool. The values are
    // php's own, checked against it rather than against what the cast happened to produce.
    let coerced = compile_and_run(
        r#"<?php
class W { public $s = "JAMAIS"; function __construct(int ...$r) { $this->s = implode(",", $r); } }
$c = "W";
echo (new $c("7"))->s, "|", (new $c(1.5))->s, "|", (new $c(2.0))->s, "|", (new $c(true))->s, "|", (new $c(7, "8"))->s, "
";
"#,
    );
    assert_eq!(coerced, "7|1|2|1|7,8\n");

    // What php REFUSES, this refuses, with the class php uses. A cast without the guard would have
    // made this a silent `(int)"x" === 0`, which is the whole reason the guard exists.
    let caught = compile_and_run(
        r#"<?php
class X { public $s = "SANS-CONSTRUCTEUR"; function __construct(int ...$r) { $this->s = "ran"; } }
$c = "X";
foreach (["x", null] as $bad) {
    try {
        $o = new $c($bad);
        echo $o->s, "
";
    } catch (TypeError $e) {
        echo get_class($e), ":", (strpos($e->getMessage(), "X::__construct(): Argument #1") === 0 ? "prefixe-php" : "autre"), "
";
    }
}
"#,
    );
    assert_eq!(caught, "TypeError:prefixe-php\nTypeError:prefixe-php\n");
}

/// Verifies the arity refusal counts a VARIADIC signature the way the checker does.
///
/// A variadic collector is the signature's final parameter and carries no default expression, so
/// counting "parameters without a default" makes `...$rest` look required. That count would refuse
/// `new $c()` on `__construct(...$rest)` — a call php ACCEPTS — so the refusal reuses the checker's
/// own `regular_param_count` rather than restating the rule.
///
/// `__construct($a, ...$rest)` is the boundary that proves the count is right rather than merely
/// switched off for variadics: php DOES refuse this one, because `$a` is required. The wording is
/// `exactly`: php 8.5 says `at least` only for an optional REGULAR parameter and ignores the
/// collector (`php -r` on this class prints "0 passed in … and exactly 1 expected").
///
/// The zero-required side of that boundary — `new $c()` on `__construct(...$rest)` — is NOT
/// asserted here. It reaches a separate, pre-existing hole: a variadic constructor is left out of
/// the dynamic-new ladder at EVERY arity and never runs, so the object comes back built from its
/// property defaults. Measured at 11 of 12 shape/arity combinations. Pinning today's answer would
/// pin that bug, which is what this suite has been burned by before.
#[test]
fn test_dynamic_new_arity_refusal_excludes_the_variadic_collector() {
    let err = compile_and_run_expect_failure(
        r#"<?php
class V { function __construct($a, ...$rest) {} }
$c = "V";
new $c();
"#,
    );
    assert!(
        err.contains(
            "Fatal error: Uncaught ArgumentCountError: Too few arguments to function \
             V::__construct(), 0 passed in"
        ),
        "{err}"
    );
    assert!(err.contains("and exactly 1 expected"), "{err}");
}

/// Verifies the refusal is CATCHABLE, which is what makes it an error object and not a fatal.
///
/// php raises `ArgumentCountError`, a `TypeError` subclass, so all four of these catch it. A bare
/// fatal would satisfy the message assertions above while failing every program that guards.
#[test]
fn test_dynamic_new_argument_count_error_is_catchable() {
    let out = compile_and_run(
        r#"<?php
class K { function __construct($x) {} }
$c = "K";
try {
    new $c();
} catch (TypeError $e) {
    echo get_class($e), "
";
}
"#,
    );
    assert_eq!(out, "ArgumentCountError\n");
}

/// Verifies `new $c(...)` with MORE arguments than a non-variadic constructor declares still runs
/// the constructor, as PHP does: every argument is evaluated once, in source order, and the
/// surplus is ignored.
///
/// The ladder used to drop such a class (no padding thunk covers a surplus), so the site fell to
/// the by-name allocator and returned an object whose constructor never ran: only the class name
/// was printed. Typed, mixed and literal arguments, a constructor with a default, a zero-parameter
/// constructor, and a `func_get_args()` constructor (whose hidden collector already took the
/// thunk path and must keep seeing every argument) are all covered.
#[test]
fn test_dynamic_new_surplus_arguments_run_the_constructor() {
    let out = compile_and_run(
        r#"<?php
class SurplusTyped { public function __construct(string $s) { echo "typed ", $s, "\n"; } }
class SurplusDefault { public function __construct(string $a, string $b = "dflt") { echo "default ", $a, " ", $b, "\n"; } }
class SurplusNone { public function __construct() { echo "none\n"; } }
class SurplusCollect { public function __construct() { echo "collect ", implode(",", func_get_args()), "\n"; } }
function surplusTrace(string $tag): string { echo "eval ", $tag, "\n"; return $tag; }
function surplusMixed(string $c, mixed $v) { $o = new $c($v, 2); echo get_class($o), "\n"; }
function surplusLiteral(string $c) { $o = new $c("x", 2, 3.5); echo get_class($o), "\n"; }
function surplusOrdered(string $c) { $o = new $c(surplusTrace("one"), surplusTrace("two"), surplusTrace("three")); echo get_class($o), "\n"; }
surplusMixed("SurplusTyped", "z");
surplusLiteral("SurplusTyped");
surplusLiteral("SurplusNone");
surplusOrdered("SurplusTyped");
surplusOrdered("SurplusDefault");
surplusOrdered("SurplusCollect");
"#,
    );
    assert_eq!(
        out,
        "typed z\nSurplusTyped\ntyped x\nSurplusTyped\nnone\nSurplusNone\n\
         eval one\neval two\neval three\ntyped one\nSurplusTyped\n\
         eval one\neval two\neval three\ndefault one two\nSurplusDefault\n\
         eval one\neval two\neval three\ncollect one,two,three\nSurplusCollect\n"
    );
}

/// Verifies owned surplus arguments to `new $c(...)` are released once the constructor runs.
///
/// The constructor receives only the declared prefix, so the heap-allocated surplus (a string and
/// an array holding a string) must still be freed by the caller. Before the fix the by-name
/// fallback also left the constructor-less objects' storage behind.
#[test]
fn test_dynamic_new_surplus_owned_arguments_do_not_leak() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class SurplusOwnedOne { public $v; public function __construct(string $a) { $this->v = $a; echo "one ", strlen($a), "\n"; } }
class SurplusOwnedTwo { public function __construct(string $s, array $x = []) { echo "two ", strlen($s), " ", count($x), "\n"; } }
function surplusOwned(string $c) { $o = new $c(str_repeat("x", 40), [1, 2, str_repeat("z", 30)], str_repeat("y", 50)); echo get_class($o), "\n"; }
surplusOwned("SurplusOwnedOne");
surplusOwned("SurplusOwnedTwo");
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, "one 40\nSurplusOwnedOne\ntwo 40 3\nSurplusOwnedTwo\n");
    assert!(
        out.stderr.contains("HEAP DEBUG: leak summary: clean"),
        "expected surplus constructor arguments to be released, got: {}",
        out.stderr
    );
}

/// Verifies dynamic instantiation rejects non-string class expressions instead of returning null.
#[test]
fn test_dynamic_instantiation_non_string_class_name_is_fatal() {
    let err = compile_and_run_expect_failure(
        r#"<?php
$missing = 123;
$bad = new $missing();
"#,
    );
    assert!(
        err.contains("Fatal error: Uncaught Error: Class name must be a valid object or a string"),
        "{err}"
    );
}

/// Verifies compiled PHP output for class object aliasing.
#[test]
fn test_class_object_aliasing() {
    let out = compile_and_run(
        r#"<?php
class Box { public $val = 0; }
$a = new Box();
$a->val = 42;
$b = $a;
echo $b->val;
"#,
    );
    assert_eq!(out, "42");
}

/// Verifies that a constructor can call another method on the same object,
/// ensuring that `$this` is valid and method dispatch works during construction.
#[test]
fn test_class_constructor_calls_method() {
    let out = compile_and_run(
        r#"<?php
class Init { public $ready = 0;
    public function __construct() { $this->setup(); }
    public function setup() { $this->ready = 1; }
}
$i = new Init();
echo $i->ready;
"#,
    );
    assert_eq!(out, "1");
}

/// Verifies that two classes composing each other (Address held inside Person) work correctly,
/// including cross-object method calls and string concatenation with an embedded object property.
#[test]
fn test_class_multiple_classes_composing() {
    let out = compile_and_run(
        r#"<?php
class Address { public $city;
    public function __construct($c) { $this->city = $c; }
}
class Person { public $name; public $address;
    public function __construct($n, $addr) { $this->name = $n; $this->address = $addr; }
    public function info() { return $this->name . " from " . $this->address->city; }
}
$addr = new Address("Rome");
$p = new Person("Marco", $addr);
echo $p->info();
"#,
    );
    assert_eq!(out, "Marco from Rome");
}

/// Verifies that a class property initialized to an empty string behaves correctly:
/// `strlen()` returns 0, concatenation produces the expected pipe-delimited output.
#[test]
fn test_class_empty_string_property() {
    let out = compile_and_run(
        r#"<?php
class Tag { public $label = "";
    public function __construct($l) { $this->label = $l; }
}
$t = new Tag("");
echo strlen($t->label) . "|" . $t->label . "|done";
"#,
    );
    assert_eq!(out, "0||done");
}

/// Verifies that a class property holding a 1000-character string is stored and retrieved
/// correctly, with `strlen()` returning the correct length.
#[test]
fn test_class_long_string_property() {
    let out = compile_and_run(
        r#"<?php
class Buffer { public $data;
    public function __construct($d) { $this->data = $d; }
}
$b = new Buffer(str_repeat("x", 1000));
echo strlen($b->data);
"#,
    );
    assert_eq!(out, "1000");
}

/// Verifies that a method can concatenate multiple string properties and return the result,
/// ensuring `$this` property reads and string concatenation work inside methods.
#[test]
fn test_class_string_concat_in_method() {
    let out = compile_and_run(
        r#"<?php
class Row { public $a; public $b; public $c;
    public function __construct($a, $b, $c) { $this->a = $a; $this->b = $b; $this->c = $c; }
    public function csv() { return $this->a . "," . $this->b . "," . $this->c; }
}
$r = new Row("x", "y", "z");
echo $r->csv();
"#,
    );
    assert_eq!(out, "x,y,z");
}

/// Verifies that a boolean property can be used in a ternary expression,
/// returning the correct branch ("yes" / "no") based on the stored `true` value.
#[test]
fn test_class_bool_property() {
    let out = compile_and_run(
        r#"<?php
class Flag { public $on;
    public function __construct($v) { $this->on = $v; }
}
$f = new Flag(true);
echo $f->on ? "yes" : "no";
"#,
    );
    assert_eq!(out, "yes");
}

/// Verifies that a class property holding an array works with `count()` inside a method,
/// confirming array property reads and the builtin `count()` function work correctly.
#[test]
fn test_class_array_property() {
    let out = compile_and_run(
        r#"<?php
class Stack { public $items;
    public function __construct() { $this->items = [1, 2, 3]; }
    public function size() { return count($this->items); }
}
$s = new Stack();
echo $s->size();
"#,
    );
    assert_eq!(out, "3");
}

/// Stress test: creates 1000 object instances in a loop, updating a reference each time.
/// Verifies that object allocation and last-instance tracking work correctly across many iterations.
#[test]
fn test_class_1000_objects_in_loop() {
    let out = compile_and_run(
        r#"<?php
class Obj { public $id;
    public function __construct($id) { $this->id = $id; }
}
$last = new Obj(0);
for ($i = 1; $i < 1000; $i++) {
    $last = new Obj($i);
}
echo $last->id;
"#,
    );
    assert_eq!(out, "999");
}

/// Verifies that a class with 10 properties initialized in the constructor
/// sums them correctly via a method, ensuring multi-property reads and integer arithmetic.
#[test]
fn test_class_many_properties() {
    let out = compile_and_run(
        r#"<?php
class Big { public $a; public $b; public $c; public $d; public $e;
    public $f; public $g; public $h; public $i; public $j;
    public function __construct() {
        $this->a = 1; $this->b = 2; $this->c = 3; $this->d = 4; $this->e = 5;
        $this->f = 6; $this->g = 7; $this->h = 8; $this->i = 9; $this->j = 10;
    }
    public function sum() {
        return $this->a + $this->b + $this->c + $this->d + $this->e +
               $this->f + $this->g + $this->h + $this->i + $this->j;
    }
}
$b = new Big();
echo $b->sum();
"#,
    );
    assert_eq!(out, "55");
}

/// Verifies deeply nested function calls that build nested HTML tags via string concatenation,
/// ensuring argument evaluation order, nested calls, and string concat work correctly.
#[test]
fn test_deeply_nested_string_function_calls() {
    let out = compile_and_run(
        r#"<?php
function wrap($s, $tag) { return "<" . $tag . ">" . $s . "</" . $tag . ">"; }
echo wrap(wrap(wrap("hello", "b"), "i"), "p");
"#,
    );
    assert_eq!(out, "<p><i><b>hello</b></i></p>");
}

/// Verifies a recursive function that builds a string via repeated concatenation,
/// ensuring recursion, base-case handling, and string concat work correctly.
#[test]
fn test_recursive_string_building() {
    let out = compile_and_run(
        r#"<?php
function repeat_str($s, $n) {
    if ($n <= 0) { return ""; }
    return $s . repeat_str($s, $n - 1);
}
echo repeat_str("ab", 5);
"#,
    );
    assert_eq!(out, "ababababab");
}

/// Verifies that a closure can capture an object via `use($c)` and that the captured
/// reference remains valid after multiple method calls on the object.
#[test]
fn test_closure_capturing_object() {
    let out = compile_and_run(
        r#"<?php
class Counter { public $n = 0; public function inc() { $this->n = $this->n + 1; } }
$c = new Counter();
$c->inc();
$c->inc();
$fn = function() use ($c) { return $c; };
echo "ok";
"#,
    );
    assert_eq!(out, "ok");
}

/// Verifies that a class property storing a float is read correctly inside a method
/// and used in a floating-point arithmetic expression, producing the correct area result.
#[test]
fn test_class_float_property_via_method() {
    let out = compile_and_run(
        r#"<?php
class Circle {
    public $radius;
    public function __construct($r) { $this->radius = $r; }
    public function area() { return 3.14159 * $this->radius * $this->radius; }
}
$c = new Circle(5.0);
echo $c->area();
"#,
    );
    assert_eq!(out, "78.53975");
}

/// Verifies that a method returning a float property emits the value correctly,
/// ensuring float return types and property reads from methods work end-to-end.
#[test]
fn test_class_method_returns_float_property() {
    let out = compile_and_run(
        r#"<?php
class Foo {
    public $x;
    public function __construct($v) { $this->x = $v; }
    public function getX() { return $this->x; }
}
$f = new Foo(3.14);
echo $f->getX();
"#,
    );
    assert_eq!(out, "3.14");
}

/// Verifies that a method returning `$this` enables fluent chaining:
/// after `->add()` the object is returned and subsequent calls succeed.
#[test]
fn test_class_method_returns_this() {
    let out = compile_and_run(
        r#"<?php
class Builder {
    public $parts = "";
    public function add($s) { $this->parts = $this->parts . $s; return $this; }
}
$b = new Builder();
$b->add("hello");
echo "ok";
"#,
    );
    assert_eq!(out, "ok");
}

/// Regression for #597: an ordinary top-level local must not seed a method's local
/// environment. The method can reuse the same name with a different type and return
/// its own value without a false reassignment error.
#[test]
fn test_method_local_is_isolated_from_same_named_top_level_local() {
    let out = compile_and_run(
        r#"<?php
$value = "top-level";
class LocalScope {
    public function value(): int {
        $value = 5;
        return $value;
    }
}
echo (new LocalScope())->value();
"#,
    );
    assert_eq!(out, "5");
}

/// Verifies that a private property is inaccessible from outside the class
/// but can be read via a public accessor method, ensuring visibility rules are enforced.
#[test]
fn test_class_private_property_via_method() {
    let out = compile_and_run(
        r#"<?php
class Secret {
    private $value;
    public function __construct($value) { $this->value = $value; }
    public function reveal() { return $this->value; }
}
$s = new Secret("ok");
echo $s->reveal();
"#,
    );
    assert_eq!(out, "ok");
}

/// Verifies native `method_exists()` and `property_exists()` use AOT class metadata.
#[test]
fn test_class_member_exists_builtin_uses_native_metadata() {
    let out = compile_and_run(
        r#"<?php
class NativeMemberBase {
    public $basePublic = 1;
    private $baseSecret = 2;
    private function baseHidden() { return 3; }
    protected function inheritedProtected() { return 4; }
}
class NativeMemberChild extends NativeMemberBase {
    public $childPublic = 5;
    private $childSecret = 6;
    public function run() { return 7; }
    private function hidden() { return 8; }
}
$object = new NativeMemberChild();
echo method_exists($object, "run") ? "M" : "m";
echo method_exists($object, "baseHidden") ? "B" : "b";
echo method_exists("NativeMemberChild", "baseHidden") ? "x" : "X";
echo property_exists($object, "childPublic") ? "P" : "p";
echo property_exists($object, "childSecret") ? "S" : "s";
echo property_exists($object, "baseSecret") ? "y" : "Y";
echo property_exists("NativeMemberChild", "basePublic") ? "A" : "a";
"#,
    );
    assert_eq!(out, "MBXPSYA");
}

/// Verifies that a `readonly` property can be initialized in the constructor
/// and read via a public accessor method, ensuring readonly semantics are respected.
#[test]
fn test_class_readonly_property() {
    let out = compile_and_run(
        r#"<?php
class User {
    public readonly $id;
    public function __construct($id) { $this->id = $id; }
    public function id() { return $this->id; }
}
$u = new User(7);
echo $u->id();
"#,
    );
    assert_eq!(out, "7");
}

/// Verifies PHP's `==` between two objects: same class plus loosely equal properties.
///
/// `===` (identity) must keep answering instance identity, a property-less class
/// compares equal for two distinct instances, differing property values and
/// differing classes compare unequal, and property comparison is LOOSE
/// (`Box(1) == Box("1")` and `Box(0) == Box(null)` are true).
#[test]
fn test_object_loose_equality_compares_class_then_properties() {
    let out = compile_and_run(
        r#"<?php
class Empty1 {}
class Pt { public int $x = 1; public string $y = "a"; }
class Pt2 { public int $x = 1; public string $y = "a"; }
class Box { public $v; function __construct($v) { $this->v = $v; } }
$e1 = new Empty1(); $e2 = new Empty1();
var_dump($e1 == $e2, $e1 === $e2, $e1 === $e1);
$p1 = new Pt(); $p2 = new Pt();
var_dump($p1 == $p2, $p1 === $p2);
$p2->x = 2;
var_dump($p1 == $p2, $p1 != $p2);
var_dump($p1 == new Pt2());
var_dump(new Box(1) == new Box("1"), new Box(0) == new Box(null), new Box(1) == new Box(2));
"#,
    );
    assert_eq!(
        out,
        "bool(true)\nbool(false)\nbool(true)\n\
         bool(true)\nbool(false)\n\
         bool(false)\nbool(true)\n\
         bool(false)\n\
         bool(true)\nbool(true)\nbool(false)\n"
    );
}

/// Verifies object `==` recurses through array-valued and object-valued properties,
/// and that enum cases keep PHP's compare-by-identity behavior.
#[test]
fn test_object_loose_equality_recurses_and_handles_enums() {
    let out = compile_and_run(
        r#"<?php
class Bag { public array $items = [1, 2, 3]; }
class Pt { public int $x = 1; }
class Wrap { public ?Pt $inner = null; }
enum Suit { case Hearts; case Spades; }
enum Grade: string { case A = 'a'; case B = 'b'; }
$b1 = new Bag(); $b2 = new Bag();
var_dump($b1 == $b2);
$b2->items = [1, 2, 4];
var_dump($b1 == $b2);
$w1 = new Wrap(); $w2 = new Wrap();
var_dump($w1 == $w2);
$w1->inner = new Pt();
var_dump($w1 == $w2);
$w2->inner = new Pt();
var_dump($w1 == $w2);
var_dump(Suit::Hearts == Suit::Hearts, Suit::Hearts == Suit::Spades, Suit::Hearts === Suit::Hearts);
var_dump(Grade::A == Grade::A, Grade::A == Grade::B);
"#,
    );
    assert_eq!(
        out,
        "bool(true)\nbool(false)\n\
         bool(true)\nbool(false)\nbool(true)\n\
         bool(true)\nbool(false)\nbool(true)\n\
         bool(true)\nbool(false)\n"
    );
}

/// Verifies a cyclic object graph makes `==` raise PHP's catchable nesting `Error` instead
/// of recursing until the stack dies or answering "not equal".
///
/// Expected output is real `php` 8.5 output. An instance still equals itself without any
/// property walk, and the comparison is usable again after the error.
#[test]
fn test_object_loose_equality_reports_recursive_dependency() {
    let out = compile_and_run(
        r#"<?php
class Node { public ?Node $self = null; public int $v = 1; }
$a = new Node(); $a->self = $a;
$b = new Node(); $b->self = $b;
var_dump($a == $a);
try {
    var_dump($a == $b);
} catch (Error $e) {
    echo get_class($e), ": ", $e->getMessage(), "\n";
}
$c = new Node(); $d = new Node();
var_dump($c == $d);
echo "survived";
"#,
    );
    assert_eq!(
        out,
        "bool(true)\nError: Nesting level too deep - recursive dependency?\nbool(true)\nsurvived"
    );
}

/// Verifies an uncalled optional adapter may invoke methods on its freshly constructed absent
/// dependency without the backend mistaking the nominal receiver for a narrowed interface.
#[test]
fn test_uncalled_absent_optional_dependency_method_chain_still_links() {
    let out = compile_and_run(
        r#"<?php
function optional_adapter() {
    $options = new MissingExtensionOptions();
    $options->credentials('user', 'password');
}
echo "linked";
"#,
    );
    assert_eq!(out, "linked");
}

/// Verifies `parent::class` folds and `static::class` dispatches for member-existence probes.
#[test]
fn test_method_exists_accepts_parent_class_constant() {
    let out = compile_and_run(
        r#"<?php
class ParentMemberProbe {
    public function ping() {}
    public function __destruct() {}
}
class ChildMemberProbe extends ParentMemberProbe {
    public static function probe(): string {
        return parent::class
            .(method_exists(parent::class, 'ping') ? ':ping' : ':no-ping')
            .(method_exists(parent::class, '__destruct') ? ':destruct' : ':no-destruct');
    }
    public static function lateProbe(): bool {
        return method_exists(static::class, 'probe');
    }
}
class GrandchildMemberProbe extends ChildMemberProbe {}
echo ChildMemberProbe::probe();
echo ChildMemberProbe::lateProbe() ? ':late' : ':no-late';
echo GrandchildMemberProbe::lateProbe() ? ':forwarded' : ':no-forwarded';
"#,
    );
    assert_eq!(out, "ParentMemberProbe:ping:destruct:late:forwarded");
}

/// Verifies unsetting a reference-backed property detaches it without changing its old alias.
#[test]
fn test_unset_reference_property_detaches_alias() {
    let out = compile_and_run(
        r#"<?php
class ReferencePropertyUnsetProbe {
    public string $value = 'initial';

    public function bind(string &$external): void {
        $this->value =& $external;
    }

    public function clear(): void {
        unset($this->value);
    }
}

$external = 'aliased';
$probe = new ReferencePropertyUnsetProbe();
$probe->bind($external);
$probe->clear();
echo isset($probe->value) ? 'set' : 'unset';
echo ':'.$external;
$probe->value = 'replacement';
echo ':'.$probe->value.':'.$external;
"#,
    );
    assert_eq!(out, "unset:aliased:replacement:aliased");
}

/// Verifies erased `iterable` properties accept indexed arrays, associative arrays, and
/// Traversable objects without boxing or changing their runtime payload representation.
#[test]
fn test_iterable_properties_accept_concrete_iterable_shapes() {
    let out = compile_and_run(
        r#"<?php
class PropertyIterator implements Iterator {
    private int $position = 0;
    public function current(): mixed { return 7; }
    public function key(): mixed { return 'iterator'; }
    public function next(): void { $this->position++; }
    public function rewind(): void { $this->position = 0; }
    public function valid(): bool { return $this->position < 1; }
}
class IterablePropertyHolder {
    public static iterable $shared = ['initial' => 5];

    public function __construct(private iterable $items = []) {}

    public function replace(iterable $items): void {
        $this->items = $items;
    }

    public function dump(): void {
        foreach ($this->items as $key => $value) {
            echo $key, '=', $value, ';';
        }
    }
}

$holder = new IterablePropertyHolder([1, 2]);
$holder->dump();
$holder->replace(['left' => 3]);
$holder->dump();
$holder->replace(new PropertyIterator());
$holder->dump();
foreach (IterablePropertyHolder::$shared as $key => $value) {
    echo $key, '=', $value, ';';
}
IterablePropertyHolder::$shared = ['static' => 4];
foreach (IterablePropertyHolder::$shared as $key => $value) {
    echo $key, '=', $value, ';';
}
"#,
    );
    assert_eq!(out, "0=1;1=2;left=3;iterator=7;initial=5;static=4;");
}

/// Verifies `get_parent_class()` dispatches a non-literal class-name string through AOT metadata.
#[test]
fn test_get_parent_class_on_runtime_class_string() {
    let out = compile_and_run(
        r#"<?php
class RuntimeParent {}
class RuntimeChild extends RuntimeParent {}
function runtime_parent(string $class): string {
    return get_parent_class($class);
}
echo runtime_parent("RuntimeChild");
"#,
    );
    assert_eq!(out, "RuntimeParent");
}

/// Verifies that unsetting fixed declared properties releases their old values, makes typed
/// properties uninitialized and untyped properties null, and still permits later reassignment.
#[test]
fn test_unset_declared_typed_and_untyped_properties() {
    let out = compile_and_run(
        r#"<?php
class PropertyBox {
    public string $typed = "typed";
    public $untyped = "untyped";

    public function clear(): void {
        unset($this->typed, $this->untyped);
        var_dump(isset($this->typed), isset($this->untyped));
        $this->typed = "restored";
        $this->untyped = "again";
        echo $this->typed, ":", $this->untyped;
    }
}
(new PropertyBox())->clear();
"#,
    );
    assert_eq!(out, "bool(false)\nbool(false)\nrestored:again");
}

/// Verifies that a dynamic `new` reads its class name through `$this`, including an array offset
/// on a property and a property of a property.
///
/// THE BUG THIS PINS. PHP's `new_variable` production bottoms out in `simple_variable`, which
/// covers `$this` as well as `$name`; `new $this->options['matcher_class'](...)` is therefore
/// ordinary PHP. `$this` lexes as its own token rather than `Token::Variable`, and the dynamic
/// class-name branch of `parse_new_object` matched only `Token::Variable`, so every `new $this->…`
/// fell through to the class-name path and raised "Expected class name after 'new'".
///
/// This is what kept `Symfony\Component\Routing\Router` out of the compiled program: the file
/// holds six such constructions, the whole file failed to parse, and the class was dropped
/// silently rather than failing the build. `Symfony\Bundle\FrameworkBundle\Routing\Router` extends
/// it, so `ReflectionClass::hasMethod('setConfigCacheFactory')` — an inherited method — answered
/// false, and the container build died with:
///
/// ```text
/// Invalid service "router.default": method
/// "Symfony\Bundle\FrameworkBundle\Routing\Router::setConfigCacheFactory()" does not exist.
/// ```
///
/// Reference value captured from `php -n` (PHP 8.5.6).
#[test]
fn test_dynamic_new_reads_class_name_through_this() {
    let out = compile_and_run(
        r#"<?php
class Matcher { public function __construct(public string $tag = "") {} }
class Dumper { public function __construct(public string $tag = "") {} }
class Inner { public string $cls = "Dumper"; }
class Router {
    public array $options = ["matcher_class" => "Matcher", "dumper_class" => "Dumper"];
    public string $single = "Matcher";
    public Inner $inner;
    public function __construct() { $this->inner = new Inner(); }
    public function fromOption(string $key, string $tag): object { return new $this->options[$key]($tag); }
    public function fromProperty(string $tag): object { return new $this->single($tag); }
    public function fromNestedProperty(string $tag): object { return new $this->inner->cls($tag); }
}
$r = new Router();
$a = $r->fromOption("matcher_class", "m");
$b = $r->fromOption("dumper_class", "d");
$c = $r->fromProperty("p");
$e = $r->fromNestedProperty("n");
echo get_class($a), ":", $a->tag, "|";
echo get_class($b), ":", $b->tag, "|";
echo get_class($c), ":", $c->tag, "|";
echo get_class($e), ":", $e->tag;
"#,
    );
    assert_eq!(out, "Matcher:m|Dumper:d|Matcher:p|Dumper:n");
}

/// Verifies `new` accepts a static property as its class name: `new static::$builder(...)`,
/// `new self::$map['key'](...)` and `new Named::$map['key'](...)`.
///
/// PHP's `new_variable` production includes `class_name '::' simple_variable`, so the class a
/// `new` instantiates may be the value of a static property, dereferenced further like any other
/// `new_variable`. Laravel's `Application::configure()` is
/// `new static::$applicationBuilder(new static($basePath))`; the parser read `new static`, met
/// `::`, and refused the whole of `Illuminate\Foundation\Application` with "Parentheses are
/// required before accessing a parenthesis-free new expression", which left the framework's core
/// class to the interpreter. `static::` must follow late static binding, as `SubApp` shows.
///
/// Reference value captured from php 8.5.10.
#[test]
fn test_new_reads_class_name_from_static_property() {
    let out = compile_and_run(
        r#"<?php
class Builder { public function __construct(public object $app) {} public function name() { return static::class . '(' . get_class($this->app) . ')'; } }
class OtherBuilder extends Builder {}
class App {
    protected static string $builder = Builder::class;
    public static array $map = ['x' => OtherBuilder::class];
    public static function configure() { return (new static::$builder(new static()))->name(); }
    public static function viaSelf() { return (new self::$map['x'](new self()))->name(); }
}
class SubApp extends App { protected static string $builder = OtherBuilder::class; }
echo App::configure(), "|";
echo SubApp::configure(), "|";
echo App::viaSelf(), "|";
echo get_class(new App::$map['x'](new SubApp())), "|";
$n = new App::$map['x'](new App());
echo $n->name();
"#,
    );
    assert_eq!(
        out,
        "Builder(App)|OtherBuilder(SubApp)|OtherBuilder(App)|OtherBuilder|OtherBuilder(App)"
    );
}

/// Verifies a single declaration may introduce SEVERAL properties or class constants, separated
/// by commas (issue #684).
///
/// Every declarator list was a parse error, so one such line made the whole file uncompilable:
/// `public int $w = 40, $h = 22;` reported `Expected ';' or property hook block after property
/// declaration` — pointing at the comma and talking about hooks, which sends the reader looking
/// in the wrong place — and `const A = 1, B = 2;` reported `Expected ';'`.
///
/// The type and every modifier are SHARED by the whole list while each declarator carries its own
/// initializer, so the matrix walks the modifier combinations that have to survive the split:
/// typed and untyped, `private static`, a trait, `readonly` assigned in the constructor, typed
/// class constants, a visibility-qualified constant list, three or more declarators, a list where
/// only some declarators are initialized, and a list sitting beside a hooked property.
///
/// Every expected value is verbatim host PHP 8.5.10 output for the same fixture.
#[test]
fn test_comma_separated_property_and_constant_declarations_match_php() {
    let out = compile_and_run(
        r#"<?php
class A { public int $w = 40, $h = 22; }
$a = new A(); echo $a->w + $a->h, "\n";
class B { public $a = 1, $b = 2; }
$b = new B(); echo $b->a + $b->b, "\n";
class C {
    private static int $x = 5, $y = 6;
    public static function sum(): int { return self::$x + self::$y; }
}
echo C::sum(), "\n";
class D { const A = 1, B = 2; }
echo D::A + D::B, "\n";
class E { const int P = 3, Q = 4; }
echo E::P + E::Q, "\n";
class F { protected const string S = "a", T = "b"; public static function j(): string { return self::S . self::T; } }
echo F::j(), "\n";
class G { public int $p = 7, $q = 8, $r = 9; }
$g = new G(); echo $g->p, ",", $g->q, ",", $g->r, "\n";
class H { public int $one = 1, $two = 2, $three = 3, $four = 4; }
$h = new H(); echo $h->one + $h->two + $h->three + $h->four, "\n";
class I {
    public readonly int $m, $n;
    public function __construct() { $this->m = 3; $this->n = 4; }
}
$i = new I(); echo $i->m + $i->n, "\n";
trait T1 { public int $t1 = 1, $t2 = 2; }
class J { use T1; }
$j = new J(); echo $j->t1 + $j->t2, "\n";
class K { public int $u = 8; public int $v = 9; const X = 10; const Y = 11; }
$k = new K(); echo $k->u + $k->v + K::X + K::Y, "\n";
interface Limits { const MIN = 1, MAX = 10; }
class M implements Limits {}
echo Limits::MIN + Limits::MAX + M::MAX, "\n";
class N { public int $p = 7, $q, $r = 9; public function __construct() { $this->q = 8; } }
$n = new N(); echo $n->p, ",", $n->q, ",", $n->r, "\n";
class L {
    public int $c1 = 1, $c2 = 2;
    public int $hooked { get => 42; }
}
$l = new L(); echo $l->c1 + $l->c2 + $l->hooked, "\n";
"#,
    );
    assert_eq!(
        out,
        concat!(
            "62\n",
            "3\n",
            "11\n",
            "3\n",
            "7\n",
            "ab\n",
            "7,8,9\n",
            "10\n",
            "7\n",
            "3\n",
            "38\n",
            "21\n",
            "7,8,9\n",
            "45\n",
        )
    );
}

/// `$this(...)` reaches an `__invoke` the class inherits, takes from a trait, or overrides, and
/// dispatches to the receiver's own implementation. Regression for #846.
#[test]
fn test_invoking_this_reaches_inherited_and_trait_invoke() {
    let out = compile_and_run(
        r#"<?php
class Base {
    public function __invoke(int $n): string { return "base:" . $n; }
}
class Child extends Base {
    public function twice(): string { return $this(1) . "|" . $this(2); }
}
trait Greets {
    public function __invoke(string $who): string { return "hi " . $who; }
}
class UsesTrait {
    use Greets;
    public function run(): string { return $this("trait"); }
}
class Over extends Base {
    public function __invoke(int $n): string { return "over:" . $n; }
    public function viaParent(): string { return $this(3); }
}
echo (new Child())->twice(), "\n";
echo (new UsesTrait())->run(), "\n";
echo (new Over())->viaParent(), "\n";
"#,
    );
    assert_eq!(out, "base:1|base:2\nhi trait\nover:3\n");
}

/// PHP resolves `$object->staticMethod()` through the receiver's class, without binding
/// `$this`; a same-named instance method keeps ordinary instance dispatch, including when
/// the static method is inherited by a subclass.
#[test]
fn test_instance_receiver_can_call_static_methods() {
    let out = compile_and_run(
        r#"<?php
class Factory {
    public static function make(int $n): string { return "static:" . $n; }
}
class ChildFactory extends Factory {}
class ShadowStatic {
    public static function shadow(): string { return "static-shadow"; }
}
class ShadowInstance {
    public function shadow(): string { return "instance-shadow"; }
}
$factory = new Factory();
$child = new ChildFactory();
echo $factory->make(3), "\n";
echo $child->make(4), "\n";
echo (new ShadowStatic)->shadow(), "\n";
echo (new ShadowInstance)->shadow(), "\n";
"#,
    );
    assert_eq!(
        out,
        "static:3\nstatic:4\nstatic-shadow\ninstance-shadow\n"
    );
}

/// `$this(...)` invokes the current object through its `__invoke`, with positional or named
/// arguments, as a statement or inside an expression. It failed to parse with
/// `Expected ';'`. Regression for #846.
#[test]
fn test_invoking_this_calls_its_invoke_method() {
    let out = compile_and_run(
        r#"<?php
class C {
    private int $calls = 0;
    public function __invoke(string $value, string $suffix = "!"): string {
        $this->calls++;
        return $value . $suffix;
    }
    public function run(): string { return $this('ok'); }
    public function named(): string { return $this(suffix: "?", value: "named"); }
    public function statement(): int { $this('ignored'); $this('twice'); return $this->calls; }
    public function chained(): int { return strlen($this('abc')); }
}
$c = new C();
echo $c->run(), "\n";
echo $c->named(), "\n";
echo $c->statement(), "\n";
echo $c->chained(), "\n";
"#,
    );
    assert_eq!(
        out,
        concat!(
            "ok!\n",
            "named?\n",
            "4\n",
            "4\n",
        )
    );
}

/// Verifies `new` with arguments on a class that declares no constructor anywhere in its chain:
/// php evaluates the arguments for their effects and discards them, and the object is built
/// normally. Symfony's generated container writes `new ReflectionTypeResolver($factory)` for such
/// a class; elephc refused it in the checker and then in the backend. The heap stays clean.
#[test]
fn test_new_on_a_constructorless_class_evaluates_and_discards_its_arguments() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class NoCtor { public int $n = 3; }
class NoCtorChild extends NoCtor {}
function arg(): array { echo "evaluated|"; return [1, 2]; }
$a = new NoCtor(arg(), "x");
$b = new NoCtorChild(arg());
echo $a->n + $b->n;
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "evaluated|evaluated|6");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// PHP's nullsafe form of `$object->staticMethod()` must take the same static-only reroute as
/// the ordinary form: `null?->method()` stays null, while a non-null receiver calls the static
/// method without binding `$this`.
#[test]
fn test_nullsafe_instance_receiver_can_call_static_methods() {
    let out = compile_and_run(
        r#"<?php
class NullsafeStaticOnly {
    public static function value(int $n): string { return "ok:" . $n; }
}
$object = new NullsafeStaticOnly;
echo $object?->value(7), "\n";
$null = null;
var_dump($null?->value(8));
"#,
    );
    assert_eq!(out, "ok:7\nNULL\n");
}

/// An object-based static call must use the object's runtime class, not the eval caller's
/// active late-static override. A native `Base` object stays on `Base::value()` even after
/// eval declares a `Child` override.
#[test]
fn test_object_static_dispatch_ignores_eval_caller_override() {
    let out = compile_and_run(
        r#"<?php
class NativeEvalBase {
    public static function value(): string { return "base"; }
    public static function run(self $object): string { return $object->value(); }
}
$base = new NativeEvalBase;
echo NativeEvalBase::run($base), "\n";
eval('
class NativeEvalChild extends NativeEvalBase {
    public static function value(): string { return "child"; }
}
echo NativeEvalChild::run(new NativeEvalBase), "\n";
echo NativeEvalChild::value(), "\n";
');
"#,
    );
    assert_eq!(out, "base\nbase\nchild\n");
}

/// Verifies `ReflectionClass::newInstanceWithoutConstructor()` used as a VALUE lowers past
/// its fatal branch and yields the constructorless object, instead of ending the block with a
/// throw and panicking when the surrounding expression continues.
#[test]
fn test_new_instance_without_constructor_as_value_keeps_lowering() {
    let out = compile_and_run(
        r#"<?php
class ReflectionValueBox { public int $value = 3; function __construct() { $this->value = 9; } }
$object = (new ReflectionClass(ReflectionValueBox::class))->newInstanceWithoutConstructor();
var_dump($object instanceof ReflectionValueBox, $object->value);
"#,
    );
    assert_eq!(out, "bool(true)\nint(3)\n");
}

/// Verifies `$value::class` on a null receiver raises PHP's own TypeError wording instead of
/// delegating to `get_class(null)`.
#[test]
fn test_object_class_name_on_null_uses_the_php_message() {
    let out = compile_and_run(
        r#"<?php
class RefClassNameBox { }
function ref_class_name(?RefClassNameBox $value) {
    return $value::class;
}
try { ref_class_name(null); } catch (TypeError $error) { echo $error->getMessage(), "\n"; }
echo ref_class_name(new RefClassNameBox), "\n";
"#,
    );
    assert_eq!(out, "Cannot use \"::class\" on null\nRefClassNameBox\n");
}

/// Verifies a runtime-named write to a readonly class names the actual property in PHP's
/// dynamic-creation Error.
#[test]
fn test_readonly_runtime_dynamic_write_names_the_property() {
    let out = compile_and_run(
        r#"<?php
readonly class ReadonlyNamedBox { }
$box = new ReadonlyNamedBox;
$name = "field";
try { $box->$name = 1; } catch (Error $error) { echo $error->getMessage(), "\n"; }
"#,
    );
    assert_eq!(out, "Cannot create dynamic property ReadonlyNamedBox::$field\n");
}

/// Verifies `empty()` and `??` are silent on a readonly class that can never hold the name,
/// while still evaluating the receiver expression exactly once, as PHP does.
#[test]
fn test_readonly_missing_property_probes_are_silent_and_evaluate_the_receiver() {
    let out = compile_and_run(
        r#"<?php
readonly class ReadonlyProbeBox { }
function readonly_probe_make(): ReadonlyProbeBox { echo "receiver|"; return new ReadonlyProbeBox; }
var_dump(empty(readonly_probe_make()->missing));
var_dump(readonly_probe_make()->missing ?? "default");
"#,
    );
    assert_eq!(
        out,
        "receiver|bool(true)\nreceiver|string(7) \"default\"\n"
    );
}

/// A subclass override satisfies a method statically missing on the base class, and the
/// runtime class id picks the correct implementation for each descendant.
#[test]
fn test_subclass_override_dispatches_from_base_method() {
    let out = compile_and_run(
        r#"<?php
class Base { public function run(): void { $this->hook(); } }
class Child extends Base { public function hook(): void { echo "child\n"; } }
class Other extends Base { public function hook(): void { echo "other\n"; } }
(new Child())->run();
(new Other())->run();
try { (new Base())->run(); } catch (Error $e) { echo $e->getMessage(), "\n"; }
"#,
    );
    assert_eq!(
        out,
        "child\nother\nCall to undefined method Base::hook()\n"
    );
}

/// `instanceof` narrows an interface receiver to the implementing class in the checker, but
/// lowering still sees the declared interface type. A method missing from the interface must
/// dispatch on the runtime class instead of raising "undefined method".
#[test]
fn test_instanceof_interface_narrowing_dispatches_on_runtime_class() {
    let out = compile_and_run(
        r#"<?php
interface Shape {}
final class Square implements Shape {
    public function area(): int { return 16; }
}
final class Circle implements Shape {
    public function area(): int { return 12; }
}
function area(Shape $shape): int {
    if ($shape instanceof Square) { return $shape->area(); }
    if ($shape instanceof Circle) { return $shape->area(); }
    return 0;
}
echo area(new Square()), "\n", area(new Circle()), "\n";
"#,
    );
    assert_eq!(out, "16\n12\n");
}

/// A private descendant method is not reachable from an ancestor's scope: PHP routes the
/// call to `__call` when one exists and raises a catchable `Error` otherwise.
#[test]
fn test_private_descendant_method_is_not_dispatched_from_base() {
    let out = compile_and_run(
        r#"<?php
class Base { public function run(): void { $this->hook(); } }
class Child extends Base { private function hook(): void { echo "child-private\n"; } }
try {
    (new Child())->run();
} catch (Error $error) {
    echo get_class($error), ":", str_contains($error->getMessage(), "hook") ? "hook" : "other", "\n";
}
"#,
    );
    assert_eq!(out, "Error:hook\n");
}

/// A private-method `Error` names the calling class in PHP's `from scope` suffix, both for a
/// hidden descendant method and for a statically recorded inaccessible access.
#[test]
fn test_private_method_error_names_the_calling_scope() {
    let out = compile_and_run(
        r#"<?php
class Base { public function run(): void { $this->hook(); } }
class Child extends Base { private function hook(): void {} }
try { (new Child())->run(); } catch (Error $e) { echo $e->getMessage(), "\n"; }
class A { private function m(): void {} }
class B extends A { public function call(A $a): void { $a->m(); } }
try { (new B())->call(new A()); } catch (Error $e) { echo $e->getMessage(), "\n"; }
"#,
    );
    assert_eq!(
        out,
        "Call to private method Child::hook() from scope Base\n\
         Call to private method A::m() from scope B\n"
    );
}

/// With two descendants declaring the same hidden method, the compile-time error names the
/// alphabetically first descendant deterministically; PHP would name the runtime class.
#[test]
fn test_hidden_descendant_error_is_deterministic() {
    let out = compile_and_run(
        r#"<?php
class Base {}
class D2 extends Base { private function hook(): void {} }
class D1 extends Base { private function hook(): void {} }
function call_it(Base $b): void { $b->hook(); }
try { call_it(new D1()); } catch (Error $e) { echo $e->getMessage(), "\n"; }
"#,
    );
    assert_eq!(out, "Call to private method D1::hook() from global scope\n");
}

/// A descendant `__call` receives the original method name and arguments for a method
/// statically missing on the base class.
#[test]
fn test_descendant_call_dispatches_from_base_method() {
    let out = compile_and_run(
        r#"<?php
class Base { public function run(): void { $this->hook(1, "x"); $this->named(a: 2, b: "y"); } }
class Child extends Base {
    public function __call(string $name, array $args): mixed {
        if ($name === "named") {
            echo $name, ":", $args["a"], $args["b"], "\n";
        } else {
            echo $name, ":", count($args), ":", $args[0], $args[1], "\n";
        }
        return null;
    }
}
(new Child())->run();
"#,
    );
    assert_eq!(out, "hook:2:1x\nnamed:2y\n");
}

/// A descendant `__call` does not intercept an inherited method that actually exists.
#[test]
fn test_inherited_method_ignores_descendant_call() {
    let out = compile_and_run(
        r#"<?php
class Base { public function run(): void { echo "run\n"; } }
class Child extends Base {
    public function __call(string $name, array $args): mixed { echo "call:", $name, "\n"; return null; }
}
(new Child())->run();
"#,
    );
    assert_eq!(out, "run\n");
}

/// A builtin constructor counts its arguments like any internal function: `new $c(...)` with
/// surplus arguments throws php's `ArgumentCountError`, also for a user subclass that inherits
/// it, while a user-declared constructor ignores the surplus (php 8.5 output).
#[test]
fn test_dynamic_new_surplus_arguments_to_a_builtin_constructor_throw() {
    let out = compile_and_run(
        r#"<?php
class MyEx extends Exception {}
class MyInfo extends SplFileInfo {}
class U { function __construct(string $s) { echo "U $s\n"; } }
function t(callable $f) { try { $o = $f(); echo get_class($o), " ok\n"; } catch (Throwable $t) { echo get_class($t), ": ", $t->getMessage(), "\n"; } }
function e4(string $c) { return new $c("m", 3, null, "extra"); }
function s2(string $c) { return new $c("/tmp", 2); }
t(fn() => e4("Exception")); t(fn() => e4("MyEx")); t(fn() => s2("MyInfo")); t(fn() => s2("U"));
"#,
    );
    assert_eq!(
        out,
        "ArgumentCountError: Exception::__construct() expects at most 3 arguments, 4 given\nArgumentCountError: Exception::__construct() expects at most 3 arguments, 4 given\nArgumentCountError: SplFileInfo::__construct() expects exactly 1 argument, 2 given\nU /tmp\nU ok\n"
    );
}
