//! Purpose:
//! Verifies the final Throwable accessors that run-time `eval()` code calls on exceptions whose
//! class, or whose parent class, is compiled into the program.
//!
//! Called from:
//! - `cargo test --test codegen_tests_eval eval_throwable_getters`.
//!
//! Key details:
//! - The fixtures cover both object layouts: classes that reuse the compact Throwable payload and
//!   ordinary objects with their own properties or constructor.
//! - Every fixture runs under heap debugging, because the string accessors return owned copies.
//! - Exceptions created inside `eval()` carry no source line, so only their other accessors are
//!   compared.

use crate::support::*;

/// Runs a fixture with heap debugging and checks its output and ownership balance.
fn assert_balanced(source: &str, expected: &str) {
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "stdout={} stderr={}", out.stdout, out.stderr);
    assert_eq!(out.stdout, expected, "stderr={}", out.stderr);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// All seven accessors answer for compiled exception classes of either layout, by direct call,
/// callable, first-class callable and reflection, and compiled overrides keep running.
#[test]
fn test_eval_reads_accessors_of_compiled_exception_classes_bundle() {
    let source = r#"<?php
class PlainEx extends Exception {}
class LeafEx extends PlainEx {}
class PropEx extends RuntimeException { public array $extra = ["x"]; }
class CtorEx extends InvalidArgumentException {
    private string $why;
    public function __construct(string $why, ?Throwable $previous = null) {
        $this->why = $why;
        parent::__construct("ctor:" . $why, 42, $previous);
    }
    public function why(): string { return $this->why; }
}
class SilentEx extends Exception { public function __construct() {} }
class UserErr extends TypeError { public int $n = 3; }
class StrEx extends Exception {
    public function __toString(): string { return "custom:" . $this->getMessage(); }
}
class SevEx extends ErrorException {}
function build(int $n): array {
    $root = new PlainEx("root" . $n, 5);
    return [
        $root,
        new LeafEx("leaf" . $n, 6, $root),
        new PropEx("prop" . $n, 7, $root),
        new CtorEx("w" . $n, $root),
        new SilentEx(),
        new UserErr("err" . $n, 8, $root),
        new StrEx("str" . $n),
        new SevEx("sev" . $n, 3, E_WARNING, "other.php", 77, $root),
        new LogicException("builtin" . $n, 1, $root),
    ];
}
$all = build($argc);
$file = basename(__FILE__);
eval('foreach ($all as $t) {
    echo get_class($t), "|", $t->getMessage(), "|", $t->GETCODE(), "|", $t->getLine(), "|",
        basename($t->getFile()) === $file ? "self" : $t->getFile(), "|",
        is_array($t->getTrace()) ? "array" : "none", "|",
        $t->getPrevious() === null ? "none" : $t->getPrevious()->getMessage(), "\n";
}
unset($t); //' . $argc);
foreach ($all as $t) {
    $native = $t->getTraceAsString();
    eval('if ($t->getTraceAsString() !== $native || strpos($native, "build(") === false) { echo "bad trace\n"; } //' . $argc);
}
unset($t, $native);
eval('echo $all[6], "|", $all[3]->why(), "|", $all[2]->extra[0], "\n";
$bound = [$all[1], "getMessage"];
$first = $all[3]->getMessage(...);
$method = new ReflectionMethod($all[2], "getMessage");
echo $bound(), "|", call_user_func([$all[2], "getCode"]), "|", $first(), "|", $method->invoke($all[2]), "\n";
try { throw $all[1]; } catch (PlainEx $caught) { echo "caught ", $caught->getMessage(), "\n"; }
unset($bound, $first, $method, $caught); //' . $argc);
unset($all);
"#;
    assert_balanced(source, concat!(
        "PlainEx|root1|5|20|self|array|none\n",
        "LeafEx|leaf1|6|23|self|array|root1\n",
        "PropEx|prop1|7|24|self|array|root1\n",
        "CtorEx|ctor:w1|42|25|self|array|root1\n",
        "SilentEx||0|26|self|array|none\n",
        "UserErr|err1|8|27|self|array|root1\n",
        "StrEx|str1|0|28|self|array|none\n",
        "SevEx|sev1|3|77|other.php|array|root1\n",
        "LogicException|builtin1|1|30|self|array|root1\n",
        "custom:str1|w1|x\n",
        "leaf1|7|ctor:w1|prop1\n",
        "caught leaf1\n",
    ));
}

/// Eval classes extending compiled exceptions answer the same accessors from eval and from
/// native code, and an eval exception survives the `?Throwable` result of `getPrevious()`.
#[test]
fn test_eval_exception_subclasses_answer_native_accessors_bundle() {
    let source = r#"<?php
class MyEx extends Exception {}
class MyCtorEx extends Exception {
    public string $x = "unset";
    public function __construct(string $m, ?Throwable $p = null) {
        $this->x = "x" . $m;
        parent::__construct($m, 11, $p);
    }
}
function native_show(Throwable $t): void {
    echo "native ", $t->getMessage(), "|", $t->getCode(), "|", $t->getLine() >= 0 ? "line" : "bad", "|",
        $t->getFile() !== "" ? "file" : "bad", "|", is_array($t->getTrace()) ? "array" : "bad", "|",
        strpos($t->getTraceAsString(), "{main}") !== false ? "trace" : "bad", "|",
        $t->getPrevious() === null ? "none" : $t->getPrevious()->getMessage(), "\n";
}
eval('
class EvalEx extends MyEx { public string $own = "own"; }
class EvalLeaf extends EvalEx {
    public function hi(): string { return "hi " . $this->getMessage() . $this->getCode(); }
}
class EvalCtor extends MyCtorEx {
    public function __construct(string $q) { parent::__construct("q" . $q, new MyEx("inner")); }
}
function eval_make(int $i): Throwable { return new EvalEx("made" . $i, $i); }
function eval_show(Throwable $t): void {
    echo "eval ", $t->getMessage(), "|", $t->getCode(), "|", $t->getLine() >= 0 ? "line" : "bad", "|",
        $t->getFile() !== "" ? "file" : "bad", "|", is_array($t->getTrace()) ? "array" : "bad", "|",
        strpos($t->getTraceAsString(), "{main}") !== false ? "trace" : "bad", "|",
        $t->getPrevious() === null ? "none" : $t->getPrevious()->getMessage(), "\n";
}
$a = eval_make(3);
$b = new EvalLeaf("b", 2, $a);
$c = new EvalCtor("c");
$d = new Exception("d", 1, $b);
foreach ([$a, $b, $c, $d] as $t) { eval_show($t); native_show($t); }
echo $b->hi(), "|", $c->x, "|", $d->getPrevious()->getPrevious()->own, "|",
    $b->getPrevious() === $a ? "same" : "copy", "\n";
unset($t); //' . $argc);
unset($a, $b, $c, $d);
"#;
    assert_balanced(source, concat!(
        "eval made3|3|line|file|array|trace|none\n",
        "native made3|3|line|file|array|trace|none\n",
        "eval b|2|line|file|array|trace|made3\n",
        "native b|2|line|file|array|trace|made3\n",
        "eval qc|11|line|file|array|trace|inner\n",
        "native qc|11|line|file|array|trace|inner\n",
        "eval d|1|line|file|array|trace|b\n",
        "native d|1|line|file|array|trace|b\n",
        "hi b2|xqc|own|same\n",
    ));
}

/// `PDOException` keeps its own `getCode()`, which returns the SQLSTATE string, while its other
/// accessors and its compiled and eval subclasses use the shared ones.
#[test]
fn test_eval_pdo_exception_keeps_its_own_get_code() {
    let source = r#"<?php
class MyPdoEx extends PDOException { public int $z = 1; }
$failure = null;
try {
    $db = new PDO("sqlite::memory:");
    $db->exec("SELECT * FROM missing" . $argc);
} catch (PDOException $e) {
    $failure = $e;
}
$mine = new MyPdoEx("mine" . $argc, 4, $failure);
eval('class EvalPdoEx extends MyPdoEx {}
$child = new EvalPdoEx("child", 6, $mine);
var_dump($failure->getCode(), $mine->getCode(), $child->getCode(), call_user_func([$failure, "getCode"]));
echo $failure->getMessage(), "|", $mine->getMessage(), "|", $child->getMessage(), "|",
    $child->getPrevious()->getPrevious()->getCode(), "\n"; //' . $argc);
unset($child, $mine, $failure, $e, $db);
"#;
    assert_balanced(source, concat!(
        "string(5) \"HY000\"\nint(4)\nint(6)\nstring(5) \"HY000\"\n",
        "SQLSTATE[HY000]: General error: 1 no such table: missing1|mine1|child|HY000\n",
    ));
}
