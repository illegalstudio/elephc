---
title: "register_shutdown_function()"
description: "Registers a callback, with its arguments, to run when the script ends or exit() is called."
---

## register_shutdown_function()

```php
function register_shutdown_function(mixed $callback, ...$args): void
```

Registers a callback, with its arguments, to run when the script ends or exit() is called.

**Parameters**:
- `$callback` (`mixed`)
- `...$args` - variadic: collects excess arguments into `$args`.

**Returns**: `void`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Not available yet |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `register_shutdown_function` is implemented in the compiler, see [the internals page](../../../internals/builtins/misc/register_shutdown_function.md).
