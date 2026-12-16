---
title: "readline()"
description: "Reads a line from the user, with line editing, history and completion on a terminal."
---

## readline()

```php
function readline(?string $prompt = null): string|false
```

Reads a line from the user, with line editing, history and completion on a terminal.

**Parameters**:
- `$prompt` (`?string`), default `null`, optional

**Returns**: `string|false`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `readline` is implemented in the compiler, see [the internals page](../../../internals/builtins/io/readline.md).
