<?php
class ProtectedWrapperOperation {
    public mixed $context;
    public function stream_open(string $path, string $mode, int $options): bool { return true; }
    public function stream_read(int $count): string {
        global $protectedStream;
        echo @fclose($protectedStream) ? "closed-read|" : "blocked-read|";
        throw new Exception("read");
    }
    public function stream_write(string $bytes): int {
        global $protectedStream;
        echo @fclose($protectedStream) ? "closed-write|" : "blocked-write|";
        return strlen($bytes);
    }
    public function stream_seek(int $offset, int $whence): bool {
        global $protectedStream;
        echo @fclose($protectedStream) ? "closed-seek|" : "blocked-seek|";
        return true;
    }
    public function stream_tell(): int { return 64; }
    public function stream_eof(): bool { return true; }
    public function stream_flush(): bool { return true; }
    public function stream_close(): void { echo "close|"; }
    public function __destruct() { echo "drop|"; }
}
stream_wrapper_register("protectedwrapperop", ProtectedWrapperOperation::class);
for ($i = 0; $i < 3; $i++) {
    $protectedStream = fopen("protectedwrapperop://data", "r+");
    try { fread($protectedStream, 2); }
    catch (Exception $e) { echo $e->getMessage(), "|"; }
    echo fwrite($protectedStream, "go"), "|";
    echo fseek($protectedStream, 64), "|";
    echo fclose($protectedStream) ? "ok|" : "bad|";
    unset($protectedStream);
}
