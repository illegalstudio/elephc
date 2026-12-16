---
title: "curl_file_create()"
description: "Creates a CURLFile object for a multipart upload."
---

## curl_file_create()

```php
function curl_file_create(string $filename, ?string $mime_type = null, ?string $posted_filename = null): CURLFile
```

Creates a CURLFile object for a multipart upload.

**Parameters**:
- `$filename` (`string`)
- `$mime_type` (`?string`), default `null`, optional
- `$posted_filename` (`?string`), default `null`, optional

**Returns**: `CURLFile`

## Availability

| Compiled (AOT) | Magician (eval) |
|---|---|
| Available | Available |

_No examples yet. Check `examples/` and `showcases/` for usage patterns._

## Internals

For how `curl_file_create` is implemented in the compiler, see [the internals page](../../../internals/builtins/network/curl_file_create.md).
