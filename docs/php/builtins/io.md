---
title: "IO builtins"
description: "Builtins in the IO category."
sidebar:
  order: 109
---

## IO builtins

| Function | Signature | Returns | AOT | eval() |
|---|---|---|:-:|:-:|
| [`closedir()`](./io/closedir.md) | `(resource $dir_handle = null): void` | `void` | ✓ | ✓ |
| [`dir()`](./io/dir.md) | `(string $directory, mixed $context = null): mixed` | `mixed` | ✓ | - |
| [`diskfreespace()`](./io/diskfreespace.md) | `(string $directory): mixed` | `mixed` | ✓ | ✓ |
| [`fclose()`](./io/fclose.md) | `(resource $stream): bool` | `bool` | ✓ | ✓ |
| [`fdatasync()`](./io/fdatasync.md) | `(resource $stream): bool` | `bool` | ✓ | ✓ |
| [`feof()`](./io/feof.md) | `(resource $stream): bool` | `bool` | ✓ | ✓ |
| [`fflush()`](./io/fflush.md) | `(resource $stream): bool` | `bool` | ✓ | ✓ |
| [`fgetc()`](./io/fgetc.md) | `(resource $stream): mixed` | `mixed` | ✓ | ✓ |
| [`fgetcsv()`](./io/fgetcsv.md) | `(resource $stream, ?int $length = null, string $separator = ',', string $enclosure = '"', string $escape = '\\'): mixed` | `mixed` | ✓ | ✓ |
| [`fgets()`](./io/fgets.md) | `(resource $stream, mixed $length = null): mixed` | `mixed` | ✓ | ✓ |
| [`file()`](./io/file.md) | `(string $filename, int $flags = 0, mixed $context = null): mixed` | `mixed` | ✓ | ✓ |
| [`file_get_contents()`](./io/file_get_contents.md) | `(string $filename, bool $use_include_path = false, mixed $context = null, int $offset = 0, int $length = null): mixed` | `mixed` | ✓ | ✓ |
| [`file_put_contents()`](./io/file_put_contents.md) | `(string $filename, mixed $data, int $flags = 0, mixed $context = null): mixed` | `mixed` | ✓ | ✓ |
| [`finfo_buffer()`](./io/finfo_buffer.md) | `(finfo $finfo, string $string, int $flags = 0, ?resource $context = null): string|false` | `string|false` | ✓ | ✓ |
| [`finfo_close()`](./io/finfo_close.md) | `(finfo $finfo): bool` | `bool` | ✓ | ✓ |
| [`finfo_file()`](./io/finfo_file.md) | `(finfo $finfo, string $filename, int $flags = 0, ?resource $context = null): string|false` | `string|false` | ✓ | ✓ |
| [`finfo_open()`](./io/finfo_open.md) | `(int $flags = 0, ?string $magic_database = null): finfo|false` | `finfo|false` | ✓ | ✓ |
| [`finfo_set_flags()`](./io/finfo_set_flags.md) | `(finfo $finfo, int $flags): bool` | `bool` | ✓ | ✓ |
| [`flock()`](./io/flock.md) | `(resource $stream, int $operation, bool &$would_block = null): bool` | `bool` | ✓ | ✓ |
| [`fopen()`](./io/fopen.md) | `(string $filename, string $mode, bool $use_include_path = false, mixed $context = null): mixed` | `mixed` | ✓ | ✓ |
| [`fpassthru()`](./io/fpassthru.md) | `(resource $stream): int` | `int` | ✓ | ✓ |
| [`fprintf()`](./io/fprintf.md) | `(resource $stream, string $format, ...$values): int` | `int` | ✓ | ✓ |
| [`fputcsv()`](./io/fputcsv.md) | `(resource $stream, array $fields, string $separator = ',', string $enclosure = '"', string $escape = '\\', string $eol = "\n"): int` | `int` | ✓ | ✓ |
| [`fputs()`](./io/fputs.md) | `(mixed $stream, string $data, mixed $length = null): mixed` | `mixed` | ✓ | ✓ |
| [`fread()`](./io/fread.md) | `(resource $stream, int $length): mixed` | `mixed` | ✓ | ✓ |
| [`fscanf()`](./io/fscanf.md) | `(resource $stream, string $format, ...$vars): mixed` | `mixed` | ✓ | ✓ |
| [`fseek()`](./io/fseek.md) | `(resource $stream, int $offset, int $whence = 0): int` | `int` | ✓ | ✓ |
| [`fstat()`](./io/fstat.md) | `(resource $stream): mixed` | `mixed` | ✓ | ✓ |
| [`fsync()`](./io/fsync.md) | `(resource $stream): bool` | `bool` | ✓ | ✓ |
| [`ftell()`](./io/ftell.md) | `(resource $stream): int` | `int` | ✓ | ✓ |
| [`ftok()`](./io/ftok.md) | `(string $filename, string $project_id): int` | `int` | ✓ | ✓ |
| [`ftruncate()`](./io/ftruncate.md) | `(resource $stream, int $size): bool` | `bool` | ✓ | ✓ |
| [`fwrite()`](./io/fwrite.md) | `(resource $stream, string $data, mixed $length = null): mixed` | `mixed` | ✓ | ✓ |
| [`gethostbyaddr()`](./io/gethostbyaddr.md) | `(string $ip): mixed` | `mixed` | ✓ | ✓ |
| [`gethostbyname()`](./io/gethostbyname.md) | `(string $hostname): string` | `string` | ✓ | ✓ |
| [`gethostname()`](./io/gethostname.md) | `(): string` | `string` | ✓ | ✓ |
| [`getprotobyname()`](./io/getprotobyname.md) | `(string $protocol): mixed` | `mixed` | ✓ | ✓ |
| [`getprotobynumber()`](./io/getprotobynumber.md) | `(int $protocol): mixed` | `mixed` | ✓ | ✓ |
| [`getservbyname()`](./io/getservbyname.md) | `(string $service, string $protocol): mixed` | `mixed` | ✓ | ✓ |
| [`getservbyport()`](./io/getservbyport.md) | `(int $port, string $protocol): mixed` | `mixed` | ✓ | ✓ |
| [`gzclose()`](./io/gzclose.md) | `(mixed $stream): bool` | `bool` | ✓ | - |
| [`gzeof()`](./io/gzeof.md) | `(mixed $stream): bool` | `bool` | ✓ | - |
| [`gzfile()`](./io/gzfile.md) | `(string $filename, int $use_include_path = 0): mixed` | `mixed` | ✓ | - |
| [`gzgetc()`](./io/gzgetc.md) | `(mixed $stream): mixed` | `mixed` | ✓ | - |
| [`gzgets()`](./io/gzgets.md) | `(mixed $stream, int $length = null): mixed` | `mixed` | ✓ | - |
| [`gzopen()`](./io/gzopen.md) | `(string $filename, string $mode, int $use_include_path = 0): mixed` | `mixed` | ✓ | - |
| [`gzpassthru()`](./io/gzpassthru.md) | `(mixed $stream): int` | `int` | ✓ | - |
| [`gzputs()`](./io/gzputs.md) | `(mixed $stream, string $data, int $length = null): mixed` | `mixed` | ✓ | - |
| [`gzread()`](./io/gzread.md) | `(mixed $stream, int $length): mixed` | `mixed` | ✓ | - |
| [`gzrewind()`](./io/gzrewind.md) | `(mixed $stream): bool` | `bool` | ✓ | - |
| [`gzseek()`](./io/gzseek.md) | `(mixed $stream, int $offset, int $whence = 0): int` | `int` | ✓ | - |
| [`gztell()`](./io/gztell.md) | `(mixed $stream): mixed` | `mixed` | ✓ | - |
| [`gzwrite()`](./io/gzwrite.md) | `(mixed $stream, string $data, int $length = null): mixed` | `mixed` | ✓ | - |
| [`hash_file()`](./io/hash_file.md) | `(string $algo, string $filename, bool $binary = false, array $options = []): mixed` | `mixed` | ✓ | ✓ |
| [`hash_hmac_file()`](./io/hash_hmac_file.md) | `(string $algo, string $filename, string $key, bool $binary = false): string|false` | `string|false` | ✓ | ✓ |
| [`hash_update_file()`](./io/hash_update_file.md) | `(HashContext $context, string $filename, $stream_context = null): bool` | `bool` | ✓ | ✓ |
| [`hash_update_stream()`](./io/hash_update_stream.md) | `(HashContext $context, $stream, int $length = -1): int` | `int` | ✓ | ✓ |
| [`http_clear_last_response_headers()`](./io/http_clear_last_response_headers.md) | `(): void` | `void` | ✓ | - |
| [`http_get_last_response_headers()`](./io/http_get_last_response_headers.md) | `(): mixed` | `mixed` | ✓ | - |
| [`md5_file()`](./io/md5_file.md) | `(string $filename, bool $binary = false): string|false` | `string|false` | ✓ | ✓ |
| [`mime_content_type()`](./io/mime_content_type.md) | `(string|resource $filename): string|false` | `string|false` | ✓ | ✓ |
| [`msg_get_queue()`](./io/msg_get_queue.md) | `(int $key, int $permissions = 438): SysvMessageQueue|false` | `SysvMessageQueue|false` | ✓ | ✓ |
| [`msg_queue_exists()`](./io/msg_queue_exists.md) | `(int $key): bool` | `bool` | ✓ | ✓ |
| [`msg_receive()`](./io/msg_receive.md) | `(SysvMessageQueue $queue, int $desired_message_type, &$received_message_type, int $max_message_size, mixed &$message, bool $unserialize = true, int $flags = 0, &$error_code = null): bool` | `bool` | ✓ | ✓ |
| [`msg_remove_queue()`](./io/msg_remove_queue.md) | `(SysvMessageQueue $queue): bool` | `bool` | ✓ | ✓ |
| [`msg_send()`](./io/msg_send.md) | `(SysvMessageQueue $queue, int $message_type, mixed $message, bool $serialize = true, bool $blocking = true, &$error_code = null): bool` | `bool` | ✓ | ✓ |
| [`msg_set_queue()`](./io/msg_set_queue.md) | `(SysvMessageQueue $queue, array $data): bool` | `bool` | ✓ | ✓ |
| [`msg_stat_queue()`](./io/msg_stat_queue.md) | `(SysvMessageQueue $queue): array|false` | `array|false` | ✓ | ✓ |
| [`ob_clean()`](./io/ob_clean.md) | `(): bool` | `bool` | ✓ | ✓ |
| [`ob_end_clean()`](./io/ob_end_clean.md) | `(): bool` | `bool` | ✓ | ✓ |
| [`ob_end_flush()`](./io/ob_end_flush.md) | `(): bool` | `bool` | ✓ | ✓ |
| [`ob_flush()`](./io/ob_flush.md) | `(): bool` | `bool` | ✓ | ✓ |
| [`ob_get_clean()`](./io/ob_get_clean.md) | `(): mixed` | `mixed` | ✓ | ✓ |
| [`ob_get_contents()`](./io/ob_get_contents.md) | `(): mixed` | `mixed` | ✓ | ✓ |
| [`ob_get_flush()`](./io/ob_get_flush.md) | `(): mixed` | `mixed` | ✓ | ✓ |
| [`ob_get_length()`](./io/ob_get_length.md) | `(): mixed` | `mixed` | ✓ | ✓ |
| [`ob_get_level()`](./io/ob_get_level.md) | `(): int` | `int` | ✓ | ✓ |
| [`ob_get_status()`](./io/ob_get_status.md) | `(bool $full_status = false): array` | `array` | ✓ | ✓ |
| [`ob_implicit_flush()`](./io/ob_implicit_flush.md) | `(bool $enable = true): bool` | `bool` | ✓ | ✓ |
| [`ob_list_handlers()`](./io/ob_list_handlers.md) | `(): array` | `array` | ✓ | ✓ |
| [`ob_start()`](./io/ob_start.md) | `(mixed $callback = null, int $chunk_size = 0, int $flags = 112): bool` | `bool` | ✓ | ✓ |
| [`opendir()`](./io/opendir.md) | `(string $directory, mixed $context = null): mixed` | `mixed` | ✓ | ✓ |
| [`readdir()`](./io/readdir.md) | `(resource $dir_handle = null): mixed` | `mixed` | ✓ | ✓ |
| [`readgzfile()`](./io/readgzfile.md) | `(string $filename, int $use_include_path = 0): mixed` | `mixed` | ✓ | - |
| [`readline()`](./io/readline.md) | `(?string $prompt = null): string|false` | `string|false` | ✓ | ✓ |
| [`readline_add_history()`](./io/readline_add_history.md) | `(string $prompt): bool` | `bool` | ✓ | ✓ |
| [`readline_callback_handler_install()`](./io/readline_callback_handler_install.md) | `(string $prompt, mixed $callback): bool` | `bool` | ✓ | ✓ |
| [`readline_callback_handler_remove()`](./io/readline_callback_handler_remove.md) | `(): bool` | `bool` | ✓ | ✓ |
| [`readline_callback_read_char()`](./io/readline_callback_read_char.md) | `(): void` | `void` | ✓ | ✓ |
| [`readline_clear_history()`](./io/readline_clear_history.md) | `(): bool` | `bool` | ✓ | ✓ |
| [`readline_completion_function()`](./io/readline_completion_function.md) | `(mixed $callback): bool` | `bool` | ✓ | ✓ |
| [`readline_info()`](./io/readline_info.md) | `(?string $var_name = null, $value = null): mixed` | `mixed` | ✓ | ✓ |
| [`readline_list_history()`](./io/readline_list_history.md) | `(): array` | `array` | ✓ | ✓ |
| [`readline_on_new_line()`](./io/readline_on_new_line.md) | `(): void` | `void` | ✓ | ✓ |
| [`readline_read_history()`](./io/readline_read_history.md) | `(?string $filename = null): bool` | `bool` | ✓ | ✓ |
| [`readline_redisplay()`](./io/readline_redisplay.md) | `(): void` | `void` | ✓ | ✓ |
| [`readline_write_history()`](./io/readline_write_history.md) | `(?string $filename = null): bool` | `bool` | ✓ | ✓ |
| [`rewind()`](./io/rewind.md) | `(resource $stream): bool` | `bool` | ✓ | ✓ |
| [`rewinddir()`](./io/rewinddir.md) | `(resource $dir_handle = null): void` | `void` | ✓ | ✓ |
| [`sem_acquire()`](./io/sem_acquire.md) | `(SysvSemaphore $semaphore, bool $non_blocking = false): bool` | `bool` | ✓ | ✓ |
| [`sem_get()`](./io/sem_get.md) | `(int $key, int $max_acquire = 1, int $permissions = 438, bool $auto_release = true): SysvSemaphore|false` | `SysvSemaphore|false` | ✓ | ✓ |
| [`sem_release()`](./io/sem_release.md) | `(SysvSemaphore $semaphore): bool` | `bool` | ✓ | ✓ |
| [`sem_remove()`](./io/sem_remove.md) | `(SysvSemaphore $semaphore): bool` | `bool` | ✓ | ✓ |
| [`set_file_buffer()`](./io/set_file_buffer.md) | `(mixed $stream, int $size): int` | `int` | ✓ | ✓ |
| [`sha1_file()`](./io/sha1_file.md) | `(string $filename, bool $binary = false): string|false` | `string|false` | ✓ | ✓ |
| [`shm_attach()`](./io/shm_attach.md) | `(int $key, ?int $size = null, int $permissions = 438): SysvSharedMemory|false` | `SysvSharedMemory|false` | ✓ | ✓ |
| [`shm_detach()`](./io/shm_detach.md) | `(SysvSharedMemory $shm): bool` | `bool` | ✓ | ✓ |
| [`shm_get_var()`](./io/shm_get_var.md) | `(SysvSharedMemory $shm, int $key): mixed` | `mixed` | ✓ | ✓ |
| [`shm_has_var()`](./io/shm_has_var.md) | `(SysvSharedMemory $shm, int $key): bool` | `bool` | ✓ | ✓ |
| [`shm_put_var()`](./io/shm_put_var.md) | `(SysvSharedMemory $shm, int $key, mixed $value): bool` | `bool` | ✓ | ✓ |
| [`shm_remove()`](./io/shm_remove.md) | `(SysvSharedMemory $shm): bool` | `bool` | ✓ | ✓ |
| [`shm_remove_var()`](./io/shm_remove_var.md) | `(SysvSharedMemory $shm, int $key): bool` | `bool` | ✓ | ✓ |
| [`socket_get_status()`](./io/socket_get_status.md) | `(mixed $stream): mixed` | `mixed` | ✓ | ✓ |
| [`socket_set_block()`](./io/socket_set_block.md) | `(mixed $stream, bool $enable): bool` | `bool` | ✓ | ✓ |
| [`socket_set_blocking()`](./io/socket_set_blocking.md) | `(mixed $stream, bool $enable): bool` | `bool` | ✓ | ✓ |
| [`socket_set_timeout()`](./io/socket_set_timeout.md) | `(mixed $stream, int $seconds, int $microseconds = 0): bool` | `bool` | ✓ | ✓ |
| [`stream_bucket_make_writeable()`](./io/stream_bucket_make_writeable.md) | `(mixed $brigade): mixed` | `mixed` | ✓ | ✓ |
| [`stream_bucket_new()`](./io/stream_bucket_new.md) | `(resource $stream, string $buffer): mixed` | `mixed` | ✓ | ✓ |
| [`stream_context_create()`](./io/stream_context_create.md) | `(array $options = null, array $params = null): mixed` | `mixed` | ✓ | ✓ |
| [`stream_context_get_default()`](./io/stream_context_get_default.md) | `(array $options = null): mixed` | `mixed` | ✓ | ✓ |
| [`stream_context_get_options()`](./io/stream_context_get_options.md) | `(resource $stream_or_context): array` | `array` | ✓ | ✓ |
| [`stream_context_get_params()`](./io/stream_context_get_params.md) | `(resource $context): array` | `array` | ✓ | ✓ |
| [`stream_context_set_default()`](./io/stream_context_set_default.md) | `(array $options): mixed` | `mixed` | ✓ | ✓ |
| [`stream_context_set_option()`](./io/stream_context_set_option.md) | `(resource $context, string $wrapper_or_options, ?string $option_name = null, mixed $value = null): bool` | `bool` | ✓ | ✓ |
| [`stream_context_set_options()`](./io/stream_context_set_options.md) | `(mixed $context, mixed $options): bool` | `bool` | ✓ | ✓ |
| [`stream_context_set_params()`](./io/stream_context_set_params.md) | `(resource $context, array $params): bool` | `bool` | ✓ | ✓ |
| [`stream_copy_to_stream()`](./io/stream_copy_to_stream.md) | `(resource $from, resource $to, ?int $length = null, int $offset = 0): mixed` | `mixed` | ✓ | ✓ |
| [`stream_filter_register()`](./io/stream_filter_register.md) | `(string $filter_name, string $class): bool` | `bool` | ✓ | ✓ |
| [`stream_filter_remove()`](./io/stream_filter_remove.md) | `(resource $stream_filter): bool` | `bool` | ✓ | ✓ |
| [`stream_get_contents()`](./io/stream_get_contents.md) | `(resource $stream, ?int $length = null, int $offset = -1): mixed` | `mixed` | ✓ | ✓ |
| [`stream_get_filters()`](./io/stream_get_filters.md) | `(): array` | `array` | ✓ | ✓ |
| [`stream_get_line()`](./io/stream_get_line.md) | `(resource $stream, int $length, string $ending = ''): mixed` | `mixed` | ✓ | ✓ |
| [`stream_get_meta_data()`](./io/stream_get_meta_data.md) | `(resource $stream): array` | `array` | ✓ | ✓ |
| [`stream_get_transports()`](./io/stream_get_transports.md) | `(): array` | `array` | ✓ | ✓ |
| [`stream_get_wrappers()`](./io/stream_get_wrappers.md) | `(): array` | `array` | ✓ | ✓ |
| [`stream_is_local()`](./io/stream_is_local.md) | `(resource $stream): bool` | `bool` | ✓ | ✓ |
| [`stream_isatty()`](./io/stream_isatty.md) | `(resource $stream): bool` | `bool` | ✓ | ✓ |
| [`stream_register_wrapper()`](./io/stream_register_wrapper.md) | `(string $protocol, string $class, int $flags = 0): bool` | `bool` | ✓ | ✓ |
| [`stream_resolve_include_path()`](./io/stream_resolve_include_path.md) | `(string $filename): mixed` | `mixed` | ✓ | ✓ |
| [`stream_select()`](./io/stream_select.md) | `(array &$read, array &$write, array &$except, ?int $seconds, int $microseconds = null): mixed` | `mixed` | ✓ | ✓ |
| [`stream_set_blocking()`](./io/stream_set_blocking.md) | `(resource $stream, bool $enable): bool` | `bool` | ✓ | ✓ |
| [`stream_set_chunk_size()`](./io/stream_set_chunk_size.md) | `(resource $stream, int $size): int` | `int` | ✓ | ✓ |
| [`stream_set_read_buffer()`](./io/stream_set_read_buffer.md) | `(resource $stream, int $size): int` | `int` | ✓ | ✓ |
| [`stream_set_timeout()`](./io/stream_set_timeout.md) | `(resource $stream, int $seconds, int $microseconds = 0): bool` | `bool` | ✓ | ✓ |
| [`stream_set_write_buffer()`](./io/stream_set_write_buffer.md) | `(resource $stream, int $size): int` | `int` | ✓ | ✓ |
| [`stream_socket_accept()`](./io/stream_socket_accept.md) | `(resource $socket, float $timeout = null, string &$peer_name = null): mixed` | `mixed` | ✓ | ✓ |
| [`stream_socket_client()`](./io/stream_socket_client.md) | `(string $address, mixed &$error_code = null, mixed &$error_message = null, mixed $timeout = null, int $flags = 4, mixed $context = null): mixed` | `mixed` | ✓ | ✓ |
| [`stream_socket_enable_crypto()`](./io/stream_socket_enable_crypto.md) | `(resource $stream, bool $enable, int $crypto_method = null, resource $session_stream = null): mixed` | `mixed` | ✓ | ✓ |
| [`stream_socket_get_name()`](./io/stream_socket_get_name.md) | `(resource $socket, bool $remote): mixed` | `mixed` | ✓ | ✓ |
| [`stream_socket_pair()`](./io/stream_socket_pair.md) | `(int $domain, int $type, int $protocol): mixed` | `mixed` | ✓ | ✓ |
| [`stream_socket_recvfrom()`](./io/stream_socket_recvfrom.md) | `(resource $socket, int $length, int $flags = 0, string &$address = null): mixed` | `mixed` | ✓ | ✓ |
| [`stream_socket_sendto()`](./io/stream_socket_sendto.md) | `(resource $socket, string $data, int $flags = 0, string $address = ''): mixed` | `mixed` | ✓ | ✓ |
| [`stream_socket_server()`](./io/stream_socket_server.md) | `(string $address, mixed &$error_code = null, mixed &$error_message = null, int $flags = 12, mixed $context = null): mixed` | `mixed` | ✓ | ✓ |
| [`stream_socket_shutdown()`](./io/stream_socket_shutdown.md) | `(resource $stream, int $mode): bool` | `bool` | ✓ | ✓ |
| [`stream_supports_lock()`](./io/stream_supports_lock.md) | `(resource $stream): bool` | `bool` | ✓ | ✓ |
| [`stream_wrapper_register()`](./io/stream_wrapper_register.md) | `(string $protocol, string $class, int $flags = 0): bool` | `bool` | ✓ | ✓ |
| [`stream_wrapper_restore()`](./io/stream_wrapper_restore.md) | `(string $protocol): bool` | `bool` | ✓ | ✓ |
| [`stream_wrapper_unregister()`](./io/stream_wrapper_unregister.md) | `(string $protocol): bool` | `bool` | ✓ | ✓ |
| [`vfprintf()`](./io/vfprintf.md) | `(resource $stream, string $format, array $values): int` | `int` | ✓ | ✓ |
| [`zip_close()`](./io/zip_close.md) | `(mixed $zip): void` | `void` | ✓ | - |
| [`zip_entry_close()`](./io/zip_entry_close.md) | `(mixed $zip_entry): bool` | `bool` | ✓ | - |
| [`zip_entry_compressedsize()`](./io/zip_entry_compressedsize.md) | `(mixed $zip_entry): int|false` | `int|false` | ✓ | - |
| [`zip_entry_compressionmethod()`](./io/zip_entry_compressionmethod.md) | `(mixed $zip_entry): string|false` | `string|false` | ✓ | - |
| [`zip_entry_filesize()`](./io/zip_entry_filesize.md) | `(mixed $zip_entry): int|false` | `int|false` | ✓ | - |
| [`zip_entry_name()`](./io/zip_entry_name.md) | `(mixed $zip_entry): string|false` | `string|false` | ✓ | - |
| [`zip_entry_open()`](./io/zip_entry_open.md) | `(mixed $zip_dp, mixed $zip_entry, string $mode = 'rb'): bool` | `bool` | ✓ | - |
| [`zip_entry_read()`](./io/zip_entry_read.md) | `(mixed $zip_entry, int $len = 1024): string|false` | `string|false` | ✓ | - |
| [`zip_open()`](./io/zip_open.md) | `(string $filename): mixed` | `mixed` | ✓ | - |
| [`zip_read()`](./io/zip_read.md) | `(mixed $zip): mixed` | `mixed` | ✓ | - |
