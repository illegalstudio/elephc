<?php
for ($i = 0; $i < 5; $i++) {
    $a = [];
    $a["x"] = 1;
    $ref =& $a["x"];
    $ref = 5;
    unset($ref);
    echo $a["x"];
}
eval('echo "e";');
