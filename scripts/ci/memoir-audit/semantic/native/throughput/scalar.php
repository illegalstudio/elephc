<?php
// Measure scalar inside the generated program; stdout carries nanoseconds and checksum.

$n=(int)$argv[1];
$start=hrtime(true);
$sum=0; for($i=0;$i<$n;$i++){ $v=($i%97)*3; $sum+=$v; }
$elapsed=hrtime(true)-$start; echo $elapsed,"\n",$sum,"\n";
