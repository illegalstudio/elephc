<?php
class MemoirCycle {
    public ?MemoirCycle $next = null;
}
$values = [];
$start = hrtime(true);
for ($i = 0; $i < 1024; $i++) {
    $values[] = str_repeat("a", 768);
}
$full = memory_get_usage();
$holes = $argc > 1 ? (int)$argv[1] : 0;
for ($i = 0; $i < 1024; $i += 2) {
    $values[$holes == 1 ? intdiv($i, 2) : $i] = "";
}
if ($argc > 2) {
    $request = (int)$argv[2];
    $probe = str_repeat("z", $request);
    echo strlen($probe);
    exit(0);
}
$live = memory_get_usage();
$arena = memory_get_usage(true);
for ($i = 0; $i < 1024; $i += 2) {
    $values[$i] = str_repeat("b", 768);
}
$growth = memory_get_usage() - $full;
$elapsed = hrtime(true) - $start;
unset($values);
echo "churn_ns=", $elapsed, " arena_bytes=", $arena, " live_bytes=", $live,
     " refill_live_delta_bytes=", $growth, " peak_bytes=", memory_get_peak_usage(), "\n";
gc_disable();
for ($i = 0; $i < 32; $i++) {
    $node = new MemoirCycle();
    $node->next = $node;
    unset($node);
    $start = hrtime(true);
    $collected = gc_collect_cycles();
    $elapsed = hrtime(true) - $start;
    echo "gc_ns=", $elapsed, " collected=", $collected, "\n";
}
