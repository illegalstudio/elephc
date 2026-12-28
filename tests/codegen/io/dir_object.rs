//! Purpose:
//! End-to-end tests for `dir()` and the `Directory` object it returns.
//!
//! Called from:
//! - `cargo test --test codegen_tests_ext test_dir_object_`.
//!
//! Key details:
//! - Each fixture builds its directory tree in the test's private working directory and sorts
//!   the names `read()` returns, because the order of directory entries is filesystem-defined.
//! - The expected output is `php -n` 8.5.10's on the same fixtures; the one exception is the
//!   warning's file path, which the tests match by its prefix and line.

use crate::support::*;

/// Reads every entry, rewinds, closes, and keeps `path` and the closed `handle` readable;
/// a namespaced, upper-case `\DIR()` resolves to the same builtin.
#[test]
fn test_dir_object_reads_rewinds_and_closes() {
    let out = compile_and_run(r#"<?php
mkdir("dw");
touch("dw/a.txt");
touch("dw/b.txt");
mkdir("dw/sub");
$d = dir("dw");
var_dump($d instanceof Directory, get_class($d), $d->path, is_resource($d->handle), get_resource_type($d->handle));
$names = [];
while (($entry = $d->read()) !== false) {
    $names[] = $entry;
}
sort($names);
echo implode(",", $names), "\n";
var_dump($d->read());
$d->rewind();
var_dump(in_array($d->read(), $names, true));
var_dump($d->close());
var_dump(get_resource_type($d->handle));
$upper = \DIR("dw");
echo get_class($upper), " ", $upper->path, "\n";
"#);
    assert_eq!(out, r#"bool(true)
string(9) "Directory"
string(2) "dw"
bool(true)
string(6) "stream"
.,..,a.txt,b.txt,sub
bool(false)
bool(true)
NULL
string(7) "Unknown"
Directory dw
"#);
}

/// Each method throws php-src's TypeError, at the caller's line, once the handle is closed by
/// `close()` or by `closedir()` on the `handle` property.
#[test]
fn test_dir_object_methods_throw_after_close() {
    let out = compile_and_run(r#"<?php
mkdir("dc");
$d = dir("dc");
$d->close();
try {
    $d->read();
} catch (TypeError $e) {
    echo $e->getMessage(), " @", $e->getLine(), "\n";
}
try {
    $d->rewind();
} catch (TypeError $e) {
    echo $e->getMessage(), " @", $e->getLine(), "\n";
}
try {
    $d->close();
} catch (TypeError $e) {
    echo $e->getMessage(), " @", $e->getLine(), "\n";
}
$other = dir("dc");
closedir($other->handle);
try {
    $other->read();
} catch (TypeError $e) {
    echo $e->getMessage(), "\n";
}
"#);
    assert_eq!(out, r#"Directory::read(): cannot use Directory resource after it has been closed @6
Directory::rewind(): cannot use Directory resource after it has been closed @11
Directory::close(): cannot use Directory resource after it has been closed @16
Directory::read(): cannot use Directory resource after it has been closed
"#);
}

/// A missing directory warns with the strerror reason and returns false; `@` silences the
/// warning and a NUL byte throws the ValueError of the path argument.
#[test]
fn test_dir_object_failure_warns_and_returns_false() {
    let out = compile_and_run_capture(r#"<?php
var_dump(dir("missing"));
var_dump(@dir("missing"));
try {
    dir("bad\0path");
} catch (ValueError $e) {
    echo $e->getMessage(), "\n";
}
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        "bool(false)\nbool(false)\ndir(): Argument #1 ($directory) must not contain any null bytes\n"
    );
    let warning = "Warning: dir(missing): Failed to open directory: No such file or directory in ";
    assert_eq!(out.stderr.matches(warning).count(), 1, "{}", out.stderr);
    assert!(out.stderr.contains(" on line 2"), "{}", out.stderr);
}

/// An empty path, also from a `Stringable`, answers false without a warning, as
/// `php_stream_opendir()` refuses it before any open. A user wrapper whose `dir_opendir()` fails
/// warns at the `dir()` call's line, not at the last line its method body ran.
#[test]
fn test_dir_object_failure_skips_empty_paths_and_keeps_the_call_line() {
    let out = compile_and_run_capture(r#"<?php
class Blank { public function __toString(): string { return ""; } }
class Refusing {
    public $context;
    public function dir_opendir(string $path, int $options): bool {
        return false;
    }
}
stream_wrapper_register("refusing", "Refusing");
set_error_handler(function (int $errno, string $errstr, string $errfile, int $errline): bool {
    echo "warning on line ", $errline, "\n";
    return true;
});
var_dump(dir(""), dir(new Blank()));
var_dump(dir("refusing://x"));
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "bool(false)\nbool(false)\nwarning on line 15\nbool(false)\n");
    assert_eq!(out.stderr, "");
}

/// A refused `ReflectionClass::newInstance()` (of `Directory`, or of a class with a private
/// constructor) keeps each argument alive while the later ones run, as php-src binds the whole
/// list first; a later argument that throws still releases the earlier ones. A spread known only
/// at run time keeps that order, and its values stay owned by the array that held them.
#[test]
fn test_dir_object_reflection_refusal_keeps_arguments_alive() {
    let out = compile_and_run(r#"<?php
class Tracked {
    public function __construct(public string $name) {}
    public function __destruct() {
        global $destroyed;
        $destroyed[] = $this->name;
    }
}
class Hidden {
    private function __construct($first, $second) {}
}
$destroyed = [];
function alive(string $name): int {
    global $destroyed;
    echo $name, in_array($name, $destroyed, true) ? " was destroyed" : " is alive", "\n";
    return 1;
}
function boom(): int {
    throw new RuntimeException("boom");
}
$directory = new ReflectionClass("Directory");
$hidden = new ReflectionClass("Hidden");
try {
    $directory->newInstance(new Tracked("one"), alive("one"));
} catch (ReflectionException $e) {
    echo "refused\n";
}
try {
    $hidden->newInstance(new Tracked("two"), alive("two"));
} catch (ReflectionException $e) {
    echo "refused\n";
}
try {
    $directory->newInstance(new Tracked("three"), boom());
} catch (RuntimeException $e) {
    echo $e->getMessage(), "\n";
}
$spread = $argc > 5 ? [] : [new Tracked("spread"), "key" => 1];
$runtime = $argc > 5 ? new ReflectionClass("Hidden") : new ReflectionClass("Directory");
try {
    $runtime->newInstance(new Tracked("four"), ...$spread, path: alive("four"));
} catch (ReflectionException $e) {
    echo "refused\n";
}
try {
    $runtime->newInstance(new Tracked("five"), ...$spread, path: boom());
} catch (RuntimeException $e) {
    echo $e->getMessage(), "\n";
}
// PHP releases them later than elephc (its exception traces keep arguments), so compare the set.
unset($spread);
sort($destroyed);
echo implode(",", $destroyed), "\n";
"#);
    assert_eq!(
        out,
        "one is alive\nrefused\ntwo is alive\nrefused\nboom\nfour is alive\nrefused\nboom\nfive,four,one,spread,three,two\n"
    );
}

/// A refused `newInstance()` releases its arguments first to last, and a destructor that throws
/// still leaves the later arguments to the unwinder, so they are gone before the `catch` in the
/// same frame runs. PHP keeps the arguments in the exception's trace, which elephc does not
/// record (`getTrace()` is empty), so this checks elephc's release order rather than PHP output.
#[test]
fn test_dir_object_reflection_refusal_releases_arguments_past_a_throwing_destructor() {
    let out = compile_and_run(r#"<?php
class Tracked {
    public function __construct(public string $name) {}
    public function __destruct() { echo "destruct ", $this->name, "\n"; }
}
class Thrower {
    public function __destruct() { echo "destruct thrower\n"; throw new LogicException("from destructor"); }
}
function run(): void {
    $reflection = new ReflectionClass("Directory");
    try {
        $reflection->newInstance(new Tracked("first"), new Thrower(), new Tracked("third"));
    } catch (Throwable $e) {
        echo "caught ", $e->getMessage(), "\n";
    }
    echo "after catch\n";
}
run();
"#);
    assert_eq!(
        out,
        "destruct first\ndestruct thrower\ndestruct third\ncaught from destructor\nafter catch\n"
    );
}

/// `new Directory` and a dynamic `new` (`\Directory` and any case included) throw before any
/// argument is evaluated. `ReflectionClass::newInstance*()` evaluates its arguments first, and
/// with any throws php-src's `ReflectionException` over the construction `Error`. An object made
/// without its constructor reports an altered handle.
#[test]
fn test_dir_object_cannot_be_constructed() {
    let out = compile_and_run(r#"<?php
function arg(): int {
    echo "argument evaluated\n";
    return 1;
}
function report(Throwable $e): void {
    $previous = $e->getPrevious();
    echo get_class($e), ": ", $e->getMessage(), " @", $e->getLine();
    if ($previous !== null) {
        echo " <- ", get_class($previous), ": ", $previous->getMessage(), " @", $previous->getLine();
    }
    echo "\n";
}
try {
    new Directory(arg());
} catch (Error $e) {
    report($e);
}
$class = $argc > 5 ? "stdClass" : "directory";
try {
    new $class();
} catch (Error $e) {
    report($e);
}
try {
    new $class(arg(), ...[arg()]);
} catch (Error $e) {
    report($e);
}
$class = $argc > 5 ? "stdClass" : "\\DIRECTORY";
try {
    new $class(arg());
} catch (Error $e) {
    report($e);
}
$reflection = new ReflectionClass("Directory");
try {
    $reflection->newInstance();
} catch (Error $e) {
    report($e);
}
try {
    $reflection->newInstanceArgs([]);
} catch (Error $e) {
    report($e);
}
try {
    $reflection->newInstance(arg());
} catch (ReflectionException $e) {
    report($e);
}
try {
    $reflection->newInstanceArgs([arg()]);
} catch (ReflectionException $e) {
    report($e);
}
try {
    $reflection->newInstanceArgs(["path" => "."]);
} catch (ReflectionException $e) {
    report($e);
}
$runtime = $argc > 5 ? null : new ReflectionClass("Directory");
try {
    $runtime?->newInstance();
} catch (Error $e) {
    report($e);
}
$blank = $reflection->newInstanceWithoutConstructor();
try {
    $blank->read();
} catch (Error $e) {
    report($e);
}
"#);
    assert_eq!(out, r#"Error: Cannot directly construct Directory, use dir() instead @15
Error: Cannot directly construct Directory, use dir() instead @21
Error: Cannot directly construct Directory, use dir() instead @26
Error: Cannot directly construct Directory, use dir() instead @32
Error: Cannot directly construct Directory, use dir() instead @38
Error: Cannot directly construct Directory, use dir() instead @43
argument evaluated
ReflectionException: Class Directory does not have a constructor, so you cannot pass any constructor arguments @48 <- Error: Cannot directly construct Directory, use dir() instead @48
argument evaluated
ReflectionException: Class Directory does not have a constructor, so you cannot pass any constructor arguments @53 <- Error: Cannot directly construct Directory, use dir() instead @53
ReflectionException: Class Directory does not have a constructor, so you cannot pass any constructor arguments @58 <- Error: Cannot directly construct Directory, use dir() instead @58
Error: Cannot directly construct Directory, use dir() instead @64
Error: Internal directory stream has been altered @70
"#);
}

/// A program that contains `eval()` hands an unknown class to the eval bridge; the dynamic `new`
/// refuses `Directory` before that, and evaluated code refuses it the same way.
#[test]
fn test_dir_object_cannot_be_constructed_beside_eval() {
    let out = compile_and_run(r#"<?php
function arg(): int {
    echo "argument evaluated\n";
    return 1;
}
function report(Throwable $e): void {
    $previous = $e->getPrevious();
    echo get_class($e), ": ", $e->getMessage();
    if ($previous !== null) {
        echo " <- ", get_class($previous), ": ", $previous->getMessage();
    }
    echo "\n";
}
$class = $argc > 5 ? "stdClass" : "Directory";
try {
    new $class(arg());
} catch (Error $e) {
    report($e);
}
$reflection = new ReflectionClass("Directory");
try {
    $reflection->newInstance(arg());
} catch (ReflectionException $e) {
    report($e);
}
eval('try { new $class(arg()); } catch (Error $e) { report($e); }');
eval('try { $reflection->newInstance(); } catch (Error $e) { report($e); }');
eval('try { (new ReflectionClass("Directory"))->newInstance(arg()); } catch (ReflectionException $e) { report($e); }');
eval('try { (new ReflectionClass("\\\\directory"))->newInstanceArgs([arg()]); } catch (ReflectionException $e) { report($e); }');
eval('try { (new ReflectionClass("Directory"))->newInstanceArgs([]); } catch (Error $e) { report($e); }');
eval('$name = "\\\\Directory"; try { new $name(arg()); } catch (Error $e) { report($e); }');
"#);
    assert_eq!(out, r#"Error: Cannot directly construct Directory, use dir() instead
argument evaluated
ReflectionException: Class Directory does not have a constructor, so you cannot pass any constructor arguments <- Error: Cannot directly construct Directory, use dir() instead
Error: Cannot directly construct Directory, use dir() instead
Error: Cannot directly construct Directory, use dir() instead
argument evaluated
ReflectionException: Class Directory does not have a constructor, so you cannot pass any constructor arguments <- Error: Cannot directly construct Directory, use dir() instead
argument evaluated
ReflectionException: Class Directory does not have a constructor, so you cannot pass any constructor arguments <- Error: Cannot directly construct Directory, use dir() instead
Error: Cannot directly construct Directory, use dir() instead
Error: Cannot directly construct Directory, use dir() instead
"#);
}

/// `newInstance()` counts positional arguments only, as php-src's `ZEND_NUM_ARGS()` does: named
/// arguments, and the string keys of a spread, leave the construction `Error` alone, while one
/// positional argument turns it into the `ReflectionException` over it. `newInstanceArgs()` counts
/// every element of its array, a spread's string keys included. A spread known only at run time is counted once it ran, and keeps
/// PHP's unpacking errors (a positional key after a name, a name bound twice). The receiver's class
/// is known statically, only at run time, or to eval.
#[test]
fn test_dir_object_reflection_counts_positional_arguments() {
    let out = compile_and_run(r#"<?php
function arg($value) {
    echo "argument ", json_encode($value), "\n";
    return $value;
}
function reflect(): ReflectionClass {
    return new ReflectionClass("Directory");
}
function report(string $case, Throwable $e): void {
    $previous = $e->getPrevious();
    echo $case, ": ", get_class($e), $previous ? " <- " . get_class($previous) : "", " (", $e->getMessage(), ")\n";
}
$none = $argc > 5 ? [1] : [];
$one = $argc > 5 ? [] : [1];
$named = $argc > 5 ? [] : ["path" => "."];
$both = $argc > 5 ? [] : [1, "path" => "."];
$late = $argc > 5 ? [] : ["path" => ".", 1];
foreach (["static" => new ReflectionClass("Directory"), "runtime" => reflect()] as $kind => $reflection) {
    $cases = [
        "named" => fn() => $reflection->newInstance(path: arg(".")),
        "positional and named" => fn() => $reflection->newInstance(arg(1), path: arg(".")),
        "empty literal spread" => fn() => $reflection->newInstance(...[]),
        "named literal spread" => fn() => $reflection->newInstance(...["path" => arg(".")]),
        "empty spread" => fn() => $reflection->newInstance(...$none),
        "positional spread" => fn() => $reflection->newInstance(...$one),
        "named spread" => fn() => $reflection->newInstance(...$named),
        "mixed spread" => fn() => $reflection->newInstance(...$both),
        "spread then named" => fn() => $reflection->newInstance(...$none, path: arg(".")),
        "positional after named" => fn() => $reflection->newInstance(...$late),
        "duplicate name" => fn() => $reflection->newInstance(...$named, ...$named),
        "named array" => fn() => $reflection->newInstanceArgs(["path" => "."]),
        "named array spread" => fn() => $reflection->newInstanceArgs([...$named]),
        "empty array spread" => fn() => $reflection->newInstanceArgs([...$none]),
    ];
    foreach ($cases as $case => $call) {
        try {
            $call();
        } catch (Throwable $e) {
            report("$kind $case", $e);
        }
    }
}
eval('$reflection = new ReflectionClass("Directory");');
eval('try { $reflection->newInstance(path: arg(".")); } catch (Throwable $e) { report("eval named", $e); }');
eval('try { $reflection->newInstance(arg(1), path: "."); } catch (Throwable $e) { report("eval positional and named", $e); }');
eval('try { $reflection->newInstance(...$none); } catch (Throwable $e) { report("eval empty spread", $e); }');
eval('try { $reflection->newInstance(...$one); } catch (Throwable $e) { report("eval positional spread", $e); }');
eval('try { $reflection->newInstance(...$named); } catch (Throwable $e) { report("eval named spread", $e); }');
eval('try { $reflection->newInstanceArgs(["path" => "."]); } catch (Throwable $e) { report("eval named array", $e); }');
"#);
    assert_eq!(out, r#"argument "."
static named: Error (Cannot directly construct Directory, use dir() instead)
argument 1
argument "."
static positional and named: ReflectionException <- Error (Class Directory does not have a constructor, so you cannot pass any constructor arguments)
static empty literal spread: Error (Cannot directly construct Directory, use dir() instead)
argument "."
static named literal spread: Error (Cannot directly construct Directory, use dir() instead)
static empty spread: Error (Cannot directly construct Directory, use dir() instead)
static positional spread: ReflectionException <- Error (Class Directory does not have a constructor, so you cannot pass any constructor arguments)
static named spread: Error (Cannot directly construct Directory, use dir() instead)
static mixed spread: ReflectionException <- Error (Class Directory does not have a constructor, so you cannot pass any constructor arguments)
argument "."
static spread then named: Error (Cannot directly construct Directory, use dir() instead)
static positional after named: Error (Cannot use positional argument after named argument during unpacking)
static duplicate name: Error (Named parameter $path overwrites previous argument)
static named array: ReflectionException <- Error (Class Directory does not have a constructor, so you cannot pass any constructor arguments)
static named array spread: ReflectionException <- Error (Class Directory does not have a constructor, so you cannot pass any constructor arguments)
static empty array spread: Error (Cannot directly construct Directory, use dir() instead)
argument "."
runtime named: Error (Cannot directly construct Directory, use dir() instead)
argument 1
argument "."
runtime positional and named: ReflectionException <- Error (Class Directory does not have a constructor, so you cannot pass any constructor arguments)
runtime empty literal spread: Error (Cannot directly construct Directory, use dir() instead)
argument "."
runtime named literal spread: Error (Cannot directly construct Directory, use dir() instead)
runtime empty spread: Error (Cannot directly construct Directory, use dir() instead)
runtime positional spread: ReflectionException <- Error (Class Directory does not have a constructor, so you cannot pass any constructor arguments)
runtime named spread: Error (Cannot directly construct Directory, use dir() instead)
runtime mixed spread: ReflectionException <- Error (Class Directory does not have a constructor, so you cannot pass any constructor arguments)
argument "."
runtime spread then named: Error (Cannot directly construct Directory, use dir() instead)
runtime positional after named: Error (Cannot use positional argument after named argument during unpacking)
runtime duplicate name: Error (Named parameter $path overwrites previous argument)
runtime named array: ReflectionException <- Error (Class Directory does not have a constructor, so you cannot pass any constructor arguments)
runtime named array spread: ReflectionException <- Error (Class Directory does not have a constructor, so you cannot pass any constructor arguments)
runtime empty array spread: Error (Cannot directly construct Directory, use dir() instead)
argument "."
eval named: Error (Cannot directly construct Directory, use dir() instead)
argument 1
eval positional and named: ReflectionException <- Error (Class Directory does not have a constructor, so you cannot pass any constructor arguments)
eval empty spread: Error (Cannot directly construct Directory, use dir() instead)
eval positional spread: ReflectionException <- Error (Class Directory does not have a constructor, so you cannot pass any constructor arguments)
eval named spread: Error (Cannot directly construct Directory, use dir() instead)
eval named array: ReflectionException <- Error (Class Directory does not have a constructor, so you cannot pass any constructor arguments)
"#);
}

/// A null or stream-context `$context` is accepted; any other runtime value throws the TypeError
/// that names its type.
#[test]
fn test_dir_object_checks_the_context_argument() {
    let out = compile_and_run(r#"<?php
mkdir("dx");
function pick(mixed $value): mixed {
    return $value;
}
$context = stream_context_create();
var_dump(dir("dx", null) instanceof Directory, dir("dx", $context) instanceof Directory, dir("dx", pick(null)) instanceof Directory);
foreach ([1, 1.5, "x", true, false, [], new stdClass(), fn() => 1] as $value) {
    try {
        dir("dx", pick($value));
    } catch (TypeError $e) {
        echo $e->getMessage(), "\n";
    }
}
"#);
    assert_eq!(out, r#"bool(true)
bool(true)
bool(true)
dir(): Argument #2 ($context) must be of type resource or null, int given
dir(): Argument #2 ($context) must be of type resource or null, float given
dir(): Argument #2 ($context) must be of type resource or null, string given
dir(): Argument #2 ($context) must be of type resource or null, true given
dir(): Argument #2 ($context) must be of type resource or null, false given
dir(): Argument #2 ($context) must be of type resource or null, array given
dir(): Argument #2 ($context) must be of type resource or null, stdClass given
dir(): Argument #2 ($context) must be of type resource or null, Closure given
"#);
}

/// A resource `$context` binds only when it is a stream context: a file, a directory or a closed
/// handle throws php-src's `TypeError` at the call line. `STDIN` and a local copy of it reach
/// `dir()` as unboxed resources, the others boxed (`fopen()` answers `resource|false`), and a
/// direct `stream_context_create()` binds unboxed. A context made in `eval()` binds like a
/// compiled one (compiled code cannot yet refuse an eval-made file handle, #3234).
#[test]
fn test_dir_object_refuses_a_resource_that_is_not_a_stream_context() {
    let out = compile_and_run(r#"<?php
mkdir("dx");
try {
    dir("dx", STDIN);
} catch (TypeError $e) {
    echo "stdin: ", $e->getMessage(), " @", $e->getLine(), "\n";
}
$in = STDIN;
try {
    dir("dx", $in);
} catch (TypeError $e) {
    echo "local stdin: ", $e->getMessage(), "\n";
}
$file = fopen("php://memory", "r");
try {
    dir("dx", $file);
} catch (TypeError $e) {
    echo $e->getMessage(), " @", $e->getLine(), "\n";
}
$directory = opendir(".");
foreach ([$file, $directory, stream_context_create(), eval("return stream_context_create();"), null] as $i => $context) {
    try {
        $opened = dir("dx", $context);
        echo $i, " ", get_class($opened), "\n";
    } catch (TypeError $e) {
        echo $i, " ", $e->getMessage(), " @", $e->getLine(), "\n";
    }
}
fclose($file);
try {
    dir("dx", $file);
} catch (TypeError $e) {
    echo "closed: ", $e->getMessage(), "\n";
}
var_dump(dir("dx", stream_context_create()) instanceof Directory);
"#);
    assert_eq!(out, r#"stdin: dir(): supplied resource is not a valid Stream-Context resource @4
local stdin: dir(): supplied resource is not a valid Stream-Context resource
dir(): supplied resource is not a valid Stream-Context resource @16
0 dir(): supplied resource is not a valid Stream-Context resource @23
1 dir(): supplied resource is not a valid Stream-Context resource @23
2 Directory
3 Directory
4 Directory
closed: dir(): supplied resource is not a valid Stream-Context resource
bool(true)
"#);
}

/// A `?int` context stays unboxed at the call (a tagged scalar): its null binds and its integer
/// throws the context TypeError, as in PHP. An elephc `?ptr` context binds its null and, being
/// seen as its integer address like by every `mixed`-taking builtin, is refused as an `int`.
#[test]
fn test_dir_object_checks_an_unboxed_nullable_context() {
    let out = compile_and_run(r#"<?php
mkdir("dx");
function maybe_int(?int $value): ?int {
    return $value;
}
function maybe_ptr(?ptr $value): ?ptr {
    return $value;
}
var_dump(dir("dx", maybe_int(null)) instanceof Directory);
try {
    dir("dx", maybe_int(1));
} catch (TypeError $e) {
    echo $e->getMessage(), " @", $e->getLine(), "\n";
}
var_dump(dir("dx", maybe_ptr(null)) instanceof Directory);
$x = 1;
try {
    dir("dx", maybe_ptr(ptr($x)));
} catch (TypeError $e) {
    echo $e->getMessage(), "\n";
}
"#);
    assert_eq!(out, r#"bool(true)
dir(): Argument #2 ($context) must be of type resource or null, int given @11
bool(true)
dir(): Argument #2 ($context) must be of type resource or null, int given
"#);
}

/// A user stream wrapper's `dir_*` methods back `read()`, `rewind()` and `close()`.
#[test]
fn test_dir_object_drives_a_user_stream_wrapper() {
    let out = compile_and_run(r#"<?php
class MemoryDirectory {
    public $context;
    private array $entries = [];
    private int $position = 0;

    public function dir_opendir(string $path, int $options): bool {
        $this->entries = ["one", "two"];
        return true;
    }

    public function dir_readdir(): string|false {
        return $this->entries[$this->position++] ?? false;
    }

    public function dir_rewinddir(): bool {
        $this->position = 0;
        return true;
    }

    public function dir_closedir(): bool {
        echo "wrapper closed\n";
        return true;
    }
}
stream_wrapper_register("mem", MemoryDirectory::class);
$d = dir("mem://list");
var_dump($d->path, $d->read(), $d->read(), $d->read());
$d->rewind();
var_dump($d->read());
$d->close();
echo "after close\n";
"#);
    assert_eq!(out, r#"string(10) "mem://list"
string(3) "one"
string(3) "two"
bool(false)
string(3) "one"
wrapper closed
after close
"#);
}

/// Directory refuses clone, serialize and unserialize, compares by its properties and dumps its
/// two properties.
#[test]
fn test_dir_object_refuses_clone_and_serialization() {
    let out = compile_and_run(r#"<?php
mkdir("ds");
$d = dir("ds");
try {
    $copy = clone $d;
} catch (Error $e) {
    echo $e->getMessage(), "\n";
}
try {
    serialize($d);
} catch (Exception $e) {
    echo $e->getMessage(), "\n";
}
try {
    unserialize('O:9:"Directory":0:{}');
} catch (Exception $e) {
    echo $e->getMessage(), "\n";
}
$other = dir("ds");
var_dump($d == $d, $d == $other, $d === $other);
echo count(get_object_vars($d)), "\n";
echo implode(",", array_keys((array) $d)), "\n";
var_dump($d);
"#);
    assert_eq!(out, r#"Trying to clone an uncloneable object of class Directory
Serialization of 'Directory' is not allowed
Unserialization of 'Directory' is not allowed
bool(true)
bool(false)
bool(false)
2
path,handle
object(Directory)#1 (2) {
  ["path"]=>
  string(2) "ds"
  ["handle"]=>
  resource(5) of type (stream)
}
"#);
}

/// Evaluated code reaches the compiled `dir()` and the same construction refusals.
#[test]
fn test_dir_object_works_in_eval() {
    let out = compile_and_run(r#"<?php
mkdir("de");
touch("de/a.txt");
eval('$d = dir("de"); $names = []; while (($entry = $d->read()) !== false) { $names[] = $entry; } sort($names); echo get_class($d), ":", implode(",", $names), "\n"; $d->close();');
eval('function eval_arg() { echo "argument evaluated\n"; } try { new Directory(eval_arg()); } catch (Error $e) { echo $e->getMessage(), "\n"; }');
eval('$name = "Directory"; try { new $name(); } catch (Error $e) { echo $e->getMessage(), "\n"; }');
eval('try { (new ReflectionClass("Directory"))->newInstance(); } catch (Error $e) { echo $e->getMessage(), "\n"; }');
eval('var_dump(@dir("missing"));');
"#);
    assert_eq!(out, r#"Directory:.,..,a.txt
Cannot directly construct Directory, use dir() instead
Cannot directly construct Directory, use dir() instead
Cannot directly construct Directory, use dir() instead
bool(false)
"#);
}

/// `$directory` binds as PHP's coercive `string`: scalars and `Stringable` objects convert, an array
/// or another object throws `TypeError` before the context is checked, and a NUL byte in a
/// converted value throws `ValueError`; dynamic and first-class calls bind the same way.
#[test]
fn test_dir_object_binds_the_directory_argument() {
    let out = compile_and_run(r#"<?php
function pick(mixed $v): mixed { return $v; }
mkdir("1"); mkdir("1.5"); mkdir("dd");
class S { public function __toString(): string { return "dd"; } }
class N { public function __toString(): string { return "d\0d"; } }
var_dump(dir(1)->path, dir(1.5)->path, dir(new S())->path, dir(pick(new S()))->path);
foreach ([[], new stdClass(), new N(), "x\0y"] as $v) {
    try { dir(pick($v)); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
}
try { dir([]); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { dir(new stdClass()); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { dir(pick([]), pick(5)); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { dir(pick("a\0"), pick(5)); } catch (Throwable $e) { echo $e->getMessage(), "\n"; }
var_dump(@dir(null));
$name = $argc > 5 ? "opendir" : "dir";
var_dump($name("dd") instanceof Directory, call_user_func("dir", "dd") instanceof Directory, array_map("dir", ["dd"])[0] instanceof Directory);
$f = dir(...);
var_dump($f(new S())->path);
try { $name(pick([])); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"#);
    assert_eq!(out, r#"string(1) "1"
string(3) "1.5"
string(2) "dd"
string(2) "dd"
TypeError: dir(): Argument #1 ($directory) must be of type string, array given
TypeError: dir(): Argument #1 ($directory) must be of type string, stdClass given
ValueError: dir(): Argument #1 ($directory) must not contain any null bytes
ValueError: dir(): Argument #1 ($directory) must not contain any null bytes
dir(): Argument #1 ($directory) must be of type string, array given
dir(): Argument #1 ($directory) must be of type string, stdClass given
dir(): Argument #1 ($directory) must be of type string, array given
dir(): Argument #1 ($directory) must not contain any null bytes
bool(false)
bool(true)
bool(true)
bool(true)
string(2) "dd"
dir(): Argument #1 ($directory) must be of type string, array given
"#);
}

/// Under `strict_types=1` only a string binds, for a direct call, a boxed value and a dynamic call.
#[test]
fn test_dir_object_binds_strictly_under_strict_types() {
    let out = compile_and_run(r#"<?php
declare(strict_types=1);
function pick(mixed $v): mixed { return $v; }
mkdir("1");
try { dir(1); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { dir(pick(1)); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
$name = $argc > 5 ? "opendir" : "dir";
try { $name(1); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
var_dump(dir("1")->path);
"#);
    assert_eq!(out, r#"dir(): Argument #1 ($directory) must be of type string, int given
dir(): Argument #1 ($directory) must be of type string, int given
dir(): Argument #1 ($directory) must be of type string, int given
string(1) "1"
"#);
}

/// A failed `dir()` names the stream wrapper's reason, exactly like `php_stream_opendir()`:
/// `"Class::dir_opendir" call failed` when the method returns false, `"Class::dir_opendir"
/// is not implemented` when it is missing, plain `not implemented` for `php://`, an
/// `Unable to find the wrapper` warning first for an unknown scheme, and `strerror(errno)`
/// for a libc failure. Expected texts captured from `php -n` 8.5.10 on this program.
#[test]
fn test_dir_object_failure_reasons_follow_the_wrapper() {
    let out = compile_and_run_capture(r#"<?php
class BadDir { public $context; public function dir_opendir(string $p, int $o): bool { return false; } }
class NoOpen { public $context; }
stream_wrapper_register("bad", "BadDir");
stream_wrapper_register("noopen", "NoOpen");
foreach (["bad://x", "noopen://x", "php://memory", "nosuch://x", "missing"] as $path) {
    var_dump(dir($path));
}
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        "bool(false)\nbool(false)\nbool(false)\nbool(false)\nbool(false)\n"
    );
    let expected = [
        "Warning: dir(bad://x): Failed to open directory: \"BadDir::dir_opendir\" call failed in ",
        "Warning: dir(noopen://x): Failed to open directory: \"NoOpen::dir_opendir\" is not implemented in ",
        "Warning: dir(php://memory): Failed to open directory: not implemented in ",
        "Warning: dir(): Unable to find the wrapper \"nosuch\" - did you forget to enable it when you configured PHP? in ",
        "Warning: dir(nosuch://x): Failed to open directory: No such file or directory in ",
        "Warning: dir(missing): Failed to open directory: No such file or directory in ",
    ];
    for warning in expected {
        assert!(out.stderr.contains(warning), "missing {warning} in {}", out.stderr);
    }
    // every warning is reported at the dir() call's line (line 7 of the fixture)
    assert_eq!(out.stderr.matches(" on line 7").count(), 6, "{}", out.stderr);
}

/// A wrapper that unregisters its own scheme inside `dir_opendir()` still gets named in the
/// warning (the class name comes from the static class table, not the freed registry string),
/// and a wrapper whose `__destruct()` opens another directory cannot replace the outer
/// failure's reason. Expected texts captured from `php -n` 8.5.10 on this program.
#[test]
fn test_dir_object_failure_reason_survives_wrapper_side_effects() {
    let out = compile_and_run_capture(r#"<?php
class Dd {
    public $context;
    public function dir_opendir(string $p, int $o): bool {
        stream_wrapper_unregister("dd");
        return false;
    }
}
class Ee {
    public $context;
    public function dir_opendir(string $p, int $o): bool { return false; }
    public function __destruct() { @dir("/missing-inner"); }
}
stream_wrapper_register("dd", "Dd");
stream_wrapper_register("ee", "Ee");
var_dump(dir("dd://x"));
var_dump(dir("ee://y"));
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "bool(false)\nbool(false)\n");
    let expected = [
        ("Warning: dir(dd://x): Failed to open directory: \"Dd::dir_opendir\" call failed in ", " on line 16"),
        ("Warning: dir(ee://y): Failed to open directory: \"Ee::dir_opendir\" call failed in ", " on line 17"),
    ];
    for (warning, line) in expected {
        assert!(out.stderr.contains(warning), "missing {warning} in {}", out.stderr);
        assert!(out.stderr.contains(line), "missing {line} in {}", out.stderr);
    }
    assert_eq!(out.stderr.matches(" on line ").count(), 2, "{}", out.stderr);
}

/// An error handler that runs code between the two warnings of an unknown scheme cannot shift
/// the second warning's line: both warnings are still reported at the `dir()` call's line.
/// Expected output captured from `php -n` 8.5.10 on this program.
#[test]
fn test_dir_object_failure_keeps_the_call_line_under_an_error_handler() {
    let out = compile_and_run(r#"<?php
$depth = 0;
set_error_handler(function (int $no, string $str, string $file, int $line) use (&$depth): bool {
    echo "handler@$line: $str\n";
    if ($depth++ === 0) {
        $undefined;
    }
    return true;
});
var_dump(dir("nosuch://x"));
"#);
    assert_eq!(out, r#"handler@10: dir(): Unable to find the wrapper "nosuch" - did you forget to enable it when you configured PHP?
handler@10: dir(nosuch://x): Failed to open directory: No such file or directory
bool(false)
"#);
}

/// A local path that merely contains `://` after a `/` is not a wrapper scheme: it fails with
/// plain `strerror(errno)` and no `Unable to find the wrapper` warning, exactly like `php -n`.
#[test]
fn test_dir_object_local_paths_containing_a_scheme_separator_stay_local() {
    let out = compile_and_run_capture(r#"<?php
var_dump(dir("./parent/name://missing"));
var_dump(dir("a/b://c"));
"#);
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "bool(false)\nbool(false)\n");
    let expected = [
        "Warning: dir(./parent/name://missing): Failed to open directory: No such file or directory in ",
        "Warning: dir(a/b://c): Failed to open directory: No such file or directory in ",
    ];
    for warning in expected {
        assert!(out.stderr.contains(warning), "missing {warning} in {}", out.stderr);
    }
    assert!(!out.stderr.contains("Unable to find the wrapper"), "{}", out.stderr);
    assert_eq!(out.stderr.matches(" on line 2").count(), 1, "{}", out.stderr);
    assert_eq!(out.stderr.matches(" on line 3").count(), 1, "{}", out.stderr);
}
