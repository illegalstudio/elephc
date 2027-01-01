//! Purpose:
//! Codegen tests for `getopt()`: php-src's command-line option parser over the arguments the
//! process received.
//!
//! Called from:
//! - `tests/codegen_tests_ext.rs`.
//!
//! Key details:
//! - Every expected line was produced by the PHP 8.5 CLI running the same script with the
//!   same arguments. `show()` prints integer keys bare, string keys quoted and `false` as `F`,
//!   then the `$rest_index` after `|`.

use crate::support::*;

/// The printer every fixture starts with.
const SHOW: &str = r#"<?php
function show($options, $rest) {
    foreach ($options as $key => $value) {
        echo is_int($key) ? $key : "'" . $key . "'", "=";
        if (is_array($value)) {
            echo "[";
            foreach ($value as $item) {
                echo $item === false ? "F" : "'" . $item . "'", ",";
            }
            echo "]";
        } else {
            echo $value === false ? "F" : "'" . $value . "'";
        }
        echo " ";
    }
    echo "| ", $rest, "\n";
}
"#;

/// Runs `body` after the printer once per argument vector and checks each output line.
fn assert_getopt_runs(body: &str, cases: &[(&[&str], &str)]) {
    let source = format!("{SHOW}{body}");
    let argvs = cases.iter().map(|(argv, _)| *argv).collect::<Vec<_>>();
    let outputs = compile_and_run_per_argv(&source, &argvs);
    for (output, (argv, expected)) in outputs.iter().zip(cases) {
        assert_eq!(output, expected, "arguments {argv:?}");
    }
}

/// Short and long options, their values, groups, repeats and every way the parse stops.
#[test]
fn test_getopt_parses_options_like_php() {
    assert_getopt_runs(
        r#"$options = getopt("ab:c::1", ["long", "req:", "opt::", "42", "0x", "007:", " 7", "-3"], $rest);
show($options, $rest);
"#,
        &[
            (&[], "| 1\n"),
            (
                &["-a", "-b", "val", "-cX", "--long", "--req", "r", "--opt=o", "rest1", "-a"],
                "'a'=F 'b'='val' 'c'='X' 'long'=F 'req'='r' 'opt'='o' | 9\n",
            ),
            (&["-ab1"], "'a'=F 'b'='1' | 2\n"),
            (&["-a", "-a", "-a"], "'a'=[F,F,F,] | 4\n"),
            (&["-b", "x", "-b", "y", "-b", "z"], "'b'=['x','y','z',] | 7\n"),
            (&["-1", "--42"], "1=F 42=F | 3\n"),
            (&["--0x", "--007=5"], "'0x'=F '007'='5' | 3\n"),
            (&["--req"], "| 2\n"),
            (&["-c", "v"], "'c'=F | 2\n"),
            (&["--", "-a"], "| 2\n"),
            (&["-", "-a"], "| 1\n"),
            (&["-x", "-a"], "'a'=F | 3\n"),
            (&["-xa"], "'a'=F | 2\n"),
            (&["-a:"], "'a'=F | 2\n"),
            (&["--long=val"], "'long'=F | 2\n"),
            (&["--req="], "| 2\n"),
            (&["--opt", "x"], "'opt'=F | 2\n"),
            (&["-b", "-a"], "'b'='-a' | 3\n"),
            (&["--req==x"], "'req'='x' | 2\n"),
            (&["--opt="], "| 2\n"),
            (&["-c", "-cV", "-c"], "'c'=[F,'V',F,] | 4\n"),
            (&["-b"], "| 2\n"),
            (&["-cab"], "'c'='ab' | 2\n"),
            (&["-bc", "-a"], "'b'='c' 'a'=F | 3\n"),
            (&["---3", "--x"], "-3=F | 3\n"),
            (&["-- 7", "--"], "7=F | 3\n"),
        ],
    );
}

/// Long options are converted to strings, with the array warning, and cut at NUL; the
/// arguments are the process's, whatever the script does to `$argv`; `$rest_index` binds by
/// name in a function; a boxed non-array `$long_options` is a TypeError.
#[test]
fn test_getopt_converts_long_options_and_reads_process_arguments() {
    let body = r#"set_error_handler(function ($level, $message) {
    echo "warning: ", $message, "\n";
    return true;
});
$long = [1, 2.5, true, "ab\0cd:", ["x"], null, "::", ":", "", "z::"];
$options = getopt("", $long, $rest);
show($options, $rest);
$argv = ["x", "-q"];
$_SERVER['argv'] = ["x", "-q"];
show(getopt("q"), -1);
function inner() {
    $rest = 99;
    $options = getopt("q", rest_index: $rest);
    show($options, $rest);
}
inner();
show(getopt("a", []), -1);
show(getopt("a\0b"), -1);
show(getopt("a-b"), -1);
$decoded = json_decode('["z:"]', true);
show(getopt("", $decoded), -1);
try {
    getopt("a", json_decode('null'));
} catch (TypeError $error) {
    echo $error->getMessage(), "\n";
}
"#;
    let source = format!("{SHOW}{body}");
    let cases: &[(&[&str], &str)] = &[
        (
            &["--1", "--2.5", "--1", "--ab=v", "--Array", "--", "-b"],
            "1=[F,F,] '2.5'=F 'ab'=F 'Array'=F | 7\n| -1\n| 7\n| -1\n| -1\n| -1\n| -1\n",
        ),
        (
            &["--z=1", "--=", "--=2", "-a", "-b"],
            "'z'='1' ''=F | 6\n| -1\n| 6\n'a'=F | -1\n'a'=F | -1\n'a'=F | -1\n'z'='1' | -1\n",
        ),
        (
            &["-a", "-q", "--z", "v"],
            "'z'=F | 4\n'q'=F | -1\n'q'=F | 4\n'a'=F | -1\n'a'=F | -1\n'a'=F | -1\n'z'='v' | -1\n",
        ),
    ];
    let argvs = cases.iter().map(|(argv, _)| *argv).collect::<Vec<_>>();
    let outputs = compile_and_run_per_argv(&source, &argvs);
    let warning = "warning: Array to string conversion\n";
    let type_error = "getopt(): Argument #2 ($long_options) must be of type array, null given\n";
    for (output, (argv, expected)) in outputs.iter().zip(cases) {
        assert_eq!(output, &format!("{warning}{expected}{type_error}"), "arguments {argv:?}");
    }
}

/// A long option that cannot become a string throws PHP's `Error`, as a throwing
/// `__toString()` and a throwing warning handler propagate; every throw releases what the
/// parse had built, and the call resolves under any case and with a leading backslash.
#[test]
fn test_getopt_throws_while_converting_long_options_and_releases_on_throw() {
    let source = r#"<?php
class Loud {
    public function __toString(): string {
        throw new RuntimeException("loud");
    }
}
class Named {
    public function __toString(): string {
        return "name:";
    }
}
$caught = [];
for ($i = 0; $i < 20; $i++) {
    foreach ([["a", "b:", new stdClass()], ["x", function () {}], ["y:", new Loud(), "z"]] as $long) {
        try {
            getopt("", $long);
        } catch (Throwable $e) {
            $caught[get_class($e) . ": " . $e->getMessage()] = true;
        }
    }
    set_error_handler(function ($level, $message) {
        throw new ErrorException($message);
    });
    try {
        getopt("", ["a", ["x"], "b"]);
    } catch (ErrorException $e) {
        $caught["ErrorException: " . $e->getMessage()] = true;
    }
    restore_error_handler();
}
foreach ($caught as $message => $seen) {
    echo $message, "\n";
}
$options = GETOPT("", [new Named()], $rest);
echo $options["name"], " ", $rest, "\n";
echo implode(",", array_keys(\getopt("a"))), "\n";
"#;
    let outputs = compile_and_run_with_heap_debug_per_argv(source, &[&["--name=x", "-a"]]);
    let output = &outputs[0];
    assert!(output.success, "{}", output.stderr);
    assert_eq!(
        output.stdout,
        "Error: Object of class stdClass could not be converted to string\n\
         Error: Object of class Closure could not be converted to string\n\
         RuntimeException: loud\n\
         ErrorException: Array to string conversion\n\
         x 3\n\
         a\n"
    );
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// A `__toString()` that reassigns or edits the variable holding `$long_options` leaves the
/// parse reading the array it was given, as php-src's by-value parameter does, for a hash and
/// for an indexed array, and a throw after the drop releases it.
#[test]
fn test_getopt_keeps_long_options_a_conversion_drops() {
    let source = r#"<?php
class Drop {
    public function __construct(private string $name, private bool $throws = false) {}
    public function __toString(): string {
        if ($this->name === "named") {
            $GLOBALS['named'] = null;
        } elseif ($this->name === "listed") {
            $GLOBALS['listed'] = null;
        } else {
            $GLOBALS['thrown'] = null;
        }
        $GLOBALS['noise'] = str_repeat("z", 40);
        if ($this->throws) {
            throw new RuntimeException("dropped");
        }
        return "b";
    }
}
class Edit {
    public function __toString(): string {
        $GLOBALS['edited']['second'] = "zz";
        $GLOBALS['edited'][] = "added";
        return "b";
    }
}
for ($i = 0; $i < 20; $i++) {
    $named = ["first" => new Drop("named"), "second" => str_repeat("c", 2), "third" => "d:"];
    $fromNamed = getopt("", $named);
    $listed = [new Drop("listed"), str_repeat("c", 2), "d:"];
    $fromListed = getopt("", $listed);
    $edited = ["first" => new Edit(), "second" => str_repeat("c", 2), "third" => "d:"];
    $fromEdited = getopt("", $edited);
    $thrown = ["first" => new Drop("thrown", true), "second" => str_repeat("c", 2)];
    try {
        getopt("", $thrown);
    } catch (RuntimeException $e) {
        $message = $e->getMessage();
    }
}
echo implode(",", array_keys($fromNamed)), " ", $fromNamed["d"], "\n";
echo implode(",", array_keys($fromListed)), "\n";
echo implode(",", array_keys($fromEdited)), " ", $edited["second"], ",", $edited[0], "\n";
echo $message, " ", var_export($named, true), var_export($thrown, true), "\n";
"#;
    let outputs = compile_and_run_with_heap_debug_per_argv(source, &[&["--b", "--cc", "--d=x", "--zz"]]);
    let output = &outputs[0];
    assert!(output.success, "{}", output.stderr);
    assert_eq!(output.stdout, "b,cc,d x\nb,cc,d\nb,cc,d zz,added\ndropped NULLNULL\n");
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// Repeated options, converted long options and both result shapes release everything.
#[test]
fn test_getopt_releases_its_results() {
    // `@` silences the array warning: a handler still installed at exit is reported live (#2808).
    let source = r#"<?php
for ($i = 0; $i < 20; $i++) {
    $options = @getopt("ab:c::", [7, "long:", ["x"]], $rest);
    $copy = $options;
    unset($options);
    $options = getopt("a");
}
echo count($copy), " ", count($options), " ", $rest, "\n";
"#;
    let outputs = compile_and_run_with_heap_debug_per_argv(
        source,
        &[&["-a", "-a", "-bx", "-b", "y", "--7", "--long", "v", "-c", "-cz", "--long=w"]],
    );
    let output = &outputs[0];
    assert!(output.success, "{}", output.stderr);
    assert_eq!(output.stdout, "5 1 12\n");
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// `$rest_index` takes 1 after the `$long_options` type check and before the conversions, so
/// an error handler sees 1 through a reference or a `global`, and a conversion that throws
/// leaves only once the final index is stored (#2817); a boxed non-array `$long_options`
/// throws first and leaves the variable alone; named arguments and a `$rest_index` that is
/// also the `$long_options` variable follow the same order, and nothing leaks.
#[test]
fn test_getopt_sets_rest_index_before_converting_and_throws_after_parsing() {
    let source = r#"<?php
for ($i = 0; $i < 3; $i++) {
    $rest = 99;
    try {
        getopt("a", [new stdClass()], $rest);
    } catch (Error $e) {
        echo "throw ", $rest, "\n";
    }
    $rest = 99;
    set_error_handler(function () use (&$rest) {
        echo "handler ", $rest, "\n";
        return true;
    });
    getopt("", [["x"]], $rest);
    restore_error_handler();
    echo "after ", $rest, "\n";
}
$long = $argc > 100 ? [] : "x";
$rest = 99;
try {
    getopt("a", $long, $rest);
} catch (TypeError $e) {
    echo "type ", $rest, "\n";
}
function inner() {
    global $g;
    set_error_handler(function () {
        global $g;
        echo "global ", $g, "\n";
        return true;
    });
    getopt("a", [["x"]], $g);
    restore_error_handler();
    echo "inner ", $g, "\n";
}
$g = 50;
inner();
$rest = 99;
try {
    getopt(rest_index: $rest, long_options: [new stdClass()], short_options: "a");
} catch (Error $e) {
    echo "named ", $rest, "\n";
}
$x = [str_repeat("b", 1), "cc:"];
$options = getopt("a", $x, $x);
echo implode(",", array_keys($options)), " ", $x, "\n";
"#;
    let outputs = compile_and_run_with_heap_debug_per_argv(source, &[&["-a", "b"]]);
    let output = &outputs[0];
    assert!(output.success, "{}", output.stderr);
    assert_eq!(
        output.stdout,
        "throw 2\n\
         handler 1\n\
         after 2\n\
         throw 2\n\
         handler 1\n\
         after 2\n\
         throw 2\n\
         handler 1\n\
         after 2\n\
         type 99\n\
         global 1\n\
         inner 2\n\
         named 2\n\
         a 2\n"
    );
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// After a conversion threw, the later ones run no PHP code, as php-src's do with the
/// exception pending: an object becomes an empty name without its `__toString()` or a new
/// `Error`, and an array becomes `Array` without calling the error handler, which records
/// nothing, while with no handler the warning still takes the default path. Only the first
/// exception leaves, without a previous one, also through a first-class callable.
#[test]
fn test_getopt_converts_quietly_after_a_conversion_threw() {
    let source = r#"<?php
class Loud {
    public function __toString(): string {
        throw new RuntimeException("loud");
    }
}
class Echoes {
    public function __toString(): string {
        echo "toString\n";
        return "e";
    }
}
function report($e, $rest) {
    echo get_class($e), ": ", $e->getMessage(), $e->getPrevious() ? " (previous)" : "", " | ", $rest, "\n";
}
function last() {
    $last = error_get_last();
    echo $last === null ? "none" : $last["message"] . " @" . $last["line"], "\n";
    error_clear_last();
}
error_reporting(E_ALL & ~E_WARNING);
for ($i = 0; $i < 2; $i++) {
    foreach ([[new stdClass(), new Loud(), new Echoes(), "b"], [new Loud(), function () {}, new stdClass()]] as $long) {
        $rest = 99;
        try {
            getopt("a", $long, $rest);
        } catch (Throwable $e) {
            report($e, $rest);
        }
    }
    set_error_handler(function ($level, $message) {
        echo "handler: ", $message, "\n";
        return true;
    });
    $rest = 99;
    try {
        getopt("a", [new stdClass(), ["x"]], $rest);
    } catch (Throwable $e) {
        report($e, $rest);
    }
    last();
    set_error_handler(function ($level, $message) {
        throw new ErrorException($message);
    });
    $rest = 99;
    try {
        getopt("a", [["x"], ["y"], new Loud()], $rest);
    } catch (Throwable $e) {
        report($e, $rest);
    }
    last();
    restore_error_handler();
    restore_error_handler();
    $rest = 99;
    try {
        getopt("a", [new stdClass(), ["x"]], $rest);
    } catch (Throwable $e) {
        report($e, $rest);
    }
    last();
    $parse = getopt(...);
    try {
        $parse("a", [new stdClass()]);
    } catch (Throwable $e) {
        report($e, "-");
    }
}
"#;
    let outputs = compile_and_run_with_heap_debug_per_argv(source, &[&["-a", "b"]]);
    let output = &outputs[0];
    assert!(output.success, "{}", output.stderr);
    assert_eq!(
        output.stdout,
        "Error: Object of class stdClass could not be converted to string | 2\n\
         RuntimeException: loud | 2\n\
         Error: Object of class stdClass could not be converted to string | 2\n\
         none\n\
         ErrorException: Array to string conversion | 2\n\
         none\n\
         Error: Object of class stdClass could not be converted to string | 2\n\
         Array to string conversion @56\n\
         Error: Object of class stdClass could not be converted to string | -\n\
         Error: Object of class stdClass could not be converted to string | 2\n\
         RuntimeException: loud | 2\n\
         Error: Object of class stdClass could not be converted to string | 2\n\
         none\n\
         ErrorException: Array to string conversion | 2\n\
         none\n\
         Error: Object of class stdClass could not be converted to string | 2\n\
         Array to string conversion @56\n\
         Error: Object of class stdClass could not be converted to string | -\n"
    );
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// The final `$rest_index` store can release an object whose destructor calls `getopt()`
/// again while the outer call's conversion throwable waits for its settle. The nested call,
/// whether it finishes normally or settles a throwable of its own, must leave the outer one
/// alone, which still leaves once the store has run. The planted object dies at the store
/// as it does under `php -n -d zend.exception_ignore_args=1`, the oracle elephc's trace
/// model follows (see "the-runtime.md"): with trace arguments kept, php destroys it only with
/// the exception.
#[test]
fn test_getopt_settles_its_own_throw_after_a_nested_call() {
    let source = r#"<?php
class Thrower { function __toString(): string { throw new LogicException("inner"); } }
class D {
    function __construct(private bool $nestedThrows) {}
    function __destruct() {
        try {
            $inner = $this->nestedThrows ? getopt("a", [new Thrower()]) : getopt("a");
            echo "dtor ", count($inner), "\n";
        } catch (LogicException $e) {
            echo "dtor caught ", $e->getMessage(), "\n";
        }
    }
}
class Planter {
    function __construct(private bool $nestedThrows) {}
    function __toString(): string {
        $GLOBALS['rest'] = new D($this->nestedThrows);
        throw new RuntimeException("outer");
    }
}
foreach ([false, true] as $nestedThrows) {
    $rest = 99;
    try {
        getopt("a", [new Planter($nestedThrows)], $rest);
        echo "no throw\n";
    } catch (RuntimeException $e) {
        echo "caught ", $e->getMessage(), " | ", $rest, "\n";
    }
}
"#;
    let outputs = compile_and_run_with_heap_debug_per_argv(source, &[&["-a"]]);
    let output = &outputs[0];
    assert!(output.success, "{}", output.stderr);
    assert_eq!(
        output.stdout,
        "dtor 1\n\
         caught outer | 2\n\
         dtor caught inner\n\
         caught outer | 2\n"
    );
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// `getopt()` keeps its own reference to `$long_options`, and like php's by-value parameter
/// it outlives the call: it is released after the final `$rest_index` store, so a destructor
/// it runs sees the final index. A `getopt()` that such a destructor calls converts normally
/// and settles its own throwable, the outer one still leaves, and a destructor that throws
/// there throws in place of the waiting exception, with that one as its previous. The objects
/// die where they do under `php -n -d zend.exception_ignore_args=1`, the oracle elephc's trace
/// model follows (see "the-runtime.md").
#[test]
fn test_getopt_releases_long_options_after_storing_the_rest_index() {
    let source = r#"<?php
class Loud { function __toString(): string { throw new LogicException("inner"); } }
class Reader {
    function __toString(): string { return "r"; }
    function __destruct() { echo "dtor sees ", $GLOBALS['rest'], "\n"; }
}
class Nested {
    function __toString(): string { return "n"; }
    function __destruct() {
        try {
            getopt("a", [new Loud()]);
            echo "nested returned\n";
        } catch (LogicException $e) {
            echo "nested ", $e->getMessage(), "\n";
        }
    }
}
class Thrower {
    function __toString(): string { return "t"; }
    function __destruct() { echo "thrower\n"; throw new LogicException("dtor"); }
}
class Outer {
    function __toString(): string { $GLOBALS['long'] = null; throw new RuntimeException("outer"); }
}
class Clear {
    function __toString(): string { $GLOBALS['long'] = null; return "c"; }
}
function make(int $i): array {
    return match ($i) {
        0 => [new Outer(), new Reader()],
        1 => [new Clear(), new Reader()],
        2 => [new Outer(), new Nested()],
        3 => [new Outer(), new Thrower()],
        default => [new Clear(), new Thrower()],
    };
}
for ($i = 0; $i < 5; $i++) {
    $rest = 99;
    $long = make($i);
    try {
        getopt("a", $long, $rest);
        echo "returned | ", $rest, "\n";
    } catch (Exception $e) {
        $previous = $e->getPrevious();
        echo get_class($e), " ", $e->getMessage(), " prev=", $previous ? $previous->getMessage() : "none", " | ", $rest, "\n";
    }
}
"#;
    let outputs = compile_and_run_with_heap_debug_per_argv(source, &[&["-a"]]);
    let output = &outputs[0];
    assert!(output.success, "{}", output.stderr);
    assert_eq!(
        output.stdout,
        "dtor sees 2\n\
         RuntimeException outer prev=none | 2\n\
         dtor sees 2\n\
         returned | 2\n\
         nested inner\n\
         RuntimeException outer prev=none | 2\n\
         thrower\n\
         LogicException dtor prev=outer | 2\n\
         thrower\n\
         LogicException dtor prev=none | 2\n"
    );
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}
