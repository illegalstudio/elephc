---
title: "dir()"
description: "Opens a directory and returns a Directory object, or false."
---

## dir()

```php
function dir(string $directory, mixed $context = null): mixed
```

Opens a directory and returns a Directory object, or false.

**Parameters**:
- `$directory` (`string`)
- `$context` (`mixed`), default `null`, optional

**Returns**: `mixed`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Not available yet |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `dir` is implemented in the compiler, see [the internals page](../../../internals/builtins/io/dir.md).
