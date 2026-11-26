//! Purpose:
//! Pins a redeclared `protected $message` default: php keeps it when the constructor call has no
//! argument, and a passed message (an explicit "" included, a named-argument skip, a spread) replaces it.
//!
//! Called from:
//! - `cargo test --test codegen_tests throwable_message_default` through the Rust harness.
//!
//! Key details:
//! - Every expectation is what `php -n` printed. The builtin constructor learns "no argument" from a
//!   hidden last parameter the call planners set (`throwable_layout::MESSAGE_GIVEN_PARAM`).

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
