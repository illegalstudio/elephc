---
title: "version_compare()"
description: "Compares two PHP-standardized version number strings."
---

## version_compare()

```php
function version_compare(string $version1, string $version2, ?string $operator = null): int|bool
```

Compares two PHP-standardized version number strings.

**Parameters**:
- `$version1` (`string`)
- `$version2` (`string`)
- `$operator` (`?string`), default `null`, optional

**Returns**: `int|bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `version_compare` is implemented in the compiler, see [the internals page](../../../internals/builtins/string/version_compare.md).
