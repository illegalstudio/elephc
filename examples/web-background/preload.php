<?php
// Runs once in the server's master process, before it starts any other process.
require_once __DIR__ . '/ConfigWorker.php';

use Elephc\Web\BackgroundWorker;
use Elephc\Web\SnapshotStore;

BackgroundWorker::register('config', new ConfigWorker(new SnapshotStore()));
