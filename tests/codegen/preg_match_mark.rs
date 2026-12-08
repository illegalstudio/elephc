//! Purpose:
//! End-to-end regression tests for the `MARK` entry compiled `preg_match()` adds to
//! `$matches` when the match passed a `(*MARK:name)` verb (issue #2679).
//!
//! Called from:
//! - `cargo test --test codegen_tests_ext preg_match_mark::` through the PCRE test module.
//!
//! Key details:
//! - Every expected string is PHP's output for the same program.
//! - Patterns that must not be known at compile time are built from `$argc`, like the
//!   regexes a router assembles at run time.
//! - A pattern that may report a mark (anything but a literal without `(*`) makes
//!   `$matches` the boxed `array<mixed>`, and a marked match turns it into hash storage
//!   behind that type; the fixtures read it back through `isset`, `array_key_exists`,
//!   `count`, `foreach`, `json_encode` and `var_dump`, at top level and in functions.
//! - The ownership fixture runs under heap debug, so a leaked or double-released
//!   container or mark name fails it.

use crate::support::*;

/// The issue's program: a literal pattern whose match passes `(*MARK:b)`.
#[test]
fn test_preg_match_reports_mark_entry() {
    let out = compile_and_run(
        r##"<?php
var_dump(preg_match('#^/hello/([^/]+)(*MARK:b)$#', '/hello/tempest', $m));
var_dump($m);
"##,
    );
    assert_eq!(
        out,
        "int(1)\n\
         array(3) {\n  [0]=>\n  string(14) \"/hello/tempest\"\n  [1]=>\n  string(7) \"tempest\"\n  \
         [\"MARK\"]=>\n  string(1) \"b\"\n}\n"
    );
}

/// A router picks its route from `$matches['MARK']` of a regex built at run time.
///
/// The alternation mirrors Symfony's `CompiledUrlMatcher` (`(?|...(*:N)|...)`), and the
/// checks mirror Tempest's `array_key_exists('MARK', $matches)`. `MARK` comes after the
/// numbered groups, an alternative without a mark and a mark off the matching path report
/// none, and a failed match leaves `$matches` empty.
#[test]
fn test_preg_match_mark_selects_runtime_route() {
    let out = compile_and_run(
        r##"<?php
function route(string $regex, string $path): string {
    if (!preg_match($regex, $path, $matches)) {
        return 'none ' . count($matches);
    }
    if (!isset($matches['MARK'])) {
        return 'unmarked ' . count($matches) . (array_key_exists('MARK', $matches) ? ' has' : ' no');
    }
    $out = 'route ' . (int) $matches['MARK'] . ' [' . $matches['MARK'] . ']';
    foreach ($matches as $key => $value) {
        $out .= ' ' . $key . '=' . $value;
    }
    return $out . ' n=' . count($matches) . (array_key_exists('MARK', $matches) ? ' has' : ' no');
}
$regex = '{^(?|/user/([^/]++)(*:' . (20 + $argc) . ')|/post/(\d+)/([a-z]+)(*:' . (40 + $argc) . ')|/plain)$}sD';
echo route($regex, '/user/ada'), "\n";
echo route($regex, '/post/7/edit'), "\n";
echo route($regex, '/plain'), "\n";
echo route($regex, '/nope'), "\n";
echo route('#^/hello/([^/]+)(*MARK:b)$#', '/hello/tempest'), "\n";
echo route('/a(*MARK:skipped)x|a(b)?/', 'a'), "\n";
"##,
    );
    assert_eq!(
        out,
        "route 21 [21] 0=/user/ada 1=ada MARK=21 n=3 has\n\
         route 41 [41] 0=/post/7/edit 1=7 2=edit MARK=41 n=4 has\n\
         unmarked 1 no\n\
         none 0\n\
         route 0 [b] 0=/hello/tempest 1=tempest MARK=b n=3 has\n\
         unmarked 1 no\n"
    );
}

/// `$flags` and `$offset` keep `MARK` a plain string after the shaped groups.
///
/// `PREG_OFFSET_CAPTURE` pairs and `PREG_UNMATCHED_AS_NULL` nulls apply to the numbered
/// groups only, a failed match still writes `[]`, and an unmarked match stays a list.
#[test]
fn test_preg_match_mark_with_flags_and_offset() {
    let out = compile_and_run(
        r##"<?php
echo preg_match('/(b)(x)?(*MARK:m1)/', 'abcd', $m, PREG_OFFSET_CAPTURE), json_encode($m), "\n";
echo preg_match('/(b)(x)?(z)?(*MARK:m2)/', 'abcd', $m, PREG_UNMATCHED_AS_NULL), json_encode($m), "\n";
echo preg_match('/(b)(x)?(*:m3)/', 'abcd', $m, PREG_UNMATCHED_AS_NULL | PREG_OFFSET_CAPTURE), json_encode($m), "\n";
echo preg_match('/b(*MARK:m4)/', 'abab', $m, 0, 2), json_encode($m), "\n";
echo preg_match('/b(*MARK:m5)/', 'abab', $m, PREG_OFFSET_CAPTURE, -1), json_encode($m), "\n";
echo preg_match('/q(*MARK:m6)/', 'abcd', $m, PREG_OFFSET_CAPTURE), json_encode($m), "\n";
echo preg_match('/(b)(c)?/', 'abcd', $m, PREG_UNMATCHED_AS_NULL), json_encode($m), "\n";
$pattern = '/(a)(*MARK:' . str_repeat('k', $argc + 2) . ')/';
var_dump(preg_match($pattern, 'xa', $m, PREG_OFFSET_CAPTURE));
var_dump($m, isset($m['MARK']), array_key_exists('MARK', $m), is_string($m['MARK']), count($m));
"##,
    );
    assert_eq!(
        out,
        "1{\"0\":[\"b\",1],\"1\":[\"b\",1],\"MARK\":\"m1\"}\n\
         1{\"0\":\"b\",\"1\":\"b\",\"2\":null,\"3\":null,\"MARK\":\"m2\"}\n\
         1{\"0\":[\"b\",1],\"1\":[\"b\",1],\"2\":[null,-1],\"MARK\":\"m3\"}\n\
         1{\"0\":\"b\",\"MARK\":\"m4\"}\n\
         1{\"0\":[\"b\",3],\"MARK\":\"m5\"}\n\
         0[]\n\
         1[\"bc\",\"b\",\"c\"]\n\
         int(1)\n\
         array(3) {\n  [0]=>\n  array(2) {\n    [0]=>\n    string(1) \"a\"\n    [1]=>\n    int(1)\n  }\n  \
         [1]=>\n  array(2) {\n    [0]=>\n    string(1) \"a\"\n    [1]=>\n    int(1)\n  }\n  \
         [\"MARK\"]=>\n  string(3) \"kkk\"\n}\n\
         bool(true)\nbool(true)\nbool(true)\nint(3)\n"
    );
}

/// A constant route regex is not a literal pattern, so it takes the boxed form too, and a
/// marked `$matches` held in a function local survives the consumers a router reaches
/// for: `implode`, `array_keys`, `array_values`, `in_array`, `foreach` in another
/// function, a property store, a closure capture, a copy that separates on write, list
/// destructuring and a `return`. A literal pattern without verbs keeps typed strings.
#[test]
fn test_preg_match_mark_function_local_consumers() {
    let out = compile_and_run(
        r##"<?php
const ROUTES = '{^(?|/user/([^/]++)(*:u)|/post/(\d+)(*:p))$}';
class Hit {
    public array $matches = [];
    public static function describe(array $matches): string {
        $out = '';
        foreach ($matches as $key => $value) {
            $out .= $key . '=' . $value . ';';
        }
        return $out;
    }
}
function matched(string $path): array {
    preg_match(ROUTES, $path, $matches);
    return $matches;
}
function run(string $path): void {
    if (!preg_match(ROUTES, $path, $m)) {
        echo "no match\n";
        return;
    }
    echo implode(',', $m), ' ', json_encode(array_keys($m)), ' ', json_encode(array_values($m)), "\n";
    echo Hit::describe($m), ' ', json_encode(in_array('u', $m)), "\n";
    $hit = new Hit();
    $hit->matches = $m;
    $reader = function () use ($m) { return $m['MARK'] . count($m); };
    echo $hit->matches['MARK'], $hit->matches[1], ' ', $reader(), "\n";
    $copy = $m;
    $copy[] = 'tail';
    unset($copy['MARK']);
    echo json_encode($copy), ' ', json_encode($m), "\n";
    [$whole, $first] = $m;
    echo $whole, ' ', $first, ' ', json_encode(matched($path)), "\n";
}
run('/user/ada');
run('/post/7');
run('/nope');
function typed(string $subject): string {
    preg_match('/(\w+)@(\w+)/', $subject, $m);
    return strtoupper($m[1]) . ':' . strlen($m[2]) . ':' . implode('|', $m);
}
echo typed('ada@example'), "\n";
"##,
    );
    assert_eq!(
        out,
        "/user/ada,ada,u [0,1,\"MARK\"] [\"\\/user\\/ada\",\"ada\",\"u\"]\n\
         0=/user/ada;1=ada;MARK=u; true\n\
         uada u3\n\
         [\"\\/user\\/ada\",\"ada\",\"tail\"] {\"0\":\"\\/user\\/ada\",\"1\":\"ada\",\"MARK\":\"u\"}\n\
         /user/ada ada {\"0\":\"\\/user\\/ada\",\"1\":\"ada\",\"MARK\":\"u\"}\n\
         /post/7,7,p [0,1,\"MARK\"] [\"\\/post\\/7\",\"7\",\"p\"]\n\
         0=/post/7;1=7;MARK=p; false\n\
         p7 p3\n\
         [\"\\/post\\/7\",\"7\",\"tail\"] {\"0\":\"\\/post\\/7\",\"1\":\"7\",\"MARK\":\"p\"}\n\
         /post/7 7 {\"0\":\"\\/post\\/7\",\"1\":\"7\",\"MARK\":\"p\"}\n\
         no match\n\
         ADA:7:ada@example|ada|example\n"
    );
}

/// Reusing one `$matches` across marked, unmarked and failed matches neither keeps a stale
/// `MARK` nor leaks: every container and mark name is released, and a copy of a marked
/// array separates on write.
#[test]
fn test_preg_match_mark_ownership_across_reuse() {
    let out = compile_and_run_with_heap_debug_and_regex(
        r##"<?php
function probe(string $pattern, string $subject): string {
    $r = preg_match($pattern, $subject, $m);
    $keys = '';
    foreach ($m as $key => $value) {
        $keys .= '[' . $key . ':' . $value . ']';
    }
    return $r . $keys;
}
$m = ['stale'];
$total = 0;
for ($i = 0; $i < 300; $i++) {
    preg_match('/(a)(*MARK:first' . $argc . ')/', 'a', $m);
    $total += strlen($m['MARK']);
    preg_match('/(a)(b)?/', 'a', $m);
    $total += count($m) + (isset($m['MARK']) ? 1000 : 0);
    preg_match('/z(*MARK:never)/', 'a', $m);
    $total += count($m);
    preg_match('/(a)(*MARK:w)/', 'a', $w, PREG_UNMATCHED_AS_NULL);
    $total += strlen($w['MARK']) + count($w);
    $copy = $w;
    $copy['MARK'] = 'changed';
    $total += strlen($w['MARK']) + strlen($copy['MARK']);
}
echo $total, "\n";
echo probe('/(a)(*MARK:x)|(b)(*MARK:y)/', 'b'), "\n";
echo probe('/(a)(*MARK:x)|(b)(*MARK:y)/', 'a'), "\n";
echo probe('/(a)(*MARK:x)|(b)(*MARK:y)/', 'c'), "\n";
"##,
    );
    assert!(out.success, "{}", out.stderr);
    assert_eq!(
        out.stdout,
        "6000\n1[0:b][1:][2:b][MARK:y]\n1[0:a][1:a][MARK:x]\n0\n"
    );
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
}
