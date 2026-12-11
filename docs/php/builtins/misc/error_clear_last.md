---
title: "error_clear_last()"
description: "Clears the most recent error, so error_get_last() returns null until the next one."
---

## error_clear_last()

```php
function error_clear_last(): void
```

Clears the most recent error, so error_get_last() returns null until the next one.

**Parameters**: none.

**Returns**: `void`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `error_clear_last` is implemented in the compiler, see [the internals page](../../../internals/builtins/misc/error_clear_last.md).
