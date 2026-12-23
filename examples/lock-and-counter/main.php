<?php
// Two fopen() modes that avoid a check-then-act race: 'x' creates a file only if it does
// not exist yet (a lock file), and 'c+' opens a file for reading and writing without
// truncating it (a counter that keeps its value between opens).

// The files live in a private directory made for this run: mkdir() fails if the name is already
// taken, so nobody else can plant a file or a symlink at these paths.
$dir = sys_get_temp_dir() . "/elephc-lock-and-counter-" . bin2hex(random_bytes(8));
if (!mkdir($dir, 0700)) {
    echo "cannot create ", $dir, "\n";
    exit(1);
}
$lockFile = $dir . "/run.lock";
$counterFile = $dir . "/run.count";

// 'x' fails (false, with a warning) when the file is already there, so only one process
// can take the lock. file_exists() followed by fopen('w') could let two processes in.
function take_lock(string $path): bool
{
    $h = @fopen($path, "x");
    if ($h === false) {
        return false;
    }
    fwrite($h, "locked\n");
    fclose($h);
    return true;
}

echo "first lock: ", take_lock($lockFile) ? "taken" : "busy", "\n";
echo "second lock: ", take_lock($lockFile) ? "taken" : "busy", "\n";

// 'c+' creates the file if needed but, unlike 'w+', keeps what is already in it.
function bump(string $path): int
{
    $h = fopen($path, "c+");
    $current = (int) fread($h, 32);
    $next = $current + 1;
    rewind($h);
    ftruncate($h, 0);
    fwrite($h, (string) $next);
    fclose($h);
    return $next;
}

for ($run = 0; $run < 3; $run++) {
    echo "counter: ", bump($counterFile), "\n";
}

// stream_get_meta_data() reports the mode string exactly as it was passed to fopen().
$h = fopen($counterFile, "c+");
echo "mode: ", stream_get_meta_data($h)["mode"], ", value: ", fread($h, 32), "\n";
fclose($h);

unlink($lockFile);
echo "after release: ", take_lock($lockFile) ? "taken" : "busy", "\n";

unlink($lockFile);
unlink($counterFile);
rmdir($dir);
