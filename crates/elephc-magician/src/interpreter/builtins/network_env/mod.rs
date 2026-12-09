//! Purpose:
//! Orchestrates network lookup, IP conversion, environment, process, and
//! system-information eval builtins.
//!
//! Called from:
//! - `crate::interpreter::builtins` re-exports used by core call dispatch.
//!
//! Key details:
//! - Leaf builtin files own their registry declarations and builtin-specific wrappers.
//! - Shared helpers live in owner builtin files, such as `exec`, `ip2long`,
//!   `long2ip`, `getprotobyname`, and `getservbyname`.

use super::super::*;

mod exec;
mod extension_loaded;
mod get_cfg_var;
mod get_loaded_extensions;
mod getenv;
mod gethostbyaddr;
mod gethostbyname;
mod gethostname;
mod getmypid;
mod getprotobyname;
mod getprotobynumber;
mod getservbyname;
mod getservbyport;
mod inet_ntop;
mod inet_pton;
mod ip2long;
mod long2ip;
mod opcache_direct;
mod opcache_file_functions;
mod opcache_get_configuration;
mod opcache_get_status;
mod opcache_reset;
mod passthru;
mod php_uname;
mod phpinfo;
mod phpversion;
mod putenv;
mod set_time_limit;
mod shell_exec;
mod system;

pub(in crate::interpreter) use exec::*;
pub(in crate::interpreter) use extension_loaded::*;
pub(in crate::interpreter) use get_cfg_var::*;
pub(in crate::interpreter) use get_loaded_extensions::*;
pub(in crate::interpreter) use getenv::*;
pub(in crate::interpreter) use gethostbyaddr::*;
pub(in crate::interpreter) use gethostbyname::*;
pub(in crate::interpreter) use gethostname::*;
pub(in crate::interpreter) use getmypid::*;
pub(in crate::interpreter) use getprotobyname::*;
pub(in crate::interpreter) use getprotobynumber::*;
pub(in crate::interpreter) use getservbyname::*;
pub(in crate::interpreter) use getservbyport::*;
pub(in crate::interpreter) use inet_ntop::*;
pub(in crate::interpreter) use inet_pton::*;
pub(in crate::interpreter) use ip2long::*;
pub(in crate::interpreter) use long2ip::*;
pub(in crate::interpreter) use opcache_direct::*;
pub(in crate::interpreter) use opcache_file_functions::*;
pub(in crate::interpreter) use opcache_get_configuration::*;
pub(in crate::interpreter) use opcache_get_status::*;
pub(in crate::interpreter) use opcache_reset::*;
pub(in crate::interpreter) use passthru::*;
pub(in crate::interpreter) use php_uname::*;
pub(in crate::interpreter) use phpinfo::*;
pub(in crate::interpreter) use phpversion::*;
pub(in crate::interpreter) use putenv::*;
pub(in crate::interpreter) use set_time_limit::*;
pub(in crate::interpreter) use shell_exec::*;
pub(in crate::interpreter) use system::*;

/// Dispatches direct expression-level calls for network/env builtins.
pub(in crate::interpreter) fn eval_builtin_network_env_call(
    name: &str,
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    match name {
        "exec" => eval_builtin_exec(args, context, scope, values),
        "shell_exec" => eval_builtin_shell_exec(args, context, scope, values),
        "system" => eval_builtin_system(args, context, scope, values),
        "passthru" => eval_builtin_passthru(args, context, scope, values),
        "extension_loaded" => eval_builtin_extension_loaded(args, context, scope, values),
        "get_cfg_var" => eval_builtin_get_cfg_var(args, context, scope, values),
        "get_loaded_extensions" => {
            eval_builtin_get_loaded_extensions(args, context, scope, values)
        }
        "getenv" => eval_builtin_getenv(args, context, scope, values),
        "gethostbyaddr" => eval_builtin_gethostbyaddr(args, context, scope, values),
        "gethostbyname" => eval_builtin_gethostbyname(args, context, scope, values),
        "gethostname" => eval_builtin_gethostname(args, values),
        "getmypid" => eval_builtin_getmypid(args, values),
        "getprotobyname" => eval_builtin_getprotobyname(args, context, scope, values),
        "getprotobynumber" => eval_builtin_getprotobynumber(args, context, scope, values),
        "getservbyname" => eval_builtin_getservbyname(args, context, scope, values),
        "getservbyport" => eval_builtin_getservbyport(args, context, scope, values),
        "inet_ntop" => eval_builtin_inet_ntop(args, context, scope, values),
        "inet_pton" => eval_builtin_inet_pton(args, context, scope, values),
        "ip2long" => eval_builtin_ip2long(args, context, scope, values),
        "long2ip" => eval_builtin_long2ip(args, context, scope, values),
        "php_uname" => eval_builtin_php_uname(args, context, scope, values),
        "phpversion" => eval_builtin_phpversion(args, context, scope, values),
        "phpinfo" => eval_builtin_phpinfo(args, context, scope, values),
        "putenv" => eval_builtin_putenv(args, context, scope, values),
        "set_time_limit" => eval_builtin_set_time_limit(args, context, scope, values),
        _ => Err(EvalStatus::RuntimeFatal),
    }
}

/// Dispatches evaluated-argument calls for network/env builtins.
pub(in crate::interpreter) fn eval_network_env_values_result(
    name: &str,
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    match name {
        "get_cfg_var" => {
            let [option] = evaluated_args else {
                return Err(EvalStatus::RuntimeFatal);
            };
            eval_get_cfg_var_result(*option, values)
        }
        "set_time_limit" => eval_set_time_limit_values(evaluated_args, context, values),
        "php_uname" => match evaluated_args {
            [] => eval_php_uname_result(None, values),
            [mode] => eval_php_uname_result(Some(*mode), values),
            _ => Err(EvalStatus::RuntimeFatal),
        },
        "gethostbyaddr" => {
            let [ip] = evaluated_args else {
                return Err(EvalStatus::RuntimeFatal);
            };
            eval_gethostbyaddr_result(*ip, values)
        }
        "gethostbyname" => {
            let [hostname] = evaluated_args else {
                return Err(EvalStatus::RuntimeFatal);
            };
            eval_gethostbyname_result(*hostname, values)
        }
        "gethostname" => {
            if !evaluated_args.is_empty() {
                return Err(EvalStatus::RuntimeFatal);
            }
            eval_gethostname_result(values)
        }
        "getmypid" => {
            if !evaluated_args.is_empty() {
                return Err(EvalStatus::RuntimeFatal);
            }
            eval_getmypid_result(values)
        }
        "getprotobyname" => {
            let [protocol] = evaluated_args else {
                return Err(EvalStatus::RuntimeFatal);
            };
            eval_getprotobyname_result(*protocol, values)
        }
        "getprotobynumber" => {
            let [protocol] = evaluated_args else {
                return Err(EvalStatus::RuntimeFatal);
            };
            eval_getprotobynumber_result(*protocol, values)
        }
        "getservbyname" => {
            let [service, protocol] = evaluated_args else {
                return Err(EvalStatus::RuntimeFatal);
            };
            eval_getservbyname_result(*service, *protocol, values)
        }
        "getservbyport" => {
            let [port, protocol] = evaluated_args else {
                return Err(EvalStatus::RuntimeFatal);
            };
            eval_getservbyport_result(*port, *protocol, values)
        }
        "extension_loaded" => {
            let [extension] = evaluated_args else {
                return Err(EvalStatus::RuntimeFatal);
            };
            eval_extension_loaded_result(*extension, context, values)
        }
        "get_loaded_extensions" => {
            let zend_extensions = match evaluated_args {
                [] => false,
                [flag] => values.truthy(*flag)?,
                _ => return Err(EvalStatus::RuntimeFatal),
            };
            eval_get_loaded_extensions_result(zend_extensions, context, values)
        }
        "getenv" => match evaluated_args {
            [] => eval_getenv_all_result(values),
            [name] => eval_getenv_name_result(*name, values),
            [name, _local_only] => eval_getenv_name_result(*name, values),
            _ => Err(EvalStatus::RuntimeFatal),
        },
        "exec" => {
            let [command] = evaluated_args else {
                return Err(EvalStatus::RuntimeFatal);
            };
            eval_exec_result(*command, values)
        }
        "shell_exec" => {
            let [command] = evaluated_args else {
                return Err(EvalStatus::RuntimeFatal);
            };
            eval_shell_exec_result(*command, values)
        }
        "system" => {
            let [command] = evaluated_args else {
                return Err(EvalStatus::RuntimeFatal);
            };
            eval_system_result(*command, values)
        }
        "passthru" => {
            let [command] = evaluated_args else {
                return Err(EvalStatus::RuntimeFatal);
            };
            eval_passthru_result(*command, values)
        }
        "inet_ntop" => {
            let [value] = evaluated_args else {
                return Err(EvalStatus::RuntimeFatal);
            };
            eval_inet_ntop_result(*value, values)
        }
        "inet_pton" => {
            let [value] = evaluated_args else {
                return Err(EvalStatus::RuntimeFatal);
            };
            eval_inet_pton_result(*value, values)
        }
        "ip2long" => {
            let [value] = evaluated_args else {
                return Err(EvalStatus::RuntimeFatal);
            };
            eval_ip2long_result(*value, values)
        }
        "phpversion" => match evaluated_args {
            [] => eval_phpversion_result(values),
            [extension] => eval_phpversion_extension_result(*extension, context, values),
            _ => Err(EvalStatus::RuntimeFatal),
        },
        "phpinfo" => match evaluated_args {
            [] | [_] => eval_phpinfo_result(values),
            _ => Err(EvalStatus::RuntimeFatal),
        },
        "putenv" => {
            let [assignment] = evaluated_args else {
                return Err(EvalStatus::RuntimeFatal);
            };
            eval_putenv_result(*assignment, context, values)
        }
        "long2ip" => {
            let [value] = evaluated_args else {
                return Err(EvalStatus::RuntimeFatal);
            };
            eval_long2ip_result(*value, values)
        }
        _ => Err(EvalStatus::RuntimeFatal),
    }
}
