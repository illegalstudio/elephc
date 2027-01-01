---
title: "syslog()"
description: "Sends a message to the system logger, one entry per line."
---

## syslog()

```php
function syslog(int $priority, string $message): true
```

Sends a message to the system logger, one entry per line.

**Parameters**:
- `$priority` (`int`)
- `$message` (`string`)

**Returns**: `true`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `syslog` is implemented in the compiler, see [the internals page](../../../internals/builtins/misc/syslog.md).
