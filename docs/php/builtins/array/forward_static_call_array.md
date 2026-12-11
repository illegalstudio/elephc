---
title: "forward_static_call_array()"
description: "Calls a static method with an array of parameters, forwarding the calling class."
---

## forward_static_call_array()

```php
function forward_static_call_array(callable $callback, array $args): mixed
```

Calls a static method with an array of parameters, forwarding the calling class.

**Parameters**:
- `$callback` (`callable`)
- `$args` (`array`)

**Returns**: `mixed`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `forward_static_call_array` is implemented in the compiler, see [the internals page](../../../internals/builtins/array/forward_static_call_array.md).
