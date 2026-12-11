---
title: "error_get_last()"
description: "Returns the most recent error as an array with type, message, file and line, or null when none occurred."
---

## error_get_last()

```php
function error_get_last(): ?array
```

Returns the most recent error as an array with type, message, file and line, or null when none occurred.

**Parameters**: none.

**Returns**: `?array`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `error_get_last` is implemented in the compiler, see [the internals page](../../../internals/builtins/misc/error_get_last.md).
