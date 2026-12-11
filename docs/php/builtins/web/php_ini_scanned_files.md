---
title: "php_ini_scanned_files()"
description: "Returns the additional ini files that were scanned; a compiled program reads none, so it returns false."
---

## php_ini_scanned_files()

```php
function php_ini_scanned_files(): string|false
```

Returns the additional ini files that were scanned; a compiled program reads none, so it returns false.

**Parameters**: none.

**Returns**: `string|false`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `php_ini_scanned_files` is implemented in the compiler, see [the internals page](../../../internals/builtins/web/php_ini_scanned_files.md).
