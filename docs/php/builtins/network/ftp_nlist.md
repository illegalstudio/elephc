---
title: "ftp_nlist()"
description: "Returns the file names in a remote directory."
---

## ftp_nlist()

```php
function ftp_nlist(mixed $ftp, string $directory): array|false
```

Returns the file names in a remote directory.

**Parameters**:
- `$ftp` (`mixed`)
- `$directory` (`string`)

**Returns**: `array|false`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `ftp_nlist` is implemented in the compiler, see [the internals page](../../../internals/builtins/network/ftp_nlist.md).
