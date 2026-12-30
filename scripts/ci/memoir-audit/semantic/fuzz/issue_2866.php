<?php
function boom(): never { throw new Exception("boom"); }
function run(mixed $b, int $n): void {
    try { $x = ($b * $n) + boom(); } catch (Exception $e) { echo "caught\n"; }
}
run(2, 3);
