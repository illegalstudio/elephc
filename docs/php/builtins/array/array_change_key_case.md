---
title: "array_change_key_case()"
description: "Returns an array with all string keys lowercased or uppercased."
---

## array_change_key_case()

```php
function array_change_key_case(array $array, int $case = CASE_LOWER): array
```

Returns an array with all string keys lowercased or uppercased.

**Parameters**:
- `$array` (`array`)
- `$case` (`int`), default `CASE_LOWER`, optional

**Returns**: `array`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Not available yet |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `array_change_key_case` is implemented in the compiler, see [the internals page](../../../internals/builtins/array/array_change_key_case.md).
