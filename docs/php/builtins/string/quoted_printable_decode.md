---
title: "quoted_printable_decode()"
description: "Converts a quoted-printable string to an 8 bit string."
---

## quoted_printable_decode()

```php
function quoted_printable_decode(string $string): string
```

Converts a quoted-printable string to an 8 bit string.

**Parameters**:
- `$string` (`string`)

**Returns**: `string`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `quoted_printable_decode` is implemented in the compiler, see [the internals page](../../../internals/builtins/string/quoted_printable_decode.md).
