---
title: "unregister_tick_function()"
description: "Removes a function previously registered to run on each tick."
---

## unregister_tick_function()

```php
function unregister_tick_function(mixed $callback): void
```

Removes a function previously registered to run on each tick.

**Parameters**:
- `$callback` (`mixed`)

**Returns**: `void`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Not available yet | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `unregister_tick_function` is implemented in the compiler, see [the internals page](../../../internals/builtins/misc/unregister_tick_function.md).
