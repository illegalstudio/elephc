<?php
class P {}
function m($n) {
    return match ($n) { ($o = null), ($o = new P()) => 1, default => 0 };
}
$t = 0;
for ($i = 0; $i < 100; $i++) { $t += m($i % 2 ? null : 5); }
echo $t, "\n";
