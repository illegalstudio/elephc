---
title: "fputcsv()"
description: "Format line as CSV and write to file pointer."
---

## fputcsv()

```php
function fputcsv(resource $stream, array $fields, string $separator = ',', string $enclosure = '"', string $escape = '\\', string $eol = "\n"): int|false
```

Format line as CSV and write to file pointer.

**Parameters**:
- `$stream` (`resource`)
- `$fields` (`array`)
- `$separator` (`string`), default `','`, optional
- `$enclosure` (`string`), default `'"'`, optional
- `$escape` (`string`), default `'\\'`, optional
- `$eol` (`string`), default `"\n"`, optional

**Returns**: `int|false`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `fputcsv` is implemented in the compiler, see [the internals page](../../../internals/builtins/io/fputcsv.md).
