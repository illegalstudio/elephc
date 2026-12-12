---
title: "zlib_encode()"
description: "Compresses a string with the requested zlib framing."
---

## zlib_encode()

```php
function zlib_encode(string $data, int $encoding, int $level = -1): mixed
```

Compresses a string with the requested zlib framing.

**Parameters**:
- `$data` (`string`)
- `$encoding` (`int`)
- `$level` (`int`), default `-1`, optional

**Returns**: `mixed`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Not available yet |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `zlib_encode` is implemented in the compiler, see [the internals page](../../../internals/builtins/string/zlib_encode.md).
