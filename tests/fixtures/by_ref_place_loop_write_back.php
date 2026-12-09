<?php
// A run-time callable handed a place argument inside an integer loop: by value it reads, by
// reference it writes back through the element, in the same loop (php -n decides the output).
function run(callable $f, array $a, int $n) {
    $s = 0;
    for ($i = 0; $i < $n; $i++) { $s += $f($a[$i]); }
    echo $s, ' ', json_encode($a), ' ', $i, "\n";
    return $s;
}
run(function ($v) { return $v + 1; }, [1, 2, 3], 3);
run(function (&$v) { $v = $v * 10; return $v; }, [1, 2, 3], 3);
function mixedModes(array $callables, array $a) {
    $s = 0;
    for ($i = 0; $i < 3; $i++) { $s += $callables[$i % 2]($a[$i]); }
    echo $s, ' ', json_encode($a), ' ', $i, "\n";
}
mixedModes([fn ($v) => $v, function (&$v) { $v += 100; return $v; }], [1, 2, 3]);
function overflow(callable $f, array $a) {
    $s = PHP_INT_MAX - 2;
    for ($i = 0; $i < 3; $i++) { $s += $f($a[$i]); }
    var_dump($s, $a);
}
overflow(function (&$v) { $v++; return 1; }, [1, 2, 3]);

// A nullsafe chain unsets its result slot right after loading it: the accumulator update reading it
// must still add the value (an accumulator whose load is separated from the add by branches).
final class Svc { public int $base = 5; public function run(int $x, int &$out = 1): int { $out = $x; return $this->base + $x; } }
function nullsafeSum(?Svc $hit, ?Svc $miss) {
    $total = 0;
    for ($i = 0; $i < 20; $i++) { $total += $hit?->run($i); }
    echo $total, ",", ($miss?->run(1) === null ? "null" : "?"), "\n";
}
nullsafeSum(new Svc(), null);
