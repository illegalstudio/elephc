//! Purpose:
//! Tests the argument checks of calls the reflection API makes: `invoke()`, `newInstance()`,
//! `ReflectionAttribute::newInstance()` and their array forms.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Every expected output was produced by PHP 8.5; paths are cut to the file name.

use super::*;

/// Arguments are converted or refused as the callee does, and an error names the internal call.
#[test]
fn test_reflection_calls_check_declared_parameter_types() {
    let out = compile_and_run(
        r##"<?php
function short(string $text): string { return str_replace(__DIR__ . '/', '', $text); }
class P {}
class Q extends P {}
class Base { public function __construct(public int $n, string ...$m) {} }
class A extends Base {
    public function m(int $k) { return $k; }
    public static function s(array $q) { return count($q); }
    public function o(?P $p, self|int|null $q = null) { return $p === null ? 'null' : get_class($p); }
    public function n(?int $p, float|string $q = 1.0) { return [$p, $q]; }
    public function v(string ...$m) { return $m; }
    public function r(int &$x, ?int $y) { $x++; return $y; }
}
function f(int $x) { return $x; }
$bad = $argc > 0 ? 'zz' : 1;
$a = new A(1);
$m = fn($name, ...$args) => (new ReflectionMethod('A', $name))->invokeArgs($a, $args);
$pair = ['5', '6'];
$ref = &$pair[0];
$copy = &$pair[1];
$calls = [
    fn() => (new ReflectionClass('A'))->newInstance($bad),
    fn() => (new ReflectionClass('A'))->newInstanceArgs([1, []]),
    fn() => (new ReflectionClass('A'))->newInstance(),
    fn() => (new ReflectionMethod('A', 'm'))->invoke($a, $bad),
    fn() => (new ReflectionMethod('A', 's'))->invokeArgs(null, [$bad]),
    fn() => (new ReflectionFunction('f'))->invoke($bad),
    fn() => (new ReflectionFunction(fn(?P $p) => 1))->invoke($bad),
    fn() => (new ReflectionMethod('A', 'n'))->invokeArgs($a, ['q' => [], 'p' => 1]),
    fn() => $m('o', new Q), fn() => $m('o', null, $a), fn() => $m('o', new Q, new Q),
    fn() => $m('n', '12'), fn() => $m('n', null, 'x'), fn() => $m('n', '12', '3'), fn() => $m('n', true, 4),
    fn() => $m('v', 1, 2.5, true), fn() => $m('s', [1, 2]),
    function () use ($a, &$pair) { return [(new ReflectionMethod('A', 'r'))->invokeArgs($a, $pair), $pair]; },
];
foreach ($calls as $i => $call) {
    try { echo $i, ' ', json_encode($call()), "\n"; } catch (TypeError $e) {
        echo $i, ' ', get_class($e), ': ', short($e->getMessage()), ' @', $e->getLine(), "\n", short($e->getTraceAsString()), "\n", short(json_encode($e->getTrace()[0], JSON_UNESCAPED_SLASHES)), "\n";
    }
}
"##,
    );
    assert_eq!(
        out,
        r##"0 0 TypeError: Base::__construct(): Argument #1 ($n) must be of type int, string given @5
#0 [internal function]: Base->__construct('zz')
#1 test.php(22): ReflectionClass->newInstance('zz')
#2 test.php(36): {closure:test.php:22}()
#3 {main}
{"function":"__construct","class":"Base","type":"->","args":["zz"]}
1 1 TypeError: Base::__construct(): Argument #2 must be of type string, array given @5
#0 [internal function]: Base->__construct(1, Array)
#1 test.php(23): ReflectionClass->newInstanceArgs(Array)
#2 test.php(36): {closure:test.php:23}()
#3 {main}
{"function":"__construct","class":"Base","type":"->","args":[1,[]]}
2 2 ArgumentCountError: Too few arguments to function Base::__construct(), 0 passed and exactly 1 expected @5
#0 [internal function]: Base->__construct()
#1 test.php(24): ReflectionClass->newInstance()
#2 test.php(36): {closure:test.php:24}()
#3 {main}
{"function":"__construct","class":"Base","type":"->","args":[]}
3 3 TypeError: A::m(): Argument #1 ($k) must be of type int, string given @7
#0 [internal function]: A->m('zz')
#1 test.php(25): ReflectionMethod->invoke(Object(A), 'zz')
#2 test.php(36): {closure:test.php:25}()
#3 {main}
{"function":"m","class":"A","type":"->","args":["zz"]}
4 4 TypeError: A::s(): Argument #1 ($q) must be of type array, string given @8
#0 [internal function]: A::s('zz')
#1 test.php(26): ReflectionMethod->invokeArgs(NULL, Array)
#2 test.php(36): {closure:test.php:26}()
#3 {main}
{"function":"s","class":"A","type":"::","args":["zz"]}
5 5 TypeError: f(): Argument #1 ($x) must be of type int, string given @14
#0 [internal function]: f('zz')
#1 test.php(27): ReflectionFunction->invoke('zz')
#2 test.php(36): {closure:test.php:27}()
#3 {main}
{"function":"f","args":["zz"]}
6 6 TypeError: {closure:{closure:test.php:28}:28}(): Argument #1 ($p) must be of type ?P, string given @28
#0 [internal function]: {closure:{closure:test.php:28}:28}('zz')
#1 test.php(28): ReflectionFunction->invoke('zz')
#2 test.php(36): {closure:test.php:28}()
#3 {main}
{"function":"{closure:{closure:test.php:28}:28}","args":["zz"]}
7 7 TypeError: A::n(): Argument #2 ($q) must be of type string|float, array given @10
#0 [internal function]: A->n(1, Array)
#1 test.php(29): ReflectionMethod->invokeArgs(Object(A), Array)
#2 test.php(36): {closure:test.php:29}()
#3 {main}
{"function":"n","class":"A","type":"->","args":[1,[]]}
8 "Q"
9 "null"
10 10 TypeError: A::o(): Argument #2 ($q) must be of type A|int|null, Q given @9
#0 [internal function]: A->o(Object(Q), Object(Q))
#1 test.php(17): ReflectionMethod->invokeArgs(Object(A), Array)
#2 test.php(30): {closure:test.php:17}('o', Object(Q), Object(Q))
#3 test.php(36): {closure:test.php:30}()
#4 {main}
{"function":"o","class":"A","type":"->","args":[{},{}]}
11 [12,1]
12 [null,"x"]
13 [12,"3"]
14 [1,4]
15 ["1","2.5","1"]
16 2
17 [6,[6,"6"]]
"##
    );
}

/// An attribute's constructor is called from the line the attribute is written on.
#[test]
fn test_attribute_constructor_errors_name_the_attribute_line() {
    let out = compile_and_run(
        r##"<?php
function short(string $text): string { return str_replace(__DIR__ . '/', '', $text); }
#[Attribute]
class A {
    public function __construct(public int $n, ?float $z = null) { if ($n > 9) { throw new Exception('Test'); } }
}
class Foo {
    #[A(
       50)]
    public function thrown() {}
    #[A('zz')]
    function refused() {}
    #[A]
    function missing() {}
    #[A('3', '1.5')]
    function converted() {}
}
foreach (['thrown', 'refused', 'missing', 'converted'] as $name) {
    try {
        var_dump((new ReflectionMethod('Foo', $name))->getAttributes()[0]->newInstance()->n);
    } catch (Throwable $e) {
        echo short($e->getMessage()), ' @', $e->getLine(), "\n", short($e->getTraceAsString()), "\n", short(json_encode($e->getTrace()[0], JSON_UNESCAPED_SLASHES)), "\n";
    }
}
"##,
    );
    assert_eq!(
        out,
        r##"Test @5
#0 test.php(8): A->__construct(50)
#1 test.php(20): ReflectionAttribute->newInstance()
#2 {main}
{"file":"test.php","line":8,"function":"__construct","class":"A","type":"->","args":[50]}
A::__construct(): Argument #1 ($n) must be of type int, string given, called in test.php on line 11 @5
#0 test.php(11): A->__construct('zz')
#1 test.php(20): ReflectionAttribute->newInstance()
#2 {main}
{"file":"test.php","line":11,"function":"__construct","class":"A","type":"->","args":["zz"]}
Too few arguments to function A::__construct(), 0 passed in test.php on line 13 and at least 1 expected @5
#0 test.php(13): A->__construct()
#1 test.php(20): ReflectionAttribute->newInstance()
#2 {main}
{"file":"test.php","line":13,"function":"__construct","class":"A","type":"->","args":[]}
int(3)
"##
    );
}

/// `invokeArgs()` refuses a call that leaves out a required argument, before the target runs.
#[test]
fn test_reflection_invoke_args_requires_its_arguments() {
    let out = compile_and_run(
        r##"<?php
function z(){ echo "ran\n"; }
class M { function m(){ echo "m\n"; } }
function t($f){ try { $f(); } catch (\Throwable $e) { echo get_class($e),": ",$e->getMessage(),"\n"; } }
t(function(){ (new ReflectionFunction('z'))->invokeArgs(); });
t(function(){ (new ReflectionMethod('M','m'))->invokeArgs(new M); });
t(function(){ (new ReflectionMethod('M','m'))->invokeArgs(); });
t(function(){ (new ReflectionMethod('M','m'))->invoke(); });
foreach (['ReflectionFunction','ReflectionMethod'] as $c) { $m = new ReflectionMethod($c,'invokeArgs'); echo $c," ",$m->getNumberOfRequiredParameters(),"\n"; foreach ($m->getParameters() as $p) echo $p,"\n"; }
"##,
    );
    assert_eq!(
        out,
        r##"ArgumentCountError: ReflectionFunction::invokeArgs() expects exactly 1 argument, 0 given
ArgumentCountError: ReflectionMethod::invokeArgs() expects exactly 2 arguments, 1 given
ArgumentCountError: ReflectionMethod::invokeArgs() expects exactly 2 arguments, 0 given
ArgumentCountError: ReflectionMethod::invoke() expects at least 1 argument, 0 given
ReflectionFunction 1
Parameter #0 [ <required> array $args ]
ReflectionMethod 2
Parameter #0 [ <required> ?object $object ]
Parameter #1 [ <required> array $args ]
"##
    );
}

/// The frame of a refused reflected call hides `#[SensitiveParameter]` values, and every value
/// under `zend.exception_ignore_args=1`.
#[test]
fn test_reflection_refused_call_trace_hides_arguments() {
    let source = r##"<?php
class K { function m(#[SensitiveParameter] string $password, #[\SensitiveParameter] int ...$n) {} static function s(string $u, #[SensitiveParameter] string $p, int $c = 0) {} }
function show($f) {
    try { $f(); } catch (Throwable $e) {
        $frame = $e->getTrace()[0];
        foreach ($frame['args'] ?? [] as $key => $arg) { echo $key, '=', $arg instanceof SensitiveParameterValue ? 'hidden ' . $arg->getValue() : gettype($arg), ' '; }
        echo isset($frame['args']) ? '' : 'none ', strtok($e->getTraceAsString(), "\n"), "\n";
    }
}
show(function () { (new ReflectionMethod('K', 'm'))->invoke(new K, 's3cret', 1, 'bad'); });
show(function () { (new ReflectionMethod('K', 'm'))->invokeArgs(new K, ['password' => 's3cret', 'x' => 1, 'y' => 'bad']); });
show(function () { (new ReflectionMethod('K', 's'))->invokeArgs(null, ['c' => 'bad', 'p' => 'pw', 'u' => 'me']); });
show(function () { (new ReflectionMethod('K', 's'))->invoke(null, 'me'); });
"##;
    assert_eq!(
        compile_and_run(source),
        r##"0=hidden s3cret 1=hidden 1 2=hidden bad #0 [internal function]: K->m(Object(SensitiveParameterValue), Object(SensitiveParameterValue), Object(SensitiveParameterValue))
0=hidden s3cret x=hidden 1 y=hidden bad #0 [internal function]: K->m(Object(SensitiveParameterValue), x: Object(SensitiveParameterValue), y: Object(SensitiveParameterValue))
0=string 1=hidden pw 2=string #0 [internal function]: K::s('me', Object(SensitiveParameterValue), 'bad')
0=string #0 [internal function]: K::s('me')
"##
    );
    let ini = [("zend.exception_ignore_args".to_string(), "1".to_string())];
    assert_eq!(
        compile_and_run_capture_with_ini(source, &ini).stdout,
        r##"none #0 [internal function]: K->m()
none #0 [internal function]: K->m()
none #0 [internal function]: K::s()
none #0 [internal function]: K::s()
"##
    );
}

/// Integer keys given to `invokeArgs()` and `newInstanceArgs()` only order the arguments.
#[test]
fn test_reflection_invoke_args_ignores_integer_keys() {
    let out = compile_and_run(
        r##"<?php
function f(string $a, int $b = 5, ...$rest) { return "$a/$b/" . json_encode($rest); }
class C { public $v; function __construct(string $a, int $b) { $this->v = "$a-$b"; } function m(string $a, int $b) { return "$a+$b"; } }
function append(&$x, $y) { $x .= $y; }
$f = new ReflectionFunction('f');
echo $f->invokeArgs([1 => 'hello', 2 => 7]), "\n";
echo $f->invokeArgs([5 => 'x', 3 => 4, 9 => 'z', 'k' => 1]), "\n";
echo $f->invokeArgs([7 => 'x', 'b' => '4']), "\n";
echo (new ReflectionMethod('C', 'm'))->invokeArgs(new C('a', 1), [4 => 'q', 2 => 3]), "\n";
echo (new ReflectionClass('C'))->newInstanceArgs([4 => 'q', 2 => 3])->v, "\n";
$v = 'a';
(new ReflectionFunction('append'))->invokeArgs([3 => &$v, 1 => 'b']);
echo $v, "\n";
foreach ([[3 => 'x', 4 => 'bad'], ['b' => 1, 0 => 'x']] as $args) {
    try { echo $f->invokeArgs($args); } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; }
}
"##,
    );
    assert_eq!(
        out,
        r##"hello/7/[]
x/4/{"0":"z","k":1}
x/4/[]
q+3
q-3
ab
TypeError: f(): Argument #2 ($b) must be of type int, string given
Error: Cannot use positional argument after named argument
"##
    );
}

/// Sort functions called through reflection honor `$flags`.
#[test]
fn test_reflection_invokes_sorts_with_flags() {
    let out = compile_and_run(
        r##"<?php
foreach (['sort', 'rsort', 'asort', 'arsort'] as $name) {
    $sort = new ReflectionFunction($name);
    foreach ([SORT_REGULAR, SORT_NUMERIC, SORT_STRING, SORT_STRING | SORT_FLAG_CASE, SORT_NATURAL, SORT_NATURAL | SORT_FLAG_CASE] as $flags) {
        $numbers = [2, 10, 1];
        $names = ['b' => 'img12', 'a' => 'IMG2', 'C' => 'img10'];
        $sort->invokeArgs([&$numbers, $flags]);
        $sort->invokeArgs(['array' => &$names, 'flags' => $flags]);
        echo $name, ' ', $flags, ' ', json_encode($numbers), ' ', json_encode($names), "\n";
    }
}
"##,
    );
    assert_eq!(
        out,
        r##"sort 0 [1,2,10] ["IMG2","img10","img12"]
sort 1 [1,2,10] ["img12","IMG2","img10"]
sort 2 [1,10,2] ["IMG2","img10","img12"]
sort 10 [1,10,2] ["img10","img12","IMG2"]
sort 6 [1,2,10] ["IMG2","img10","img12"]
sort 14 [1,2,10] ["IMG2","img10","img12"]
rsort 0 [10,2,1] ["img12","img10","IMG2"]
rsort 1 [10,2,1] ["img12","IMG2","img10"]
rsort 2 [2,10,1] ["img12","img10","IMG2"]
rsort 10 [2,10,1] ["IMG2","img12","img10"]
rsort 6 [10,2,1] ["img12","img10","IMG2"]
rsort 14 [10,2,1] ["img12","img10","IMG2"]
asort 0 {"2":1,"0":2,"1":10} {"a":"IMG2","C":"img10","b":"img12"}
asort 1 {"2":1,"0":2,"1":10} {"b":"img12","a":"IMG2","C":"img10"}
asort 2 {"2":1,"1":10,"0":2} {"a":"IMG2","C":"img10","b":"img12"}
asort 10 {"2":1,"1":10,"0":2} {"C":"img10","b":"img12","a":"IMG2"}
asort 6 {"2":1,"0":2,"1":10} {"a":"IMG2","C":"img10","b":"img12"}
asort 14 {"2":1,"0":2,"1":10} {"a":"IMG2","C":"img10","b":"img12"}
arsort 0 {"1":10,"0":2,"2":1} {"b":"img12","C":"img10","a":"IMG2"}
arsort 1 {"1":10,"0":2,"2":1} {"b":"img12","a":"IMG2","C":"img10"}
arsort 2 [2,10,1] {"b":"img12","C":"img10","a":"IMG2"}
arsort 10 [2,10,1] {"a":"IMG2","b":"img12","C":"img10"}
arsort 6 {"1":10,"0":2,"2":1} {"b":"img12","C":"img10","a":"IMG2"}
arsort 14 {"1":10,"0":2,"2":1} {"b":"img12","C":"img10","a":"IMG2"}
"##
    );
}

/// A reflected builtin that moves array entries moves their references, not copies of the values.
#[test]
fn test_reflection_invoked_reordering_keeps_references() {
    let out = compile_and_run_with_heap_debug(
        r##"<?php
function plain($fn) {
    $x = 2;
    $a = ['q' => &$x, 'b' => 10, 'c' => 1];
    (new ReflectionFunction($fn))->invokeArgs([&$a]);
    $x = 99;
    $shown = array_values($a);
    if ($fn === 'shuffle') { sort($shown); }
    echo $fn, json_encode($shown), "\n";
}
function flagged($fn) {
    $x = 2;
    $a = ['q' => &$x, 'b' => 10, 'c' => 1];
    (new ReflectionFunction($fn))->invokeArgs([&$a, SORT_STRING]);
    $x = 99;
    echo $fn, json_encode(array_values($a)), "\n";
}
foreach (['sort', 'rsort', 'asort', 'arsort', 'ksort', 'krsort'] as $fn) {
    plain($fn);
    flagged($fn);
}
foreach (['natsort', 'natcasesort', 'shuffle'] as $fn) { plain($fn); }
function compared($fn) {
    $x = 2;
    $a = ['q' => &$x, 'b' => 10, 'c' => 1];
    (new ReflectionFunction($fn))->invokeArgs([&$a, fn($l, $r) => $l <=> $r]);
    $x = 99;
    echo $fn, json_encode($a), "\n";
}
foreach (['usort', 'uasort', 'uksort'] as $fn) { compared($fn); }
function added($fn) {
    $x = 1;
    $a = [4, &$x, 5];
    (new ReflectionFunction($fn))->invokeArgs([&$a, 0]);
    $x = 7;
    echo $fn, json_encode($a), "\n";
}
function removed($fn) {
    $x = 1;
    $a = [4, &$x, 5];
    (new ReflectionFunction($fn))->invokeArgs([&$a]);
    $x = 7;
    echo $fn, json_encode($a), "\n";
}
added('array_unshift');
added('array_push');
removed('array_shift');
removed('array_pop');
"##,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        r##"sort[1,99,10]
sort[1,10,99]
rsort[10,99,1]
rsort[99,10,1]
asort[1,99,10]
asort[1,10,99]
arsort[10,99,1]
arsort[99,10,1]
ksort[10,1,99]
ksort[10,1,99]
krsort[99,1,10]
krsort[99,1,10]
natsort[1,99,10]
natcasesort[1,99,10]
shuffle[1,10,99]
usort[1,99,10]
uasort{"c":1,"q":99,"b":10}
uksort{"b":10,"c":1,"q":99}
array_unshift[0,4,7,5]
array_push[4,7,5,0]
array_shift[7,5]
array_pop[4,7]
"##
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Converting an argument passed by value leaves the caller's referenced variable alone, named or not.
#[test]
fn test_reflection_converts_by_value_copies_of_referenced_arguments() {
    let out = compile_and_run_with_heap_debug(
        r##"<?php
function whole(int $n, float $r = 0.0) { return json_encode([$n, $r]); }
function writes(int &$n, int $m) { $n++; $m++; }
function named() {
    $x = '12';
    $y = '3';
    echo (new ReflectionFunction('whole'))->invokeArgs(['n' => &$x]);
    echo (new ReflectionFunction('whole'))->invokeArgs(['r' => &$y, 'n' => &$x]);
    echo (new ReflectionFunction('whole'))->invokeArgs([&$x, &$y]), "\n";
    var_dump($x, $y);
    (new ReflectionFunction('writes'))->invokeArgs(['m' => &$y, 'n' => &$x]);
    var_dump($x, $y);
}
named();
"##,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        r##"[12,0][12,3][12,3]
string(2) "12"
string(1) "3"
int(13)
string(1) "3"
"##
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A typed variadic reads the variable behind a referenced entry before converting it.
#[test]
fn test_unpacked_references_convert_in_typed_variadics() {
    let out = compile_and_run_with_heap_debug(
        r##"<?php
function floats(int $n, float ...$rest) { return json_encode([$n, $rest]); }
function words(int $n, string ...$rest) { $rest[0] = 'own'; return json_encode([$n, $rest]); }
class Caller {
    public $f;
    public function run(array $args): mixed { $f = $this->f; return $f(...$args); }
}
function variadic() {
    $caller = new Caller;
    $y = 2.5;
    $i = 4;
    $word = str_repeat('q', 3);
    $caller->f = 'floats';
    echo $caller->run([1, &$y]), $caller->run([1, &$i, 'z' => &$y]), $caller->run([1, 3.5, &$y]), "\n";
    $caller->f = 'words';
    echo $caller->run([1, &$word]), $caller->run([1, &$word, 'z' => &$i]), "\n";
    $f = new ReflectionFunction('floats');
    echo $f->invokeArgs([1, &$y]), $f->invokeArgs([1, &$i, 'z' => &$y]), "\n";
    var_dump($y, $i, $word);
}
variadic();
"##,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        r##"[1,[2.5]][1,{"0":4,"z":2.5}][1,[3.5,2.5]]
[1,["own"]][1,{"0":"own","z":"4"}]
[1,[2.5]][1,{"0":4,"z":2.5}]
float(2.5)
int(4)
string(3) "qqq"
"##
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Internal functions, methods, parameters and classes carry the attributes php-src declares.
#[test]
fn test_reflection_reads_attributes_of_internal_declarations() {
    let out = compile_and_run_with_heap_debug(
        r##"<?php
function attributes($reflector) {
    $out = [];
    foreach ($reflector->getAttributes() as $attribute) { $out[] = $attribute->getName() . json_encode($attribute->getArguments()); }
    return $out === [] ? '-' : implode(' ', $out);
}
foreach (['strftime', 'date_sunset', 'lcg_value', 'strptime', 'assert_options', 'utf8_encode', 'socket_set_timeout', 'strlen'] as $name) {
    $function = new ReflectionFunction($name);
    echo $name, ' ', json_encode($function->isDeprecated()), ' ', attributes($function), "\n";
}
foreach ([['SplObjectStorage', 'attach'], ['SplObjectStorage', 'count'], ['SplFixedArray', '__wakeup'], ['ReflectionParameter', 'getClass'], ['ReflectionProperty', 'setAccessible'], ['DateTimeImmutable', 'modify']] as [$class, $name]) {
    $method = new ReflectionMethod($class, $name);
    echo $class, '::', $name, ' ', json_encode($method->isDeprecated()), ' ', attributes($method), "\n";
}
foreach (['password_hash', 'hash_equals', 'hash_hmac'] as $name) {
    foreach ((new ReflectionFunction($name))->getParameters() as $parameter) { echo $name, ' $', $parameter->getName(), ' ', attributes($parameter), "\n"; }
}
foreach (['stdClass', 'Attribute', 'NoDiscard', 'ArrayObject'] as $name) { echo $name, ' ', attributes(new ReflectionClass($name)), "\n"; }
$deprecated = (new ReflectionFunction('lcg_value'))->getAttributes()[0]->newInstance();
echo $deprecated->since, ' ', $deprecated->message, "\n";
"##,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        r##"strftime true Deprecated{"since":"8.1","message":"use IntlDateFormatter::format() instead"}
date_sunset true Deprecated{"since":"8.1","message":"use date_sun_info() instead"}
lcg_value true Deprecated{"since":"8.4","message":"use \\Random\\Randomizer::getFloat() instead"}
strptime true Deprecated{"since":"8.2","message":"use date_parse_from_format() (for locale-independent parsing), or IntlDateFormatter::parse() (for locale-dependent parsing) instead"}
assert_options true Deprecated{"since":"8.3"}
utf8_encode true Deprecated{"since":"8.2","message":"visit the php.net documentation for various alternatives"}
socket_set_timeout true Deprecated{"since":"8.5","message":"use stream_set_timeout() instead"}
strlen false -
SplObjectStorage::attach true Deprecated{"since":"8.5","message":"use method SplObjectStorage::offsetSet() instead"}
SplObjectStorage::count false -
SplFixedArray::__wakeup true Deprecated{"since":"8.4","message":"this method is obsolete, as serialization hooks are provided by __unserialize() and __serialize()"}
ReflectionParameter::getClass true Deprecated{"since":"8.0","message":"use ReflectionParameter::getType() instead"}
ReflectionProperty::setAccessible true Deprecated{"since":"8.5","message":"as it has no effect since PHP 8.1"}
DateTimeImmutable::modify false NoDiscard{"message":"as DateTimeImmutable::modify() does not modify the object itself"}
password_hash $password SensitiveParameter[]
password_hash $algo -
password_hash $options -
hash_equals $known_string SensitiveParameter[]
hash_equals $user_string SensitiveParameter[]
hash_hmac $algo -
hash_hmac $data -
hash_hmac $key SensitiveParameter[]
hash_hmac $binary -
stdClass AllowDynamicProperties[]
Attribute Attribute[1]
NoDiscard Attribute[6]
ArrayObject -
8.4 use \Random\Randomizer::getFloat() instead
"##
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Reflecting a class that forbids dynamic properties does not open it to them.
#[test]
fn test_reflection_keeps_dynamic_property_refusals() {
    let out = compile_and_run_with_heap_debug(
        r##"<?php
readonly class Fixed { public function __construct(public int $a = 1) {} }
function write($object, ReflectionClass $class) {
    echo $class->getName(), ' ', $class->isReadOnly() ? 'readonly' : 'mutable', "\n";
    try { $object->extra = 1; } catch (Error $error) { echo $error->getMessage(), "\n"; }
}
write(new Fixed, new ReflectionClass('Fixed'));
$uri = Uri\Rfc3986\Uri::parse('https://example.org/');
write($uri, new ReflectionClass('Uri\Rfc3986\Uri'));
function copy_with($object, $with) {
    try { echo json_encode(clone($object, $with)), "\n"; } catch (Error $error) { echo $error->getMessage(), "\n"; }
}
copy_with(new Fixed(5), ['zz' => 1]);
"##,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        r##"Fixed readonly
Cannot create dynamic property Fixed::$extra
Uri\Rfc3986\Uri readonly
Cannot create dynamic property Uri\Rfc3986\Uri::$extra
Cannot create dynamic property Fixed::$zz
"##
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// `invoke()` and `getClosure()` run internal functions named in a literal or in a list.
#[test]
fn test_reflection_runs_internal_functions_named_in_the_source() {
    let out = compile_and_run_with_heap_debug(
        r##"<?php
function run(string $name, array $arguments): void {
    $function = new ReflectionFunction($name);
    echo $name, ' ', json_encode($function->invoke(...$arguments)), ' ', json_encode($function->getClosure()(...$arguments)), "\n";
}
foreach ([
    ['str_pad', 'a', 4, '-'], ['ucfirst', 'abc'], ['strcmp', 'a', 'b'], ['array_merge', [1], ['k' => 2]], ['range', 1, 4],
    ['str_split', 'abcd', 2], ['explode', ',', 'a,b'], ['array_keys', ['a' => 1, 'b' => 2]], ['json_encode', ['a' => 1.5]],
    ['array_slice', [1, 2, 3], 1], ['in_array', '2', [1, 2]], ['ucwords', 'ab cd'],
    ['intdiv', 7, 2], ['strlen', 'four'],
] as $call) { run($call[0], array_slice($call, 1)); }
foreach (['array_map', 'sprintf', 'file_get_contents'] as $name) { echo (new ReflectionFunction($name))->getNumberOfParameters(); }
var_dump((new ReflectionFunction('hash_equals'))->invoke('a', 'a'), (new ReflectionFunction('MD5'))->invokeArgs(['a']));
echo (new ReflectionFunction('hash_hmac'))->getClosure()('md5', 'a', 'k'), "\n";
var_dump((new ReflectionFunction('date'))->invoke('Y', 86400 * 40));
try { (new ReflectionFunction('ucfirst'))->invoke(); } catch (ArgumentCountError $error) { echo $error->getMessage(), "\n"; }
"##,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        r##"str_pad "a---" "a---"
ucfirst "Abc" "Abc"
strcmp -1 -1
array_merge {"0":1,"k":2} {"0":1,"k":2}
range [1,2,3,4] [1,2,3,4]
str_split ["ab","cd"] ["ab","cd"]
explode ["a","b"] ["a","b"]
array_keys ["a","b"] ["a","b"]
json_encode "{\"a\":1.5}" "{\"a\":1.5}"
array_slice [2,3] [2,3]
in_array true true
ucwords "Ab Cd" "Ab Cd"
intdiv 3 3
strlen 4 4
325bool(true)
string(32) "0cc175b9c0f1b6a831c399e269772661"
ddcf3d210049e7135f61affae73731cd
string(4) "1970"
ucfirst() expects exactly 1 argument, 0 given
"##
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A by-value variadic called by a runtime name holds values, never the variables of the caller.
#[test]
fn test_by_value_variadics_copy_dynamic_arguments() {
    let out = compile_and_run_with_heap_debug(
        r##"<?php
function merged(array $array, mixed ...$values): array { return array_merge($values, $array); }
function sliced(array $array, mixed ...$values): array { return array_slice($values, 0); }
function reversed(array $array, mixed ...$values): array { return array_reverse($values); }
function changed(array $array, mixed ...$values): array { foreach ($values as $key => $value) { $values[$key] = 0; } return $values; }
function kept(array $array, mixed ...$values): array { return $values; }
$number = 9;
$text = 's' . $argc;
$linked = 5;
$other = &$linked;
foreach (['merged', 'sliced', 'reversed', 'changed', 'kept'] as $function) {
    $result = $function([1, 2], $number, $text, $linked);
    $linked++;
    echo $function, ' ', json_encode($result), "\n";
}
echo $number, $text, $linked, "\n";
"##,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        r##"merged [9,"s1",5,1,2]
sliced [9,"s1",6]
reversed [7,"s1",9]
changed [0,0,0]
kept [9,"s1",9]
9s110
"##
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Builtins that build a list return it as an array through a `callable` value too.
#[test]
fn test_callable_builtins_return_their_lists() {
    let out = compile_and_run_with_heap_debug(
        r##"<?php
function call(callable $function, string ...$arguments): mixed { return $function(...$arguments); }
echo json_encode(call(explode(...), ',', 'a,b')), json_encode(call('explode', ',', 'c')), "\n";
echo json_encode(call(str_split(...), 'abc')), "\n";
$pick = $argc > 0 ? range(...) : count(...);
echo json_encode($pick(2, 4)), "\n";
$pick = $argc > 0 ? array_values(...) : count(...);
echo json_encode($pick(['a' => 1, 'b' => 'x'])), "\n";
"##,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        r##"["a","b"]["c"]
["a","b","c"]
[2,3,4]
[1,"x"]
"##
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Named arguments are matched first, then checked and converted in parameter order, so a refusal
/// leaves later by-reference variables alone.
#[test]
fn test_reflected_named_arguments_are_checked_in_parameter_order() {
    let out = compile_and_run_with_heap_debug(
        r##"<?php
function f(int $a, int &$b) { var_dump($a, $b); }
function o(int $a, int $b = 2, int $c = 3) {}
function v(int $a, int ...$r) { echo json_encode([$a, $r]), "\n"; }
class K { function m(int $a, int &$b) {} }
function mixed_value($v): mixed { return $v; }
function attempt($call) {
    try { $call(); } catch (Throwable $e) {
        echo get_class($e), ': ', $e->getMessage(), "\n";
        $top = explode("\n", $e->getTraceAsString())[0];
        if (strpos($top, '[internal function]')) { echo $top, "\n"; }
    }
}
$f = new ReflectionFunction('f');
$x = mixed_value('12');
attempt(function () use ($f, &$x) { $f->invokeArgs(['b' => &$x, 'a' => []]); });
attempt(function () use ($f, &$x) { $f->invokeArgs(['b' => &$x]); });
attempt(function () use ($f, &$x) { $f->invokeArgs(['b' => &$x, 'zz' => 1]); });
attempt(function () use ($f, &$x) { $f->invokeArgs([1, 'b' => &$x, 'a' => 1]); });
attempt(function () use (&$x) { (new ReflectionMethod('K', 'm'))->invokeArgs(new K, ['b' => &$x, 'a' => []]); });
var_dump($x);
attempt(function () use ($f, &$x) { $f->invokeArgs(['b' => &$x, 'a' => '3']); });
var_dump($x);
$o = new ReflectionFunction('o');
attempt(fn() => $o->invokeArgs(['c' => 3]));
attempt(fn() => $o->invokeArgs(['c' => [], 'a' => 1]));
attempt(fn() => $o->invoke(c: [], a: []));
$v = new ReflectionFunction('v');
attempt(fn() => $v->invokeArgs(['q' => 'bad', 'a' => 'worse']));
attempt(fn() => $v->invokeArgs(['q' => 'bad', 'a' => 1]));
attempt(fn() => $v->invokeArgs([1, 2, 'q' => 'bad']));
attempt(fn() => $v->invokeArgs(['q' => '4', 'a' => '1']));
attempt(fn() => $v->invokeArgs(['q' => 1]));
"##,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        r##"TypeError: f(): Argument #1 ($a) must be of type int, array given
#0 [internal function]: f(Array, '12')
ArgumentCountError: f(): Argument #1 ($a) not passed
#0 [internal function]: f(NULL, '12')
Error: Unknown named parameter $zz
Error: Named parameter $a overwrites previous argument
TypeError: K::m(): Argument #1 ($a) must be of type int, array given
#0 [internal function]: K->m(Array, '12')
string(2) "12"
int(3)
int(12)
int(12)
ArgumentCountError: o(): Argument #1 ($a) not passed
#0 [internal function]: o(NULL, NULL, 3)
TypeError: o(): Argument #3 ($c) must be of type int, array given
#0 [internal function]: o(1, 2, Array)
TypeError: o(): Argument #1 ($a) must be of type int, array given
#0 [internal function]: o(Array, 2, Array)
TypeError: v(): Argument #1 ($a) must be of type int, string given
#0 [internal function]: v('worse', q: 'bad')
TypeError: v(): Argument #2 must be of type int, string given
#0 [internal function]: v(1, q: 'bad')
TypeError: v(): Argument #3 must be of type int, string given
#0 [internal function]: v(1, 2, q: 'bad')
[1,{"q":4}]
ArgumentCountError: Too few arguments to function v(), 0 passed and exactly 1 expected
#0 [internal function]: v(q: 1)
"##
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// The arguments of a call the engine refuses all run before any of them is destroyed.
#[test]
fn test_refused_engine_calls_keep_their_arguments_until_the_refusal() {
    let out = compile_and_run_with_heap_debug(
        r##"<?php
class D { function __destruct() { echo "~D "; } }
function step($n) { echo "step$n "; return $n; }
function fail() { throw new Exception('fail'); }
function attempt($call) { try { $call(); } catch (Throwable $e) { $class = get_class($e); unset($e); echo $class, " "; } }
attempt(function () { Reflection::getModifierNames(new D, step(1)); });
attempt(function () { new ReflectionClass(new D, step(2), step(3)); });
attempt(function () { Reflection::getModifierNames(new D, fail(), step(4)); });
"##,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(out.stdout, "step1 ~D ArgumentCountError step2 step3 ~D ArgumentCountError ~D Exception ");
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Under `strict_types` a reflector refuses every scalar of another type, null included, whether
/// the compiler knows the value or not.
#[test]
fn test_reflectors_convert_nothing_under_strict_types() {
    let out = compile_and_run_with_heap_debug(
        r##"<?php
declare(strict_types=1);
function report(int $level, string $message): bool { echo "[$message]\n"; return true; }
set_error_handler('report');
class C { public $p = 1; const K = 1; function m() {} }
enum E: string { case A = 'a'; }
class RC extends ReflectionClass {}
class RD extends ReflectionClass { function __construct($c) { parent::__construct($c); } }
class RF extends ReflectionFunction { function __construct(mixed $c) { parent::__construct($c); } }
function any($v): mixed { return $v; }
function t($f) { try { $f(); echo "ran\n"; } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; } }
t(fn() => new ReflectionClass(5));
t(fn() => new ReflectionClass(null));
t(fn() => new ReflectionClass(any(1.5)));
t(fn() => new ReflectionClass('C'));
t(fn() => new ReflectionObject(any('C')));
t(fn() => new RC(any(5)));
t(fn() => new RC(true));
t(fn() => new RD(5));
t(fn() => new RF(any(null)));
t(fn() => new ReflectionMethod(5, 'm'));
t(fn() => new ReflectionMethod(any(null)));
t(fn() => new ReflectionProperty(any(5), 'p'));
t(fn() => new ReflectionProperty('C', any(5)));
t(fn() => new ReflectionClassConstant(5, 'K'));
t(fn() => new ReflectionEnum(5));
t(fn() => new ReflectionEnumBackedCase(any(5), 'A'));
t(fn() => new ReflectionEnumUnitCase(false, 'A'));
t(function () { $c = any('ReflectionClass'); new $c(5); });
t(function () { $c = any('ReflectionClass'); new $c('C'); });
t(fn() => (new ReflectionClass('ReflectionClass'))->newInstance(5));
t(fn() => (new RC('C'))->hasMethod(5));
t(fn() => (new RC('C'))->hasMethod());
t(fn() => (new RC('C'))->hasMethod(any(null)));
t(fn() => (new ReflectionClass('C'))->hasMethod(name: 5));
t(fn() => (new ReflectionClass('C'))->hasMethod(...any([null])));
t(fn() => Reflection::getModifierNames(null));
t(fn() => Reflection::getModifierNames(1.0));
t(fn() => Reflection::getModifierNames(any('1')));
t(fn() => new ReflectionFunction(null));
t(fn() => new ReflectionFunction(true));
t(fn() => new ReflectionProperty('C', null));
t(fn() => (new ReflectionClass('C'))->getMethods(null));
t(fn() => (new ReflectionClass('C'))->getMethods(1.0));
$maybe = $argc > 5 ? 1 : null;
t(fn() => (new ReflectionClass('C'))->hasMethod($maybe));
t(fn() => (new ReflectionClass('C'))->setStaticPropertyValue(null, null));
t(fn() => (new ReflectionClass('C'))->setStaticPropertyValue($maybe, null));
restore_error_handler();
"##,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        r##"TypeError: ReflectionClass::__construct(): Argument #1 ($objectOrClass) must be of type object|string, int given
TypeError: ReflectionClass::__construct(): Argument #1 ($objectOrClass) must be of type object|string, null given
TypeError: ReflectionClass::__construct(): Argument #1 ($objectOrClass) must be of type object|string, float given
ran
TypeError: ReflectionObject::__construct(): Argument #1 ($object) must be of type object, string given
TypeError: ReflectionClass::__construct(): Argument #1 ($objectOrClass) must be of type object|string, int given
TypeError: ReflectionClass::__construct(): Argument #1 ($objectOrClass) must be of type object|string, true given
TypeError: ReflectionClass::__construct(): Argument #1 ($objectOrClass) must be of type object|string, int given
TypeError: ReflectionFunction::__construct(): Argument #1 ($function) must be of type Closure|string, null given
TypeError: ReflectionMethod::__construct(): Argument #1 ($objectOrMethod) must be of type object|string, int given
[Calling ReflectionMethod::__construct() with 1 argument is deprecated, use ReflectionMethod::createFromMethodName() instead]
TypeError: ReflectionMethod::__construct(): Argument #1 ($objectOrMethod) must be of type object|string, null given
TypeError: ReflectionProperty::__construct(): Argument #1 ($class) must be of type object|string, int given
TypeError: ReflectionProperty::__construct(): Argument #2 ($property) must be of type string, int given
TypeError: ReflectionClassConstant::__construct(): Argument #1 ($class) must be of type object|string, int given
TypeError: ReflectionEnum::__construct(): Argument #1 ($objectOrClass) must be of type object|string, int given
TypeError: ReflectionEnumBackedCase::__construct(): Argument #1 ($class) must be of type object|string, int given
TypeError: ReflectionEnumUnitCase::__construct(): Argument #1 ($class) must be of type object|string, false given
TypeError: ReflectionClass::__construct(): Argument #1 ($objectOrClass) must be of type object|string, int given
ran
ReflectionException: Class "5" does not exist
TypeError: ReflectionClass::hasMethod(): Argument #1 ($name) must be of type string, int given
ArgumentCountError: ReflectionClass::hasMethod() expects exactly 1 argument, 0 given
TypeError: ReflectionClass::hasMethod(): Argument #1 ($name) must be of type string, null given
TypeError: ReflectionClass::hasMethod(): Argument #1 ($name) must be of type string, int given
TypeError: ReflectionClass::hasMethod(): Argument #1 ($name) must be of type string, null given
TypeError: Reflection::getModifierNames(): Argument #1 ($modifiers) must be of type int, null given
TypeError: Reflection::getModifierNames(): Argument #1 ($modifiers) must be of type int, float given
TypeError: Reflection::getModifierNames(): Argument #1 ($modifiers) must be of type int, string given
TypeError: ReflectionFunction::__construct(): Argument #1 ($function) must be of type Closure|string, null given
TypeError: ReflectionFunction::__construct(): Argument #1 ($function) must be of type Closure|string, true given
TypeError: ReflectionProperty::__construct(): Argument #2 ($property) must be of type string, null given
ran
TypeError: ReflectionClass::getMethods(): Argument #1 ($filter) must be of type ?int, float given
TypeError: ReflectionClass::hasMethod(): Argument #1 ($name) must be of type string, null given
TypeError: ReflectionClass::setStaticPropertyValue(): Argument #1 ($name) must be of type string, null given
TypeError: ReflectionClass::setStaticPropertyValue(): Argument #1 ($name) must be of type string, null given
"##
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Without `strict_types` a reflector converts scalars, and null after a deprecation, whether the
/// compiler knows the value or not.
#[test]
fn test_reflectors_convert_scalars_and_deprecate_null() {
    let out = compile_and_run_with_heap_debug(
        r##"<?php
function report(int $level, string $message): bool { echo "[$message]\n"; return true; }
set_error_handler('report');
class C { public $p = 1; const K = 1; function m() {} }
enum E: string { case A = 'a'; }
class RC extends ReflectionClass {}
class RD extends ReflectionClass { function __construct($c) { parent::__construct($c); } }
class RF extends ReflectionFunction { function __construct(mixed $c) { parent::__construct($c); } }
function any($v): mixed { return $v; }
function t($f) { try { $f(); echo "ran\n"; } catch (Throwable $e) { echo get_class($e), ': [', $e->getMessage(), "]\n"; } }
t(fn() => new ReflectionClass(5));
t(fn() => new ReflectionClass(null));
t(fn() => new ReflectionClass(any(1.5)));
t(fn() => new ReflectionClass('C'));
t(fn() => new ReflectionObject(any('C')));
t(fn() => new RC(any(5)));
t(fn() => new RC(true));
t(fn() => new RD(5));
t(fn() => new RF(any(null)));
t(fn() => new ReflectionMethod(5, 'm'));
t(fn() => new ReflectionMethod(any(null)));
t(fn() => new ReflectionProperty(any(5), 'p'));
t(fn() => new ReflectionProperty('C', any(5)));
t(fn() => new ReflectionClassConstant(5, 'K'));
t(fn() => new ReflectionEnum(5));
t(fn() => new ReflectionEnumBackedCase(any(5), 'A'));
t(fn() => new ReflectionEnumUnitCase(false, 'A'));
t(function () { $c = any('ReflectionClass'); new $c(5); });
t(function () { $c = any('ReflectionClass'); new $c('C'); });
t(fn() => (new ReflectionClass('ReflectionClass'))->newInstance(5));
t(fn() => (new RC('C'))->hasMethod(5));
t(fn() => (new RC('C'))->hasMethod());
t(fn() => (new RC('C'))->hasMethod(any(null)));
t(fn() => (new ReflectionClass('C'))->hasMethod(name: 5));
t(fn() => (new ReflectionClass('C'))->hasMethod(...any([null])));
t(fn() => Reflection::getModifierNames(null));
t(fn() => Reflection::getModifierNames(1.0));
t(fn() => Reflection::getModifierNames(any('1')));
t(fn() => new ReflectionFunction(null));
t(fn() => new ReflectionFunction(true));
t(fn() => new ReflectionProperty('C', null));
t(fn() => (new ReflectionClass('C'))->getMethods(null));
t(fn() => (new ReflectionClass('C'))->getMethods(1.0));
$maybe = $argc > 5 ? 1 : null;
t(fn() => (new ReflectionClass('C'))->hasMethod($maybe));
t(fn() => (new ReflectionClass('C'))->setStaticPropertyValue(null, null));
t(fn() => (new ReflectionClass('C'))->setStaticPropertyValue($maybe, null));
restore_error_handler();
"##,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        r##"ReflectionException: [Class "5" does not exist]
[ReflectionClass::__construct(): Passing null to parameter #1 ($objectOrClass) of type object|string is deprecated]
ReflectionException: [Class "" does not exist]
ReflectionException: [Class "1.5" does not exist]
ran
TypeError: [ReflectionObject::__construct(): Argument #1 ($object) must be of type object, string given]
ReflectionException: [Class "5" does not exist]
ReflectionException: [Class "1" does not exist]
ReflectionException: [Class "5" does not exist]
[ReflectionFunction::__construct(): Passing null to parameter #1 ($function) of type Closure|string is deprecated]
ReflectionException: [Function () does not exist]
ReflectionException: [Class "5" does not exist]
[Calling ReflectionMethod::__construct() with 1 argument is deprecated, use ReflectionMethod::createFromMethodName() instead]
[ReflectionMethod::__construct(): Passing null to parameter #1 ($objectOrMethod) of type object|string is deprecated]
ReflectionException: [ReflectionMethod::__construct(): Argument #1 ($objectOrMethod) must be a valid method name]
ReflectionException: [Class "5" does not exist]
ReflectionException: [Property C::$5 does not exist]
ReflectionException: [Class "5" does not exist]
ReflectionException: [Class "5" does not exist]
ReflectionException: [Class "5" does not exist]
ReflectionException: [Class "" does not exist]
ReflectionException: [Class "5" does not exist]
ran
ReflectionException: [Class "5" does not exist]
ran
ArgumentCountError: [ReflectionClass::hasMethod() expects exactly 1 argument, 0 given]
[ReflectionClass::hasMethod(): Passing null to parameter #1 ($name) of type string is deprecated]
ran
ran
[ReflectionClass::hasMethod(): Passing null to parameter #1 ($name) of type string is deprecated]
ran
[Reflection::getModifierNames(): Passing null to parameter #1 ($modifiers) of type int is deprecated]
ran
ran
ran
[ReflectionFunction::__construct(): Passing null to parameter #1 ($function) of type Closure|string is deprecated]
ReflectionException: [Function () does not exist]
ReflectionException: [Function 1() does not exist]
[ReflectionProperty::__construct(): Passing null to parameter #2 ($property) of type string is deprecated]
ReflectionException: [Property C::$ does not exist]
ran
ran
[ReflectionClass::hasMethod(): Passing null to parameter #1 ($name) of type string is deprecated]
ran
[ReflectionClass::setStaticPropertyValue(): Passing null to parameter #1 ($name) of type string is deprecated]
ReflectionException: [Class C does not have a property named ]
[ReflectionClass::setStaticPropertyValue(): Passing null to parameter #1 ($name) of type string is deprecated]
ReflectionException: [Class C does not have a property named ]
"##
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A temporary reflector lives until its call is refused, and is released then.
#[test]
fn test_refused_reflector_calls_release_their_receiver() {
    let out = compile_and_run_with_heap_debug(
        r##"<?php
class C {}
class RC extends ReflectionClass { function __destruct() { echo "~RC "; } }
function boom() { throw new Exception('boom'); }
function side() { echo "side "; return 1; }
function t($f) { try { $f(); } catch (Throwable $e) { $m = $e->getMessage(); unset($e); echo $m, "\n"; } }
t(function () { (new ReflectionClass('C'))->getName(1); });
t(function () { (new ReflectionClass('C'))->getName(boom()); });
t(function () { (new ReflectionClass('C'))->hasMethod(); });
t(function () { (new RC('C'))->getName(side(), new C); });
t(function () { (new RC('C'))->getName(boom()); });
t(function () { $r = new RC('C'); $r->getName(side()); });
t(function () { (new RC('C'))?->getName(side()); });
t(function () { (new RC('C'))->hasMethod(new C); });
for ($i = 0; $i < 1000; $i++) { try { (new ReflectionClass('C'))->getName(1); } catch (Error $e) {} }
echo "end\n";
"##,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        r##"ReflectionClass::getName() expects exactly 0 arguments, 1 given
boom
ReflectionClass::hasMethod() expects exactly 1 argument, 0 given
side ~RC ReflectionClass::getName() expects exactly 0 arguments, 2 given
~RC boom
side ~RC ReflectionClass::getName() expects exactly 0 arguments, 1 given
side ~RC ReflectionClass::getName() expects exactly 0 arguments, 1 given
~RC ReflectionClass::hasMethod(): Argument #1 ($name) must be of type string, C given
end
"##
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// `new $class` runs a reflector's constructor, counts its arguments as PHP does, and leaves the
/// defaults out of a program constructor's `func_num_args()`.
#[test]
fn test_new_of_a_runtime_class_constructs_reflectors() {
    let out = compile_and_run_with_heap_debug(
        r##"<?php
function report(int $level, string $message): bool { echo "[$message]\n"; return true; }
set_error_handler('report');
class C { public $p = 1; const K = 2; function m($a) {} }
enum E: string { case A = 'a'; }
function any($v): mixed { return $v; }
function t($f) { try { echo get_class($f()), "\n"; } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; } }
foreach ([['ReflectionClass', 'C'], ['ReflectionObject', new C], ['ReflectionFunction', 'any'], ['ReflectionEnum', 'E'], ['ReflectionMethod', 'C::m'], ['reflectionclass', 'C']] as $case) {
    $c = $case[0]; $a = $case[1];
    t(fn() => new $c($a));
}
t(function () { $c = any('ReflectionMethod'); return new $c('C', 'm'); });
t(function () { $c = any('ReflectionMethod'); return new $c('C', 'zz'); });
t(function () { $c = any('ReflectionProperty'); return new $c('C', 'p'); });
t(function () { $c = any('ReflectionClassConstant'); return new $c('C', 'K'); });
t(function () { $c = any('ReflectionParameter'); return new $c(['C', 'm'], 0); });
t(function () { $c = any('ReflectionClass'); return new $c(); });
t(function () { $c = any('ReflectionClass'); return new $c('C', 2); });
t(function () { $c = any('ReflectionClass'); return new $c(...['C']); });
t(function () { $c = any('ReflectionClass'); return new $c(objectOrClass: 'C'); });
echo (new ReflectionMethod('C', 'm'))->getName(), "\n";
t(function () { $c = any('ReflectionEnum'); return new $c(); });
t(function () { $c = any('ReflectionProperty'); return new $c('C'); });
class N { function __construct($a = 1, $b = 2) { echo func_num_args(), ' ', json_encode(func_get_args()), "\n"; } }
t(function () { $c = any('N'); return new $c(); });
t(function () { $c = any('N'); return new $c(5); });
t(function () { $c = any('N'); return new $c(5, 6, 7); });
t(function () { $c = any('ReflectionConstant'); return new $c('PHP_EOL'); });
t(function () { $c = any('ReflectionExtension'); return new $c('standard'); });
restore_error_handler();
"##,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        r##"ReflectionClass
ReflectionObject
ReflectionFunction
ReflectionEnum
[Calling ReflectionMethod::__construct() with 1 argument is deprecated, use ReflectionMethod::createFromMethodName() instead]
ReflectionMethod
ReflectionClass
ReflectionMethod
ReflectionException: Method C::zz() does not exist
ReflectionProperty
ReflectionClassConstant
ReflectionParameter
ArgumentCountError: ReflectionClass::__construct() expects exactly 1 argument, 0 given
ArgumentCountError: ReflectionClass::__construct() expects exactly 1 argument, 2 given
ReflectionClass
ReflectionClass
m
ArgumentCountError: ReflectionEnum::__construct() expects exactly 1 argument, 0 given
ArgumentCountError: ReflectionProperty::__construct() expects exactly 2 arguments, 1 given
0 []
N
1 [5]
N
3 [5,6,7]
N
ReflectionConstant
ReflectionExtension
"##
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// `setValue()` stores nothing when an argument is missing; only a static property takes one.
#[test]
fn test_property_set_value_counts_its_arguments() {
    let out = compile_and_run_with_heap_debug(
        r##"<?php
function report(int $level, string $message): bool { echo "[$message]\n"; return true; }
set_error_handler('report');
class C { public static $s = 'keep'; public $i = 'keep'; public static int $t = 5; }
function any($v): mixed { return $v; }
function t($f) { try { $f(); echo "ran\n"; } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; } }
$s = new ReflectionProperty('C', 's'); $i = new ReflectionProperty('C', 'i'); $o = new C;
t(fn() => $s->setValue());
t(fn() => $i->setValue());
t(fn() => $i->setValue($o));
t(fn() => $i->setValue($o, 1, 2));
t(fn() => $s->setValue(null, 1, 2));
t(fn() => $s->setValue(...any([])));
t(fn() => $i->setValue(...any([$o])));
t(fn() => $i->setValue(objectOrValue: $o));
t(fn() => $s->setValue(value: 3));
var_dump(C::$s, $o->i);
t(fn() => $s->setValue('one'));
var_dump(C::$s);
t(fn() => $s->setValue(null, 'two'));
var_dump(C::$s);
t(fn() => $i->setValue($o, 'three'));
var_dump($o->i);
t(fn() => $i->getValue());
t(fn() => $i->isInitialized());
class RP extends ReflectionProperty {}
$rp = new RP('C', 's');
t(fn() => $rp->setValue());
t(fn() => $rp->setValue(...any([])));
t(fn() => $rp->setValue(...any([null, 5, 6])));
t(fn() => $rp->setValue(...any([null, 5])));
t(fn() => $i->setValue(...any([$o, 9])));
t(fn() => $i->setValue(...any(['value' => 9])));
t(fn() => $i->setValue(...any(['value' => 9, 'objectOrValue' => $o])));
t(fn() => $i->setValue(value: 10, objectOrValue: $o));
t(fn() => $i?->setValue());
$call = [$i, 'setValue'];
t(fn() => $call($o, 11));
t(fn() => $call($o));
var_dump(C::$s, $o->i);
restore_error_handler();
"##,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        r##"ArgumentCountError: ReflectionProperty::setValue() expects exactly 2 arguments, 0 given
ArgumentCountError: ReflectionProperty::setValue() expects exactly 2 arguments, 0 given
ArgumentCountError: ReflectionProperty::setValue() expects exactly 2 arguments, 1 given
ArgumentCountError: ReflectionProperty::setValue() expects exactly 2 arguments, 3 given
ArgumentCountError: ReflectionProperty::setValue() expects exactly 2 arguments, 3 given
ArgumentCountError: ReflectionProperty::setValue() expects exactly 2 arguments, 0 given
ArgumentCountError: ReflectionProperty::setValue() expects exactly 2 arguments, 1 given
ArgumentCountError: ReflectionProperty::setValue() expects exactly 2 arguments, 1 given
ArgumentCountError: ReflectionProperty::setValue(): Argument #1 ($objectOrValue) not passed
string(4) "keep"
string(4) "keep"
[Calling ReflectionProperty::setValue() with a single argument is deprecated]
ran
string(3) "one"
ran
string(3) "two"
ran
string(5) "three"
TypeError: ReflectionProperty::getValue(): Argument #1 ($object) must be provided for instance properties
TypeError: ReflectionProperty::isInitialized(): Argument #1 ($object) must be provided for instance properties
ArgumentCountError: ReflectionProperty::setValue() expects exactly 2 arguments, 0 given
ArgumentCountError: ReflectionProperty::setValue() expects exactly 2 arguments, 0 given
ArgumentCountError: ReflectionProperty::setValue() expects exactly 2 arguments, 3 given
ran
ran
ArgumentCountError: ReflectionProperty::setValue(): Argument #1 ($objectOrValue) not passed
ran
ran
ArgumentCountError: ReflectionProperty::setValue() expects exactly 2 arguments, 0 given
ran
ArgumentCountError: ReflectionProperty::setValue() expects exactly 2 arguments, 1 given
int(5)
int(11)
"##
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// Reflectors count arguments unpacked at run time, and refuse a call whose named arguments skip a
/// required parameter.
#[test]
fn test_reflectors_refuse_unpacked_surplus_and_skipped_arguments() {
    let out = compile_and_run_with_heap_debug(
        r##"<?php
class C { public static $s = 'keep'; public $i = 'keep'; }
function any($v): mixed { return $v; }
function t($f) { try { $f(); echo "ran\n"; } catch (Throwable $e) { echo get_class($e), ': ', $e->getMessage(), "\n"; } }
$c = new ReflectionClass('C');
t(fn() => $c->hasMethod(...any([])));
t(fn() => $c->hasMethod(...any(['a', 'b'])));
t(fn() => $c->getStaticPropertyValue());
t(fn() => $c->getStaticPropertyValue('s', 1, 2));
t(fn() => $c->getStaticPropertyValue('zz'));
t(fn() => $c->getMethods(...any([1, 2])));
$m = new ReflectionMethod('ReflectionProperty', 'setValue');
var_dump($m->getNumberOfRequiredParameters(), $m->getNumberOfParameters());
echo str_contains((string) $m, "<optional> mixed \$value = <default>") ? "yes" : "no", "\n";
t(fn() => new ReflectionProperty(property: 'i'));
t(fn() => new ReflectionParameter(param: any(0)));
t(fn() => $c->getMethod(name: 'x'));
t(fn() => $c->setStaticPropertyValue(value: new C));
t(fn() => Reflection::getModifierNames(...any([])));
t(fn() => ReflectionReference::fromArrayElement(key: 1));
t(fn() => new ReflectionClass(...any(['C', 1])));
"##,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        r##"ArgumentCountError: ReflectionClass::hasMethod() expects exactly 1 argument, 0 given
ArgumentCountError: ReflectionClass::hasMethod() expects exactly 1 argument, 2 given
ArgumentCountError: ReflectionClass::getStaticPropertyValue() expects at least 1 argument, 0 given
ArgumentCountError: ReflectionClass::getStaticPropertyValue() expects at most 2 arguments, 3 given
ReflectionException: Property C::$zz does not exist
ArgumentCountError: ReflectionClass::getMethods() expects at most 1 argument, 2 given
int(1)
int(2)
yes
ArgumentCountError: ReflectionProperty::__construct(): Argument #1 ($class) not passed
ArgumentCountError: ReflectionParameter::__construct(): Argument #1 ($function) not passed
ReflectionException: Method C::x() does not exist
ArgumentCountError: ReflectionClass::setStaticPropertyValue(): Argument #1 ($name) not passed
ArgumentCountError: Reflection::getModifierNames() expects exactly 1 argument, 0 given
ArgumentCountError: ReflectionReference::fromArrayElement(): Argument #1 ($array) not passed
ArgumentCountError: ReflectionClass::__construct() expects exactly 1 argument, 2 given
"##
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A doc comment or value that looks like the index of the reflection records changes nothing.
#[test]
fn test_reflection_records_hold_any_text() {
    let out = compile_and_run_with_heap_debug(
        r##"<?php
/**
 * Text
# Heading
#C
 */
class C {
    /**
#p
     */
    public $p = "a\n#C\nb";
    /**
# m
#function:f
     */
    #[A("x\n#C")]
    function m($x = "\n#C") {}
}
#[Attribute]
class A { function __construct(public $v) {} }
/**
#C
# two
*/
function f() {}
$r = new ReflectionClass('C');
var_dump($r->getName(), $r->getDocComment(), $r->getProperty('p')->getDocComment(), $r->getDefaultProperties());
$m = $r->getMethod('m');
var_dump($m->getDocComment(), $m->getParameters()[0]->getDefaultValue(), $m->getAttributes()[0]->newInstance()->v);
#[Attribute]
class D { const X = "\n#1:e\n00000000010000000001"; }
var_dump(class_exists('e'), (new ReflectionClass('D'))->getConstants());
try { new ReflectionClass('e'); } catch (ReflectionException $e) { echo $e->getMessage(), "\n"; }
var_dump((new ReflectionFunction('f'))->getDocComment());
"##,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        r##"string(1) "C"
string(28) "/**
 * Text
# Heading
#C
 */"
string(14) "/**
#p
     */"
array(1) {
  ["p"]=>
  string(6) "a
#C
b"
}
string(27) "/**
# m
#function:f
     */"
string(3) "
#C"
string(4) "x
#C"
bool(false)
array(1) {
  ["X"]=>
  string(26) "
#1:e
00000000010000000001"
}
Class "e" does not exist
string(15) "/**
#C
# two
*/"
"##
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A reflector whose class is only known at run time counts its arguments like any other.
#[test]
fn test_reflectors_of_unknown_type_count_their_arguments() {
    let out = compile_and_run_with_heap_debug(
        r##"<?php
function ff(int|string $a): int { return 1; }
function any($v): mixed { return $v; }
function t($f) { try { $r = $f(); echo "ran\n"; } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; } }
#[Attribute] class C { public $i = 1; }
$r = (new ReflectionFunction('ff'))->getReturnType();
t(fn() => $r->isBuiltin(null));
t(fn() => $r->getName(...any([null])));
$u = (new ReflectionFunction('ff'))->getParameters()[0]->getType();
t(fn() => $u->getTypes(null));
t(fn() => $u->allowsNull(null));
$a = (new ReflectionClass('C'))->getAttributes()[0];
t(fn() => $a->getArguments(null));
t(fn() => $a->getName(null, 2));
$p = any(new ReflectionProperty('C', 'i'));
$o = new C;
t(fn() => $p->setValue($o));
t(fn() => $p->setValue());
t(fn() => $p->setValue($o, 1, 2));
t(fn() => $p->setValue(...any([$o])));
t(fn() => $p->setValue(...any([$o, 5])));
t(fn() => $p->setValue(value: 3));
t(fn() => $p->getValue($o, 1));
t(fn() => $p->isPublic(1));
echo $o->i, "\n";
$c = any(new ReflectionClass('C'));
t(fn() => $c->hasMethod());
t(fn() => $c->hasMethod('a', 'b'));
t(fn() => $c->getMethods(1, 2));
t(fn() => (new ReflectionClassConstant('ReflectionMethod', 'IS_FINAL'))->isEnumCase(1));
t(fn() => (new ReflectionFunction('ff'))->invokeArgs([1], 2));
"##,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        r##"ArgumentCountError: ReflectionNamedType::isBuiltin() expects exactly 0 arguments, 1 given
ArgumentCountError: ReflectionNamedType::getName() expects exactly 0 arguments, 1 given
ArgumentCountError: ReflectionUnionType::getTypes() expects exactly 0 arguments, 1 given
ArgumentCountError: ReflectionType::allowsNull() expects exactly 0 arguments, 1 given
ArgumentCountError: ReflectionAttribute::getArguments() expects exactly 0 arguments, 1 given
ArgumentCountError: ReflectionAttribute::getName() expects exactly 0 arguments, 2 given
ArgumentCountError: ReflectionProperty::setValue() expects exactly 2 arguments, 1 given
ArgumentCountError: ReflectionProperty::setValue() expects exactly 2 arguments, 0 given
ArgumentCountError: ReflectionProperty::setValue() expects exactly 2 arguments, 3 given
ArgumentCountError: ReflectionProperty::setValue() expects exactly 2 arguments, 1 given
ran
ArgumentCountError: ReflectionProperty::setValue(): Argument #1 ($objectOrValue) not passed
ArgumentCountError: ReflectionProperty::getValue() expects at most 1 argument, 2 given
ArgumentCountError: ReflectionProperty::isPublic() expects exactly 0 arguments, 1 given
5
ArgumentCountError: ReflectionClass::hasMethod() expects exactly 1 argument, 0 given
ArgumentCountError: ReflectionClass::hasMethod() expects exactly 1 argument, 2 given
ArgumentCountError: ReflectionClass::getMethods() expects at most 1 argument, 2 given
ran
ArgumentCountError: ReflectionFunction::invokeArgs() expects exactly 1 argument, 2 given
"##
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// An array unpacked at run time fills a method's parameters, then its `...$rest`, names included.
#[test]
fn test_unpacked_arguments_reach_a_variadic_method() {
    let out = compile_and_run_with_heap_debug(
        r##"<?php
function any($v): mixed { return $v; }
function t($f) { try { $r = $f(); echo json_encode($r), "\n"; } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; } }
class C {
    function m($a = 1, ...$r) { return [$a, $r]; }
    function q($a, $b, ...$r) { return [$a, $b, $r]; }
    static function s(...$r) { return [func_num_args(), $r]; }
    function n($a = 1, ...$r) { return [func_num_args(), $a, $r]; }
}
class K { public $v; function __construct($a = 0, ...$r) { $this->v = [$a, $r]; } }
$o = new C;
t(fn() => $o->q(...any([1, 2, 3])));
t(fn() => $o->q(...any(['b' => 1, 'a' => 2, 'c' => 3])));
t(fn() => $o->q(...any(['b' => 1])));
t(fn() => $o->q(1, ...any(['a' => 1])));
t(fn() => $o->m(...any(['x' => 1]), ...any(['x' => 2])));
t(fn() => $o->m(...any([1, 'x' => 2]), y: 3));
t(fn() => $o->m(...any(['x' => 2]), x: 3));
t(fn() => $o->m(...any([1, 2, 'x' => 2])));
t(fn() => $o->m(...any('s')));
t(fn() => C::s(...any([1, 'k' => [2]])));
t(fn() => $o->n(...any([1, 'k' => new C])));
t(fn() => (new K(...any([1, 2, 'z' => 3])))->v);
$m = new ReflectionMethod('C', 'm');
t(fn() => $m->invoke($o, ...any(['a' => 5, 'z' => 6])));
t(fn() => $m->invoke(...any([$o, 7, 8])));
t(fn() => $m->invoke(...any(['object' => $o, 'a' => 8])));
t(fn() => any($m)->invoke(...any([$o, 7, 8])));
t(fn() => any(new ReflectionFunction('max'))->invoke(...any([3, 9])));
t(fn() => (new ReflectionClass('K'))->newInstance(...any([4, 5]))->v);
"##,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        r##"[1,2,[3]]
[2,1,{"c":3}]
ArgumentCountError: C::q(): Argument #1 ($a) not passed
Error: Named parameter $a overwrites previous argument
Error: Named parameter $x overwrites previous argument
[1,{"x":2,"y":3}]
Error: Named parameter $x overwrites previous argument
[1,{"0":2,"x":2}]
TypeError: Only arrays and Traversables can be unpacked, string given
[1,{"0":1,"k":[2]}]
[1,1,{"k":{}}]
[1,{"0":2,"z":3}]
[5,{"z":6}]
[7,[8]]
[8,[]]
[7,[8]]
9
[4,[5]]
"##
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}

/// A class or function named `files` does not hide the list of source files.
#[test]
fn test_reflection_file_names_with_a_class_named_files() {
    let out = compile_and_run(
        r##"<?php
class Files { const X = 1; function m() {} }
function files() {}
$r = new ReflectionClass('Files');
echo $r->getName(), ' ', $r->getFileName() === __FILE__ ? 'same' : 'other', ' ', $r->getStartLine(), "\n";
echo (new ReflectionMethod('Files', 'm'))->getFileName() === __FILE__ ? 'same' : 'other', "\n";
echo (new ReflectionFunction('files'))->getFileName() === __FILE__ ? 'same' : 'other', "\n";
"##,
    );
    assert_eq!(
        out,
        r##"Files same 2
same
same
"##
    );
}

/// A property setter whose name only the running program knows stores the value unchanged.
#[test]
fn test_reflection_property_setter_named_at_run_time() {
    let out = compile_and_run_with_heap_debug(
        r##"<?php
class C { public static $p = 1; public $q = 2; public $z = 3; }
$n = $argc > 0 ? implode('', ['set', 'Val', 'ue']) : 'getName';
$c = new C;
(new ReflectionProperty('C', 'p'))->$n(null, 'abc');
var_dump(C::$p);
call_user_func([new ReflectionProperty('C', 'q'), $n], $c, 'xyz');
var_dump($c->q);
$f = [new ReflectionProperty('C', 'z'), $n];
$f($c, [1.5]);
var_dump($c->z);
"##,
    );
    assert_eq!(
        out.stdout,
        r##"string(3) "abc"
string(3) "xyz"
array(1) {
  [0]=>
  float(1.5)
}
"##
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}
