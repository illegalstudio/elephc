---
title: "htmlspecialchars_decode()"
description: "Converts special HTML entities back to characters."
---

## htmlspecialchars_decode()

```php
function htmlspecialchars_decode(string $string, int $flags = 11): string
```

Converts special HTML entities back to characters.

**Parameters**:
- `$string` (`string`)
- `$flags` (`int`), default `11`, optional

**Returns**: `string`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `htmlspecialchars_decode` is implemented in the compiler, see [the internals page](../../../internals/builtins/string/htmlspecialchars_decode.md).
