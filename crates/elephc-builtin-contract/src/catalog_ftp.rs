//! Purpose:
//! Canonical contracts for PHP's `ext/ftp` procedural function surface.
//!
//! Called from:
//! - `crate::registry` when assembling the complete shared contract catalog.
//!
//! Key details:
//! - Every entry is `BuiltinKind::PreludeProvided`: the injected ftp prelude
//!   declares the PHP-visible wrappers over the `elephc_ftp` bridge externs.
//! - Parameter names, order and defaults spell PHP 8.5's `ftp.stub.php`. The
//!   `FTP\Connection` handle and the untyped `$stream`, `$value` and `$response`
//!   parameters are `Mixed`: the catalog has no class-type spelling, and php-src
//!   declares the other three without a type.
//! - `ftp_set_option()` returns PHP's `true` type, which the catalog spells `bool`.

use crate::{
    Area, BuiltinContract, BuiltinId, BuiltinKind, DefaultSpec, ParamSpec, PhpModule, TypeSpec,
};

/// Builds one parameter: by value, by value with a default, or by reference.
macro_rules! param {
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
    (ref $name:literal, $ty:expr, $default:expr) => {
        ParamSpec {
            name: $name,
            ty: $ty,
            default: Some($default),
            by_ref: true,
            writes: None,
        }
    };
}

/// Builds one ftp-family contract.
macro_rules! ftp_contract {
    (
        $name:literal,
        [$($param:expr),* $(,)?], $returns:expr, $summary:literal
        $(,)?
    ) => {
        BuiltinContract {
            id: BuiltinId::from_canonical_name($name),
            name: $name,
            area: Area::Ftp,
            module: PhpModule::Ftp,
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

/// The `FTP\Connection $ftp` parameter every function but the two connectors takes.
const FTP: ParamSpec = param!("ftp", TypeSpec::Mixed);

/// The `int $mode = FTP_BINARY` parameter of every transfer function.
const MODE: ParamSpec = param!("mode", TypeSpec::Int, DefaultSpec::Constant("FTP_BINARY"));

/// The `int $offset = 0` parameter of every resumable transfer function.
const OFFSET: ParamSpec = param!("offset", TypeSpec::Int, DefaultSpec::Int(0));

/// `string|false`
const STRING_OR_FALSE: TypeSpec = TypeSpec::Union(&[TypeSpec::Str, TypeSpec::False]);

/// `array|false`
const ARRAY_OR_FALSE: TypeSpec = TypeSpec::Union(&[TypeSpec::Array, TypeSpec::False]);

/// `int|false`
const INT_OR_FALSE: TypeSpec = TypeSpec::Union(&[TypeSpec::Int, TypeSpec::False]);

/// The `ext/ftp` function contracts, in PHP stub order.
pub(crate) static CONTRACTS: &[BuiltinContract] = &[
    ftp_contract!(
        "ftp_connect",
        [
            param!("hostname", TypeSpec::Str),
            param!("port", TypeSpec::Int, DefaultSpec::Int(21)),
            param!("timeout", TypeSpec::Int, DefaultSpec::Int(90)),
        ],
        TypeSpec::Mixed,
        "Opens an FTP connection and returns an FTP\\Connection object, or false on failure."
    ),
    ftp_contract!(
        "ftp_ssl_connect",
        [
            param!("hostname", TypeSpec::Str),
            param!("port", TypeSpec::Int, DefaultSpec::Int(21)),
            param!("timeout", TypeSpec::Int, DefaultSpec::Int(90)),
        ],
        TypeSpec::Mixed,
        "Opens an explicit FTPS connection that negotiates TLS at login, or returns false on failure."
    ),
    ftp_contract!(
        "ftp_login",
        [FTP, param!("username", TypeSpec::Str), param!("password", TypeSpec::Str)],
        TypeSpec::Bool,
        "Logs in to an FTP connection."
    ),
    ftp_contract!(
        "ftp_pwd",
        [FTP],
        STRING_OR_FALSE,
        "Returns the current remote directory name."
    ),
    ftp_contract!(
        "ftp_cdup",
        [FTP],
        TypeSpec::Bool,
        "Changes to the parent directory."
    ),
    ftp_contract!(
        "ftp_chdir",
        [FTP, param!("directory", TypeSpec::Str)],
        TypeSpec::Bool,
        "Changes the current remote directory."
    ),
    ftp_contract!(
        "ftp_exec",
        [FTP, param!("command", TypeSpec::Str)],
        TypeSpec::Bool,
        "Requests execution of a command on the FTP server with SITE EXEC."
    ),
    ftp_contract!(
        "ftp_raw",
        [FTP, param!("command", TypeSpec::Str)],
        TypeSpec::Nullable(&TypeSpec::Array),
        "Sends an arbitrary command to the FTP server and returns the reply lines."
    ),
    ftp_contract!(
        "ftp_mkdir",
        [FTP, param!("directory", TypeSpec::Str)],
        STRING_OR_FALSE,
        "Creates a remote directory and returns its name."
    ),
    ftp_contract!(
        "ftp_rmdir",
        [FTP, param!("directory", TypeSpec::Str)],
        TypeSpec::Bool,
        "Removes a remote directory."
    ),
    ftp_contract!(
        "ftp_chmod",
        [FTP, param!("permissions", TypeSpec::Int), param!("filename", TypeSpec::Str)],
        INT_OR_FALSE,
        "Sets the permissions of a remote file with SITE CHMOD."
    ),
    ftp_contract!(
        "ftp_alloc",
        [
            FTP,
            param!("size", TypeSpec::Int),
            param!(ref "response", TypeSpec::Mixed, DefaultSpec::Null),
        ],
        TypeSpec::Bool,
        "Allocates space for a file to be uploaded and optionally captures the server reply."
    ),
    ftp_contract!(
        "ftp_nlist",
        [FTP, param!("directory", TypeSpec::Str)],
        ARRAY_OR_FALSE,
        "Returns the file names in a remote directory."
    ),
    ftp_contract!(
        "ftp_rawlist",
        [
            FTP,
            param!("directory", TypeSpec::Str),
            param!("recursive", TypeSpec::Bool, DefaultSpec::Bool(false)),
        ],
        ARRAY_OR_FALSE,
        "Returns the detailed listing lines of a remote directory."
    ),
    ftp_contract!(
        "ftp_mlsd",
        [FTP, param!("directory", TypeSpec::Str)],
        ARRAY_OR_FALSE,
        "Returns the machine-readable listing of a remote directory as arrays of facts."
    ),
    ftp_contract!(
        "ftp_systype",
        [FTP],
        STRING_OR_FALSE,
        "Returns the system type identifier of the FTP server."
    ),
    ftp_contract!(
        "ftp_fget",
        [
            FTP,
            param!("stream", TypeSpec::Mixed),
            param!("remote_filename", TypeSpec::Str),
            MODE,
            OFFSET,
        ],
        TypeSpec::Bool,
        "Downloads a remote file and writes it to an open stream."
    ),
    ftp_contract!(
        "ftp_nb_fget",
        [
            FTP,
            param!("stream", TypeSpec::Mixed),
            param!("remote_filename", TypeSpec::Str),
            MODE,
            OFFSET,
        ],
        TypeSpec::Int,
        "Starts a non-blocking download of a remote file into an open stream."
    ),
    ftp_contract!(
        "ftp_pasv",
        [FTP, param!("enable", TypeSpec::Bool)],
        TypeSpec::Bool,
        "Turns passive mode on or off."
    ),
    ftp_contract!(
        "ftp_get",
        [
            FTP,
            param!("local_filename", TypeSpec::Str),
            param!("remote_filename", TypeSpec::Str),
            MODE,
            OFFSET,
        ],
        TypeSpec::Bool,
        "Downloads a remote file and saves it to a local file."
    ),
    ftp_contract!(
        "ftp_nb_get",
        [
            FTP,
            param!("local_filename", TypeSpec::Str),
            param!("remote_filename", TypeSpec::Str),
            MODE,
            OFFSET,
        ],
        INT_OR_FALSE,
        "Starts a non-blocking download of a remote file into a local file."
    ),
    ftp_contract!(
        "ftp_nb_continue",
        [FTP],
        TypeSpec::Int,
        "Continues a non-blocking transfer."
    ),
    ftp_contract!(
        "ftp_fput",
        [
            FTP,
            param!("remote_filename", TypeSpec::Str),
            param!("stream", TypeSpec::Mixed),
            MODE,
            OFFSET,
        ],
        TypeSpec::Bool,
        "Uploads the contents of an open stream to a remote file."
    ),
    ftp_contract!(
        "ftp_nb_fput",
        [
            FTP,
            param!("remote_filename", TypeSpec::Str),
            param!("stream", TypeSpec::Mixed),
            MODE,
            OFFSET,
        ],
        TypeSpec::Int,
        "Starts a non-blocking upload of an open stream to a remote file."
    ),
    ftp_contract!(
        "ftp_put",
        [
            FTP,
            param!("remote_filename", TypeSpec::Str),
            param!("local_filename", TypeSpec::Str),
            MODE,
            OFFSET,
        ],
        TypeSpec::Bool,
        "Uploads a local file to the FTP server."
    ),
    ftp_contract!(
        "ftp_append",
        [
            FTP,
            param!("remote_filename", TypeSpec::Str),
            param!("local_filename", TypeSpec::Str),
            MODE,
        ],
        TypeSpec::Bool,
        "Appends the contents of a local file to a remote file."
    ),
    ftp_contract!(
        "ftp_nb_put",
        [
            FTP,
            param!("remote_filename", TypeSpec::Str),
            param!("local_filename", TypeSpec::Str),
            MODE,
            OFFSET,
        ],
        INT_OR_FALSE,
        "Starts a non-blocking upload of a local file to the FTP server."
    ),
    ftp_contract!(
        "ftp_size",
        [FTP, param!("filename", TypeSpec::Str)],
        TypeSpec::Int,
        "Returns the size of a remote file, or -1 on error."
    ),
    ftp_contract!(
        "ftp_mdtm",
        [FTP, param!("filename", TypeSpec::Str)],
        TypeSpec::Int,
        "Returns the last modification time of a remote file as a Unix timestamp, or -1 on error."
    ),
    ftp_contract!(
        "ftp_rename",
        [FTP, param!("from", TypeSpec::Str), param!("to", TypeSpec::Str)],
        TypeSpec::Bool,
        "Renames a remote file or directory."
    ),
    ftp_contract!(
        "ftp_delete",
        [FTP, param!("filename", TypeSpec::Str)],
        TypeSpec::Bool,
        "Deletes a remote file."
    ),
    ftp_contract!(
        "ftp_site",
        [FTP, param!("command", TypeSpec::Str)],
        TypeSpec::Bool,
        "Sends a SITE command to the FTP server."
    ),
    ftp_contract!(
        "ftp_close",
        [FTP],
        TypeSpec::Bool,
        "Closes an FTP connection."
    ),
    ftp_contract!(
        "ftp_quit",
        [FTP],
        TypeSpec::Bool,
        "Closes an FTP connection; alias of ftp_close()."
    ),
    ftp_contract!(
        "ftp_set_option",
        [FTP, param!("option", TypeSpec::Int), param!("value", TypeSpec::Mixed)],
        TypeSpec::Bool,
        "Sets a runtime option of an FTP connection."
    ),
    ftp_contract!(
        "ftp_get_option",
        [FTP, param!("option", TypeSpec::Int)],
        TypeSpec::Union(&[TypeSpec::Int, TypeSpec::Bool]),
        "Returns the current value of a runtime option of an FTP connection."
    ),
];

#[cfg(test)]
mod tests {
    //! Purpose:
    //! Shape checks for the ftp contract list.
    //!
    //! Called from:
    //! - `cargo test -p elephc-builtin-contract` through Rust's test harness.
    //!
    //! Key details:
    //! - Catches an accidental name/arity drift from PHP 8.5's ftp stub.

    use super::*;

    /// The procedural surface is exactly the 36 functions PHP 8.5 exposes.
    #[test]
    fn declares_the_full_php_85_surface() {
        assert_eq!(CONTRACTS.len(), 36);
        let names: Vec<&str> = CONTRACTS.iter().map(|contract| contract.name).collect();
        for required in [
            "ftp_alloc",
            "ftp_append",
            "ftp_cdup",
            "ftp_chdir",
            "ftp_chmod",
            "ftp_close",
            "ftp_connect",
            "ftp_delete",
            "ftp_exec",
            "ftp_fget",
            "ftp_fput",
            "ftp_get",
            "ftp_get_option",
            "ftp_login",
            "ftp_mdtm",
            "ftp_mkdir",
            "ftp_mlsd",
            "ftp_nb_continue",
            "ftp_nb_fget",
            "ftp_nb_fput",
            "ftp_nb_get",
            "ftp_nb_put",
            "ftp_nlist",
            "ftp_pasv",
            "ftp_put",
            "ftp_pwd",
            "ftp_quit",
            "ftp_raw",
            "ftp_rawlist",
            "ftp_rename",
            "ftp_rmdir",
            "ftp_set_option",
            "ftp_site",
            "ftp_size",
            "ftp_ssl_connect",
            "ftp_systype",
        ] {
            assert!(names.contains(&required), "missing {required}");
        }
    }

    /// Every contract belongs to `ext/ftp` and is prelude-provided.
    #[test]
    fn every_contract_is_prelude_provided() {
        for contract in CONTRACTS {
            assert_eq!(contract.area, Area::Ftp);
            assert_eq!(contract.module, PhpModule::Ftp);
            assert_eq!(contract.kind, BuiltinKind::PreludeProvided);
        }
    }

    /// Only the two connectors lack the leading `$ftp` handle parameter.
    #[test]
    fn every_function_but_the_connectors_takes_the_handle_first() {
        for contract in CONTRACTS {
            let first = contract.params[0].name;
            if matches!(contract.name, "ftp_connect" | "ftp_ssl_connect") {
                assert_eq!(first, "hostname");
            } else {
                assert_eq!(first, "ftp", "{}", contract.name);
            }
        }
    }

    /// `ftp_alloc()` is the only function with a by-reference parameter.
    #[test]
    fn only_alloc_takes_a_reference() {
        for contract in CONTRACTS {
            let by_ref: Vec<&str> = contract
                .params
                .iter()
                .filter(|param| param.by_ref)
                .map(|param| param.name)
                .collect();
            if contract.name == "ftp_alloc" {
                assert_eq!(by_ref, vec!["response"]);
            } else {
                assert!(by_ref.is_empty(), "{}", contract.name);
            }
        }
    }
}
