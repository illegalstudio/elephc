<?php
// Compiled by the Rust example into a static library with a C header.

#[Export]
function scaled_sum(int $a, int $b): int
{
    return ($a + $b) * 2;
}
