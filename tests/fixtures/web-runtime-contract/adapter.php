<?php
namespace Elephc\Web {

/** Registers the background workers of this server, from the opcache.preload file. */
final class BackgroundWorker
{
    private static array $workers = [];

    /** Starts $worker with the server, in its own process, under a name used in the logs. */
    public static function register(string $name, \Elephc\Worker\WorkerInterface $worker): void
    {
        \__elephc_web_check_runtime_name($name);
        $slot = \elephc_web_background_register($name, '__elephc_web_background_main');
        if ($slot === -1) {
            throw new \LogicException('Background workers are registered in the opcache.preload file, before the server starts');
        }
        if ($slot === -2) {
            throw new \LogicException("Background worker '" . $name . "' is already registered");
        }
        if ($slot === -4) {
            throw new \LogicException('Too many background workers');
        }
        if ($slot < 0) {
            throw new \RuntimeException('Cannot reserve the shared memory of the background workers');
        }
        self::$workers[$slot] = $worker;
    }

    /** Runs one registered worker in its own process. Reserved for the server. */
    public static function execute(int $slot): void
    {
        $worker = self::$workers[$slot] ?? null;
        if ($worker instanceof \Elephc\Worker\WorkerInterface) {
            $worker->run(new BackgroundWorkerContext());
        }
    }
}

/** The server's side of a running background worker. */
final class BackgroundWorkerContext implements \Elephc\Worker\WorkerContextInterface
{
    public function ready(): void
    {
        \elephc_web_background_ready();
    }

    public function isRunning(): bool
    {
        return \elephc_web_background_running() === 1;
    }

    public function wait(?float $seconds = null): bool
    {
        if ($seconds !== null && !($seconds >= 0.0)) {
            throw new \InvalidArgumentException('The delay must not be negative');
        }
        return \elephc_web_background_wait($seconds ?? -1.0) === 1;
    }
}

/** Snapshots shared by the master, the background workers and the HTTP workers. */
final class SnapshotStore implements \Elephc\Snapshot\SnapshotPublisherInterface, \Elephc\Snapshot\SnapshotReaderInterface
{
    /** Version of each decoded snapshot this process keeps. */
    private static array $versions = [];
    /** Decoded snapshots by name. */
    private static array $values = [];

    public function publish(string $name, array $values): void
    {
        \__elephc_web_check_runtime_name($name);
        $bytes = \serialize(\__elephc_web_snapshot_copy($values, 0));
        \__elephc_ptr_write_string(\elephc_web_snapshot_stage(\strlen($bytes)), $bytes);
        $result = \elephc_web_snapshot_publish($name);
        if ($result === -1) {
            throw new \LogicException('Snapshots need a background worker, or a first publication in the opcache.preload file');
        }
        if ($result === -2) {
            throw new \LogicException("Another process already publishes snapshot '" . $name . "'");
        }
        if ($result === -3) {
            throw new \LogicException('Too many snapshots');
        }
        if ($result === -4) {
            throw new \InvalidArgumentException("Snapshot '" . $name . "' is too large");
        }
        if ($result < 0) {
            throw new \RuntimeException("Cannot write snapshot '" . $name . "'");
        }
    }

    public function get(string $name): array
    {
        \__elephc_web_check_runtime_name($name);
        $version = \elephc_web_snapshot_version($name);
        if ($version > 0 && isset(self::$versions[$name]) && self::$versions[$name] === $version) {
            $cached = self::$values[$name];
            if (\is_array($cached)) {
                return $cached;
            }
        }
        $version = \elephc_web_snapshot_load($name);
        if ($version === 0) {
            throw new SnapshotNotFoundException("No process published snapshot '" . $name . "'");
        }
        if ($version < 0) {
            throw new \RuntimeException("Cannot read snapshot '" . $name . "'");
        }
        $bytes = \__elephc_ptr_read_string(\elephc_web_snapshot_ptr(), \elephc_web_snapshot_len());
        \elephc_web_snapshot_release();
        $values = \unserialize($bytes, ['allowed_classes' => false]);
        if (!\is_array($values)) {
            throw new \RuntimeException("Cannot decode snapshot '" . $name . "'");
        }
        self::$values[$name] = $values;
        self::$versions[$name] = $version;
        return $values;
    }
}

/** Thrown by SnapshotStore::get() for a name that has no published version. */
final class SnapshotNotFoundException extends \RuntimeException implements \Elephc\Snapshot\SnapshotNotFoundExceptionInterface
{
}

}

namespace {
    /** Entry point of a background worker process, called by the server after it forks. */
    function __elephc_web_background_main(int $slot): int
    {
        try {
            \Elephc\Web\BackgroundWorker::execute($slot);
        } catch (\Throwable $error) {
            error_log('elephc-web: background worker: ' . get_class($error) . ': ' . $error->getMessage()
                . ' at ' . $error->getFile() . ':' . $error->getLine());
            return 1;
        }
        return 0;
    }

    /** Refuses a worker or snapshot name the server cannot store. */
    function __elephc_web_check_runtime_name(string $name): void
    {
        if ($name === '' || strlen($name) > 128 || str_contains($name, "\0")) {
            throw new \InvalidArgumentException('A name must have 1 to 128 bytes and no NUL byte');
        }
    }

    /** Copies values without their references, refusing what another process cannot read. */
    function __elephc_web_snapshot_copy(array $values, int $depth): array
    {
        if ($depth > 128) {
            throw new \InvalidArgumentException('A snapshot must not nest more than 128 arrays');
        }
        $copy = [];
        foreach ($values as $key => $value) {
            if (is_array($value)) {
                $copy[$key] = __elephc_web_snapshot_copy($value, $depth + 1);
            } elseif ($value === null || is_scalar($value)) {
                $copy[$key] = $value;
            } else {
                throw new \InvalidArgumentException('A snapshot holds null, scalars and arrays only, '
                    . gettype($value) . ' given');
            }
        }
        return $copy;
    }
}
