<?php
// Exercise Magician's actual object, string and COW ownership rather than only eval entry overhead.
$n = (int)$argv[1];
$start = hrtime(true);
$sum = 0;
for ($i = 0; $i < $n; $i++) {
    $sum += eval('$o = new stdClass(); $o->s = str_repeat("x", 16); $a = ["a" => 1, "b" => $o, "c" => "xxx"]; $b = $a; $b["a"] = 7; return count($a) + count($b) + strlen($o->s);');
}
$elapsed = hrtime(true) - $start;
echo $elapsed, "\n", $sum, "\n";
