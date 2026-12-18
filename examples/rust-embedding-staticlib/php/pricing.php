<?php
// Compiled by build.rs into libpricing.a and called from Rust through its C ABI.

#[Export]
function price_with_tax(int $cents, int $rate_percent): int
{
    return intdiv($cents * (100 + $rate_percent) + 50, 100);
}
