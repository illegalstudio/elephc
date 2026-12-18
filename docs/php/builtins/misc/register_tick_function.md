---
title: "register_tick_function()"
description: "Registers a callback, with its arguments, to run on each tick of declare(ticks=N) code."
---

## register_tick_function()

```php
function register_tick_function(mixed $callback, ...$args): bool
```

Registers a callback, with its arguments, to run on each tick of declare(ticks=N) code.

**Parameters**:
- `$callback` (`mixed`)
- `...$args` - variadic: collects excess arguments into `$args`.

**Returns**: `bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Not available yet |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `register_tick_function` is implemented in the compiler, see [the internals page](../../../internals/builtins/misc/register_tick_function.md).
