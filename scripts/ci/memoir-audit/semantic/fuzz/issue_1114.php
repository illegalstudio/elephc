<?php
class Plain {}

$total = 0;
for ($i = 0; $i < 200; $i++) {
    $r = new ReflectionClass(Plain::class);
    $total = $total + strlen($r->getName());
}
echo $total, "\n";
