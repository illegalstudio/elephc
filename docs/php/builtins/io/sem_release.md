---
title: "sem_release()"
description: "Returns a permit held by this handle."
---

## sem_release()

```php
function sem_release(SysvSemaphore $semaphore): bool
```

Returns a permit held by this handle.

**Parameters**:
- `$semaphore` (`SysvSemaphore`)

**Returns**: `bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `sem_release` is implemented in the compiler, see [the internals page](../../../internals/builtins/io/sem_release.md).
