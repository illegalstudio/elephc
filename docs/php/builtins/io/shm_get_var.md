---
title: "shm_get_var()"
description: "Reads a serialized variable from shared memory."
---

## shm_get_var()

```php
function shm_get_var(SysvSharedMemory $shm, int $key): mixed
```

Reads a serialized variable from shared memory.

**Parameters**:
- `$shm` (`SysvSharedMemory`)
- `$key` (`int`)

**Returns**: `mixed`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `shm_get_var` is implemented in the compiler, see [the internals page](../../../internals/builtins/io/shm_get_var.md).
