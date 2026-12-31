---
title: "closelog()"
description: "Closes the connection to the system logger that openlog() or syslog() opened."
---

## closelog()

```php
function closelog(): true
```

Closes the connection to the system logger that openlog() or syslog() opened.

**Parameters**: none.

**Returns**: `true`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `closelog` is implemented in the compiler, see [the internals page](../../../internals/builtins/misc/closelog.md).
