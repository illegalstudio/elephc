<?php
class DefaultDirectoryWrapper {
    public mixed $context;
    public string $name = "";
    public int $position = 0;
    public function dir_opendir(string $path, int $options): bool {
        $this->name = strtoupper(substr($path, strlen("lastdirprobe://")));
        return true;
    }
    public function dir_readdir(): string {
        $this->position++;
        return $this->name . $this->position;
    }
    public function dir_rewinddir(): bool { $this->position = 0; echo "rewind|"; return true; }
    public function dir_closedir(): bool { echo "close:", $this->name, "|"; return true; }
    public function __destruct() { echo "drop:", $this->name, "|"; }
}
stream_wrapper_register("lastdirprobe", DefaultDirectoryWrapper::class);
$first = opendir("lastdirprobe://a");
echo @readdir(), "|";
$second = opendir("lastdirprobe://b");
unset($second);
echo @readdir(), "|";
@rewinddir();
echo @readdir(null), "|";
unset($first);
$third = opendir("lastdirprobe://c");
unset($third);
@closedir(null);
try { @readdir(); } catch (TypeError $e) { echo $e->getMessage(), "|"; unset($e); }
$shutdown = opendir("lastdirprobe://d");
unset($shutdown);
echo "end|";
