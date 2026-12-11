<?php

// register_shutdown_function() queues a callback, with arguments, to run when
// the script ends: after the last statement, on exit(), after an uncaught
// exception or a fatal error. The queue runs in registration order, before
// destructors and before open output buffers are flushed, so its output still
// passes through them.

class RequestLog
{
    /** @var string[] */
    private array $lines = [];

    public function __construct(private string $name)
    {
        // A private method works: the callback is resolved where it is registered.
        register_shutdown_function([$this, 'flush'], "at shutdown");
    }

    public function add(string $line): void
    {
        $this->lines[] = $line;
    }

    private function flush(string $when): void
    {
        echo "{$this->name}: flushing " . count($this->lines) . " line(s) {$when}\n";
        foreach ($this->lines as $line) {
            echo "  - {$line}\n";
        }
    }

    public function __destruct()
    {
        echo "{$this->name}: destroyed after the shutdown functions\n";
    }
}

function report(string $label, int ...$codes): void
{
    echo "{$label}: " . implode(", ", $codes) . "\n";
    // A callback registered while the queue runs joins the same pass.
    register_shutdown_function(fn() => print("last: registered during shutdown\n"));
}

$log = new RequestLog("log");
$log->add("user signed in");
$log->add("cart updated");

register_shutdown_function('report', 'codes', 200, 302);

$timer = microtime(true);
register_shutdown_function(function () use ($timer) {
    $elapsed = microtime(true) - $timer;
    echo "timer: script ran for " . ($elapsed >= 0 ? "a moment" : "?") . "\n";
});

// The last error is still readable while the queue runs, which is how a
// shutdown function reports a warning the script ended on.
register_shutdown_function(function () {
    $error = error_get_last();
    echo "last error: " . ($error === null ? "none" : $error["message"]) . "\n";
});

echo "script body done\n";
exit(0);
