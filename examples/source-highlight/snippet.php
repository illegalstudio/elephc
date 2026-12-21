#!/usr/bin/env php
<?php
/**
 * Greets everyone named on the command line.
 */
function greet(string $name): string
{
    return "Hello, {$name}!"; // one line each
}

foreach (array_slice($argv, 1) as $name) {
    echo greet($name), "\n";
}
