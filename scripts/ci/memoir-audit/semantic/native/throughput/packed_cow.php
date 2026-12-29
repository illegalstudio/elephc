<?php
// Measure packed cow inside the generated program; stdout carries nanoseconds and checksum.

$n=(int)$argv[1];
$start=hrtime(true);
$a=range(1,32); $sum=0; for($i=0;$i<$n;$i++){ $b=$a; $b[$i%32]=$i; $sum+=$b[0]; }
$elapsed=hrtime(true)-$start; echo $elapsed,"\n",$sum,"\n";
