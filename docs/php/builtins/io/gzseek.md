---
title: "gzseek()"
description: "Seeks on a gz-file pointer."
---

## gzseek()

```php
function gzseek(mixed $stream, int $offset, int $whence = 0): int
```

Seeks on a gz-file pointer.

**Parameters**:
- `$stream` (`mixed`)
- `$offset` (`int`)
- `$whence` (`int`), default `0`, optional

**Returns**: `int`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Not available yet |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `gzseek` is implemented in the compiler, see [the internals page](../../../internals/builtins/io/gzseek.md).
