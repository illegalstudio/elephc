---
title: "metaphone()"
description: "Calculates the metaphone key of a string."
---

## metaphone()

```php
function metaphone(string $string, int $max_phonemes = 0): string
```

Calculates the metaphone key of a string.

**Parameters**:
- `$string` (`string`)
- `$max_phonemes` (`int`), default `0`, optional

**Returns**: `string`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `metaphone` is implemented in the compiler, see [the internals page](../../../internals/builtins/string/metaphone.md).
