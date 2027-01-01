<?php
// Mathematical functions showcase

echo "=== Trigonometry ===\n";
echo "sin(π/6) = " . round(sin(M_PI / 6), 4) . "\n";
echo "cos(π/3) = " . round(cos(M_PI / 3), 4) . "\n";
echo "tan(π/4) = " . round(tan(M_PI_4), 4) . "\n";

echo "\n=== Inverse Trig ===\n";
echo "asin(0.5) = " . round(asin(0.5), 4) . " rad (" . round(rad2deg(asin(0.5)), 1) . "°)\n";
echo "atan2(1, 1) = " . round(rad2deg(atan2(1.0, 1.0)), 1) . "°\n";

echo "\n=== Logarithms ===\n";
echo "ln(e) = " . log(M_E) . "\n";
echo "log2(256) = " . log2(256.0) . "\n";
echo "log10(10000) = " . log10(10000.0) . "\n";

echo "\n=== Distance ===\n";
$dist = hypot(3.0, 4.0);
echo "distance(0,0 → 3,4) = " . $dist . "\n";

echo "\n=== Inverse hyperbolic and small-argument functions ===\n";
echo "asinh(1) = " . asinh(1) . "\n";
echo "acosh(2) = " . acosh(2) . "\n";
echo "atanh(0.5) = " . atanh(0.5) . "\n";
// expm1() and log1p() keep the digits that exp($x) - 1 and log(1 + $x) lose near zero
echo "exp(1e-10) - 1 = " . (exp(1e-10) - 1) . "\n";
echo "expm1(1e-10)   = " . expm1(1e-10) . "\n";
echo "log1p(1e-10)   = " . log1p(1e-10) . "\n";
// fpow() follows IEEE 754: no error for a zero base and a negative exponent
echo "fpow(2, 10) = " . fpow(2, 10) . "\n";
echo "fpow(0, -1) = " . fpow(0, -1) . "\n";

echo "\n=== Base conversion ===\n";
echo "base_convert('ff', 16, 10) = " . base_convert("ff", 16, 10) . "\n";
echo "base_convert('255', 10, 2) = " . base_convert("255", 10, 2) . "\n";
echo "base_convert('zz', 36, 10) = " . base_convert("zz", 36, 10) . "\n";
// A base outside 2-36 is a catchable \ValueError
try {
    base_convert("ff", 16, 64);
} catch (\ValueError $e) {
    echo "caught: " . $e->getMessage() . "\n";
}

echo "\n=== Values typed at run time ===\n";
function describe(mixed $value): string {
    return is_array($value) ? min($value) . ".." . max($value) : (string) abs($value);
}
$scores = [12, 7.5, 31];
echo "describe([12, 7.5, 31]) = " . describe($scores) . "\n";
echo "describe(\"-4.5\") = " . describe("-4.5") . "\n";
echo "max(20, ...scores) = " . max(20, ...$scores) . "\n";
echo "range(0, 1, 0.25) = " . implode(" ", range(0, 1, 0.25)) . "\n";

echo "\n=== Randomness ===\n";
echo "rand(1, 10) = " . rand(1, 10) . "\n";
echo "mt_rand(100, 105) = " . mt_rand(100, 105) . "\n";
echo "random_int(20, 25) = " . random_int(20, 25) . "\n";

echo "\n=== Constants ===\n";
echo "π = " . M_PI . "\n";
echo "e = " . M_E . "\n";
echo "√2 = " . M_SQRT2 . "\n";
echo "√3 = " . M_SQRT3 . "\n";
echo "ln 2 = " . M_LN2 . "\n";
echo "1/π = " . M_1_PI . "\n";
echo "γ = " . M_EULER . "\n";
