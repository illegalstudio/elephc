---
title: "hash_init()"
description: "Opens an incremental hashing context, returning a HashContext object. Provided by the compiler-injected hash prelude in compiled code; the eval interpreter still returns a resource."
---

## hash_init()

```php
function hash_init(string $algo, int $flags = 0, string $key = '', array $options = []): HashContext
```

Opens an incremental hashing context, returning a HashContext object. Provided by the compiler-injected hash prelude in compiled code; the eval interpreter still returns a resource.

**Parameters**:
- `$algo` (`string`)
- `$flags` (`int`), default `0`, optional
- `$key` (`string`), default `''`, optional
- `$options` (`array`), default `[]`, optional

**Returns**: `HashContext`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `hash_init` is implemented in the compiler, see [the internals page](../../../internals/builtins/string/hash_init.md).
