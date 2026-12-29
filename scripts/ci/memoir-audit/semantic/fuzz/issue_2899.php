<?php
function wrap(mixed $x): array {
    if (is_array($x)) { throw new TypeError("refused"); }
    return ["v" => "value " . $x];
}
try { array_map("wrap", ["a", [1]]); } catch (TypeError $e) { echo $e->getMessage(), "\n"; }
