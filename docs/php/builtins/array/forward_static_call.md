---
title: "forward_static_call()"
description: "Calls a static method with the given arguments, forwarding the calling class."
---

## forward_static_call()

```php
function forward_static_call(callable $callback, ...$args): mixed
```

Calls a static method with the given arguments, forwarding the calling class.

**Parameters**:
- `$callback` (`callable`)
- `...$args` - variadic: collects excess arguments into `$args`.

**Returns**: `mixed`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `forward_static_call` is implemented in the compiler, see [the internals page](../../../internals/builtins/array/forward_static_call.md).
