<?php
// Keep source unknown during compilation so this measures entry into Magician.
$n = (int)$argv[1];
$code = $argc > 0 ? 'return 1 + 2;' : '';
$start = hrtime(true);
$sum = 0;
for ($i = 0; $i < $n; $i++) {
    $sum += eval($code);
}
$elapsed = hrtime(true) - $start;
echo $elapsed, "\n", $sum, "\n";
