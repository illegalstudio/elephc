---
title: "preg_filter()"
description: "Performs a regular expression search and replace, keeping only the subjects that matched."
---

## preg_filter()

```php
function preg_filter(mixed $pattern, mixed $replacement, mixed $subject, int $limit = -1, mixed $count = null): mixed
```

Performs a regular expression search and replace, keeping only the subjects that matched.

**Parameters**:
- `$pattern` (`mixed`)
- `$replacement` (`mixed`)
- `$subject` (`mixed`)
- `$limit` (`int`), default `-1`, optional
- `$count` (`mixed`), passed by reference, default `null`, optional

**Returns**: `mixed`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `preg_filter` is implemented in the compiler, see [the internals page](../../../internals/builtins/misc/preg_filter.md).
