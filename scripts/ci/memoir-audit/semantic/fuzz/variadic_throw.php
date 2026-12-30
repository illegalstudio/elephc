<?php
class VariadicOwner {
    public function __destruct() { echo "drop|"; }
}
function failVariadic(): VariadicOwner { throw new Exception("stop"); }
function keepVariadic(VariadicOwner ...$values): void { echo "unexpected"; }
try { keepVariadic(new VariadicOwner(), failVariadic()); }
catch (Exception $e) { echo "caught"; }
