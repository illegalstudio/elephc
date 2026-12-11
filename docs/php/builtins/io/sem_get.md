---
title: "sem_get()"
description: "Opens a counting semaphore."
---

## sem_get()

```php
function sem_get(int $key, int $max_acquire = 1, int $permissions = 438, bool $auto_release = true): SysvSemaphore|false
```

Opens a counting semaphore.

**Parameters**:
- `$key` (`int`)
- `$max_acquire` (`int`), default `1`, optional
- `$permissions` (`int`), default `438`, optional
- `$auto_release` (`bool`), default `true`, optional

**Returns**: `SysvSemaphore|false`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `sem_get` is implemented in the compiler, see [the internals page](../../../internals/builtins/io/sem_get.md).
