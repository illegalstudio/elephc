//! Purpose:
//! Pins a redeclared `protected $message` default: php keeps it when the constructor call has no
//! argument, and a passed message (an explicit "" included, a named-argument skip, a spread) replaces it.
//!
//! Called from:
//! - `cargo test --test codegen_tests throwable_message_default` through the Rust harness.
//!
//! Key details:
//! - Every expectation is what `php -n` printed. The builtin constructor learns "no argument" from the
//!   hidden argument collector's count (`throwable_layout::MESSAGE_GIVEN_PARAM` is a prologue local, not
//!   a declared parameter), so reflection and arity checks see php's three parameters only.

use crate::support::*;

/// E(), parent::__construct() and new E keep the default; E(""), E(code: 9), E(...["code" => 1]) and G("") replace it; the code is kept unless a non-zero one is passed.
#[test]
fn test_redeclared_message_default_survives_only_a_call_without_arguments() {
    let source = r####"<?php
class E extends Exception { protected $message = 'dflt'; protected $code = 7; }
var_dump((new E)->getMessage());
var_dump((new E())->getMessage());
var_dump((new E(""))->getMessage());
var_dump((new E(code: 9))->getMessage());
var_dump((new E(...["code" => 1]))->getMessage());
var_dump((new E("y"))->getMessage());
var_dump((new E("", 0))->getCode(), (new E)->getCode());
class F extends Exception { protected $message = 'fx'; public function __construct() { parent::__construct(); } }
var_dump((new F)->getMessage());
class G extends Exception { protected $message = 'gx'; public function __construct($m = '') { parent::__construct($m); } }
var_dump((new G)->getMessage(), (new G(''))->getMessage(), (new G('given'))->getMessage());
class H extends RuntimeException { protected $message = 'Access denied.'; }
try { throw new H; } catch (RuntimeException $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
class P extends Error { protected $message = 'perr'; }
var_dump((new P)->getMessage(), (new P(""))->getMessage(), (new P("z", 3))->getCode());
var_dump((new Exception)->getMessage(), (new Exception(""))->getMessage(), (new Exception('m'))->getMessage());
var_dump((new Error)->getMessage(), (new TypeError(""))->getMessage(), (new RuntimeException(code: 3))->getMessage());
"####;
    let expected = r####"string(4) "dflt"
string(4) "dflt"
string(0) ""
string(0) ""
string(0) ""
string(1) "y"
int(7)
int(7)
string(2) "fx"
string(0) ""
string(0) ""
string(5) "given"
H: Access denied.
string(4) "perr"
string(0) ""
int(3)
string(0) ""
string(0) ""
string(1) "m"
string(0) ""
string(0) ""
string(0) ""
"####;
    let output = compile_and_run_with_heap_debug(source);
    assert!(output.success, "{}\n{}", output.stdout, output.stderr);
    assert_eq!(output.stdout, expected, "{}", output.stderr);
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// The same cases built from eval code.
#[test]
fn test_redeclared_message_default_survives_through_eval() {
    let source = r####"<?php
class E extends Exception { protected $message = 'dflt'; protected $code = 7; }
class F extends Exception { protected $message = 'fx'; public function __construct() { parent::__construct(); } }
class G extends Exception { protected $message = 'gx'; public function __construct($m = '') { parent::__construct($m); } }
var_dump(eval('return (new E)->getMessage();'));
var_dump(eval('return (new E(""))->getMessage();'));
var_dump(eval('return (new E(code: 9))->getMessage();'));
var_dump(eval('return (new E("y"))->getMessage();'));
var_dump(eval('return (new E)->getCode();'));
var_dump(eval('return (new F)->getMessage();'));
var_dump(eval('return (new G)->getMessage();'));
var_dump(eval('return (new Exception)->getMessage();'));
var_dump(eval('return (new Exception("m", 4))->getCode();'));
var_dump(eval('class EvE extends Exception { protected $message = "edflt"; } return [(new EvE)->getMessage(), (new EvE(""))->getMessage()];'));
"####;
    let expected = r####"string(4) "dflt"
string(0) ""
string(0) ""
string(1) "y"
int(7)
string(2) "fx"
string(0) ""
string(0) ""
int(4)
array(2) {
  [0]=>
  string(5) "edflt"
  [1]=>
  string(0) ""
}
"####;
    assert_eq!(compile_and_run(source), expected);
}

/// Reflection, get_class_methods, named-argument and arity errors see php's three parameters only; a fourth argument is a catchable ArgumentCountError.
#[test]
fn test_builtin_throwable_constructor_signature_hides_the_message_flag() {
    let source = r####"<?php
class E extends Exception { protected $message = 'dflt'; }
foreach (["Exception", "Error", "E", "RuntimeException", "TypeError"] as $c) {
    $r = new ReflectionMethod($c, "__construct");
    echo $c, ": ", $r->getNumberOfParameters(), " ", $r->getNumberOfRequiredParameters(), " ";
    foreach ($r->getParameters() as $p) echo $p->getPosition(), "=", $p->getName(), ",";
    echo "\n";
}
var_dump(in_array("__construct", get_class_methods("Exception")));
try { new Exception("a", 1, null, 4); } catch (ArgumentCountError $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { new E("a", 1, null, 4); } catch (ArgumentCountError $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { new Error("a", 1, null, 4); } catch (ArgumentCountError $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { new Exception(foo: 0); } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { new Exception(message: "m", code: 1, previous: null, extra: 2); } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
class F extends Exception {
    function __construct() {
        try { parent::__construct("a", 1, null, 4); } catch (ArgumentCountError $e) { echo $e->getMessage(), "\n"; }
    }
}
new F;
try { (new Exception)->__construct("a", 1, null, 4); } catch (ArgumentCountError $e) { echo $e->getMessage(), "\n"; }
var_dump((new Exception("a", 1, null))->getMessage(), (new Exception(previous: null, message: "n"))->getMessage());
"####;
    let expected = r####"Exception: 3 0 0=message,1=code,2=previous,
Error: 3 0 0=message,1=code,2=previous,
E: 3 0 0=message,1=code,2=previous,
RuntimeException: 3 0 0=message,1=code,2=previous,
TypeError: 3 0 0=message,1=code,2=previous,
bool(true)
ArgumentCountError: Exception::__construct() expects at most 3 arguments, 4 given
ArgumentCountError: Exception::__construct() expects at most 3 arguments, 4 given
ArgumentCountError: Error::__construct() expects at most 3 arguments, 4 given
Error: Unknown named parameter $foo
Error: Unknown named parameter $extra
Exception::__construct() expects at most 3 arguments, 4 given
Exception::__construct() expects at most 3 arguments, 4 given
string(1) "a"
string(1) "n"
"####;
    let output = compile_and_run_with_heap_debug(source);
    assert!(output.success, "{}\n{}", output.stdout, output.stderr);
    assert_eq!(output.stdout, expected, "{}", output.stderr);
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// Calling the constructor again with no argument keeps the current message (and code), whatever way the call is spelled; any argument replaces it.
#[test]
fn test_throwable_constructor_recall_without_argument_keeps_the_current_message() {
    let source = r####"<?php
class E extends Exception { protected $message = 'dflt'; protected $code = 7; }
$e = new E("x", 5); $e->__construct(); var_dump($e->getMessage(), $e->getCode());
$e = new E("x"); $e->__construct(code: 3); var_dump($e->getMessage(), $e->getCode());
$e = new E("x"); $e->__construct(""); var_dump($e->getMessage());
$e = new E("x"); $e->__construct(...[]); var_dump($e->getMessage());
$e = new E("x"); $e->__construct(...["code" => 1]); var_dump($e->getMessage());
$e = new E("x"); $m = "__construct"; $e->$m(); var_dump($e->getMessage());
$e = new E("x"); call_user_func([$e, "__construct"]); var_dump($e->getMessage());
$e = new E("x"); (new ReflectionMethod($e, "__construct"))->invoke($e); var_dump($e->getMessage());
$e = new Exception("x"); $e->__construct(); var_dump($e->getMessage());
$e = new Exception("x"); $e->__construct(""); var_dump($e->getMessage());
$e = new Error("x", 4); $e->__construct(); var_dump($e->getMessage(), $e->getCode());
class G extends Exception { protected $message = 'gx'; public function __construct() { parent::__construct(); } }
$g = new G; $g->__construct(); var_dump($g->getMessage());
"####;
    let expected = r####"string(1) "x"
int(5)
string(0) ""
int(3)
string(0) ""
string(1) "x"
string(0) ""
string(1) "x"
string(1) "x"
string(1) "x"
string(1) "x"
string(0) ""
string(1) "x"
int(4)
string(2) "gx"
"####;
    let output = compile_and_run_with_heap_debug(source);
    assert!(output.success, "{}\n{}", output.stdout, output.stderr);
    assert_eq!(output.stdout, expected, "{}", output.stderr);
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// A dynamic `new $c` with no argument keeps the default; arguments, named arguments and spreads replace it.
#[test]
fn test_dynamic_new_keeps_the_redeclared_message_default_without_argument() {
    let source = r####"<?php
class E extends Exception { protected $message = 'dflt'; protected $code = 7; }
$c = "E";
var_dump((new $c())->getMessage(), (new $c)->getMessage(), (new $c(""))->getMessage(), (new $c("q"))->getMessage());
var_dump((new $c(code: 2))->getMessage(), (new $c(code: 2))->getCode(), (new $c)->getCode(), (new $c("", 0))->getCode());
var_dump((new $c(...[]))->getMessage(), (new $c(...["m"]))->getMessage(), (new $c(...["code" => 1]))->getMessage());
$p = "Exception";
var_dump((new $p)->getMessage(), (new $p("n"))->getMessage(), (new $p("n", 3))->getCode());
$rc = new ReflectionClass("E");
var_dump($rc->newInstance()->getMessage(), $rc->newInstanceArgs([])->getMessage(), $rc->newInstance("")->getMessage(), $rc->newInstanceArgs(["code" => 1])->getMessage(), $rc->newInstanceWithoutConstructor()->getMessage());
try { new $c("a", 1, null, 4); } catch (ArgumentCountError $e) { echo $e->getMessage(), "\n"; }
"####;
    let expected = r####"string(4) "dflt"
string(4) "dflt"
string(0) ""
string(1) "q"
string(0) ""
int(2)
int(7)
int(7)
string(4) "dflt"
string(1) "m"
string(0) ""
string(0) ""
string(1) "n"
int(3)
string(4) "dflt"
string(4) "dflt"
string(0) ""
string(0) ""
string(4) "dflt"
Exception::__construct() expects at most 3 arguments, 4 given
"####;
    let output = compile_and_run_with_heap_debug(source);
    assert!(output.success, "{}\n{}", output.stdout, output.stderr);
    assert_eq!(output.stdout, expected, "{}", output.stderr);
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// The same dynamic-new, re-call, arity and reflection cases from eval code.
#[test]
fn test_eval_constructor_keeps_the_redeclared_message_default_without_argument() {
    let source = r####"<?php
class E extends Exception { protected $message = 'dflt'; protected $code = 7; }
var_dump(eval('$c = "E"; return (new $c)->getMessage();'));
var_dump(eval('$c = "E"; return (new $c())->getMessage();'));
var_dump(eval('$c = "E"; return (new $c(""))->getMessage();'));
var_dump(eval('$c = "E"; return (new $c(code: 2))->getMessage();'));
var_dump(eval('$c = "E"; return (new $c("q"))->getMessage();'));
var_dump(eval('$e = new E("x"); $e->__construct(); return $e->getMessage();'));
var_dump(eval('$e = new E("x"); $e->__construct(""); return $e->getMessage();'));
var_dump(eval('try { new Exception("a", 1, null, 4); } catch (ArgumentCountError $e) { return $e->getMessage(); }'));
var_dump(eval('try { new E("a", 1, null, 4); } catch (ArgumentCountError $e) { return $e->getMessage(); }'));
var_dump(eval('$r = new ReflectionMethod("Exception", "__construct"); return $r->getNumberOfParameters();'));
"####;
    let expected = r####"string(4) "dflt"
string(4) "dflt"
string(0) ""
string(0) ""
string(1) "q"
string(1) "x"
string(0) ""
string(61) "Exception::__construct() expects at most 3 arguments, 4 given"
string(61) "Exception::__construct() expects at most 3 arguments, 4 given"
int(3)
"####;
    assert_eq!(compile_and_run(source), expected);
}

/// A dynamic `new` over a family where a descendant declares a WIDER constructor still builds.
///
/// The padding thunk of `new $c(...)` calls `$this->__construct(...)` on the class that
/// implements the constructor. That call went through the wider-override ladder, which added an
/// arm for `MissingPathException` (`__construct(string $path, string $message = '', ...)`) to the
/// thunk of its parent `DataException`, at every site arity: the arm for zero arguments called a
/// constructor that requires one, and the backend refused it (`method call to
/// MissingPathException::__construct with 1 operands for 5 physical ... params`). That refused
/// 170 thunks of the Symfony Demo console. Covered here: omitted arguments on a Throwable, a
/// Throwable with a required first parameter, a plain class with defaults, and a plain class
/// whose descendant widens the constructor. Oracle: `php -n`.
#[test]
fn test_dynamic_new_with_omitted_arguments_over_a_wider_descendant_constructor() {
    let source = r####"<?php
class DataException extends \RuntimeException {}
class MissingPathException extends DataException
{
    protected $path;
    public function __construct(string $path, string $message = '', int $code = 0, ?Throwable $previous = null)
    {
        $this->path = $path;
        parent::__construct($message, $code, $previous);
    }
    public function getPath(): string { return $this->path; }
}
class Plain { public function __construct(public array $a = [], public ?string $b = null) {} }
class Wide extends Plain { public function __construct(array $a, ?string $b = null, public int $c = 3) { parent::__construct($a, $b); } }
$names = $argc > 5 ? ['X'] : ['MissingPathException', 'DataException', 'Plain', 'Wide'];
foreach ($names as $c) {
    $o0 = $c === 'MissingPathException' || $c === 'Wide' ? new $c($c === 'Wide' ? [1] : 'p') : new $c();
    echo $c, ':', $o0 instanceof Throwable ? $o0->getMessage() : json_encode(get_object_vars($o0)), "\n";
    $o1 = new $c($c === 'Plain' || $c === 'Wide' ? [7] : 'm');
    echo $c, ':', $o1 instanceof Throwable ? $o1->getMessage() : json_encode(get_object_vars($o1)), "\n";
}
"####;
    let expected = "MissingPathException:\nMissingPathException:\nDataException:\nDataException:m\nPlain:{\"a\":[],\"b\":null}\nPlain:{\"a\":[7],\"b\":null}\nWide:{\"a\":[1],\"b\":null,\"c\":3}\nWide:{\"a\":[7],\"b\":null,\"c\":3}\n";
    assert_eq!(compile_and_run(source), expected);
}
