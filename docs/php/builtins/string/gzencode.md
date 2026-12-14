---
title: "gzencode()"
description: "Compresses a string with the gzip framing."
---

## gzencode()

```php
function gzencode(string $data, int $level = -1, int $encoding = 31): mixed
```

Compresses a string with the gzip framing.

**Parameters**:
- `$data` (`string`)
- `$level` (`int`), default `-1`, optional
- `$encoding` (`int`), default `31`, optional

**Returns**: `mixed`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Not available yet |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `gzencode` is implemented in the compiler, see [the internals page](../../../internals/builtins/string/gzencode.md).
