---
title: "openlog()"
description: "Opens the connection to the system logger with a prefix, LOG_* options and a facility."
---

## openlog()

```php
function openlog(string $prefix, int $flags, int $facility): true
```

Opens the connection to the system logger with a prefix, LOG_* options and a facility.

**Parameters**:
- `$prefix` (`string`)
- `$flags` (`int`)
- `$facility` (`int`)

**Returns**: `true`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `openlog` is implemented in the compiler, see [the internals page](../../../internals/builtins/misc/openlog.md).
