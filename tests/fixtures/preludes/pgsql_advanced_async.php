<?php

function __elephc_pg_sent(int $status): int|bool {
    if ($status === 0) { return true; }
    if ($status === 1) { return 0; }
    return false;
}

function pg_send_query(PgSql\Connection $connection, string $query): int|bool {
    return __elephc_pg_sent(elephc_pg_send($connection->__elephc_handle(), 0, "", $query, ""));
}

function pg_send_query_params(PgSql\Connection $connection, string $query, array $params): int|bool {
    return __elephc_pg_sent(elephc_pg_send($connection->__elephc_handle(), 1, "", $query, __elephc_pg_parameter_frame($params)));
}

function pg_send_prepare(PgSql\Connection $connection, string $statement_name, string $query): int|bool {
    return __elephc_pg_sent(elephc_pg_send($connection->__elephc_handle(), 2, $statement_name, $query, ""));
}

function pg_send_execute(PgSql\Connection $connection, string $statement_name, array $params): int|bool {
    return __elephc_pg_sent(elephc_pg_send($connection->__elephc_handle(), 3, $statement_name, "", __elephc_pg_parameter_frame($params)));
}

function pg_get_result(PgSql\Connection $connection): PgSql\Result|false {
    $id = elephc_pg_next_result($connection->__elephc_handle());
    if ($id === 0) { return false; }
    return PgSql\Result::__elephc_from_handle($id);
}

function pg_get_notify(PgSql\Connection $connection, int $mode = PGSQL_ASSOC): array|false {
    if ($mode < 1 || $mode > 3) {
        throw new ValueError("pg_get_notify(): Argument #2 (\$mode) must be one of PGSQL_ASSOC, PGSQL_NUM, or PGSQL_BOTH");
    }
    $pid = elephc_pg_notify($connection->__elephc_handle());
    if ($pid < 0) { return false; }
    $message = elephc_pg_notify_text(0);
    $payload = elephc_pg_notify_text(1);
    $result = [];
    if ($mode & 2) { $result[0] = $message; $result[1] = $pid; $result[2] = $payload; }
    if ($mode & 1) { $result["message"] = $message; $result["pid"] = $pid; $result["payload"] = $payload; }
    return $result;
}

function pg_get_pid(PgSql\Connection $connection): int {
    return elephc_pg_async_state($connection->__elephc_handle(), 4, 0);
}

function pg_consume_input(PgSql\Connection $connection): bool {
    return elephc_pg_async_state($connection->__elephc_handle(), 0, 0) > 0;
}

function pg_connection_busy(PgSql\Connection $connection): bool {
    return elephc_pg_async_state($connection->__elephc_handle(), 1, 0) > 0;
}

function pg_cancel_query(PgSql\Connection $connection): bool {
    return elephc_pg_async_state($connection->__elephc_handle(), 3, 0) > 0;
}

function pg_flush(PgSql\Connection $connection): int|bool {
    return __elephc_pg_sent(elephc_pg_async_state($connection->__elephc_handle(), 2, 0));
}

function pg_set_chunked_rows_size(PgSql\Connection $connection, int $size): bool {
    if ($size < 1 || $size > 2147483647) {
        throw new ValueError("pg_set_chunked_rows_size(): Argument #2 (\$size) must be between 1 and 2147483647");
    }
    return elephc_pg_async_state($connection->__elephc_handle(), 5, $size) === 1;
}

// The descriptor belongs to libpq. Closing a PHP view must leave the connection open.
final class __ElephcPgSocketStream {
    public $context;
    private int $key = 0;
    private int $ticket = 0;
    private static int $next = 0;
    private static string $pending = "";
    private static array $owners = [];
    private static array $ids = [];

    public static function open(int $key): mixed {
        self::$next = self::$next + 1;
        $ticket = self::$next;
        $path = "elephc-pg-socket://" . $key . "/" . $ticket;
        self::$pending = $path;
        try {
            $stream = fopen($path, "r");
        } finally {
            self::$pending = "";
        }
        if ($stream === false) { return false; }
        $id = get_resource_id($stream);
        self::$owners[$id] = $key;
        self::$ids[$ticket] = $id;
        return $stream;
    }

    public static function descriptor(int $id): int {
        $key = self::$owners[$id] ?? 0;
        if ($key === 0) { return -1; }
        return elephc_pg_async_state($key, 6, 0);
    }

    public function stream_open(string $path, string $_mode, int $_options, ?string &$opened_path): bool {
        if ($path !== self::$pending) { return false; }
        $parts = explode("/", substr($path, 19));
        $this->key = (int)$parts[0];
        $this->ticket = (int)$parts[1];
        return elephc_pg_async_state($this->key, 6, 0) >= 0;
    }

    public function stream_close(): void {
        $id = self::$ids[$this->ticket] ?? 0;
        unset(self::$ids[$this->ticket]);
        unset(self::$owners[$id]);
    }
    public function stream_cast(int $_cast_as): int { return elephc_pg_async_state($this->key, 6, 0); }
    public function stream_eof(): bool { return true; }
    public function stream_read(int $_count) { return false; }
    public function stream_write(string $_data) { return false; }
    public function stream_set_option(int $option, int $arg1, int $_arg2): bool {
        return $option === STREAM_OPTION_BLOCKING && elephc_pg_async_state($this->key, 7, (int)$arg1) === 1;
    }
}

function pg_socket(PgSql\Connection $connection): mixed {
    $key = $connection->__elephc_handle();
    if (elephc_pg_async_state($key, 6, 0) < 0) { return false; }
    if (!in_array("elephc-pg-socket", stream_get_wrappers(), true)) {
        stream_wrapper_register("elephc-pg-socket", "__ElephcPgSocketStream");
    }
    return __ElephcPgSocketStream::open($key);
}

function __elephc_pg_descriptor(mixed $stream, bool $socket_only = false): int {
    if (!is_resource($stream) || get_resource_type($stream) !== "stream") { return -1; }
    $box = __elephc_zval_pack($stream);
    $fd = elephc_pg_descriptor($box, (int)$socket_only);
    __elephc_zval_free($box);
    return $fd;
}

function pg_socket_poll(mixed $socket, int $read, int $write, int $timeout = -1): int {
    $fd = __elephc_pg_descriptor($socket, true);
    if ($fd < 0 && is_resource($socket)) {
        $fd = __ElephcPgSocketStream::descriptor(get_resource_id($socket));
    }
    if ($fd < 0) { throw new TypeError("pg_socket_poll(): Argument #1 (\$socket) invalid resource socket"); }
    return elephc_pg_poll($fd, $read, $write, $timeout);
}

function pg_trace(string $filename, string $mode = "w", ?PgSql\Connection $connection = null, int $trace_mode = 0): bool {
    $conn = __elephc_pg_link($connection, __FUNCTION__);
    if ($trace_mode > 0 && !($trace_mode & 3)) {
        throw new ValueError("pg_trace(): Argument #4 (\$trace_mode) must be PGSQL_TRACE_SUPPRESS_TIMESTAMPS and/or PGSQL_TRACE_REGRESS_MODE");
    }
    $stream = fopen($filename, $mode);
    if ($stream === false) { return false; }
    $fd = __elephc_pg_descriptor($stream);
    $success = $fd >= 0 && elephc_pg_trace($conn->__elephc_handle(), $fd, $trace_mode, $mode) === 1;
    fclose($stream);
    return $success;
}

function pg_untrace(?PgSql\Connection $connection = null): true {
    $conn = __elephc_pg_link($connection, __FUNCTION__);
    elephc_pg_trace($conn->__elephc_handle(), -1, 0, "");
    return true;
}
