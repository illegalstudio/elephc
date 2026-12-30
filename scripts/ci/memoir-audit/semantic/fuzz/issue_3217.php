<?php
function line(Throwable $e): void {
    $previous = $e->getPrevious();
    if ($previous !== null) {
        echo $previous->getLine() > 0 ? "line" : "bad";
    }
}
$class = "stdClass";
$object = new $class();
line(new Exception("a", 0, new Error("b")));
