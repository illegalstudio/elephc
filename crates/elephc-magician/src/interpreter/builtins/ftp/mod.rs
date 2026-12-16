//! Purpose:
//! Forwards eval calls of the `ext/ftp` surface to the host's compiled ftp prelude.
//!
//! Called from:
//! - Eval source-call dispatch, declarative builtin hooks, and dynamic-callable dispatch.
//!
//! Key details:
//! - No network client is linked into Magician itself. Every home forwards to the host
//!   function the compiled prelude registered, so eval code runs the same `elephc_ftp`
//!   bridge as native code.
//! - A host that did not inject the ftp prelude (`--with-ftp`, or a compiled ftp use) has
//!   no registered function, so a call raises PHP's catchable
//!   `Error: Call to undefined function ftp_*()`.
//! - Connections created in eval are real host `FTP\Connection` objects through the
//!   native-class bridge; the class is not re-implemented here.

use super::super::*;

mod dispatch;
mod ftp_connect;
mod ftp_ssl_connect;
mod ftp_login;
mod ftp_pwd;
mod ftp_cdup;
mod ftp_chdir;
mod ftp_exec;
mod ftp_raw;
mod ftp_mkdir;
mod ftp_rmdir;
mod ftp_chmod;
mod ftp_alloc;
mod ftp_nlist;
mod ftp_rawlist;
mod ftp_mlsd;
mod ftp_systype;
mod ftp_fget;
mod ftp_nb_fget;
mod ftp_pasv;
mod ftp_get;
mod ftp_nb_get;
mod ftp_nb_continue;
mod ftp_fput;
mod ftp_nb_fput;
mod ftp_put;
mod ftp_append;
mod ftp_nb_put;
mod ftp_size;
mod ftp_mdtm;
mod ftp_rename;
mod ftp_delete;
mod ftp_site;
mod ftp_close;
mod ftp_quit;
mod ftp_set_option;
mod ftp_get_option;

pub(in crate::interpreter) use dispatch::*;
