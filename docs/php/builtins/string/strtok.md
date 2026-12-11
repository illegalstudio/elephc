---
title: "strtok()"
description: "Tokenizes a string."
---

## strtok()

```php
function strtok(string $string, ?string $token = null): string|false
```

Tokenizes a string.

**Parameters**:
- `$string` (`string`)
- `$token` (`?string`), default `null`, optional

**Returns**: `string|false`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `strtok` is implemented in the compiler, see [the internals page](../../../internals/builtins/string/strtok.md).
