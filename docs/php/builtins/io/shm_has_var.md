---
title: "shm_has_var()"
description: "Tests whether a segment contains a variable."
---

## shm_has_var()

```php
function shm_has_var(SysvSharedMemory $shm, int $key): bool
```

Tests whether a segment contains a variable.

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

For how `shm_has_var` is implemented in the compiler, see [the internals page](../../../internals/builtins/io/shm_has_var.md).
