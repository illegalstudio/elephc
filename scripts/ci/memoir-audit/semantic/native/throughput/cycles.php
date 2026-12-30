<?php
// Measure cycles inside the generated program; stdout carries nanoseconds and checksum.
class Node { public ?Node $next=null; }
$n=(int)$argv[1];
$start=hrtime(true);
gc_disable(); $sum=0; for($i=0;$i<$n;$i++){ for($j=0;$j<16;$j++){ $o=new Node(); $o->next=$o; } unset($o); $sum+=(gc_collect_cycles()>0 ? 1:0); }
$elapsed=hrtime(true)-$start; echo $elapsed,"\n",$sum,"\n";
