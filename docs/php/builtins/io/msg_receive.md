---
title: "msg_receive()"
description: "Receives a message and writes its type and payload to caller variables."
---

## msg_receive()

```php
function msg_receive(SysvMessageQueue $queue, int $desired_message_type, &$received_message_type, int $max_message_size, mixed &$message, bool $unserialize = true, int $flags = 0, &$error_code = null): bool
```

Receives a message and writes its type and payload to caller variables.

**Parameters**:
- `$queue` (`SysvMessageQueue`)
- `$desired_message_type` (`int`)
- `$received_message_type`, passed by reference
- `$max_message_size` (`int`)
- `$message` (`mixed`), passed by reference
- `$unserialize` (`bool`), default `true`, optional
- `$flags` (`int`), default `0`, optional
- `$error_code`, passed by reference, default `null`, optional

**Returns**: `bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `msg_receive` is implemented in the compiler, see [the internals page](../../../internals/builtins/io/msg_receive.md).
