---
title: "ftp_set_option()"
description: "Sets a runtime option of an FTP connection."
---

## ftp_set_option()

```php
function ftp_set_option(mixed $ftp, int $option, mixed $value): bool
```

Sets a runtime option of an FTP connection.

**Parameters**:
- `$ftp` (`mixed`)
- `$option` (`int`)
- `$value` (`mixed`)

**Returns**: `bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `ftp_set_option` is implemented in the compiler, see [the internals page](../../../internals/builtins/network/ftp_set_option.md).
