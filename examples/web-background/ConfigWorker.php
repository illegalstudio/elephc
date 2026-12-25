<?php
use Elephc\Snapshot\SnapshotPublisherInterface;
use Elephc\Worker\WorkerContextInterface;
use Elephc\Worker\WorkerInterface;

/** Refreshes shared settings while the server answers requests. */
final class ConfigWorker implements WorkerInterface
{
    public function __construct(private SnapshotPublisherInterface $snapshots) {}

    public function run(WorkerContextInterface $context): void
    {
        $refreshes = 0;
        do {
            $refreshes++;
            // A real worker would read a database, a file or a remote service here.
            $this->snapshots->publish('config', [
                'refreshes' => $refreshes,
                'refreshed_by' => getmypid(),
                'features' => ['search' => true, 'beta' => $refreshes % 2 === 0],
            ]);
            // The first complete configuration is shared: requests may start.
            $context->ready();
        } while ($context->wait(2.0));

        error_log('Configuration worker stopped after ' . $refreshes . ' refreshes');
    }
}
