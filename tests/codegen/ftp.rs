//! Purpose:
//! End-to-end tests for PHP's `ext/ftp` surface: the 36 `ftp_*` functions, the
//! `FTP\Connection` class and the `FTP_*` constants, against an in-process fake server.
//!
//! Called from:
//! - `cargo test --test codegen_tests_ext ftp` through Rust's test harness.
//!
//! Key details:
//! - The php-src cases in `ftp_php_src_cases.rs` cover each command's replies and
//!   warnings. These tests cover what php-src's corpus does not: introspection, callable
//!   forms, object semantics, passive mode, TLS session reuse on data connections,
//!   IPv6, `eval()`, and how the surface reaches a program.
//! - Every expected output was produced by PHP's own `ext/ftp` running the same program
//!   against the same server: PHP 8.5.10 for the default profile, PHP 8.6.0 for the one
//!   test compiled with the PHP 8.6 profile.
//! - Each test also asserts the commands the server received. The client's ephemeral
//!   data port is masked (`PORT *`), and a line starting with `!` is a note the server
//!   records, such as whether a TLS data connection resumed the control session.
//! - The bridge is pure Rust and the server is in-process, so no test is skipped for a
//!   missing native library. Only the IPv6 test depends on the host: it returns early
//!   where the IPv6 loopback address cannot be bound.

use elephc::php_version::PhpVersion;

use super::ftp_harness::{
    assert_expect, assert_expectf, run_ftp, run_ftp_program, tls_identity,
};
use crate::ftp_server::{FtpScenario, FtpServer};
use crate::support::*;

/// Every catalogued function, the class and the eleven constants are visible to
/// introspection, with PHP's values, parameter counts and an empty reflected class.
#[test]
fn test_ftp_surface_constants_and_reflection() {
    let run = run_ftp_program(
        r#"<?php
$functions = [
    'ftp_connect', 'ftp_ssl_connect', 'ftp_login', 'ftp_pwd', 'ftp_cdup', 'ftp_chdir',
    'ftp_exec', 'ftp_raw', 'ftp_mkdir', 'ftp_rmdir', 'ftp_chmod', 'ftp_alloc', 'ftp_nlist',
    'ftp_rawlist', 'ftp_mlsd', 'ftp_systype', 'ftp_fget', 'ftp_nb_fget', 'ftp_pasv', 'ftp_get',
    'ftp_nb_get', 'ftp_nb_continue', 'ftp_fput', 'ftp_nb_fput', 'ftp_put', 'ftp_append',
    'ftp_nb_put', 'ftp_size', 'ftp_mdtm', 'ftp_rename', 'ftp_delete', 'ftp_site', 'ftp_close',
    'ftp_quit', 'ftp_set_option', 'ftp_get_option',
];
$missing = [];
foreach ($functions as $function) {
    if (!function_exists($function) || !is_callable($function)) {
        $missing[] = $function;
    }
}
echo count($functions), " functions, ", count($missing), " missing\n";
var_dump(function_exists('ftp_nope'), function_exists('FTP_Connect'));
var_dump(class_exists('FTP\Connection'), class_exists('ftp\connection'), extension_loaded('ftp'));
var_dump(FTP_ASCII, FTP_TEXT, FTP_BINARY, FTP_IMAGE, FTP_AUTORESUME, FTP_TIMEOUT_SEC);
var_dump(FTP_AUTOSEEK, FTP_USEPASVADDRESS, FTP_FAILED, FTP_FINISHED, FTP_MOREDATA);
var_dump(defined('FTP_BINARY'), constant('FTP_MOREDATA'));
$class = new ReflectionClass('FTP\Connection');
var_dump($class->getName(), $class->isFinal(), $class->isInternal());
var_dump(count($class->getMethods()), count($class->getProperties()), $class->getConstructor());
$reflected = new ReflectionFunction('ftp_get');
var_dump($reflected->getNumberOfParameters(), $reflected->getNumberOfRequiredParameters());
foreach ($reflected->getParameters() as $parameter) {
    echo $parameter->getName(), $parameter->isOptional() ? "?" : "", " ";
}
echo "\n";
"#,
        None,
        PhpVersion::default(),
    );
    assert!(run.success, "{}", run.output);
    assert_expect(
        &run.output,
        r#"36 functions, 0 missing
bool(false)
bool(true)
bool(true)
bool(true)
bool(true)
int(1)
int(1)
int(2)
int(2)
int(-1)
int(0)
int(1)
int(2)
int(0)
int(1)
int(2)
bool(true)
int(2)
string(14) "FTP\Connection"
bool(true)
bool(true)
int(0)
int(0)
NULL
int(5)
int(3)
ftp local_filename remote_filename mode? offset? "#,
    );
}

/// An `FTP\Connection` is an opaque final object: it cannot be cloned, serialized,
/// constructed or given properties, it exposes nothing to casts or `var_dump`, and a
/// refused clone leaves the connection open. Closing twice is allowed; any other use of
/// a closed connection throws, and a non-connection argument is a `TypeError`.
#[test]
fn test_ftp_connection_object_semantics() {
    let run = run_ftp(
        r#"<?php
$ftp = ftp_connect('127.0.0.1', {PORT});
var_dump($ftp instanceof FTP\Connection, get_class($ftp), is_object($ftp), gettype($ftp));
var_dump($ftp);
var_dump(ftp_login($ftp, 'user', 'pass'));
try { $copy = clone $ftp; echo "cloned\n"; } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { echo serialize($ftp), "\n"; } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { unserialize('O:14:"FTP\Connection":0:{}'); echo "unserialized\n"; } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { $other = new FTP\Connection(); echo "constructed\n"; } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { $ftp->foo = 1; echo "dynamic\n"; } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
var_dump(isset($ftp->foo));
var_dump((array) $ftp, json_encode($ftp), get_object_vars($ftp));
var_dump((bool) $ftp, $ftp == $ftp, $ftp === $ftp);
// The refused clone and serialization left the connection usable.
var_dump(ftp_pwd($ftp));
var_dump(ftp_close($ftp));
var_dump(ftp_close($ftp), ftp_quit($ftp));
try { ftp_pwd($ftp); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
foreach ([null, true, 5, 1.5, "x", [], new stdClass()] as $value) {
    try { ftp_pwd($value); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
}
$stream = fopen('php://memory', 'r');
try { ftp_login($stream, 'user', 'pass'); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
echo "done\n";
"#,
        FtpScenario::default(),
    );
    assert_expect(
        &run.output,
        r#"bool(true)
string(14) "FTP\Connection"
bool(true)
string(6) "object"
object(FTP\Connection)#1 (0) {
}
bool(true)
Error: Trying to clone an uncloneable object of class FTP\Connection
Exception: Serialization of 'FTP\Connection' is not allowed
Exception: Unserialization of 'FTP\Connection' is not allowed
Error: Cannot directly construct FTP\Connection, use ftp_connect() or ftp_ssl_connect() instead
Error: Cannot create dynamic property FTP\Connection::$foo
bool(false)
array(0) {
}
string(2) "{}"
array(0) {
}
bool(true)
bool(true)
bool(true)
string(1) "/"
bool(true)
bool(true)
bool(true)
ValueError: FTP\Connection is already closed
TypeError: ftp_pwd(): Argument #1 ($ftp) must be of type FTP\Connection, null given
TypeError: ftp_pwd(): Argument #1 ($ftp) must be of type FTP\Connection, true given
TypeError: ftp_pwd(): Argument #1 ($ftp) must be of type FTP\Connection, int given
TypeError: ftp_pwd(): Argument #1 ($ftp) must be of type FTP\Connection, float given
TypeError: ftp_pwd(): Argument #1 ($ftp) must be of type FTP\Connection, string given
TypeError: ftp_pwd(): Argument #1 ($ftp) must be of type FTP\Connection, array given
TypeError: ftp_pwd(): Argument #1 ($ftp) must be of type FTP\Connection, stdClass given
TypeError: ftp_login(): Argument #1 ($ftp) must be of type FTP\Connection, resource given
done"#,
    );
    assert_eq!(run.masked_commands(), [
            "USER user",
            "PASS pass",
            "PWD",
            "QUIT",
        ]);
}

/// The functions are ordinary PHP functions: reachable from a namespace without a
/// leading backslash, case-insensitively, with named arguments, as callable strings,
/// through `call_user_func*()` and as first-class callables. `FTP\Connection` works as a
/// parameter and return type after an `instanceof` check.
#[test]
fn test_ftp_callable_forms_named_arguments_and_namespaces() {
    let run = run_ftp(
        r#"<?php
namespace App;

use FTP\Connection;

function open(int $port): Connection
{
    $ftp = \ftp_connect('127.0.0.1', $port);
    if (!$ftp instanceof Connection) {
        throw new \RuntimeException('no connection');
    }
    return $ftp;
}

function where(Connection $ftp): string
{
    return (string) ftp_pwd($ftp);
}

$ftp = open({PORT});
var_dump(FTP_Login($ftp, password: 'pass', username: 'user'));
var_dump(where($ftp));
var_dump(\call_user_func('ftp_systype', $ftp));
$name = 'ftp_pwd';
var_dump($name($ftp));
$chdir = ftp_chdir(...);
var_dump($chdir($ftp, 'mydir'), where($ftp));
var_dump(ftp_get_option(option: FTP_TIMEOUT_SEC, ftp: $ftp));
var_dump(\call_user_func_array('ftp_cdup', [$ftp]), where($ftp));
var_dump(ftp_close($ftp));
"#,
        FtpScenario::default(),
    );
    assert_expect(
        &run.output,
        r#"bool(true)
string(1) "/"
string(4) "UNIX"
string(1) "/"
bool(true)
string(6) "/mydir"
int(90)
bool(true)
string(1) "/"
bool(true)"#,
    );
    assert_eq!(run.masked_commands(), [
            "USER user",
            "PASS pass",
            "PWD",
            "SYST",
            "CWD mydir",
            "PWD",
            "CDUP",
            "PWD",
            "QUIT",
        ]);
}

/// `ftp_pasv()` switches every later data connection to `PASV`, for listings, blocking
/// transfers in both directions and non-blocking transfers, and switching it off
/// returns to `PORT`.
#[test]
fn test_ftp_passive_and_active_transfers() {
    let run = run_ftp(
        r#"<?php
$ftp = ftp_connect('127.0.0.1', {PORT});
var_dump(ftp_login($ftp, 'user', 'pass'));
var_dump(ftp_pasv($ftp, true));
var_dump(ftp_nlist($ftp, '.'));
var_dump(count(ftp_rawlist($ftp, '')));
$local = __DIR__ . '/story.txt';
var_dump(ftp_get($ftp, $local, 'a story.txt', FTP_ASCII));
var_dump(file_get_contents($local));
$memory = fopen('php://memory', 'w+');
var_dump(ftp_fget($ftp, $memory, 'fget.txt', FTP_BINARY));
rewind($memory);
var_dump(stream_get_contents($memory));
var_dump(ftp_put($ftp, 'test.php', __FILE__, FTP_BINARY));
var_dump(ftp_nb_get($ftp, $local, 'mediumfile.txt', FTP_BINARY));
$steps = 0;
do {
    $status = ftp_nb_continue($ftp);
    $steps++;
} while ($status === FTP_MOREDATA);
var_dump($status === FTP_FINISHED, $steps > 0, strlen(file_get_contents($local)));
var_dump(ftp_pasv($ftp, false));
var_dump(ftp_get($ftp, $local, 'fget.txt', FTP_ASCII), file_get_contents($local));
var_dump(ftp_close($ftp));
"#,
        FtpScenario::default(),
    );
    assert_expect(
        &run.output,
        r#"bool(true)
bool(true)
array(3) {
  [0]=>
  string(5) "file1"
  [1]=>
  string(5) "file1"
  [2]=>
  string(9) "file
b0rk"
}
int(19)
bool(true)
string(34) "For sale: baby shoes, never worn.
"
bool(true)
string(14) "BINARYFooBar
"
bool(true)
int(2)
bool(true)
bool(true)
int(5140)
bool(true)
bool(true)
string(12) "ASCIIFooBar
"
bool(true)"#,
    );
    assert_eq!(run.masked_commands(), [
            "USER user",
            "PASS pass",
            "PASV",
            "TYPE A",
            "NLST .",
            "PASV",
            "LIST",
            "PASV",
            "RETR a story.txt",
            "TYPE I",
            "PASV",
            "RETR fget.txt",
            "PASV",
            "STOR test.php",
            "PASV",
            "RETR mediumfile.txt",
            "TYPE A",
            "PORT *",
            "RETR fget.txt",
            "QUIT",
        ]);
}

/// `ftp_ssl_connect()` negotiates `AUTH TLS` at login and protects data connections
/// with `PROT P`. Each data connection, active or passive, resumes the control
/// connection's TLS session, which this server requires like `require_ssl_reuse=YES`.
#[test]
fn test_ftp_tls_session_protects_data_connections() {
    let run = run_ftp(
        r#"<?php
$ftp = ftp_ssl_connect('127.0.0.1', {PORT});
var_dump($ftp instanceof FTP\Connection);
var_dump(ftp_login($ftp, 'user', 'pass'));
var_dump(ftp_pwd($ftp), ftp_systype($ftp));
$local = __DIR__ . '/story.txt';
// Active mode: the server connects back and the data connection resumes the TLS session.
var_dump(ftp_get($ftp, $local, 'a story.txt', FTP_BINARY), file_get_contents($local));
var_dump(ftp_pasv($ftp, true));
var_dump(ftp_nlist($ftp, '.'));
var_dump(ftp_put($ftp, 'test.php', __FILE__, FTP_BINARY));
$memory = fopen('php://memory', 'w+');
$status = ftp_nb_fget($ftp, $memory, 'mediumfile.txt', FTP_BINARY);
while ($status === FTP_MOREDATA) {
    $status = ftp_nb_continue($ftp);
}
var_dump($status === FTP_FINISHED, ftell($memory));
var_dump(ftp_close($ftp));
"#,
        FtpScenario {
            tls: Some(tls_identity()),
            require_session_reuse: true,
            ..FtpScenario::default()
        },
    );
    assert_expect(
        &run.output,
        r#"bool(true)
bool(true)
string(1) "/"
string(4) "UNIX"
bool(true)
string(35) "For sale: baby shoes, never worn.
"
bool(true)
array(3) {
  [0]=>
  string(5) "file1"
  [1]=>
  string(5) "file1"
  [2]=>
  string(9) "file
b0rk"
}
bool(true)
bool(true)
int(5140)
bool(true)"#,
    );
    assert_eq!(run.masked_commands(), [
            "AUTH TLS",
            "PBSZ 0",
            "PROT P",
            "USER user",
            "PASS pass",
            "PWD",
            "SYST",
            "TYPE I",
            "PORT *",
            "RETR a story.txt",
            "!data TLS resumed=true",
            "PASV",
            "TYPE A",
            "NLST .",
            "!data TLS resumed=true",
            "TYPE I",
            "PASV",
            "STOR test.php",
            "!data TLS resumed=true",
            "PASV",
            "RETR mediumfile.txt",
            "!data TLS resumed=true",
            "QUIT",
        ]);
}

/// Over IPv6 the active data port is announced with `EPRT` and passive mode asks for
/// `EPSV`, as php-src does for a non-IPv4 control connection.
#[test]
fn test_ftp_ipv6_uses_extended_commands() {
    if !FtpServer::ipv6_available() {
        eprintln!("skipping test_ftp_ipv6_uses_extended_commands: no IPv6 loopback");
        return;
    }
    let run = run_ftp(
        r#"<?php
$ftp = ftp_connect('::1', {PORT});
var_dump($ftp instanceof FTP\Connection, ftp_login($ftp, 'user', 'pass'));
$memory = fopen('php://memory', 'w+');
// Active mode over IPv6 announces the data port with EPRT.
var_dump(ftp_fget($ftp, $memory, 'a story.txt', FTP_BINARY));
// Passive mode over IPv6 asks for EPSV.
var_dump(ftp_pasv($ftp, true), ftp_nlist($ftp, '.'));
rewind($memory);
var_dump(stream_get_contents($memory));
var_dump(ftp_close($ftp));
"#,
        FtpScenario {
            ipv6: true,
            ..FtpScenario::default()
        },
    );
    assert_expect(
        &run.output,
        r#"bool(true)
bool(true)
bool(true)
bool(true)
array(3) {
  [0]=>
  string(5) "file1"
  [1]=>
  string(5) "file1"
  [2]=>
  string(9) "file
b0rk"
}
string(35) "For sale: baby shoes, never worn.
"
bool(true)"#,
    );
    assert_eq!(run.masked_commands(), [
            "USER user",
            "PASS pass",
            "TYPE I",
            "EPRT |2|::1|*|",
            "RETR a story.txt",
            "EPSV",
            "TYPE A",
            "NLST .",
            "QUIT",
        ]);
}

/// Options round-trip through `ftp_set_option()` / `ftp_get_option()`, and invalid
/// options, values, modes, paths and streams raise PHP's `TypeError` and `ValueError`
/// messages before any command is sent. A missing local file and a stray
/// `ftp_nb_continue()` warn under the calling function's name and the caller's line.
#[test]
fn test_ftp_options_and_argument_errors() {
    let run = run_ftp(
        r#"<?php
$ftp = ftp_connect('127.0.0.1', {PORT}, 30);
ftp_login($ftp, 'user', 'pass');
var_dump(ftp_get_option($ftp, FTP_TIMEOUT_SEC), ftp_get_option($ftp, FTP_AUTOSEEK), ftp_get_option($ftp, FTP_USEPASVADDRESS));
var_dump(ftp_set_option($ftp, FTP_TIMEOUT_SEC, 7), ftp_set_option($ftp, FTP_AUTOSEEK, false), ftp_set_option($ftp, FTP_USEPASVADDRESS, false));
var_dump(ftp_get_option($ftp, FTP_TIMEOUT_SEC), ftp_get_option($ftp, FTP_AUTOSEEK), ftp_get_option($ftp, FTP_USEPASVADDRESS));
foreach ([[FTP_TIMEOUT_SEC, 0], [FTP_TIMEOUT_SEC, "5"], [FTP_AUTOSEEK, 1], [FTP_USEPASVADDRESS, "yes"], [99, true]] as [$option, $value]) {
    try {
        var_dump(ftp_set_option($ftp, $option, $value));
    } catch (Throwable $e) {
        echo get_class($e), ": ", $e->getMessage(), "\n";
    }
}
try { ftp_get_option($ftp, 99); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { ftp_get($ftp, "a\0b", 'x'); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { ftp_get($ftp, 'local', 'x', 7); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { ftp_fput($ftp, 'x', 'not a stream'); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
try { ftp_connect('127.0.0.1', {PORT}, -1); } catch (Throwable $e) { echo get_class($e), ": ", $e->getMessage(), "\n"; }
var_dump(ftp_nb_continue($ftp));
var_dump(ftp_put($ftp, 'remote', __DIR__ . '/missing-file.txt'));
var_dump(ftp_close($ftp));
"#,
        FtpScenario::default(),
    );
    assert_expectf(
        &run.output,
        r#"int(30)
bool(true)
bool(true)
bool(true)
bool(true)
bool(true)
int(7)
bool(false)
bool(false)
ValueError: ftp_set_option(): Argument #3 ($value) must be greater than 0 for the FTP_TIMEOUT_SEC option
TypeError: ftp_set_option(): Argument #3 ($value) must be of type int for the FTP_TIMEOUT_SEC option, string given
TypeError: ftp_set_option(): Argument #3 ($value) must be of type bool for the FTP_AUTOSEEK option, int given
TypeError: ftp_set_option(): Argument #3 ($value) must be of type bool for the FTP_USEPASVADDRESS option, string given
ValueError: ftp_set_option(): Argument #2 ($option) must be one of FTP_TIMEOUT_SEC, FTP_AUTOSEEK, or FTP_USEPASVADDRESS
ValueError: ftp_get_option(): Argument #2 ($option) must be one of FTP_TIMEOUT_SEC, FTP_AUTOSEEK, or FTP_USEPASVADDRESS
ValueError: ftp_get(): Argument #2 ($local_filename) must not contain any null bytes
ValueError: ftp_get(): Argument #4 ($mode) must be either FTP_ASCII or FTP_BINARY
TypeError: ftp_fput(): Argument #3 ($stream) must be of type resource, string given
ValueError: ftp_connect(): Argument #3 ($timeout) must be greater than 0

Warning: ftp_nb_continue(): No non-blocking transfer to continue in %stest.php on line 19
int(0)

Warning: ftp_put(%smissing-file.txt): Failed to open stream: No such file or directory in %stest.php on line 20
bool(false)
bool(true)"#,
    );
    assert_eq!(run.masked_commands(), [
            "USER user",
            "PASS pass",
            "QUIT",
        ]);
}

/// A connection that goes out of scope closes its socket without sending `QUIT`, as
/// php-src's object destructor does, and a refused connection returns `false` without a
/// warning.
#[test]
fn test_ftp_connection_closes_when_it_goes_out_of_scope() {
    let run = run_ftp(
        r#"<?php
function session(int $port): string
{
    $ftp = ftp_connect('127.0.0.1', $port);
    ftp_login($ftp, 'user', 'pass');
    return (string) ftp_systype($ftp);
}
// The connection goes out of scope without ftp_close(): the socket is closed, no QUIT is sent.
var_dump(session({PORT}));
var_dump(ftp_connect('127.0.0.1', 1));
echo "done\n";
"#,
        FtpScenario::default(),
    );
    assert_expect(
        &run.output,
        r#"string(4) "UNIX"
bool(false)
done"#,
    );
    assert_eq!(run.masked_commands(), [
            "USER user",
            "PASS pass",
            "SYST",
        ]);
}

/// A literal `eval()` that names the surface pulls in the prelude: connections created
/// in eval are real `FTP\Connection` objects shared with compiled code, and transfers,
/// constants and exceptions behave the same inside it.
#[test]
fn test_ftp_surface_inside_literal_eval() {
    let run = run_ftp(
        r#"<?php
$port = {PORT};
$ftp = eval('return ftp_connect("127.0.0.1", $port);');
var_dump($ftp instanceof FTP\Connection);
var_dump(eval('return ftp_login($ftp, "user", "pass");'));
$memory = fopen("php://memory", "w+");
eval('
var_dump(ftp_fget($ftp, $memory, "a story.txt", FTP_ASCII));
var_dump(ftp_pwd($ftp), FTP_BINARY);
var_dump(ftp_alloc($ftp, 1024, $reply), $reply);
try {
    ftp_get_option($ftp, 99);
} catch (ValueError $e) {
    echo $e->getMessage(), "\n";
}
var_dump(get_class($ftp), function_exists("ftp_mlsd"), class_exists("FTP\\\\Connection"));
');
rewind($memory);
var_dump(stream_get_contents($memory));
var_dump(ftp_close($ftp));
"#,
        FtpScenario::default(),
    );
    assert_expect(
        &run.output,
        r#"bool(true)
bool(true)
bool(true)
string(1) "/"
int(2)
bool(true)
string(20) "1024 bytes allocated"
ftp_get_option(): Argument #2 ($option) must be one of FTP_TIMEOUT_SEC, FTP_AUTOSEEK, or FTP_USEPASVADDRESS
string(14) "FTP\Connection"
bool(true)
bool(true)
string(34) "For sale: baby shoes, never worn.
"
bool(true)"#,
    );
    assert_eq!(run.masked_commands(), [
            "USER user",
            "PASS pass",
            "TYPE A",
            "PORT *",
            "RETR a story.txt",
            "PWD",
            "ALLO 1024",
            "QUIT",
        ]);
}

/// A connection returned as `mixed` passes to parameters, return types and promoted
/// properties declared `FTP\Connection`, and survives a trip through an array, without
/// an explicit check.
#[test]
fn test_ftp_connection_crosses_typed_boundaries() {
    let run = run_ftp(
        r#"<?php
function where(FTP\Connection $ftp): string
{
    return (string) ftp_pwd($ftp);
}

function open(int $port): FTP\Connection|false
{
    return ftp_connect('127.0.0.1', $port);
}

class Client
{
    public function __construct(private FTP\Connection $ftp)
    {
    }

    public function system(): string|false
    {
        return ftp_systype($this->ftp);
    }
}

$ftp = open({PORT});
var_dump($ftp instanceof FTP\Connection);
var_dump(ftp_login($ftp, 'user', 'pass'));
var_dump(where($ftp));
$client = new Client($ftp);
var_dump($client->system());
$list = ['main' => $ftp];
var_dump(where($list['main']));
$length = 0;
foreach (ftp_nlist($ftp, '.') ?: [] as $name) {
    $length += strlen($name);
}
var_dump($length);
var_dump(ftp_close($ftp));
"#,
        FtpScenario::default(),
    );
    assert_expect(
        &run.output,
        r#"bool(true)
bool(true)
string(1) "/"
string(4) "UNIX"
string(1) "/"
int(19)
bool(true)"#,
    );
    assert_eq!(run.masked_commands(), [
            "USER user",
            "PASS pass",
            "PWD",
            "SYST",
            "TYPE A",
            "PORT *",
            "NLST .",
            "QUIT",
        ]);
}

/// A local file that cannot be opened is reported under the ftp function's name with
/// the path and the C library's reason, for reading and for writing, and no command is
/// sent for it.
#[test]
fn test_ftp_local_open_failures_name_the_path_and_reason() {
    let run = run_ftp(
        r#"<?php
$ftp = ftp_connect('127.0.0.1', {PORT});
ftp_login($ftp, 'user', 'pass');
var_dump(ftp_put($ftp, 'remote', __DIR__ . '/missing-file.txt'));
var_dump(ftp_get($ftp, __DIR__ . '/missing-directory/local.txt', 'a story.txt'));
var_dump(ftp_append($ftp, 'remote', __DIR__ . '/missing-file.txt'));
var_dump(ftp_nb_put($ftp, 'remote', __DIR__ . '/missing-file.txt'));
var_dump(ftp_nb_get($ftp, __DIR__, 'a story.txt'));
var_dump(ftp_close($ftp));
"#,
        FtpScenario::default(),
    );
    assert_expectf(
        &run.output,
        r#"
Warning: ftp_put(%smissing-file.txt): Failed to open stream: No such file or directory in %stest.php on line 4
bool(false)

Warning: ftp_get(%smissing-directory/local.txt): Failed to open stream: No such file or directory in %stest.php on line 5

Warning: ftp_get(): Error opening %smissing-directory/local.txt in %stest.php on line 5
bool(false)

Warning: ftp_append(%smissing-file.txt): Failed to open stream: No such file or directory in %stest.php on line 6
bool(false)

Warning: ftp_nb_put(%smissing-file.txt): Failed to open stream: No such file or directory in %stest.php on line 7
bool(false)

Warning: ftp_nb_get(%s): Failed to open stream: Is a directory in %stest.php on line 8

Warning: ftp_nb_get(): Error opening %s in %stest.php on line 8
bool(false)
bool(true)"#,
    );
    assert_eq!(run.masked_commands(), [
            "USER user",
            "PASS pass",
            "QUIT",
        ]);
}

/// PHP 8.6 stopped naming the path in the "Failed to open stream" warning; the PHP 8.6
/// profile follows it.
#[test]
fn test_ftp_local_open_failures_omit_the_path_on_php_86() {
    let run = run_ftp_program(
        r#"<?php
$ftp = ftp_connect('127.0.0.1', {PORT});
ftp_login($ftp, 'user', 'pass');
var_dump(ftp_put($ftp, 'remote', __DIR__ . '/missing-file.txt'));
var_dump(ftp_get($ftp, __DIR__ . '/missing-directory/local.txt', 'a story.txt'));
var_dump(ftp_append($ftp, 'remote', __DIR__ . '/missing-file.txt'));
var_dump(ftp_nb_put($ftp, 'remote', __DIR__ . '/missing-file.txt'));
var_dump(ftp_nb_get($ftp, __DIR__, 'a story.txt'));
var_dump(ftp_close($ftp));
"#,
        Some(FtpScenario::default()),
        PhpVersion::Php86,
    );
    assert!(run.success, "{}", run.output);
    assert_expectf(
        &run.output,
        r#"
Warning: ftp_put(): Failed to open stream: No such file or directory in %stest.php on line 4
bool(false)

Warning: ftp_get(): Failed to open stream: No such file or directory in %stest.php on line 5

Warning: ftp_get(): Error opening %smissing-directory/local.txt in %stest.php on line 5
bool(false)

Warning: ftp_append(): Failed to open stream: No such file or directory in %stest.php on line 6
bool(false)

Warning: ftp_nb_put(): Failed to open stream: No such file or directory in %stest.php on line 7
bool(false)

Warning: ftp_nb_get(): Failed to open stream: Is a directory in %stest.php on line 8

Warning: ftp_nb_get(): Error opening %s in %stest.php on line 8
bool(false)
bool(true)"#,
    );
    assert_eq!(run.masked_commands(), [
            "USER user",
            "PASS pass",
            "QUIT",
        ]);
}

/// A resume attempt reports the missing file before retrying in create mode.
#[test]
fn test_ftp_resume_missing_local_file_reports_open_failure_and_creates_it() {
    let source = r#"<?php
$ftp = ftp_connect('127.0.0.1', {PORT});
ftp_login($ftp, 'user', 'pass');
var_dump(ftp_get($ftp, 'blocking.txt', 'fgetresume.txt', FTP_BINARY, 1));
var_dump(bin2hex(file_get_contents('blocking.txt')));
$status = ftp_nb_get($ftp, 'nonblocking.txt', 'fgetresume.txt', FTP_ASCII, 1);
while ($status === FTP_MOREDATA) {
    $status = ftp_nb_continue($ftp);
}
var_dump($status, bin2hex(file_get_contents('nonblocking.txt')));
var_dump(ftp_close($ftp));
"#;
    for (profile, get, nb_get) in [
        (PhpVersion::Php85, "ftp_get(blocking.txt)", "ftp_nb_get(nonblocking.txt)"),
        (PhpVersion::Php86, "ftp_get()", "ftp_nb_get()"),
    ] {
        let run = run_ftp_program(source, Some(FtpScenario::default()), profile);
        assert!(run.success, "{}", run.output);
        assert_expectf(
            &run.output,
            &format!(
                r#"
Warning: {get}: Failed to open stream: No such file or directory in %stest.php on line 4
bool(true)
string(12) "004261720d0a"

Warning: {nb_get}: Failed to open stream: No such file or directory in %stest.php on line 6
int(1)
string(10) "004261720a"
bool(true)"#
            ),
        );
    }
}

/// `--with-ftp` declares the surface for a program whose only use is inside `eval()`
/// source the compiler cannot read, and reports the extension as loaded.
#[test]
fn test_ftp_with_flag_serves_opaque_eval() {
    let server = FtpServer::start(FtpScenario::default());
    let source = format!(
        r#"<?php
$code = 'function probe($port) {{
    $ftp = ftp_connect("127.0.0.1", $port);
    $ok = ftp_login($ftp, "user", "pass");
    return [get_class($ftp), $ok, ftp_systype($ftp), ftp_close($ftp), FTP_BINARY];
}}';
eval($argc > 0 ? $code : '');
var_dump(extension_loaded("ftp"), probe({port}));
"#,
        port = server.port()
    );
    let out = compile_cli_file_and_run_with_flags(&source, &["--with-ftp"]);
    let commands = server.shutdown();
    assert_eq!(
        out,
        "bool(true)\narray(5) {\n  [0]=>\n  string(14) \"FTP\\Connection\"\n  [1]=>\n  bool(true)\n  \
         [2]=>\n  string(4) \"UNIX\"\n  [3]=>\n  bool(true)\n  [4]=>\n  int(2)\n}\n"
    );
    assert_eq!(commands, ["USER user", "PASS pass", "SYST", "QUIT"]);
}

/// Native PHP and opaque eval expose only the public surface of a live connection.
#[test]
fn test_ftp_session_implementation_is_not_visible_to_php() {
    let run = run_ftp(
        r#"<?php
function elephc_ftp_user_probe(): bool { return true; }
$ftp = ftp_connect('127.0.0.1', {PORT});
ftp_login($ftp, 'user', 'pass');
$name = $argc > 0 ? 'elephc_ftp_warnings_clear' : 'elephc_ftp_out_len';
$member = $argc > 0 ? '__elephc_session' : '__elephc_minting';
var_dump(function_exists($name), is_callable($name), function_exists('__elephc_ftp_out'));
var_dump(is_callable('elephc_ftp_user_probe'), elephc_ftp_user_probe());
var_dump(property_exists($ftp, '__elephc_session'), isset($ftp->{$member}));
var_dump(is_callable(['FTP\Connection', '__elephc_create']));
$code = 'return [
    function_exists($name),
    is_callable($name),
    isset($ftp->{$member}),
    is_callable(["FTP\\\\Connection", "__elephc_create"]),
];';
foreach (eval($argc > 0 ? $code : '') as $visible) {
    var_dump($visible);
}
var_dump(ftp_pwd($ftp), ftp_close($ftp));
"#,
        FtpScenario::default(),
    );
    assert_expect(
        &run.output,
        "bool(false)\nbool(false)\nbool(false)\nbool(true)\nbool(true)\nbool(false)\nbool(false)\nbool(false)\n\
         bool(false)\nbool(false)\nbool(false)\nbool(false)\nstring(1) \"/\"\nbool(true)",
    );
    assert_eq!(run.commands, ["USER user", "PASS pass", "PWD", "QUIT"]);
}

/// The `FTP_*` constants are predefined: a program that only reads them declares no
/// ftp function and never references the bridge.
#[test]
fn test_ftp_constants_alone_do_not_link_the_bridge() {
    let source = "<?php echo FTP_BINARY, FTP_AUTORESUME, FTP_MOREDATA, \"\\n\";";
    let (runs, asm) = compile_and_run_capture_and_asm_per_argv(source, &[&[]]);
    assert_eq!(runs[0].stdout, "2-12\n");
    assert!(!asm.contains("elephc_ftp_"), "the constants must not pull in the bridge");
    assert!(!asm.contains("ftp_connect"), "the constants must not declare the functions");
}

/// A throwing write of the final bare CR leaves the control connection usable on both paths.
#[test]
fn test_ftp_review_tail_write_exception_finishes_transfer() {
    let source = r#"<?php
class FtpTailWriter {
    public mixed $context;

    public function stream_open(string $path, string $mode, int $options, ?string &$opened_path): bool {
        return true;
    }

    public function stream_write(string $data): int {
        if (str_ends_with($data, "\r")) {
            throw new Exception("tail write failed");
        }
        return strlen($data);
    }
}
stream_wrapper_register('ftptail', FtpTailWriter::class);
$ftp = ftp_connect('127.0.0.1', {PORT}, 2);
ftp_login($ftp, 'user', 'pass');
$stream = fopen('ftptail://file', 'wb');
try {
    if (PHP_VERSION_ID >= 80600) {
        ftp_fget($ftp, $stream, 'trailing_cr', FTP_ASCII);
    } else {
        $status = ftp_nb_fget($ftp, $stream, 'trailing_cr', FTP_ASCII);
        while ($status === FTP_MOREDATA) {
            $status = ftp_nb_continue($ftp);
        }
    }
} catch (Exception $error) {
    echo $error->getMessage(), "\n";
}
var_dump(ftp_pwd($ftp), ftp_close($ftp));
fclose($stream);
"#;
    for version in [PhpVersion::Php85, PhpVersion::Php86] {
        let run = run_ftp_program(source, Some(FtpScenario::default()), version);
        assert!(run.success, "{}", run.output);
        assert_expect(&run.output, "tail write failed\nstring(1) \"/\"\nbool(true)");
        assert_eq!(
            run.masked_commands(),
            [
                "USER user", "PASS pass", "TYPE A", "PORT *", "RETR trailing_cr", "PWD", "QUIT",
            ]
        );
    }
}

/// Userspace stream wrappers see the text modes and keep their warning and exception behavior.
#[test]
fn test_ftp_review_local_wrapper_modes_and_diagnostics() {
    let run = run_ftp(
        r#"<?php
class FtpLocalWrapper {
    public mixed $context;
    private bool $throws = false;

    public function stream_open(string $path, string $mode, int $options, ?string &$opened_path): bool {
        $this->throws = str_ends_with($path, '/throw');
        echo $mode, "\n";
        if ($this->throws) {
            trigger_error('wrapper warning', E_USER_WARNING);
        }
        return true;
    }

    public function stream_read(int $count): string { return ''; }
    public function stream_eof(): bool { return true; }
    public function stream_seek(int $offset, int $whence): bool { return true; }
    public function stream_tell(): int { return 1; }
    public function stream_write(string $bytes): int { return strlen($bytes); }
    public function stream_close(): void {
        if ($this->throws) {
            throw new Exception('wrapper close failed');
        }
    }
}
function ftp_test_warning(int $number, string $message): bool {
    echo $number, ' ', $message, "\n";
    return true;
}
stream_wrapper_register('ftplocal', FtpLocalWrapper::class);
set_error_handler('ftp_test_warning');
$ftp = ftp_connect('127.0.0.1', {PORT});
ftp_login($ftp, 'user', 'pass');
try {
    var_dump(ftp_get($ftp, 'ftplocal://file/throw', 'fget.txt', FTP_ASCII));
} catch (Exception $error) {
    echo $error->getMessage(), "\n";
}
var_dump(ftp_get($ftp, 'ftplocal://file/ok', 'fgetresume.txt', FTP_ASCII, 1));
var_dump(ftp_append($ftp, 'new.txt', 'ftplocal://file/ok', FTP_ASCII));
file_put_contents('resumed.txt', 'Axxx');
var_dump(ftp_get($ftp, 'resumed.txt', 'fgetresume.txt', FTP_ASCII, 1));
var_dump(file_get_contents('resumed.txt') === "ABar\n");
var_dump(ftp_close($ftp));
"#,
        FtpScenario::default(),
    );
    assert_expect(
        &run.output,
        "wt\n512 wrapper warning\nwrapper close failed\nrt+\nbool(true)\nrt\nbool(true)\nbool(true)\nbool(true)\nbool(true)",
    );
}

/// A failed download reports the server reply even if the local wrapper throws on close.
#[test]
fn test_ftp_failed_download_warns_when_local_stream_close_throws() {
    let source = r#"<?php
class FtpFailingCloseWrapper {
    public mixed $context;

    public function stream_open(string $path, string $mode, int $options, ?string &$opened_path): bool {
        return true;
    }

    public function stream_close(): void {
        throw new Exception('wrapper close failed');
    }
}
function ftp_failed_download_warning(int $number, string $message): bool {
    echo $number, ' ', rtrim($message), "\n";
    return true;
}
function ftp_failed_download_attempts(mixed $ftp): void {
    try {
        ftp_get($ftp, 'ftpclose://file', 'absent');
    } catch (Exception $error) {
        echo $error->getMessage(), "\n";
    }
    try {
        ftp_nb_get($ftp, 'ftpclose://file', 'absent');
    } catch (Exception $error) {
        echo $error->getMessage(), "\n";
    }
}
stream_wrapper_register('ftpclose', FtpFailingCloseWrapper::class);
$ftp = ftp_connect('127.0.0.1', {PORT});
ftp_login($ftp, 'user', 'pass');
ftp_failed_download_attempts($ftp);
echo "warning handler installed\n";
set_error_handler('ftp_failed_download_warning', E_WARNING);
ftp_failed_download_attempts($ftp);
echo "notice handler installed\n";
set_error_handler('ftp_failed_download_warning', E_NOTICE);
ftp_failed_download_attempts($ftp);
var_dump(ftp_pwd($ftp), ftp_close($ftp));
"#;

    for version in [PhpVersion::Php85, PhpVersion::Php86] {
        let run = run_ftp_program(source, Some(FtpScenario::default()), version);
        assert!(run.success, "{}", run.output);
        assert_expectf(
            &run.output,
            "Warning: ftp_get(): absent: No such file or directory  in %stest.php on line 19\n\
             wrapper close failed\n\n\
             Warning: ftp_nb_get(): absent: No such file or directory  in %stest.php on line 24\n\
             wrapper close failed\nwarning handler installed\nwrapper close failed\nwrapper close failed\n\
             notice handler installed\n\n\
             Warning: ftp_get(): absent: No such file or directory  in %stest.php on line 19\n\
             wrapper close failed\n\n\
             Warning: ftp_nb_get(): absent: No such file or directory  in %stest.php on line 24\n\
             wrapper close failed\nstring(1) \"/\"\nbool(true)",
        );
    }
}

/// A stream callback sees the public FTP frame without the prelude's implementation frames.
#[test]
fn test_ftp_callback_backtrace_hides_implementation_frames() {
    let run = run_ftp(
        r#"<?php
class FtpCloseTraceWrapper {
    public mixed $context;

    public function stream_open(string $path, string $mode, int $options, ?string &$opened_path): bool {
        return true;
    }

    public function stream_close(): void {
        foreach (debug_backtrace(DEBUG_BACKTRACE_IGNORE_ARGS) as $frame) {
            echo 'frame ', $frame['function'], "\n";
        }
    }
}
stream_wrapper_register('ftpclosetrace', FtpCloseTraceWrapper::class);
$ftp = ftp_connect('127.0.0.1', {PORT});
ftp_login($ftp, 'user', 'pass');
@ftp_get($ftp, 'ftpclosetrace://file', 'absent');
ftp_close($ftp);
"#,
        FtpScenario::default(),
    );
    assert!(run.success, "{}", run.output);
    assert!(run.output.lines().any(|line| line == "frame ftp_get"), "{}", run.output);
    assert!(!run.output.contains("frame __elephc_"), "{}", run.output);
}

/// Local uploads report the failed command even when stream_close throws.
#[test]
fn test_ftp_failed_upload_warns_when_local_stream_close_throws() {
    let run = run_ftp(
        r#"<?php
class FtpFailingUploadCloseWrapper {
    public mixed $context;

    public function stream_open(string $path, string $mode, int $options, ?string &$opened_path): bool {
        return true;
    }

    public function stream_close(): void {
        throw new Exception('upload close failed');
    }
}
stream_wrapper_register('ftpuploadclose', FtpFailingUploadCloseWrapper::class);
$ftp = ftp_connect('127.0.0.1', {PORT});
ftp_login($ftp, 'user', 'pass');
try {
    ftp_put($ftp, 'remote.txt', 'ftpuploadclose://file');
} catch (Exception $error) {
    echo $error->getMessage(), "\n";
}
try {
    ftp_append($ftp, 'remote.txt', 'ftpuploadclose://file');
} catch (Exception $error) {
    echo $error->getMessage(), "\n";
}
try {
    ftp_nb_put($ftp, 'remote.txt', 'ftpuploadclose://file');
} catch (Exception $error) {
    echo $error->getMessage(), "\n";
}
ftp_close($ftp);
"#,
        FtpScenario { reject_uploads: true, ..FtpScenario::default() },
    );
    assert_expectf(
        &run.output,
        "Warning: ftp_put(): Upload refused. in %stest.php on line %d\n\
         upload close failed\n\n\
         Warning: ftp_append(): Upload refused. in %stest.php on line %d\n\
         upload close failed\n\n\
         Warning: ftp_nb_put(): Upload refused. in %stest.php on line %d\n\
         upload close failed",
    );
}

/// A failed non-blocking continuation closes its owned stream and reports the final reply.
#[test]
fn test_ftp_failed_continuation_warns_when_local_stream_close_throws() {
    let run = run_ftp(
        r#"<?php
class FtpFailingContinueCloseWrapper {
    public mixed $context;

    public function stream_open(string $path, string $mode, int $options, ?string &$opened_path): bool {
        return true;
    }

    public function stream_write(string $data): int { return strlen($data); }

    public function stream_close(): void {
        throw new Exception('continuation close failed');
    }
}
stream_wrapper_register('ftpcontinueclose', FtpFailingContinueCloseWrapper::class);
$ftp = ftp_connect('127.0.0.1', {PORT});
ftp_login($ftp, 'user', 'pass');
$status = ftp_nb_get($ftp, 'ftpcontinueclose://file', 'a story.txt');
var_dump($status === FTP_MOREDATA);
try {
    while ($status === FTP_MOREDATA) {
        $status = ftp_nb_continue($ftp);
    }
} catch (Exception $error) {
    echo $error->getMessage(), "\n";
}
var_dump(ftp_pwd($ftp), ftp_close($ftp));
"#,
        FtpScenario { final_data_reply: Some(b"451 Transfer halted.\r\n"), ..FtpScenario::default() },
    );
    assert_expectf(
        &run.output,
        "bool(true)\n\nWarning: ftp_nb_continue(): Transfer halted. in %stest.php on line %d\n\
         continuation close failed\nstring(1) \"/\"\nbool(true)",
    );
}

/// Reflection refuses to allocate the final internal connection without its constructor.
#[test]
fn test_ftp_reflection_refuses_constructorless_connection() {
    let run = run_ftp_program(
        r#"<?php
$reflect = new ReflectionClass('FTP\Connection');
var_dump($reflect->isReadOnly(), count($reflect->getStaticProperties()));
var_dump($reflect->getStaticPropertyValue('__elephc_minting', 'hidden'));
try {
    $reflect->newInstanceWithoutConstructor();
} catch (ReflectionException $error) {
    echo "constructor required\n";
}
$code = 'try {
    (new ReflectionClass("FTP\\\\Connection"))->newInstanceWithoutConstructor();
} catch (ReflectionException $error) {
    echo "eval constructor required\n";
}';
eval($argc > 0 ? $code : '');
"#,
        None,
        PhpVersion::default(),
    );
    assert!(run.success, "{}", run.output);
    assert_expect(&run.output, "bool(false)\nint(0)\nstring(6) \"hidden\"\nconstructor required\neval constructor required");
}

/// The legacy profiles let a stream callback finish after closing its FTP connection.
#[test]
fn test_ftp_legacy_close_during_stream_callback() {
    let run = run_ftp_program(
        r#"<?php
class FtpLegacyCloseWrapper {
    public mixed $context;
    public static mixed $connection;

    public function stream_open(string $path, string $mode, int $options, ?string &$opened_path): bool {
        return true;
    }

    public function stream_write(string $data): int {
        ftp_close(self::$connection);
        echo "callback continued\n";
        return strlen($data);
    }
}
stream_wrapper_register('ftplegacyclose', FtpLegacyCloseWrapper::class);
$ftp = ftp_connect('127.0.0.1', {PORT});
ftp_login($ftp, 'user', 'pass');
FtpLegacyCloseWrapper::$connection = $ftp;
@ftp_get($ftp, 'ftplegacyclose://file', 'a story.txt');
var_dump(ftp_close($ftp));
"#,
        Some(FtpScenario::default()),
        PhpVersion::Php83,
    );
    assert!(run.success, "{}", run.output);
    assert_expect(&run.output, "callback continued\nbool(true)");
    assert_eq!(run.commands.iter().filter(|command| command.as_str() == "QUIT").count(), 1);
}

/// PHP 8.3 allows a callback to start a new non-blocking transfer.
#[test]
fn test_ftp_legacy_callback_can_start_another_transfer() {
    let run = run_ftp_program(
        r#"<?php
class FtpLegacyRestartWrapper {
    public mixed $context;
    public static mixed $connection;
    public static bool $started = false;

    public function stream_open(string $path, string $mode, int $options, ?string &$opened_path): bool {
        return true;
    }

    public function stream_write(string $data): int {
        if (!self::$started) {
            self::$started = true;
            var_dump(ftp_nb_get(self::$connection, 'legacy-restart.tmp', 'a story.txt'));
        }
        return strlen($data);
    }
}
stream_wrapper_register('ftplegacyrestart', FtpLegacyRestartWrapper::class);
$ftp = ftp_connect('127.0.0.1', {PORT});
ftp_login($ftp, 'user', 'pass');
FtpLegacyRestartWrapper::$connection = $ftp;
@ftp_get($ftp, 'ftplegacyrestart://file', 'a story.txt');
ftp_close($ftp);
"#,
        Some(FtpScenario::default()),
        PhpVersion::Php83,
    );
    assert!(run.success, "{}", run.output);
    assert_eq!(run.commands.iter().filter(|command| command.starts_with("RETR ")).count(), 2,
        "commands: {:?}\noutput: {}", run.commands, run.output);
    assert_expect(&run.output, "int(2)");
}

/// PHP 8.3 permits a large FTPS timeout and PHP 8.4 validates its upper bound.
#[test]
fn test_ftp_timeout_ceiling_tracks_the_php_profile() {
    let source = r#"<?php
try {
    $ftp = ftp_ssl_connect('127.0.0.1', {PORT}, PHP_INT_MAX);
    var_dump(ftp_set_option($ftp, FTP_TIMEOUT_SEC, PHP_INT_MAX));
    var_dump(ftp_get_option($ftp, FTP_TIMEOUT_SEC) === PHP_INT_MAX);
    ftp_set_option($ftp, FTP_TIMEOUT_SEC, 2);
    ftp_close($ftp);
} catch (ValueError $error) {
    echo $error->getMessage(), "\n";
}
"#;
    let legacy = run_ftp_program(source, Some(FtpScenario::default()), PhpVersion::Php83);
    assert!(legacy.success, "{}", legacy.output);
    assert_expect(&legacy.output, "bool(true)\nbool(true)");
    let modern = run_ftp_program(source, None, PhpVersion::Php84);
    assert!(modern.success, "{}", modern.output);
    assert_expect(&modern.output, "ftp_ssl_connect(): Argument #3 ($timeout) must be less than 18446744073709");
}

/// The first non-blocking ASCII upload consumes only the input that fits after CRLF expansion.
#[test]
fn test_ftp_review_ascii_upload_consumes_one_chunk() {
    let run = run_ftp(
        r#"<?php
$input = str_repeat("x\n", 1500);
file_put_contents('ascii.txt', $input);
$stream = fopen('php://memory', 'w+');
fwrite($stream, $input);
rewind($stream);
$ftp = ftp_connect('127.0.0.1', {PORT});
ftp_login($ftp, 'user', 'pass');
$status = ftp_nb_fput($ftp, 'ascii.txt', $stream, FTP_ASCII);
var_dump($status, ftell($stream));
while ($status === FTP_MOREDATA) {
    $status = ftp_nb_continue($ftp);
}
var_dump($status, ftell($stream), ftp_close($ftp));
"#,
        FtpScenario::default(),
    );
    assert_expect(&run.output, "int(2)\nint(2730)\nint(1)\nint(3000)\nbool(true)");
    assert_eq!(
        run.masked_commands(),
        ["USER user", "PASS pass", "TYPE A", "PORT *", "STOR ascii.txt", "QUIT"]
    );
}
