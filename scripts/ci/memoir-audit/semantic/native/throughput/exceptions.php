<?php
// Measure exceptions inside the generated program; stdout carries nanoseconds and checksum.
function calc(int $n):int { if($n%7==0){throw new Exception("stop");} return $n; }
$n=(int)$argv[1];
$start=hrtime(true);
$sum=0; for($i=0;$i<$n;$i++){ try{$sum+=calc($i);} catch(Exception $e){$sum++;} }
$elapsed=hrtime(true)-$start; echo $elapsed,"\n",$sum,"\n";
