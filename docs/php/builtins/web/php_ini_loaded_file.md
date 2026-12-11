---
title: "php_ini_loaded_file()"
description: "Returns the loaded php.ini path; a compiled program reads none, so it returns false."
---

## php_ini_loaded_file()

```php
function php_ini_loaded_file(): string|false
```

Returns the loaded php.ini path; a compiled program reads none, so it returns false.

**Parameters**: none.

**Returns**: `string|false`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `php_ini_loaded_file` is implemented in the compiler, see [the internals page](../../../internals/builtins/web/php_ini_loaded_file.md).
