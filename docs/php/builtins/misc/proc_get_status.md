---
title: "proc_get_status()"
description: "Returns information about a process opened by proc_open()."
---

## proc_get_status()

```php
function proc_get_status(mixed $process): array
```

Returns information about a process opened by proc_open().

**Parameters**:
- `$process` (`mixed`)

**Returns**: `array`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `proc_get_status` is implemented in the compiler, see [the internals page](../../../internals/builtins/misc/proc_get_status.md).
