---
title: "stream_socket_client()"
description: "Open Internet or Unix domain socket connection."
---

## stream_socket_client()

```php
function stream_socket_client(string $address, mixed &$error_code = null, mixed &$error_message = null, mixed $timeout = null, int $flags = 4, mixed $context = null): mixed
```

Open Internet or Unix domain socket connection.

**Parameters**:
- `$address` (`string`)
- `$error_code` (`mixed`), passed by reference, default `null`, optional
- `$error_message` (`mixed`), passed by reference, default `null`, optional
- `$timeout` (`mixed`), default `null`, optional
- `$flags` (`int`), default `4`, optional
- `$context` (`mixed`), default `null`, optional

**Returns**: `mixed`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `stream_socket_client` is implemented in the compiler, see [the internals page](../../../internals/builtins/io/stream_socket_client.md).
