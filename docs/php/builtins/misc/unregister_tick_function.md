---
title: "unregister_tick_function()"
description: "Removes the first registered tick function that matches the callback."
---

## unregister_tick_function()

```php
function unregister_tick_function(mixed $callback): void
```

Removes the first registered tick function that matches the callback.

**Parameters**:
- `$callback` (`mixed`)

**Returns**: `void`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Not available yet |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `unregister_tick_function` is implemented in the compiler, see [the internals page](../../../internals/builtins/misc/unregister_tick_function.md).
