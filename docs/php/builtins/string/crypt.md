---
title: "crypt()"
description: "One-way string hashing."
---

## crypt()

```php
function crypt(string $string, string $salt): string
```

One-way string hashing.

**Parameters**:
- `$string` (`string`)
- `$salt` (`string`)

**Returns**: `string`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `crypt` is implemented in the compiler, see [the internals page](../../../internals/builtins/string/crypt.md).
