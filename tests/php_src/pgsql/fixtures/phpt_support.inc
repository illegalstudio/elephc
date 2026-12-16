<?php
// The pinned PHPTs compare numeric PostgreSQL versions against thresholds from 8.3 to 9.2.
function pgsql_test_compare_versions(string $left, string $right, string $operator = ''): mixed {
    $a = explode('.', $left);
    $b = explode('.', $right);
    $comparison = 0;
    $parts = max(count($a), count($b));
    for ($i = 0; $i < $parts; $i++) {
        $n = (int) ($a[$i] ?? 0);
        $m = (int) ($b[$i] ?? 0);
        if ($n < $m) {
            $comparison = -1;
            break;
        }
        if ($n > $m) {
            $comparison = 1;
            break;
        }
    }
    if ($operator === '<') {
        return $comparison < 0;
    }
    if ($operator === '>=') {
        return $comparison >= 0;
    }
    return $comparison;
}

// Both asynchronous PHPTs assert that the new connection reached CONNECTION_OK.
function pgsql_test_assert(bool $condition): void {
    if (!$condition) {
        throw new RuntimeException("PostgreSQL connection status assertion failed");
    }
}
