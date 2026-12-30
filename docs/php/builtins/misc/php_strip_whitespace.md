---
title: "php_strip_whitespace()"
description: "Returns a PHP file's source without its comments and with each run of whitespace folded to one space."
---

## php_strip_whitespace()

```php
function php_strip_whitespace(string $filename): string
```

Returns a PHP file's source without its comments and with each run of whitespace folded to one space.

**Parameters**:
- `$filename` (`string`)

**Returns**: `string`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `php_strip_whitespace` is implemented in the compiler, see [the internals page](../../../internals/builtins/misc/php_strip_whitespace.md).
