//! Purpose:
//! Verifies that `$object->method(...)` binds the method of the receiver's runtime class.
//!
//! Called from:
//! - `cargo test --test codegen_tests_oop` through the object-oriented callables suite.
//!
//! Key details:
//! - Every expected output is PHP's own output for the same fixture.
//! - Receivers are typed as a parent class, abstract class or interface, so the static class
//!   never names the selected override; private methods follow the calling scope instead.
//! - The assembly test covers the selection sequence on all five supported targets.

use super::*;

/// The fixtures shared by the default, unoptimized and heap-debug runs.
fn selection_cases() -> Vec<BundleCase<'static>> {
    vec![
        BundleCase {
            name: "identical_parameters",
            source: r#"<?php
class SelSameA { function m(string $x) { return "A" . $x; } }
class SelSameB extends SelSameA { function m(string $x) { return "B" . $x; } }
class SelSameC extends SelSameB {}
function selSameLocal(SelSameA $o) { $c = $o->m(...); return $c("1"); }
function selSameImmediate(SelSameA $o) { return ($o->m(...))("2"); }
function selSameLoop(SelSameA $o) { $c = $o->m(...); $s = ""; foreach ([3, 4] as $i) { $s .= $c("$i"); } return $s; }
foreach ([new SelSameA, new SelSameB, new SelSameC] as $o) {
    echo selSameLocal($o), selSameImmediate($o), selSameLoop($o), "|";
}
"#,
            expected: "A1A2A3A4|B1B2B3B4|B1B2B3B4|",
        },
        BundleCase {
            name: "wider_and_appended_parameters",
            source: r#"<?php
class SelWideA { function m(int $x): string { return "A" . $x; } }
class SelWideB extends SelWideA { function m(int|string $x, string $s = "d"): string { return "B" . $x . $s; } }
class SelWideC extends SelWideB {}
class SelWideD extends SelWideC { function m(mixed $x, string $s = "z", int $k = 4): string { return "D" . $x . $s . $k; } }
function selWide(SelWideA $o) { $c = $o->m(...); return $c(1) . ($o->m(...))(x: 2); }
function selWideMake(SelWideA $o): callable { return $o->m(...); }
function selWideCall(callable $c) { return $c("s", "t") . $c(...[5, "u"]) . $c(6, s: "v"); }
echo selWide(new SelWideA), selWide(new SelWideB), selWide(new SelWideC), selWide(new SelWideD), "|";
echo selWideCall(selWideMake(new SelWideB)), selWideCall(selWideMake(new SelWideD));
"#,
            expected: "A1A2B1dB2dB1dB2dD1z4D2z4|BstB5uB6vDst4D5u4D6v4",
        },
        BundleCase {
            name: "override_defaults_and_names",
            source: r#"<?php
class SelNameA { function m(int $a, int $b = 2) { return "A$a-$b "; } }
class SelNameB extends SelNameA { function m(int $a, int $b = 5, int $c = 9) { return "B$a-$b-$c "; } }
function selName(SelNameA $o) { $c = $o->m(...); return $c(1) . $c(b: 7, a: 3) . $c(...[4, 5]); }
echo selName(new SelNameA), selName(new SelNameB);
"#,
            expected: "A1-2 A3-7 A4-5 B1-5-9 B3-7-9 B4-5-9 ",
        },
        BundleCase {
            name: "private_methods_follow_the_calling_scope",
            source: r#"<?php
class SelPrivA {
    private function p(int $x) { return "Ap$x"; }
    function own() { $c = $this->p(...); return $c(1); }
    function same(SelPrivA $o) { $c = $o->p(...); return $c(2); }
    function narrower(SelPrivB $o) { $c = $o->p(...); return $c(3); }
}
class SelPrivB extends SelPrivA { public function p(int $x) { return "Bp$x"; } }
class SelPrivC extends SelPrivB { public function p(int $x) { return "Cp$x"; } }
class SelPrivD extends SelPrivA { private function p(int $x) { return "Dp$x"; } }
foreach ([new SelPrivA, new SelPrivB, new SelPrivC, new SelPrivD] as $o) { echo $o->own(), $o->same($o), " "; }
echo (new SelPrivA)->narrower(new SelPrivB), (new SelPrivA)->narrower(new SelPrivC), "|";
function selPrivOutside(SelPrivB $b) { $c = $b->p(...); return $c(4); }
echo selPrivOutside(new SelPrivB), selPrivOutside(new SelPrivC);
"#,
            expected: "Ap1Ap2 Ap1Ap2 Ap1Ap2 Ap1Ap2 Ap3Ap3|Bp4Cp4",
        },
        BundleCase {
            name: "interface_and_abstract_receivers",
            source: r#"<?php
interface SelIface { function m(string $x): string; }
abstract class SelAbs implements SelIface {
    abstract function m(string $x): string;
    abstract protected function n(int $n): int;
    function viaThis(string $x): string { $c = $this->m(...); return $c($x) . implode(",", array_map($this->n(...), [2, 3])); }
}
class SelAbsA extends SelAbs { function m(string $x): string { return "A$x"; } protected function n(int $n): int { return $n * 2; } }
class SelAbsB extends SelAbsA { function m(string $x, string $y = "!"): string { return "B$x$y"; } protected function n(int $n): int { return $n * $n; } }
class SelOther implements SelIface { function m(?string $x): string { return "Z$x"; } }
function selIface(SelIface $o) { $c = $o->m(...); return $c("1"); }
function selAbs(SelAbs $o) { $c = $o->m(...); return $c("2"); }
echo selIface(new SelAbsA), selIface(new SelAbsB), selIface(new SelOther), "|";
echo selAbs(new SelAbsA), selAbs(new SelAbsB), "|", (new SelAbsA)->viaThis("3"), (new SelAbsB)->viaThis("4");
"#,
            expected: "A1B1!Z1|A2B2!|A34,6B4!4,9",
        },
        BundleCase {
            name: "callback_consumers",
            source: r#"<?php
class SelCbA {
    function m(int $x): int { return $x + 1; }
    function cmp(int $a, int $b): int { return $a <=> $b; }
    function w(int $v): void { echo "a$v "; }
    function red(int $c, int $i): int { return $c + $i; }
    function keep(int $x): bool { return $x > 1; }
}
class SelCbB extends SelCbA {
    function m(int $x, int $k = 100): int { return $x + $k; }
    function cmp(int $a, int $b): int { return $b <=> $a; }
    function w(int $v, $k = null): void { echo "b$v-$k "; }
    function red(int $c, int $i): int { return $c + 2 * $i; }
    function keep(int $x): bool { return $x < 2; }
}
function selCb(SelCbA $o) {
    echo implode(",", array_map($o->m(...), [1, 2])), "|", call_user_func($o->m(...), 5), "|";
    echo call_user_func_array($o->m(...), [6]), "|";
    $c = $o->m(...); echo implode(",", array_map($c, [1, 2])), "|", call_user_func($c, 3), "|";
    $a = [2, 3, 1]; usort($a, $o->cmp(...)); echo implode(",", $a), "|";
    $k = $o->cmp(...); $a = [2, 3, 1]; usort($a, $k); echo implode(",", $a), "|";
    $a = [5, 6]; array_walk($a, $o->w(...)); echo "|";
    echo array_reduce([1, 2, 3], $o->red(...), 0), "|", implode(",", array_filter([1, 2, 3], $o->keep(...))), "\n";
}
selCb(new SelCbA); selCb(new SelCbB);
"#,
            expected: "2,3|6|7|2,3|4|1,2,3|1,2,3|a5 a6 |6|2,3\n101,102|105|106|101,102|103|3,2,1|3,2,1|b5-0 b6-1 |12|1\n",
        },
        BundleCase {
            name: "reference_parameters",
            source: r#"<?php
class SelRefA {
    function m(int &$x): void { $x += 1; }
    function s(array &$a): void { $a[] = 1; }
}
class SelRefB extends SelRefA {
    function m(int &$x): void { $x += 10; }
    function s(array &$a, int $extra = 7): void { $a[] = $extra; }
}
function selRef(SelRefA $o) {
    $v = 1; $c = $o->m(...); $c($v); $c($v);
    $a = [0]; $d = $o->s(...); $o = new SelRefA; $d($a);
    return $v . ":" . implode(",", $a) . "|";
}
echo selRef(new SelRefA), selRef(new SelRefB);
"#,
            expected: "3:0,1|21:0,7|",
        },
        BundleCase {
            name: "variadic_overrides",
            source: r#"<?php
class SelVarA { function m(int $x, int ...$r) { return "A$x" . json_encode($r); } }
class SelVarB extends SelVarA { function m(int $x, int ...$r) { return "B$x" . json_encode($r); } }
class SelVarC extends SelVarB { function m(int $x, int ...$r) { return "C$x" . count($r) . json_encode($r); } }
function selVar(SelVarA $o) { $c = $o->m(...); return $c(1, 2, 3) . $c(1, z: 5) . $c(...[4, 5, 6]) . $c(9) . "|"; }
echo selVar(new SelVarA), selVar(new SelVarB), selVar(new SelVarC);
"#,
            expected: "A1[2,3]A1{\"z\":5}A4[5,6]A9[]|B1[2,3]B1{\"z\":5}B4[5,6]B9[]|C12[2,3]C11{\"z\":5}C42[5,6]C90[]|",
        },
        BundleCase {
            name: "selected_method_checks_its_own_parameters",
            source: r#"<?php
class SelErrA { function m(int $x) { return "A$x"; } }
class SelErrB extends SelErrA { function m(int|string $x) { return "B$x"; } }
class SelErrC extends SelErrA { function m(int $x) { return "C$x"; } }
function selErr(SelErrA $o, $v) {
    $c = $o->m(...);
    try { return $c($v) . "|"; } catch (TypeError $e) { return explode(", called", $e->getMessage())[0] . "|"; }
}
foreach ([new SelErrA, new SelErrB, new SelErrC] as $o) { echo selErr($o, "abc"), selErr($o, 7); }
"#,
            expected: "SelErrA::m(): Argument #1 ($x) must be of type int, string given|A7|Babc|B7|SelErrC::m(): Argument #1 ($x) must be of type int, string given|C7|",
        },
        BundleCase {
            name: "capture_outlives_rebinding",
            source: r#"<?php
class SelBindA { function m(string $x) { return "A$x"; } function __invoke(string $x) { return "I$x"; } }
class SelBindB extends SelBindA { function m(string $x) { return "B$x"; } function __invoke(string $x) { return "J$x"; } }
function selBind(SelBindA $o) {
    $c = $o->m(...); $i = $o->__invoke(...); $o = new SelBindA;
    $arrow = fn($x) => $c($x);
    $closure = function ($x) use ($c) { return $c($x); };
    return $c("1") . $arrow("2") . $closure("3") . $i("4") . "|";
}
function selYield(SelBindA $o) { $c = $o->m(...); yield $c("5"); yield $c("6"); }
echo selBind(new SelBindA), selBind(new SelBindB);
foreach (selYield(new SelBindB) as $v) { echo $v; }
"#,
            expected: "A1A2A3I4|B1B2B3J4|B5B6",
        },
        BundleCase {
            name: "fiber_entry",
            source: r#"<?php
class SelFibA { function run(int $x): int { $y = Fiber::suspend($x); return $y; } }
class SelFibB extends SelFibA { function run(int $x, int $k = 5): int { $y = Fiber::suspend($x * 10 + $k); return $y * 2; } }
function selFib(SelFibA $o) { $f = new Fiber($o->run(...)); echo $f->start(3), ","; $f->resume(4); echo $f->getReturn(), "|"; }
selFib(new SelFibA); selFib(new SelFibB);
"#,
            expected: "3,4|35,8|",
        },
    ]
}

/// The captured receiver's class selects the override, its parameters and its defaults.
#[test]
fn test_callable_method_selection_bundle() {
    assert_bundle(&selection_cases());
}

/// Selection does not depend on the EIR optimization passes.
#[test]
fn test_callable_method_selection_without_ir_opt_bundle() {
    without_ir_opt(|| assert_bundle(&selection_cases()));
}

/// Descriptors selected at run time retain and release their receivers without leaks.
#[test]
fn test_callable_method_selection_heap_debug_bundle() {
    assert_bundle_with(&selection_cases(), |source| {
        let out = compile_and_run_with_heap_debug(source);
        assert!(out.success, "stdout: {}\nstderr: {}", out.stdout, out.stderr);
        assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
        out.stdout
    });
}

/// A stored callable keeps the overriding receiver alive exactly as long as itself.
#[test]
fn test_callable_method_selection_receiver_lifetime_heap_debug() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class LifeA {
    function __construct(protected string $n) {}
    function m(string $x) { return "A{$this->n}$x"; }
    function __destruct() { echo "~{$this->n} "; }
}
class LifeB extends LifeA { function m(string $x) { return "B{$this->n}$x"; } }
class LifeHolder {
    public Closure $c;
    function __construct(LifeA $o) { $this->c = $o->m(...); }
}
function lifeMake(LifeA $o): Closure { $c = $o->m(...); return $c; }
function lifeRun() {
    $list = [lifeMake(new LifeA("a")), lifeMake(new LifeB("b"))];
    foreach ($list as $c) { echo $c("1"), " "; }
    unset($c);
    $list = [];
    echo "end ";
}
lifeRun();
$h = new LifeHolder(new LifeB("h"));
echo ($h->c)("2");
$h = null;
function lifeThrow(LifeA $o) { $c = $o->m(...); throw new Exception($c("3")); }
try { lifeThrow(new LifeB("t")); } catch (Exception $e) { echo $e->getMessage(); }
unset($e);
echo "done";
"#,
    );
    assert!(out.success, "stdout: {}\nstderr: {}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "Aa1 Bb1 ~a ~b end Bh2~h ~t Bt3done", "{}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Every supported target compares the receiver's class and publishes both descriptors.
#[test]
fn test_callable_method_selection_supported_target_assembly() {
    let dir = make_cli_test_dir("elephc_callable_method_selection");
    let source = dir.join("main.php");
    fs::write(&source, r#"<?php
class TargetBase {
    public function m(string $x): string { return "A" . $x; }
    public function r(int &$x): void { $x += 1; }
    final public function fixed(string $x): string { return "F" . $x; }
}
class TargetChild extends TargetBase {
    public function m(string $x, int $extra = 3): string { return "B" . $x . $extra; }
    public function r(int &$x): void { $x += 10; }
}
function select_override(TargetBase $o): string { $c = $o->m(...); return $c("1"); }
function select_reference(TargetBase $o): int { $v = 1; $c = $o->r(...); $c($v); return $v; }
function select_final(TargetBase $o): string { $c = $o->fixed(...); return $c("1"); }
$o = $argc > 1 ? new TargetBase() : new TargetChild();
echo select_override(new TargetBase()), select_override(new TargetChild());
echo select_reference(new TargetChild()), select_final(new TargetChild());
"#).unwrap();
    for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let output = elephc_cli_command(&dir)
            .args(["--ir-opt=off", "--emit-asm", "--emit", "staticlib", "--target", target])
            .arg(&source).output().unwrap();
        assert!(output.status.success(), "{target}: {}", String::from_utf8_lossy(&output.stderr));
        let assembly = fs::read_to_string(dir.join("main.s")).unwrap();
        let body = |name: &str| {
            let start = format!("{}:\n", elephc::names::function_symbol(name));
            let end = format!("{}:", elephc::names::function_epilogue_symbol(name));
            assembly.split_once(&start).unwrap_or_else(|| panic!("{target}: missing {start}"))
                .1.split_once(&end).unwrap_or_else(|| panic!("{target}: missing {end}")).0
        };
        let selected = body("select_override");
        assert!(selected.contains("instance_callable_override"), "{target}: {selected}");
        for method in ["_method_TargetBase_m", "_method_TargetChild_m"] {
            assert!(selected.contains(method), "{target}: missing {method}: {selected}");
        }
        let reference = body("select_reference");
        assert!(reference.contains("_class_source_vtable_ptrs"), "{target}: {reference}");
        let fixed = body("select_final");
        assert!(!fixed.contains("instance_callable_override"), "{target}: {fixed}");
        assert!(fixed.contains("_method_TargetBase_fixed"), "{target}: {fixed}");
    }
    let _ = fs::remove_dir_all(&dir);
}
