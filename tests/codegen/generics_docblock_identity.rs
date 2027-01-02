//! Purpose:
//! Regression tests for the class identity of PHPDoc template instantiations and for
//! constructions of a generic class written in a parameter default.
//!
//! Called from:
//! - `cargo test --test codegen_tests_oop generics_docblock_identity`.
//!
//! Key details:
//! - php-src ignores doc comments, so every instantiation of `/** @template T */ class Box`
//!   reports `Box` at run time (issue #2681); native `class Box<T>` keeps `Box<int>`.
//! - A `new Box()` default takes the instantiation its parameter type names, or the one a bare
//!   `Box` reads as (issue #2680).

use crate::support::*;

/// `get_class()`, `$object::class` and `Box::class` agree on the written name (issue #2681).
#[test]
fn test_docblock_template_instance_reports_the_written_class_name() {
    let source = r#"<?php
/** @template T */
final class Box {}

$box = new Box();
echo get_class($box), "\n";
echo $box::class, "\n";
var_dump($box instanceof Box);
var_dump(get_class($box) === Box::class);
"#;
    for flags in [&[][..], &["--strict-php"][..]] {
        assert_eq!(
            compile_cli_file_and_run_with_flags(source, flags),
            "Box\nBox\nbool(true)\nbool(true)\n",
            "{flags:?}"
        );
    }
}

/// Every instantiation reports the template's name through each runtime and lexical surface,
/// while each one keeps its own storage.
#[test]
fn test_docblock_template_instantiations_share_the_written_name() {
    let source = r#"<?php
namespace App;

/** @template T */
class Box
{
    /** @param T $value */
    public function __construct(public $value) {}
    public function names(): string { return self::class . "," . static::class; }
}

class IntBox extends Box
{
    public function __construct() { parent::__construct(7); }
}

$number = new Box(5);
$text = new Box("x");
$child = new IntBox();
echo get_class($number), "|", get_class($text), "|", $number->names(), "\n";
echo get_parent_class($child), "|", $child->names(), "\n";
echo get_class($number) === get_class($text) ? "same" : "different", "\n";
echo $number->value + 1, strtoupper($text->value), "\n";
var_dump($number);
print_r($text);
echo "\n";
"#;
    assert_eq!(
        compile_cli_file_and_run_with_flags(source, &[]),
        "App\\Box|App\\Box|App\\Box,App\\Box\n\
         App\\Box|App\\Box,App\\IntBox\n\
         same\n\
         6X\n\
         object(App\\Box)#1 (1) {\n  [\"value\"]=>\n  int(5)\n}\n\
         App\\Box Object\n(\n    [value] => x\n)\n\n"
    );
}

/// The written name answers runtime lookups through the instantiation a bare `Box` reads as.
#[test]
fn test_docblock_template_name_resolves_at_run_time() {
    let source = r#"<?php
/** @template T */
class Box
{
    /** @param T $value */
    public function __construct(public $value = null) {}
    public function get() { return $this->value; }
    public static function make(): static { return new static(1); }
}

function unused(Box $box): void {}

$box = new Box(9);
$name = get_class($box);
$copy = new $name(3);
var_dump(class_exists('Box'), method_exists($name, 'get'), $copy instanceof Box, $copy->value);
$back = unserialize(serialize($box));
echo get_class($back), ":", $back->value, "|", implode(",", get_class_methods($name)), "|",
    $name::make()->get(), "\n";
"#;
    assert_eq!(
        compile_cli_file_and_run_with_flags(source, &[]),
        "bool(true)\nbool(true)\nbool(true)\nint(3)\nBox:9|__construct,get,make|1\n"
    );
}

/// `new static` constructs the called instantiation itself, although `static::class` reports
/// the written name every instantiation shares.
#[test]
fn test_docblock_template_new_static_keeps_the_called_instantiation() {
    let source = r#"<?php
/** @template T */
class Box
{
    /** @param T $value */
    public function __construct(public $value) {}
    public static function make(): static { return new static(1); }
    public function copy(): static { return new static($this->value); }
    public function get() { return $this->value; }
    public function called(): string { return static::class; }
}

class Child extends Box {}

$text = new Box("x");
$copy = $text->copy();
echo get_class(Box::make()), "|", get_class($copy), ":", strtoupper($copy->get()), "|",
    get_class(Child::make()), "|", get_class((new Child(2))->copy()), "|", $text->called(), "\n";
"#;
    assert_eq!(
        compile_cli_file_and_run_with_flags(source, &[]),
        "Box|Box:X|Child|Child|Box\n"
    );
}

/// Callable arrays and `Class::method` strings that name the template select the owner's static
/// method, written literally or built from `get_class()` at run time.
#[test]
fn test_docblock_template_name_in_static_callables() {
    let source = r#"<?php
/** @template T */
class Box {
    public static function make(): string { return "ok"; }
}
function unused(Box $b): void {}
$name = get_class(new Box());
var_export([
    is_callable(['Box', 'make']),
    is_callable([$name, 'make']),
    is_callable('Box::make'),
    is_callable($name . '::make'),
]);
echo "\n", call_user_func(['Box', 'make']), call_user_func([$name, 'make']),
    call_user_func($name . '::make'), "\n";
"#;
    assert_eq!(
        compile_cli_file_and_run_with_flags(source, &[]),
        "array (\n  0 => true,\n  1 => true,\n  2 => true,\n  3 => true,\n)\nokokok\n"
    );
}

/// A sole instantiation answers runtime lookups of the written name, so a serialized object
/// still round-trips when the program never builds the bare reading.
#[test]
fn test_docblock_sole_instantiation_round_trips_by_name() {
    let source = r#"<?php
/** @template T */
class Box
{
    /** @param T $value */
    public function __construct(public $value) {}
}

$back = unserialize(serialize(new Box(4)));
echo get_class($back), ":", $back->value + 1, "\n";
"#;
    assert_eq!(compile_cli_file_and_run_with_flags(source, &[]), "Box:5\n");
}

/// Native generic classes keep their instantiated names.
#[test]
fn test_native_template_instance_keeps_its_instantiated_name() {
    let out = compile_and_run(
        r#"<?php
class Box<T> { public function __construct(public T $value) {} }
$box = new Box(5);
echo get_class($box), "|", $box::class;
"#,
    );
    assert_eq!(out, "Box<int>|Box<int>");
}

/// A `new Box()` default of a promoted, method or function parameter constructs the class the
/// parameter type names (issue #2680).
#[test]
fn test_new_docblock_template_in_parameter_defaults() {
    let source = r#"<?php
/** @template T */
final class Box {}

final class Holder
{
    public function __construct(public Box $box = new Box()) {}
    public function take(Box $box = new Box()): string { return get_class($box); }
    public static function maybe(?Box $box = new Box()): string { return get_class($box); }
}

function take(Box $box = new Box()): string
{
    return get_class($box);
}

function untyped($box = new Box()): string
{
    return get_class($box);
}

echo get_class((new Holder())->box), "|", (new Holder())->take(), "|", Holder::maybe(), "|",
    take(), "|", untyped(), "|", take(new Box()), "\n";
"#;
    for flags in [&[][..], &["--strict-php"][..]] {
        assert_eq!(
            compile_cli_file_and_run_with_flags(source, flags),
            "Box|Box|Box|Box|Box|Box\n",
            "{flags:?}"
        );
    }
}

/// A promoted default documented `@var Middleware<HttpMiddleware>` and built with constructor
/// arguments compiles, the shape Tempest's `RouteConfig` uses.
#[test]
fn test_new_docblock_template_default_with_arguments() {
    let source = r#"<?php
interface HttpMiddleware {}

/** @template MiddlewareInterface */
final class Middleware
{
    /** @var string[] */
    public array $classes;

    public function __construct(string ...$classes) { $this->classes = $classes; }
}

final class RouteConfig
{
    public function __construct(
        /** @var Middleware<HttpMiddleware> */
        public Middleware $middleware = new Middleware('a', 'b'),
    ) {}
}

$config = new RouteConfig();
echo get_class($config->middleware), ":", implode(",", $config->middleware->classes), "\n";
"#;
    assert_eq!(compile_cli_file_and_run_with_flags(source, &[]), "Middleware:a,b\n");
}

/// A native template default takes the instantiation its parameter type writes.
#[test]
fn test_new_native_template_in_a_typed_parameter_default() {
    let out = compile_and_run(
        r#"<?php
class Box<T> { public function __construct(public T $value) {} }
function take(Box<int> $box = new Box(4)): string { return get_class($box) . ":" . ($box->value + 1); }
echo take();
"#,
    );
    assert_eq!(out, "Box<int>:5");
}

/// A PHPDoc interface template is ONE native interface at run time, so an implementor whose
/// declared parameter and return read as a DIFFERENT instantiation still satisfies the
/// interface's slots, and a call through such an erased slot dispatches to the implementor's
/// own method — for every implementor of the template, not just the instantiation the slot
/// names.
///
/// The checker accepts the widened pair by erasing the slot's PHPDoc type arguments
/// (`Checker::docblock_erased_slot_accepts`), and interface dispatch answers it by scanning a
/// receiver's runtime metadata for ANY instantiation id of the slot's template family
/// (`dispatch_interface_ids` in `emit_interface_dispatch_call`): every instantiation is
/// spliced from the same template body, so they number their method slots identically and the
/// static slot indexes the matched entry's table. Without that scan agreement the program
/// compiled and then crashed — the scan looked only for the static instantiation's id, which
/// the implementor never registers, and fell into the defensive null fallback. php-src has one
/// interface `Definition`, so each call below is an ordinary interface call.
#[test]
fn test_docblock_interface_erased_slot_dispatches_through_the_template_family() {
    let source = r#"<?php
declare(strict_types=1);
/** @template-covariant T */
interface Definition {
    public function name(): string;
    public function merge(self $definition): self;
}
/** @implements Definition<int> */
final class IntegerDefinition implements Definition {
    public function __construct(private string $n) {}
    public function name(): string { return $this->n; }
    public function merge(Definition $definition): Definition {
        return new IntegerDefinition($this->n . '+merged');
    }
}
/** @implements Definition<string> */
final class StringDefinition implements Definition {
    public function __construct(private string $n) {}
    public function name(): string { return $this->n; }
    public function merge(Definition $definition): Definition {
        return new StringDefinition($this->n . '+merged');
    }
}
$int = new IntegerDefinition('int');
$str = new StringDefinition('str');
echo $int->merge($int)->name(), "\n";
echo $int->merge($str)->name(), "\n";
echo $str->merge($int)->name(), "\n";
"#;
    assert_eq!(
        compile_cli_file_and_run_with_flags(source, &[]),
        "int+merged\nint+merged\nstr+merged\n"
    );
}

/// A method call on an instantiation-typed receiver inside a specialized generic function body
/// resolves to the method's native return type, never the phantom `Int` fallback.
///
/// php-src ignores `@template`, so `$type->describe()` on a `Type<TKey>` parameter dispatches on
/// the erased base interface `Type` and answers `string` — the native hint `describe(): string`
/// declares — for every implementor. The checker formerly typed the receiver `Type<mixed>`, a
/// name registered in neither the interface nor the class table, so the lookup missed and the
/// call fell through to `Ok(PhpType::Int)`, rejecting valid PHP with "return type expects string,
/// got int". `method_dispatch_receiver_name` now erases such a receiver to the base interface and
/// `docblock_interface_family_method_sig` reads the erased native signature from a registered
/// family instantiation (`Type<string>`), which is what php-src enforces. Class instantiations
/// and native templates keep their per-instantiation signatures and stay strict.
#[test]
fn test_docblock_interface_instantiation_receiver_keeps_native_return_type() {
    let source = r#"<?php
declare(strict_types=1);
/** @template-covariant T */
interface Type { public function describe(): string; }
/** @implements Type<string> */
final class StringType implements Type {
    public function describe(): string { return 'string'; }
}
/** @implements Type<int> */
final class IntegerType implements Type {
    public function describe(): string { return 'int'; }
}
/**
 * @template TKey
 * @param Type<TKey> $type
 */
function describeType(Type $type): string { return $type->describe(); }
echo describeType(new StringType()), "\n";
echo describeType(new IntegerType()), "\n";
"#;
    for flags in [&[][..], &["--strict-php"][..]] {
        assert_eq!(
            compile_cli_file_and_run_with_flags(source, flags),
            "string\nint\n",
            "{flags:?}"
        );
    }
}

/// An `instanceof` guard against a T-independent generic CLASS template narrows the receiver
/// to the template's default instantiation, so the guarded method resolves and the program
/// runs as php-src runs it (bead elephc-b7o0.13 increments 5-6; /tmp/narrow-flow.php). Before
/// the narrowing the receiver stayed `Type<mixed>` and the call was refused as
/// `Undefined method: Type<mixed>::element` even though php-src runs the program fine.
#[test]
fn test_instanceof_narrows_t_independent_class_template_receiver() {
    let source = r#"<?php
/** @template-covariant T */
interface Type { public function describe(): string; }
/** @template-covariant T @implements Type<list<T>> */
final class ListType implements Type {
    public function __construct(private Type $element) {}
    public function describe(): string { return 'list'; }
    /** @return Type<T> */
    public function element(): Type { return $this->element; }
}
/** @template TKey @param Type<TKey> $array */
function firstElement(Type $array): Type {
    $value = fn(): Type => match (true) {
        $array instanceof ListType => $array->element(),
        default => $array,
    };
    return $value();
}
echo firstElement(new ListType(new class implements Type { public function describe(): string { return 'x'; } }))->describe(), "\n";
"#;
    for flags in [&[][..], &["--strict-php"][..]] {
        assert_eq!(
            compile_cli_file_and_run_with_flags(source, flags),
            "x\n",
            "{flags:?}"
        );
    }
}

/// A method call whose receiver is a return-type instantiation no round has spliced yet —
/// `typeInstanceOf(Type::class)` reads `@return InstanceOfType<T>` with `T` as `mixed`, and
/// nothing ever constructs `InstanceOfType<mixed>` — must NOT fall through to the phantom
/// `Int` fallback: the call defers to the next monomorphization round, the instantiation is
/// spliced, and the call resolves against the ordinary class (bead elephc-b7o0.13 increment 6;
/// the flow-php Comparator.php:38 shape). Before the deferral the phantom `int` reached the
/// strict `Type<mixed>` parameter and the compile was refused with "expects Type<mixed>,
/// got int" where php-src prints `ok`.
#[test]
fn test_method_call_on_unspliced_return_instantiation_resolves_next_round() {
    let source = r#"<?php
/** @template-covariant T */
interface Type { public function describe(): string; }
/** @template T of object @implements Type<T> */
final class InstanceOfType implements Type {
    /** @param class-string<T> $class */
    public function __construct(public string $class) {}
    public function describe(): string { return 'io'; }
    public function assert(Type $type): Type { return $type; }
}
/**
 * @template T of object
 * @param class-string<T> $class
 * @return InstanceOfType<T>
 */
function typeInstanceOf(string $class): InstanceOfType { return new InstanceOfType($class); }
/** @param Type<mixed> $t */
function describeProduced(Type $t): string { return $t->describe(); }
echo describeProduced(typeInstanceOf(Type::class)->assert(new class implements Type { public function describe(): string { return 'ok'; } })), "\n";
"#;
    for flags in [&[][..], &["--strict-php"][..]] {
        assert_eq!(
            compile_cli_file_and_run_with_flags(source, flags),
            "ok\n",
            "{flags:?}"
        );
    }
}

/// The deferral never waves a call through: a method that does not exist on the spliced
/// instantiation is still refused, in the round that sees the ordinary class (bead
/// elephc-b7o0.13 increment 6, no-wave-through contract of the method-call deferral).
#[test]
fn test_method_call_on_unspliced_return_instantiation_still_refuses_undefined_method() {
    let source = r#"<?php
/** @template-covariant T */
interface Type { public function describe(): string; }
/** @template T of object @implements Type<T> */
final class InstanceOfType implements Type {
    /** @param class-string<T> $class */
    public function __construct(public string $class) {}
    public function describe(): string { return 'io'; }
}
/**
 * @template T of object
 * @param class-string<T> $class
 * @return InstanceOfType<T>
 */
function typeInstanceOf(string $class): InstanceOfType { return new InstanceOfType($class); }
echo typeInstanceOf(Type::class)->undefinedMethod(), "\n";
"#;
    for flags in [&[][..], &["--strict-php"][..]] {
        let stderr = compile_cli_file_with_flags_expect_failure(source, flags);
        assert!(
            stderr.contains("Undefined method"),
            "expected an Undefined method refusal, got: {stderr}"
        );
    }
}
