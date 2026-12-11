<?php
// A private queue carries a job and its priority as one serialized message.
$queue = msg_get_queue(0, 0600);
if ($queue === false) exit(1);
try {
    msg_set_queue($queue, ["msg_perm.mode" => 0600]);
    if (!msg_send($queue, 2, ["job" => "index"])) exit(1);
    $type = 0;
    $job = null;
    if (msg_receive($queue, 0, $type, 4096, $job, true, MSG_IPC_NOWAIT)) {
        echo $type, " ", $job["job"], "\n";
    }
} finally {
    msg_remove_queue($queue);
}
