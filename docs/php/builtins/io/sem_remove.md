---
title: "sem_remove()"
description: "Removes a semaphore set."
---

## sem_remove()

```php
function sem_remove(SysvSemaphore $semaphore): bool
```

Removes a semaphore set.

**Parameters**:
- `$semaphore` (`SysvSemaphore`)

**Returns**: `bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `sem_remove` is implemented in the compiler, see [the internals page](../../../internals/builtins/io/sem_remove.md).
