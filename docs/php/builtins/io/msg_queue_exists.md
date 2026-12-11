---
title: "msg_queue_exists()"
description: "Tests whether a message queue exists."
---

## msg_queue_exists()

```php
function msg_queue_exists(int $key): bool
```

Tests whether a message queue exists.

**Parameters**:
- `$key` (`int`)

**Returns**: `bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `msg_queue_exists` is implemented in the compiler, see [the internals page](../../../internals/builtins/io/msg_queue_exists.md).
