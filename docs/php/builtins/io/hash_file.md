---
title: "hash_file()"
description: "Generates a hash value using the contents of a given file."
---

## hash_file()

```php
function hash_file(string $algo, string $filename, bool $binary = false, array $options = []): mixed
```

Generates a hash value using the contents of a given file.

**Parameters**:
- `$algo` (`string`)
- `$filename` (`string`)
- `$binary` (`bool`), default `false`, optional
- `$options` (`array`), default `[]`, optional

**Returns**: `mixed`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

- A compiled call that passes `$options` is served by an injected elephc-PHP helper instead of the native runtime routine. A callable string (`$f = "hash_file"; $f(...)`) reaches the native routine, which does not take `$options`.

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `hash_file` is implemented in the compiler, see [the internals page](../../../internals/builtins/io/hash_file.md).
