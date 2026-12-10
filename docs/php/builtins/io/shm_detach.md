---
title: "shm_detach()"
description: "Detaches a shared memory handle."
---

## shm_detach()

```php
function shm_detach(SysvSharedMemory $shm): bool
```

Detaches a shared memory handle.

**Parameters**:
- `$shm` (`SysvSharedMemory`)

**Returns**: `bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `shm_detach` is implemented in the compiler, see [the internals page](../../../internals/builtins/io/shm_detach.md).
