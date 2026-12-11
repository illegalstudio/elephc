---
title: "strchr()"
description: "Alias of strstr()."
---

## strchr()

```php
function strchr(string $haystack, string $needle, bool $before_needle = false): mixed
```

Alias of strstr().

**Parameters**:
- `$haystack` (`string`)
- `$needle` (`string`)
- `$before_needle` (`bool`), default `false`, optional

**Returns**: `mixed`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `strchr` is implemented in the compiler, see [the internals page](../../../internals/builtins/string/strchr.md).
