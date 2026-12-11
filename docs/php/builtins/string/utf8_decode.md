---
title: "utf8_decode()"
description: "Converts a string from UTF-8 to ISO-8859-1, replacing invalid or unrepresentable characters."
---

## utf8_decode()

```php
function utf8_decode(string $string): string
```

Converts a string from UTF-8 to ISO-8859-1, replacing invalid or unrepresentable characters.

**Parameters**:
- `$string` (`string`)

**Returns**: `string`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `utf8_decode` is implemented in the compiler, see [the internals page](../../../internals/builtins/string/utf8_decode.md).
