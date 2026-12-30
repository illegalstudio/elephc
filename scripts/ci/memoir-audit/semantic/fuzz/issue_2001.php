<?php
for ($i = 0; $i < 5; $i++) {
    $h = [];
    $h["a"] = 1;
    $h["b"] = "s";
    $n = array_unshift($h, 9);
}
echo $n, ":", implode(",", $h);
eval('echo "|e";');
