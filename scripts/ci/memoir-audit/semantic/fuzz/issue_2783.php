<?php
function leaf(mixed $path): void { echo basename($path), "|"; }
for ($i = 0; $i < 8; $i++) {
    leaf("dir/file");
    leaf("file");
}
