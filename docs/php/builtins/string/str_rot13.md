---
title: "str_rot13()"
description: "Shifts ASCII letters by thirteen places while preserving other bytes."
---

## str_rot13()

```php
function str_rot13(string $string): string
```

Shifts ASCII letters by thirteen places while preserving other bytes.

**Parameters**:
- `$string` (`string`)

**Returns**: `string`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

**Examples**:

```php
echo str_rot13('Hello, PHP!'); // Uryyb, CUC!
```

## Internals

For how `str_rot13` is implemented in the compiler, see [the internals page](../../../internals/builtins/string/str_rot13.md).
