<?php
// Places handed to a callable resolved only at run time whose callee takes them by value: the
// passing-mode query answers "by value", so every place reads exactly as an ordinary argument,
// whatever representation the typed local or property holds (the by-reference edge normalizes the
// local to hash storage before the mode splits the flow, and the read edge must agree).
final class Box { public $items = []; public $cell = null; public $n = 3;
    public function __construct() { $this->items = [[1, 'two', [3]]]; $this->cell = [[10, 'x']]; } }
function ordr(string $m, int $v): int { echo "[$m]"; return $v; }
function show(mixed $v): string { return json_encode($v); }
function ints(callable $f) { $a = [10, 20, 30]; $k = 1; echo $f($a[$k]), show($a), "\n"; }
function strs(callable $f) { $a = ['x', 'y']; $k = 1; echo $f($a[$k]), show($a), "\n"; }
function nested(callable $f) { $a = [[1], [2]]; $k = 1; echo $f($a[$k]), show($a), "\n"; }
function keyed(callable $f) { $a = [10, 20, 30]; echo $f($a[ordr('i', 1)], ordr('second', 0)), show($a), "\n"; }
function assoc(callable $f) { $m = ['a' => 1, 'b' => 2]; echo $f($m['b']), $f($m['zz'] ?? null), show($m), "\n"; }
function props(callable $f) {
    $box = new Box;
    for ($k = 0; $k < 2; $k++) {
        echo $f($box->items[0][$k]), $f($box->cell[0][$k]), $f($box->n), show($box->items), show($box->cell), $box->n, "\n";
    }
}
foreach ([static fn ($v, $w = 0) => 'val(' . show($v) . ')', 'json_encode', static function ($v, $w = 0) { return gettype($v); }] as $f) {
    ints($f); strs($f); nested($f); keyed($f); assoc($f); props($f);
}
