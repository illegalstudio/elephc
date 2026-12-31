---
title: "PCNTL"
description: "Forking, waiting, process replacement, signals, sessions, daemonization, affinity, namespaces, and target-specific controls."
sidebar:
  order: 23
---

elephc implements the maintained PCNTL process-control surface, including PHP
8.5's `pcntl_waitid()` resource-usage output, on macOS AArch64, Linux AArch64,
and Linux x86_64. PCNTL calls are backed by the optional
`elephc-pcntl` bridge and produce standalone binaries; the target machine does
not need PHP or the PHP PCNTL extension.

Using a PCNTL function auto-links the bridge. Use `--with-pcntl` when calls are
only discoverable at runtime, for example through opaque dynamic `eval()`:

```bash
elephc build --with-pcntl worker.php
```

`extension_loaded('pcntl')` and `extension_loaded('posix')` report `true`
whenever the shared bridge is linked.

PCNTL is intentionally unavailable for both `ios-arm64` and `ios-sim-arm64`, and
for `--emit cdylib` or `--emit staticlib`. A hosted library shares its embedding
process, so forking, replacing the process image, or changing process-wide
signal state would escape the recoverable export boundary and affect the host
application.

## Fork, wait, and exec

`pcntl_fork()` returns the child PID to the parent and `0` to the child. The
child inherits normal PHP state through the operating system's copy-on-write
fork semantics, but it receives a private pending-signal queue: signals sent to
the child cannot be dispatched by the parent, and vice versa.

```php
$pid = pcntl_fork();

if ($pid === -1) {
    echo pcntl_strerror(pcntl_get_last_error());
    exit(1);
}

if ($pid === 0) {
    echo "child\n";
    exit(23);
}

$waited = pcntl_waitpid($pid, $status, 0, $usage);
if ($waited === $pid && pcntl_wifexited($status)) {
    echo pcntl_wexitstatus($status); // 23
}
```

`pcntl_wait()` and `pcntl_waitpid()` populate `$resource_usage` with PHP's 17
`getrusage` fields only when a child PID greater than zero is returned. A failed
wait preserves the caller's prior `$status` and replaces `$resource_usage` with
an empty array. A `WNOHANG` result of `0` also leaves usage empty.

`pcntl_waitid()` writes the target-supported siginfo fields on success. Its PHP
8.5 fifth `&$resource_usage` argument is populated with the same 17 fields on
Linux, including a successful `WNOHANG` result. A Linux syscall failure writes
an empty usage array while preserving the prior siginfo output. macOS accepts
the portable signature but leaves the usage variable untouched, matching
php-src's non-Linux path where neither the raw Linux syscall nor `wait6()` is
available. The usual status helpers are available: `pcntl_wifexited`,
`pcntl_wexitstatus`, `pcntl_wifsignaled`, `pcntl_wtermsig`, `pcntl_wifstopped`,
`pcntl_wstopsig`, and `pcntl_wifcontinued` where the host libc supports it.

`pcntl_exec()` replaces the current process and never returns on success. Its
argument and environment arrays are copied into native `argv`/`envp` storage;
scalar values are converted to strings with PHP's normal weak coercion rules,
and objects use `__toString()` or raise PHP's catchable object-conversion `Error`;
an omitted environment inherits the current process environment, while an
explicit empty array clears it. Embedded null bytes raise PHP's position-specific
`ValueError` before entering the OS. Other OS failures emit PHP's warning,
return `false`, and remain available through `pcntl_get_last_error()` /
`pcntl_errno()`.

## Process groups, sessions, and daemonization

`posix_setpgid($process_id, $process_group_id)` moves a process into a process
group and returns a boolean result. `posix_setsid()` creates a new session for
the calling process and returns its session identifier, or `-1` after an OS
failure. Both operations record the native errno for `posix_get_last_error()`.

## POSIX signals, terminals, and errors

The ext/posix helpers below are served by the same bridge, on the same targets:

- `posix_kill(int $process_id, int $signal): bool` sends a signal through
  `kill(2)`. Signal `0` probes whether a process exists. A process id outside the
  C `pid_t` range raises PHP 8.5's `ValueError`; the signal is truncated to a C
  `int`, as PHP does.
- `posix_isatty(int|resource $file_descriptor): bool` reports whether a
  descriptor or a stream resource is a terminal. A descriptor outside
  `0..2147483647` emits PHP's warning and returns `false`; a closed stream throws
  PHP's `TypeError`.
- `posix_geteuid(): int` and `posix_getpgrp(): int` return the effective user
  id and the process group id of the calling process.
- `posix_getpid(): int` returns the process id of the calling process. The id
  is read on every call, so a `pcntl_fork()` child reports its own pid.
- `posix_getppid(): int` returns the parent process id.
- `posix_getpgid(int $process_id): int|false` and
  `posix_getsid(int $process_id): int|false` return the group and session ids.
  Pass zero to query the current process. An OS failure records POSIX errno
  and returns `false`. A session lookup with a PID outside `0..2147483647`
  throws `ValueError`.
- `posix_get_last_error(): int` (alias `posix_errno()`) returns the errno of the
  most recent failing `posix_*` call, and `posix_strerror(int $error_code):
  string` returns its system message.

As in PHP, ext/posix keeps its own last error: a failing `posix_*` call never
changes `pcntl_get_last_error()`, a failing `pcntl_*` call never changes
`posix_get_last_error()`, and a later successful call clears neither.

```php
<?php
echo posix_isatty(STDOUT) ? "terminal\n" : "redirected\n";
if (!posix_kill(2147483647, 0)) {
    echo posix_strerror(posix_get_last_error()), "\n"; // No such process
}
echo posix_getpid(), "\n";
```

Elephc also provides `pcntl_daemon(bool $no_chdir = false, bool $no_close =
false): bool` as a convenience wrapper over the host's `daemon(3)`. This is an
Elephc extension rather than a PHP 8.4 PCNTL function, so `--strict-php` hides
it. The surviving daemon process receives private pending-signal queues just as
a child created by `pcntl_fork()` does.

## Signal handlers and dispatch

A compiled executable starts with `SIGPIPE` ignored, like the PHP CLI (see
[Broken pipes](system-and-io.md#broken-pipes)); `pcntl_signal(SIGPIPE, SIG_DFL)`
restores the default.

Register `SIG_DFL`, `SIG_IGN`, or any supported PHP callable with
`pcntl_signal()`. The default `$restart_syscalls` value follows PHP: it is
`false` for `SIGALRM` and `true` for other signals when the third argument is
omitted.

```php
$seen = [];

pcntl_signal(SIGUSR1, function (int $signal, array $info) use (&$seen): void {
    $seen[] = [$signal, $info['signo']];
});

pcntl_signal_dispatch();
```

The native OS handler only enqueues a stable record. PHP callables run later at
`pcntl_signal_dispatch()`, at an async safe point after
`pcntl_async_signals(true)`, or at a tick of
[`declare(ticks=N)`](./control-structures.md#ticks) code, before the tick
functions. Dispatch has these PHP-compatible guarantees:

- it is non-reentrant;
- it processes one snapshot, so signals arriving during a handler wait for the
  next dispatch;
- signals stay masked while the snapshot is processed;
- an exception stops the current snapshot, discards its remaining records,
  restores the signal mask and dispatch state, then propagates normally;
- starting, resuming, throwing into, or suspending a Fiber from a handler throws
  `FiberError` because switching execution contexts during dispatch is unsafe.

`pcntl_signal_get_handler()` returns the registered callable in its original PHP
shape: named handlers remain strings, method handlers remain arrays, and closures
remain `Closure` objects. `SIG_DFL`, `SIG_IGN`, and never-configured signals return
their integer dispositions. A later eval context may fetch and invoke an eval
handler, or wrap it with `Closure::fromCallable()`, while the owning context
remains pinned. That foreign descriptor cannot cross from eval into compiled
storage: direct results and nested array/object/global values that contain it are
refused. An invalid signal number throws `ValueError`. If the OS rejects a valid
registration, including attempts to handle `SIGKILL` or `SIGSTOP`,
`pcntl_signal()` raises PHP's unsuppressible fatal error and terminates the
process.

An eval context detached by a registered handler can therefore remain alive for
the rest of the process. It is reclaimed only after its last handler is
replaced by another callable, `SIG_DFL`, or `SIG_IGN`; it is never freed while a
native signal trampoline still names it. A foreign eval handler may be fetched,
wrapped, and invoked inside a later eval context. Returning or assigning that
context-local descriptor across the eval-to-AOT boundary is refused before the
owner can be freed, including when an array, object, or `$GLOBALS` entry hides
the descriptor.

Signal masks use `pcntl_sigprocmask()`. Linux additionally provides
`pcntl_sigwaitinfo()` and `pcntl_sigtimedwait()` for synchronous signal receipt.
Invalid dynamic mask modes, empty signal sets, out-of-range signals, and invalid
timed-wait durations raise the same `ValueError` cases as PHP; they are not
collapsed into a silent `false` result.
Signal-set array keys are ignored for literals and variables alike. Numeric
strings are coerced to integers before validation: leading-numeric strings emit
PHP's warning, and float strings that lose precision emit PHP's deprecation.

## Target-specific surface

| Target | Additional functions |
|---|---|
| Linux AArch64 / x86_64 | `pcntl_getcpu`, `pcntl_getcpuaffinity`, `pcntl_setcpuaffinity`, `pcntl_setns`, `pcntl_sigwaitinfo`, `pcntl_sigtimedwait`, `pcntl_unshare` |
| macOS AArch64 | `pcntl_getqos_class`, `pcntl_setqos_class`, and `Pcntl\QosClass` |

Function availability and PCNTL constants are selected from the compilation
target, not from the machine running the compiler. Linux-only functions are
undefined in macOS output, and the macOS QoS API is undefined in Linux output.
`function_exists()`, `PHP_OS`, and `PHP_OS_FAMILY` target guards are folded
before availability checks, so one portable source can isolate those calls;
`PHP_OS_FAMILY` exposes the same target family inside `eval()`. A source may
also declare a fallback function with a target-unavailable builtin name inside
the negative `function_exists()` branch. Guards accept string literals, string
constants, and variables with a statically known string value, including string
concatenations. For example:

```php
$name = 'pcntl_getcpu';
if (!function_exists($name)) {
    function pcntl_getcpu(): int { return -1; }
}
echo pcntl_getcpu();
```

The compiler resolves the guard before type checking and does not reuse a
variable's old value across writes or reference aliases. Builtins available on
the selected target remain protected from redeclaration.
Linux namespace and CPU-affinity argument failures are classified separately
from OS permission/resource failures: invalid values raise `ValueError`, while
operating-system failures emit a suppressible PHP warning and return `false`.
Invalid priority selector modes likewise raise target-specific `ValueError`s on
all supported targets.
The Linux target triples are GNU/glibc targets, so `SIGRTMIN` and `SIGRTMAX`
follow glibc. musl is not part of the supported target matrix.
`pcntl_rfork()` and `pcntl_forkx()` belong to operating systems outside
elephc's supported target matrix and are intentionally absent.

## Eval and current limits

Dynamic `eval()` uses the same native bridge, errno state, process signal
dispositions, dispatch masking, wait outputs, and direct-call warning behavior
as AOT code. Generic `call_user_func()` by-reference degradation is tracked
separately in [issue #820](https://github.com/illegalstudio/elephc/issues/820).
Callable descriptors remain owned by the backend that registered them:
Magician retains eval handlers in a process-global registry that keeps their
owning eval context alive across generated function-frame teardown, while
compiled handlers remain in AOT runtime storage. Pending records are routed
into separate AOT and eval queues, so dispatching from the other backend cannot
consume or drop them. An eval handler is therefore invoked by an eval dispatch,
and a compiled handler by a compiled dispatch. Eval may inspect the original
PHP value of an AOT registration through `pcntl_signal_get_handler()`; an eval
callable still cannot escape into compiled storage because its descriptor owns
eval-context state that AOT cannot safely retain.

The native `sigaction` disposition is still process-wide. If AOT and Magician
both install a handler for the same signal, the later installer owns future OS
delivery; records queued before that replacement stay with their original
backend. This last-installer-wins rule does not merge the callable tables or
make their descriptors interchangeable.

Each pending-signal queue uses a nonblocking process-local pipe so the OS
handler remains async-signal-safe. If the pipe fills, later deliveries spill
into a preallocated 4096-record lock-free queue and are replayed in FIFO order
after pipe records; every retained delivery keeps its own siginfo snapshot. If
both the pipe and those 4096 spill slots are full, newer deliveries are dropped.
PHP 8.5 has the same bounded-overload rule: it preallocates `num_signals`
pending records and drops a delivery when that pool is exhausted. Independently,
the operating system may coalesce repeated standard non-realtime signals while
one is already pending, before either PHP or elephc's handler runs; realtime
signals retain the OS's queued-delivery semantics.
As in PHP, applications should keep handlers short and move work into their
normal event loop. PCNTL is unavailable on Windows because Windows is not in
elephc's supported target matrix.

See the generated [`pcntl_fork()` reference](./builtins/misc/pcntl_fork.md) and
the neighboring PCNTL builtin pages for individual signatures and backend
support.

<!-- elephc:generated:symbols:begin -->

## Functions {#functions}

Generated from the shared symbol catalog by `scripts/docs/gen_module_sections.py`; do not edit this section by hand. Each function links to its reference page.

### pcntl

| Function | Signature | Returns | AOT | eval() |
|---|---|---|:-:|:-:|
| [`pcntl_alarm()`](./builtins/misc/pcntl_alarm.md) | `(int $seconds): int` | `int` | ✓ | ✓ |
| [`pcntl_async_signals()`](./builtins/misc/pcntl_async_signals.md) | `(bool $enable = null): bool` | `bool` | ✓ | ✓ |
| [`pcntl_errno()`](./builtins/misc/pcntl_errno.md) | `(): int` | `int` | ✓ | ✓ |
| [`pcntl_exec()`](./builtins/misc/pcntl_exec.md) | `(string $path, mixed $args = [], mixed $env_vars = []): bool` | `bool` | ✓ | ✓ |
| [`pcntl_fork()`](./builtins/misc/pcntl_fork.md) | `(): int` | `int` | ✓ | ✓ |
| [`pcntl_get_last_error()`](./builtins/misc/pcntl_get_last_error.md) | `(): int` | `int` | ✓ | ✓ |
| [`pcntl_getcpu()`](./builtins/misc/pcntl_getcpu.md) | `(): int` | `int` | ✓ | ✓ |
| [`pcntl_getcpuaffinity()`](./builtins/misc/pcntl_getcpuaffinity.md) | `(int $process_id = null): mixed` | `mixed` | ✓ | ✓ |
| [`pcntl_getpriority()`](./builtins/misc/pcntl_getpriority.md) | `(int $process_id = null, int $mode = 0): mixed` | `mixed` | ✓ | ✓ |
| [`pcntl_getqos_class()`](./builtins/misc/pcntl_getqos_class.md) | `(): mixed` | `mixed` | ✓ | ✓ |
| [`pcntl_setcpuaffinity()`](./builtins/misc/pcntl_setcpuaffinity.md) | `(int $process_id = null, mixed $cpu_ids = []): bool` | `bool` | ✓ | ✓ |
| [`pcntl_setns()`](./builtins/misc/pcntl_setns.md) | `(int $process_id = null, int $nstype = 1073741824): bool` | `bool` | ✓ | ✓ |
| [`pcntl_setpriority()`](./builtins/misc/pcntl_setpriority.md) | `(int $priority, int $process_id = null, int $mode = 0): bool` | `bool` | ✓ | ✓ |
| [`pcntl_setqos_class()`](./builtins/misc/pcntl_setqos_class.md) | `(mixed $qos_class): void` | `void` | ✓ | ✓ |
| [`pcntl_signal()`](./builtins/misc/pcntl_signal.md) | `(int $signal, mixed $handler, bool $restart_syscalls = true): bool` | `bool` | ✓ | ✓ |
| [`pcntl_signal_dispatch()`](./builtins/misc/pcntl_signal_dispatch.md) | `(): bool` | `bool` | ✓ | ✓ |
| [`pcntl_signal_get_handler()`](./builtins/misc/pcntl_signal_get_handler.md) | `(int $signal): mixed` | `mixed` | ✓ | ✓ |
| [`pcntl_sigprocmask()`](./builtins/misc/pcntl_sigprocmask.md) | `(int $mode, mixed $signals, mixed &$old_signals = []): bool` | `bool` | ✓ | ✓ |
| [`pcntl_sigtimedwait()`](./builtins/misc/pcntl_sigtimedwait.md) | `(mixed $signals, mixed &$info = [], int $seconds = 0, int $nanoseconds = 0): mixed` | `mixed` | ✓ | ✓ |
| [`pcntl_sigwaitinfo()`](./builtins/misc/pcntl_sigwaitinfo.md) | `(mixed $signals, mixed &$info = []): mixed` | `mixed` | ✓ | ✓ |
| [`pcntl_strerror()`](./builtins/misc/pcntl_strerror.md) | `(int $error_code): string` | `string` | ✓ | ✓ |
| [`pcntl_unshare()`](./builtins/misc/pcntl_unshare.md) | `(int $flags): bool` | `bool` | ✓ | ✓ |
| [`pcntl_wait()`](./builtins/misc/pcntl_wait.md) | `(mixed &$status, int $flags = 0, mixed &$resource_usage = []): int` | `int` | ✓ | ✓ |
| [`pcntl_waitid()`](./builtins/misc/pcntl_waitid.md) | `(int $idtype = 0, int $id = null, mixed &$info = [], int $flags = 4, mixed &$resource_usage = []): bool` | `bool` | ✓ | ✓ |
| [`pcntl_waitpid()`](./builtins/misc/pcntl_waitpid.md) | `(int $process_id, mixed &$status, int $flags = 0, mixed &$resource_usage = []): int` | `int` | ✓ | ✓ |
| [`pcntl_wexitstatus()`](./builtins/misc/pcntl_wexitstatus.md) | `(int $status): mixed` | `mixed` | ✓ | ✓ |
| [`pcntl_wifcontinued()`](./builtins/misc/pcntl_wifcontinued.md) | `(int $status): bool` | `bool` | ✓ | ✓ |
| [`pcntl_wifexited()`](./builtins/misc/pcntl_wifexited.md) | `(int $status): bool` | `bool` | ✓ | ✓ |
| [`pcntl_wifsignaled()`](./builtins/misc/pcntl_wifsignaled.md) | `(int $status): bool` | `bool` | ✓ | ✓ |
| [`pcntl_wifstopped()`](./builtins/misc/pcntl_wifstopped.md) | `(int $status): bool` | `bool` | ✓ | ✓ |
| [`pcntl_wstopsig()`](./builtins/misc/pcntl_wstopsig.md) | `(int $status): mixed` | `mixed` | ✓ | ✓ |
| [`pcntl_wtermsig()`](./builtins/misc/pcntl_wtermsig.md) | `(int $status): mixed` | `mixed` | ✓ | ✓ |

Classes: `Pcntl\QosClass`.

### posix

| Function | Signature | Returns | AOT | eval() |
|---|---|---|:-:|:-:|
| [`posix_errno()`](./builtins/misc/posix_errno.md) | `(): int` | `int` | ✓ | ✓ |
| [`posix_get_last_error()`](./builtins/misc/posix_get_last_error.md) | `(): int` | `int` | ✓ | ✓ |
| [`posix_geteuid()`](./builtins/misc/posix_geteuid.md) | `(): int` | `int` | ✓ | ✓ |
| [`posix_getpgrp()`](./builtins/misc/posix_getpgrp.md) | `(): int` | `int` | ✓ | ✓ |
| [`posix_getpid()`](./builtins/misc/posix_getpid.md) | `(): int` | `int` | ✓ | ✓ |
| [`posix_isatty()`](./builtins/misc/posix_isatty.md) | `(mixed $file_descriptor): bool` | `bool` | ✓ | ✓ |
| [`posix_kill()`](./builtins/misc/posix_kill.md) | `(int $process_id, int $signal): bool` | `bool` | ✓ | ✓ |
| [`posix_setpgid()`](./builtins/misc/posix_setpgid.md) | `(int $process_id, int $process_group_id): bool` | `bool` | ✓ | ✓ |
| [`posix_setsid()`](./builtins/misc/posix_setsid.md) | `(): int` | `int` | ✓ | ✓ |
| [`posix_strerror()`](./builtins/misc/posix_strerror.md) | `(int $error_code): string` | `string` | ✓ | ✓ |

<!-- elephc:generated:symbols:end -->
