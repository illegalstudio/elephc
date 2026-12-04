---
title: "Network builtins"
description: "Builtins in the Network category."
sidebar:
  order: 112
---

## Network builtins

| Function | Signature | Returns | AOT | eval() |
|---|---|---|:-:|:-:|
| [`curl_close()`](./network/curl_close.md) | `(CurlHandle $handle): void` | `void` | ✓ | ✓ |
| [`curl_copy_handle()`](./network/curl_copy_handle.md) | `(CurlHandle $handle): CurlHandle` | `CurlHandle` | ✓ | ✓ |
| [`curl_errno()`](./network/curl_errno.md) | `(CurlHandle $handle): int` | `int` | ✓ | ✓ |
| [`curl_error()`](./network/curl_error.md) | `(CurlHandle $handle): string` | `string` | ✓ | ✓ |
| [`curl_escape()`](./network/curl_escape.md) | `(CurlHandle $handle, string $string): string` | `string` | ✓ | ✓ |
| [`curl_exec()`](./network/curl_exec.md) | `(CurlHandle $handle): string|bool` | `string|bool` | ✓ | ✓ |
| [`curl_file_create()`](./network/curl_file_create.md) | `(string $filename, ?string $mime_type = null, ?string $posted_filename = null): CURLFile` | `CURLFile` | ✓ | ✓ |
| [`curl_getinfo()`](./network/curl_getinfo.md) | `(CurlHandle $handle, ?int $option = null): mixed` | `mixed` | ✓ | ✓ |
| [`curl_init()`](./network/curl_init.md) | `(?string $url = null): CurlHandle` | `CurlHandle` | ✓ | ✓ |
| [`curl_multi_add_handle()`](./network/curl_multi_add_handle.md) | `(CurlMultiHandle $multi_handle, mixed $handle): int` | `int` | ✓ | ✓ |
| [`curl_multi_close()`](./network/curl_multi_close.md) | `(CurlMultiHandle $multi_handle): void` | `void` | ✓ | ✓ |
| [`curl_multi_errno()`](./network/curl_multi_errno.md) | `(CurlMultiHandle $multi_handle): int` | `int` | ✓ | ✓ |
| [`curl_multi_exec()`](./network/curl_multi_exec.md) | `(CurlMultiHandle $multi_handle, mixed &$still_running): int` | `int` | ✓ | ✓ |
| [`curl_multi_get_handles()`](./network/curl_multi_get_handles.md) | `(CurlMultiHandle $multi_handle): array` | `array` | ✓ | ✓ |
| [`curl_multi_getcontent()`](./network/curl_multi_getcontent.md) | `(mixed $handle): ?string` | `?string` | ✓ | ✓ |
| [`curl_multi_info_read()`](./network/curl_multi_info_read.md) | `(CurlMultiHandle $multi_handle, mixed &$queued_messages = null): mixed` | `mixed` | ✓ | ✓ |
| [`curl_multi_init()`](./network/curl_multi_init.md) | `(): CurlMultiHandle` | `CurlMultiHandle` | ✓ | ✓ |
| [`curl_multi_remove_handle()`](./network/curl_multi_remove_handle.md) | `(CurlMultiHandle $multi_handle, mixed $handle): int` | `int` | ✓ | ✓ |
| [`curl_multi_select()`](./network/curl_multi_select.md) | `(CurlMultiHandle $multi_handle, float $timeout = 1.0): int` | `int` | ✓ | ✓ |
| [`curl_multi_setopt()`](./network/curl_multi_setopt.md) | `(CurlMultiHandle $multi_handle, int $option, mixed $value): bool` | `bool` | ✓ | ✓ |
| [`curl_multi_strerror()`](./network/curl_multi_strerror.md) | `(int $error_code): string` | `string` | ✓ | ✓ |
| [`curl_pause()`](./network/curl_pause.md) | `(CurlHandle $handle, int $flags): int` | `int` | ✓ | ✓ |
| [`curl_reset()`](./network/curl_reset.md) | `(CurlHandle $handle): void` | `void` | ✓ | ✓ |
| [`curl_setopt()`](./network/curl_setopt.md) | `(CurlHandle $handle, mixed $option, mixed $value): bool` | `bool` | ✓ | ✓ |
| [`curl_setopt_array()`](./network/curl_setopt_array.md) | `(CurlHandle $handle, array $options): bool` | `bool` | ✓ | ✓ |
| [`curl_share_close()`](./network/curl_share_close.md) | `(CurlShareHandle $share_handle): void` | `void` | ✓ | ✓ |
| [`curl_share_errno()`](./network/curl_share_errno.md) | `(CurlShareHandle $share_handle): int` | `int` | ✓ | ✓ |
| [`curl_share_init()`](./network/curl_share_init.md) | `(): CurlShareHandle` | `CurlShareHandle` | ✓ | ✓ |
| [`curl_share_init_persistent()`](./network/curl_share_init_persistent.md) | `(array $share_options): CurlSharePersistentHandle` | `CurlSharePersistentHandle` | ✓ | ✓ |
| [`curl_share_setopt()`](./network/curl_share_setopt.md) | `(CurlShareHandle $share_handle, int $option, mixed $value): bool` | `bool` | ✓ | ✓ |
| [`curl_share_strerror()`](./network/curl_share_strerror.md) | `(int $error_code): string` | `string` | ✓ | ✓ |
| [`curl_strerror()`](./network/curl_strerror.md) | `(int $error_code): string` | `string` | ✓ | ✓ |
| [`curl_unescape()`](./network/curl_unescape.md) | `(CurlHandle $handle, string $string): string` | `string` | ✓ | ✓ |
| [`curl_upkeep()`](./network/curl_upkeep.md) | `(CurlHandle $handle): bool` | `bool` | ✓ | ✓ |
| [`curl_version()`](./network/curl_version.md) | `(): mixed` | `mixed` | ✓ | ✓ |
| [`ftp_alloc()`](./network/ftp_alloc.md) | `(mixed $ftp, int $size, mixed &$response = null): bool` | `bool` | ✓ | ✓ |
| [`ftp_append()`](./network/ftp_append.md) | `(mixed $ftp, string $remote_filename, string $local_filename, int $mode = FTP_BINARY): bool` | `bool` | ✓ | ✓ |
| [`ftp_cdup()`](./network/ftp_cdup.md) | `(mixed $ftp): bool` | `bool` | ✓ | ✓ |
| [`ftp_chdir()`](./network/ftp_chdir.md) | `(mixed $ftp, string $directory): bool` | `bool` | ✓ | ✓ |
| [`ftp_chmod()`](./network/ftp_chmod.md) | `(mixed $ftp, int $permissions, string $filename): int|false` | `int|false` | ✓ | ✓ |
| [`ftp_close()`](./network/ftp_close.md) | `(mixed $ftp): bool` | `bool` | ✓ | ✓ |
| [`ftp_connect()`](./network/ftp_connect.md) | `(string $hostname, int $port = 21, int $timeout = 90): mixed` | `mixed` | ✓ | ✓ |
| [`ftp_delete()`](./network/ftp_delete.md) | `(mixed $ftp, string $filename): bool` | `bool` | ✓ | ✓ |
| [`ftp_exec()`](./network/ftp_exec.md) | `(mixed $ftp, string $command): bool` | `bool` | ✓ | ✓ |
| [`ftp_fget()`](./network/ftp_fget.md) | `(mixed $ftp, mixed $stream, string $remote_filename, int $mode = FTP_BINARY, int $offset = 0): bool` | `bool` | ✓ | ✓ |
| [`ftp_fput()`](./network/ftp_fput.md) | `(mixed $ftp, string $remote_filename, mixed $stream, int $mode = FTP_BINARY, int $offset = 0): bool` | `bool` | ✓ | ✓ |
| [`ftp_get()`](./network/ftp_get.md) | `(mixed $ftp, string $local_filename, string $remote_filename, int $mode = FTP_BINARY, int $offset = 0): bool` | `bool` | ✓ | ✓ |
| [`ftp_get_option()`](./network/ftp_get_option.md) | `(mixed $ftp, int $option): int|bool` | `int|bool` | ✓ | ✓ |
| [`ftp_login()`](./network/ftp_login.md) | `(mixed $ftp, string $username, string $password): bool` | `bool` | ✓ | ✓ |
| [`ftp_mdtm()`](./network/ftp_mdtm.md) | `(mixed $ftp, string $filename): int` | `int` | ✓ | ✓ |
| [`ftp_mkdir()`](./network/ftp_mkdir.md) | `(mixed $ftp, string $directory): string|false` | `string|false` | ✓ | ✓ |
| [`ftp_mlsd()`](./network/ftp_mlsd.md) | `(mixed $ftp, string $directory): array|false` | `array|false` | ✓ | ✓ |
| [`ftp_nb_continue()`](./network/ftp_nb_continue.md) | `(mixed $ftp): int` | `int` | ✓ | ✓ |
| [`ftp_nb_fget()`](./network/ftp_nb_fget.md) | `(mixed $ftp, mixed $stream, string $remote_filename, int $mode = FTP_BINARY, int $offset = 0): int` | `int` | ✓ | ✓ |
| [`ftp_nb_fput()`](./network/ftp_nb_fput.md) | `(mixed $ftp, string $remote_filename, mixed $stream, int $mode = FTP_BINARY, int $offset = 0): int` | `int` | ✓ | ✓ |
| [`ftp_nb_get()`](./network/ftp_nb_get.md) | `(mixed $ftp, string $local_filename, string $remote_filename, int $mode = FTP_BINARY, int $offset = 0): int|false` | `int|false` | ✓ | ✓ |
| [`ftp_nb_put()`](./network/ftp_nb_put.md) | `(mixed $ftp, string $remote_filename, string $local_filename, int $mode = FTP_BINARY, int $offset = 0): int|false` | `int|false` | ✓ | ✓ |
| [`ftp_nlist()`](./network/ftp_nlist.md) | `(mixed $ftp, string $directory): array|false` | `array|false` | ✓ | ✓ |
| [`ftp_pasv()`](./network/ftp_pasv.md) | `(mixed $ftp, bool $enable): bool` | `bool` | ✓ | ✓ |
| [`ftp_put()`](./network/ftp_put.md) | `(mixed $ftp, string $remote_filename, string $local_filename, int $mode = FTP_BINARY, int $offset = 0): bool` | `bool` | ✓ | ✓ |
| [`ftp_pwd()`](./network/ftp_pwd.md) | `(mixed $ftp): string|false` | `string|false` | ✓ | ✓ |
| [`ftp_quit()`](./network/ftp_quit.md) | `(mixed $ftp): bool` | `bool` | ✓ | ✓ |
| [`ftp_raw()`](./network/ftp_raw.md) | `(mixed $ftp, string $command): ?array` | `?array` | ✓ | ✓ |
| [`ftp_rawlist()`](./network/ftp_rawlist.md) | `(mixed $ftp, string $directory, bool $recursive = false): array|false` | `array|false` | ✓ | ✓ |
| [`ftp_rename()`](./network/ftp_rename.md) | `(mixed $ftp, string $from, string $to): bool` | `bool` | ✓ | ✓ |
| [`ftp_rmdir()`](./network/ftp_rmdir.md) | `(mixed $ftp, string $directory): bool` | `bool` | ✓ | ✓ |
| [`ftp_set_option()`](./network/ftp_set_option.md) | `(mixed $ftp, int $option, mixed $value): bool` | `bool` | ✓ | ✓ |
| [`ftp_site()`](./network/ftp_site.md) | `(mixed $ftp, string $command): bool` | `bool` | ✓ | ✓ |
| [`ftp_size()`](./network/ftp_size.md) | `(mixed $ftp, string $filename): int` | `int` | ✓ | ✓ |
| [`ftp_ssl_connect()`](./network/ftp_ssl_connect.md) | `(string $hostname, int $port = 21, int $timeout = 90): mixed` | `mixed` | ✓ | ✓ |
| [`ftp_systype()`](./network/ftp_systype.md) | `(mixed $ftp): string|false` | `string|false` | ✓ | ✓ |
