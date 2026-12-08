---
title: "gzread()"
description: "Reads up to length bytes from a gz-file pointer."
---

## gzread()

```php
function gzread(mixed $stream, int $length): mixed
```

Reads up to length bytes from a gz-file pointer.

**Parameters**:
- `$stream` (`mixed`)
- `$length` (`int`)

**Returns**: `mixed`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Not available yet |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `gzread` is implemented in the compiler, see [the internals page](../../../internals/builtins/io/gzread.md).
