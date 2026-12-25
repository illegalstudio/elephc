<?php
namespace Elephc\Worker {

/** Implemented by the application: work that lives as long as the server. */
interface WorkerInterface
{
    /** Runs one life of the worker. The runtime restarts it if it ends without a stop request. */
    public function run(WorkerContextInterface $context): void;
}

/** Provided by the runtime to a running worker. */
interface WorkerContextInterface
{
    /** Lets the server accept requests. Later calls change nothing. */
    public function ready(): void;

    /** False once the runtime asks the worker to stop. */
    public function isRunning(): bool;

    /** Sleeps until the delay or a stop request, then returns isRunning(). Null means no delay. */
    public function wait(?float $seconds = null): bool;
}
}

namespace Elephc\Snapshot {

/** Replaces named values that every process of the server reads. */
interface SnapshotPublisherInterface
{
    /**
     * Replaces the whole snapshot at once. Changes nothing if the values are identical.
     *
     * @param array $values null, scalars and arrays only
     *
     * @throws \InvalidArgumentException if a value cannot be shared
     */
    public function publish(string $name, array $values): void;
}

/** Reads the values another process published. */
interface SnapshotReaderInterface
{
    /**
     * Returns the last complete version. Changing the returned array does not change it.
     *
     * @throws SnapshotNotFoundExceptionInterface if nobody published this name
     */
    public function get(string $name): array;
}

/** Reported for a name that has no published version. */
interface SnapshotNotFoundExceptionInterface extends \Throwable
{
}
}
