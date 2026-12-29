<?php
// Measure reflection inside the generated program; stdout carries nanoseconds and checksum.
class Thing { public int $n=1; }
$n=(int)$argv[1];
$start=hrtime(true);
$sum=0; for($i=0;$i<$n;$i++){ $r=new ReflectionClass("Thing"); $sum+=strlen($r->getName()); }
$elapsed=hrtime(true)-$start; echo $elapsed,"\n",$sum,"\n";
