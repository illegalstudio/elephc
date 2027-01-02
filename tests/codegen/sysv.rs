//! Purpose: exercise host System V IPC through PHP and the native bridge.
//! Called from: the extension codegen test binary.
//! Key details: every test owns private kernel objects and removes them before asserting.

use crate::support::*;

/// Exercises binary and serialized messages, reference outputs and an empty nonblocking queue.
#[test]
fn test_sysv_message_queue_round_trip() {
    let output = compile_and_run(r#"<?php
        $q = \MSG_GET_QUEUE(0, 0600);
        if ($q === false) exit(1);
        $type = 0;
        $error = 0;
        $message = null;
        try {
            msg_set_queue($q, ["msg_perm.mode" => 0600]);
            $stats = msg_stat_queue($q);
            echo ($stats["msg_perm.mode"] & 0777), ":";
            echo (int)msg_send($q, 7, "a\0b", false), ":";
            echo (int)msg_receive($q, 0, $type, 64, $message, false, MSG_IPC_NOWAIT, $error);
            echo ":", $type, ":", bin2hex($message), ":", $error, "\n";
            msg_send($q, 3, [17, 23]);
            msg_receive($q, 3, $type, 128, $message, true, MSG_IPC_NOWAIT, $error);
            echo serialize($message), "\n";
            echo (int)msg_receive($q, 0, $type, 64, $message, false, MSG_IPC_NOWAIT, $error);
            echo ":", $type, ":", (int)($message === false), ":", (int)($error === MSG_ENOMSG);
            msg_send($q, 2, "abcdef", false);
            msg_send($q, 1, "123456", false);
            if (PHP_OS_FAMILY === "Linux") {
                msg_receive($q, 2, $type, 3, $message, false, MSG_IPC_NOWAIT | MSG_EXCEPT | MSG_NOERROR);
                echo ":", $type, ":", $message;
            } else {
                $message = "unchanged";
                echo ":", (int)@msg_receive($q, 2, $type, 3, $message, false, MSG_IPC_NOWAIT | MSG_EXCEPT);
                echo ":", $message;
            }
        } finally { msg_remove_queue($q); }
    "#);
    let suffix = if cfg!(target_os = "linux") { ":1:123" } else { ":0:unchanged" };
    assert_eq!(output, format!("384:1:1:7:610062:0\na:2:{{i:0;i:17;i:1;i:23;}}\n0:0:1:1{suffix}"));
}

/// Holds a semaphore around a shared-memory update and checks nonblocking contention.
#[test]
fn test_sysv_shared_memory_and_semaphore() {
    let output = compile_and_run(r#"<?php
        $sem = sem_get(0, 1, 0600);
        $shm = shm_attach(0, 4096, 0600);
        if ($sem === false || $shm === false) exit(1);
        try {
            echo (int)sem_acquire($sem, true), (int)sem_acquire($sem, true);
            echo (int)shm_put_var($shm, 4, "a\0b"), (int)shm_has_var($shm, 4);
            echo bin2hex(shm_get_var($shm, 4));
            echo (int)shm_remove_var($shm, 4), (int)shm_has_var($shm, 4);
            echo (int)sem_release($sem);
        } finally { shm_remove($shm); shm_detach($shm); sem_remove($sem); }
    "#);
    assert_eq!(output, "1011610062101");
}

/// PHP handle factories require a key, including under forced bridge inclusion.
#[test]
fn test_sysv_argument_diagnostic() {
    let error = compile_cli_file_with_flags_expect_failure("<?php ftok(__FILE__);", &["--check", "--with-sysv"]);
    assert!(error.contains("ftok") && error.contains("expects 2 arguments"), "{error}");
}

/// Forced inclusion honors the configured default segment size and path confinement.
#[test]
fn test_sysv_configuration() {
    let output = compile_cli_file_and_run_with_flags(r#"<?php
        echo (int)(@ftok(__FILE__, "Q") === -1);
        $shm = shm_attach(0);
        if ($shm === false) exit(1);
        try {
            echo (int)@shm_put_var($shm, 1, str_repeat("x", 131072));
            echo (int)shm_put_var($shm, 2, str_repeat("y", 32768));
        } finally { shm_remove($shm); shm_detach($shm); }
    "#, &["--with-sysv", "--ini", "open_basedir=/dev", "--ini", "sysvshm.init_mem=65536"]);
    assert_eq!(output, "101");
}

/// Probing a module loads the shared PHP surface even when no extern call survives.
#[test]
fn test_sysv_extension_probes() {
    let output = compile_cli_file_and_run_with_flags(
        "<?php echo (int)extension_loaded('sysvmsg'), (int)extension_loaded('sysvsem'), (int)extension_loaded('sysvshm');",
        &[],
    );
    assert_eq!(output, "111");
}

/// Invokes all three extensions from runtime-only source and checks native reference writeback.
#[test]
fn test_sysv_opaque_eval_bundle() {
    let messages = r#"
        $q = msg_get_queue(0, 0600);
        try {
            echo get_class($q), ":", (int)msg_set_queue($q, ["msg_perm.mode" => 0600]), ":";
            $error = 57;
            echo (int)msg_send($q, 7, ["job" => 23], true, false, $error), ":", $error, ":";
            $type = 0;
            $value = null;
            echo (int)msg_receive($q, 0, $type, 128, $value, true, MSG_IPC_NOWAIT, $error);
            echo ":", $type, ":", $value["job"], ":", $error, ":", msg_stat_queue($q)["msg_qnum"];
            echo ":", (int)msg_receive($q, 0, $type, 128, $value, false, MSG_IPC_NOWAIT, $error);
            echo ":", $type, ":", (int)($value === false), ":", (int)($error === MSG_ENOMSG);
        } finally { msg_remove_queue($q); }
    "#;
    let shared = r#"
        $sem = sem_get(0, 1, 0600);
        $shm = shm_attach(0, 4096, 0600);
        try {
            echo get_class($sem), ":", get_class($shm), ":";
            echo (int)sem_acquire($sem, true), (int)sem_acquire($sem, true);
            echo (int)shm_put_var($shm, 4, "a\0b"), (int)shm_has_var($shm, 4);
            echo bin2hex(shm_get_var($shm, 4)), (int)shm_remove_var($shm, 4), (int)sem_release($sem);
        } finally { shm_remove($shm); shm_detach($shm); sem_remove($sem); }
    "#;
    let probes = r#"
        echo (int)extension_loaded("sysvmsg"), (int)extension_loaded("sysvsem"), (int)extension_loaded("sysvshm");
        echo (int)(ftok("/dev/null", "S") !== -1), (int)msg_queue_exists(0);
        echo (int)in_array("sysvsem", get_loaded_extensions()), (int)(phpversion("sysvshm") === phpversion());
    "#;
    let outputs = compile_cli_file_and_run_with_flags_per_argv(
        "<?php eval($argv[1]);", &["--with-sysv"], &[&[messages], &[shared], &[probes]],
    );
    assert_eq!(outputs, [
        "SysvMessageQueue:1:1:57:1:7:23:0:0:0:0:1:1",
        "SysvSemaphore:SysvSharedMemory:101161006211", "1111011",
    ]);
}

/// Literal eval discovers System V without a flag and shares a queue with compiled PHP.
#[test]
fn test_sysv_literal_eval_shares_queue() {
    let output = compile_cli_file_and_run_with_flags(r#"<?php
        $queue = eval('return msg_get_queue(0, 0600);');
        try {
            eval('msg_send($queue, 3, "one", false);');
            $type = 0;
            $message = null;
            eval('msg_receive($queue, 0, $type, 32, $message, false, MSG_IPC_NOWAIT);');
            echo $type, ":", $message, ":", eval('return ftok("/dev/null", "S") !== -1;');
            echo ":", eval('return extension_loaded("sysvsem");');
        } finally { eval('msg_remove_queue($queue);'); }
    "#, &[]);
    assert_eq!(output, "3:one:1:1");
}

/// Runtime-only PHP observes ordinary absent extension semantics in a host built without IPC.
#[test]
fn test_sysv_opaque_eval_without_bridge() {
    let source = r#"
        echo (int)function_exists("msg_send"), (int)extension_loaded("sysvmsg");
        try { msg_stat_queue(null); } catch (Error $e) { echo ":", $e->getMessage(); }
    "#;
    let outputs = compile_cli_file_and_run_with_flags_per_argv("<?php eval($argv[1]);", &[], &[&[source]]);
    assert_eq!(outputs, ["00:Call to undefined function msg_stat_queue()"]);
}

/// Only actual semaphore errors reach the PHP warning handler; nonblocking contention stays silent.
#[test]
fn test_sysv_semaphore_warnings() {
    let output = compile_cli_file_and_run_with_flags(r#"<?php
        $s = sem_get(0, 1, 0600);
        set_error_handler(function ($severity, $message) {
            echo $severity, " ", $message, "\n";
            return true;
        });
        try {
            echo (int)sem_acquire($s, true), (int)sem_acquire($s, true), (int)sem_release($s), "\n";
            sem_release($s);
        } finally { sem_remove($s); }
        sem_acquire($s, true);
        restore_error_handler();
    "#, &[]);
    assert!(output.starts_with("101\n2 sem_release(): SysV semaphore for key 0x0 is not currently acquired\n2 sem_acquire(): Failed to acquire key 0x0: "), "{output:?}");
}

/// Cross-checks PHP's public flags and raw scalar wire format independently of libc's constants.
#[test]
fn test_sysv_php_message_conventions() {
    let output = compile_cli_file_and_run_with_flags(r#"<?php
        echo MSG_IPC_NOWAIT, ":", MSG_NOERROR, ":", MSG_EXCEPT, "\n";
        $q = msg_get_queue(0, 0600);
        $type = 0;
        $message = null;
        $error = 0;
        try {
            msg_send($q, 1, false, false);
            msg_send($q, 1, 1.5, false);
            msg_receive($q, 0, $type, 64, $message, false, MSG_IPC_NOWAIT);
            echo $message, ":";
            msg_receive($q, 0, $type, 64, $message, false, MSG_IPC_NOWAIT);
            echo $message, ":", (int)@msg_send($q, 0, "x", false, false, $error), ":", (int)($error > 0);
        } finally { msg_remove_queue($q); }
    "#, &[]);
    assert_eq!(output, "1:2:4\n0:1.500000:0:1");
}

/// PHP reports errors through the originating IPC function and accepts serialized false.
#[test]
fn test_sysv_removal_and_payload_warnings() {
    let output = compile_cli_file_and_run_with_flags(r#"<?php
        $q = msg_get_queue(0, 0600);
        $s = sem_get(0, 1, 0600);
        $shm = shm_attach(0, 4096, 0600);
        set_error_handler(function ($severity, $message) { echo $message, "\n"; return true; });
        try {
            $type = 0;
            $value = null;
            msg_send($q, 1, false);
            echo (int)msg_receive($q, 0, $type, 64, $value, true, MSG_IPC_NOWAIT), (int)($value === false), "\n";
            msg_send($q, 1, "invalid", false);
            msg_receive($q, 0, $type, 64, $value, true, MSG_IPC_NOWAIT);
            shm_get_var($shm, 15);
            shm_remove_var($shm, 15);
        } finally { msg_remove_queue($q); shm_remove($shm); shm_detach($shm); sem_remove($s); }
        sem_remove($s);
        restore_error_handler();
    "#, &[]);
    assert_eq!(output, "11\nmsg_receive(): Message corrupted\nshm_get_var(): Variable key 15 doesn't exist\nshm_remove_var(): Variable key 15 doesn't exist\nsem_remove(): SysV semaphore for key 0x0 does not (any longer) exist\n");
}

/// A System V handle refuses dynamic properties, also in a program that uses reflection.
#[test]
fn test_sysv_handle_refuses_dynamic_properties() {
    let output = compile_and_run(r#"<?php
        function write($handle, ReflectionClass $class): void {
            echo $class->isReadOnly() ? "readonly" : "mutable", "\n";
            try { $handle->extra = 1; } catch (Error $error) { echo $error->getMessage(), "\n"; }
        }
        $sem = sem_get(0, 1, 0600);
        if ($sem === false) exit(1);
        try { write($sem, new ReflectionClass("SysvSemaphore")); } finally { sem_remove($sem); }
    "#);
    assert_eq!(
        output,
        "mutable\nCannot create dynamic property SysvSemaphore::$extra\n"
    );
}
