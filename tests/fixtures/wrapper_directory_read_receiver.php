<?php
class ReentrantDirectoryRead {
    public mixed $context;
    public string $entry = "";
    public function dir_opendir(string $path, int $options): bool {
        $this->entry = strtoupper("entry");
        return true;
    }
    public function dir_readdir(): string {
        global $directory;
        echo "before|";
        closedir($directory);
        echo "after|";
        return $this->entry;
    }
    public function dir_closedir(): bool { echo "close|"; return true; }
    public function __destruct() { echo "drop|"; }
}
stream_wrapper_register("readdirlifetime", ReentrantDirectoryRead::class);
for ($i = 0; $i < 3; $i++) {
    $directory = opendir("readdirlifetime://data");
    echo readdir($directory), "|";
    unset($directory);
}
