---
title: "strpbrk()"
description: "Returns the suffix beginning at the first character from a byte set, or false if none occurs."
---

## strpbrk()

```php
function strpbrk(string $string, string $characters): string|false
```

Returns the suffix beginning at the first character from a byte set, or false if none occurs.

**Parameters**:
- `$string` (`string`)
- `$characters` (`string`)

**Returns**: `string|false`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

**Examples**:

```php
echo strpbrk("hello world", "ow"); // o world
```

## Internals

For how `strpbrk` is implemented in the compiler, see [the internals page](../../../internals/builtins/string/strpbrk.md).
