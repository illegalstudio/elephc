//! Purpose:
//! A frame with an optional parameter lists in its trace only the arguments the call passed, and
//! releases the defaults it filled in when the exception unwinds.
//!
//! Called from:
//! - `cargo test` through the codegen integration-test harness.
//!
//! Key details:
//! - Every function, closure, constructor and private method with an optional parameter and no
//!   variadic carries the caller's static argument count (`-1` when unknown) as a hidden last
//!   parameter; the trace reader trims the defaults by it.
//! - Oracle: every expected text below is `php -n` output with the script path replaced by `F`.

use crate::support::*;

/// Replaces every absolute path ending in `test.php` with `F`, so an output can be compared with
/// php's byte for byte apart from where the script lives.
fn strip_script_paths(output: &str) -> String {
    let mut out = String::new();
    let mut rest = output;
    while let Some(end) = rest.find("test.php") {
        let head = &rest[..end];
        let start = head
            .rfind(|c: char| c.is_whitespace() || c == '\'' || c == ':' || c == '{')
            .map_or(0, |index| index + 1);
        out.push_str(&head[..start]);
        out.push('F');
        rest = &rest[end + "test.php".len()..];
    }
    out.push_str(rest);
    out
}

/// php lists `g(1)`, not `g(1, 5)`: the omitted default is not an argument of the call.
#[test]
fn test_uncaught_trace_lists_only_the_passed_arguments() {
    let err = compile_and_run_expect_failure(
        "<?php\nfunction g(int $a, int $b = 5) { throw new Exception(\"x\"); }\ng(1);\n",
    );
    let err = strip_script_paths(&err);
    assert!(
        err.contains("Fatal error: Uncaught Exception: x in F:2\nStack trace:\n#0 F(3): g(1)\n#1 {main}\n  thrown in F on line 2"),
        "unexpected report: {err:?}"
    );
}

/// The default object of a throwing constructor dies during the unwind, before the catch, because
/// the retained trace never held it; the other call shapes list what php lists.
#[test]
fn test_omitted_defaults_stay_out_of_every_call_shape_trace() {
    let source = r#"<?php
class D { public function __destruct() { echo "D destroyed\n"; } }
class Foo {
    public function __construct(int $a, D $d = new D, int $z = 7) {
        throw new RuntimeException("boom");
    }
}
function viaFunction(int $a, ?D $d = null, int $z = 7) {
    throw new LogicException("fn");
}
$closure = function (int $a, int $b = 3) { throw new DomainException("cl"); };
try { new Foo(1); } catch (Exception $e) { echo "caught ", $e->getMessage(), "\n"; $keep = $e; }
echo "after new\n";
echo $keep->getTraceAsString(), "\n";
try { viaFunction(1); } catch (Exception $e) { echo $e->getTraceAsString(), "\n"; }
try { viaFunction(1, null); } catch (Exception $e) { echo $e->getTraceAsString(), "\n"; }
try { viaFunction(z: 9, a: 2); } catch (Exception $e) { echo $e->getTraceAsString(), "\n"; }
try { viaFunction(...[4, null]); } catch (Exception $e) { echo $e->getTraceAsString(), "\n"; }
try { $closure(5); } catch (Exception $e) { echo $e->getTraceAsString(), "\n"; }
try { call_user_func('viaFunction', 6); } catch (Exception $e) { echo $e->getTraceAsString(), "\n"; }
try { array_map($closure, [1]); } catch (Exception $e) { echo count($e->getTrace()[0]["args"]), "\n"; }
unset($keep, $e);
echo "end\n";
"#;
    let out = strip_script_paths(&compile_and_run(source));
    assert_eq!(
        out,
        "D destroyed\ncaught boom\nafter new\n\
         #0 F(12): Foo->__construct(1)\n#1 {main}\n\
         #0 F(15): viaFunction(1)\n#1 {main}\n\
         #0 F(16): viaFunction(1, NULL)\n#1 {main}\n\
         #0 F(17): viaFunction(2, NULL, 9)\n#1 {main}\n\
         #0 F(18): viaFunction(4, NULL)\n#1 {main}\n\
         #0 F(19): {closure:F:11}(5)\n#1 {main}\n\
         #0 F(20): viaFunction(6)\n#1 {main}\n\
         1\n\
         end\n"
    );
}

/// The hidden count is invisible everywhere php can look (reflection, func_get_args, named
/// arguments, callables, spreads) and every call shape lists what php lists in its trace.
/// Oracle: `php -n` output of the same script, script path replaced by `F`.
#[test]
fn test_hidden_argument_count_is_invisible_and_traces_match_php() {
    let source = r####"
<?php
function g(int $a, int $b = 5) { return [func_num_args(), func_get_args(), debug_backtrace()[0]['args'] ?? null]; }
echo json_encode(g(1)), "\n", json_encode(g(1,2)), "\n";
$rf = new ReflectionFunction('g');
echo $rf->getNumberOfParameters(), $rf->getNumberOfRequiredParameters(), "\n";
foreach ($rf->getParameters() as $p) echo $p->getName(), ",";
echo "\n";
echo json_encode(g(b: 4, a: 2)), "\n";
$c = Closure::fromCallable('g');
echo json_encode($c(7)), "\n";
echo json_encode(call_user_func('g', 8)), "\n";
echo json_encode(call_user_func_array('g', [9])), "\n";
echo json_encode(g(...[3])), "\n";
echo json_encode(g(...[3,4])), "\n";
class K {
  public function __construct(public int $x, public int $y = 2) {}
  public function pub(int $a, int $b = 1) { throw new Exception("p"); }
  protected function prot(int $a, int $b = 1) { throw new Exception("q"); }
  private function priv(int $a, int $b = 1) { throw new Exception("r"); }
  public function run() { foreach (['prot','priv'] as $m) { try { $this->$m(1); } catch (Exception $e) { echo $e->getTraceAsString(), "\n"; } try { $this->$m(1, 2); } catch (Exception $e) { echo $e->getTraceAsString(), "\n"; } } }
  public static function st(int $a, int $b = 1) { throw new Exception("s"); }
}
$k = new K(1);
$rm = new ReflectionMethod('K','pub'); echo $rm->getNumberOfParameters(), "\n";
$rm = new ReflectionMethod('K','priv'); echo $rm->getNumberOfParameters(), "\n";
$rm = new ReflectionMethod('K','__construct'); echo $rm->getNumberOfParameters(), "\n";
try { $k->pub(1); } catch (Exception $e) { echo $e->getTraceAsString(), "\n"; }
try { $k->pub(1,2); } catch (Exception $e) { echo $e->getTraceAsString(), "\n"; }
try { K::st(1); } catch (Exception $e) { echo $e->getTraceAsString(), "\n"; }
try { call_user_func([$k,'pub'], 1); } catch (Exception $e) { echo $e->getTraceAsString(), "\n"; }
try { $k->pub(...[1]); } catch (Exception $e) { echo $e->getTraceAsString(), "\n"; }
try { $k->pub(b: 3, a: 1); } catch (Exception $e) { echo $e->getTraceAsString(), "\n"; }
$k->run();
function h(int $a, int $b = 5) { throw new Exception("h"); }
try { h(...[1]); } catch (Exception $e) { echo $e->getTraceAsString(), "\n"; }
try { h(...[1,2]); } catch (Exception $e) { echo $e->getTraceAsString(), "\n"; }
try { h(a: 1); } catch (Exception $e) { echo $e->getTraceAsString(), "\n"; }
try { call_user_func_array('h', [1]); } catch (Exception $e) { echo $e->getTraceAsString(), "\n"; }
$f = 'h'; try { $f(1); } catch (Exception $e) { echo $e->getTraceAsString(), "\n"; }
"####;
    let out = strip_script_paths(&compile_and_run(source.trim_start()));
    let expected = r####"
[1,[1],[1]]
[2,[1,2],[1,2]]
21
a,b,
[2,[2,4],[2,4]]
[1,[7],[7]]
[1,[8],[8]]
[1,[9],[9]]
[1,[3],[3]]
[2,[3,4],[3,4]]
2
2
2
#0 F(27): K->pub(1)
#1 {main}
#0 F(28): K->pub(1, 2)
#1 {main}
#0 F(29): K::st(1)
#1 {main}
#0 F(30): K->pub(1)
#1 {main}
#0 F(31): K->pub(1)
#1 {main}
#0 F(32): K->pub(1, 3)
#1 {main}
#0 F(20): K->prot(1)
#1 F(33): K->run()
#2 {main}
#0 F(20): K->prot(1, 2)
#1 F(33): K->run()
#2 {main}
#0 F(20): K->priv(1)
#1 F(33): K->run()
#2 {main}
#0 F(20): K->priv(1, 2)
#1 F(33): K->run()
#2 {main}
#0 F(35): h(1)
#1 {main}
#0 F(36): h(1, 2)
#1 {main}
#0 F(37): h(1)
#1 {main}
#0 F(38): h(1)
#1 {main}
#0 F(39): h(1)
#1 {main}
"####;
    assert_eq!(out, expected.strip_prefix('\n').unwrap());
}

/// A by-reference function reached through `call_user_func_array('f', [&$x, 1])` gets an
/// `iterable` hidden argument collector; `debug_backtrace()` inside it must still compile and
/// list the frame (`php -n` prints `1:1`).
#[test]
fn test_backtrace_in_a_by_ref_function_called_by_name_with_a_keyed_tail() {
    let out = compile_and_run(
        r#"<?php
function bt_inner(int &$d, int $x) { return count(debug_backtrace()); }
$q = 1;
echo call_user_func_array('bt_inner', [&$q, 1]), ":", bt_inner($q, 1);
"#,
    );
    assert_eq!(out, "1:1");
}
