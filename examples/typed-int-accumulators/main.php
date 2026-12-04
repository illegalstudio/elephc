<?php

// A declared `array<int>` keeps raw integer storage when a loop appends integer arithmetic.
//
// PHP promotes `+`, `-`, `*` and `++` to float when they overflow, so the compiler cannot type
// `$offset` below as `int`. Appended to an inferred array it would be boxed; the declared
// `array<int>` stores it as an int (an overflowed float would throw a TypeError instead), so
// the accumulator needs no cast and the declared return and property accept the array.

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

$index = new LineIndex();
$index->index(['<?php', 'echo 1;', '']);
echo $index->describe(), "\n";                  // 0,6,14,15
echo implode(',', triangular(5)), "\n";        // 1,3,6,10,15
echo implode(',', mirrored([1, 20])), "\n";    // 2,-2,40,-40
