<?php
// Measure objects inside the generated program; stdout carries nanoseconds and checksum.
class Box { public function __construct(public string $s,public int $n){} } function makeBox(int $n): Box { return new Box(str_repeat("x",8+($n%8)),$n); }
$n=(int)$argv[1];
$start=hrtime(true);
$sum=0; for($i=0;$i<$n;$i++){ $b=makeBox($i); $sum+=strlen($b->s); }
$elapsed=hrtime(true)-$start; echo $elapsed,"\n",$sum,"\n";
