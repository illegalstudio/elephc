---
title: "http_build_query()"
description: "Generates a URL-encoded query string."
---

## http_build_query()

```php
function http_build_query(mixed $data, string $numeric_prefix = '', ?string $arg_separator = null, int $encoding_type = PHP_QUERY_RFC1738): string
```

Generates a URL-encoded query string.

**Parameters**:
- `$data` (`mixed`)
- `$numeric_prefix` (`string`), default `''`, optional
- `$arg_separator` (`?string`), default `null`, optional
- `$encoding_type` (`int`), default `PHP_QUERY_RFC1738`, optional

**Returns**: `string`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `http_build_query` is implemented in the compiler, see [the internals page](../../../internals/builtins/string/http_build_query.md).
