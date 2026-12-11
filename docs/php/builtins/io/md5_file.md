---
title: "md5_file()"
description: "Calculates the MD5 hash of a file."
---

## md5_file()

```php
function md5_file(string $filename, bool $binary = false): string|false
```

Calculates the MD5 hash of a file.

**Parameters**:
- `$filename` (`string`)
- `$binary` (`bool`), default `false`, optional

**Returns**: `string|false`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `md5_file` is implemented in the compiler, see [the internals page](../../../internals/builtins/io/md5_file.md).
