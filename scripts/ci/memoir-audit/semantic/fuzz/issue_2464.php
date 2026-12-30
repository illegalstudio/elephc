<?php
class C { public int $n = 4; }
function f(int &$a): void { $a = 9; }
for ($i = 0; $i < 2; $i++) {
    $o = new C;
    f($o->n);
    echo $o->n, "\n";
}
