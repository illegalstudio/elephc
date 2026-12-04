<?php

// A declared `array<int>` keeps raw integer storage when a loop appends integer arithmetic.
//
// PHP promotes `+`, `-`, `*` and `++` to float when they overflow, so the compiler cannot type
// `$offset` below as `int`. Appended to an inferred array it would be boxed; the declared
// `array<int>` stores it as an int (an overflowed float would throw a TypeError instead), so
// the accumulator needs no cast and the declared return and property accept the array.
// A declared `int`, `float`, `string` or `bool` local binds every store like a parameter of
// that type: it converts what a parameter converts, and an `int` overflow past the int range
// throws instead of turning the local into a float.

final class LineIndex
{
    private array<int> $starts = [0];

    /** Records the byte offset where each line starts. */
    public function index(array<string> $lines): void
    {
        array<int> $starts = [0];
        $offset = 0;
        foreach ($lines as $line) {
            $offset += strlen($line) + 1;
            $starts[] = $offset;
        }
        $this->starts = $starts;
    }

    /** Prints the recorded line starts. */
    public function describe(): string
    {
        return implode(',', $this->starts);
    }
}

/** Returns the first `$count` triangular numbers. */
function triangular(int $count): array<int>
{
    array<int> $numbers = [];
    $sum = 0;
    for ($i = 1; $i <= $count; $i++) {
        $sum += $i;
        $numbers[] = $sum;
    }
    return $numbers;
}

/** Returns each value doubled and negated. */
function mirrored(array<int> $values): array<int>
{
    array<int> $out = [];
    foreach ($values as $value) {
        $doubled = $value * 2;
        $out[] = $doubled;
        $out[] = -$doubled;
    }
    return $out;
}

/** Sums the values into a declared `int` local, which refuses an overflowed float. */
function total(array<int> $values): string
{
    int $sum = 0;
    try {
        foreach ($values as $value) {
            $sum += $value;
        }
    } catch (TypeError $e) {
        return $e->getMessage() . " (kept $sum)";
    }
    return "total $sum";
}

/** Reads settings from `mixed` values into declared scalars, which convert like parameters. */
function settings(array<string, mixed> $raw): string
{
    int $port = $raw['port'];       // "8080" converts to 8080
    float $ratio = $raw['ratio'];   // 1 converts to 1.0
    bool $debug = $raw['debug'];    // "0" converts to false
    try {
        int $workers = $raw['workers'];
    } catch (TypeError $e) {        // "four" is not numeric
        return $port + 1 . ' ' . $ratio / 2 . ' ' . var_export($debug, true) . ': ' . $e->getMessage();
    }
    return "workers $workers";
}

$index = new LineIndex();
$index->index(['<?php', 'echo 1;', '']);
echo $index->describe(), "\n";                  // 0,6,14,15
echo implode(',', triangular(5)), "\n";        // 1,3,6,10,15
echo implode(',', mirrored([1, 20])), "\n";    // 2,-2,40,-40
echo total([1, 2, 3]), "\n";                   // total 6
echo total([1, PHP_INT_MAX]), "\n";            // Typed local $sum expects int (kept 1)
echo settings(['port' => '8080', 'ratio' => 1, 'debug' => '0', 'workers' => 'four']), "\n";
// 8081 0.5 false: Typed local $workers expects int
