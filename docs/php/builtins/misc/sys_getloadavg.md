---
title: "sys_getloadavg()"
description: "Gets the system load averages of the last 1, 5 and 15 minutes."
---

## sys_getloadavg()

```php
function sys_getloadavg(): array|false
```

Gets the system load averages of the last 1, 5 and 15 minutes.

**Parameters**: none.

**Returns**: `array|false`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `sys_getloadavg` is implemented in the compiler, see [the internals page](../../../internals/builtins/misc/sys_getloadavg.md).
