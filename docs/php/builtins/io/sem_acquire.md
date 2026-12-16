---
title: "sem_acquire()"
description: "Acquires one permit, optionally without waiting."
---

## sem_acquire()

```php
function sem_acquire(SysvSemaphore $semaphore, bool $non_blocking = false): bool
```

Acquires one permit, optionally without waiting.

**Parameters**:
- `$semaphore` (`SysvSemaphore`)
- `$non_blocking` (`bool`), default `false`, optional

**Returns**: `bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `sem_acquire` is implemented in the compiler, see [the internals page](../../../internals/builtins/io/sem_acquire.md).
