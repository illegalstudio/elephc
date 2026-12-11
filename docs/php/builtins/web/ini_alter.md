---
title: "ini_alter()"
description: "Alias of ini_set(): overrides a configuration directive for the rest of the request."
---

## ini_alter()

```php
function ini_alter(string $option, string|int|float|bool|null $value): string|false
```

Alias of ini_set(): overrides a configuration directive for the rest of the request.

**Parameters**:
- `$option` (`string`)
- `$value` (`string|int|float|bool|null`)

**Returns**: `string|false`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Not available yet |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `ini_alter` is implemented in the compiler, see [the internals page](../../../internals/builtins/web/ini_alter.md).
