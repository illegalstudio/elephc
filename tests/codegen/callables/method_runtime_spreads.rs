//! Purpose:
//! End-to-end tests for unpacking an array known only at run time (`...$a` of a declared
//! `array`) into methods, static methods and constructors with fixed parameters.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Expected output is php's; "in FILE" paths are cut from messages by the `msg()` helper.
//! - Fixtures that throw or bind objects run under `--heap-debug` and must report no leak.

use crate::support::*;

/// Cuts the file path out of a binding error and prints one case per line.
const HELPERS: &str = r#"
function msg(string $m): string {
    foreach (["passed in ", "called in "] as $k) {
        $p = strpos($m, $k);
        if ($p !== false) { return substr($m, 0, $p) . $k . "F" . substr($m, strpos($m, " on line")); }
    }
    return $m;
}
function t(string $n, callable $f): void {
    try { echo $n, " ", $f(), "\n"; }
    catch (Throwable $e) { echo get_class($e), ": ", msg($e->getMessage()), "\n"; }
}
"#;

/// Compiles `body` after the helpers on one line each, runs it under heap debugging, and
/// asserts its output and a clean leak summary.
fn assert_clean(body: &str, expected: &str) {
    let source = format!("<?php{}{}", HELPERS.replace('\n', " "), body);
    let out = compile_and_run_with_heap_debug(&source);
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(out.stdout, expected);
    assert!(out.stderr.contains("leak summary: clean"), "leaked: {}", out.stderr);
}

/// The class and call forms the type matrix instantiates for each parameter declaration `@T`.
const MATRIX: &str = r#"<?php
class P@N {
    function i(@T$r) { return json_encode($r); }
    static function s(@T$r) { return json_encode($r); }
    function i2(@T$r, @T$q) { return json_encode([$r, $q]); }
    static function s2(@T$r, @T$q) { return json_encode([$r, $q]); }
}
final class C@N extends P@N {
    function this(array $a, array $b) { return $this->i(...$a) . $this->i2(...$b); }
    function par(array $a, array $b) { return parent::i(...$a) . parent::i2(...$b); }
    static function self(array $a, array $b) { return self::s(...$a) . self::s2(...$b); }
    static function late(array $a, array $b) { return static::s(...$a) . static::s2(...$b); }
    static function pars(array $a, array $b) { return parent::s(...$a) . parent::s2(...$b); }
}
class K@N { public string $v; function __construct(@T$r, @T$q) { $this->v = json_encode([$r, $q]); } }
function inst@N(P@N $o, array $a, array $b) { return $o->i(...$a) . $o->i2(...$b); }
function safe@N(?P@N $o, array $a, array $b) { return $o?->i(...$a) . $o?->i2(...$b); }
function null@N(?P@N $o, array $a) { return json_encode($o?->i(...$a)); }
function stat@N(array $a, array $b) { return P@N::s(...$a) . P@N::s2(...$b); }
function ctor@N(array $a) { return (new K@N(...$a))->v; }
$a = @A; $b = @B; $c = new C@N;
echo inst@N($c, $a, $b), "\n", safe@N($c, $a, $b), "\n", stat@N($a, $b), "\n", $c->this($a, $b), "\n",
    $c->par($a, $b), "\n", C@N::self($a, $b), "\n", C@N::late($a, $b), "\n", C@N::pars($a, $b), "\n",
    ctor@N($b), null@N(null, $a), "\n";
"#;

/// Every call form binds one and two unpacked elements to every kind of parameter, converting
/// scalars as PHP's coercive mode does. The arrays used to arrive as the first argument.
#[test]
fn test_method_runtime_spread_type_matrix_bundle() {
    let types = [
        ("Int", "int ", "[7]", r#"["8", 9]"#, "7", "[8,9]"),
        ("Float", "float ", "[1.5]", r#"[2, "3.5"]"#, "1.5", "[2,3.5]"),
        ("Str", "string ", r#"["x"]"#, "[5, true]", r#""x""#, r#"["5","1"]"#),
        ("Bool", "bool ", "[true]", r#"[0, "a"]"#, "true", "[false,true]"),
        ("Mixed", "mixed ", "[[1, 2]]", r#"[null, "k"]"#, "[1,2]", r#"[null,"k"]"#),
        ("Undeclared", "", r#"["u"]"#, "[2.5, [3]]", r#""u""#, "[2.5,[3]]"),
        ("Array", "array ", "[[1]]", r#"[["k" => 2], []]"#, "[1]", r#"[{"k":2},[]]"#),
    ];
    let cases = types
        .iter()
        .map(|(name, ty, one, two, shown, pair)| {
            let source = MATRIX
                .replace("@N", name)
                .replace("@T", ty)
                .replace("@A", one)
                .replace("@B", two);
            let expected = format!("{shown}{pair}\n").repeat(8) + &format!("{pair}null\n");
            (*name, source, expected)
        })
        .collect::<Vec<_>>();
    let bundle = cases
        .iter()
        .map(|(name, source, expected)| BundleCase { name, source, expected })
        .collect::<Vec<_>>();
    assert_bundle(&bundle);
}

/// Omitted parameters take their defaults, string keys bind by name in any order, surplus
/// positional elements are ignored, and a later array continues after an earlier one's names.
#[test]
fn test_method_runtime_spread_defaults_names_and_surplus() {
    assert_clean(
        r#"
class D {
    const N = 12;
    public string $v;
    function __construct(int $a = 1, string $b = "d", ?array $c = null, float $d = 2.5) { $this->v = json_encode([$a, $b, $c, $d]); }
    function i(int $a, string $b = "d", mixed $c = [self::N, "x"]) { return json_encode([$a, $b, $c]); }
    static function s(int $a, $b = 4, bool $c = false) { return json_encode([$a, $b, $c]); }
    function none() { return "none"; }
    function args(int $a) { return json_encode(func_get_args()); }
}
function i(D $o, array $a) { return $o->i(...$a); }
function s(array $a) { return D::s(...$a); }
function c(array $a) { return (new D(...$a))->v; }
function p(D $o, array $a) { return $o->i(9, ...$a); }
function n(D $o, array $a) { return $o->i(...$a, c: 5); }
function two(D $o, array $a, array $b) { return $o->i(...$a, ...$b); }
$o = new D;
foreach ([[3], ["4", "x"], ["b" => "q", "a" => 2], [5 => 1, 3 => "y", 9 => 7, 8 => 6, 1 => 0]] as $a) {
    echo i($o, $a), s($a);
    if (count($a) < 5) { echo c($a); }
    echo "\n";
}
echo c([]), p($o, []), p($o, ["z"]), n($o, [8]), $o->none(...[]), $o->args(...[1, 2]), "\n";
echo two($o, ["b" => "k", "a" => 1], [7]), two($o, ["a" => 1], ["w"]), "\n";
"#,
        r#"[3,"d",[12,"x"]][3,4,false][3,"d",null,2.5]
[4,"x",[12,"x"]][4,"x",false][4,"x",null,2.5]
[2,"q",[12,"x"]][2,"q",false][2,"q",null,2.5]
[1,"y",7][1,"y",true]
[1,"d",null,2.5][9,"d",[12,"x"]][9,"z",[12,"x"]][8,"d",5]none[1,2]
[1,"k",7][1,"w",[12,"x"]]
"#,
    );
}

/// Too few elements, unknown and repeated names and refused values throw PHP's errors, naming
/// the method, and leak nothing.
#[test]
fn test_method_runtime_spread_binding_errors() {
    assert_clean(
        r#"
class R {
    function __construct(public int $a, public string $b) {}
    function req(int $a, string $b, $c) { return json_encode([$a, $b, $c]); }
    static function opt(int $a, int $b = 2) { return $a + $b; }
    static function via(array $a) { return static::opt(...$a); }
}
class E extends R { function __construct(array $a) { parent::__construct(...$a); } }
function req(R $o, array $a) { return $o->req(...$a); }
function safe(?R $o, array $a) { return $o?->req(...$a); }
function make(array $a) { $r = new R(...$a); return $r->a . $r->b; }
function sub(array $a) { $r = new E($a); return $r->a . $r->b; }
$o = new R(1, "b");
t("inst", fn() => req($o, [1]));
t("safe", fn() => safe($o, [1, "x"]));
t("stat", fn() => R::via([]));
t("ctor", fn() => make([1]));
t("parent", fn() => sub([]));
t("gap", fn() => req($o, ["b" => "x"]));
t("unknown", fn() => make([1, "zz" => 2]));
t("twice", fn() => make([1, "a" => 2]));
t("type", fn() => make(["abc", "x"]));
t("null", fn() => R::via([null]));
t("order", fn() => req($o, [[1]]));
t("later", fn() => req($o, [1, []]));
"#,
        "inst ArgumentCountError: Too few arguments to function R::req(), 1 passed in F on line 9 and exactly 3 expected
safe ArgumentCountError: Too few arguments to function R::req(), 2 passed in F on line 10 and exactly 3 expected
stat ArgumentCountError: Too few arguments to function R::opt(), 0 passed in F on line 6 and at least 1 expected
ctor ArgumentCountError: Too few arguments to function R::__construct(), 1 passed in F on line 11 and exactly 2 expected
parent ArgumentCountError: Too few arguments to function R::__construct(), 0 passed in F on line 8 and exactly 2 expected
gap ArgumentCountError: R::req(): Argument #1 ($a) not passed
unknown Error: Unknown named parameter $zz
twice Error: Named parameter $a overwrites previous argument
type TypeError: R::__construct(): Argument #1 ($a) must be of type int, string given, called in F on line 11
null TypeError: R::opt(): Argument #1 ($a) must be of type int, null given, called in F on line 6
order TypeError: R::req(): Argument #1 ($a) must be of type int, array given, called in F on line 9
later TypeError: R::req(): Argument #2 ($b) must be of type string, array given, called in F on line 9
",
    );
}

/// `new static(...$a)` binds the elements to the constructor of the class it selects, and
/// `new self(...$a)` to its own.
#[test]
fn test_new_static_runtime_spread() {
    assert_clean(
        r#"
class B {
    public string $w = "";
    protected function __construct(int $a, string $b = "d") { $this->w = "B$a$b"; }
    static function mk(array $a): static { return new static(...$a); }
    static function me(array $a): self { return new self(...$a); }
}
class C extends B { public function __construct(string $q = "q", float $f = 1.5) { $this->w = "C$q" . json_encode($f); } }
class H extends B {}
function w(B $o): string { return $o->w; }
foreach ([[], ["5"], [6, 2], ["b" => "n", "a" => 3]] as $a) {
    t("B", fn() => w(B::mk($a))); t("C", fn() => w(C::mk($a))); t("H", fn() => w(H::mk($a))); t("self", fn() => w(C::me($a)));
}
echo get_class(H::mk([1])), get_class(C::me([1])), "\n";
"#,
        "B ArgumentCountError: Too few arguments to function B::__construct(), 0 passed in F on line 5 and at least 1 expected
C Cq1.5
H ArgumentCountError: Too few arguments to function B::__construct(), 0 passed in F on line 5 and at least 1 expected
self ArgumentCountError: Too few arguments to function B::__construct(), 0 passed in F on line 6 and at least 1 expected
B B5d
C C51.5
H B5d
self B5d
B B62
C C62
H B62
self B62
B B3n
C Error: Unknown named parameter $b
H B3n
self B3n
HB
",
    );
}

/// Objects bound from an unpacked array are released once each, on return and when a later
/// parameter is refused or missing, and a surplus one is dropped.
#[test]
fn test_method_runtime_spread_object_lifetimes() {
    assert_clean(
        r#"
class Boom { public string $n; function __construct(string $n) { $this->n = $n; } function __destruct() { echo "~", $this->n; } }
class St { function __toString(): string { return "st"; } }
class M { function r(Boom $a, string $s, int $c) { return $a->n . $s . $c; } }
function r(array $a) { return (new M)->r(...$a); }
echo r([new Boom("a"), new St, 3]), "\n";
echo r([new Boom("b"), "s", 4, new Boom("surplus")]), "\n";
try { r([new Boom("c"), new St, "x"]); } catch (TypeError $e) { echo "type\n"; }
unset($e);
try { r([new Boom("d"), "s"]); } catch (ArgumentCountError $e) { echo "count\n"; }
unset($e);
echo "end\n";
"#,
        "~aast3\n~b~surplusbs4\n~ctype\n~dcount\nend\n",
    );
}

/// Surplus elements live until the call returns: their destructors run after the body, also
/// when it throws, and after those of the bound arguments.
#[test]
fn test_runtime_spread_surplus_outlives_the_call() {
    assert_clean(
        r#"
class Tk { public string $n; function __construct(string $n) { $this->n = $n; } function __destruct() { echo "[d$this->n]"; } }
class Boom { function __destruct() { throw new LogicException("x"); } }
class M {
    function __construct(int $a = 0) { echo "[c$a]"; }
    function m(): string { echo "[m]"; return "r"; }
    static function s(?Tk $t): void { echo "[s]", $t->n; }
    function thr(int $a): void { echo "[thr$a]"; throw new RuntimeException("t"); }
    static function mk(array $a): static { return new static(...$a); }
}
class N extends M { function __construct(int $a = 0) { echo "[n$a]"; } }
function two(string $a, string $b): array { return [new Tk($a), new Tk($b)]; }
function one(mixed $v, string $n): array { return [$v, new Tk($n)]; }
function boom(): array { return [new Boom]; }
function f(int $a): void { echo "[f$a]"; }
$o = new M;
echo $o->m(...two("a", "b")), "\n";
M::s(...two("c", "d")); echo "\n";
try { $o->thr(...one(1, "e")); } catch (RuntimeException $e) { echo "caught\n"; }
unset($e);
try { $o->thr(...one("x", "g")); } catch (TypeError $e) { echo "type\n"; }
unset($e);
try { $o->m(...boom()); } catch (LogicException $e) { echo "logic\n"; }
unset($e);
$k = new M(...one(2, "h")); $k = N::mk(one(3, "i")); f(...one(4, "j")); echo "\n";
"#,
        "[c0][m][da][db]r\n[s]c[dc][dd]\n[thr1][de]caught\n[dg]type\n[m]logic\n[c2][dh][n3][di][f4][dj]\n",
    );
}

/// A default skipped before a later name is evaluated before the first parameter is checked;
/// one after the last bound parameter is evaluated in parameter order.
#[test]
fn test_runtime_spread_skipped_default_precedes_type_checks() {
    assert_clean(
        r#"
class P {
    public string $v;
    function __construct(string $s, int $a = 1 % 0, string $b = "x") { $this->v = "$s$a$b"; }
    static function s(string $s, int $a = 1 % 0, string $b = "x"): string { return "$s$a$b"; }
}
function g(string $s, int $a = 1 % 0, string $b = "x"): string { return "$s$a$b"; }
function c(array $a): string { return (new P(...$a))->v; }
function s(array $a): string { return P::s(...$a); }
function f(array $a): string { return g(...$a); }
function k(callable $f): void { try { echo $f(), " "; } catch (Throwable $e) { echo get_class($e), " "; } }
foreach ([["s" => null, "b" => "y"], [null], ["s" => "k", "a" => 4, "b" => "l"], ["b" => "l"], ["s"]] as $a) {
    k(fn() => c($a)); k(fn() => s($a)); k(fn() => f($a)); echo "\n";
}
"#,
        "DivisionByZeroError DivisionByZeroError DivisionByZeroError \n\
TypeError TypeError TypeError \n\
k4l k4l k4l \n\
ArgumentCountError ArgumentCountError ArgumentCountError \n\
DivisionByZeroError DivisionByZeroError DivisionByZeroError \n",
    );
}

/// Each argument is bound before the next one is evaluated, so an unpack PHP refuses skips the
/// later side effects; a parameter's type is checked only after every argument has run.
#[test]
fn test_runtime_spread_refusal_skips_later_arguments() {
    assert_clean(
        r#"
class M {
    public string $r;
    function __construct(int $a = 0, int $b = 0, int $c = 0) { $this->r = "$a$b$c"; }
    function m(int $a = 0, int $b = 0, int $c = 0): string { return "$a$b$c"; }
    static function s(int $a = 0, int $b = 0, int $c = 0): string { return "$a$b$c"; }
}
function g(int $a = 0, int $b = 0, int $c = 0): string { return "$a$b$c"; }
function side(int $n): int { echo "side$n "; return $n; }
function arr(array $a): array { echo "arr "; return $a; }
function k(callable $f): void { try { echo $f(), "|"; } catch (Throwable $e) { echo get_class($e), "|"; } }
$o = new M;
foreach ([["a" => 1, 0 => 2], ["zz" => 1], [1], ["b" => 1], ["x"]] as $x) {
    k(fn() => $o->m(...$x, b: side(7)));
    k(fn() => M::s(...$x, b: side(7)));
    k(fn() => (new M(...$x, b: side(7)))->r);
    k(fn() => g(...$x, b: side(7)));
    k(fn() => $o->m(...$x, ...arr([5])));
    k(fn() => $o->m(side(1), ...$x, c: side(3)));
    echo "\n";
}
"#,
        "Error|Error|Error|Error|Error|side1 Error|\n\
Error|Error|Error|Error|Error|side1 Error|\n\
side7 170|side7 170|side7 170|side7 170|arr 150|side1 side3 113|\n\
side7 Error|side7 Error|side7 Error|side7 Error|arr 015|side1 side3 113|\n\
side7 TypeError|side7 TypeError|side7 TypeError|side7 TypeError|arr TypeError|side1 side3 TypeError|\n",
    );
}

/// Values already bound from an unpacked array are released once when a later argument throws.
#[test]
fn test_runtime_spread_values_released_when_a_later_argument_throws() {
    assert_clean(
        r#"
class V { public string $n; function __construct(string $n) { $this->n = $n; } function __destruct() { echo "[d$this->n]"; } }
class M { function __construct(?V $a = null, int $b = 0) {} function m(V $a, int $later): int { return $later; } }
function mk(string $n): array { return [new V($n)]; }
function txt(string $t): array { return [$t . "!"]; }
function later(): int { echo "later "; throw new RuntimeException("x"); }
function f(string $t, int $later): void {}
$o = new M;
try { $o->m(...mk("a"), later: later()); } catch (RuntimeException $e) { echo "1\n"; }
unset($e);
try { $k = new M(...mk("b"), b: later()); } catch (RuntimeException $e) { echo "2\n"; }
unset($e);
try { f(...txt("abc" . $argc), later: later()); } catch (RuntimeException $e) { echo "3\n"; }
unset($e);
"#,
        "later [da]1\nlater [db]2\nlater 3\n",
    );
}

/// An abandoned call releases its bound values from first to last, and a builtin's surplus value
/// lives until the later arguments are evaluated and the surplus is refused.
#[test]
fn test_runtime_spread_abandoned_call_releases_values_in_order() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
class Q {
    public function __construct(public string $n, public bool $fail = false) {}
    public function __destruct() { echo "~", $this->n, " "; if ($this->fail) { throw new RuntimeException($this->n); } }
}
class M { function m(mixed $a, mixed $b, mixed $c = 1): void { echo "called "; } }
function src(): array { throw new RuntimeException("source"); }
function say(string $m): array { echo $m, " "; return []; }
function t(callable $f): void { try { $f(); } catch (Throwable $e) { while ($e) { echo "<", get_class($e), " "; $e = $e->getPrevious(); } } echo "\n"; }
t(function () { (new M)->m(...[new Q("a", true), new Q("b", true)], ...src()); });
t(function () { (new M)->m(...[new Q("c")], ...[new Q("d")], ...src()); });
t(function () { mb_strlen(...["x", "UTF-8", new Q("e", true)], ...say("later")); });
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        "~a ~b <RuntimeException <RuntimeException <RuntimeException \n~c ~d <RuntimeException \nlater ~e <RuntimeException <ArgumentCountError \n"
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A `mixed` value that is neither an array nor a `Traversable` is refused before the later
/// arguments and the call, even when every parameter has a default.
#[test]
fn test_runtime_spread_refuses_values_that_cannot_be_unpacked() {
    assert_clean(
        r#"
class T { function __destruct() { echo "[d]"; } }
class M { function run(int $n = 1): string { return "run$n"; } static function st(int $n = 1): string { return "st$n"; } }
class K { public string $s; function __construct(int $n = 1) { $this->s = "new$n"; } }
function fu(int $n = 1): string { return "fu$n"; }
function say(): array { echo "later "; return []; }
function gen(): Generator { yield 5; }
function m(mixed $a): string { return (new M)->run(...$a, ...say()); }
function s(mixed $a): string { return M::st(...$a); }
function k(mixed $a): string { return (new K(...$a))->s; }
function f(mixed $a): string { return fu(...$a); }
t("m", fn() => m(7)); t("m", fn() => m(null)); t("m", fn() => m("x")); t("m", fn() => m(new T)); t("m", fn() => m([3])); t("m", fn() => m(gen()));
t("s", fn() => s(1.5)); t("s", fn() => s([])); t("k", fn() => k(7)); t("k", fn() => k(new ArrayIterator([4]))); t("f", fn() => f(7)); t("f", fn() => f([2]));
"#,
        r#"m TypeError: Only arrays and Traversables can be unpacked, int given
m TypeError: Only arrays and Traversables can be unpacked, null given
m TypeError: Only arrays and Traversables can be unpacked, string given
m [d]TypeError: Only arrays and Traversables can be unpacked, T given
m later run3
m later run5
s TypeError: Only arrays and Traversables can be unpacked, float given
s st1
k TypeError: Only arrays and Traversables can be unpacked, int given
k new4
f TypeError: Only arrays and Traversables can be unpacked, int given
f fu2
"#,
    );
}

/// A `Traversable` is read as PHP reads it (`current()`, then `key()`), and a key that is neither
/// an integer nor a string is refused before the later arguments and the call.
#[test]
fn test_runtime_spread_refuses_invalid_iterator_keys() {
    assert_clean(
        r#"
class It implements Iterator {
    private int $i = 0;
    public function __construct(private array $k, private array $v) {}
    public function current(): mixed { echo "c"; return $this->v[$this->i]; }
    public function key(): mixed { echo "k"; return $this->k[$this->i]; }
    public function next(): void { echo "n"; $this->i++; }
    public function valid(): bool { return $this->i < count($this->k); }
    public function rewind(): void {}
}
class Q { public function __construct(public string $n) {} public function __destruct() { echo "~", $this->n, " "; } }
class M { function run(mixed $a = 1, mixed $b = 2): string { return " run " . json_encode([$a, $b]); } static function st(int $a, int $b = 5): string { return " st$a,$b"; } }
class K { public string $s; function __construct(mixed $a = 1) { $this->s = " new" . json_encode($a); } }
function say(): array { echo " later"; return []; }
function gen(mixed $k, mixed $v): Generator { yield $k => $v; }
function m(mixed $x): string { return (new M)->run(...$x, ...say()); }
function s(mixed $x): string { return M::st(...$x); }
function k(mixed $x): string { return (new K(...$x))->s; }
t("m", fn() => m(new It([1.5], ["v"]))); t("m", fn() => m(new It([null], ["v"]))); t("m", fn() => m(new It(["b", 1.5], [1, 2])));
t("m", fn() => m(new It([7, -3], [1, 2]))); t("m", fn() => m(new It(["b"], ["v"]))); t("m", fn() => m(new It(["0"], ["v"])));
t("m", fn() => m(new It([0, 1.5], [new Q("p"), new Q("q")]))); t("m", fn() => m(gen(new Q("key"), 1)));
t("s", fn() => s(new It([true], [1]))); t("s", fn() => s(new It([4], [1]))); t("k", fn() => k(new It([[]], [1]))); t("k", fn() => k(gen(0, 3)));
"#,
        r#"m ckError: Keys must be of type int|string during argument unpacking
m ckError: Keys must be of type int|string during argument unpacking
m cknckError: Keys must be of type int|string during argument unpacking
m cknckn later run [1,2]
m ckn later run [1,"v"]
m ckError: Unknown named parameter $0
m cknck~p ~q Error: Keys must be of type int|string during argument unpacking
m ~key Error: Keys must be of type int|string during argument unpacking
s ckError: Keys must be of type int|string during argument unpacking
s ckn st1,5
k ckError: Keys must be of type int|string during argument unpacking
k  new3
"#,
    );
}

/// Scalar unions, `iterable` and `callable` parameters are checked at their turn: before a later
/// default, a later parameter's type and a later missing parameter. An `iterable` refuses a
/// scalar, whose bits the callee would otherwise read as a pointer.
#[test]
fn test_runtime_spread_checks_unions_iterables_and_callables_in_order() {
    assert_clean(
        r#"
class M {
    function un(int|string $a, int $b = 1 % 0): string { return "$a$b"; }
    function nu(?int $a, int $b): string { return json_encode([$a, $b]); }
    function it(iterable $a, int $b = 0): string { $s = ""; foreach ($a as $v) { $s .= $v; } return $s . $b; }
    static function ni(?iterable $a, int $b = 0): string { return ($a === null ? "null" : "set") . $b; }
    function cb(callable $f, int $b = 1): string { return $f($b); }
    function nc(?callable $f, int $b): string { return ($f === null ? "none" : $f($b)); }
}
class K { public string $r; function __construct(iterable $a, callable $f, int|string $u) { $this->r = $f(2) . $u; } }
function gen(): Generator { yield "x"; yield "y"; }
function tag(int $x): string { return "tag$x"; }
function un(array $x): string { return (new M)->un(...$x); }
function nu(array $x): string { return (new M)->nu(...$x); }
function it(array $x): string { return (new M)->it(...$x); }
function ni(array $x): string { return M::ni(...$x); }
function cb(array $x): string { return (new M)->cb(...$x); }
function nc(array $x): string { return (new M)->nc(...$x); }
function k(array $x): string { return (new K(...$x))->r; }
$c = fn(int $x): string => "c$x";
t("un", fn() => un([[]])); t("un", fn() => un([null, "z"])); t("un", fn() => un(["s", 2]));
t("nu", fn() => nu([[], "z"])); t("nu", fn() => nu([[]])); t("nu", fn() => nu([null, 2])); t("nu", fn() => nu([4, 2]));
t("it", fn() => it([5, "z"])); t("it", fn() => it([null])); t("it", fn() => it([[1, 2], 3])); t("it", fn() => it([gen()])); t("it", fn() => it([new ArrayIterator([4, 5])]));
t("ni", fn() => ni(["s"])); t("ni", fn() => ni([null])); t("ni", fn() => ni([[]]));
t("cb", fn() => cb(["nope", "z"])); t("cb", fn() => cb(["tag", 6])); t("cb", fn() => cb([$c]));
t("nc", fn() => nc([5])); t("nc", fn() => nc([null, 1])); t("nc", fn() => nc([$c, 9]));
t("k", fn() => k([1, 2, []])); t("k", fn() => k([[1], 2, []])); t("k", fn() => k([[1], $c, []])); t("k", fn() => k([[1], $c, "u"]));
"#,
        r#"un TypeError: M::un(): Argument #1 ($a) must be of type string|int, array given, called in F on line 13
un TypeError: M::un(): Argument #1 ($a) must be of type string|int, null given, called in F on line 13
un s2
nu TypeError: M::nu(): Argument #1 ($a) must be of type ?int, array given, called in F on line 14
nu TypeError: M::nu(): Argument #1 ($a) must be of type ?int, array given, called in F on line 14
nu [null,2]
nu [4,2]
it TypeError: M::it(): Argument #1 ($a) must be of type Traversable|array, int given, called in F on line 15
it TypeError: M::it(): Argument #1 ($a) must be of type Traversable|array, null given, called in F on line 15
it 123
it xy0
it 450
ni TypeError: M::ni(): Argument #1 ($a) must be of type Traversable|array|null, string given, called in F on line 16
ni null0
ni set0
cb TypeError: M::cb(): Argument #1 ($f) must be of type callable, string given, called in F on line 17
cb tag6
cb c1
nc TypeError: M::nc(): Argument #1 ($f) must be of type ?callable, int given, called in F on line 18
nc none
nc c9
k TypeError: K::__construct(): Argument #1 ($a) must be of type Traversable|array, int given, called in F on line 19
k TypeError: K::__construct(): Argument #2 ($f) must be of type callable, int given, called in F on line 19
k TypeError: K::__construct(): Argument #3 ($u) must be of type string|int, array given, called in F on line 19
k c2u
"#,
    );
}

/// `strict_types=1` refuses an unpacked numeric string and a `Stringable`, but still widens
/// `int` to `float`.
#[test]
fn test_method_runtime_spread_strict_types() {
    let out = compile_and_run(
        r#"<?php
declare(strict_types=1);
class M { function two(int $a, string $b = "d") { return $a . $b; } static function f(float $a) { return $a + 0.5; } }
function two(M $m, array $a) { return $m->two(...$a); }
function f(array $a) { return M::f(...$a); }
echo two(new M, [1]), f([2]), "\n";
foreach ([["1"], [1, 2]] as $a) {
    try { echo two(new M, $a); } catch (TypeError $e) { echo substr($e->getMessage(), 0, 58), "\n"; }
}
"#,
    );
    assert_eq!(
        out,
        "1d2.5\nM::two(): Argument #1 ($a) must be of type int, string giv\nM::two(): Argument #2 ($b) must be of type string, int giv\n"
    );
}
