<?php
// Measure strings inside the generated program; stdout carries nanoseconds and checksum.

$n=(int)$argv[1];
$start=hrtime(true);
$sum=0; for($i=0;$i<$n;$i++){ $s=substr(str_repeat("ab",($i%8)+4),1,6); $sum+=strlen($s); }
$elapsed=hrtime(true)-$start; echo $elapsed,"\n",$sum,"\n";
