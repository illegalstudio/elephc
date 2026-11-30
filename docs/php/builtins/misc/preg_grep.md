---
title: "preg_grep()"
description: "Returns entries whose values match a regular expression while preserving keys."
---

## preg_grep()

```php
function preg_grep(string $pattern, mixed $array, int $flags = 0): mixed
```

Returns entries whose values match a regular expression while preserving keys.

**Parameters**:
- `$pattern` (`string`)
- `$array` (`mixed`)
- `$flags` (`int`), default `0`, optional

**Returns**: `mixed`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `preg_grep` is implemented in the compiler, see [the internals page](../../../internals/builtins/misc/preg_grep.md).
