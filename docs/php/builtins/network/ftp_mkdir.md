---
title: "ftp_mkdir()"
description: "Creates a remote directory and returns its name."
---

## ftp_mkdir()

```php
function ftp_mkdir(mixed $ftp, string $directory): string|false
```

Creates a remote directory and returns its name.

**Parameters**:
- `$ftp` (`mixed`)
- `$directory` (`string`)

**Returns**: `string|false`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `ftp_mkdir` is implemented in the compiler, see [the internals page](../../../internals/builtins/network/ftp_mkdir.md).
