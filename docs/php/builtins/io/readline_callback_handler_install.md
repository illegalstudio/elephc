---
title: "readline_callback_handler_install()"
description: "Starts reading a line character by character and calls a handler with each finished line."
---

## readline_callback_handler_install()

```php
function readline_callback_handler_install(string $prompt, mixed $callback): bool
```

Starts reading a line character by character and calls a handler with each finished line.

**Parameters**:
- `$prompt` (`string`)
- `$callback` (`mixed`)

**Returns**: `bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `readline_callback_handler_install` is implemented in the compiler, see [the internals page](../../../internals/builtins/io/readline_callback_handler_install.md).
