//! Purpose:
//! Regressions for php's untyped `Exception::$message`: any value can be stored in it, directly
//! or through a reference, and only `getMessage()` is nominally string-typed.
//!
//! Called from:
//! - The Core class codegen integration module.
//!
//! Key details:
//! - Expected outputs are what `php -n` prints for the same source.
//! - A program that never stores a non-string keeps the raw string slot: its assembly carries
//!   neither boxing routine, so it is exactly what it was before the slot could be boxed.

use crate::support::*;

/// Every scalar, null and array stored into `$message` reads back as php prints it, the lazy
/// `__toString()` write is seen by `getMessage()`, and an untouched message is unaffected.
#[test]
fn test_throwable_message_holds_any_value_like_php() {
    let source = r#"<?php
set_error_handler(function ($no, $text) { echo "[warning: ", $text, "]"; return true; });
class M extends Exception {
    public function __construct($v) { $this->message = $v; }
}
foreach ([5, 1.5, true, "str", null, [1]] as $v) {
    $e = new M($v);
    echo $e->getMessage(), "|";
}
echo "\n";
class L extends Exception {
    public function __toString(): string { $this->message = "lazy message"; return parent::__toString(); }
}
$l = new L("orig");
$s = (string)$l;
echo $l->getMessage(), "|", str_contains($s, "L: lazy message") ? "lazy message" : $s, "\n";
class P extends Exception { public function __construct() { parent::__construct("plain", 4); } }
$p = new P();
echo $p->getMessage(), "|", $p->getCode(), "\n";
restore_error_handler();
unset($e, $l, $p, $v);
"#;
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "stdout: {}\nstderr: {}", out.stdout, out.stderr);
    assert_eq!(
        out.stdout,
        "5|1.5|1|str||[warning: Array to string conversion]Array|\nlazy message|lazy message\nplain|4\n"
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// php's `new Holder($this->message)` with a `&$m` parameter binds the slot itself: the callee's
/// writes land in the exception's message. This is what Symfony's `AutowiringFailedException`
/// does, and the compiler used to refuse the class for it.
#[test]
fn test_throwable_message_binds_by_reference_like_php() {
    let source = r#"<?php
class R extends Exception {
    public function __construct($m) {
        parent::__construct("init");
        $this->message = $m;
        $writer = new class($this->message) {
            public function __construct(&$message) { $message = is_int($message) ? $message + 1 : "str"; }
        };
    }
}
$a = new R(41);
$b = new R("x");
echo $a->getMessage(), "|", $b->getMessage(), "\n";
"#;
    let out = compile_and_run_with_heap_debug(source);
    assert!(out.success, "stdout: {}\nstderr: {}", out.stdout, out.stderr);
    assert_eq!(out.stdout, "42|str\n");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// The native raisers keep working in a boxed program: an engine error, a builtin's
/// `ValueError`, an enum `from()` failure and an uncaught exception all carry their message.
#[test]
fn test_boxed_throwable_message_keeps_native_raisers_working() {
    let source = r#"<?php
class Odd extends Exception { public function __construct() { $this->message = 12; } }
enum S: string { case A = 'a'; }
try { echo intdiv(1, 0); } catch (DivisionByZeroError $e) { echo $e->getMessage(), "|"; }
try { echo 1 % 0; } catch (Throwable $e) { echo get_class($e), ":", $e->getMessage(), "|"; }
try { S::from('z'); } catch (ValueError $e) { echo $e->getMessage(), "|"; }
try { throw new RuntimeException("plain"); } catch (Exception $e) { echo $e->getMessage(), "|"; }
try { throw new Odd(); } catch (Exception $e) { echo $e->getMessage(), "|"; }
echo (new Exception())->getMessage() === "" ? "empty" : "bad", "\n";
throw new LogicException("fatal here");
"#;
    let out = compile_and_run_capture(source);
    assert!(!out.success);
    assert!(
        out.stdout.starts_with(
            "Division by zero|DivisionByZeroError:Modulo by zero|\"z\" is not a valid backing value for enum S|plain|12|empty\n"
        ),
        "{}",
        out.stdout
    );
    // The capture harness runs with `display_errors=stderr`, so the uncaught report is on stderr.
    assert!(out.stderr.contains("Fatal error: Uncaught LogicException: fatal here in "), "{}", out.stderr);
}

/// A program that only ever stores strings keeps the raw slot: neither boxing routine is emitted
/// and the message words are plain pointer and length stores.
#[test]
fn test_string_only_throwable_message_program_is_not_boxed() {
    let dir = make_cli_test_dir("elephc_throwable_message_raw");
    let source = r#"<?php
class E1 extends Exception { public function __construct() { $this->message = "set " . "here"; } }
try { throw new E1(); } catch (Exception $e) { echo $e->getMessage(), "\n"; }
throw new RuntimeException("raw");
"#;
    let (user_asm, runtime_asm, _libs) = compile_source_to_asm_with_options(source, &dir, 8_388_608, false, false);
    for asm in [&user_asm, &runtime_asm] {
        assert!(!asm.contains("__rt_throwable_message_box"), "a string-only program must not box");
        assert!(!asm.contains("__rt_throwable_message_string"), "a string-only program must not box");
    }
    let _ = fs::remove_dir_all(&dir);

    let dir = make_cli_test_dir("elephc_throwable_message_boxed");
    let boxed = "<?php class E1 extends Exception { public function __construct() { $this->message = 5; } }\nthrow new E1();\n";
    let (user_asm, runtime_asm, _libs) = compile_source_to_asm_with_options(boxed, &dir, 8_388_608, false, false);
    assert!(
        runtime_asm.contains("__rt_throwable_message_box:") && runtime_asm.contains("__rt_throwable_message_string:"),
        "a program that stores a non-string must carry the boxing routines"
    );
    assert!(user_asm.contains("__rt_throwable_message_box") || runtime_asm.contains("bl __rt_throwable_message_box")
        || runtime_asm.contains("call __rt_throwable_message_box"));
    let _ = fs::remove_dir_all(&dir);
}

/// Interpreted code can store anything in a compiled exception's `$message` and `$code`: a program
/// that links the eval bridge boxes both slots, so the write reads back as php reads it.
#[test]
fn test_eval_writes_any_value_into_a_compiled_throwable_message_and_code() {
    let source = r#"<?php
class E extends Exception {
    function setIt() { eval('$this->message = 5; $this->code = "abc";'); }
}
$e = new E("x");
$e->setIt();
var_dump($e->getMessage(), $e->getCode());
"#;
    let out = compile_and_run(source);
    assert_eq!(out, "string(1) \"5\"\nstring(3) \"abc\"\n");
}

/// php marks every Throwable uncloneable: `clone` throws `Error` naming the runtime class.
#[test]
fn test_cloning_a_throwable_throws_like_php() {
    let source = r#"<?php
class Sub extends RuntimeException {}
foreach ([new Exception("a"), new Sub("b"), new Error("c"), new TypeError("d")] as $t) {
    try { $c = clone $t; echo "cloned\n"; } catch (Error $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
}
"#;
    let out = compile_and_run(source);
    assert_eq!(
        out,
        "Error: Trying to clone an uncloneable object of class Exception\n\
         Error: Trying to clone an uncloneable object of class Sub\n\
         Error: Trying to clone an uncloneable object of class Error\n\
         Error: Trying to clone an uncloneable object of class TypeError\n"
    );
}

/// `Exception::__wakeup()` drops an unserialized `$message` that is neither a string nor null, so
/// php reads it back as the empty string and warns `Undefined property` (null is kept, no warning).
#[test]
fn test_unserialized_throwable_drops_a_non_string_message() {
    let source = r#"<?php
class Odd extends Exception { public function __construct($v) { $this->message = $v; } }
set_error_handler(function ($no, $msg) { echo "W:", $msg, "\n"; return true; });
foreach ([42, "str", 1.5, null] as $v) {
    $u = unserialize(serialize(new Odd($v)));
    echo "[", var_export($u->getMessage(), true), "]\n";
}
$u = unserialize(serialize(new Exception("plain")));
echo "[", var_export($u->getMessage(), true), "]\n";
"#;
    let out = compile_and_run(source);
    assert_eq!(
        out,
        "[W:Undefined property: Odd::$message\n'']\n['str']\n[W:Undefined property: Odd::$message\n'']\n['']\n['plain']\n"
    );
}

/// `var_dump` and `print_r` list a Throwable's properties in php's order: the private `string`
/// right after `message`, before `code`.
#[test]
fn test_throwable_dump_property_order_matches_php() {
    let source = r#"<?php
class Odd extends Exception { public function __construct() { $this->message = 3; } }
$names = function ($o) {
    $out = [];
    foreach (explode("\n", $o) as $line) {
        if (preg_match('/^\s*\["?([a-z]+)"?(?::[^\]]*)?\]=>/', $line, $m) || preg_match('/^    \[([a-z]+)(?::[^\]]*)?\] =>/', $line, $m)) { $out[] = $m[1]; }
    }
    return implode(",", $out);
};
ob_start(); var_dump(new Exception("a")); $v = ob_get_clean();
ob_start(); print_r(new Odd()); $p = ob_get_clean();
ob_start(); var_dump(new ErrorException("e")); $w = ob_get_clean();
echo $names($v), "\n", $names($p), "\n", $names($w), "\n";
"#;
    let out = compile_and_run(source);
    assert_eq!(
        out,
        "message,string,code,file,line,trace,previous\nmessage,string,code,file,line,trace,previous\nmessage,string,code,file,line,trace,previous,severity\n"
    );
}
