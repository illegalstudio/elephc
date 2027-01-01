<?php
// Answers every request from the configuration the background worker shares.
use Elephc\Snapshot\SnapshotReaderInterface;
use Elephc\Web\SnapshotStore;

function render(SnapshotReaderInterface $snapshots): void
{
    $config = $snapshots->get('config');
    header('Content-Type: text/plain');
    echo 'answered by=', getmypid(), "\n";
    echo 'refreshed by=', $config['refreshed_by'], "\n";
    echo 'refreshes=', $config['refreshes'], "\n";
    echo 'beta=', $config['features']['beta'] ? 'on' : 'off', "\n";
}

render(new SnapshotStore());
