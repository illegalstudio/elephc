---
title: "highlight_string()"
description: "Prints PHP source as HTML with the highlight.* colours, or returns that HTML."
---

## highlight_string()

```php
function highlight_string(string $string, bool $return = false): string|true
```

Prints PHP source as HTML with the highlight.* colours, or returns that HTML.

**Parameters**:
- `$string` (`string`)
- `$return` (`bool`), default `false`, optional

**Returns**: `string|true`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `highlight_string` is implemented in the compiler, see [the internals page](../../../internals/builtins/misc/highlight_string.md).
