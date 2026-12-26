//! Purpose:
//! Verifies that `[$object, 'method']` callbacks of array builtins run the method of the
//! receiver's runtime class.
//!
//! Called from:
//! - `cargo test --test codegen_tests_oop` through the object-oriented callables suite.
//!
//! Key details:
//! - Every expected output is PHP's own output for the same fixture, except the text of the
//!   `TypeError` for an uncallable method, which elephc keeps generic.
//! - The user sorts and `array_walk()` bind their callback at compile time, the other builtins
//!   at run time, so both groups run the same override shapes.
//! - The assembly test covers the selection sequence on all five supported targets.

use super::*;

/// The fixtures shared by the default, unoptimized and heap-debug runs.
fn callback_cases() -> Vec<BundleCase<'static>> {
    vec![
        BundleCase {
            name: "sort_and_walk_overrides",
            source: r#"<?php
class AcbA { function cmp(int $a, int $b): int { return $a <=> $b; } function w(int $v): void { echo "a$v "; } }
class AcbB extends AcbA { function cmp(int $a, int $b): int { return $b <=> $a; } function w(int $v, $k = null): void { echo "b$v-$k "; } }
class AcbC extends AcbB {}
function acbRun(AcbA $o) {
    $a = [2, 3, 1]; usort($a, [$o, 'cmp']); echo implode(",", $a), "|"; array_walk($a, [$o, 'w']);
    $a = [2, 3, 1]; uasort($a, [$o, 'cmp']); echo json_encode($a);
    $m = [2 => "x", 3 => "y", 1 => "z"]; uksort($m, [$o, 'cmp']); echo json_encode($m), "\n";
}
acbRun(new AcbB); acbRun(new AcbA); acbRun(new AcbC);
"#,
            expected: "3,2,1|b3-0 b2-1 b1-2 {\"1\":3,\"0\":2,\"2\":1}{\"3\":\"y\",\"2\":\"x\",\"1\":\"z\"}\n1,2,3|a1 a2 a3 {\"2\":1,\"0\":2,\"1\":3}{\"1\":\"z\",\"2\":\"x\",\"3\":\"y\"}\n3,2,1|b3-0 b2-1 b1-2 {\"1\":3,\"0\":2,\"2\":1}{\"3\":\"y\",\"2\":\"x\",\"1\":\"z\"}\n",
        },
        BundleCase {
            name: "wider_and_appended_parameters",
            source: r#"<?php
class AcbWideA {
    function n(int $a, int $b): int { return $a <=> $b; }
    function s(string $a, string $b): int { return strcmp($a, $b); }
    function o(int $a, int $b): int { return $a <=> $b; }
    function v(int ...$x): int { return $x[0] <=> $x[1]; }
}
class AcbWideB extends AcbWideA {
    function n(int|string $a, mixed $b): int { return $b <=> $a; }
    function s(string $a, ?string $b, string $z = "q"): int { return strcmp((string) $b, $a); }
    function o(int $a, int $b, int $dir = -1): int { return $dir * ($a <=> $b); }
    function v(int ...$x): int { return $x[1] <=> $x[0]; }
}
function acbWide(AcbWideA $o) {
    foreach (["n", "o", "v"] as $i => $unused) {
        $a = [2, 3, 1];
        if ($i === 0) { usort($a, [$o, 'n']); } elseif ($i === 1) { usort($a, [$o, 'o']); } else { usort($a, [$o, 'v']); }
        echo implode(",", $a), " ";
    }
    $s = ["b", "c", "a"]; usort($s, [$o, 's']); echo implode(",", $s), "\n";
}
acbWide(new AcbWideA); acbWide(new AcbWideB);
"#,
            expected: "1,2,3 1,2,3 1,2,3 a,b,c\n3,2,1 3,2,1 3,2,1 c,b,a\n",
        },
        BundleCase {
            name: "exact_class_optional_and_variadic_parameters",
            source: r#"<?php
class AcbExact {
    function c(int $a, int $b, int $d = -1): int { return $d * ($a <=> $b); }
    function v(...$x): int { return $x[0] <=> $x[1]; }
    function w(int $v, $k = null, $z = 7): void { echo "$v-$k-$z "; }
    function all(...$x): void { echo implode("-", $x), " "; }
}
function acbExact(AcbExact $o) {
    $a = [2, 3, 1]; array_walk($a, [$o, 'w']); array_walk($a, [$o, 'all']);
    usort($a, [$o, 'c']); echo implode(",", $a), "|";
    usort($a, $o->v(...)); echo implode(",", $a), "|";
    usort($a, $o->c(...)); echo implode(",", $a), "|";
    usort($a, [$o, 'v']); echo implode(",", $a);
}
acbExact(new AcbExact);
"#,
            expected: "2-0-7 3-1-7 1-2-7 2-0 3-1 1-2 3,2,1|1,2,3|3,2,1|1,2,3",
        },
        BundleCase {
            name: "reduce_filter_and_comparator_overrides",
            source: r#"<?php
class AcbRedA { function r(int $c, int $i): int { return $c + $i; } function k(int $x): bool { return $x > 1; } function u(int $a, int $b): int { return $a <=> $b; } }
class AcbRedB extends AcbRedA { function r(int $c, int $i, int $f = 2): int { return $c + $f * $i; } function k(int|string $x, int $min = 2): bool { return $x < $min; } function u(int $a, int $b): int { return $a % 2 <=> $b % 2; } }
function acbRed(AcbRedA $o) {
    $a = [2, 3, 1];
    echo array_reduce($a, [$o, 'r'], 0), "|", json_encode(array_filter($a, [$o, 'k'])), "|", implode(",", array_udiff($a, [5], [$o, 'u'])), "\n";
}
acbRed(new AcbRedA); acbRed(new AcbRedB);
"#,
            expected: "6|[2,3]|2,3,1\n12|{\"2\":1}|2\n",
        },
        BundleCase {
            name: "interface_abstract_and_subclass_only_methods",
            source: r#"<?php
interface AcbOrder { function c(int $a, int $b): int; }
class AcbUp implements AcbOrder { function c(int $a, int $b): int { return $a <=> $b; } }
class AcbDown implements AcbOrder { function c(int $a, int $b, int $d = -1): int { return $d * ($a <=> $b); } }
abstract class AcbShape { abstract function c(int $a, int $b): int; }
class AcbShapeDown extends AcbShape { function c(int $a, int $b): int { return $b <=> $a; } }
class AcbPlain {} class AcbPlainMore extends AcbPlain { function only(int $a, int $b): int { return $b <=> $a; } }
function acbIface(AcbOrder $o) { $a = [2, 3, 1]; usort($a, [$o, 'c']); echo implode(",", $a), "|"; }
function acbAbstract(AcbShape $o) { $a = [2, 3, 1]; $c = [$o, 'c']; if (count($c) === 2) { echo "x"; } uasort($a, $c); echo implode(",", $a), "|"; }
function acbOnly(AcbPlain $o) { $a = [2, 3, 1]; try { usort($a, [$o, 'only']); echo implode(",", $a), "|"; } catch (TypeError $e) { echo "TypeError|"; } }
acbIface(new AcbUp); acbIface(new AcbDown); acbAbstract(new AcbShapeDown);
acbOnly(new AcbPlainMore); acbOnly(new AcbPlain);
"#,
            expected: "1,2,3|3,2,1|x3,2,1|3,2,1|TypeError|",
        },
        BundleCase {
            name: "private_methods_follow_the_calling_scope",
            source: r#"<?php
class AcbPrivA {
    private function c(int $a, int $b): int { return $a <=> $b; }
    private function w(int $v): void { echo "a$v "; }
    private function r(int $c, int $i): int { return $c + $i; }
    private function k(int $x): bool { return $x > 1; }
    function own(AcbPrivA $o) {
        $a = [2, 3, 1]; usort($a, [$o, 'c']); echo implode(",", $a), " "; array_walk($a, [$o, 'w']);
        $a = [2, 3, 1]; $c = [$o, 'c']; if (count($c) === 2) { echo "x"; } uasort($a, $c); echo implode(",", $a), " ";
        uksort($a, [$o, 'c']); echo implode(",", $a), " ";
        echo array_reduce($a, [$o, 'r'], 0), json_encode(array_filter($a, [$o, 'k'])), "\n";
    }
    function child(AcbPrivB $o) {
        $a = [2, 3, 1]; usort($a, [$o, 'c']); echo implode(",", $a), " "; array_walk($a, [$o, 'w']);
        echo array_reduce($a, [$o, 'r'], 0), "\n";
    }
}
class AcbPrivB extends AcbPrivA {
    public function c(int $a, int $b): int { return $b <=> $a; }
    public function w(int $v, $k = null): void { echo "b$v-$k "; }
    public function r(int $c, int $i, int $f = 2): int { return $c + $f * $i; }
    public function k(int $x): bool { return $x < 2; }
}
function acbOutside(AcbPrivA $o) {
    $a = [2, 3, 1];
    try { usort($a, [$o, 'c']); echo implode(",", $a), " "; } catch (TypeError $e) { echo "TypeError "; }
    try { array_walk($a, [$o, 'w']); } catch (TypeError $e) { echo "TypeError "; }
    try { echo array_reduce($a, [$o, 'r'], 0); } catch (TypeError $e) { echo "TypeError"; }
    echo "\n";
}
(new AcbPrivA)->own(new AcbPrivA); (new AcbPrivA)->own(new AcbPrivB); (new AcbPrivA)->child(new AcbPrivB);
acbOutside(new AcbPrivA); acbOutside(new AcbPrivB);
"#,
            expected: "1,2,3 a1 a2 a3 x1,2,3 2,3,1 6[2,3]\n1,2,3 a1 a2 a3 x1,2,3 2,3,1 6[2,3]\n1,2,3 a1 a2 a3 6\nTypeError TypeError TypeError\n3,2,1 b3-0 b2-1 b1-2 12\n",
        },
        BundleCase {
            name: "private_first_class_comparator_of_a_subclass_receiver",
            source: r#"<?php
class AcbFccP {
    private function c(int $a, int $b): int { return $a <=> $b; }
    function t(AcbFccQ $o) {
        $a = [2, 3, 1]; usort($a, $o->c(...)); echo implode(",", $a), " ";
        $a = [2, 3, 1]; $f = $o->c(...); usort($a, $f); echo implode(",", $a);
    }
}
class AcbFccQ extends AcbFccP { public function c(int $a, int $b): int { return $b <=> $a; } }
(new AcbFccP)->t(new AcbFccQ);
"#,
            expected: "1,2,3 1,2,3",
        },
        BundleCase {
            name: "declared_array_parameters",
            source: r#"<?php
class AcbDeclA { function c(int $a, int $b): int { return $a <=> $b; } function w(int $v): void { echo "a$v "; } }
class AcbDeclB extends AcbDeclA { function c(int $a, int $b, int $d = -1): int { return $d * ($a <=> $b); } function w(int $v, $k = null): void { echo "b$v-$k "; } }
function acbDecl(AcbDeclA $o, array $a) { usort($a, [$o, 'c']); echo implode(",", $a), " "; array_walk($a, [$o, 'w']); }
acbDecl(new AcbDeclA, [2, 3, 1]); acbDecl(new AcbDeclB, [2, 3, 1]);
"#,
            expected: "1,2,3 a1 a2 a3 3,2,1 b3-0 b2-1 b1-2 ",
        },
    ]
}

/// The receiver's class selects the override, its parameters and its defaults.
#[test]
fn test_array_callback_method_selection_bundle() {
    assert_bundle(&callback_cases());
}

/// Selection does not depend on the EIR optimization passes.
#[test]
fn test_array_callback_method_selection_without_ir_opt_bundle() {
    without_ir_opt(|| assert_bundle(&callback_cases()));
}

/// Callback descriptors and boxed callable arrays are released, also when resolving one throws.
#[test]
fn test_array_callback_method_selection_heap_debug_bundle() {
    assert_bundle_with(&callback_cases(), |source| {
        let out = compile_and_run_with_heap_debug(source);
        assert!(out.success, "stdout: {}\nstderr: {}", out.stdout, out.stderr);
        assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
        out.stdout
    });
}

/// A temporary receiver lives through the callbacks and dies with the call, also when an
/// overriding comparator throws.
#[test]
fn test_array_callback_method_selection_receiver_lifetime_heap_debug() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class LifeA {
    function __construct(protected string $n) {}
    function c(int $a, int $b): int { return $a <=> $b; }
    function w(int $v): void { echo "a$v "; }
    function __destruct() { echo "~{$this->n} "; }
}
class LifeB extends LifeA {
    function c(int $a, int $b): int { if ($this->n === "t") { throw new Exception("boom "); } return $b <=> $a; }
    function w(int $v, $k = null): void { if ($this->n === "u") { throw new Exception("bang "); } echo "b$v-$k "; }
}
function make(string $n): LifeA { return new LifeB($n); }
function run() {
    $a = [2, 3, 1];
    usort($a, [make("s"), 'c']); echo implode(",", $a), " ";
    array_walk($a, [make("w"), 'w']);
    try { usort($a, [make("t"), 'c']); } catch (Exception $e) { echo $e->getMessage(); }
    try { array_walk($a, [make("u"), 'w']); } catch (Exception $e) { echo $e->getMessage(); }
    unset($e);
    echo implode(",", $a), " ";
}
run();
echo "done";
"#,
    );
    assert!(out.success, "stdout: {}\nstderr: {}", out.stdout, out.stderr);
    assert_eq!(
        out.stdout, "~s 3,2,1 b3-0 b2-1 b1-2 ~w ~t boom ~u bang 3,2,1 done", "{}", out.stderr
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Every supported target selects the callback by the receiver's class, and enters the method
/// directly when the class cannot select another one.
#[test]
fn test_array_callback_method_selection_supported_target_assembly() {
    let dir = make_cli_test_dir("elephc_array_callback_method_selection");
    let source = dir.join("main.php");
    fs::write(&source, r#"<?php
class CallbackBase {
    public function c(int $a, int $b): int { return $a <=> $b; }
    public function w(int $v): void { echo $v; }
    final public function fixed(int $a, int $b): int { return $a <=> $b; }
}
class CallbackChild extends CallbackBase {
    public function c(int $a, int $b, int $d = -1): int { return $d * ($a <=> $b); }
    public function w(int $v, $k = null): void { echo $v, $k; }
}
function sort_values(CallbackBase $o): int { $a = [2, 3, 1]; usort($a, [$o, 'c']); return $a[0]; }
function sort_entries(CallbackBase $o): int { $a = [2, 3, 1]; uasort($a, [$o, 'c']); return $a[0]; }
function sort_keys(CallbackBase $o): int { $a = [2, 3, 1]; uksort($a, [$o, 'c']); return $a[0]; }
function walk_values(CallbackBase $o): int { $a = [2, 3, 1]; array_walk($a, [$o, 'w']); return $a[0]; }
function sort_final(CallbackBase $o): int { $a = [2, 3, 1]; usort($a, [$o, 'fixed']); return $a[0]; }
foreach ([new CallbackBase(), new CallbackChild()] as $o) {
    echo sort_values($o), sort_entries($o), sort_keys($o), walk_values($o), sort_final($o);
}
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
        for (function, method) in [
            ("sort_values", "c"), ("sort_entries", "c"), ("sort_keys", "c"), ("walk_values", "w"),
        ] {
            let selected = body(function);
            assert!(selected.contains("receiver_callable_case"), "{target}: {selected}");
            for class in ["CallbackBase", "CallbackChild"] {
                let symbol = format!("_method_{class}_{method}");
                // Callers share one descriptor per method, emitted with the first of them.
                assert!(assembly.contains(&format!("bl {symbol}"))
                    || assembly.contains(&format!("call {symbol}")), "{target}: missing {symbol}");
            }
        }
        let fixed = body("sort_final");
        assert!(!fixed.contains("receiver_callable_case"), "{target}: {fixed}");
    }
    let _ = fs::remove_dir_all(&dir);
}
