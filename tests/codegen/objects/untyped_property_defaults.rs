//! Purpose:
//! Integration tests for untyped property defaults: PHP initializes untyped properties
//! without a default (and with an explicit `= null` default) to null, even when later
//! assignments give the slot a concrete scalar/array type.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Inline PHP fixtures are compiled to native binaries and assertions compare stdout or expected failures.
//! - Untyped null-defaulted properties must ride the same nullable storage as typed `?T` properties.

use super::*;

/// Real constructor, method and static integer overwrites still widen object storage.
#[test]
fn test_untyped_constructor_replay_keeps_real_integer_overwrites() {
    let output = compile_and_run_with_heap_debug(r#"<?php
class RealUntypedPayload { public function __destruct() { echo 'drop|'; } }
class RealConstructorOverwrite {
    public $value;
    public function __construct() { $this->value = new RealUntypedPayload(); $this->value = 7; }
}
class RealMethodOverwrite {
    public $value;
    public static $shared;
    public function __construct() { $this->value = new RealUntypedPayload(); }
    public function change(): void { $this->value = 8; }
    public static function changeStatic(): void { self::$shared = new RealUntypedPayload(); self::$shared = 9; }
}
class RealInheritedOverwrite extends RealMethodOverwrite {}
$first = new RealConstructorOverwrite();
echo $first->value, '|';
$second = new RealInheritedOverwrite();
$second->change(); echo $second->value, '|';
RealInheritedOverwrite::changeStatic(); echo RealMethodOverwrite::$shared, '|';
unset($first, $second);
"#);
    assert!(output.success, "stdout={} stderr={}", output.stdout, output.stderr);
    assert_eq!(output.stdout, "drop|7|drop|8|drop|9|");
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// Instance and static untyped slots keep object and later array payloads independently owned.
#[test]
fn test_untyped_object_property_widens_for_later_array_writes() {
    let out = compile_and_run_with_heap_debug(r#"<?php
class UntypedObjectPayload { public string $name = 'object'; }
class UntypedObjectParent { public $value; public static $shared; }
class UntypedObjectChild extends UntypedObjectParent {}
$holder = new UntypedObjectChild();
var_dump($holder->value, UntypedObjectChild::$shared);
$holder->value = new UntypedObjectPayload();
UntypedObjectChild::$shared = new UntypedObjectPayload();
echo $holder->value->name, ':', UntypedObjectChild::$shared->name, '|';
$holder->value = [4];
UntypedObjectChild::$shared = [6];
$holder->value[0]++;
UntypedObjectChild::$shared[0]++;
echo json_encode($holder->value), ':', json_encode(UntypedObjectChild::$shared), '|';
UntypedObjectParent::$shared = null;
unset($holder);
"#);
    assert!(out.success, "status={} stdout={} stderr={}", out.status, out.stdout, out.stderr);
    assert_eq!(out.stdout, "NULL\nNULL\nobject:object|[5]:[7]|");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Named class constants fold before property storage, reflection and eval default registration.
#[test]
fn test_named_class_constant_defaults_fold_in_all_property_consumers() {
    let out = compile_and_run(r#"<?php
namespace Defaults;
class Payload {}
use Defaults\Payload as Alias;
class Holder {
    public string $plain = Alias::class;
    public string $handler = Alias::class . "Handler";
    public static string $staticPlain = \Defaults\Payload::class;
    public static string $staticHandler = \Defaults\Payload::class . "Handler";
}
$holder = new Holder();
echo $holder->plain, "|", $holder->handler, "|", Holder::$staticPlain, "|", Holder::$staticHandler, "\n";
$source = $argc > 0 ? '
$property = new ReflectionProperty("Defaults\\Holder", "plain");
echo $property->getDefaultValue(), "|";
$property = new ReflectionProperty("Defaults\\Holder", "staticPlain");
echo $property->getDefaultValue(), "|";
$defaults = get_class_vars("Defaults\\Holder");
echo $defaults["handler"], "|", $defaults["staticHandler"];
' : '';
eval($source);
"#);
    assert_eq!(out, "Defaults\\Payload|Defaults\\PayloadHandler|Defaults\\Payload|Defaults\\PayloadHandler\nDefaults\\Payload|Defaults\\Payload|Defaults\\PayloadHandler|Defaults\\PayloadHandler");
}

/// Verifies that an untyped instance property with no default reads as null before any assignment.
#[test]
fn test_untyped_property_without_default_defaults_to_null() {
    let out = compile_and_run(
        r#"<?php
class Car {
    public $never;
}
$c = new Car();
var_dump($c->never);
"#,
    );
    assert_eq!(out, "NULL\n");
}

/// Verifies that a global-constant reference inside a static or instance property default is
/// resolved to its value before the literal default is materialized, including when it appears
/// as an array element.
#[test]
fn test_property_defaults_resolve_global_constant_references() {
    let out = compile_and_run(
        r#"<?php
const ELEPHC_DEFAULT_NUMBER = 7;
class Holder {
    public static $staticScalar = ELEPHC_DEFAULT_NUMBER;
    public static $staticArray = ['a', ELEPHC_DEFAULT_NUMBER];
    public $instanceArray = [ELEPHC_DEFAULT_NUMBER, 'b'];
}
$h = new Holder();
echo Holder::$staticScalar, "|", Holder::$staticArray[1], "|", $h->instanceArray[0], "\n";
"#,
    );
    assert_eq!(out, "7|7|7\n");
}

/// Verifies that an untyped no-default property later assigned an int still defaults to null.
#[test]
fn test_untyped_property_without_default_assigned_int_later() {
    let out = compile_and_run(
        r#"<?php
class Car {
    public $pippo;
}
$c = new Car();
var_dump($c->pippo);
$c->pippo = 5;
var_dump($c->pippo);
"#,
    );
    assert_eq!(out, "NULL\nint(5)\n");
}

/// Verifies that an untyped no-default property later assigned a string still defaults to null.
#[test]
fn test_untyped_property_without_default_assigned_string_later() {
    let out = compile_and_run(
        r#"<?php
class Car {
    public $s;
}
$c = new Car();
var_dump($c->s);
$c->s = "hi";
var_dump($c->s);
"#,
    );
    assert_eq!(out, "NULL\nstring(2) \"hi\"\n");
}

/// Verifies that an untyped `= null` property later assigned an int compiles and keeps its null default.
#[test]
fn test_untyped_property_explicit_null_default_assigned_int_later() {
    let out = compile_and_run(
        r#"<?php
class Car {
    public $pippo = null;
}
$c = new Car();
var_dump($c->pippo);
$c->pippo = 5;
var_dump($c->pippo);
"#,
    );
    assert_eq!(out, "NULL\nint(5)\n");
}

/// Verifies that an untyped `= null` property later assigned an array var_dumps NULL before the write.
#[test]
fn test_untyped_property_explicit_null_default_assigned_array_later() {
    let out = compile_and_run(
        r#"<?php
class Car {
    public $arr = null;
}
$c = new Car();
var_dump($c->arr);
$c->arr = [1, 2];
echo $c->arr[1], "\n";
"#,
    );
    assert_eq!(out, "NULL\n2\n");
}

/// Verifies bool and float assignments to untyped `= null` properties keep the null default.
#[test]
fn test_untyped_property_explicit_null_default_assigned_bool_and_float() {
    let out = compile_and_run(
        r#"<?php
class Car {
    public $b = null;
    public $f = null;
}
$c = new Car();
var_dump($c->b);
var_dump($c->f);
$c->b = true;
$c->f = 1.5;
var_dump($c->b);
var_dump($c->f);
"#,
    );
    assert_eq!(out, "NULL\nNULL\nbool(true)\nfloat(1.5)\n");
}

/// Verifies is_null()/`=== null` observe the null default of an untyped property before and after a write.
#[test]
fn test_untyped_property_null_default_strict_null_comparison() {
    let out = compile_and_run(
        r#"<?php
class Car {
    public $x = null;
}
$c = new Car();
echo is_null($c->x) ? "y" : "n";
echo ($c->x === null) ? "y" : "n";
$c->x = 5;
echo is_null($c->x) ? "y" : "n";
echo ($c->x === null) ? "y" : "n";
echo "\n";
"#,
    );
    assert_eq!(out, "yynn\n");
}

/// Verifies that an untyped static property with no default reads as null before any assignment.
#[test]
fn test_untyped_static_property_without_default_defaults_to_null() {
    let out = compile_and_run(
        r#"<?php
class Car {
    public static $sp;
}
var_dump(Car::$sp);
Car::$sp = 5;
var_dump(Car::$sp);
"#,
    );
    assert_eq!(out, "NULL\nint(5)\n");
}

/// Verifies that an untyped `= null` static property later assigned a string keeps its null default.
#[test]
fn test_untyped_static_property_explicit_null_default_assigned_string_later() {
    let out = compile_and_run(
        r#"<?php
class Car {
    public static $spn = null;
}
var_dump(Car::$spn);
Car::$spn = "hi";
var_dump(Car::$spn);
"#,
    );
    assert_eq!(out, "NULL\nstring(2) \"hi\"\n");
}

/// Verifies an object passed through an untyped static-method parameter can be stored in and
/// returned from an inferred object static-property slot without an EIR storage mismatch.
#[test]
fn test_untyped_static_property_assignment_expression_from_dynamic_parameter_returns_object() {
    let out = compile_and_run(
        r#"<?php
class Container {
    protected static $instance;

    public static function set($container) {
        return static::$instance = $container;
    }

    public static function get() {
        return static::$instance;
    }
}

$container = new Container();
var_dump(Container::set($container) === $container);
var_dump(Container::get() === $container);
"#,
    );
    assert_eq!(out, "bool(true)\nbool(true)\n");
}

/// Verifies heterogeneous assignments to an untyped `= null` property follow last-write-wins like PHP.
#[test]
fn test_untyped_property_heterogeneous_assignments_last_value_wins() {
    let out = compile_and_run(
        r#"<?php
class Car {
    public $h = null;
}
$c = new Car();
var_dump($c->h);
$c->h = 1;
var_dump($c->h);
$c->h = "s";
var_dump($c->h);
"#,
    );
    assert_eq!(out, "NULL\nint(1)\nstring(1) \"s\"\n");
}

/// Verifies the already-working untyped object-holding property keeps its null default (regression guard).
#[test]
fn test_untyped_property_object_null_default_still_works() {
    let out = compile_and_run(
        r#"<?php
class Dep {
    public function id(): int {
        return 7;
    }
}
class Holder {
    public $obj = null;
}
$h = new Holder();
var_dump($h->obj);
$h->obj = new Dep();
echo $h->obj->id(), "\n";
"#,
    );
    assert_eq!(out, "NULL\n7\n");
}

/// Verifies untyped properties with a concrete non-null default are unaffected (regression guard).
#[test]
fn test_untyped_property_nonnull_default_unchanged() {
    let out = compile_and_run(
        r#"<?php
class Car {
    public $n = 1;
    public $s = "a";
}
$c = new Car();
var_dump($c->n);
var_dump($c->s);
"#,
    );
    assert_eq!(out, "int(1)\nstring(1) \"a\"\n");
}

/// Verifies an untyped property with a scalar default holds a value of another kind written
/// later, from inside a method and from outside the class.
///
/// A scalar default (`= false`, `= ''`, `= 1.5`) is only the slot's FIRST value, but the slot kept
/// the default's type and every other write was coerced into it: `$this->withinTransaction = 'db'`
/// on a `= false` property (Laravel's `Pipeline`) read back as `true`, silently. An external
/// `$p->withinTransaction = 'x'` was refused by the backend instead.
///
/// Reference value captured from php 8.5.10.
#[test]
fn test_untyped_scalar_default_property_holds_later_values_of_another_kind() {
    let out = compile_and_run(
        r#"<?php
class Pipe {
    public $withinTransaction = false;
    public $label = '';
    public $ratio = 1.5;
    public function within($name) { $this->withinTransaction = $name; return $this; }
    public function describe() { return $this->withinTransaction !== false ? "tx:" . $this->withinTransaction : "none"; }
}
$p = new Pipe();
echo $p->describe(), "\n";
$p->withinTransaction = 'x';
echo $p->describe(), "\n";
echo (new Pipe())->within('db')->describe(), "\n";
$q = new Pipe();
$q->label = 42;
$q->ratio = 'half';
var_dump($q->label, $q->ratio, (new Pipe())->label, (new Pipe())->ratio);
"#,
    );
    assert_eq!(
        out,
        "none\ntx:x\ntx:db\nint(42)\nstring(4) \"half\"\nstring(0) \"\"\nfloat(1.5)\n"
    );
}


/// Verifies an ARRAY LITERAL default on a `?array`, `mixed` or other union property compiles and
/// reads back (issue #688).
///
/// Declaring the class was enough to be refused — no read, no write, no iteration:
///
///     class C { public ?array $x = [1, 2]; }
///     EIR backend error: unsupported EIR backend feature:
///     object_new for default value of property $x with PHP type Union([Array(Mixed), Void])
///
/// The positional spelling was fixed when the `mixed` slot learned to box an indexed literal; the
/// KEYED spelling had no default form at all and kept failing with the same message. PHP has no
/// separate associative array type, so `["k" => 1]` in a `?array` slot is the same default as
/// `[1, 2]` is — only the storage a string key needs differs.
///
/// The matrix keeps the two spellings beside the shapes that already worked, so a future change
/// cannot fix one and lose the other: a plain `array` slot, a `mixed` slot holding a scalar, an
/// explicit `null` default, and the constructor-assignment workaround the issue documented.
///
/// Every expected value is verbatim host PHP 8.5.10 output for the same fixture.
#[test]
fn test_array_literal_defaults_on_union_and_mixed_properties() {
    let out = compile_and_run(
        r#"<?php
class A { public ?array $x = [1, 2]; }
class B { public ?array $x = []; }
class C { public mixed $x = [1, 2]; }
class D { public ?array $x = null; }
class E { public array $x = [1, 2]; }
class F { public mixed $x = 5; }
class G { public ?array $x = null; public function __construct() { $this->x = [1, 2]; } }
class H { public ?array $x = ["k" => 1, "j" => "s"]; }
class I { public static ?array $x = [1, 2]; }
class J { public array|string $x = [1, 2]; }
class K { public mixed $x = ["k" => 1]; }
$a = new A(); echo count($a->x), ":", implode(",", $a->x), "\n";
$b = new B(); echo count($b->x), "\n";
$c = new C(); echo count($c->x), ":", implode(",", $c->x), "\n";
$d = new D(); var_dump($d->x);
$e = new E(); echo count($e->x), "\n";
$f = new F(); var_dump($f->x);
$g = new G(); echo count($g->x), "\n";
$h = new H(); echo count($h->x), ":", $h->x["k"], ":", $h->x["j"], "\n";
echo count(I::$x), "\n";
$j = new J(); echo count($j->x), "\n";
$k = new K(); echo count($k->x), ":", $k->x["k"], "\n";
"#,
    );
    assert_eq!(
        out,
        concat!(
            "2:1,2\n",
            "0\n",
            "2:1,2\n",
            "NULL\n",
            "2\n",
            "int(5)\n",
            "2\n",
            "2:1:s\n",
            "2\n",
            "2\n",
            "1:1\n",
        )
    );
}

/// `Foo::class` is a compile-time string, so it is a legal property default: a static or an
/// instance property, typed or `mixed`, an array value or an array key, through an import
/// alias. Each of these failed in the backend, e.g. `static property initializer for default
/// value of static property ... with PHP type Str`.
#[test]
fn test_named_class_constant_is_a_literal_property_default() {
    let out = compile_and_run(
        r#"<?php
namespace App\Shapes;

use App\Shapes\Circle as Round;

final class Circle {}
final class Square {}

final class Holder
{
    public static string $fallback = Circle::class;
    public static ?string $maybe = Round::class;
    public string $name = Square::class;
    public mixed $any = \stdClass::class;
    public array $classes = ['sq' => Square::class, 'ci' => Circle::class];
    public array $list = [Square::class, Circle::class];
    public array $byClass = [Square::class => 4, Circle::class => 0];
    public static array $registry = [Circle::class => 'round'];
    public const KIND = Square::class;

    public function describe(string $default = Circle::class): string
    {
        return $default;
    }
}

echo Holder::$fallback, "\n";
echo Holder::$maybe, "\n";
$h = new Holder();
echo $h->name, "\n";
echo $h->any, "\n";
echo $h->classes['ci'], "\n";
echo implode(',', $h->list), "\n";
echo $h->byClass[Square::class], "\n";
echo Holder::$registry[Circle::class], "\n";
echo Holder::KIND, "\n";
echo $h->describe(), "\n";
"#,
    );
    assert_eq!(
        out,
        concat!(
            "App\\Shapes\\Circle\n",
            "App\\Shapes\\Circle\n",
            "App\\Shapes\\Square\n",
            "stdClass\n",
            "App\\Shapes\\Circle\n",
            "App\\Shapes\\Square,App\\Shapes\\Circle\n",
            "4\n",
            "round\n",
            "App\\Shapes\\Square\n",
            "App\\Shapes\\Circle\n",
        )
    );
}

/// Reflection reports a `Foo::class` default as the string it stores: `hasDefaultValue()` and
/// `getDefaultValue()` on a property (a scalar, an array value and an array key) and on a
/// parameter. The default compiled, but Reflection still saw an unknown expression and said there
/// was none. Regression for #1350.
#[test]
fn test_named_class_constant_default_is_reflected() {
    let out = compile_and_run(
        r#"<?php
namespace App;
class Repo {}
class C {
    public string $x = Repo::class;
    public static string $s = \stdClass::class;
    public array $list = [Repo::class, C::class => 'self'];
}
function f(string $name = Repo::class): string { return $name; }
$r = new \ReflectionProperty(C::class, 'x');
var_dump($r->hasDefaultValue(), $r->getDefaultValue());
var_dump((new \ReflectionProperty(C::class, 's'))->getDefaultValue());
var_dump((new \ReflectionProperty(C::class, 'list'))->getDefaultValue());
var_dump((new \ReflectionFunction('App\f'))->getParameters()[0]->getDefaultValue());
"#,
    );
    assert_eq!(
        out,
        concat!(
            "bool(true)\n",
            "string(8) \"App\\Repo\"\n",
            "string(8) \"stdClass\"\n",
            "array(2) {\n",
            "  [0]=>\n",
            "  string(8) \"App\\Repo\"\n",
            "  [\"App\\C\"]=>\n",
            "  string(4) \"self\"\n",
            "}\n",
            "string(8) \"App\\Repo\"\n",
        )
    );
}
