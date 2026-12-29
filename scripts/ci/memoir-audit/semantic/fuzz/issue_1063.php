<?php
class Box { private int $v = 42; }
$f = eval('return function () { return $this->v; };');
for ($i = 0; $i < 50; $i++) {
    $g = Closure::bind($f, new Box(), Box::class);
    $g();
}
echo "done\n";
