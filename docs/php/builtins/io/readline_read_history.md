---
title: "readline_read_history()"
description: "Appends the lines of a history file to the history list."
---

## readline_read_history()

```php
function readline_read_history(?string $filename = null): bool
```

Appends the lines of a history file to the history list.

**Parameters**:
- `$filename` (`?string`), default `null`, optional

**Returns**: `bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `readline_read_history` is implemented in the compiler, see [the internals page](../../../internals/builtins/io/readline_read_history.md).
