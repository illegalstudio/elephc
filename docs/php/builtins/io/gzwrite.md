---
title: "gzwrite()"
description: "Writes a string to a gz-file pointer."
---

## gzwrite()

```php
function gzwrite(mixed $stream, string $data, int $length = null): mixed
```

Writes a string to a gz-file pointer.

**Parameters**:
- `$stream` (`mixed`)
- `$data` (`string`)
- `$length` (`int`), default `null`, optional

**Returns**: `mixed`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Not available yet |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `gzwrite` is implemented in the compiler, see [the internals page](../../../internals/builtins/io/gzwrite.md).
