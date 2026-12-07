---
title: "hash_update_file()"
description: "Feeds the contents of a file into an incremental hashing context."
---

## hash_update_file()

```php
function hash_update_file(HashContext $context, string $filename, $stream_context = null): bool
```

Feeds the contents of a file into an incremental hashing context.

**Parameters**:
- `$context` (`HashContext`)
- `$filename` (`string`)
- `$stream_context`, default `null`, optional

**Returns**: `bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `hash_update_file` is implemented in the compiler, see [the internals page](../../../internals/builtins/io/hash_update_file.md).
