---
title: "System V IPC"
description: "Use message queues, semaphores, shared memory and ftok() in compiled PHP and eval() on Linux and macOS."
sidebar:
  order: 33
---

On Linux and macOS, Elephc programs can exchange messages, coordinate access to resources with semaphores, and share serialized PHP variables with other processes. Calls automatically link the optional bridge. Use `--with-sysv` to include it explicitly. Both iOS targets reject direct calls and the `--with-sysv` flag at compile time.

Magician can call the same linked functions from `eval()`. Literal eval code participates in automatic detection. If the IPC calls appear only in code supplied at runtime, build with `elephc build --with-sysv main.php`. The caller and eval code can use the same handles. On iOS the eval interpreter has no host IPC functions to dispatch.

Use `ftok($filename, $project_id)` with an existing file and a one-byte project identifier to derive a key that cooperating programs can reproduce. Key zero creates a private IPC object. Use permissions such as `0600` for owner-only access.

- `msg_send()` serializes values by default. Pass `false` for raw binary messages. `msg_receive()` writes the selected type, payload and optional error code through reference arguments. `MSG_IPC_NOWAIT` requests a nonblocking receive. `MSG_EXCEPT` requires host kernel support.
- `sem_get()` opens a counting semaphore. A nonblocking `sem_acquire($sem, true)` returns false when no permit is available. Release acquired permits and remove the set when its lifetime ends.
- `shm_put_var()` and `shm_get_var()` use PHP serialization and the 64-bit PHP shared-memory segment format. The default segment size is 10,000 bytes and can be set with `--ini sysvshm.init_mem=SIZE`. On first attachment, PHP initializes the header of a segment that has no PHP signature and uses the size reported by the kernel. Use a common semaphore around first-time initialization and concurrent reads and writes. `shm_remove()` marks the segment for removal and `shm_detach()` releases one attachment.

<!-- elephc:generated:symbols:begin -->

## Functions {#functions}

Generated from the shared symbol catalog by `scripts/docs/gen_module_sections.py`; do not edit this section by hand. Each function links to its reference page.

### sysvmsg

| Function | Signature | Returns | AOT | eval() |
|---|---|---|:-:|:-:|
| [`msg_get_queue()`](./builtins/io/msg_get_queue.md) | `(int $key, int $permissions = 438): SysvMessageQueue|false` | `SysvMessageQueue|false` | ✓ | ✓ |
| [`msg_queue_exists()`](./builtins/io/msg_queue_exists.md) | `(int $key): bool` | `bool` | ✓ | ✓ |
| [`msg_receive()`](./builtins/io/msg_receive.md) | `(SysvMessageQueue $queue, int $desired_message_type, &$received_message_type, int $max_message_size, mixed &$message, bool $unserialize = true, int $flags = 0, &$error_code = null): bool` | `bool` | ✓ | ✓ |
| [`msg_remove_queue()`](./builtins/io/msg_remove_queue.md) | `(SysvMessageQueue $queue): bool` | `bool` | ✓ | ✓ |
| [`msg_send()`](./builtins/io/msg_send.md) | `(SysvMessageQueue $queue, int $message_type, mixed $message, bool $serialize = true, bool $blocking = true, &$error_code = null): bool` | `bool` | ✓ | ✓ |
| [`msg_set_queue()`](./builtins/io/msg_set_queue.md) | `(SysvMessageQueue $queue, array $data): bool` | `bool` | ✓ | ✓ |
| [`msg_stat_queue()`](./builtins/io/msg_stat_queue.md) | `(SysvMessageQueue $queue): array|false` | `array|false` | ✓ | ✓ |

Classes: `SysvMessageQueue`.

Constants: `MSG_EAGAIN`, `MSG_ENOMSG`, `MSG_EXCEPT`, `MSG_IPC_NOWAIT`, `MSG_NOERROR`.

### sysvsem

| Function | Signature | Returns | AOT | eval() |
|---|---|---|:-:|:-:|
| [`sem_acquire()`](./builtins/io/sem_acquire.md) | `(SysvSemaphore $semaphore, bool $non_blocking = false): bool` | `bool` | ✓ | ✓ |
| [`sem_get()`](./builtins/io/sem_get.md) | `(int $key, int $max_acquire = 1, int $permissions = 438, bool $auto_release = true): SysvSemaphore|false` | `SysvSemaphore|false` | ✓ | ✓ |
| [`sem_release()`](./builtins/io/sem_release.md) | `(SysvSemaphore $semaphore): bool` | `bool` | ✓ | ✓ |
| [`sem_remove()`](./builtins/io/sem_remove.md) | `(SysvSemaphore $semaphore): bool` | `bool` | ✓ | ✓ |

Classes: `SysvSemaphore`.

### sysvshm

| Function | Signature | Returns | AOT | eval() |
|---|---|---|:-:|:-:|
| [`shm_attach()`](./builtins/io/shm_attach.md) | `(int $key, ?int $size = null, int $permissions = 438): SysvSharedMemory|false` | `SysvSharedMemory|false` | ✓ | ✓ |
| [`shm_detach()`](./builtins/io/shm_detach.md) | `(SysvSharedMemory $shm): bool` | `bool` | ✓ | ✓ |
| [`shm_get_var()`](./builtins/io/shm_get_var.md) | `(SysvSharedMemory $shm, int $key): mixed` | `mixed` | ✓ | ✓ |
| [`shm_has_var()`](./builtins/io/shm_has_var.md) | `(SysvSharedMemory $shm, int $key): bool` | `bool` | ✓ | ✓ |
| [`shm_put_var()`](./builtins/io/shm_put_var.md) | `(SysvSharedMemory $shm, int $key, mixed $value): bool` | `bool` | ✓ | ✓ |
| [`shm_remove()`](./builtins/io/shm_remove.md) | `(SysvSharedMemory $shm): bool` | `bool` | ✓ | ✓ |
| [`shm_remove_var()`](./builtins/io/shm_remove_var.md) | `(SysvSharedMemory $shm, int $key): bool` | `bool` | ✓ | ✓ |

Classes: `SysvSharedMemory`.

<!-- elephc:generated:symbols:end -->
