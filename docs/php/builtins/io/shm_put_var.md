---
title: "shm_put_var()"
description: "Stores a serialized variable in shared memory."
---

## shm_put_var()

```php
function shm_put_var(SysvSharedMemory $shm, int $key, mixed $value): bool
```

Stores a serialized variable in shared memory.

**Parameters**:
- `$shm` (`SysvSharedMemory`)
- `$key` (`int`)
- `$value` (`mixed`)

**Returns**: `bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `shm_put_var` is implemented in the compiler, see [the internals page](../../../internals/builtins/io/shm_put_var.md).
