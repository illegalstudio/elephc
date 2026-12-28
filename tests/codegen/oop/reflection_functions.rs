//! Purpose:
//! End-to-end codegen tests for ReflectionFunction invocation paths over AOT
//! function metadata.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - `ReflectionFunction::invoke()` and `invokeArgs()` are lowered for
//!   statically-known reflectors whose target user function has declared
//!   parameter types, plus supported callable builtins.
//! - Tests cover inline constructors, local tracking, case-insensitive function
//!   names, defaults, named arguments, and static argument arrays.

use super::*;

/// Layered diamond inheritance preserves method declaration order without duplicate names.
#[test]
fn test_reflection_interface_methods_layered_diamond() {
    let mut source = String::from("<?php\ninterface Root { public function base(); }\n");
    let mut parents = String::from("Root");
    for layer in 0..3 {
        source.push_str(&format!(
            "interface Left{layer} extends {parents} {{}}\ninterface Right{layer} extends {parents} {{}}\n"
        ));
        parents = format!("Left{layer}, Right{layer}");
    }
    source.push_str(&format!(
        "interface Leaf extends {parents} {{ public static function first(); public function last(); }}\n"
    ));
    source.push_str(
        "foreach ((new ReflectionClass(Leaf::class))->getMethods() as $method) { echo $method->getName(), \",\"; }"
    );
    assert_eq!(compile_and_run(&source), "first,last,base,");
}

/// Interface methods retain declaration order across static methods, parents, and redeclarations.
#[test]
fn test_reflection_interface_methods_follow_declaration_order() {
    let out = compile_and_run(r#"<?php
interface ParentOne { public function inheritedOne(); public static function inheritedTwo(); }
interface ParentTwo { public function other(); }
interface Ordered extends ParentOne, ParentTwo {
    public function zebra();
    public static function alpha();
    public function middle();
    public function inheritedOne();
    public static function beta();
    public function last();
}
foreach ((new ReflectionClass(Ordered::class))->getMethods() as $method) {
    echo $method->getName(), ",";
}
"#);
    assert_eq!(out, "zebra,alpha,middle,inheritedOne,beta,last,inheritedTwo,other,");
}

/// Packed-or-hash storage reflects as one PHP type, with composite type methods called after narrowing.
#[test]
fn test_reflection_function_array_storage_has_one_php_type() {
    let out = compile_and_run(
        r#"<?php
function reflectArrayType(array $items): array { return $items; }
function reflectNullableArrayType(?array $items): ?array { return $items; }
function reflectUnionArrayType(array|string $items): array|string { return $items; }
$plain = new ReflectionFunction("reflectArrayType");
$nullable = new ReflectionFunction("reflectNullableArrayType");
$union = new ReflectionFunction("reflectUnionArrayType");
echo get_class($plain->getParameters()[0]->getType()), ":", $plain->getParameters()[0]->getType(),
    ":", $plain->getReturnType(), "|";
echo get_class($nullable->getParameters()[0]->getType()), ":", $nullable->getParameters()[0]->getType(),
    ":", $nullable->getReturnType(), "|";
$parameterType = $union->getParameters()[0]->getType();
$returnType = $union->getReturnType();
echo get_class($parameterType), ":";
if ($parameterType instanceof ReflectionUnionType) {
    echo count($parameterType->getTypes());
} else {
    echo "not-parameter-union";
}
echo ":";
if ($returnType instanceof ReflectionUnionType) {
    echo count($returnType->getTypes());
} else {
    echo "not-return-union";
}
"#,
    );
    assert_eq!(out, "ReflectionNamedType:array:array|ReflectionNamedType:?array:?array|ReflectionUnionType:2:2");
}

/// Verifies AOT `ReflectionFunction` exposes function-abstract predicate metadata.
#[test]
fn test_reflection_function_reports_aot_function_abstract_predicates() {
    let out = compile_and_run(
        r#"<?php
#[Deprecated]
function reflect_function_meta_deprecated(): void {}
function reflect_function_meta_generator() { yield 1; }
function reflect_function_meta_plain(): void {}

$deprecated = new ReflectionFunction("reflect_function_meta_deprecated");
$generator = new ReflectionFunction("reflect_function_meta_generator");
$plain = new ReflectionFunction("reflect_function_meta_plain");
echo ($deprecated->isDeprecated() ? "D" : "d") . ":";
echo ($plain->isDeprecated() ? "D" : "d") . ":";
echo ($generator->isGenerator() ? "G" : "g") . ":";
echo ($plain->isGenerator() ? "G" : "g") . ":";
echo ($plain->isClosure() ? "C" : "c") . ":";
echo ($plain->returnsReference() ? "R" : "r") . ":";
echo ($plain->hasTentativeReturnType() ? "H" : "h") . ":";
echo ($plain->getTentativeReturnType() === null ? "Q" : "q") . ":";
echo $plain->isDisabled() ? "X" : "x";
"#,
    );
    assert_eq!(out, "D:d:G:g:c:r:h:Q:x");
}

/// Verifies `ReflectionFunction` exposes declared AOT return type metadata.
#[test]
fn test_reflection_function_reports_aot_return_type_metadata() {
    let out = compile_and_run(
        r#"<?php
function reflect_return_named(?int $value): ?int { return $value; }
function reflect_return_union(): int|string { return 1; }
function reflect_return_never(): never { throw new Exception("stop"); }
function reflect_return_plain() {}

$namedRef = new ReflectionFunction("reflect_return_named");
$named = $namedRef->getReturnType();
echo ($namedRef->hasReturnType() ? "T" : "t") . ":";
echo $named->getName() . ":";
echo ($named->allowsNull() ? "N" : "n") . ":";
echo ($named->isBuiltin() ? "B" : "b") . ":";
$declaring = $namedRef->getParameters()[0]->getDeclaringFunction()->getReturnType();
echo $declaring->getName() . ":";
$union = (new ReflectionFunction("reflect_return_union"))->getReturnType();
if ($union instanceof ReflectionUnionType) {
    echo count($union->getTypes()) . ":";
    foreach ($union->getTypes() as $type) {
        echo $type->getName();
        echo $type->isBuiltin() ? "B" : "b";
    }
} else {
    echo "not-union";
}
echo ":";
$never = (new ReflectionFunction("reflect_return_never"))->getReturnType();
echo $never->getName() . ":";
echo ($never->allowsNull() ? "N" : "n") . ":";
echo ($never->isBuiltin() ? "B" : "b") . ":";
$plain = new ReflectionFunction("reflect_return_plain");
echo ($plain->hasReturnType() ? "P" : "p") . ":";
echo $plain->getReturnType() === null ? "Q" : "q";
"#,
    );
    assert_eq!(out, "T:int:N:B:int:2:stringBintB:never:n:B:p:Q");
}

/// Verifies `ReflectionFunction::isVariadic()` reports the function-level variadic flag.
#[test]
fn test_reflection_function_reports_aot_variadic_flag() {
    let out = compile_and_run(
        r#"<?php
function reflect_variadic_function(string $head, string ...$tail): void {}
function reflect_fixed_function(string $head): void {}

$variadic = new ReflectionFunction("reflect_variadic_function");
$fixed = new ReflectionFunction("reflect_fixed_function");
echo ($variadic->isVariadic() ? "V" : "v") . ":";
echo $variadic->getNumberOfParameters() . ":";
echo ($fixed->isVariadic() ? "V" : "v");
"#,
    );
    assert_eq!(out, "V:2:v");
}

/// Verifies `ReflectionFunction` exposes AOT function name and origin metadata.
#[test]
fn test_reflection_function_reports_aot_name_origin_predicates() {
    let out = compile_and_run(
        r#"<?php
namespace ReflectFunctionMetaNs;

function sample(): void {}

$ref = new \ReflectionFunction("ReflectFunctionMetaNs\\sample");
echo $ref->getName() . ":";
echo $ref->getShortName() . ":";
echo $ref->getNamespaceName() . ":";
echo ($ref->inNamespace() ? "Y" : "N") . ":";
echo ($ref->isInternal() ? "I" : "i") . ":";
echo $ref->isUserDefined() ? "U" : "u";
"#,
    );
    assert_eq!(out, "ReflectFunctionMetaNs\\sample:sample:ReflectFunctionMetaNs:Y:i:U");
}

/// Verifies `ReflectionFunction` exposes supported callable-builtin metadata.
#[test]
fn test_reflection_function_reports_builtin_metadata() {
    let out = compile_and_run(
        r#"<?php
$ref = new ReflectionFunction("STRLEN");
echo $ref->getName() . ":";
echo $ref->getShortName() . ":";
echo ($ref->isInternal() ? "I" : "i") . ":";
echo ($ref->isUserDefined() ? "U" : "u") . ":";
echo ($ref->hasReturnType() ? "T" : "t") . ":";
echo $ref->getReturnType()->getName() . ":";
$params = $ref->getParameters();
echo count($params) . ":";
echo $params[0]->getName() . ":";
echo ($params[0]->hasType() ? "P" : "p") . ":";
echo $params[0]->getType()->getName() . ":";
echo ($params[0]->getDeclaringFunction()->isInternal() ? "D" : "d") . ":";
echo (new ReflectionParameter("strlen", "string"))->getDeclaringFunction()->getName();
"#,
    );
    assert_eq!(out, "strlen:strlen:I:u:T:int:1:string:P:string:D:strlen");
}

/// Verifies reflected builtin invocation raises PHP's catchable arity and named-argument
/// errors instead of reaching lowering with missing operands.
#[test]
fn test_reflection_function_invoke_builtin_arity_errors_are_catchable() {
    let out = compile_and_run(
        r#"<?php
try { (new ReflectionFunction("strlen"))->invoke(); } catch (ArgumentCountError $e) { echo $e->getMessage(), "
"; }
try { (new ReflectionFunction("strlen"))->invoke("a", "b"); } catch (ArgumentCountError $e) { echo $e->getMessage(), "
"; }
try { (new ReflectionFunction("strlen"))->invokeArgs([]); } catch (ArgumentCountError $e) { echo $e->getMessage(), "
"; }
try { (new ReflectionFunction("array_slice"))->invoke([]); } catch (ArgumentCountError $e) { echo $e->getMessage(), "
"; }
try { (new ReflectionFunction("array_slice"))->invoke(array: []); } catch (ArgumentCountError $e) { echo $e->getMessage(), "
"; }
try { (new ReflectionFunction("strlen"))->invoke(foo: "x"); } catch (Error $e) { echo $e->getMessage(), "
"; }
echo (new ReflectionFunction("strlen"))->invoke(string: "abc"), "
";
"#,
    );
    assert_eq!(
        out,
        "strlen() expects exactly 1 argument, 0 given
strlen() expects exactly 1 argument, 2 given
strlen() expects exactly 1 argument, 0 given
array_slice() expects at least 2 arguments, 1 given
array_slice() expects at least 2 arguments, 1 given
Unknown named parameter $foo
3
"
    );
}

/// Verifies `ReflectionFunction::invoke()` and `invokeArgs()` call supported builtins.
#[test]
fn test_reflection_function_invoke_calls_builtin_functions() {
    let out = compile_and_run(
        r#"<?php
echo (new ReflectionFunction("STRLEN"))->invoke("abc");
echo ":";
echo (new ReflectionFunction("strlen"))->invoke(string: "abcd");
echo ":";
$ref = new ReflectionFunction("strlen");
echo $ref->invokeArgs(["abcde"]);
echo ":";
echo $ref->invokeArgs(args: ["string" => "abcdef"]);
"#,
    );
    assert_eq!(out, "3:4:5:6");
}

/// Verifies non-closure `ReflectionFunction` objects report no used variables.
#[test]
fn test_reflection_function_reports_empty_closure_used_variables() {
    let out = compile_and_run(
        r#"<?php
function reflect_function_closure_vars_plain(): void {}

$user = new ReflectionFunction("reflect_function_closure_vars_plain");
$builtin = new ReflectionFunction("strlen");
echo count($user->getClosureUsedVariables()) . ":";
echo count($builtin->getClosureUsedVariables()) . ":";
$vars = $user->getClosureUsedVariables();
$vars["x"] = "changed";
echo count($user->getClosureUsedVariables());
"#,
    );
    assert_eq!(out, "0:0:0");
}

/// Verifies `ReflectionFunction::invoke()` calls declared AOT functions.
#[test]
fn test_reflection_function_invoke_calls_declared_aot_functions() {
    let out = compile_and_run(
        r#"<?php
function reflect_function_invoke_target(string $left, string $right = "B"): string {
    return $left . $right;
}

function reflect_function_invoke_zero(): string {
    return "Z";
}

echo (new ReflectionFunction("REFLECT_FUNCTION_INVOKE_TARGET"))->invoke("A", "C");
echo ":";
echo (new ReflectionFunction(function: "\\reflect_function_invoke_target"))->invoke(right: "Y", left: "X");
echo ":";
$ref = new ReflectionFunction("reflect_function_invoke_target");
echo $ref->invoke("L");
echo ":";
echo (new ReflectionFunction("reflect_function_invoke_zero"))->invoke();
"#,
    );
    assert_eq!(out, "AC:XY:LB:Z");
}

/// Verifies `ReflectionFunction::invokeArgs()` forwards static argument arrays.
#[test]
fn test_reflection_function_invoke_args_calls_declared_aot_functions() {
    let out = compile_and_run(
        r#"<?php
function reflect_function_invoke_args_target(string $left, string $right = "B"): string {
    return $left . $right;
}

echo (new ReflectionFunction("reflect_function_invoke_args_target"))->invokeArgs(["right" => "Y", "left" => "X"]);
echo ":";
$localArgs = ["right" => "P", "left" => "O"];
$ref = new ReflectionFunction("reflect_function_invoke_args_target");
echo $ref->invokeArgs($localArgs);
echo ":";
echo $ref->invokeArgs(...[["A", "C"]]);
echo ":";
echo $ref->invokeArgs(args: ["Q"]);
"#,
    );
    assert_eq!(out, "XY:OP:AC:QB");
}

/// Dynamic ReflectionFunction receivers still enforce builtin arity through descriptor
/// invocation, including typed parameters, try/catch-cleared traces, reference aliases,
/// invokeArgs arrays, and named invokeArgs openings.
#[test]
fn test_reflection_function_dynamic_invoke_builtin_arity_errors() {
    let out = compile_and_run(
        r#"<?php
function run(ReflectionFunction $f): void {
    try { var_dump($f->invoke("hello", "world")); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
    try { var_dump($f->invokeArgs(["hello", "world"])); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
    try { var_dump($f->invokeArgs(args: ["hello", "world"])); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
    try { var_dump($f->invoke()); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
    try { var_dump($f->invokeArgs([])); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
    var_dump($f->invoke("hello"));
    var_dump($f->invokeArgs(["abcdef"]));
}
function aliasRun(ReflectionFunction $f): void {
    $alias =& $f;
    try { var_dump($alias->invoke("hello", "world")); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
    var_dump($alias->invoke("hello"));
}
function sliceArity(ReflectionFunction $f): void {
    try { $f->invokeArgs([]); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
    try { $f->invokeArgs(["a", "b", "c"]); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
    var_dump($f->invokeArgs([" x "]));
}
function clearedRun(bool $clear): void {
    $f = new ReflectionFunction("strlen");
    try { if ($clear) { $f = new ReflectionFunction("strlen"); } } catch (Throwable $e) {}
    try { var_dump($f->invokeArgs(["hello", "world"])); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
    var_dump($f->invoke("hello"));
}
run(new ReflectionFunction("strlen"));
aliasRun(new ReflectionFunction("strlen"));
clearedRun(false);
sliceArity(new ReflectionFunction("trim"));
"#,
    );
    assert_eq!(
        out,
        "ArgumentCountError: strlen() expects exactly 1 argument, 2 given
ArgumentCountError: strlen() expects exactly 1 argument, 2 given
ArgumentCountError: strlen() expects exactly 1 argument, 2 given
ArgumentCountError: strlen() expects exactly 1 argument, 0 given
ArgumentCountError: strlen() expects exactly 1 argument, 0 given
int(5)
int(6)
ArgumentCountError: strlen() expects exactly 1 argument, 2 given
int(5)
ArgumentCountError: strlen() expects exactly 1 argument, 2 given
int(5)
ArgumentCountError: trim() expects at least 1 argument, 0 given
ArgumentCountError: trim() expects at most 2 arguments, 3 given
string(1) \"x\"
"
    );
}

/// An earlier argument that mutates a tracked spread array is observed by the runtime spread,
/// matching PHP's source-order evaluation.
#[test]
fn test_reflection_function_invoke_earlier_argument_mutation_updates_spread() {
    let out = compile_and_run(
        r#"<?php
function reflect_invoke_join(string $left, string $right): string {
    return $left . ":" . $right;
}
$ref = new ReflectionFunction("reflect_invoke_join");
$args = ["old"];
var_dump($ref->invoke($args[0] = "new", ...$args));
"#,
    );
    assert_eq!(out, "string(7) \"new:new\"\n");
}

/// A tracked reflection argument array is invalidated by in-place mutation, by-reference
/// calls, and by-reference foreach, so the spread replays the runtime array, not the stale
/// literal binding.
#[test]
fn test_reflection_function_invoke_tracked_spread_mutation_invalidates() {
    let out = compile_and_run(
        r#"<?php
$ref = new ReflectionFunction("strlen");
$args = ["abc"];
$args[] = "def";
try { var_dump($ref->invoke(...$args)); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "
"; }
$args = ["abc"];
$args[0] = "wxyz";
var_dump($ref->invoke(...$args));
$args = ["abcd"];
sort($args);
var_dump($ref->invoke(...$args));
$args = ["abcde"];
foreach ($args as &$v) { $v = "abcdef"; }
var_dump($ref->invoke(...$args));
"#,
    );
    assert_eq!(
        out,
        "ArgumentCountError: strlen() expects exactly 1 argument, 2 given
int(4)
int(4)
int(6)
"
    );
}

/// A conditional-global local holding an ordinary class keeps normal dispatch even when a global
/// of the same name is a ReflectionFunction.
#[test]
fn test_conditional_global_ordinary_class_invoke_not_hijacked() {
    let out = compile_and_run(
        r#"<?php
class C { public function invoke(string $a = "x", string $b = "y"): string { return "C" . $a . $b; } }
function right(): string { return "right"; }
$r = new ReflectionFunction("right");
function f(bool $flag): void {
    $r = new C();
    if ($flag) { global $r; }
    echo $r->invoke(), "
";
}
f(false);
f(true);
"#,
    );
    assert_eq!(out, "Cxy
right
");
}

/// A compile-time-known tracked argument array spread into `ReflectionFunction::invoke(...)`
/// expands to fixed arguments before builtin lowering, so empty and surplus arrays report the
/// normal catchable arity error instead of panicking on void array element types.
#[test]
fn test_reflection_function_invoke_tracked_spread_arrays() {
    let out = compile_and_run(
        r#"<?php
$ref = new ReflectionFunction("strlen");
$empty = [];
try { var_dump($ref->invoke(...$empty)); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
$two = ["hello", "world"];
try { var_dump($ref->invoke(...$two)); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
$one = ["hello"];
var_dump($ref->invoke(...$one));
$named = ["string" => "abcdef"];
var_dump($ref->invoke(...$named));
"#,
    );
    assert_eq!(
        out,
        "ArgumentCountError: strlen() expects exactly 1 argument, 0 given
ArgumentCountError: strlen() expects exactly 1 argument, 2 given
int(5)
int(6)
"
    );
}

/// Verifies `ReflectionFunction::invoke()` supports inferred AOT signatures.
#[test]
fn test_reflection_function_invoke_calls_inferred_aot_signature() {
    let out = compile_and_run(
        r#"<?php
function reflect_function_invoke_inferred($left, $right) {
    return $left . $right;
}

echo (new ReflectionFunction("reflect_function_invoke_inferred"))->invoke("A", "B");
"#,
    );
    assert_eq!(out, "AB");
}

/// Verifies `returnsReference()` reports the declaration instead of a baked `false`.
///
/// It was registered with `builtin_reflection_constant_false_bool_method`, so it answered `false`
/// for every callable — including `function &f()`, where PHP answers `true` (#1231). Every
/// sibling predicate that can vary is property-backed; this one now is too, reading
/// `__returns_reference` off the same `FunctionSig::by_ref_return` the member is built from.
///
/// No static method is among the rows: a by-reference return of a `static` local is refused by
/// the lowering ("this compiler can transfer only a local it can promote to a managed reference
/// cell in place"), so such a declaration cannot be compiled to reflect on.
#[test]
fn test_returns_reference_reports_the_declaration() {
    let out = compile_and_run(
        r#"<?php
class Box { public $v = 1; }

function &getv(Box $o) { return $o->v; }
function plain(Box $o) { return $o->v; }

class RefHolder {
    public $w = 2;
    public function &get() { return $this->w; }
    public function plain() { return $this->w; }
}

echo (new ReflectionFunction('getv'))->returnsReference() ? "y" : "n";
echo (new ReflectionFunction('plain'))->returnsReference() ? "y" : "n";
echo (new ReflectionMethod('RefHolder', 'get'))->returnsReference() ? "y" : "n";
echo (new ReflectionMethod('RefHolder', 'plain'))->returnsReference() ? "y" : "n";
"#,
    );

    assert_eq!(out, "ynyn");
}

/// Verifies the listing path agrees with the constructed one.
///
/// `getMethods()` builds its entries through a different path than `new ReflectionMethod(...)`,
/// and a flag threaded through only one of them is how the two come to disagree about the same
/// declaration — which is the shape this issue is an instance of.
#[test]
fn test_listed_and_constructed_returns_reference_agree() {
    let out = compile_and_run(
        r#"<?php
class RefHolder {
    public $w = 2;
    public function &get() { return $this->w; }
    public function plain() { return $this->w; }
}

$listed = [];
foreach ((new ReflectionClass('RefHolder'))->getMethods() as $m) {
    $listed[$m->getName()] = $m->returnsReference();
}
echo $listed['get'] ? "y" : "n";
echo $listed['plain'] ? "y" : "n";
echo (new ReflectionMethod('RefHolder', 'get'))->returnsReference() === $listed['get'] ? "same" : "differs";
"#,
    );

    assert_eq!(out, "ynsame");
}

/// Verifies an interface's `function &m()` declaration reports through every path.
///
/// Interface methods are built by their own constructor, which wrote a baked `false` into both
/// records it makes even though its signature carries `by_ref_return`: the listed method, which
/// `getMethods()` and `new ReflectionMethod(...)` both read, and the declaring-function record a
/// parameter's `getDeclaringFunction()` reads. Entries are keyed by name because the listing
/// order of an interface's `getMethods()` is not what this asserts.
#[test]
fn test_interface_method_returns_reference_reports_the_declaration() {
    let out = compile_and_run(
        r#"<?php
interface RefContract {
    public function &byRef(int $n): array;
    public function byVal(): array;
}

$listed = [];
foreach ((new ReflectionClass('RefContract'))->getMethods() as $m) {
    $listed[$m->getName()] = $m->returnsReference();
}
echo $listed['byRef'] ? "y" : "n";
echo $listed['byVal'] ? "y" : "n";
$byRef = new ReflectionMethod('RefContract', 'byRef');
echo $byRef->returnsReference() ? "y" : "n";
echo (new ReflectionMethod('RefContract', 'byVal'))->returnsReference() ? "y" : "n";
$params = $byRef->getParameters();
$declaring = $params[0]->getDeclaringFunction();
echo $declaring->returnsReference() ? "y" : "n";
"#,
    );

    assert_eq!(out, "ynyny");
}

/// Verifies a trait's `function &m()` declaration reports through the trait itself (#1259).
///
/// A method reflected on the trait reads the trait's own signature, which EIR lowering built with
/// a baked `by_ref_return: false`; the class that uses the trait always reported the declaration.
/// Expected output measured on PHP 8.5.10.
#[test]
fn test_trait_method_returns_reference_reports_the_declaration() {
    let out = compile_and_run(
        r#"<?php
trait RefTrait {
    public $w = 2;
    public function &get() { return $this->w; }
    public function plain() { return $this->w; }
}
class UsesRefTrait { use RefTrait; }

echo (new ReflectionMethod('RefTrait', 'get'))->returnsReference() ? "y" : "n";
echo (new ReflectionMethod('RefTrait', 'plain'))->returnsReference() ? "y" : "n";
echo (new ReflectionMethod('UsesRefTrait', 'get'))->returnsReference() ? "y" : "n";
echo (new ReflectionMethod('UsesRefTrait', 'plain'))->returnsReference() ? "y" : "n";
$listed = [];
foreach ((new ReflectionClass('RefTrait'))->getMethods() as $m) {
    $listed[$m->getName()] = $m->returnsReference();
}
echo $listed['get'] ? "y" : "n";
echo $listed['plain'] ? "y" : "n";
"#,
    );

    assert_eq!(out, "ynynyn");
}

/// Verifies a property's `&get` hook reports `returnsReference()` like PHP (#1261, #1429).
///
/// Hook `ReflectionMethod` records carried a baked `false`; they now follow the hook declaration,
/// for a concrete `&get` body, through `getHooks()`, and for an abstract `&get` contract, while a
/// plain `get`, a `set`, and a virtual `get` still report `false`. Expected output measured on
/// PHP 8.5.10.
#[test]
fn test_property_hook_returns_reference_follows_get_by_ref() {
    let out = compile_and_run(
        r#"<?php
class HookedBox {
    public array $items = [] { &get { return $this->items; } }
    public int $count { get => count($this->items); }
    public string $name = "" { get => $this->name; set => $value; }
}
abstract class AbstractRefBox { abstract public array $items { &get; } }

echo (new ReflectionProperty('HookedBox', 'items'))->getHook(PropertyHookType::Get)->returnsReference() ? "y" : "n";
echo (new ReflectionProperty('HookedBox', 'count'))->getHook(PropertyHookType::Get)->returnsReference() ? "y" : "n";
echo (new ReflectionProperty('HookedBox', 'name'))->getHook(PropertyHookType::Get)->returnsReference() ? "y" : "n";
echo (new ReflectionProperty('HookedBox', 'name'))->getHook(PropertyHookType::Set)->returnsReference() ? "y" : "n";
foreach ((new ReflectionProperty('HookedBox', 'items'))->getHooks() as $hook) {
    echo $hook->returnsReference() ? "y" : "n";
}
echo (new ReflectionProperty('AbstractRefBox', 'items'))->getHook(PropertyHookType::Get)->returnsReference() ? "y" : "n";
"#,
    );

    assert_eq!(out, "ynnnyy");
}

/// Verifies property-hook attributes survive into hook ReflectionMethod metadata.
#[test]
fn test_property_hook_reflection_keeps_attributes() {
    let out = compile_and_run(
        r#"<?php
#[Attribute]
class Marker {}
#[Attribute]
class Setter {}
class Hooked {
    public int $value = 0 {
        #[Marker]
        get => $this->value;
        #[Setter]
        set => $value;
    }
}
$get = (new ReflectionProperty('Hooked', 'value'))->getHook(PropertyHookType::Get);
$set = (new ReflectionProperty('Hooked', 'value'))->getHook(PropertyHookType::Set);
foreach ($get->getAttributes() as $attribute) { echo $attribute->getName(), '|'; }
foreach ($set->getAttributes() as $attribute) { echo $attribute->getName(), '|'; }
"#,
    );

    assert_eq!(out, "Marker|Setter|");
}

/// Verifies a Reflection object codegen builds INSIDE another one can be stringified.
///
/// `ReflectionParameter::getDeclaringFunction()` hands back a `ReflectionFunction` that codegen
/// allocates while it builds the parameter; nothing in the program ever names the class. Its
/// methods were never lowered, its vtable held null, and every implicit `__toString` on it jumped
/// to address zero (#1229); `sprintf("%s")` read the class metadata instead and reported the
/// object as not convertible. The program deliberately never constructs a `ReflectionFunction`
/// nor calls a method on `$f`: either would pull the class in and hide the defect. It asserts
/// the type and class of each result, not the rendered text, which is PR #1120's subject.
#[test]
fn test_declaring_function_object_stringifies_without_naming_its_class() {
    let out = compile_and_run(
        r#"<?php
$p = new ReflectionParameter("strlen", "string");
$f = $p->getDeclaringFunction();
echo get_class($f), "|";
echo gettype((string) $f), "|";
echo gettype("" . $f), "|";
echo gettype("{$f}"), "|";
echo gettype(strval($f)), "|";
echo strlen($f) >= 0 ? "len" : "bad", "|";
echo gettype(sprintf("%s", $f));
"#,
    );

    assert_eq!(out, "ReflectionFunction|string|string|string|string|len|string");
}

/// Verifies the declaring METHOD object of a parameter can be stringified the same way.
///
/// The declaring function of a method's parameter is a `ReflectionMethod`, the second class the
/// same codegen slot can hold (#1229).
#[test]
fn test_declaring_method_object_stringifies_without_naming_its_class() {
    let out = compile_and_run(
        r#"<?php
class DeclaringMethodHost { public function run(int $a) {} }
$p = new ReflectionParameter(["DeclaringMethodHost", "run"], 0);
$f = $p->getDeclaringFunction();
echo get_class($f), "|", gettype((string) $f);
"#,
    );

    assert_eq!(out, "ReflectionMethod|string");
}

/// Verifies a parameter's declaring CLASS object can be stringified.
///
/// `ReflectionParameter::getDeclaringClass()` is typed `mixed` like the declaring function, and
/// codegen builds its `ReflectionClass` the same way (#1229).
#[test]
fn test_parameter_declaring_class_object_stringifies_without_naming_its_class() {
    let out = compile_and_run(
        r#"<?php
class DeclaringClassHost { public function run(int $a) {} }
$p = new ReflectionParameter(["DeclaringClassHost", "run"], 0);
$c = $p->getDeclaringClass();
echo get_class($c), "|", gettype((string) $c);
"#,
    );

    assert_eq!(out, "ReflectionClass|string");
}

/// Verifies an enum case's enum object can be stringified.
///
/// `ReflectionEnumUnitCase::getEnum()` returns a `ReflectionEnum` codegen builds from the case's
/// `__enum` slot, the last materializer of the #1229 family.
#[test]
fn test_enum_case_enum_object_stringifies_without_naming_its_class() {
    let out = compile_and_run(
        r#"<?php
enum MaterializedEnumHost { case A; }
$case = new ReflectionEnumUnitCase(MaterializedEnumHost::class, "A");
$e = $case->getEnum();
echo get_class($e), "|", gettype((string) $e);
"#,
    );

    assert_eq!(out, "ReflectionEnum|string");
}

/// Verifies the declaring function reached through `call_user_func()` can be stringified.
///
/// The call lowers to a callable descriptor invoke, not a `MethodCall`, so a rule that only
/// watched direct calls missed it and the #1229 crash survived on this route.
#[test]
fn test_declaring_function_through_call_user_func_stringifies() {
    let out = compile_and_run(
        r#"<?php
$p = new ReflectionParameter("strlen", "string");
$f = call_user_func([$p, "getDeclaringFunction"]);
echo get_class($f), "|", gettype((string) $f);
"#,
    );

    assert_eq!(out, "ReflectionFunction|string");
}

/// Verifies the declaring function reached through a first-class callable can be stringified.
///
/// A first-class callable keeps its target as `object::getdeclaringfunction`, so the getter's
/// name is only visible behind that qualifier (#1229).
#[test]
fn test_declaring_function_through_first_class_callable_stringifies() {
    let out = compile_and_run(
        r#"<?php
$p = new ReflectionParameter("strlen", "string");
$getter = $p->getDeclaringFunction(...);
$f = $getter();
echo get_class($f), "|", gettype((string) $f);
"#,
    );

    assert_eq!(out, "ReflectionFunction|string");
}

/// Verifies a getter name formed from literal fragments still lowers its companion object.
///
/// The complete getter does not appear in string data: the method name is assembled by runtime
/// concatenation, so reachability must combine literal fragments before giving up (#1252).
#[test]
fn test_declaring_function_through_concatenated_dynamic_method_name_stringifies() {
    let out = compile_and_run(
        r#"<?php
$p = new ReflectionParameter("strlen", "string");
$getter = "get" . "DeclaringFunction";
$f = $p->$getter();
echo get_class($f), "|", gettype((string) $f);
"#,
    );

    assert_eq!(out, "ReflectionFunction|string");
}

/// Verifies the legacy parameter class getter lowers its materialized result without naming it.
#[test]
fn test_reflection_parameter_class_getter_object_lowers_without_explicit_type_name() {
    let out = compile_and_run(
        r#"<?php
class GetterClassDependency {}
function getterClassSurface(GetterClassDependency $value): void {}
$parameter = new ReflectionParameter("getterClassSurface", "value");
$class = $parameter->getClass();
echo get_class($class), ":", gettype((string) $class);
"#,
    );

    assert_eq!(out, "ReflectionClass:string");
}

/// Verifies type objects returned by Reflection getters need no explicit type-name references.
///
/// These slots contain freshly materialized `ReflectionType` objects, but the PHP program never
/// names their concrete synthetic classes or narrows by `instanceof` (#1252).
#[test]
fn test_reflection_type_getter_objects_lower_without_explicit_type_names() {
    let out = compile_and_run(
        r#"<?php
interface GetterTypeA {}
interface GetterTypeB {}
class GetterTypeBoth implements GetterTypeA, GetterTypeB {}
function getterTypeSurface(int|string $value, GetterTypeA&GetterTypeB $both): int|string { return $value; }
class GetterTypeProperty { public int|string $value; }
$parameterUnion = (new ReflectionParameter("getterTypeSurface", "value"))->getType();
$parameterIntersection = (new ReflectionParameter("getterTypeSurface", "both"))->getType();
$returnType = (new ReflectionFunction("getterTypeSurface"))->getReturnType();
$settableType = (new ReflectionProperty(GetterTypeProperty::class, "value"))->getSettableType();
foreach ([$parameterUnion, $parameterIntersection, $returnType, $settableType] as $type) {
    echo get_class($type), ":", gettype((string) $type), "|";
}
"#,
    );

    assert_eq!(
        out,
        "ReflectionUnionType:string|ReflectionIntersectionType:string|ReflectionUnionType:string|ReflectionUnionType:string|"
    );
}

/// Verifies the declaring function reached through a method name held in a variable can be
/// stringified — the third route that is not a literal `MethodCall` (#1229).
#[test]
fn test_declaring_function_through_dynamic_method_name_stringifies() {
    let out = compile_and_run(
        r#"<?php
$p = new ReflectionParameter("strlen", "string");
$getter = "getDeclaringFunction";
$f = $p->$getter();
echo get_class($f), "|", gettype((string) $f);
"#,
    );

    assert_eq!(out, "ReflectionFunction|string");
}

/// By-reference Reflection targets replace their compile-time class/function/property/method
/// facts instead of retaining the stale pre-call target.
#[test]
fn test_reflection_byref_arguments_clear_stale_targets() {
    let out = compile_and_run(
        r#"<?php
function right(): string { return "right"; }
function other(): string { return "other"; }
function changeFunction(ReflectionFunction &$f): void { $f = new ReflectionFunction("other"); }
$fn = new ReflectionFunction("right");
changeFunction($fn);
echo $fn->invoke(), "|";

class FirstTarget { public string $first = "a"; public function firstMethod(): void {} }
class SecondTarget { public string $second = "b"; public function secondMethod(): void {} }
function changeClass(ReflectionClass &$c): void { $c = new ReflectionClass(SecondTarget::class); }
function changeProperty(ReflectionProperty &$p): void { $p = new ReflectionProperty(SecondTarget::class, "second"); }
function changeMethod(ReflectionMethod &$m): void { $m = new ReflectionMethod(SecondTarget::class, "secondMethod"); }
$class = new ReflectionClass(FirstTarget::class);
changeClass($class);
echo $class->getName(), "|";
$prop = new ReflectionProperty(FirstTarget::class, "first");
changeProperty($prop);
echo $prop->getName(), "|";
$method = new ReflectionMethod(FirstTarget::class, "firstMethod");
changeMethod($method);
echo $method->getName();
"#,
    );

    assert_eq!(out, "other|SecondTarget|second|secondMethod");
}

/// Variadic builtin reflected invocation with a missing required parameter reports the
/// "at least" bound instead of leaking an unbounded maximum sentinel.
#[test]
fn test_reflection_function_variadic_missing_required_reports_at_least() {
    let out = compile_and_run(
        r#"<?php
try { (new ReflectionFunction("printf"))->invokeArgs(["values" => 1]); } catch (ArgumentCountError $e) { echo $e->getMessage(), "\n"; }
"#,
    );

    assert_eq!(out, "printf() expects at least 1 argument, 1 given\n");
}

/// `invokeArgs()` over a runtime-tracked argument array must observe every later mutation
/// route: element replacement, nested writes, reference aliases, by-ref callees, foreach
/// rebinding, unset removal, and runtime-typed scalar parameter guards.
#[test]
fn test_reflection_invoke_args_runtime_array_tracks_mutations() {
    let out = compile_and_run(
        r#"<?php
function userfn($a) { return $a * 2; }
$ref = new ReflectionFunction("userfn");
$args = [21];
$args[0] = 5;
echo $ref->invokeArgs($args), "|";

$ref2 = new ReflectionFunction("strlen");
$args2 = [["abc"]];
$args2[0][0] = "abcd";
try { echo $ref2->invokeArgs($args2), "|"; } catch (Throwable $e) { echo get_class($e), ":", $e->getMessage(), "|"; }

$count = new ReflectionFunction("count");
$cargs = [["a" => 1, "b" => 2]];
$cargs[0]["a"] = 9;
echo $count->invokeArgs($cargs), "|";

$t2 = [["a" => 1, "b" => 2]];
$x =& $t2[0];
$x = ["z"];
echo $count->invokeArgs($t2), "|";

$ap = [["a" => 1, "b" => 2]];
$ap[0] = ["z"];
echo $count->invokeArgs($ap), "|";

function mut(&$x) { $x = ["z"]; }
$rf = [["a" => 1, "b" => 2]];
mut($rf[0]);
echo $count->invokeArgs($rf), "|";

$fe = [["a" => 1, "b" => 2]];
foreach ($fe as &$v) { $v = ["z"]; }
unset($v);
echo $count->invokeArgs($fe), "|";

$un = [["a" => 1, "b" => 2]];
unset($un[0]);
try { echo $count->invokeArgs($un), "|"; } catch (Throwable $e) { echo get_class($e), ":", $e->getMessage(), "|"; }

$f = $count->name;
echo $f(["a" => 1]), "|";
$h = $argc > 0 ? "strlen" : "count";
echo $h("abc"), "|";
$k = $argc > 0 ? "count" : "strlen";
echo $k(["a" => 1]), "|";
echo "\n";
"#,
    );

    assert_eq!(
        out,
        "10|TypeError:strlen(): Argument #1 ($string) must be of type string, array given|2|1|1|1|1|ArgumentCountError:count() expects exactly 1 argument, 0 given|1|3|1|\n"
    );
}

/// An unsupported reflection invocation form compiles to a clean runtime fatal instead of
/// leaving instructions after the EIR terminator.
#[test]
fn test_reflection_invoke_args_unsupported_form_fatals_cleanly() {
    let err = compile_and_run_expect_failure(
        r#"<?php
$args = [["abc"]];
$ref = new ReflectionFunction("strlen");
var_dump($ref->invokeArgs(...$args));
"#,
    );

    assert!(
        err.contains("unsupported ReflectionFunction::invokeArgs() target or argument forwarding"),
        "{err}"
    );
}
