//! Purpose:
//! End-to-end regressions for closure literals executed inside runtime eval.
//!
//! Called from:
//! - `cargo test --test codegen_tests_eval eval_closure` through Rust's test harness.
//!
//! Key details:
//! - Fixtures compile PHP to native code, enter the eval bridge, and execute
//!   closure callable paths through elephc-magician.

use crate::support::{compile_and_run, compile_and_run_capture, compile_and_run_with_heap_debug};

/// Verifies eval closure literals dispatch through direct calls and call_user_func_array.
#[test]
fn test_eval_closure_literal_dispatches_direct_and_call_user_func_array() {
    let out = compile_and_run(
        r#"<?php
eval('$fn = function($left, $right = 2) { return $left + $right; };
echo $fn(3); echo ":";
echo call_user_func_array($fn, ["right" => 6, "left" => 5]);');
"#,
    );

    assert_eq!(out, "5:11");
}

/// Verifies eval closure literals are exposed as PHP `Closure` objects.
#[test]
fn test_eval_closure_literal_is_php_closure_object() {
    let out = compile_and_run(
        r#"<?php
eval('$fn = function() { return "ok"; };
echo is_object($fn) ? "O" : "o"; echo ":";
echo get_class($fn); echo ":";
echo $fn instanceof Closure ? "I" : "i"; echo ":";
echo class_exists("Closure") ? "K" : "k"; echo ":";
echo is_callable($fn) ? "C" : "c"; echo ":";
echo call_user_func($fn);');
"#,
    );

    assert_eq!(out, "O:Closure:I:K:C:ok");
}

/// Verifies eval closure by-value captures snapshot the defining value for each call.
#[test]
fn test_eval_closure_by_value_capture_uses_snapshot() {
    let out = compile_and_run(
        r#"<?php
eval('$x = 1;
$fn = function($add) use ($x) { $x += $add; return $x; };
$x = 9;
echo $fn(1); echo ":";
echo $fn(2); echo ":";
echo $x;');
"#,
    );

    assert_eq!(out, "2:3:9");
}

/// Verifies eval closure by-reference captures write back to the defining scope.
#[test]
fn test_eval_closure_by_ref_capture_writes_back() {
    let out = compile_and_run(
        r#"<?php
eval('$x = 1;
$fn = function() use (&$x) { $x += 4; };
$fn();
echo $x;');
"#,
    );

    assert_eq!(out, "5");
}

/// Verifies eval closure literals are visible through ReflectionFunction metadata and invocation.
#[test]
fn test_eval_closure_reflection_function_metadata_and_invoke() {
    let out = compile_and_run(
        r#"<?php
eval('$seed = 4;
$fn = function($delta = 1) use ($seed) { return $seed + $delta; };
$ref = new ReflectionFunction($fn);
$staticFn = static function() {};
$staticRef = new ReflectionFunction($staticFn);
echo $ref->isClosure() ? "C" : "c"; echo ":";
echo $ref->isAnonymous() ? "A" : "a"; echo ":";
echo $ref->isStatic() ? "S" : "s"; echo ":";
echo $staticRef->isClosure() ? "C" : "c"; echo ":";
echo $staticRef->isStatic() ? "S" : "s"; echo ":";
$vars = $ref->getClosureUsedVariables();
echo count($vars); echo ":";
echo $vars["seed"]; echo ":";
echo $ref->invoke(3); echo ":";
echo $ref->invokeArgs(["delta" => 5]);');
"#,
    );

    assert_eq!(out, "C:A:s:C:S:1:4:7:9");
}

/// Verifies eval `Closure::call()` binds `$this` and passes later args by value.
#[test]
fn test_eval_closure_call_binds_this_and_uses_by_value_args() {
    let out = compile_and_run(
        r#"<?php
eval('class EvalClosureCallBox {
    public int $base = 10;
}
$box = new EvalClosureCallBox();
$fn = function(int &$value, int $delta): int {
    $value = $value + $this->base + $delta;
    return $value;
};
$seed = "2";
echo $fn->call($box, $seed, 3);
echo ":";
echo gettype($seed);
echo ":";
echo $seed;');
"#,
    );

    assert_eq!(out, "15:string:2");
}

/// Verifies eval `call_user_func()` invokes closures with by-value argument semantics.
#[test]
fn test_eval_closure_call_user_func_uses_by_value_args() {
    let out = compile_and_run(
        r#"<?php
eval('class EvalClosureCallUserFuncBox {
    public int $base = 10;
}

$fn = function(int &$value, int $delta): int {
    $value = $value + $delta;
    return $value;
};
$first = "2";
echo call_user_func($fn, $first, 3);
echo ":" . gettype($first) . ":" . $first . "|";

$box = new EvalClosureCallUserFuncBox();
$method = function(int &$value, int $delta): int {
    $value = $value + $this->base + $delta;
    return $value;
};
$bound = $method->bindTo($box);
$second = "4";
echo call_user_func($bound, $second, 5);
echo ":" . gettype($second) . ":" . $second;');
"#,
    );

    assert_eq!(out, "5:string:2|19:string:4");
}

/// Verifies eval `call_user_func_array()` degrades non-reference closure args by value.
#[test]
fn test_eval_closure_call_user_func_array_degrades_non_ref_args() {
    let out = compile_and_run(
        r#"<?php
eval('class EvalClosureCallUserFuncArrayBox {
    public int $base = 10;
}

$fn = function(int &$value, int $delta): int {
    $value = $value + $delta;
    return $value;
};
$first = "2";
$firstArgs = [$first, 3];
echo call_user_func_array($fn, $firstArgs);
echo ":" . gettype($first) . ":" . $first;
echo ":" . gettype($firstArgs[0]) . ":" . $firstArgs[0] . "|";

$second = "4";
$secondArgs = [&$second, 5];
echo call_user_func_array($fn, $secondArgs);
echo ":" . gettype($second) . ":" . $second;
echo ":" . gettype($secondArgs[0]) . ":" . $secondArgs[0] . "|";

$box = new EvalClosureCallUserFuncArrayBox();
$method = function(int &$value, int $delta): int {
    $value = $value + $this->base + $delta;
    return $value;
};
$bound = $method->bindTo($box);
$third = "6";
$thirdArgs = [$third, 7];
echo call_user_func_array($bound, $thirdArgs);
echo ":" . gettype($third) . ":" . $third;
echo ":" . gettype($thirdArgs[0]) . ":" . $thirdArgs[0] . "|";

$fourth = "8";
$fourthArgs = [&$fourth, 9];
echo call_user_func_array($bound, $fourthArgs);
echo ":" . gettype($fourth) . ":" . $fourth;
echo ":" . gettype($fourthArgs[0]) . ":" . $fourthArgs[0];');
"#,
    );

    assert_eq!(
        out,
        "5:string:2:string:2|9:integer:9:integer:9|23:string:6:string:6|27:integer:27:integer:27"
    );
}

/// Verifies eval `Closure::bind()` and `bindTo()` persist `$this` across later calls.
#[test]
fn test_eval_closure_bind_persists_this_and_by_ref_args() {
    let out = compile_and_run(
        r#"<?php
eval('class EvalClosureBindBox {
    public int $base = 10;
}
$box = new EvalClosureBindBox();
$fn = function(int &$value, int $delta): int {
    $value = $value + $this->base + $delta;
    return $value;
};

$bound = $fn->bindTo($box);
$seed = "2";
echo is_object($bound) ? "O:" : "o:";
echo $bound($seed, 3) . ":" . gettype($seed) . ":" . $seed . "|";

$other = "4";
echo call_user_func_array($bound, [&$other, 5]) . ":" . gettype($other) . ":" . $other . "|";

$staticBound = Closure::bind($fn, $box);
$third = "6";
echo $staticBound($third, 7) . ":" . gettype($third) . ":" . $third . "|";

$static = static function() { return "bad"; };
echo is_null($static->bindTo($box)) ? "N" : "n";');
"#,
    );

    assert_eq!(out, "O:15:integer:15|19:integer:19|23:integer:23|N");
}

/// Verifies eval `Closure::bind()` and `bindTo()` honor explicit private-access scope.
#[test]
fn test_eval_closure_bind_honors_explicit_scope_and_by_ref_args() {
    let out = compile_and_run(
        r#"<?php
eval('class EvalClosureScopeBase {
    private int $secret = 40;
}

class EvalClosureScopeChild extends EvalClosureScopeBase {}

class EvalClosureScopeFactory {
    public function make() {
        return function(int &$value, int $delta): string {
            $value += $this->secret + $delta;
            return $value . ":" . get_called_class();
        };
    }
}

$fn = (new EvalClosureScopeFactory())->make();
$child = new EvalClosureScopeChild();

$bound = $fn->bindTo($child, "EvalClosureScopeBase");
$first = "1";
echo $bound($first, 1) . ":" . gettype($first) . ":" . $first . "|";

$staticBound = Closure::bind($fn, $child, "EvalClosureScopeBase");
$second = "2";
echo call_user_func_array($staticBound, [&$second, 2]) . ":" . gettype($second) . ":" . $second;');
"#,
    );

    assert_eq!(
        out,
        "42:EvalClosureScopeChild:integer:42|44:EvalClosureScopeChild:integer:44"
    );
}

/// Verifies eval Closure binding to `null` preserves explicit class scope and by-ref args.
#[test]
fn test_eval_closure_bind_null_receiver_preserves_explicit_scope_and_by_ref_args() {
    let out = compile_and_run(
        r#"<?php
eval('class EvalClosureNullScopeBox {
    private static int $secret = 40;
}

$fn = function(int &$value, int $delta): int {
    $value += self::$secret + $delta;
    return $value;
};

$bound = Closure::bind($fn, null, "EvalClosureNullScopeBox");
$first = "1";
echo $bound($first, 2) . ":" . gettype($first) . ":" . $first . "|";

$boundTo = $fn->bindTo(null, "EvalClosureNullScopeBox");
$second = "3";
echo call_user_func_array($boundTo, [&$second, 4]) . ":" . gettype($second) . ":" . $second;');
"#,
    );

    assert_eq!(out, "43:integer:43|47:integer:47");
}

/// Verifies eval Closure `__invoke` works as an array callable and preserves by-ref args.
#[test]
fn test_eval_closure_invoke_array_callable_preserves_by_ref_args() {
    let out = compile_and_run_capture(
        r#"<?php
eval('$fn = function(int &$value, int $delta): int {
    $value += $delta;
    return $value;
};
$callback = [$fn, "__invoke"];
echo is_callable($callback) ? "C:" : "c:";

$first = "2";
echo $callback($first, 3) . ":" . gettype($first) . ":" . $first . "|";

$second = "4";
echo call_user_func_array($callback, [&$second, 5]) . ":" . gettype($second) . ":" . $second . "|";

$fromCallable = Closure::fromCallable($callback);
$third = "6";
echo $fromCallable($third, 7) . ":" . gettype($third) . ":" . $third . "|";

$fourth = "8";
echo $fn->__invoke($fourth, 9) . ":" . gettype($fourth) . ":" . $fourth;');
"#,
    );

    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(
        out.stdout,
        "C:5:integer:5|9:integer:9|13:integer:13|17:integer:17"
    );
}

/// A closure compiled outside `eval()` is a `Closure` object inside it: it has a handle, can be
/// invoked, and can be rebound through `call()`, `bind()` and `bindTo()`.
#[test]
fn test_eval_compiled_closure_behaves_as_closure_object() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class A { public $q = "public"; }
$f = function ($s = "") { return (isset($this->q) ? $this->q : "none") . $s; };
$n = 2;
$u = function () use ($n) { return $n; };
eval('echo gettype($f), " ", $f instanceof Closure ? 1 : 0, is_object($f) ? 1 : 0, is_callable($f) ? 1 : 0, "\n";');
eval('echo spl_object_id($f) > 0 ? "handle" : "none", " ", strlen(spl_object_hash($f)), "\n";');
eval('$g = Closure::bind($f, new A(), A::class); echo $g(), " ", $f(), "\n";');
eval('$g = $f->bindTo(new A()); echo $g(), "\n";');
eval('echo $f->__invoke("!"), $f->call(new A(), "?"), call_user_func([$f, "__invoke"], "."), "\n";');
eval('echo $u->call(new A()), " "; $h = $u->bindTo(new A()); echo $h(), "\n";');
"#,
    );
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(
        out.stdout,
        "object 111\nhandle 32\npublic none\npublic\nnone!public?none.\n2 2\n",
        "stderr: {}",
        out.stderr
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A closure that reads `$this` without ever being bound can be invoked through any callable
/// route: its receiver slot holds PHP null.
#[test]
fn test_unbound_this_closure_dynamic_invocation() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class A { public $q = "public"; }
$f = function () { return isset($this->q) ? $this->q : "none"; };
$list = [$f];
$g = $list[$argc - 1];
echo $g(), " ", call_user_func($g), " ", call_user_func_array($g, []), "\n";
echo $g->call(new A()), "\n";
"#,
    );
    assert!(out.success, "stdout={:?}\nstderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "none none none\npublic\n", "stderr: {}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}
