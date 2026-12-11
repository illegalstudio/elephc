---
title: "get_html_translation_table()"
description: "Returns the translation table used by htmlspecialchars() and htmlentities()."
---

## get_html_translation_table()

```php
function get_html_translation_table(int $table = 0, int $flags = 11, string $encoding = 'UTF-8'): array
```

Returns the translation table used by htmlspecialchars() and htmlentities().

**Parameters**:
- `$table` (`int`), default `0`, optional
- `$flags` (`int`), default `11`, optional
- `$encoding` (`string`), default `'UTF-8'`, optional

**Returns**: `array`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `get_html_translation_table` is implemented in the compiler, see [the internals page](../../../internals/builtins/string/get_html_translation_table.md).
