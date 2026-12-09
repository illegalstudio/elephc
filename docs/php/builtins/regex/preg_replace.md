---
title: "preg_replace()"
description: "Performs a regular expression search and replace."
---

## preg_replace()

```php
function preg_replace(string $pattern, string $replacement, string $subject, int $limit = -1, mixed $count = null): string
```

Performs a regular expression search and replace.

**Parameters**:
- `$pattern` (`string`)
- `$replacement` (`string`)
- `$subject` (`string`)
- `$limit` (`int`), default `-1`, optional
- `$count` (`mixed`), passed by reference, default `null`, optional

**Returns**: `string`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `preg_replace` is implemented in the compiler, see [the internals page](../../../internals/builtins/regex/preg_replace.md).
