---
title: "str_getcsv()"
description: "Parse a CSV string into an array."
---

## str_getcsv()

```php
function str_getcsv(string $string, string $separator = ',', string $enclosure = '"', string $escape = '\\'): array
```

Parse a CSV string into an array.

**Parameters**:
- `$string` (`string`)
- `$separator` (`string`), default `','`, optional
- `$enclosure` (`string`), default `'"'`, optional
- `$escape` (`string`), default `'\\'`, optional

**Returns**: `array`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `str_getcsv` is implemented in the compiler, see [the internals page](../../../internals/builtins/string/str_getcsv.md).
