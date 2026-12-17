//! Purpose:
//! Pins php's untyped `Throwable::$code`: a subclass may store any value in it and `getCode()`
//! answers that value, and `parent::__construct()` keeps a code assigned before it ran.
//!
//! Called from:
//! - `cargo test --test codegen_tests throwable_code_untyped` through Rust's test harness.
//!
//! Key details:
//! - Every expectation is what `php -n` printed for the same program.
//! - A program that stores a non-integer in `$code` has the slot widened to a boxed `mixed`; one
//!   that does not keeps the raw integer word. Both shapes are covered, with eval linked and
//!   under heap debugging.

use crate::support::*;

/// A subclass assigns a string, float, null, array, bool or int to `$code` (Symfony's
/// `InvalidParameterTypeException` stores a string) and `getCode()` answers it, with and without a
/// following `parent::__construct()`, for native and user-declared throwables, leak-free.
#[test]
fn test_throwable_code_holds_any_value_a_subclass_assigns() {
    let source = r####"<?php
declare(strict_types=1);
// Symfony's InvalidParameterTypeException shape: a string stored in the untyped $code, then the
// parent constructor runs without a code.
class TypeEx extends InvalidArgumentException {
    public function __construct(string $type, ?Throwable $previous = null) {
        $this->code = $type;
        parent::__construct("bad " . $type, 0, $previous);
    }
}
class AnyEx extends Exception {
    public function __construct($v) { $this->code = $v; }
}
class AnyErr extends Error {
    public function __construct($v) { $this->code = $v; parent::__construct("err"); }
    public function peek() { return $this->code; }
}
class IntEx extends Exception {
    public function __construct(int $c) { $this->code = $c; parent::__construct("int"); }
}
class DefaultEx extends Exception { protected $code = "E_DEFAULT"; }
class DefaultIntEx extends Exception { protected $code = 404; }

$e = new TypeEx("abc");
var_dump($e->getCode(), $e->getMessage());
$e = new TypeEx("abc", new RuntimeException("inner", 9));
var_dump($e->getCode(), $e->getPrevious()->getCode());
foreach ([1.5, null, [1, 2], 7, "s", true, 0, -3] as $v) {
    var_dump((new AnyEx($v))->getCode());
}
var_dump((new AnyErr("z"))->getCode(), (new AnyErr(12))->peek());
var_dump((new IntEx(5))->getCode());
var_dump((new Exception("m", 3))->getCode());
var_dump((new RuntimeException("m"))->getCode());
var_dump((new DefaultEx)->getCode());
var_dump((new DefaultEx("m", 8))->getCode());
var_dump((new DefaultIntEx)->getCode());
try {
    intdiv(1, (int) ($argc - 1));
} catch (DivisionByZeroError $z) {
    var_dump($z->getCode());
}
try {
    throw new TypeEx("thrown");
} catch (InvalidArgumentException $caught) {
    $code = $caught->getCode();
    echo is_string($code) ? "string:" : "other:", $code, "\n";
}
echo json_encode([(new AnyEx(null))->getCode(), (new AnyEx("x"))->getCode()]), "\n";
"####;
    let expected = r####"string(3) "abc"
string(7) "bad abc"
string(3) "abc"
int(9)
float(1.5)
NULL
array(2) {
  [0]=>
  int(1)
  [1]=>
  int(2)
}
int(7)
string(1) "s"
bool(true)
int(0)
int(-3)
string(1) "z"
int(12)
int(5)
int(3)
int(0)
string(9) "E_DEFAULT"
int(8)
int(404)
int(0)
string:thrown
[null,"x"]
"####;
    let output = compile_and_run_with_heap_debug(source);
    assert!(output.success, "{}\n{}", output.stdout, output.stderr);
    assert_eq!(output.stdout, expected, "{}", output.stderr);
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// The boxed `$code` answers through the eval bridge too: a compiled exception read from eval,
/// and builtin and compiled exceptions built by eval code.
#[test]
fn test_throwable_code_widened_program_reads_and_builds_through_eval() {
    let source = r####"<?php
class AnyEx extends Exception {
    public function __construct($v) { $this->code = $v; }
}
class StrCode extends InvalidArgumentException {
    public function __construct(string $type) { $this->code = $type; parent::__construct("bad"); }
}
$e = new AnyEx("zz");
$s = new StrCode("sc");
$c = new Exception("plain", 4);
$src = $argc > 5 ? 'return 0;' : 'return $e->getCode();';
var_dump(eval($src));
var_dump(eval('return $s->getCode();'));
var_dump(eval('return $c->getCode();'));
var_dump(eval('$x = new RuntimeException("m", 7); return $x->getCode();'));
var_dump(eval('$x = new Exception("m"); return $x->getCode();'));
var_dump(eval('$x = new LogicException(); return $x->getCode();'));
var_dump(eval('$x = new AnyEx(1.5); return $x->getCode();'));
var_dump(eval('$x = new StrCode("ev"); return $x->getCode();'));
var_dump(eval('class EvEx extends Exception {} $y = new EvEx("q", 3); return $y->getCode();'));
var_dump(eval('try { throw new AnyEx([1]); } catch (Exception $t) { return $t->getCode(); }'));
"####;
    let expected = r####"string(2) "zz"
string(2) "sc"
int(4)
int(7)
int(0)
int(0)
float(1.5)
string(2) "ev"
int(3)
array(1) {
  [0]=>
  int(1)
}
"####;
    assert_eq!(compile_and_run(source), expected);
}

/// A program that only stores integers keeps the raw word, and `parent::__construct($m)` leaves a
/// code assigned before it (or declared as the property default) untouched, as php does.
#[test]
fn test_throwable_code_integer_program_keeps_a_code_set_before_the_parent_constructor() {
    let source = r####"<?php
// An integer-only compiled program: the raw code word stays, eval-built and compiled throwables alike.
class IntEx extends Exception {
    public function __construct(int $c) { $this->code = $c; parent::__construct("int"); }
}
class Keep extends Exception {
    public function __construct() { $this->code = 5; parent::__construct("keep"); }
}
class Dflt extends Exception { protected $code = 404; }
var_dump((new IntEx(8))->getCode());
var_dump((new Keep)->getCode());
var_dump((new Dflt)->getCode(), (new Dflt("m"))->getCode(), (new Dflt("m", 2))->getCode());
var_dump(eval('return (new IntEx(3))->getCode();'));
var_dump(eval('return (new Keep)->getCode();'));
var_dump(eval('return (new RuntimeException("m", 6))->getCode();'));
"####;
    let expected = r####"int(8)
int(5)
int(404)
int(404)
int(2)
int(3)
int(5)
int(6)
"####;
    assert_eq!(compile_and_run(source), expected);
}
