---
title: "readline_completion_function()"
description: "Registers the function that returns completion candidates."
---

## readline_completion_function()

```php
function readline_completion_function(mixed $callback): bool
```

Registers the function that returns completion candidates.

**Parameters**:
- `$callback` (`mixed`)

**Returns**: `bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `readline_completion_function` is implemented in the compiler, see [the internals page](../../../internals/builtins/io/readline_completion_function.md).
