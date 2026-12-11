// Keep the kernel's msqid_ds, message flags and Darwin symbol aliases in the target SDK.
#define _GNU_SOURCE
#include <sys/types.h>
#include <sys/ipc.h>
#include <sys/msg.h>
#include <errno.h>
#include <stddef.h>
#include <stdint.h>

int64_t elephc_sysv_queue(int64_t key, int64_t permissions) {
    if (permissions < 0 && key == IPC_PRIVATE) return -1;
    int id = key == IPC_PRIVATE ? -1 : msgget(key, 0);
    if (id < 0 && permissions >= 0)
        id = msgget(key, IPC_CREAT | (permissions & 0777));
    return id;
}

int64_t elephc_sysv_queue_remove(int64_t id) {
    return msgctl(id, IPC_RMID, NULL);
}

int sysv_send(int id, void *message, size_t length, int blocking) {
    return msgsnd(id, message, length, blocking ? 0 : IPC_NOWAIT) < 0 ? errno : 0;
}

long sysv_receive(int id, void *message, size_t length, long type, int flags) {
    int opts = (flags & 1 ? IPC_NOWAIT : 0) | (flags & 2 ? MSG_NOERROR : 0);
#ifdef MSG_EXCEPT
    if (flags & 4) opts |= MSG_EXCEPT;
#else
    // A flag rejected before the syscall leaves PHP output references untouched.
    if (flags & 4) return -INT64_C(4294967296);
#endif
    long n = msgrcv(id, message, length, type, opts);
    return n < 0 ? -errno : n;
}

static _Thread_local struct msqid_ds snapshot;

int64_t elephc_sysv_stat(int64_t id) {
    return msgctl(id, IPC_STAT, &snapshot);
}

int64_t elephc_sysv_field(int64_t field) {
    switch (field) {
        case 0: return snapshot.msg_perm.uid;
        case 1: return snapshot.msg_perm.gid;
        case 2: return snapshot.msg_perm.mode;
        case 3: return snapshot.msg_stime;
        case 4: return snapshot.msg_rtime;
        case 5: return snapshot.msg_ctime;
        case 6: return snapshot.msg_qnum;
        case 7: return snapshot.msg_qbytes;
        case 8: return snapshot.msg_lspid;
        case 9: return snapshot.msg_lrpid;
        default: return -1;
    }
}

int64_t elephc_sysv_set(int64_t id, int64_t mask, int64_t uid, int64_t gid,
                       int64_t mode, int64_t bytes) {
    struct msqid_ds ds;
    if (msgctl(id, IPC_STAT, &ds) < 0) return -1;
    if (mask & 1) ds.msg_perm.uid = uid;
    if (mask & 2) ds.msg_perm.gid = gid;
    if (mask & 4) ds.msg_perm.mode = mode;
    if (mask & 8) ds.msg_qbytes = bytes;
    return msgctl(id, IPC_SET, &ds);
}
