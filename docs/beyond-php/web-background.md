---
title: "Background Workers and Snapshots"
description: "Run PHP work beside the HTTP workers of a --web server and share its results with every request."
sidebar:
  order: 9
---

A `--web` server can run PHP work that is not a request: refresh settings, warm a cache,
follow a queue. The server starts each background worker in its own process before it accepts
requests, restarts it when it ends, and stops it after the last request. A background worker
usually publishes its results as a snapshot: named values that every HTTP worker reads.

Both features work with every `--web-isolation` model and both `--web-lifecycle` values. They
only exist in `--web` binaries, which run on macOS and Linux; the iOS targets do not support
`--web`.

## Write a worker

A worker implements `Elephc\Worker\WorkerInterface`:

```php
use Elephc\Snapshot\SnapshotPublisherInterface;
use Elephc\Worker\WorkerContextInterface;
use Elephc\Worker\WorkerInterface;

final class ConfigWorker implements WorkerInterface
{
    public function __construct(private SnapshotPublisherInterface $snapshots) {}

    public function run(WorkerContextInterface $context): void
    {
        do {
            $this->snapshots->publish('config', ['beta' => true]);
            $context->ready();
        } while ($context->wait(2.0));
    }
}
```

The server provides the context:

| Method | Behavior |
|---|---|
| `ready(): void` | Lets the server accept requests. Later calls change nothing. |
| `isRunning(): bool` | `false` once the server asks the worker to stop. |
| `wait(?float $seconds = null): bool` | Sleeps until the delay or a stop request, then returns `isRunning()`. `null` waits for the stop request. |

Register workers in the [`opcache.preload`](web-application.md) file, which runs once in the
master process before it starts any other process:

```php
<?php
// preload.php
require_once __DIR__ . '/ConfigWorker.php';

Elephc\Web\BackgroundWorker::register(
    'config',
    new ConfigWorker(new Elephc\Web\SnapshotStore()),
);
```

```bash
elephc build --web --ini opcache.preload=$PWD/preload.php main.php
./main --listen 127.0.0.1:8080
```

`register()` throws a `LogicException` for a name already used, for more than 64 workers, and
when it is called after the server started, such as from a request.

See `examples/web-background/` for the complete program.

## Life of a worker

1. **Start.** The server opens its port only once every worker called `ready()`. If one is not
   ready within `--background-start-timeout` seconds, the server names it and exits with
   status 1.
2. **Restart.** When `run()` returns, throws, calls `exit()` or crashes without a stop request,
   the server logs it and starts the worker again. The delay begins at 100 ms, doubles after
   each failure up to 10 seconds, and begins again at 100 ms after a run longer than that.
   Requests continue meanwhile. The new process starts from the object passed to
   `register()`, without what the previous one changed.
3. **Stop.** On `SIGTERM` or `SIGINT`, HTTP workers finish first. Workers are then asked to stop:
   `isRunning()` becomes `false` and `wait()` returns at once. One still running after
   `--background-stop-timeout` seconds is killed. The delays add up: the HTTP workers get 3
   seconds with the request lifecycle and 25 with the application lifecycle.
   Give the process supervisor a stop delay longer than the sum.

If the master itself dies, `isRunning()` and `wait()` also report a stop request, so a worker
that checks them does not survive it.

| Runtime argument | Default | Description |
|---|---|---|
| `--background-start-timeout N` | `30` | Seconds for every worker to be ready. `0` means unlimited. |
| `--background-stop-timeout N` | `25` | Seconds a worker gets to stop before it is killed. `0` means unlimited. |

A blocking call such as a socket read or `sleep()` returns early when the stop request arrives,
but a loop that never calls `isRunning()` or `wait()` runs until it is killed. What a worker
prints goes to the server's standard output.

## Share values

`Elephc\Web\SnapshotStore` implements `Elephc\Snapshot\SnapshotPublisherInterface` and
`Elephc\Snapshot\SnapshotReaderInterface`:

```php
$config = (new Elephc\Web\SnapshotStore())->get('config');
```

- `publish(string $name, array $values): void` replaces the whole snapshot at once. A reader gets
  the previous version or the new one, never a mix. Publishing identical values changes nothing.
- `get(string $name): array` returns the last complete version. Changing the returned array does
  not change the snapshot. It throws a `SnapshotNotFoundExceptionInterface` when nobody published
  the name. Two calls may return two different versions: keep the array to work on one.
- Values are `null`, scalars and arrays, nested at most 128 deep. Anything else throws an
  `InvalidArgumentException`. References are replaced by their current value.
- **One writer per name.** The first process that publishes a name after the server started keeps
  it until it ends; another process gets a `LogicException`. The preload file can publish first
  values that a worker replaces later.
- A snapshot survives the worker that published it. All of them disappear with the server.
- A server holds up to 64 snapshots. Names have 1 to 128 bytes, and one encoded snapshot has at
  most 1 GiB. Memory for the current and the previous version of each stays reserved.
- The encoded copy a process holds while it publishes or decodes counts toward its
  `memory_limit`.

The store exists once the preload file registered a worker or published a snapshot. Without
either, `publish()` throws a `LogicException`.

### Cost of a read

Each process keeps the version it decoded and returns it until a newer one is published. With
`--web-lifecycle=application`, a process therefore decodes each version once. With the default
request lifecycle, PHP state is reset after each request, so the first `get()` of every request
decodes the snapshot again: keep snapshots small there, or choose the application lifecycle.

## Portable code

The interfaces of `Elephc\Worker` and `Elephc\Snapshot` are ordinary PHP without native calls.
Type your classes against them and create `SnapshotStore` in the entry and preload files only.
To run the same classes with the PHP interpreter, load
`tests/fixtures/web-runtime-contract/contract.php` and provide your own implementations, for example
in tests. An application may load its copy of that file under `--web` too: its interfaces are then
used instead of the built-in ones.
