---
title: "gzgets()"
description: "Gets one line from a gz-file pointer."
---

## gzgets()

```php
function gzgets(mixed $stream, int $length = null): mixed
```

Gets one line from a gz-file pointer.

**Parameters**:
- `$stream` (`mixed`)
- `$length` (`int`), default `null`, optional

**Returns**: `mixed`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Not available yet |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `gzgets` is implemented in the compiler, see [the internals page](../../../internals/builtins/io/gzgets.md).
