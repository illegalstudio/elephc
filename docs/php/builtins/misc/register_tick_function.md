---
title: "register_tick_function()"
description: "Registers a function to run on each tick."
---

## register_tick_function()

```php
function register_tick_function(mixed $callback, ...$args): bool
```

Registers a function to run on each tick.

**Parameters**:
- `$callback` (`mixed`)
- `...$args` - variadic: collects excess arguments into `$args`.

**Returns**: `bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Not available yet | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `register_tick_function` is implemented in the compiler, see [the internals page](../../../internals/builtins/misc/register_tick_function.md).
