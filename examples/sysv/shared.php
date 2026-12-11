<?php
// Cooperating processes use the same path and one-byte project ID to open the store.
function publishStatus(SysvSharedMemory $store, SysvSemaphore $lock): void {
    if (!sem_acquire($lock)) return;
    try {
        shm_put_var($store, 1, ["status" => "ready"]);
        $job = shm_get_var($store, 1);
        echo $job["status"], "\n";
    } finally {
        sem_release($lock);
    }
}

$path = tempnam(sys_get_temp_dir(), "ipc");
if ($path === false) exit(1);
$key = ftok($path, "S");
if ($key === -1) {
    unlink($path);
    exit(1);
}

$lock = sem_get($key, 1, 0600);
$store = shm_attach($key, 4096, 0600);
try {
    if ($lock !== false && $store !== false) publishStatus($store, $lock);
} finally {
    if ($store !== false) {
        shm_remove($store);
        shm_detach($store);
    }
    if ($lock !== false) sem_remove($lock);
    unlink($path);
}
