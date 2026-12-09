---
title: "hebrev()"
description: "Converts logical Hebrew text to visual text."
---

## hebrev()

```php
function hebrev(string $string, int $max_chars_per_line = 0): string
```

Converts logical Hebrew text to visual text.

**Parameters**:
- `$string` (`string`)
- `$max_chars_per_line` (`int`), default `0`, optional

**Returns**: `string`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `hebrev` is implemented in the compiler, see [the internals page](../../../internals/builtins/string/hebrev.md).
