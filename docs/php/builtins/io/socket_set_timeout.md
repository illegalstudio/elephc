---
title: "socket_set_timeout()"
description: "Alias of stream_set_timeout()."
---

## socket_set_timeout()

```php
function socket_set_timeout(mixed $stream, int $seconds, int $microseconds = 0): bool
```

Alias of stream_set_timeout().

**Parameters**:
- `$stream` (`mixed`)
- `$seconds` (`int`)
- `$microseconds` (`int`), default `0`, optional

**Returns**: `bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `socket_set_timeout` is implemented in the compiler, see [the internals page](../../../internals/builtins/io/socket_set_timeout.md).
