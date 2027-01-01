<?php

// declare(ticks=N) makes the statements after it "tickable": every N
// statements, PHP calls the functions registered with
// register_tick_function(). A classic use is a lightweight profiler or a
// watchdog that samples the program without changing the code it watches.

final class StatementCounter
{
    private int $ticks = 0;

    public function __construct(private string $label)
    {
    }

    public function tick(string $unit): void
    {
        $this->ticks++;
        echo "  [{$this->label}] tick {$this->ticks} ({$unit})\n";
    }

    public function total(): int
    {
        return $this->ticks;
    }
}

function work(int $n): int
{
    $sum = 0;
    for ($i = 1; $i <= $n; $i++) {
        $sum += $i;
    }
    return $sum;
}

$counter = new StatementCounter("profiler");
register_tick_function([$counter, 'tick'], "statement");

echo "ticks off: no tick function runs\n";
$quiet = work(3);

// The block form turns ticks on for its body only. The statements inside
// work() do not tick: ticks follow where code is written, not where it runs.
declare(ticks=1) {
    echo "ticks on for one block\n";
    $total = work(3);
    echo "work(3) = {$total}\n";
}

echo "ticks off again\n";

// With ticks=2, the functions run every second statement.
declare(ticks=2) {
    $a = 1;
    $b = 2;
    $c = 3;
    $d = 4;
}

unregister_tick_function([$counter, 'tick']);
echo "the profiler counted {$counter->total()} ticks\n";
