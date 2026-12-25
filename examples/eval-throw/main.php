<?php

eval('class DynamicRequestException extends Exception {}');

$failure = new DynamicRequestException("closed");
try {
    throw $failure;
} catch (Exception $error) {
    echo "statement: " . $error->getMessage() . "\n";
}

try {
    $result = true ? throw new DynamicRequestException("missing field") : "ok";
    echo $result . "\n";
} catch (Exception $error) {
    echo "expression: " . $error->getMessage() . "\n";
}

// Errors the engine raises inside eval() are Throwables too, so untrusted or generated code can
// fail without ending the program.
$snippets = [
    "divide" => 'return intdiv(10, 0);',
    "type" => 'function half(int $n) { return $n / 2; } return half("ten");',
    "builtin" => 'return str_repeat([], 3);',
    "fine" => 'return 10 % 4;',
];
foreach ($snippets as $name => $code) {
    try {
        echo $name . ": " . eval($code) . "\n";
    } catch (Error $error) {
        echo $name . ": " . get_class($error) . "\n";
    }
}
