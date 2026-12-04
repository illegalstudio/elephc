<?php
class LastAliasStream {
    public mixed $context;
    public function stream_open(string $path, string $mode, int $options): bool { return true; }
    public function stream_close(): void { echo "close|"; }
    public function __destruct() { echo "drop|"; }
}
stream_wrapper_register("lastalias", LastAliasStream::class);
for ($i = 0; $i < 3; $i++) {
    $stream = fopen("lastalias://data", "r");
    $alias = $stream;
    unset($stream);
    echo "still-open|";
    unset($alias);
    echo "after|";
}
