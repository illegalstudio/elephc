<?php
class Base { public int $i = 1; public ?string $s = null; public $u = 1; protected int $prot = 5; private int $priv = 6; public float $fb; }
class K0 extends Base { public float $f0 = 1.5; public ?int $n0 = null; public string $t0 = "a"; public bool $b0 = true; public int|string $us0 = 1; private int $p0 = 3; protected string $q0 = "q"; }
class K1 extends Base { public float $f1 = 1.5; public ?int $n1 = null; public string $t1 = "a"; public int $un1; }
class K2 extends K1 { public float $f2 = 1.5; public ?int $n2 = null; }
class K3 extends Base { public float $f3 = 1.5; public ?int $n3 = null; }
class K4 extends Base { public float $f4 = 1.5; public ?int $n4 = null; }
class K5 extends Base { public float $f5 = 1.5; public ?int $n5 = null; }
class K6 extends Base { public float $f6 = 1.5; public ?int $n6 = null; }
class K7 extends Base { public float $f7 = 1.5; public ?int $n7 = null; }
class Str { public function __toString(): string { return "strobj"; } }
function w($o, $n, $v) { $o->$n = $v; }
function r($o, $n) { return $o->$n; }
function u($o, $n) { unset($o->$n); }
function t(callable $f): void {
    try { $f(); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
}
$plan = [
    'K0' => ['f0' => [2, "2.5", "zz", null, true], 'n0' => [5, "12", null, "abc", 2.5], 't0' => [7, null, [1]], 'b0' => [0, "a", null], 'us0' => ["7", 7.0, true, [1]], 'p0' => [4], 'q0' => ["z"]],
    'K1' => ['f1' => [2, "3"], 'n1' => [1, null], 't1' => ["x", 8, 1.5], 'un1' => [5, "6", "no"]],
    'K2' => ['f2' => [4], 'n2' => [3, "x"], 'f1' => [9], 'un1' => [7]],
    'K3' => ['f3' => [9.5, "1e2"], 'n3' => [null, 4]], 'K4' => ['f4' => [1], 'n4' => [2]], 'K5' => ['f5' => [1], 'n5' => [2]],
    'K6' => ['f6' => [1], 'n6' => [2]], 'K7' => ['f7' => [1], 'n7' => [2]],
];
foreach ($plan as $class => $props) {
    $o = new $class;
    echo "== $class\n";
    foreach (['i' => ["7", 8, 3.0, "x", null, [1], 1.5], 's' => [5, 1.5, true, null, new Str, [1]], 'u' => ["v", 3], 'prot' => [1], 'priv' => [2]] as $n => $vals) {
        foreach ($vals as $v) { t(function () use ($o, $n, $v) { w($o, $n, $v); echo "set $n: "; var_dump(r($o, $n)); }); }
    }
    foreach ($props as $n => $vals) {
        foreach ($vals as $v) { t(function () use ($o, $n, $v) { w($o, $n, $v); echo "set $n: "; var_dump(r($o, $n)); }); }
        t(function () use ($o, $n) { var_dump(r($o, $n)); });
        t(function () use ($o, $n) { u($o, $n); echo "unset $n\n"; });
        t(function () use ($o, $n) { var_dump(r($o, $n)); });
        t(function () use ($o, $n) { w($o, $n, 1); echo "reset $n: "; var_dump(r($o, $n)); });
    }
    foreach (['i', 's', 'u', 'prot', 'priv', 'fb'] as $n) {
        t(function () use ($o, $n) { var_dump(r($o, $n)); });
        t(function () use ($o, $n) { u($o, $n); echo "unset $n\n"; });
    }
}
