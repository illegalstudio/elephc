<?php
// Measure hash cow inside the generated program; stdout carries nanoseconds and checksum.

$n=(int)$argv[1];
$start=hrtime(true);
$a=["a"=>1,"b"=>2,"c"=>"xxx"]; $sum=0; for($i=0;$i<$n;$i++){ $b=$a; $b["a"]=$i; $sum+=count($b); }
$elapsed=hrtime(true)-$start; echo $elapsed,"\n",$sum,"\n";
