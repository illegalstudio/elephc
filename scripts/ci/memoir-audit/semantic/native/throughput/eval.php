<?php
// Measure literal eval lowering, including the compiler's AOT specialization.

$n=(int)$argv[1];
$start=hrtime(true);
$sum=0; for($i=0;$i<$n;$i++){ $sum+=eval("return 1 + 2;"); }
$elapsed=hrtime(true)-$start; echo $elapsed,"\n",$sum,"\n";
