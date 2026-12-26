//! Purpose:
//! End-to-end codegen tests for statically bound calls to an abstract static method, and for
//! builtin callbacks that name one.
//!
//! Called from:
//! - `cargo test --test codegen_tests_oop` through the OOP test module.
//!
//! Key details:
//! - `A::s()`, `self::s()` and `parent::s()` used to reference the missing body's symbol, so the
//!   program did not link. `[static::class, 's']` callbacks used to abort at run time.
//! - `call_user_func*()` rejects its callback before evaluating the other arguments, other
//!   builtins after. Expected output is copied from PHP.

use super::*;

/// Declarations shared by the fixtures: `arg()` marks argument evaluation and `show()` prints a
/// result or the class and message of what was thrown.
const PRELUDE: &str = r#"<?php
function arg(mixed $v): mixed { echo "[arg]"; return $v; }
function show(string $label, callable $f): void {
    echo $label, " ";
    try { echo json_encode($f()), "\n"; } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
}
"#;

/// Compiles `PRELUDE` followed by `source` and returns its output.
fn run(source: &str) -> String {
    compile_and_run(&format!("{PRELUDE}{source}"))
}

/// Verifies the reported program: a named class, `self::` and `parent::` all throw a catchable
/// `Error`.
#[test]
fn test_statically_bound_abstract_static_calls_throw() {
    let out = compile_and_run(
        r#"<?php
abstract class A { abstract static function s(string $x): string; static function viaSelf() { return self::s("w"); } }
class B extends A { static function s(string $x): string { return $x; } static function p() { return parent::s("q"); } }
foreach ([1,2,3] as $i) { try { echo match($i) { 1 => A::s("x"), 2 => B::viaSelf(), 3 => B::p() }, "\n"; } catch (Error $e) { echo $e->getMessage(), "\n"; } }
"#,
    );
    assert_eq!(out, "Cannot call abstract method A::s()\n".repeat(3));
}

/// Verifies that no argument runs, that the message names the declaration, and that `$this`, a
/// `__callStatic()`, by-reference parameters, named arguments and spreads change nothing.
#[test]
fn test_statically_bound_abstract_static_error_shapes() {
    let out = run(r#"
interface I { static function Ifc(string $x): string; }
trait T { abstract static function tr(); static function viaTrait() { return self::tr(); } }
abstract class A implements I {
    use T;
    abstract static function Sm(string $x): string;
    abstract static function ref(int &$x): void;
    static function viaRef() { $i = 1; self::ref($i); return $i; }
}
abstract class R { abstract static function &cell(): array; }
abstract class M extends A { static function __callStatic($n, $a) { return "magic"; } }
class B extends M {
    static function Sm(string $x): string { return $x; }
    static function ifc(string $x): string { return $x; }
    static function tr() { return "tr"; }
    static function ref(int &$x): void { $x++; }
    function withThis() { return parent::sm(arg("q")); }
}
show("own", fn() => B::sm(arg("x")));
show("named", fn() => A::sm(arg("x")));
show("inherited", fn() => M::sm(arg("x")));
show("this", fn() => (new B)->withThis());
show("interface", fn() => M::ifc(arg("x")));
show("trait", fn() => B::viaTrait());
show("by-ref", fn() => B::viaRef());
show("by-ref result", function() { $r =& R::cell(); return $r; });
show("named-arg", fn() => A::sm(x: arg("x")));
show("spread", fn() => A::sm(...arg(["x"])));
try { A::sm("unused"); echo "not reached\n"; } catch (Error $e) { echo $e->getLine(), "\n"; }
"#);
    assert_eq!(
        out,
        "own [arg]\"x\"\n\
         named Error: Cannot call abstract method A::Sm()\n\
         inherited Error: Cannot call abstract method A::Sm()\n\
         this Error: Cannot call abstract method A::Sm()\n\
         interface Error: Cannot call abstract method I::Ifc()\n\
         trait Error: Cannot call abstract method A::tr()\n\
         by-ref Error: Cannot call abstract method A::ref()\n\
         by-ref result Error: Cannot call abstract method R::cell()\n\
         named-arg Error: Cannot call abstract method A::Sm()\n\
         spread Error: Cannot call abstract method A::Sm()\n\
         35\n"
    );
}

/// Verifies creating a callable from a statically bound receiver, and calling a literal callable
/// array or string, throw the same `Error`.
#[test]
fn test_statically_bound_abstract_static_callables_throw() {
    let out = run(r#"
abstract class A {
    abstract static function s(string $x): string;
    static function made() { $f = self::s(...); echo "made"; return $f("x"); }
    static function mapped() { return array_map(self::s(...), ["a"]); }
    static function late() { return [static::class, "s"](arg("x")); }
}
class B extends A {
    static function s(string $x): string { return $x; }
    static function up() { $f = parent::s(...); return $f("x"); }
}
show("self", fn() => B::made());
show("map", fn() => B::mapped());
show("parent", fn() => B::up());
show("named", function() { $f = A::s(...); return $f("x"); });
show("array", fn() => ["A", "s"](arg("x")));
show("string", function() { $f = "A::s"; return $f(arg("x")); });
show("late B", fn() => B::late());
show("late A", fn() => A::late());
"#);
    let error = "Error: Cannot call abstract method A::s()\n";
    assert_eq!(
        out,
        format!(
            "self {error}map {error}parent {error}named {error}array {error}string {error}\
             late B [arg]\"x\"\nlate A {error}"
        )
    );
}

/// Verifies `[static::class, 's']` callbacks: the concrete called class runs its method, the
/// abstract one raises php-src's `TypeError` at the point each builtin validates its callback.
/// That message names the class the callback selects (`M`), not the declaring one.
#[test]
fn test_late_static_class_callbacks_to_abstract_method_throw_type_error() {
    let out = run(r#"
abstract class A {
    abstract static function s(string $x): string;
    static function cuf() { return call_user_func([static::class, "s"], arg("z")); }
    static function cufa() { return call_user_func_array([static::class, "s"], arg(["z"])); }
    static function fwd() { return forward_static_call([static::class, "s"], arg("z")); }
    static function fwda() { return forward_static_call_array([static::class, "s"], arg(["z"])); }
    static function map() { return array_map([static::class, "s"], arg(["a"])); }
    static function mapNamed() { return array_map(array: arg(["a"]), callback: [static::class, "s"]); }
    static function self() { return array_map([self::class, "S"], ["a"]); }
    static function filter() { return array_filter(["a"], [static::class, "s"]); }
}
abstract class M extends A { }
class B extends M { static function s(string $x): string { return $x; } }
show("called class", fn() => M::map()); show("self", fn() => M::self());
show("cuf", fn() => B::cuf()); show("cuf", fn() => A::cuf());
show("cufa", fn() => B::cufa()); show("cufa", fn() => A::cufa());
show("fwd", fn() => B::fwd()); show("fwd", fn() => A::fwd());
show("fwda", fn() => B::fwda()); show("fwda", fn() => A::fwda());
show("map", fn() => B::map()); show("map", fn() => A::map());
show("named", fn() => B::mapNamed()); show("named", fn() => A::mapNamed());
show("filter", fn() => B::filter()); show("filter", fn() => A::filter());
"#);
    let callback = "($callback) must be a valid callback";
    let reason = "cannot call abstract method A::s()\n";
    assert_eq!(
        out,
        format!(
            "called class [arg]TypeError: array_map(): Argument #1 {callback} or null, cannot call abstract method M::s()\n\
             self TypeError: array_map(): Argument #1 {callback} or null, {reason}\
             cuf [arg]\"z\"\ncuf TypeError: call_user_func(): Argument #1 {callback}, {reason}\
             cufa [arg]\"z\"\ncufa TypeError: call_user_func_array(): Argument #1 {callback}, {reason}\
             fwd [arg]\"z\"\nfwd [arg]TypeError: forward_static_call(): Argument #1 {callback}, {reason}\
             fwda [arg]\"z\"\nfwda [arg]TypeError: forward_static_call_array(): Argument #1 {callback}, {reason}\
             map [arg][\"a\"]\nmap [arg]TypeError: array_map(): Argument #1 {callback} or null, {reason}\
             named [arg][\"a\"]\nnamed [arg]TypeError: array_map(): Argument #1 {callback} or null, {reason}\
             filter [\"a\"]\nfilter TypeError: array_filter(): Argument #2 {callback} or null, {reason}"
        )
    );
}

/// Verifies callbacks that always name an abstract method, spelled as an array, a string, a
/// class constant or a local, for each covered builtin.
#[test]
fn test_statically_bound_abstract_callbacks_throw_type_error() {
    let out = run(r#"
abstract class A {
    abstract static function s(string $x): string;
    abstract static function cmp($a, $b): int;
    static function own() { return call_user_func([self::class, "s"], arg("z")); }
}
class B extends A {
    static function s(string $x): string { return $x; }
    static function cmp($a, $b): int { return $a <=> $b; }
    static function up() { return call_user_func([parent::class, "s"], arg("z")); }
}
show("self", fn() => B::own());
show("parent", fn() => B::up());
show("local", function() { $c = ["A", "s"]; return call_user_func($c, arg("z")); });
show("cufa", fn() => call_user_func_array(["A", "s"], arg(["z"])));
show("map", fn() => array_map("A::s", arg(["z"])));
show("filter", fn() => array_filter(arg(["z"]), ["A", "s"]));
show("reduce", fn() => array_reduce([1, 2], ["A", "cmp"], arg(0)));
show("usort", function() { $a = [2, 1]; usort($a, ["A", "cmp"]); return $a; });
show("uasort", function() { $a = [2, 1]; uasort($a, ["A", "cmp"]); return $a; });
show("uksort", function() { $a = [2, 1]; uksort($a, ["A", "cmp"]); return $a; });
show("walk", function() { $a = [2, 1]; array_walk($a, ["A", "cmp"]); return $a; });
show("sorted", function() { $a = [2, 1]; usort($a, ["B", "cmp"]); return $a; });
"#);
    let callback = "($callback) must be a valid callback";
    let s = "cannot call abstract method A::s()\n";
    let cmp = "cannot call abstract method A::cmp()\n";
    assert_eq!(
        out,
        format!(
            "self TypeError: call_user_func(): Argument #1 {callback}, {s}\
             parent TypeError: call_user_func(): Argument #1 {callback}, {s}\
             local TypeError: call_user_func(): Argument #1 {callback}, {s}\
             cufa TypeError: call_user_func_array(): Argument #1 {callback}, {s}\
             map [arg]TypeError: array_map(): Argument #1 {callback} or null, {s}\
             filter [arg]TypeError: array_filter(): Argument #2 {callback} or null, {s}\
             reduce [arg]TypeError: array_reduce(): Argument #2 {callback}, {cmp}\
             usort TypeError: usort(): Argument #2 {callback}, {cmp}\
             uasort TypeError: uasort(): Argument #2 {callback}, {cmp}\
             uksort TypeError: uksort(): Argument #2 {callback}, {cmp}\
             walk TypeError: array_walk(): Argument #2 {callback}, {cmp}\
             sorted [1,2]\n"
        )
    );
}

/// Verifies a callable array or string held by a local or a `mixed` parameter
/// is checked at run time: abstract methods throw where PHP does, everything else runs.
#[test]
fn test_stored_callbacks_to_abstract_method_throw() {
    let out = run(r#"
abstract class A {
    abstract static function Sm(string $x): string;
    static function cuf() { $c = [static::class, "sm"]; return call_user_func($c, arg("z")); }
    static function cufa() { $c = [static::class, "sm"]; return call_user_func_array($c, arg(["z"])); }
    static function map() { $c = [static::class, "sm"]; return array_map($c, arg(["z"])); }
    static function call() { $c = [static::class, "sm"]; return $c(arg("z")); }
    static function text() { $c = static::class . "::sm"; return call_user_func($c, arg("z")); }
    static function passed() { return through([static::class, "sm"]); }
    function onObject() { $c = [static::class, "sm"]; return call_user_func($c, arg("o")); }
}
abstract class M extends A { }
class B extends M { static function Sm(string $x): string { return $x; } }
function through(mixed $c) { return call_user_func($c, arg("p")); }
function direct(mixed $c) { return $c(arg("d")); }
show("cuf", fn() => B::cuf()); show("cuf", fn() => A::cuf()); show("cuf", fn() => M::cuf());
show("cufa", fn() => B::cufa()); show("cufa", fn() => A::cufa());
show("map", fn() => B::map()); show("map", fn() => A::map());
show("call", fn() => B::call()); show("call", fn() => M::call());
show("text", fn() => B::text()); show("text", fn() => A::text());
show("passed", fn() => B::passed()); show("passed", fn() => A::passed());
show("object", fn() => (new B)->onObject());
show("direct", fn() => direct(["B", "sm"])); show("direct", fn() => direct(["\a", "SM"]));
show("direct", fn() => direct("A::sm")); show("direct", fn() => direct("strrev"));
show("closure", fn() => through(fn($x) => $x)); show("name", fn() => through("strrev"));
"#);
    let error = "TypeError: call_user_func(): Argument #1 ($callback) must be a valid callback, cannot call abstract method";
    assert_eq!(
        out,
        format!(
            "cuf [arg]\"z\"\ncuf {error} A::Sm()\ncuf {error} M::Sm()\n\
             cufa [arg]\"z\"\ncufa TypeError: call_user_func_array(): Argument #1 ($callback) must be a valid callback, cannot call abstract method A::Sm()\n\
             map [arg][\"z\"]\nmap [arg]TypeError: array_map(): Argument #1 ($callback) must be a valid callback or null, cannot call abstract method A::Sm()\n\
             call [arg]\"z\"\ncall Error: Cannot call abstract method A::Sm()\n\
             text [arg]\"z\"\ntext {error} A::Sm()\n\
             passed [arg]\"p\"\npassed {error} A::Sm()\n\
             object [arg]\"o\"\n\
             direct [arg]\"d\"\ndirect Error: Cannot call abstract method A::Sm()\n\
             direct Error: Cannot call abstract method A::Sm()\ndirect [arg]\"d\"\n\
             closure [arg]\"p\"\nname [arg]\"p\"\n"
        )
    );
}

/// Verifies the throws release live temporaries and evaluated arguments, run `finally`, and
/// leave a loop and a generator consistent.
#[test]
fn test_statically_bound_abstract_errors_unwind_heap_clean() {
    let out = compile_and_run_with_heap_debug(
        r#"<?php
abstract class A {
    abstract static function s(string $x): string;
    static function map(int $n) { return array_map([static::class, "s"], [str_repeat("m", $n)]); }
}
class B extends A { static function s(string $x): string { return "<$x>"; } }
function loop(int $n): string {
    $o = [];
    for ($i = 0; $i < $n; $i++) {
        try { $o[] = str_repeat("k", $i + 1) . A::s(str_repeat("a", $n)); }
        catch (Error $e) { $o[] = "E$i"; }
        finally { $o[] = "f"; }
        foreach (["A", "B"] as $class) {
            $stored = [$class, "s"];
            try { $o[] = call_user_func($stored, str_repeat("s", $n)); $o[] = $stored(str_repeat("t", $n)); }
            catch (TypeError $e) { $o[] = "S$i"; }
            try { $o[] = array_map($stored, [str_repeat("u", $n)])[0]; }
            catch (TypeError $e) { $o[] = "U$i"; }
        }
        try { $o[] = array_map(["A", "s"], [str_repeat("b", $n), "c"])[0]; }
        catch (TypeError $e) { $o[] = "T$i"; }
    }
    return implode(",", $o);
}
function gen(int $n) { yield str_repeat("g", $n); yield A::s("x"); }
function fin(int $n): string { try { return str_repeat("r", $n) . A::s("x"); } finally { echo "fin "; } }
function run(int $n): void {
    echo loop($n), "\n", implode(",", B::map($n)), "\n";
    try { echo implode(",", A::map($n)); } catch (TypeError $e) { echo "TypeError\n"; }
    try { foreach (gen($n) as $v) { echo $v, " "; } } catch (Error $e) { echo $e->getMessage(), "\n"; }
    try { echo fin($n); } catch (Error $e) { echo $e->getMessage(), "\n"; }
}
run($argc + 1);
"#,
    );
    assert!(out.success, "program failed: {}", out.stderr);
    assert_eq!(
        out.stdout,
        "E0,f,S0,U0,<ss>,<tt>,<uu>,T0,E1,f,S1,U1,<ss>,<tt>,<uu>,T1\n<mm>\nTypeError\n\
         gg Cannot call abstract method A::s()\n\
         fin Cannot call abstract method A::s()\n"
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Verifies every supported target emits the throws and never references the missing body.
///
/// iOS targets refuse a standalone executable, so they are asked for a static library.
#[test]
fn test_every_supported_target_throws_for_bound_abstract_static_calls() {
    let dir = make_cli_test_dir("elephc_abstract_static_targets");
    std::fs::write(
        dir.join("main.php"),
        r#"<?php
abstract class A {
    abstract static function s(string $x): string;
    static function viaSelf(): string { return self::s("w"); }
    static function cuf() { return call_user_func([static::class, "s"], "z"); }
    static function stored() { $c = [static::class, "s"]; return call_user_func($c, "z"); }
}
class B extends A {
    static function s(string $x): string { return $x; }
    static function up(): string { return parent::s("q"); }
}
echo A::s("x"), B::viaSelf(), B::up(), B::cuf(), B::stored();
"#,
    )
    .expect("write fixture");
    for target in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
        let mut command = elephc_cli_command(&dir);
        command.args(["--emit-asm", "--target", target]);
        if target.starts_with("ios") {
            command.args(["--emit", "staticlib"]);
        }
        let output = command.arg("main.php").output().expect("failed to run elephc CLI");
        assert!(output.status.success(), "{target}: {}", String::from_utf8_lossy(&output.stderr));
        let assembly = std::fs::read_to_string(dir.join("main.s")).expect("emitted assembly");
        assert!(assembly.contains("Cannot call abstract method A::s()"), "{target}: missing Error");
        assert!(
            assembly.contains("must be a valid callback, cannot call abstract method A::s()"),
            "{target}: missing TypeError"
        );
        assert!(assembly.contains("A__cuf_abstract_static_throw"), "{target}: missing called-class check");
        assert!(assembly.contains("A__stored_abstract_callback_throw"), "{target}: missing stored-callback check");
        assert!(assembly.contains("_static_B_s"), "{target}: missing concrete body");
        assert!(!assembly.contains("_static_A_s\n"), "{target}: references the missing body");
    }
}
