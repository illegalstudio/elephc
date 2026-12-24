---
title: "highlight_file()"
description: "Prints a PHP file as HTML with the highlight.* colours, or returns that HTML; the file opens as include opens it."
---

## highlight_file()

```php
function highlight_file(string $filename, bool $return = false): string|bool
```

Prints a PHP file as HTML with the highlight.* colours, or returns that HTML; the file opens as include opens it.

**Parameters**:
- `$filename` (`string`)
- `$return` (`bool`), default `false`, optional

**Returns**: `string|bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `highlight_file` is implemented in the compiler, see [the internals page](../../../internals/builtins/misc/highlight_file.md).
