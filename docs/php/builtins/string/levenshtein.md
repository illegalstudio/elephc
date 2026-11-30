---
title: "levenshtein()"
description: "Computes the Levenshtein edit distance between two strings."
---

## levenshtein()

```php
function levenshtein(string $string1, string $string2, int $insertion_cost = 1, int $replacement_cost = 1, int $deletion_cost = 1): int
```

Computes the Levenshtein edit distance between two strings.

**Parameters**:
- `$string1` (`string`)
- `$string2` (`string`)
- `$insertion_cost` (`int`), default `1`, optional
- `$replacement_cost` (`int`), default `1`, optional
- `$deletion_cost` (`int`), default `1`, optional

**Returns**: `int`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `levenshtein` is implemented in the compiler, see [the internals page](../../../internals/builtins/string/levenshtein.md).
