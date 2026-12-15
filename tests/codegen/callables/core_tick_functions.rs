//! Purpose:
//! End-to-end tests for `declare(ticks=N)`, `register_tick_function()` and
//! `unregister_tick_function()`.
//!
//! Called from:
//! - `cargo test --test codegen_tests_core test_core_tick_functions_`.
//!
//! Key details:
//! - Expected output was taken from PHP 8.5 (`php:8.5-cli`). PHP 8.6.0-dev differs for an
//!   assignment followed by a tick-less statement, so 8.5 is the reference.
//! - php-src emits a tick after every statement of `declare(ticks=N)` code except labels, empty
//!   statements, blocks, file-level declarations and `use`/`namespace`, and skips it when the
//!   statement already ends with one (an `if` whose last branch ends with a statement, a jump).

use crate::support::*;

/// Verifies which statements tick: expressions, control structures, lists, declarations and
/// the statements php-src's double-tick check leaves without a tick of their own.
#[test]
fn test_core_tick_functions_tick_after_each_tickable_statement() {
    let out = compile_and_run(
        r#"<?php
declare(ticks=1);
function t() { echo "T "; }
register_tick_function('t');
echo "\n1:"; if (false) { echo "x"; }
echo "\n2:"; if (true) { echo "x"; } else { echo "y"; }
echo "\n3:"; $i = 0; while ($i < 2) { $i++; }
echo "\n4:"; for ($i = 0; $i < 1; $i++) { echo "f"; }
echo "\n5:"; foreach ([1] as $v) { echo "v"; }
echo "\n6:"; switch ($i) { case 1: echo "s"; break; }
echo "\n7:"; try { echo "try"; } catch (Exception $e) { echo "c"; }
echo "\n8:"; try { echo "try"; } finally { echo "fin"; }
echo "\n9:"; function g() { echo "g"; }
echo "\n10:"; class K {}
echo "\n11:"; class L extends M {} class M {}
echo "\n12:"; const Q = 1;
echo "\n13:"; { echo "blk"; }
echo "\n14:"; ;
echo "\n15:"; unset($i);
echo "\n16:"; g();
echo "\n17:"; static $s = 1;
echo "\n18:"; global $gg;
echo "\n19:"; do { echo "d"; } while (false);
echo "\n20:"; $f = function () { echo "cl"; }; $f();
echo "\n21:"; $h = fn() => print("ar"); $h();
echo "\n22:"; ?>html<?php
echo "\n23:"; echo match (1) { 1 => "m" };
echo "\n24:"; if (false) { } elseif (true) { echo "ei"; }
echo "\n25:"; goto lbl; echo "skip"; lbl: echo "lbl";
echo "\n26:"; switch (2) { case 1: echo "a"; default: echo "def"; }
echo "\n27:"; while (false) {}
echo "\n28:"; if (true) echo "ns";
echo "\n29:"; try { throw new Exception(); } catch (Exception $e) { echo "caught"; }
echo "\nend\n";
"#,
    );
    assert_eq!(
        out,
        "T \n1:T \n2:T xT \n3:T T T T T \n4:T fT T \n5:T vT T \n6:T sT \n7:T tryT \n\
         8:T tryT finT T \n9:T \n10:T \n11:T \n12:T T \n13:T blkT \n14:T \n15:T T \n16:T gT T \n\
         17:T T \n18:T T \n19:T dT T \n20:T T clT T \n21:T T arT \n22:T htmlT \n23:T mT \n\
         24:T eiT \n25:T lblT \n26:T defT \n27:T T \n28:T nsT \n29:T caughtT \nend\nT "
    );
}

/// Verifies that a `for` clause gets no tick of its own while a closure written in its
/// initializer or update still ticks after each statement of its body.
#[test]
fn test_core_tick_functions_tick_inside_closures_of_for_clauses() {
    let out = compile_and_run(
        r#"<?php
declare(ticks=1);
function t() { echo "T "; }
register_tick_function('t');
echo "\n1:"; for ($f = function () { echo "body "; }; false;) {}
echo "\n2:"; $f();
echo "\n3:"; for ($i = 0; $i < 1; $i++, $g = function () { echo "update "; }) {}
echo "\n4:"; $g();
echo "\nend\n";
"#,
    );
    assert_eq!(out, "T \n1:T T \n2:T body T T \n3:T T \n4:T update T T \nend\nT ");
}

/// Verifies per-item ticks of `global`, `static` and `unset` lists, namespaced callbacks, and a
/// program that declares ticks without any tick function.
#[test]
fn test_core_tick_functions_tick_per_list_item_and_without_functions() {
    let out = compile_and_run(
        r#"<?php
namespace N {
function t() { echo "T "; }
register_tick_function('N\t');
declare(ticks=1);
echo "\n1:";
global $a, $b;
echo "\n2:";
static $c, $d;
echo "\n3:";
unset($a, $b);
echo "\n4:";
function inner() { echo "in "; }
echo "\n5:";
class K {}
echo "\n6:";
unregister_tick_function('N\t');
$x = 1;
$x++;
echo "|done";
}
"#,
    );
    assert_eq!(out, "T \n1:T T T \n2:T T T \n3:T T T \n4:T \n5:T \n6:T |done");
}

/// Verifies the statement form lasting to the end of the file across a function body, the
/// block form, `ticks=N` sharing one counter, `ticks=0`, and a string directive value.
#[test]
fn test_core_tick_functions_declare_scopes_and_intervals() {
    let out = compile_and_run(
        r#"<?php
function t() { echo "T "; }
function counter() { static $n = 0; echo "c", ++$n, " "; }
register_tick_function('t');
function f() { declare(ticks=1); echo "f "; }
f();
echo "\n1:";
$x = 1;
echo "\n2:";
function g() { echo "g "; }
g();
echo "\n3:";
unregister_tick_function('t');
declare(ticks=3) {
    echo "\nH:";
    register_tick_function('counter');
    $a = 1; $a = 2; $a = 3; $a = 4; $a = 5; $a = 6; $a = 7;
}
declare(ticks=2) { echo "\nI:"; $a = 1; $a = 2; $a = 3; }
echo "\nJ:";
declare(ticks=0) { $a = 1; $a = 2; }
declare(ticks="2") { echo "\nK:"; $a = 1; $a = 2; $a = 3; }
echo "\nend\n";
"#,
    );
    assert_eq!(
        out,
        "T f T T \n1:T T \n2:T g T T \n3:T \nH:c1 c2 c3 \nI:c4 c5 \nJ:c6 c7 \nK:c8 c9 \nend\nc10 "
    );
}

/// Verifies that a `declare(ticks=1);` opening a function, closure, method or generator body
/// ticks while ticks are already on, also after `;`, a label or `{}` and inside a standalone
/// block or a `declare` block, and that a later one, or a second one, does not.
#[test]
fn test_core_tick_functions_declare_opening_a_body_ticks_like_php() {
    let out = compile_and_run(
        r#"<?php
declare(ticks=1);
function t() { echo "t "; }
register_tick_function('t');
function f($p) { declare(ticks=1); echo "f$p "; }
f(1); echo "\n";
function g() { ; declare(ticks=1); echo "g "; }
g(); echo "\n";
function h() { { declare(ticks=1); } echo "h "; }
h(); echo "\n";
function i() { declare(ticks=1) { declare(ticks=1); } echo "i "; }
i(); echo "\n";
function j() { $x = 1; declare(ticks=1); echo "j "; }
j(); echo "\n";
function k() { declare(ticks=0); declare(ticks=1); echo "k "; }
k(); echo "\n";
function l() { {} declare(ticks=1); echo "l "; }
l(); echo "\n";
class C { function m() { declare(ticks=1); echo "m "; } }
(new C)->m(); echo "\n";
$c = function () { declare(ticks=1); echo "c "; };
$c(); echo "\n";
function gen() { declare(ticks=1); yield 1; yield 2; }
foreach (gen() as $v) echo $v; echo "\n";
function lab() { a: declare(ticks=1); echo "lab "; }
lab(); echo "\n";
function twice() { declare(ticks=1); declare(ticks=1); echo "w "; }
twice(); echo "\n";
"#,
    );
    assert_eq!(
        out,
        "t t f1 t t \nt t g t t \nt t h t t \nt t i t t \nt t j t t \nt t k t t \nt t l t t \n\
         t t m t t \nt t t c t t \nt t 1t t 2t t t \nt t lab t t \nt t w t t \nt "
    );
}

/// Verifies a `ticks` value wider than the opcode's 32-bit operand: any nonzero value turns
/// ticks on, an integer string keeps its exact value, and the interval is the value narrowed
/// to 32 bits, so `4294967296` and `"9007199254740993"` tick after every statement,
/// `"9007199254740995"` every third, and the capped `"99999999999999999999"` never here.
#[test]
fn test_core_tick_functions_narrow_wide_values_like_php() {
    let out = compile_and_run(
        r#"<?php
register_tick_function(function () { echo "t"; });
declare(ticks=4294967296) { $a = 1; $b = 2; echo "|"; }
echo "\n";
declare(ticks="9007199254740993") { $a = 1; $b = 2; echo "|"; }
echo "\n";
declare(ticks="9007199254740995") { $a = 1; $b = 2; $c = 3; $d = 4; $e = 5; $f = 6; echo "|"; }
echo "\n";
declare(ticks="99999999999999999999") { $a = 1; $b = 2; echo "|"; }
echo "\n";
"#,
    );
    assert_eq!(out, "tt|t\ntt|t\ntt|\n|\n");
}

/// Verifies registration with arguments, case-insensitive removal of the first match, removal
/// by object method and static method, and closures matching only themselves.
#[test]
fn test_core_tick_functions_register_and_unregister_match_like_php() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function a($x = "-") { echo "a$x "; }
function b() { echo "b "; }
class O { function m() { echo "m "; } static function s() { echo "s "; } }
declare(ticks=1) {
    var_dump(register_tick_function('a', 1));
    register_tick_function('a', 2);
    register_tick_function('b');
    echo "\n1:";
    unregister_tick_function('A');
    echo "\n2:";
    $o = new O;
    register_tick_function([$o, 'm']);
    register_tick_function('O::s');
    echo "\n3:";
    unregister_tick_function([$o, 'm']);
    unregister_tick_function(['O', 's']);
    echo "\n4:";
    $c = function () { echo "c "; };
    register_tick_function($c);
    unregister_tick_function(function () { echo "c "; });
    echo "\n5:";
    unregister_tick_function($c);
}
echo "\n6:";
try { register_tick_function('nope'); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { unregister_tick_function('nope'); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
var_dump(unregister_tick_function('b'));
unregister_tick_function('a');
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        "bool(true)\na1 a1 a2 a1 a2 b \n1:a1 a2 b a2 b \n2:a2 b a2 b a2 b m a2 b m s \n\
         3:a2 b m s a2 b s a2 b \n4:a2 b a2 b a2 b c a2 b a2 b c a2 b \n5:a2 b c a2 b a2 b \n\
         6:register_tick_function(): Argument #1 ($callback) must be a valid callback, function \"nope\" not found or invalid function name\n\
         unregister_tick_function(): Argument #1 ($callback) must be a valid callback, function \"nope\" not found or invalid function name\n\
         NULL\n"
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies php-src's `zend_fcc_equals()` across callable forms: a first-class callable is a
/// Closure object equal only to itself, a class name keeps its called class, an invokable object
/// is not its `__invoke` array, and receivers and method names compare like PHP.
#[test]
fn test_core_tick_functions_unregister_compares_callables_like_zend_fcc_equals() {
    let out = compile_and_run(
        r#"<?php
function a() { echo "a "; }
class P { static function s() { echo static::class, " "; } function m() { echo "m "; } function __invoke() { echo "inv "; } }
class C extends P {}
$o = new P;
declare(ticks=1) {
    echo "\n1:";
    register_tick_function(a(...));
    unregister_tick_function(a(...));
    echo "\n2:";
    unregister_tick_function('a');
    echo "\n3:";
    $f = a(...);
    unregister_tick_function($f);
    echo "\n4:";
    register_tick_function($f);
    unregister_tick_function($f);
    echo "\n5:";
    register_tick_function(['C', 's']);
    unregister_tick_function(['P', 's']);
    echo "\n6:";
    unregister_tick_function('c::S');
    echo "\n8:";
    register_tick_function($o);
    unregister_tick_function([$o, '__invoke']);
    echo "\n9:";
    register_tick_function([$o, 'm']);
    unregister_tick_function([new P, 'm']);
    echo "\n10:";
    unregister_tick_function([$o, 'M']);
    echo "\n11:";
}
"#,
    );
    assert_eq!(
        out,
        "\n1:a a \n2:a a \n3:a a a \n4:a a a a \n5:a a C a C \n6:a C a \n8:a a inv a inv \n\
         9:a inv a inv m a inv m \n10:a inv m a inv \n11:a inv "
    );
}

/// Verifies that an invokable object matches only itself and not its `__invoke` array, that a
/// first-class method and `Closure::fromCallable()` are Closures equal only to themselves, and
/// that a builtin's name matches in any case.
#[test]
fn test_core_tick_functions_unregister_invokables_closures_and_builtins() {
    let out = compile_and_run(
        r#"<?php
class P { function __invoke() { echo "inv "; } function m() { echo "m "; } }
$o = new P; $o2 = new P;
declare(ticks=1) {
    echo "\n1:";
    register_tick_function($o);
    unregister_tick_function($o2);
    echo "\n2:";
    unregister_tick_function($o);
    echo "\n3:";
    register_tick_function([$o, '__invoke']);
    unregister_tick_function($o);
    echo "\n4:";
    unregister_tick_function([$o, '__INVOKE']);
    echo "\n5:";
    $m = $o->m(...);
    register_tick_function($m);
    unregister_tick_function([$o, 'm']);
    echo "\n6:";
    unregister_tick_function($m);
    echo "\n7:";
    register_tick_function('strlen', 'abc');
    unregister_tick_function('STRLEN');
    echo "\n8:";
    $cl = Closure::fromCallable('strlen');
    register_tick_function($cl, 'xy');
    unregister_tick_function('strlen');
    echo "\n9:";
    unregister_tick_function($cl);
    echo "\n10:";
}
"#,
    );
    assert_eq!(
        out,
        "\n1:inv inv \n2:inv \n3:inv inv \n4:inv \n5:m m \n6:m \n7:\n8:\n9:\n10:"
    );
}

/// Verifies php-src's `TypeError` reasons for values that are not callable, the
/// `ArgumentCountError` `zend_parse_parameters()` raises for a string key in the spread
/// arguments, and the `callback:` name and integer-keyed spreads, which are accepted.
#[test]
fn test_core_tick_functions_reject_invalid_callbacks_and_named_arguments() {
    let out = compile_and_run(
        r#"<?php
class Tk { public function run(): void {} }
function f(...$a) { echo count($a), " "; }
foreach (['Tk::nope', 'Nope::x', [1, 'x'], ['Tk', 2], [new Tk(), 'nope'], [1], 42, null] as $bad) {
    try {
        register_tick_function($bad);
    } catch (TypeError $e) {
        echo substr($e->getMessage(), 76), "\n";
    }
    try {
        unregister_tick_function($bad);
    } catch (TypeError $e) {
        echo substr($e->getMessage(), 78), "\n";
    }
}
$named = ['k' => 1];
try {
    register_tick_function('f', ...$named);
} catch (Error $e) {
    echo get_class($e), ": ", $e->getMessage(), "\n";
}
declare(ticks=1) {
    register_tick_function(callback: 'f');
    register_tick_function('f', ...[5 => 'a', 9 => 'b']);
    echo "\n";
}
unregister_tick_function('f');
unregister_tick_function('f');
echo "done\n";
"#,
    );
    assert_eq!(
        out,
        "class Tk does not have a method \"nope\"\nclass Tk does not have a method \"nope\"\n\
         class \"Nope\" not found\nclass \"Nope\" not found\n\
         first array member is not a valid class name or object\n\
         first array member is not a valid class name or object\n\
         second array member is not a valid method\nsecond array member is not a valid method\n\
         class Tk does not have a method \"nope\"\nclass Tk does not have a method \"nope\"\n\
         array callback must have exactly two members\n\
         array callback must have exactly two members\nno array or string given\n\
         no array or string given\nno array or string given\nno array or string given\n\
         ArgumentCountError: register_tick_function() does not accept unknown named parameters\n\
         0 0 2 \n0 2 done\n"
    );
}

/// Verifies tick functions registered or removed while the list runs, an exception escaping a
/// tick function, and php-src's `Error` for removing the running function, which still removes
/// a later duplicate.
#[test]
fn test_core_tick_functions_change_and_throw_while_running() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
function adder() { echo "adder "; register_tick_function('late'); }
function late() { echo "late "; }
function thrower() { echo "thrower "; throw new Exception("boom"); }
function after() { echo "after "; }
function remover() { echo "remover "; unregister_tick_function('victim'); }
function victim() { echo "victim "; }
function selfish() {
    static $n = 0;
    $n++;
    echo "s$n ";
    if ($n === 1) {
        try { unregister_tick_function('selfish'); } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), " "; }
    }
}
declare(ticks=1) {
    echo "\nE:";
    register_tick_function('adder');
    echo "\nE2:";
}
unregister_tick_function('adder');
unregister_tick_function('late'); unregister_tick_function('late');
declare(ticks=1) {
    echo "\nF:";
    try {
        register_tick_function('thrower');
        register_tick_function('after');
        echo "never? ";
    } catch (Exception $e) { unregister_tick_function('thrower'); echo "caught " . $e->getMessage() . " "; }
}
unregister_tick_function('after');
declare(ticks=1) {
    echo "\nG:";
    register_tick_function('remover');
    register_tick_function('victim');
    echo "\nG2:";
}
unregister_tick_function('remover');
register_tick_function('selfish');
register_tick_function('selfish');
declare(ticks=1) { echo "\n1:"; }
declare(ticks=1) { echo "\n2:"; }
unregister_tick_function('selfish');
echo "\n";
"#,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        "\nE:adder late \nE2:adder late late \nF:thrower caught boom \nG:remover remover \n\
         G2:remover \n\
         1:s1 Error: Registered tick function cannot be unregistered while it is being executed \n\
         2:s2 \n"
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies ticks in methods, generators and shutdown functions, an exception escaping a tick
/// function into the ticking statement, and eval'd code starting with ticks off.
#[test]
fn test_core_tick_functions_run_in_every_context() {
    let out = compile_and_run(
        r#"<?php
function first() { echo "first "; throw new Exception("boom"); }
function second() { echo "second "; }
function t() { echo "T "; }
register_tick_function('first');
register_tick_function('second');
echo "\nA:";
try {
    declare(ticks=1) { $x = 1; }
} catch (Exception $e) { echo "caught "; }
unregister_tick_function('first');
unregister_tick_function('second');
echo "\nB:";
register_tick_function('t');
eval('echo "in eval "; $y = 1;');
echo "\nC:";
declare(ticks=1) {
    eval('echo "eval inside "; $y = 3;');
}
echo "\nD:";
class W { function m() { declare(ticks=1) { echo "m "; } } }
(new W)->m();
echo "\nE:";
declare(ticks=1) {
    function gen() { yield 1; echo "g "; yield 2; }
    foreach (gen() as $v) { echo "v$v "; }
}
echo "\nF:";
register_shutdown_function(function () { declare(ticks=1) { echo "shutdown "; } });
echo "\nend\n";
"#,
    );
    assert_eq!(
        out,
        "\nA:first caught \nB:in eval \nC:eval inside T \nD:m T \nE:T v1 T T g T v2 T T T \nF:\n\
         end\nshutdown T "
    );
}

/// Verifies that a tick dispatches pending PCNTL signals, which without ticks wait for an
/// explicit dispatch.
#[test]
fn test_core_tick_functions_dispatch_pending_signals() {
    let out = compile_and_run(
        r#"<?php
declare(ticks=1);
pcntl_signal(SIGUSR1, function () { echo "signal\n"; });
echo "before\n";
posix_kill(getmypid(), SIGUSR1);
echo "after\n";
"#,
    );
    assert_eq!(out, "before\nsignal\nafter\n");
}

/// Verifies the owners of tick functions are released like php-src's: a removed entry whose
/// argument's destructor throws still releases its callable, and at the end of the script the
/// objects only the list keeps alive are destructed after the script's own, including one a
/// destructor registers while the list is released.
#[test]
fn test_core_tick_functions_release_their_owners() {
    let out = compile_and_run(
        r#"<?php
class Loud { function __construct(public string $n) {} function __destruct() { echo "destruct {$this->n}\n"; } function m() {} }
class Boom { function __destruct() { throw new Exception("boom"); } }
class Reg { function __destruct() { echo "reg destruct\n"; register_tick_function('noop', new Loud("late")); } }
function noop(...$args) {}
$r = new Loud("receiver");
register_tick_function([$r, 'm'], new Boom);
try { unregister_tick_function([$r, 'm']); } catch (Exception $e) { echo "caught ", $e->getMessage(), "\n"; }
unset($e);
echo "unset\n";
unset($r);
register_tick_function('noop', new Loud("held"));
register_tick_function('noop', new Reg);
register_shutdown_function(function () { echo "shutdown\n"; });
$local = new Loud("local");
echo "end\n";
"#,
    );
    assert_eq!(
        out,
        "caught boom\nunset\ndestruct receiver\nend\nshutdown\ndestruct local\ndestruct held\n\
         reg destruct\ndestruct late\n"
    );
}
