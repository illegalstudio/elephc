<?php
// Measure references inside the generated program; stdout carries nanoseconds and checksum.
function bump(mixed &$v):void { $v=$v+1; }
$n=(int)$argv[1];
$start=hrtime(true);
$v=1; for($i=0;$i<$n;$i++){ bump($v); }
$elapsed=hrtime(true)-$start; echo $elapsed,"\n",$v,"\n";
