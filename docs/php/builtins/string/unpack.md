---
title: "unpack()"
description: "Unpacks binary data according to a format string."
---

## unpack()

```php
function unpack(string $format, string $string, int $offset = 0): mixed
```

Unpacks binary data according to a format string.

**Parameters**:
- `$format` (`string`)
- `$string` (`string`)
- `$offset` (`int`), default `0`, optional

**Returns**: `mixed`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `unpack` is implemented in the compiler, see [the internals page](../../../internals/builtins/string/unpack.md).
