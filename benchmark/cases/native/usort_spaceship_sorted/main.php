<?php
$nums = range(1, 64);
$cmp = function ($left, $right) { return $left <=> $right; };
$n = 0;
for ($i = 0; $i < 1999 + $argc; $i++) {
    $values = $nums;
    usort($values, $cmp);
    $n += $values[0] + $values[63];
}
echo $n, "\n";
