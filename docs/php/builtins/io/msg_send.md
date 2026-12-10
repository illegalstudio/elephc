---
title: "msg_send()"
description: "Sends a typed message to a queue."
---

## msg_send()

```php
function msg_send(SysvMessageQueue $queue, int $message_type, mixed $message, bool $serialize = true, bool $blocking = true, &$error_code = null): bool
```

Sends a typed message to a queue.

**Parameters**:
- `$queue` (`SysvMessageQueue`)
- `$message_type` (`int`)
- `$message` (`mixed`)
- `$serialize` (`bool`), default `true`, optional
- `$blocking` (`bool`), default `true`, optional
- `$error_code`, passed by reference, default `null`, optional

**Returns**: `bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `msg_send` is implemented in the compiler, see [the internals page](../../../internals/builtins/io/msg_send.md).
