//! Purpose: implement PHP-compatible three-member semaphore sets.
//! Called from: SysvSemaphore creation, operations and destruction.
//! Key details: member zero counts permits, one counts users and two serializes initialization.

/// Constructs one kernel operation with process-exit undo bookkeeping.
fn op(num: u16, delta: i16, flags: i32) -> libc::sembuf {
    libc::sembuf {
        sem_num: num,
        sem_op: delta,
        sem_flg: flags as i16,
    }
}

/// Retries interrupted atomic operation vectors.
fn apply(id: i32, ops: &mut [libc::sembuf]) -> i32 {
    loop {
        let rc = unsafe { libc::semop(id, ops.as_mut_ptr(), ops.len() as _) };
        if rc == 0 || std::io::Error::last_os_error().raw_os_error() != Some(libc::EINTR) {
            return rc;
        }
    }
}

/// Joins a semaphore set and initializes permits exclusively for the first user.
#[no_mangle]
pub unsafe extern "C" fn elephc_sysv_sem_get(key: i64, max: i64, permissions: i64) -> i64 {
    let undo = libc::SEM_UNDO as i32;
    if !(1..=i16::MAX as i64).contains(&max) {
        return -1;
    }
    let id = libc::semget(key as _, 3, libc::IPC_CREAT | (permissions as i32 & 0o777));
    if id < 0 || apply(id, &mut [op(2, 0, 0), op(2, 1, undo), op(1, 1, undo)]) < 0 {
        return -1;
    }
    let users = libc::semctl(id, 1, libc::GETVAL, 0 as libc::c_long);
    if users < 0 || (users == 1 && libc::semctl(id, 0, libc::SETVAL, max as libc::c_long) < 0) {
        apply(id, &mut [op(2, -1, undo), op(1, -1, undo)]);
        return -1;
    }
    if apply(id, &mut [op(2, -1, undo)]) < 0 {
        return -1;
    }
    id.into()
}

/// Acquires or releases one permit, returning errno on failure and zero on success.
#[no_mangle]
pub extern "C" fn elephc_sysv_sem_op(id: i64, delta: i64, nowait: i64) -> i64 {
    let flags = libc::SEM_UNDO as i32 | if nowait != 0 { libc::IPC_NOWAIT } else { 0 };
    if apply(id as i32, &mut [op(0, delta as i16, flags)]) == 0 {
        return 0;
    }
    i64::from(std::io::Error::last_os_error().raw_os_error().unwrap_or(libc::EINVAL))
}

/// Drops the usage count and returns this handle's outstanding permits atomically.
#[no_mangle]
pub extern "C" fn elephc_sysv_sem_close(id: i64, count: i64) {
    let undo = libc::SEM_UNDO as i32;
    let mut ops = [op(1, -1, undo), op(0, count as i16, undo)];
    apply(id as i32, &mut ops[..if count > 0 { 2 } else { 1 }]);
}

/// Checks the set before removal. A missing set returns -1, a removal failure returns errno.
#[no_mangle]
pub extern "C" fn elephc_sysv_sem_remove(id: i64) -> i64 {
    unsafe {
        let mut info: libc::semid_ds = std::mem::zeroed();
        if libc::semctl(id as i32, 0, libc::IPC_STAT, &mut info as *mut libc::semid_ds) < 0 {
            return -1;
        }
        if libc::semctl(id as i32, 0, libc::IPC_RMID, 0 as libc::c_long) < 0 {
            return i64::from(std::io::Error::last_os_error().raw_os_error().unwrap_or(libc::EINVAL));
        }
        0
    }
}
