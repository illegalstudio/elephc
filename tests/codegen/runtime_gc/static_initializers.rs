//! Purpose:
//! Ownership of values that initialize `static` variables at run time.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Every expected output was produced by PHP 8.5; each program must end without a leak.

use crate::support::*;

/// A static string built by a concatenation keeps its bytes after other concatenations.
#[test]
fn test_static_string_initializer_survives_later_concatenations() {
    let out = compile_and_run_with_heap_debug(r##"<?php
function m() { static $b = 'a' . PHP_INT_SIZE . $GLOBALS['argc']; return $b; }
function n($x) { static $b = 'a' . $x; return $b; }
m(); n(4); $z = 'zz' . $argc . 'yy'; echo m(), n(5), $z, "\n";
$z = str_repeat('q', $argc + 3) . 'yy'; echo m(), n(5), $z, "\n";
"##);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
    assert_eq!(out.stdout, r##"a81a4zz1yy
a81a4qqqqyy
"##);
}

/// A static initialized from a parameter, property or character holds a value of its own.
#[test]
fn test_static_initializer_retains_borrowed_parameters_and_properties() {
    let out = compile_and_run_with_heap_debug(r##"<?php
class D { public $n; function __construct($n) { $this->n = $n; } function __destruct() { echo "~{$this->n}\n"; } }
class H { public array $l = [1, 2]; public string $s = 'str'; }
function arr(array $p) { static $a = $p; $a[] = 1; return count($a); }
function obj(D $d) { static $o = $d; return $o->n; }
function prop(H $h) { static $l = $h->l; static $s = $h->s; $l[] = 3; return count($l) . $s . count($h->l); }
function str1(string $x) { static $b = $x; static $c = "v$x"; static $u = strtoupper($x); static $e = $x[0]; $c .= '!'; return "$b $c $u $e"; }
function num($i) { static $n = $i * 2; static $t = $i ? "yes$i" : 'no'; static $k = [$i, "k$i"]; return $n . $t . json_encode($k); }
function go() {
    $x = [str_repeat('z', 3)]; echo arr($x), arr([]), count($x), "\n"; unset($x);
    echo obj(new D(1)), obj(new D(2)), "\n";
    $h = new H; echo prop($h), "\n"; unset($h); echo prop(new H), "\n";
    $s = str_repeat('ab', 2); echo str1($s), "\n"; unset($s); $z = str_repeat('qq', 9) . 'r'; echo str1('other'), strlen($z), "\n";
    echo num(3), num(4), "\n";
}
go(); echo "end\n";
"##);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
    assert_eq!(out.stdout, r##"231
1~2
1
3str2
4str2
abab vabab! ABAB a
abab vabab!! ABAB a19
6yes3[3,"k3"]6yes3[3,"k3"]
end
~1
"##);
}

/// Mixed values, references, other statics, captures and new objects initialize a static safely.
#[test]
fn test_static_initializer_retains_every_kind_of_source() {
    let out = compile_and_run_with_heap_debug(r##"<?php
class D { public $n; public ?D $next = null; function __construct($n) { $this->n = $n; } function __destruct() { echo "~{$this->n}\n"; } }
function mixedp(mixed $m) { static $s = $m; if (is_array($s)) { $s[] = 1; } return json_encode($s); }
function un($d) { static $o = $d; return $o->n; }
function ref(&$r) { static $k = $r; $r = 9; return json_encode($k); }
function own(int $i) { static $o = new D($i); static $a = [new D($i + 1)]; return $o->n + $a[0]->n; }
function nest(D $d) { static $o = $d->next; return $o->n; }
function other(array $p) { static $a = $p; static $b = $a; $b[] = 5; return count($a) . count($b); }
function clos() { $v = str_repeat('k', 3); $f = function () use ($v) { static $s = $v; $s .= '.'; return $s; }; return $f() . $f(); }
function cast(int $i) { static $s = (string) $i; static $j = $i . ''; static $t = "$i"; static $c = trim(" $i "); $x = 'other' . $i; return "$s $j $t $c"; }
$l = [1, 2]; echo mixedp($l), mixedp(3), count($l), mixedp('x'), "\n";
echo un(new D(1)), un(new D(2)), "\n";
$q = [1]; echo ref($q), ref($q), $q, "\n";
echo own(10), own(20), "\n";
$h = new D(3); $h->next = new D(4); echo nest($h), "\n"; $h = null; echo nest(new D(5)), "\n";
echo other([1]), other([1, 2, 3]), clos(), "\n";
echo cast(12), cast(13), "\n";
echo "end\n";
"##);
    assert!(out.stderr.contains("HEAP DEBUG: leak summary: clean"), "{}", out.stderr);
    assert_eq!(out.stdout, r##"[1,2,1][1,2,1,1]2[1,2,1,1,1]
1~2
1
[1][1]9
2121
4
~3
~5
4
1213kkk.kkk..
12 12 12 1212 12 12 12
end
~1
~10
~11
~4
"##);
}
