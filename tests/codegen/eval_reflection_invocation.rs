//! Purpose:
//! End-to-end regressions for eval ReflectionFunction/ReflectionMethod invocation.
//!
//! Called from:
//! - `cargo test --test codegen_tests_eval eval_reflection_invocation` through Rust's test harness.
//!
//! Key details:
//! - Fixtures distinguish PHP's by-value `invoke()` forwarding from by-reference
//!   `invokeArgs([&$value])` forwarding for eval-declared and generated/AOT callables.

use crate::support::{compile_and_run, compile_and_run_capture, compile_and_run_with_heap_debug};

/// Verifies ReflectionFunction preserves PHP by-ref semantics for invoke and invokeArgs.
#[test]
fn test_eval_reflection_function_invoke_by_ref_matches_php_ref_semantics() {
    let out = compile_and_run_capture(
        r#"<?php
function eval_reflect_aot_invoke_ref_fn(int &$value): int {
    $value = $value + 7;
    return $value;
}

echo eval('function eval_reflect_invoke_ref_fn(int &$value): int {
    $value = $value + 3;
    return $value;
}

$evalRef = new ReflectionFunction("eval_reflect_invoke_ref_fn");
$direct = "1";
echo $evalRef->invoke($direct) . ":" . gettype($direct) . ":" . $direct . "|";

$argsValue = "2";
echo $evalRef->invokeArgs([&$argsValue]) . ":" . gettype($argsValue) . ":" . $argsValue . "|";

$aotRef = new ReflectionFunction("eval_reflect_aot_invoke_ref_fn");
$aotDirect = "3";
echo $aotRef->invoke($aotDirect) . ":" . gettype($aotDirect) . ":" . $aotDirect . "|";

$aotArgsValue = "4";
return $aotRef->invokeArgs([&$aotArgsValue]) . ":" . gettype($aotArgsValue) . ":" . $aotArgsValue;');
"#,
    );

    assert!(
        out.success,
        "program failed: stdout={:?} stderr={}",
        out.stdout, out.stderr
    );
    assert_eq!(out.stdout, "4:string:1|5:integer:5|10:string:3|11:integer:11");
    for warning in [
        "eval_reflect_invoke_ref_fn(): Argument #1 ($value) must be passed by reference, value given",
        "eval_reflect_aot_invoke_ref_fn(): Argument #1 ($value) must be passed by reference, value given",
    ] {
        assert!(
            out.stderr.contains(warning),
            "missing by-ref warning {warning:?}: {}",
            out.stderr
        );
    }
}

/// Verifies ReflectionMethod preserves PHP by-ref semantics for invoke and invokeArgs.
#[test]
fn test_eval_reflection_method_invoke_by_ref_matches_php_ref_semantics() {
    let out = compile_and_run_capture(
        r#"<?php
class EvalReflectAotInvokeRefMethodBox {
    public function bump(int &$value): int {
        $value = $value + 11;
        return $value;
    }

    public static function add(int &$value): int {
        $value = $value + 13;
        return $value;
    }
}

echo eval('class EvalReflectInvokeRefMethodBox {
    public function bump(int &$value): int {
        $value = $value + 5;
        return $value;
    }

    public static function add(int &$value): int {
        $value = $value + 9;
        return $value;
    }
}

$evalBox = new EvalReflectInvokeRefMethodBox();
$evalMethod = new ReflectionMethod("EvalReflectInvokeRefMethodBox", "bump");
$evalDirect = "1";
echo $evalMethod->invoke($evalBox, $evalDirect) . ":" . gettype($evalDirect) . ":" . $evalDirect . "|";

$evalArgsValue = "2";
echo $evalMethod->invokeArgs($evalBox, [&$evalArgsValue]) . ":" . gettype($evalArgsValue) . ":" . $evalArgsValue . "|";

$evalStatic = new ReflectionMethod("EvalReflectInvokeRefMethodBox", "add");
$evalStaticDirect = "3";
echo $evalStatic->invoke(null, $evalStaticDirect) . ":" . gettype($evalStaticDirect) . ":" . $evalStaticDirect . "|";

$evalStaticArgsValue = "4";
echo $evalStatic->invokeArgs(null, [&$evalStaticArgsValue]) . ":" . gettype($evalStaticArgsValue) . ":" . $evalStaticArgsValue . "|";

$aotBox = new EvalReflectAotInvokeRefMethodBox();
$aotMethod = new ReflectionMethod("EvalReflectAotInvokeRefMethodBox", "bump");
$aotDirect = "5";
echo $aotMethod->invoke($aotBox, $aotDirect) . ":" . gettype($aotDirect) . ":" . $aotDirect . "|";

$aotArgsValue = "6";
echo $aotMethod->invokeArgs($aotBox, [&$aotArgsValue]) . ":" . gettype($aotArgsValue) . ":" . $aotArgsValue . "|";

$aotStatic = new ReflectionMethod("EvalReflectAotInvokeRefMethodBox", "add");
$aotStaticDirect = "7";
echo $aotStatic->invoke(null, $aotStaticDirect) . ":" . gettype($aotStaticDirect) . ":" . $aotStaticDirect . "|";

$aotStaticArgsValue = "8";
return $aotStatic->invokeArgs(null, [&$aotStaticArgsValue]) . ":" . gettype($aotStaticArgsValue) . ":" . $aotStaticArgsValue;');
"#,
    );

    assert!(
        out.success,
        "program failed: stdout={:?} stderr={}",
        out.stdout, out.stderr
    );
    assert_eq!(
        out.stdout,
        "6:string:1|7:integer:7|12:string:3|13:integer:13|16:string:5|17:integer:17|20:string:7|21:integer:21"
    );
    for warning in [
        "EvalReflectInvokeRefMethodBox::bump(): Argument #1 ($value) must be passed by reference, value given",
        "EvalReflectInvokeRefMethodBox::add(): Argument #1 ($value) must be passed by reference, value given",
        "EvalReflectAotInvokeRefMethodBox::bump(): Argument #1 ($value) must be passed by reference, value given",
        "EvalReflectAotInvokeRefMethodBox::add(): Argument #1 ($value) must be passed by reference, value given",
    ] {
        assert!(
            out.stderr.contains(warning),
            "missing by-ref warning {warning:?}: {}",
            out.stderr
        );
    }
}

/// AOT reflection over a class, a sorted loop-built local, and eval reflection over the same class
/// terminate together (issue #1031's linux shape).
///
/// `$names` is appended in a loop and then sorted at the top level of a program that also calls
/// `eval()`, so its frame slot is boxed Mixed and `sort()`'s receiver is an unboxed load that
/// lowering releases after the call. The store-back used to MOVE that load's owner into the new
/// box after `prepare_consuming_storeback` had dropped the previous one, which freed the sorted
/// array under the box the slot kept; the eval's end-of-execution escape walk then iterated the
/// reused block as an array with a garbage length until the heap ran out. The receiver store now
/// retains (`FunctionContext::store_receiver_value_to_local`). Every ingredient is load-bearing:
/// the class hierarchy, the AOT `getMethods()` loop leaving `$method` alive, the `sort()`, and all
/// three reflection uses inside one `eval()`. Names go through `strtolower()` because reflection
/// casing is tracked separately (#571).
#[test]
fn test_eval_reflection_after_aot_get_methods_and_sorted_local_terminates() {
    let out = compile_and_run(
        r#"<?php
interface CasingContract { public function RunIt(int $Times): void; }
trait CasingHelper      { public function HelpMe(): void {} }
class CasingBase        { public function BaseThing(): void {} }
class CasingBox extends CasingBase implements CasingContract {
    use CasingHelper;
    public function Match(): void {}
    public static function StaticOne(): void {}
    public function RunIt(int $Times): void {}
}
$names = [];
foreach ((new ReflectionClass(CasingBox::class))->getMethods() as $method) {
    $names[] = strtolower($method->getName());
}
sort($names);
echo implode(",", $names), "|";
eval('echo strtolower((new ReflectionMethod("CasingBox", "mAtCh"))->getName()), "|";
      $c = new ReflectionClass("CasingBox");
      echo strtolower($c->getMethod("match")->getName()), "|";
      $n = []; foreach ($c->getMethods() as $m) { $n[] = strtolower($m->getName()); } sort($n);
      echo implode(",", $n), "|";
      $g = array_map("strtolower", get_class_methods("CasingBox")); sort($g);
      echo implode(",", $g), "|";');
echo "done";
"#,
    );
    assert_eq!(
        out,
        "basething,helpme,match,runit,staticone|match|match|basething,helpme,match,runit,staticone|basething,helpme,match,runit,staticone|done"
    );
}

/// An eval-created ReflectionParameter returned to AOT code retains PHP's public name property.
#[test]
fn test_eval_constructed_reflection_parameter_exposes_public_name_to_aot() {
    let out = compile_and_run(r#"<?php
$parameter = eval('function eval_param_target(string $argument) {} $parameter = new ReflectionParameter("eval_param_target", "argument"); return $parameter;');
echo $parameter->getName(), "|", $parameter->name, "|", serialize((array) $parameter);
unset($parameter);
"#);
    assert_eq!(out, r#"argument|argument|a:1:{s:4:"name";s:8:"argument";}"#);
}

/// Verifies a ReflectionParameter built where a freed ReflectionFunction lived answers with its
/// own name. The interpreter's reflector registry is keyed by object address and outlives the
/// reflector; only registered reflector kinds dropped foreign entries, so a parameter (no
/// registry kind of its own) inherited the dead function's name. Symfony's argument resolver
/// read a closure's name as a controller argument's name.
#[test]
fn test_eval_reflection_parameter_ignores_freed_function_registration() {
    let out = compile_and_run(
        r#"<?php
function eval_param_reuse_target(string $template, ?int $maxAge = null) {}
eval('
$seen = [];
for ($i = 0; $i < 20; $i++) {
    $c = function ($x) {};
    $rf = new ReflectionFunction($c);
    $rf->getName();
    unset($rf, $c);
    $rm = new ReflectionFunction("eval_param_reuse_target");
    $names = [];
    foreach ($rm->getParameters() as $p) { $names[] = $p->getName(); }
    $seen[implode(",", $names)] = true;
}
echo implode("|", array_keys($seen));
');
"#,
    );
    assert_eq!(out, "template,maxAge");
}

/// Verifies a `ReflectionFunction` built through the eval bridge over a compiled closure bound to
/// `$this` gives its reference on the receiver back when the reflector dies.
///
/// The bridge boxed the closure's `$this` for the reflector's registered target and the registry
/// kept that reference: a compiled free never reaches it, so the receiver outlived `unset()` and
/// its destructor never ran. The reflector now owns the box as a runtime edge released with it.
/// `reflect_it()` owns the eval context, so the reflector is built by the bridge, while `outer()`
/// has none and drops the receiver as php does. Expected output is `php -n` 8.5's.
#[test]
fn test_eval_reflection_function_releases_a_bound_closure_receiver() {
    let output = compile_and_run_with_heap_debug(
        r##"<?php
class ReflectedReceiver {
    public function __construct(public string $name) {}
    public function __destruct() { echo "destruct {$this->name}\n"; }
    public function make(): Closure { return function (string $suffix = "!") { return $this->name . $suffix; }; }
}
function reflect_it(string $code, Closure $c): string {
    eval($code);
    $rf = new ReflectionFunction($c);
    $again = $rf->getClosure();
    return $rf->invoke("?") . " " . $rf->invokeArgs(["#"]) . " " . $again("~") . " " . $rf->getNumberOfParameters();
}
function outer(string $code): void {
    $r = new ReflectedReceiver("r");
    $c = $r->make();
    echo reflect_it($code, $c), "\n";
    unset($c);
    echo "before unset\n";
    unset($r);
    echo "after unset\n";
}
outer($argc > 0 ? "" : "echo 1;");
echo "end\n";
"##,
    );
    assert!(output.success, "stdout: {}\nstderr: {}", output.stdout, output.stderr);
    assert_eq!(output.stdout, "r? r# r~ 1\nbefore unset\ndestruct r\nafter unset\nend\n");
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}
