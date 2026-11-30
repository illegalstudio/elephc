---
title: "strcspn()"
description: "Returns the length of the initial byte span containing none of the selected characters."
---

## strcspn()

```php
function strcspn(string $string, string $characters, int $offset = 0, ?int $length = null): int
```

Returns the length of the initial byte span containing none of the selected characters.

**Parameters**:
- `$string` (`string`)
- `$characters` (`string`)
- `$offset` (`int`), default `0`, optional
- `$length` (`?int`), default `null`, optional

**Returns**: `int`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `strcspn` is implemented in the compiler, see [the internals page](../../../internals/builtins/string/strcspn.md).
