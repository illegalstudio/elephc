---
title: "stream_register_wrapper()"
description: "Alias of stream_wrapper_register()."
---

## stream_register_wrapper()

```php
function stream_register_wrapper(string $protocol, string $class, int $flags = 0): bool
```

Alias of stream_wrapper_register().

**Parameters**:
- `$protocol` (`string`)
- `$class` (`string`)
- `$flags` (`int`), default `0`, optional

**Returns**: `bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `stream_register_wrapper` is implemented in the compiler, see [the internals page](../../../internals/builtins/io/stream_register_wrapper.md).
