---
title: "hash_update_stream()"
description: "Feeds data from an open stream into an incremental hashing context."
---

## hash_update_stream()

```php
function hash_update_stream(HashContext $context, $stream, int $length = -1): int
```

Feeds data from an open stream into an incremental hashing context.

**Parameters**:
- `$context` (`HashContext`)
- `$stream`
- `$length` (`int`), default `-1`, optional

**Returns**: `int`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `hash_update_stream` is implemented in the compiler, see [the internals page](../../../internals/builtins/io/hash_update_stream.md).
