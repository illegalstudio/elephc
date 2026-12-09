---
title: "uniqid()"
description: "Generates a time-based identifier, optionally with extra entropy appended."
---

## uniqid()

```php
function uniqid(string $prefix = '', bool $more_entropy = false): string
```

Generates a time-based identifier, optionally with extra entropy appended.

**Parameters**:
- `$prefix` (`string`), default `''`, optional
- `$more_entropy` (`bool`), default `false`, optional

**Returns**: `string`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Not available yet |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `uniqid` is implemented in the compiler, see [the internals page](../../../internals/builtins/misc/uniqid.md).
