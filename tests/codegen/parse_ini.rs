//! Purpose:
//! Codegen tests for `parse_ini_string()`: php-src's ini scanner and grammar, run natively.
//!
//! Called from:
//! - `tests/codegen_tests_ext.rs`.
//!
//! Key details:
//! - Every expected output was produced by the PHP 8.5.10 CLI (`php -n`) running the same
//!   script with `INI_T=val` in the environment. `show()` prints a value with its type, so the
//!   typed scanner mode is checked too.
//! - Warnings are read through an error handler, which keeps the script's path out of the
//!   expected text.

use crate::support::*;

/// The printer every fixture starts with.
const SHOW: &str = r##"<?php
function show($value, $indent = "") {
    if (is_array($value)) {
        echo "[\n";
        foreach ($value as $key => $item) {
            echo $indent, "  ", is_int($key) ? $key : "'" . $key . "'", " => ";
            show($item, $indent . "  ");
        }
        echo $indent, "]\n";
        return;
    }
    echo match (true) {
        $value === null => "null",
        is_bool($value) => $value ? "true" : "false",
        is_string($value) => '"' . addcslashes($value, "\0..\37\\\"") . '"',
        default => get_debug_type($value) . "(" . var_export($value, true) . ")",
    }, "\n";
}
"##;

/// Runs `body` after the printer with `INI_T=val` in the environment and checks its output.
fn assert_parse_ini(body: &str, expected: &str) {
    let source = format!("{SHOW}{body}");
    let output = compile_and_run_with_env(&source, &[("INI_T", std::ffi::OsStr::new("val"))]);
    assert_eq!(output, expected);
}

/// Plain, quoted and raw values, keywords, comments, integer and string keys, CRLF, a BOM
/// and the cut at the first NUL byte, in the normal scanner mode.
#[test]
fn test_parse_ini_string_reads_values_like_php() {
    assert_parse_ini(
        r##"show(parse_ini_string(<<<'INI'
; a comment line
plain = hello world
number = 42
float = 1.5
quoted = "a \"quoted\" ;value"
single = 'it''s raw ${X}'
concat = "a" "b" c
empty =
flag_on = on
flag_yes = YES
flag_true = True
flag_off = off
flag_none = none
flag_null = null
trailing = value ; comment
label_only
1 = int key
01 = string key
-5 = negative key
crlf = x
INI));
show(parse_ini_string("a = 1\r\nb = \"line\nbreak\"\r\nc = 3\n"));
show(parse_ini_string("\xEF\xBB\xBFbom = 1\n"));
show(parse_ini_string("before = 1\0after = 2\n"));
"##,
        r##"[
  'plain' => "hello world"
  'number' => "42"
  'float' => "1.5"
  'quoted' => "a \"quoted\" ;value"
  'single' => "its raw ${X}"
  'concat' => "abc"
  'empty' => ""
  'flag_on' => "1"
  'flag_yes' => "1"
  'flag_true' => "1"
  'flag_off' => ""
  'flag_none' => ""
  'flag_null' => ""
  'trailing' => "value"
  1 => "int key"
  '01' => "string key"
  -5 => "negative key"
  'crlf' => "x"
]
[
  'a' => "1"
  'b' => "line\nbreak"
  'c' => "3"
]
[
  'bom' => "1"
]
[
  'before' => "1"
]
"##,
    );
}

/// Sections kept or flattened, `name[]` appends, offsets as integer or string keys, a scalar
/// replaced by an array in place, a repeated section replacing the first, and an append past
/// `PHP_INT_MAX` that fails silently.
#[test]
fn test_parse_ini_string_builds_sections_and_arrays() {
    assert_parse_ini(
        r##"$ini = <<<'INI'
top = 1
list[] = a
list[] = b
[first]
x = 1
map[key] = v
map[7] = seven
map[07] = zero seven
map[] = next
[second section]
y = 2
[first]
z = 3
[10]
n = ten
scalar = s
scalar[] = replaced
INI;
show(parse_ini_string($ini));
show(parse_ini_string($ini, true));
show(parse_ini_string("big[9223372036854775807] = max\nbig[] = lost\nbig[] = lost too\n"));
"##,
        r##"[
  'top' => "1"
  'list' => [
    0 => "a"
    1 => "b"
  ]
  'x' => "1"
  'map' => [
    'key' => "v"
    7 => "seven"
    '07' => "zero seven"
    8 => "next"
  ]
  'y' => "2"
  'z' => "3"
  'n' => "ten"
  'scalar' => [
    0 => "replaced"
  ]
]
[
  'top' => "1"
  'list' => [
    0 => "a"
    1 => "b"
  ]
  'first' => [
    'z' => "3"
  ]
  'second section' => [
    'y' => "2"
  ]
  10 => [
    'n' => "ten"
    'scalar' => [
      0 => "replaced"
    ]
  ]
]
[
  'big' => [
    9223372036854775807 => "max"
  ]
]
"##,
    );
}

/// The key of a `name[]` entry: php-src reads it with `strtoul(name, NULL, 0)` when the name is
/// an integer, so a signed name with a leading `0` is octal, while a longer name starting with
/// `0`, a float or an integer past `PHP_INT_MAX` stays a string key.
#[test]
fn test_parse_ini_string_array_names_as_php_keys() {
    assert_parse_ini(
        r##"foreach (["0[]=a", "0=a\n0[]=b", "+010[]=a", "+08[]=a", "-010[]=a", "+0100[]=a", " 017[]=a", "010[]=a", "-0[]=a", "+7[]=a", "9223372036854775807[]=a", "9223372036854775808[]=a", "1.5[]=a"] as $ini) {
    echo json_encode($ini), " => ";
    show(parse_ini_string($ini));
}
"##,
        r##""0[]=a" => [
  0 => [
    0 => "a"
  ]
]
"0=a\n0[]=b" => [
  0 => [
    0 => "b"
  ]
]
"+010[]=a" => [
  8 => [
    0 => "a"
  ]
]
"+08[]=a" => [
  0 => [
    0 => "a"
  ]
]
"-010[]=a" => [
  -8 => [
    0 => "a"
  ]
]
"+0100[]=a" => [
  64 => [
    0 => "a"
  ]
]
" 017[]=a" => [
  '017' => [
    0 => "a"
  ]
]
"010[]=a" => [
  '010' => [
    0 => "a"
  ]
]
"-0[]=a" => [
  0 => [
    0 => "a"
  ]
]
"+7[]=a" => [
  7 => [
    0 => "a"
  ]
]
"9223372036854775807[]=a" => [
  9223372036854775807 => [
    0 => "a"
  ]
]
"9223372036854775808[]=a" => [
  '9223372036854775808' => [
    0 => "a"
  ]
]
"1.5[]=a" => [
  '1.5' => [
    0 => "a"
  ]
]
"##,
    );
}

/// The same text in the normal, raw and typed scanner modes: keywords, numbers that become
/// ints or floats in typed mode, and the values typed mode leaves as strings.
#[test]
fn test_parse_ini_string_scanner_modes() {
    assert_parse_ini(
        r##"$ini = <<<'INI'
int = 42
negative = -3
float = 1.5
exp = 1e3
hex = 0x1A
octal = 012
huge = 99999999999999999999
overflow = 1.5e400
padded = " 5"
quoted = "42"
mixed = 12abc
bool_on = on
bool_off = off
null_value = null
none_value = none
raw = "x" y ; z
var = ${INI_T}
expr = 1 | 2
INI;
foreach ([INI_SCANNER_NORMAL, INI_SCANNER_RAW, INI_SCANNER_TYPED] as $mode) {
    echo "mode $mode\n";
    show(parse_ini_string($ini, false, $mode));
}
"##,
        r##"mode 0
[
  'int' => "42"
  'negative' => "-3"
  'float' => "1.5"
  'exp' => "1e3"
  'hex' => "0x1A"
  'octal' => "012"
  'huge' => "99999999999999999999"
  'overflow' => "1.5e400"
  'padded' => " 5"
  'quoted' => "42"
  'mixed' => "12abc"
  'bool_on' => "1"
  'bool_off' => ""
  'null_value' => ""
  'none_value' => ""
  'raw' => "xy"
  'var' => "val"
  'expr' => "3"
]
mode 1
[
  'int' => "42"
  'negative' => "-3"
  'float' => "1.5"
  'exp' => "1e3"
  'hex' => "0x1A"
  'octal' => "012"
  'huge' => "99999999999999999999"
  'overflow' => "1.5e400"
  'padded' => " 5"
  'quoted' => "42"
  'mixed' => "12abc"
  'bool_on' => "on"
  'bool_off' => "off"
  'null_value' => "null"
  'none_value' => "none"
  'raw' => "\"x\" y"
  'var' => "${INI_T}"
  'expr' => "1 | 2"
]
mode 2
[
  'int' => int(42)
  'negative' => int(-3)
  'float' => float(1.5)
  'exp' => "1e3"
  'hex' => "0x1A"
  'octal' => int(12)
  'huge' => "99999999999999999999"
  'overflow' => "1.5e400"
  'padded' => " 5"
  'quoted' => "42"
  'mixed' => "12abc"
  'bool_on' => true
  'bool_off' => false
  'null_value' => null
  'none_value' => false
  'raw' => "xy"
  'var' => "val"
  'expr' => int(3)
]
"##,
    );
}

/// Bitwise expressions on C `int`s with `atoi()` operands, and constants: the program's own,
/// predefined ones, a float at precision 14, an array after its warning, and unknown names.
#[test]
fn test_parse_ini_string_constants_and_expressions() {
    assert_parse_ini(
        r##"const GREETING = "hi";
const RATIO = 0.1 + 0.2;
const COUNT = -7;
const ENABLED = true;
const NOTHING = null;
const ITEMS = [1, 2];
$ini = <<<'INI'
or = 1 | 2
and = 6 & 3
xor = 5 ^ 1
not = ~0
bang = !1
bang_zero = !0
group = (1 | 4) & 5
levels = E_ALL & ~E_NOTICE & ~E_DEPRECATED
wrap = 4294967297 | 0
saturate = 99999999999999999999 | 0
saturate_neg = -99999999999999999999 | 0
atoi = " 12x" | 1
text = abc | 1
constant = GREETING
float_constant = RATIO
pi = M_PI
negative = COUNT
bool = ENABLED
null_const = NOTHING
unknown = NOT_A_CONSTANT
colon = GREETING:x
mode = INI_SCANNER_TYPED
eol = "a" PHP_EOL "b"
INI;
show(parse_ini_string($ini));
show(parse_ini_string("typed = (1 | 2) ^ 7\nlevel = E_ALL & ~E_NOTICE\n", false, INI_SCANNER_TYPED));
set_error_handler(function (int $level, string $message) {
    echo "warning: ", $message, "\n";
    return true;
});
show(parse_ini_string("list = ITEMS\n"));
"##,
        r##"[
  'or' => "3"
  'and' => "2"
  'xor' => "4"
  'not' => "-1"
  'bang' => "0"
  'bang_zero' => "1"
  'group' => "5"
  'levels' => "22519"
  'wrap' => "1"
  'saturate' => "-1"
  'saturate_neg' => "0"
  'atoi' => "13"
  'text' => "1"
  'constant' => "hi"
  'float_constant' => "0.3"
  'pi' => "3.1415926535898"
  'negative' => "-7"
  'bool' => "1"
  'null_const' => ""
  'unknown' => "NOT_A_CONSTANT"
  'colon' => "GREETING:x"
  'mode' => "2"
  'eol' => "a\nb"
]
[
  'typed' => int(4)
  'level' => int(30711)
]
warning: Array to string conversion
[
  'list' => "Array"
]
"##,
    );
}

/// `${NAME}` reads the configuration, then the environment, then the fallback.
#[test]
fn test_parse_ini_string_reads_configuration_and_environment() {
    assert_parse_ini(
        r##"show(parse_ini_string(<<<'INI'
env = ${INI_T}
missing = ${INI_MISSING}
fallback = ${INI_MISSING:-default}
fallback_set = ${INI_T:-default}
embedded = "pre ${INI_T} post"
config = ${display_errors}
joined = a${INI_T}b
[sec ${INI_T}]
key[${INI_T}] = 1
INI, true));
"##,
        r##"[
  'env' => "val"
  'missing' => ""
  'fallback' => "default"
  'fallback_set' => "val"
  'embedded' => "pre val post"
  'config' => "1"
  'joined' => "avalb"
  'sec val' => [
    'key' => [
      'val' => "1"
    ]
  ]
]
"##,
    );
}

/// Syntax errors with bison's expected tokens and the ini line, an invalid scanner mode, the
/// mode's `(int)` cast, and the deepest nesting bison's stack accepts.
#[test]
fn test_parse_ini_string_reports_syntax_errors_like_php() {
    assert_parse_ini(
        r##"set_error_handler(function (int $level, string $message) {
    echo "warning: ", json_encode($message), "\n";
    return true;
});
$texts = [
    "a = (",
    "[abc",
    "a = 1\nb = 2\n[x\n",
    "a = b = c",
    "=",
    "a[ = 1",
    "a = \"unterminated",
    "a = )",
    "a = \${x",
    "a = (1",
];
foreach ($texts as $text) {
    var_dump(parse_ini_string($text));
}
var_dump(parse_ini_string("a = (1", false, INI_SCANNER_TYPED));
var_dump(parse_ini_string("a = 1", false, 3));
var_dump(parse_ini_string("a = 1", false, -1));
show(parse_ini_string("a = 1", false, 4294967297));
show(parse_ini_string("a = " . str_repeat("(", 9993) . "1" . str_repeat(")", 9993)));
var_dump(parse_ini_string("a = " . str_repeat("(", 9994) . "1" . str_repeat(")", 9994)));
var_dump(parse_ini_string("a = " . str_repeat("!", 12000) . "1"));
"##,
        r##"warning: "syntax error, unexpected END_OF_LINE in Unknown on line 1\n"
bool(false)
warning: "syntax error, unexpected end of file, expecting ']' in Unknown on line 1\n"
bool(false)
warning: "syntax error, unexpected end of file, expecting ']' in Unknown on line 3\n"
bool(false)
warning: "syntax error, unexpected '=' in Unknown on line 1\n"
bool(false)
warning: "syntax error, unexpected '=' in Unknown on line 1\n"
bool(false)
warning: "syntax error, unexpected end of file, expecting ']' in Unknown on line 1\n"
bool(false)
warning: "syntax error, unexpected end of file, expecting TC_DOLLAR_CURLY or TC_QUOTED_STRING or '\"' in Unknown on line 1\n"
bool(false)
warning: "syntax error, unexpected ')' in Unknown on line 1\n"
bool(false)
warning: "syntax error, unexpected end of file, expecting TC_FALLBACK or '}' in Unknown on line 1\n"
bool(false)
warning: "syntax error, unexpected END_OF_LINE, expecting '^' or '|' or '&' or ')' in Unknown on line 1\n"
bool(false)
warning: "syntax error, unexpected END_OF_LINE, expecting '^' or '|' or '&' or ')' in Unknown on line 1\n"
bool(false)
warning: "Invalid scanner mode"
bool(false)
warning: "Invalid scanner mode"
bool(false)
[
  'a' => "1"
]
[
  'a' => "1"
]
warning: "memory exhausted in Unknown on line 1\n"
bool(false)
warning: "memory exhausted in Unknown on line 1\n"
bool(false)
"##,
    );
}

/// A run-time name, `call_user_func()`, `array_map()` and a first-class callable.
#[test]
fn test_parse_ini_string_through_callables() {
    assert_parse_ini(
        r##"$f = "parse_ini_string";
show($f("a = 1\nb[] = x\n"));
show(call_user_func("parse_ini_string", "[s]\nk = v\n", true));
show(array_map("parse_ini_string", ["x = 1", "y = on"]));
$typed = parse_ini_string(...);
show($typed("n = 5", false, INI_SCANNER_TYPED));
"##,
        r##"[
  'a' => "1"
  'b' => [
    0 => "x"
  ]
]
[
  's' => [
    'k' => "v"
  ]
]
[
  0 => [
    'x' => "1"
  ]
  1 => [
    'y' => "1"
  ]
]
[
  'n' => int(5)
]
"##,
    );
}

/// The function resolves from a namespace in any case, fully qualified or not, and takes named
/// arguments in any order.
/// `$process_sections` and `$scanner_mode` bind by PHP's coercive rules even when the value is
/// only known at run time: a scalar converts (null after the deprecation), while an array, an
/// object, a closure or a resource throws `TypeError` instead of being cast, through a string
/// callable too.
#[test]
fn test_parse_ini_string_binds_runtime_flags_like_php() {
    let output = compile_and_run(
        r##"<?php
set_error_handler(function (int $level, string $message) {
    echo "deprecated: ", $message, "\n";
    return true;
});
function sections(mixed $value) {
    try {
        echo json_encode(parse_ini_string("[s]\nx=1", $value)), "\n";
    } catch (\TypeError $e) {
        echo $e->getMessage(), "\n";
    }
}
function mode(mixed $value) {
    try {
        echo json_encode(parse_ini_string("x=on", false, $value)), "\n";
    } catch (\TypeError $e) {
        echo $e->getMessage(), "\n";
    }
}
foreach ([null, "0", "", "a", 1.5, 0, [], new \stdClass(), fn() => 1] as $value) {
    sections($value);
}
sections(STDIN);
foreach ([null, "1", "x", 1.0, 1.5, [], true] as $value) {
    mode($value);
}
$callable = "parse_ini_string";
try {
    $callable("x=1", []);
} catch (\TypeError $e) {
    echo $e->getMessage(), "\n";
}
echo json_encode($callable("[s]\nx=on", "yes", INI_SCANNER_RAW)), "\n";
"##,
    );
    assert_eq!(
        output,
        r##"deprecated: parse_ini_string(): Passing null to parameter #2 ($process_sections) of type bool is deprecated
{"x":"1"}
{"x":"1"}
{"x":"1"}
{"s":{"x":"1"}}
{"s":{"x":"1"}}
{"x":"1"}
parse_ini_string(): Argument #2 ($process_sections) must be of type bool, array given
parse_ini_string(): Argument #2 ($process_sections) must be of type bool, stdClass given
parse_ini_string(): Argument #2 ($process_sections) must be of type bool, Closure given
parse_ini_string(): Argument #2 ($process_sections) must be of type bool, resource given
deprecated: parse_ini_string(): Passing null to parameter #3 ($scanner_mode) of type int is deprecated
{"x":"1"}
{"x":"on"}
parse_ini_string(): Argument #3 ($scanner_mode) must be of type int, string given
{"x":"on"}
deprecated: Implicit conversion from float 1.5 to int loses precision
{"x":"on"}
parse_ini_string(): Argument #3 ($scanner_mode) must be of type int, array given
{"x":"on"}
parse_ini_string(): Argument #2 ($process_sections) must be of type bool, array given
{"s":{"x":"on"}}
"##
    );
}

/// Under `strict_types=1` only a bool binds to `$process_sections` and only an int to
/// `$scanner_mode`, for a direct call and for a string callable called from the strict file.
#[test]
fn test_parse_ini_string_binds_flags_strictly() {
    let output = compile_and_run(
        r##"<?php
declare(strict_types=1);

function sections(mixed $value) {
    try {
        echo json_encode(parse_ini_string("[s]\nx=1", $value)), "\n";
    } catch (\TypeError $e) {
        echo $e->getMessage(), "\n";
    }
}
function mode(mixed $value) {
    try {
        echo json_encode(parse_ini_string("x=on", false, $value)), "\n";
    } catch (\TypeError $e) {
        echo $e->getMessage(), "\n";
    }
}
foreach ([null, "0", 1, 1.5, [], true] as $value) {
    sections($value);
}
foreach ([null, "1", 1.0, true, 2] as $value) {
    mode($value);
}
$callable = "parse_ini_string";
try {
    $callable("x=1", 1);
} catch (\TypeError $e) {
    echo $e->getMessage(), "\n";
}
echo json_encode($callable("[s]\nx=1", true)), "\n";
"##,
    );
    assert_eq!(
        output,
        r##"parse_ini_string(): Argument #2 ($process_sections) must be of type bool, null given
parse_ini_string(): Argument #2 ($process_sections) must be of type bool, string given
parse_ini_string(): Argument #2 ($process_sections) must be of type bool, int given
parse_ini_string(): Argument #2 ($process_sections) must be of type bool, float given
parse_ini_string(): Argument #2 ($process_sections) must be of type bool, array given
{"s":{"x":"1"}}
parse_ini_string(): Argument #3 ($scanner_mode) must be of type int, null given
parse_ini_string(): Argument #3 ($scanner_mode) must be of type int, string given
parse_ini_string(): Argument #3 ($scanner_mode) must be of type int, float given
parse_ini_string(): Argument #3 ($scanner_mode) must be of type int, true given
{"x":true}
parse_ini_string(): Argument #2 ($process_sections) must be of type bool, int given
{"s":{"x":"1"}}
"##
    );
}

/// `$ini_string` binds first, by PHP's coercive rules: scalars convert, `null` deprecates, a
/// `Stringable` object converts through `__toString()` before a later argument is refused, and
/// an array, a plain object, a resource or a closure throws naming argument #1, whether the value
/// is known statically, only at run time, or reaches the builtin through a string callable.
#[test]
fn test_parse_ini_string_binds_its_text_like_php() {
    let output = compile_and_run(
        r##"<?php
set_error_handler(function (int $level, string $message) {
    echo "deprecated: ", $message, "\n";
    return true;
});
class Text {
    public function __toString(): string {
        echo "converting\n";
        return "from = object";
    }
}
class Plain {}
function parse(mixed $ini, mixed $sections = false, mixed $mode = 0) {
    try {
        echo json_encode(parse_ini_string($ini, $sections, $mode)), "\n";
    } catch (\TypeError $e) {
        echo $e->getMessage(), "\n";
    }
}
parse("a = 1");
parse(42);
parse(1.5);
parse(true);
parse(false);
parse(null);
parse(null, null);
parse([], null);
parse([], []);
parse([], false, null);
parse(new Text());
parse(new Text(), []);
parse(new Plain());
parse(STDIN);
parse(fn() => 1);
echo json_encode(parse_ini_string(new Text())), "\n";
foreach ([new Plain(), fopen("php://memory", "r"), fn() => 1] as $value) {
    try {
        echo json_encode(parse_ini_string($value)), "\n";
    } catch (\TypeError $e) {
        echo $e->getMessage(), "\n";
    }
}
$callable = "parse_ini_string";
echo json_encode($callable(new Text())), "\n";
try {
    $callable(new Text(), false, []);
} catch (\TypeError $e) {
    echo $e->getMessage(), "\n";
}
"##,
    );
    assert_eq!(
        output,
        r##"{"a":"1"}
[]
[]
[]
[]
deprecated: parse_ini_string(): Passing null to parameter #1 ($ini_string) of type string is deprecated
[]
deprecated: parse_ini_string(): Passing null to parameter #1 ($ini_string) of type string is deprecated
deprecated: parse_ini_string(): Passing null to parameter #2 ($process_sections) of type bool is deprecated
[]
parse_ini_string(): Argument #1 ($ini_string) must be of type string, array given
parse_ini_string(): Argument #1 ($ini_string) must be of type string, array given
parse_ini_string(): Argument #1 ($ini_string) must be of type string, array given
converting
{"from":"object"}
converting
parse_ini_string(): Argument #2 ($process_sections) must be of type bool, array given
parse_ini_string(): Argument #1 ($ini_string) must be of type string, Plain given
parse_ini_string(): Argument #1 ($ini_string) must be of type string, resource given
parse_ini_string(): Argument #1 ($ini_string) must be of type string, Closure given
converting
{"from":"object"}
parse_ini_string(): Argument #1 ($ini_string) must be of type string, Plain given
parse_ini_string(): Argument #1 ($ini_string) must be of type string, resource given
parse_ini_string(): Argument #1 ($ini_string) must be of type string, Closure given
converting
{"from":"object"}
converting
parse_ini_string(): Argument #3 ($scanner_mode) must be of type int, array given
"##
    );
}

/// Under `strict_types=1` only a string binds `$ini_string`, and its refusal comes before the
/// flags are looked at.
#[test]
fn test_parse_ini_string_binds_its_text_strictly() {
    let output = compile_and_run(
        r##"<?php
declare(strict_types=1);

class Text {
    public function __toString(): string {
        return "from = object";
    }
}
function parse(mixed $ini, mixed $sections = false, mixed $mode = 0) {
    try {
        echo json_encode(parse_ini_string($ini, $sections, $mode)), "\n";
    } catch (\TypeError $e) {
        echo $e->getMessage(), "\n";
    }
}
parse("a = 1");
parse(1, 1);
parse(1, false, 1.5);
parse(true);
parse(null);
parse(new Text());
parse("a = 1", 1);
try {
    parse_ini_string(new Text());
} catch (\TypeError $e) {
    echo $e->getMessage(), "\n";
}
$callable = "parse_ini_string";
try {
    $callable(new Text(), false, []);
} catch (\TypeError $e) {
    echo $e->getMessage(), "\n";
}
"##,
    );
    assert_eq!(
        output,
        r##"{"a":"1"}
parse_ini_string(): Argument #1 ($ini_string) must be of type string, int given
parse_ini_string(): Argument #1 ($ini_string) must be of type string, int given
parse_ini_string(): Argument #1 ($ini_string) must be of type string, true given
parse_ini_string(): Argument #1 ($ini_string) must be of type string, null given
parse_ini_string(): Argument #1 ($ini_string) must be of type string, Text given
parse_ini_string(): Argument #2 ($process_sections) must be of type bool, int given
parse_ini_string(): Argument #1 ($ini_string) must be of type string, Text given
parse_ini_string(): Argument #1 ($ini_string) must be of type string, Text given
"##
    );
}

/// An unpacked call binds only the arguments it passes: an omitted optional parameter keeps its
/// default without a deprecation, positionally or by name, from a literal or a run-time array,
/// while a `null` the array does pass is deprecated as PHP does.
#[test]
fn test_parse_ini_string_unpacked_arguments_keep_their_defaults() {
    let output = compile_and_run(
        r##"<?php
set_error_handler(function (int $level, string $message) {
    echo "deprecated: ", $message, "\n";
    return true;
});
echo json_encode(parse_ini_string(...["a = 1"])), "\n";
echo json_encode(parse_ini_string(...["ini_string" => "a = on", "scanner_mode" => INI_SCANNER_RAW])), "\n";
echo json_encode(parse_ini_string(...["a = 1", null])), "\n";
echo json_encode(parse_ini_string(...["[s]\na = 1", true])), "\n";
$args = ["[s]\na = on", true, INI_SCANNER_RAW];
echo json_encode(parse_ini_string(...$args)), "\n";
$named = ["scanner_mode" => INI_SCANNER_TYPED, "ini_string" => "a = on"];
echo json_encode(parse_ini_string(...$named)), "\n";
function mixedArgs(mixed $args) {
    echo json_encode(parse_ini_string(...$args)), "\n";
}
mixedArgs(["a = yes"]);
mixedArgs(["a = yes", null, null]);
mixedArgs(["ini_string" => "a = on", "scanner_mode" => INI_SCANNER_RAW]);
echo json_encode(call_user_func_array("parse_ini_string", ["a = off"])), "\n";
echo json_encode(call_user_func_array("parse_ini_string", ["ini_string" => "a = off", "scanner_mode" => INI_SCANNER_RAW])), "\n";
"##,
    );
    assert_eq!(
        output,
        r##"{"a":"1"}
{"a":"on"}
deprecated: parse_ini_string(): Passing null to parameter #2 ($process_sections) of type bool is deprecated
{"a":"1"}
{"s":{"a":"1"}}
{"s":{"a":"on"}}
{"a":true}
{"a":"1"}
deprecated: parse_ini_string(): Passing null to parameter #2 ($process_sections) of type bool is deprecated
deprecated: parse_ini_string(): Passing null to parameter #3 ($scanner_mode) of type int is deprecated
{"a":"1"}
{"a":"on"}
{"a":""}
{"a":"off"}
"##
    );
}

/// A `parse_ini_string` callable chosen at run time takes a value of any type and binds it by
/// php's parameter rules, like PHP 8.5.10: `array_map()` invokes it coercively in either mode
/// (an int, a float, a bool and a `Stringable` convert, `null` is deprecated, an array is
/// refused), while `$f()`, `call_user_func()` and `call_user_func_array()` follow the calling
/// file's `strict_types`. The callable filter used to admit only string elements, so
/// `array_map($f, [42])` stopped the program.
#[test]
fn test_parse_ini_string_runtime_selected_callbacks_take_any_value() {
    let coercive = compile_and_run(
        r##"<?php
set_error_handler(function (int $no, string $message): bool { echo $no, "|", $message, "\n"; return true; });
class Text { public function __toString(): string { return "t = 1"; } }
function pick(): string { $names = ["strlen", "parse_ini_string"]; return $names[random_int(1, 1)]; }
function values(): array { return ["a = 1", 42, 1.5, true, null, new Text()]; }
$f = pick();
echo json_encode(array_map($f, [42])), "\n";
echo json_encode(array_map($f, values())), "\n";
try { array_map($f, ["b = 2", [1]]); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
echo json_encode(call_user_func($f, 42)), "\n";
echo json_encode(call_user_func_array($f, [new Text(), 0, "1"])), "\n";
echo json_encode($f(7)), "\n";
"##,
    );
    assert_eq!(
        coercive,
        r##"[[]]
8192|parse_ini_string(): Passing null to parameter #1 ($ini_string) of type string is deprecated
[{"a":"1"},[],[],[],[],{"t":"1"}]
parse_ini_string(): Argument #1 ($ini_string) must be of type string, array given
[]
{"t":"1"}
[]
"##
    );
    let strict = compile_and_run(
        r##"<?php
declare(strict_types=1);
set_error_handler(function (int $no, string $message): bool { echo $no, "|", $message, "\n"; return true; });
class Text { public function __toString(): string { return "t = 1"; } }
function pick(): string { $names = ["strlen", "parse_ini_string"]; return $names[random_int(1, 1)]; }
function values(): array { return ["a = 1", 42, 1.5, true, null, new Text()]; }
$f = pick();
echo json_encode(array_map($f, [42])), "\n";
echo json_encode(array_map($f, values())), "\n";
try { array_map($f, ["b = 2", [1]]); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { echo json_encode(call_user_func($f, 42)), "\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { echo json_encode(call_user_func_array($f, [new Text(), 0, "1"])), "\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
try { echo json_encode($f(7)), "\n"; } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
"##,
    );
    assert_eq!(
        strict,
        r##"[[]]
8192|parse_ini_string(): Passing null to parameter #1 ($ini_string) of type string is deprecated
[{"a":"1"},[],[],[],[],{"t":"1"}]
parse_ini_string(): Argument #1 ($ini_string) must be of type string, array given
parse_ini_string(): Argument #1 ($ini_string) must be of type string, int given
parse_ini_string(): Argument #1 ($ini_string) must be of type string, Text given
parse_ini_string(): Argument #1 ($ini_string) must be of type string, int given
"##
    );
}

/// The text a `Stringable` argument converts to is released when a later argument throws, when
/// the invalid-mode warning's handler throws, and after a successful parse; diagnostics raised
/// after `__toString()` still name the call's line.
#[test]
fn test_parse_ini_string_releases_a_converted_text() {
    let output = compile_and_run_with_heap_debug(
        r##"<?php
class Text {
    public function __toString(): string {
        return str_repeat("k", 3) . " = " . str_repeat("v", 40);
    }
}
function parse(mixed $ini, mixed $sections = false, mixed $mode = 0) {
    try {
        echo json_encode(parse_ini_string($ini, $sections, $mode)), "\n";
    } catch (\Throwable $e) {
        echo get_class($e), ": ", $e->getMessage(), "\n";
    }
}
parse(new Text());
parse(new Text(), [], 0);
parse(new Text(), false, []);
set_error_handler(function (int $level, string $message, string $file, int $line) {
    throw new RuntimeException("$message on line $line");
});
parse(new Text(), false, 9);
parse(new Text(), null);
restore_error_handler();
$callable = "parse_ini_string";
echo json_encode($callable(new Text(), true)), "\n";
echo "done\n";
"##,
    );
    assert!(output.success, "stdout={:?}\nstderr={}", output.stdout, output.stderr);
    assert_eq!(
        output.stdout,
        r##"{"kkk":"vvvvvvvvvvvvvvvvvvvvvvvvvvvvvvvvvvvvvvvv"}
TypeError: parse_ini_string(): Argument #2 ($process_sections) must be of type bool, array given
TypeError: parse_ini_string(): Argument #3 ($scanner_mode) must be of type int, array given
RuntimeException: Invalid scanner mode on line 9
RuntimeException: parse_ini_string(): Passing null to parameter #2 ($process_sections) of type bool is deprecated on line 9
{"kkk":"vvvvvvvvvvvvvvvvvvvvvvvvvvvvvvvvvvvvvvvv"}
done
"##,
    );
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}

/// A chain of adjacent quoted pieces grows one string instead of keeping a copy per piece: 20000
/// pieces used to retain about 200 MB of intermediate text.
#[test]
fn test_parse_ini_string_concatenation_memory_is_linear() {
    let output = compile_and_run(
        r##"<?php
$ini = "key=" . str_repeat('"x"', 20000);
$before = memory_get_peak_usage();
$result = parse_ini_string($ini);
$grown = memory_get_peak_usage() - $before;
echo strlen($result["key"]), "\n";
echo $grown < 8 * 1024 * 1024 ? "linear\n" : "grew by $grown bytes\n";
"##,
    );
    assert_eq!(output, "20000\nlinear\n");
}

/// Inside a namespace the call falls back to the global function, in any case, fully qualified
/// with a qualified constant, and with named arguments that skip `$process_sections`.
#[test]
fn test_parse_ini_string_resolves_from_a_namespace() {
    let output = compile_and_run(
        r##"<?php
namespace App;

var_dump(PARSE_INI_STRING("a = 1"));
var_dump(\parse_ini_string("b = 2", false, \INI_SCANNER_TYPED));
var_dump(parse_ini_string(ini_string: "c = on", scanner_mode: INI_SCANNER_RAW));
"##,
    );
    assert_eq!(
        output,
        r##"array(1) {
  ["a"]=>
  string(1) "1"
}
array(1) {
  ["b"]=>
  int(2)
}
array(1) {
  ["c"]=>
  string(2) "on"
}
"##,
    );
}

/// `eval()` code runs the compiled routine through the runtime bridge.
#[test]
fn test_parse_ini_string_inside_eval() {
    assert_parse_ini(
        r##"show(eval('return parse_ini_string("e = E_ALL & ~E_NOTICE\nv = \${INI_T}", false, INI_SCANNER_TYPED);'));
"##,
        r##"[
  'e' => int(30711)
  'v' => "val"
]
"##,
    );
}

/// A `Stringable` object whose class `eval()` declared converts through its own `__toString()`:
/// its class id is synthetic, which the compiled conversion table cannot index, so it used to
/// bind as `""` and parse to an empty array, from compiled code, a string callable and `eval()`.
#[test]
fn test_parse_ini_string_binds_an_eval_declared_stringable() {
    let output = compile_and_run_capture_merged(
        r##"<?php
$o = eval('class T { function __toString(): string { return "a=1"; } } return new T;');
$m = $argc > 5 ? 1 : $o;
var_dump(parse_ini_string($m));
$f = $argc > 5 ? "strlen" : "parse_ini_string";
var_dump($f($m));
eval('var_dump(parse_ini_string(new T));');
eval('$g = "parse_ini_string"; var_dump($g(new T));');
"##,
    );
    assert!(output.success, "{}{}", output.stdout, output.stderr);
    assert_eq!(output.stdout, "array(1) {\n  [\"a\"]=>\n  string(1) \"1\"\n}\n".repeat(4));
}

/// A throwing error handler during the parse, and a large text, leave no heap block behind:
/// the cleanup record releases the parse when the "Array to string conversion" warning
/// throws, and the syntax error warns after the parse released everything. The handler is
/// removed before the end: one still installed at exit is reported live (#2808).
#[test]
fn test_parse_ini_string_releases_its_memory() {
    let source = format!("{SHOW}{}", r##"const ITEMS = [1];
set_error_handler(function (int $level, string $message) {
    throw new RuntimeException($message);
});
foreach (["a = 1\nb[] = x\nc = ITEMS\nd = 3\n", "[s]\na = 1\nb = )\n"] as $ini) {
    try {
        parse_ini_string($ini, true);
        echo "parsed\n";
    } catch (RuntimeException $e) {
        echo "caught: ", json_encode($e->getMessage()), "\n";
    }
}
show(parse_ini_string(str_repeat("key = value\n", 200) . "list[] = " . str_repeat("x", 5000) . "\n") !== false);
restore_error_handler();
echo "done\n";
"##);
    let output = compile_and_run_with_heap_debug(&source);
    assert!(output.success, "stdout={:?}\nstderr={}", output.stdout, output.stderr);
    assert_eq!(
        output.stdout,
        r##"caught: "Array to string conversion"
caught: "syntax error, unexpected ')' in Unknown on line 3\n"
true
done
"##,
    );
    assert!(output.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", output.stderr);
}
