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
