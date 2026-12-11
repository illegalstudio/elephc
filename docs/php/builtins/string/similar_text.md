---
title: "similar_text()"
description: "Calculates the similarity between two strings."
---

## similar_text()

```php
function similar_text(string $string1, string $string2, &$percent = null): int
```

Calculates the similarity between two strings.

**Parameters**:
- `$string1` (`string`)
- `$string2` (`string`)
- `$percent`, passed by reference, default `null`, optional

**Returns**: `int`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `similar_text` is implemented in the compiler, see [the internals page](../../../internals/builtins/string/similar_text.md).
