---
title: "shm_remove()"
description: "Marks a shared memory segment for removal."
---

## shm_remove()

```php
function shm_remove(SysvSharedMemory $shm): bool
```

Marks a shared memory segment for removal.

**Parameters**:
- `$shm` (`SysvSharedMemory`)

**Returns**: `bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `shm_remove` is implemented in the compiler, see [the internals page](../../../internals/builtins/io/shm_remove.md).
