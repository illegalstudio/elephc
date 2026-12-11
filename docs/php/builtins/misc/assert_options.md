---
title: "assert_options()"
description: "Reads an ASSERT_* option and, given a value, changes it: the assert.* directives without their ini_set() deprecation, or the stored callback."
---

## assert_options()

```php
function assert_options(int $option, mixed $value = null): mixed
```

Reads an ASSERT_* option and, given a value, changes it: the assert.* directives without their ini_set() deprecation, or the stored callback.

**Parameters**:
- `$option` (`int`)
- `$value` (`mixed`), default `null`, optional

**Returns**: `mixed`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `assert_options` is implemented in the compiler, see [the internals page](../../../internals/builtins/misc/assert_options.md).
