---
title: "preg_quote()"
description: "Escapes the PCRE metacharacters in a string, plus the delimiter when one is given."
---

## preg_quote()

```php
function preg_quote(string $str, string $delimiter = null): string
```

Escapes the PCRE metacharacters in a string, plus the delimiter when one is given.

**Parameters**:
- `$str` (`string`)
- `$delimiter` (`string`), default `null`, optional

**Returns**: `string`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `preg_quote` is implemented in the compiler, see [the internals page](../../../internals/builtins/string/preg_quote.md).
