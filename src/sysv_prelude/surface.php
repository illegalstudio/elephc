<?php
extern "elephc_sysv" {
    function __elephc_unserialize_wire_is_valid(string $bytes, int $length): int;
    function elephc_sysv_error_message(int $error): string;
    function elephc_sysv_ftok(string $path, int $project, string $roots): int;
    function elephc_sysv_queue(int $key, int $permissions): int;
    function elephc_sysv_queue_remove(int $id): int;
    function elephc_sysv_send(int $id, int $type, string $data, int $size, int $blocking): int;
    function elephc_sysv_receive(int $id, int $type, int $size, int $flags): int;
    function elephc_sysv_message_type(): int;
    function elephc_sysv_output(): ptr;
    function elephc_sysv_stat(int $id): int;
    function elephc_sysv_field(int $field): int;
    function elephc_sysv_set(int $id, int $mask, int $uid, int $gid, int $mode, int $bytes): int;
    function elephc_sysv_sem_get(int $key, int $max, int $permissions): int;
    function elephc_sysv_sem_op(int $id, int $delta, int $nowait): int;
    function elephc_sysv_sem_remove(int $id): int;
    function elephc_sysv_sem_close(int $id, int $count): void;
    function elephc_sysv_attach(int $key, int $size, int $permissions): int;
    function elephc_sysv_shm(int $handle, int $key, int $operation, string $data, int $len): int;
    function elephc_sysv_shm_close(int $handle, int $remove): int;
}

function ftok(string $filename, string $project_id): int {
    if (strlen($project_id) != 1) throw new ValueError("ftok(): project_id must be a single character");
    if (strlen($filename) == 0 || strpos($filename, "\0") !== false) throw new ValueError("ftok(): invalid filename");
    $key = elephc_sysv_ftok($filename, ord($project_id), __elephc_sysv_basedir());
    if ($key === -1) __elephc_builtin_warning("ftok(): failed to derive IPC key");
    return $key;
}

final class SysvMessageQueue {
    private int $id;
    private function __construct(int $id) { $this->id = $id; }
    private function __clone() {}
    public static function __elephcOpen(int $id): SysvMessageQueue { return new SysvMessageQueue($id); }
    public function __elephcId(): int { return $this->id; }
}

function msg_get_queue(int $key, int $permissions = 0666): SysvMessageQueue|false {
    $id = elephc_sysv_queue($key, $permissions);
    if ($id < 0) {
        __elephc_builtin_warning("msg_get_queue(): failed to open message queue");
        return false;
    }
    return SysvMessageQueue::__elephcOpen($id);
}
function msg_queue_exists(int $key): bool { return elephc_sysv_queue($key, -1) >= 0; }
function msg_remove_queue(SysvMessageQueue $queue): bool { return elephc_sysv_queue_remove($queue->__elephcId()) == 0; }

function msg_send(SysvMessageQueue $queue, int $message_type, mixed $message, bool $serialize = true, bool $blocking = true, &$error_code = null): bool {
    if ($serialize) $bytes = serialize($message);
    elseif (is_bool($message)) $bytes = $message ? "1" : "0";
    elseif (is_float($message)) $bytes = sprintf("%F", $message);
    elseif (is_string($message) || is_int($message)) $bytes = (string)$message;
    else throw new TypeError("msg_send(): raw messages must be string, int, float or bool");
    $err = elephc_sysv_send($queue->__elephcId(), $message_type, $bytes, strlen($bytes), (int)$blocking);
    if ($err != 0) {
        __elephc_builtin_warning("msg_send(): msgsnd failed: " . elephc_sysv_error_message($err));
        $error_code = $err;
    }
    return $err == 0;
}
function msg_receive(SysvMessageQueue $queue, int $desired_message_type, &$received_message_type, int $max_message_size, mixed &$message, bool $unserialize = true, int $flags = 0, &$error_code = null): bool {
    if ($max_message_size <= 0) throw new ValueError("msg_receive(): max_message_size must be greater than zero");
    $len = elephc_sysv_receive($queue->__elephcId(), $desired_message_type, $max_message_size, $flags);
    if ($len == -4294967296) {
        __elephc_builtin_warning("msg_receive(): MSG_EXCEPT is not supported on your system");
        return false;
    }
    if ($len < 0) {
        $error_code = -$len;
        $received_message_type = 0;
        $message = false;
        return false;
    }
    $bytes = __elephc_ptr_read_string(elephc_sysv_output(), $len);
    $received_message_type = elephc_sysv_message_type();
    $error_code = 0;
    if ($unserialize) {
        $decoded = false;
        if (__elephc_unserialize_wire_is_valid($bytes, $len)) $decoded = unserialize($bytes);
        if ($decoded === false && !str_starts_with($bytes, "b:0;")) {
            __elephc_builtin_warning("msg_receive(): Message corrupted");
            $message = false;
            return false;
        }
        $message = $decoded;
        return true;
    }
    $message = $bytes;
    return true;
}
function msg_stat_queue(SysvMessageQueue $queue): array|false {
    if (elephc_sysv_stat($queue->__elephcId()) < 0) return false;
    return ["msg_perm.uid" => elephc_sysv_field(0), "msg_perm.gid" => elephc_sysv_field(1),
        "msg_perm.mode" => elephc_sysv_field(2), "msg_stime" => elephc_sysv_field(3),
        "msg_rtime" => elephc_sysv_field(4), "msg_ctime" => elephc_sysv_field(5),
        "msg_qnum" => elephc_sysv_field(6), "msg_qbytes" => elephc_sysv_field(7),
        "msg_lspid" => elephc_sysv_field(8), "msg_lrpid" => elephc_sysv_field(9)];
}
function msg_set_queue(SysvMessageQueue $queue, array $data): bool {
    $mask = (isset($data["msg_perm.uid"]) ? 1 : 0) | (isset($data["msg_perm.gid"]) ? 2 : 0)
          | (isset($data["msg_perm.mode"]) ? 4 : 0) | (isset($data["msg_qbytes"]) ? 8 : 0);
    return elephc_sysv_set($queue->__elephcId(), $mask, (int)($data["msg_perm.uid"] ?? 0),
        (int)($data["msg_perm.gid"] ?? 0), (int)($data["msg_perm.mode"] ?? 0), (int)($data["msg_qbytes"] ?? 0)) == 0;
}

final class SysvSemaphore {
    private int $id;
    private int $key;
    private int $count = 0;
    private bool $auto;
    private function __clone() {}
    private function __construct(int $id, int $key, bool $auto) {
        $this->id = $id;
        $this->key = $key & 0xffffffff;
        $this->auto = $auto;
    }
    public static function __elephcOpen(int $id, int $key, bool $auto): SysvSemaphore { return new SysvSemaphore($id, $key, $auto); }
    public function __elephcAcquire(bool $nowait): bool {
        $error = elephc_sysv_sem_op($this->id, -1, (int)$nowait);
        if ($error != 0) {
            if ($error != MSG_EAGAIN) {
                __elephc_builtin_warning("sem_acquire(): Failed to acquire key 0x" . dechex($this->key) . ": " . elephc_sysv_error_message($error));
            }
            return false;
        }
        $this->count = $this->count + 1;
        return true;
    }
    public function __elephcRelease(): bool {
        if ($this->count == 0) {
            __elephc_builtin_warning("sem_release(): SysV semaphore for key 0x" . dechex($this->key) . " is not currently acquired");
            return false;
        }
        $error = elephc_sysv_sem_op($this->id, 1, 0);
        if ($error != 0) {
            if ($error != MSG_EAGAIN) {
                __elephc_builtin_warning("sem_release(): Failed to release key 0x" . dechex($this->key) . ": " . elephc_sysv_error_message($error));
            }
            return false;
        }
        $this->count = $this->count - 1;
        return true;
    }
    public function __elephcRemove(): bool {
        $error = elephc_sysv_sem_remove($this->id);
        if ($error < 0) {
            __elephc_builtin_warning("sem_remove(): SysV semaphore for key 0x" . dechex($this->key) . " does not (any longer) exist");
            return false;
        }
        if ($error > 0) {
            __elephc_builtin_warning("sem_remove(): Failed for SysV semaphore for key 0x" . dechex($this->key) . ": " . elephc_sysv_error_message($error));
            return false;
        }
        $this->count = -1;
        return true;
    }
    public function __destruct() {
        if ($this->auto && $this->count != -1) {
            elephc_sysv_sem_close($this->id, $this->count);
            $this->count = -1;
        }
    }
}
function sem_get(int $key, int $max_acquire = 1, int $permissions = 0666, bool $auto_release = true): SysvSemaphore|false {
    $id = elephc_sysv_sem_get($key, $max_acquire, $permissions);
    if ($id < 0) {
        __elephc_builtin_warning("sem_get(): failed to open semaphore set");
        return false;
    }
    return SysvSemaphore::__elephcOpen($id, $key, $auto_release);
}
function sem_acquire(SysvSemaphore $semaphore, bool $non_blocking = false): bool { return $semaphore->__elephcAcquire($non_blocking); }
function sem_release(SysvSemaphore $semaphore): bool { return $semaphore->__elephcRelease(); }
function sem_remove(SysvSemaphore $semaphore): bool { return $semaphore->__elephcRemove(); }

final class SysvSharedMemory {
    private int $handle;
    private function __construct(int $handle) { $this->handle = $handle; }
    private function __clone() {}
    public static function __elephcOpen(int $handle): SysvSharedMemory { return new SysvSharedMemory($handle); }
    public function __elephcId(): int {
        if ($this->handle <= 0) throw new Error("Shared memory block has already been destroyed");
        return $this->handle;
    }
    public function __elephcDetach(): bool {
        $rc = elephc_sysv_shm_close($this->__elephcId(), 0);
        $this->handle = 0;
        return $rc == 0;
    }
    public function __destruct() {
        if ($this->handle > 0) $this->__elephcDetach();
    }
}
function shm_attach(int $key, ?int $size = null, int $permissions = 0666): SysvSharedMemory|false {
    $length = $size ?? __elephc_sysv_init_mem();
    if ($length <= 0) throw new ValueError("shm_attach(): size must be greater than zero");
    $handle = elephc_sysv_attach($key, $length, $permissions);
    if ($handle < 0) {
        __elephc_builtin_warning("shm_attach(): failed to attach shared memory");
        return false;
    }
    return SysvSharedMemory::__elephcOpen($handle);
}
function shm_detach(SysvSharedMemory $shm): bool { return $shm->__elephcDetach(); }
function shm_remove(SysvSharedMemory $shm): bool {
    $result = elephc_sysv_shm_close($shm->__elephcId(), 1);
    if ($result > 0) __elephc_builtin_warning(__elephc_ptr_read_string(elephc_sysv_output(), $result));
    return $result == 0;
}
function shm_has_var(SysvSharedMemory $shm, int $key): bool { return elephc_sysv_shm($shm->__elephcId(), $key, 0, "", 0) == 1; }
function shm_get_var(SysvSharedMemory $shm, int $key): mixed {
    $len = elephc_sysv_shm($shm->__elephcId(), $key, 1, "", 0);
    if ($len < 0) {
        __elephc_builtin_warning("shm_get_var(): Variable key " . $key . " doesn't exist");
        return false;
    }
    $bytes = __elephc_ptr_read_string(elephc_sysv_output(), $len);
    $value = false;
    if (__elephc_unserialize_wire_is_valid($bytes, $len)) $value = unserialize($bytes);
    if ($value === false && !str_starts_with($bytes, "b:0;")) {
        __elephc_builtin_warning("shm_get_var(): Variable data in shared memory is corrupted");
    }
    return $value;
}
function shm_put_var(SysvSharedMemory $shm, int $key, mixed $value): bool {
    $bytes = serialize($value);
    if (elephc_sysv_shm($shm->__elephcId(), $key, 3, $bytes, strlen($bytes)) < 0) {
        __elephc_builtin_warning("shm_put_var(): Not enough shared memory left");
        return false;
    }
    return true;
}
function shm_remove_var(SysvSharedMemory $shm, int $key): bool {
    if (elephc_sysv_shm($shm->__elephcId(), $key, 2, "", 0) == 0) return true;
    __elephc_builtin_warning("shm_remove_var(): Variable key " . $key . " doesn't exist");
    return false;
}
