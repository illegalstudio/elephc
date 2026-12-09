---
title: "http_response_code()"
description: "Gets or sets the HTTP response code."
---

## http_response_code()

```php
function http_response_code(int $response_code = 0): int|bool
```

Gets or sets the HTTP response code.

**Parameters**:
- `$response_code` (`int`), default `0`, optional

**Returns**: `int|bool`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `http_response_code` is implemented in the compiler, see [the internals page](../../../internals/builtins/misc/http_response_code.md).
