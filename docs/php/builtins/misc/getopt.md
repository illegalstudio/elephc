---
title: "getopt()"
description: "Gets options from the command line argument list."
---

## getopt()

```php
function getopt(string $short_options, array $long_options = [], &$rest_index = null): array|false
```

Gets options from the command line argument list.

**Parameters**:
- `$short_options` (`string`)
- `$long_options` (`array`), default `[]`, optional
- `$rest_index`, passed by reference, default `null`, optional

**Returns**: `array|false`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Not available yet |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `getopt` is implemented in the compiler, see [the internals page](../../../internals/builtins/misc/getopt.md).
