---
title: "readline_write_history()"
description: "Writes the history list to a file."
---

## readline_write_history()

```php
function readline_write_history(?string $filename = null): bool
```

Writes the history list to a file.

**Parameters**:
- `$filename` (`?string`), default `null`, optional

**Returns**: `bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `readline_write_history` is implemented in the compiler, see [the internals page](../../../internals/builtins/io/readline_write_history.md).
