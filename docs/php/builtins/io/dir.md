---
title: "dir()"
description: "Open a directory as a Directory object."
---

## dir()

```php
function dir(string $directory, mixed $context = null): Directory|false
```

Open a directory as a Directory object.

**Parameters**:
- `$directory` (`string`)
- `$context` (`mixed`), default `null`, optional

**Returns**: `Directory|false`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `dir` is implemented in the compiler, see [the internals page](../../../internals/builtins/io/dir.md).
