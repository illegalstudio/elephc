---
title: "stream_socket_enable_crypto()"
description: "Turns encryption on/off on an already connected socket."
---

## stream_socket_enable_crypto()

```php
function stream_socket_enable_crypto(resource $stream, bool $enable, int $crypto_method = null, resource $session_stream = null): mixed
```

Turns encryption on/off on an already connected socket.

**Parameters**:
- `$stream` (`resource`)
- `$enable` (`bool`)
- `$crypto_method` (`int`), default `null`, optional
- `$session_stream` (`resource`), default `null`, optional

**Returns**: `mixed`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `stream_socket_enable_crypto` is implemented in the compiler, see [the internals page](../../../internals/builtins/io/stream_socket_enable_crypto.md).
