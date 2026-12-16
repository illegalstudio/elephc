---
title: "shm_remove_var()"
description: "Removes a variable from shared memory."
---

## shm_remove_var()

```php
function shm_remove_var(SysvSharedMemory $shm, int $key): bool
```

Removes a variable from shared memory.

**Parameters**:
- `$shm` (`SysvSharedMemory`)
- `$key` (`int`)

**Returns**: `bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `shm_remove_var` is implemented in the compiler, see [the internals page](../../../internals/builtins/io/shm_remove_var.md).
