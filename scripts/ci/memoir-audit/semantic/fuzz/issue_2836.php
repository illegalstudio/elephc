<?php
class PrefixOwner {
    public function __destruct() { echo "drop|"; }
}
function failItem() { throw new Exception("stop"); }
try { $a = [new PrefixOwner(), failItem()]; }
catch (Exception $e) { echo "caught"; }
