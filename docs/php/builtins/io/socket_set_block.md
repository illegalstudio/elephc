---
title: "socket_set_block()"
description: "Set blocking mode on a socket stream (alias of stream_set_blocking)."
---

## socket_set_block()

```php
function socket_set_block(mixed $stream, bool $enable): bool
```

Set blocking mode on a socket stream (alias of stream_set_blocking).

**Parameters**:
- `$stream` (`mixed`)
- `$enable` (`bool`)

**Returns**: `bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `socket_set_block` is implemented in the compiler, see [the internals page](../../../internals/builtins/io/socket_set_block.md).
