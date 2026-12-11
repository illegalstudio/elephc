---
title: "sha1_file()"
description: "Calculates the SHA-1 hash of a file."
---

## sha1_file()

```php
function sha1_file(string $filename, bool $binary = false): string|false
```

Calculates the SHA-1 hash of a file.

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

For how `sha1_file` is implemented in the compiler, see [the internals page](../../../internals/builtins/io/sha1_file.md).
