---
title: "strtok()"
description: "Tokenizes a string by a set of delimiter bytes."
---

## strtok()

```php
function strtok(string $string, string $token = null): mixed
```

Tokenizes a string by a set of delimiter bytes.

**Parameters**:
- `$string` (`string`)
- `$token` (`string`), default `null`, optional

**Returns**: `mixed`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `strtok` is implemented in the compiler, see [the internals page](../../../internals/builtins/string/strtok.md).
