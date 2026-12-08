---
title: "stream_socket_server()"
description: "Create an Internet or Unix domain server socket."
---

## stream_socket_server()

```php
function stream_socket_server(string $address, mixed &$error_code = null, mixed &$error_message = null, int $flags = 12, mixed $context = null): mixed
```

Create an Internet or Unix domain server socket.

**Parameters**:
- `$address` (`string`)
- `$error_code` (`mixed`), passed by reference, default `null`, optional
- `$error_message` (`mixed`), passed by reference, default `null`, optional
- `$flags` (`int`), default `12`, optional
- `$context` (`mixed`), default `null`, optional

**Returns**: `mixed`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `stream_socket_server` is implemented in the compiler, see [the internals page](../../../internals/builtins/io/stream_socket_server.md).
