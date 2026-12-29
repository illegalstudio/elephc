<?php
$a=[1,2]; $b=$a; $c=$b;
$b[1]+=12;
$tmp=$b; $b=$a; $a=$tmp; unset($tmp);
echo $a[0], ',', $a[1], '|';
$a[0]=$c[0];
$tmp=$a; $a=$b; $b=$tmp; unset($tmp);
unset($a,$b,$c);
