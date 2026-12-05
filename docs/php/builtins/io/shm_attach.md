---
title: "shm_attach()"
description: "Attaches a shared memory segment."
---

## shm_attach()

```php
function shm_attach(int $key, ?int $size = null, int $permissions = 438): SysvSharedMemory|false
```

Attaches a shared memory segment.

**Parameters**:
- `$key` (`int`)
- `$size` (`?int`), default `null`, optional
- `$permissions` (`int`), default `438`, optional

**Returns**: `SysvSharedMemory|false`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `shm_attach` is implemented in the compiler, see [the internals page](../../../internals/builtins/io/shm_attach.md).
