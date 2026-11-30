---
title: "highlight_string()"
description: "Syntax highlighting of a string."
---

## highlight_string()

```php
function highlight_string(string $string, bool $return = false): string|bool
```

Syntax highlighting of a string.

**Parameters**:
- `$string` (`string`)
- `$return` (`bool`), default `false`, optional

**Returns**: `string|bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `highlight_string` is implemented in the compiler, see [the internals page](../../../internals/builtins/string/highlight_string.md).
