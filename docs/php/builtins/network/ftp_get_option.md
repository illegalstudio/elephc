---
title: "ftp_get_option()"
description: "Returns the current value of a runtime option of an FTP connection."
---

## ftp_get_option()

```php
function ftp_get_option(mixed $ftp, int $option): int|bool
```

Returns the current value of a runtime option of an FTP connection.

**Parameters**:
- `$ftp` (`mixed`)
- `$option` (`int`)

**Returns**: `int|bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `ftp_get_option` is implemented in the compiler, see [the internals page](../../../internals/builtins/network/ftp_get_option.md).
