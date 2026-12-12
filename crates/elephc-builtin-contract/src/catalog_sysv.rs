//! Purpose: describe the System V IPC procedural surface.
//! Called from: the shared builtin catalog.
//! Key details: the optional host bridge is registered by the injected prelude.
use crate::{Area, BuiltinContract, BuiltinId, BuiltinKind, DefaultSpec, ParamSpec, PhpModule, TypeSpec};
/// Builds one by-value parameter, optionally with a PHP default.
macro_rules! param {
    (ref $name:literal, $ty:expr $(, $default:expr)?) => { ParamSpec { by_ref: true, ..param!($name, $ty $(, $default)?) } };
    ($name:literal, $ty:expr) => {
        ParamSpec {
            name: $name,
            ty: $ty,
            default: None,
            by_ref: false,
            writes: None,
        }
    };
    ($name:literal, $ty:expr, $default:expr) => {
        ParamSpec {
            name: $name,
            ty: $ty,
            default: Some($default),
            by_ref: false,
            writes: None,
        }
    };
}

/// Builds one host System V contract.
macro_rules! contract {
    ($module:ident, $name:literal, [$($param:expr),* $(,)?], $returns:expr, $summary:literal) => {
        BuiltinContract {
            id: BuiltinId::from_canonical_name($name),
            name: $name,
            area: Area::Io,
            module: PhpModule::$module,
            since: None,
            kind: BuiltinKind::PreludeProvided,
            params: &[$($param),*],
            variadic: None,
            variadic_by_ref: false,
            min_args: None,
            max_args: None,
            arity_error: None,
            returns: $returns,
            by_ref_return: false,
            summary: $summary,
            examples: &[],
            php_manual: None,
            deprecation: None,
            extension: false,
            internal: false,
            requirements: &[],
            variadic_writes: None,
        }
    };
}

pub(crate) static CONTRACTS: &[BuiltinContract] = &[
    contract!(Standard, "ftok", [param!("filename", TypeSpec::Str), param!("project_id", TypeSpec::Str)], TypeSpec::Int, "Derives an IPC key from a path and project identifier."),
    contract!(Sysvmsg, "msg_get_queue", [param!("key", TypeSpec::Int), param!("permissions", TypeSpec::Int, DefaultSpec::Int(438))], TypeSpec::Union(&[TypeSpec::Class("SysvMessageQueue"), TypeSpec::False]), "Opens or creates a message queue."),
    contract!(Sysvmsg, "msg_queue_exists", [param!("key", TypeSpec::Int)], TypeSpec::Bool, "Tests whether a message queue exists."),
    contract!(Sysvmsg, "msg_remove_queue", [param!("queue", TypeSpec::Class("SysvMessageQueue"))], TypeSpec::Bool, "Removes a message queue."),
    contract!(Sysvmsg, "msg_send", [param!("queue", TypeSpec::Class("SysvMessageQueue")), param!("message_type", TypeSpec::Int), param!("message", TypeSpec::Mixed), param!("serialize", TypeSpec::Bool, DefaultSpec::Bool(true)), param!("blocking", TypeSpec::Bool, DefaultSpec::Bool(true)), param!(ref "error_code", TypeSpec::Untyped, DefaultSpec::Null)], TypeSpec::Bool, "Sends a typed message to a queue."),
    contract!(Sysvmsg, "msg_receive", [param!("queue", TypeSpec::Class("SysvMessageQueue")), param!("desired_message_type", TypeSpec::Int), param!(ref "received_message_type", TypeSpec::Untyped), param!("max_message_size", TypeSpec::Int), param!(ref "message", TypeSpec::Mixed), param!("unserialize", TypeSpec::Bool, DefaultSpec::Bool(true)), param!("flags", TypeSpec::Int, DefaultSpec::Int(0)), param!(ref "error_code", TypeSpec::Untyped, DefaultSpec::Null)], TypeSpec::Bool, "Receives a message and writes its type and payload to caller variables."),
    contract!(Sysvmsg, "msg_stat_queue", [param!("queue", TypeSpec::Class("SysvMessageQueue"))], TypeSpec::Union(&[TypeSpec::Array, TypeSpec::False]), "Reads queue ownership, limits and activity counters."),
    contract!(Sysvmsg, "msg_set_queue", [param!("queue", TypeSpec::Class("SysvMessageQueue")), param!("data", TypeSpec::Array)], TypeSpec::Bool, "Changes queue permissions, ownership or byte limits."),
    contract!(Sysvsem, "sem_get", [param!("key", TypeSpec::Int), param!("max_acquire", TypeSpec::Int, DefaultSpec::Int(1)), param!("permissions", TypeSpec::Int, DefaultSpec::Int(438)), param!("auto_release", TypeSpec::Bool, DefaultSpec::Bool(true))], TypeSpec::Union(&[TypeSpec::Class("SysvSemaphore"), TypeSpec::False]), "Opens a counting semaphore."),
    contract!(Sysvsem, "sem_acquire", [param!("semaphore", TypeSpec::Class("SysvSemaphore")), param!("non_blocking", TypeSpec::Bool, DefaultSpec::Bool(false))], TypeSpec::Bool, "Acquires one permit, optionally without waiting."),
    contract!(Sysvsem, "sem_release", [param!("semaphore", TypeSpec::Class("SysvSemaphore"))], TypeSpec::Bool, "Returns a permit held by this handle."),
    contract!(Sysvsem, "sem_remove", [param!("semaphore", TypeSpec::Class("SysvSemaphore"))], TypeSpec::Bool, "Removes a semaphore set."),
    contract!(Sysvshm, "shm_attach", [param!("key", TypeSpec::Int), param!("size", TypeSpec::Nullable(&TypeSpec::Int), DefaultSpec::Null), param!("permissions", TypeSpec::Int, DefaultSpec::Int(438))], TypeSpec::Union(&[TypeSpec::Class("SysvSharedMemory"), TypeSpec::False]), "Attaches a shared memory segment."),
    contract!(Sysvshm, "shm_detach", [param!("shm", TypeSpec::Class("SysvSharedMemory"))], TypeSpec::Bool, "Detaches a shared memory handle."),
    contract!(Sysvshm, "shm_remove", [param!("shm", TypeSpec::Class("SysvSharedMemory"))], TypeSpec::Bool, "Marks a shared memory segment for removal."),
    contract!(Sysvshm, "shm_has_var", [param!("shm", TypeSpec::Class("SysvSharedMemory")), param!("key", TypeSpec::Int)], TypeSpec::Bool, "Tests whether a segment contains a variable."),
    contract!(Sysvshm, "shm_get_var", [param!("shm", TypeSpec::Class("SysvSharedMemory")), param!("key", TypeSpec::Int)], TypeSpec::Mixed, "Reads a serialized variable from shared memory."),
    contract!(Sysvshm, "shm_put_var", [param!("shm", TypeSpec::Class("SysvSharedMemory")), param!("key", TypeSpec::Int), param!("value", TypeSpec::Mixed)], TypeSpec::Bool, "Stores a serialized variable in shared memory."),
    contract!(Sysvshm, "shm_remove_var", [param!("shm", TypeSpec::Class("SysvSharedMemory")), param!("key", TypeSpec::Int)], TypeSpec::Bool, "Removes a variable from shared memory."),
];
