---
title: "mhash_keygen_s2k()"
description: "Generates a key with the salted S2K scheme."
---

## mhash_keygen_s2k()

```php
function mhash_keygen_s2k(int $algo, string $password, string $salt, int $length): string|false
```

Generates a key with the salted S2K scheme.

**Parameters**:
- `$algo` (`int`)
- `$password` (`string`)
- `$salt` (`string`)
- `$length` (`int`)

**Returns**: `string|false`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `mhash_keygen_s2k` is implemented in the compiler, see [the internals page](../../../internals/builtins/string/mhash_keygen_s2k.md).
