//! Purpose:
//! Rust tests migrated from the php-src `ext/ftp` case corpus: every case of PHP 8.5.10,
//! and the cases PHP 8.6.0 added or changed, compiled for the PHP 8.6 profile.
//!
//! Called from:
//! - `cargo test` through `tests/codegen/ftp_php_src.rs`.
//!
//! Key details:
//! - Each test carries its PHP source and expectation inline; the test process stores
//!   and parses no `.phpt` file. `require 'server.inc';` stays in the source and the
//!   harness replaces it with the port of the in-process fake server.
//! - The second argument lists the `server.inc` flags the case sets before the
//!   `require`; the harness turns them into the server scenario.
//! - Test-only adaptations are listed in `tests/codegen/ftp_php_src/README.md`.

#![allow(non_snake_case)]

use elephc::php_version::PhpVersion;

use super::run_case;
use crate::codegen::ftp_harness::{assert_expect, assert_expectf};

/// Replays php-src ext/ftp case `001`: FTP login.
#[test]
fn test_php_src_ftp_001() {
    let out = run_case(
        r#"<?php
require 'server.inc';

$ftp = ftp_connect('127.0.0.1', $port);
if (!$ftp) die("Couldn't connect to the server");

var_dump(ftp_login($ftp, 'user', 'pass'));
var_dump(ftp_raw($ftp, 'HELP'));
var_dump(ftp_raw($ftp, 'HELP HELP'));

var_dump(ftp_close($ftp));
"#,
        &[],
        PhpVersion::Php85,
    );
    assert_expect(
        &out,
        r#"bool(true)
array(4) {
  [0]=>
  string(55) "214-There is help available for the following commands:"
  [1]=>
  string(5) " USER"
  [2]=>
  string(5) " HELP"
  [3]=>
  string(15) "214 end of list"
}
array(1) {
  [0]=>
  string(39) "214 Syntax: HELP [<SP> <string>] <CRLF>"
}
bool(true)"#,
    );
}

/// Replays php-src ext/ftp case `002`: FTP login (SSL).
#[test]
fn test_php_src_ftp_002() {
    let out = run_case(
        r#"<?php
$ssl = 1;
require 'server.inc';

$ftp = ftp_ssl_connect('127.0.0.1', $port);
if (!$ftp) die("Couldn't connect to the server");

var_dump(ftp_login($ftp, 'user', 'pass'));
var_dump(ftp_raw($ftp, 'HELP'));
var_dump(ftp_raw($ftp, 'HELP HELP'));

var_dump(ftp_close($ftp));
"#,
        &["ssl"],
        PhpVersion::Php85,
    );
    assert_expect(
        &out,
        r#"bool(true)
array(4) {
  [0]=>
  string(55) "214-There is help available for the following commands:"
  [1]=>
  string(5) " USER"
  [2]=>
  string(5) " HELP"
  [3]=>
  string(15) "214 end of list"
}
array(1) {
  [0]=>
  string(39) "214 Syntax: HELP [<SP> <string>] <CRLF>"
}
bool(true)"#,
    );
}

/// Replays php-src ext/ftp case `003`: FTP cwd.
#[test]
fn test_php_src_ftp_003() {
    let out = run_case(
        r#"<?php
require 'server.inc';

$ftp = ftp_connect('127.0.0.1', $port);
if (!$ftp) die("Couldn't connect to the server");

var_dump(ftp_login($ftp, 'user', 'pass'));

var_dump(ftp_pwd($ftp));

var_dump(ftp_chdir($ftp, 'mydir'));
var_dump(ftp_pwd($ftp));

var_dump(ftp_chdir($ftp, '/xpto/mydir'));
var_dump(ftp_pwd($ftp));

var_dump(ftp_cdup($ftp));
var_dump(ftp_pwd($ftp));

var_dump(ftp_chdir($ftp, '..'));
var_dump(ftp_pwd($ftp));

var_dump(ftp_close($ftp));
"#,
        &[],
        PhpVersion::Php85,
    );
    assert_expect(
        &out,
        r#"bool(true)
string(1) "/"
bool(true)
string(6) "/mydir"
bool(true)
string(11) "/xpto/mydir"
bool(true)
string(5) "/xpto"
bool(true)
string(1) "/"
bool(true)"#,
    );
}

/// Replays php-src ext/ftp case `004`: FTP with bogus parameters.
#[test]
fn test_php_src_ftp_004() {
    let out = run_case(
        r#"<?php
require 'server.inc';

// Negative timeout
try {
    ftp_connect('127.0.0.1', 0, -3);
} catch (ValueError $exception) {
    echo $exception->getMessage() . "\n";
}

$ftp = ftp_connect('127.0.0.1', $port);
if (!$ftp) die("Couldn't connect to the server");

var_dump(ftp_login($ftp, 'user', 'pass'));
var_dump(ftp_login($ftp, 'user', 'bogus'));

var_dump(ftp_quit($ftp));
"#,
        &[],
        PhpVersion::Php85,
    );
    assert_expectf(
        &out,
        r#"ftp_connect(): Argument #3 ($timeout) must be greater than 0
bool(true)

Warning: ftp_login(): Not logged in. in %s on line %d
bool(false)
bool(false)"#,
    );
}

/// Replays php-src ext/ftp case `005`: FTP with bogus server responses.
#[test]
fn test_php_src_ftp_005() {
    let out = run_case(
        r#"<?php
$bogus = 1;
require 'server.inc';

$ftp = ftp_connect('127.0.0.1', $port);
if (!$ftp) die("Couldn't connect to the server");

var_dump(ftp_login($ftp, 'anonymous', 'mail@example.com'));

var_dump(ftp_alloc($ftp, 400));
var_dump(ftp_cdup($ftp));
var_dump(ftp_chdir($ftp, '~'));
var_dump(ftp_chmod($ftp, 0666, 'x'));
var_dump(ftp_delete($ftp, 'x'));
var_dump(ftp_exec($ftp, 'x'));
try {
    ftp_fget($ftp, STDOUT, 'x', 0);
} catch (ValueError $exception) {
    echo $exception->getMessage() . "\n";
}

try {
    ftp_fput($ftp, 'x', fopen(__FILE__, 'r'), 0);
} catch (ValueError $exception) {
    echo $exception->getMessage() . "\n";
}

try {
    ftp_get($ftp, 'x', 'y', 0);
} catch (ValueError $exception) {
    echo $exception->getMessage() . "\n";
}

var_dump(ftp_mdtm($ftp, 'x'));
var_dump(ftp_mkdir($ftp, 'x'));
var_dump(ftp_nb_continue($ftp));

try {
    ftp_nb_fget($ftp, STDOUT, 'x', 0);
} catch (ValueError $exception) {
    echo $exception->getMessage() . "\n";
}

try {
    ftp_nb_fput($ftp, 'x', fopen(__FILE__, 'r'), 0);
} catch (ValueError $exception) {
    echo $exception->getMessage() . "\n";
}

var_dump(ftp_systype($ftp));
var_dump(ftp_pwd($ftp));
var_dump(ftp_size($ftp, ''));
var_dump(ftp_rmdir($ftp, ''));
"#,
        &["bogus"],
        PhpVersion::Php85,
    );
    assert_expectf(
        &out,
        r#"bool(true)
bool(false)

Warning: ftp_cdup(): Command not implemented (1). in %stest.php on line %d
bool(false)

Warning: ftp_chdir(): Command not implemented (2). in %stest.php on line %d
bool(false)

Warning: ftp_chmod(): Command not implemented (3). in %stest.php on line %d
bool(false)

Warning: ftp_delete(): Command not implemented (4). in %stest.php on line %d
bool(false)

Warning: ftp_exec(): Command not implemented (5). in %stest.php on line %d
bool(false)
ftp_fget(): Argument #4 ($mode) must be either FTP_ASCII or FTP_BINARY
ftp_fput(): Argument #4 ($mode) must be either FTP_ASCII or FTP_BINARY
ftp_get(): Argument #4 ($mode) must be either FTP_ASCII or FTP_BINARY
int(-1)

Warning: ftp_mkdir(): Command not implemented (7). in %stest.php on line %d
bool(false)

Warning: ftp_nb_continue(): No non-blocking transfer to continue in %s on line %d
int(0)
ftp_nb_fget(): Argument #4 ($mode) must be either FTP_ASCII or FTP_BINARY
ftp_nb_fput(): Argument #4 ($mode) must be either FTP_ASCII or FTP_BINARY

Warning: ftp_systype(): Command not implemented (8). in %stest.php on line %d
bool(false)

Warning: ftp_pwd(): Command not implemented (9). in %stest.php on line %d
bool(false)
int(-1)

Warning: ftp_rmdir(): Command not implemented (11). in %stest.php on line %d
bool(false)"#,
    );
}

/// Replays php-src ext/ftp case `007`: FTP with bogus resource.
#[test]
fn test_php_src_ftp_007() {
    let out = run_case(
        r#"<?php
$ftp = tmpfile();

try {
    var_dump(ftp_login($ftp, 'user', 'pass'));
} catch (TypeError $e) {
    echo $e->getMessage(), "\n";
}
try {
    var_dump(ftp_pwd($ftp));
} catch (TypeError $e) {
    echo $e->getMessage(), "\n";
}
try {
    var_dump(ftp_cdup($ftp));
} catch (TypeError $e) {
    echo $e->getMessage(), "\n";
}
try {
    var_dump(ftp_chdir($ftp, '~'));
} catch (TypeError $e) {
    echo $e->getMessage(), "\n";
}
try {
    var_dump(ftp_exec($ftp, 'x'));
} catch (TypeError $e) {
    echo $e->getMessage(), "\n";
}
try {
    var_dump(ftp_raw($ftp, 'x'));
} catch (TypeError $e) {
    echo $e->getMessage(), "\n";
}
try {
    var_dump(ftp_mkdir($ftp, '/'));
} catch (TypeError $e) {
    echo $e->getMessage(), "\n";
}
try {
    var_dump(ftp_rmdir($ftp, '/'));
} catch (TypeError $e) {
    echo $e->getMessage(), "\n";
}
try {
    var_dump(ftp_chmod($ftp, 7777, '/'));
} catch (TypeError $e) {
    echo $e->getMessage(), "\n";
}
try {
    var_dump(ftp_alloc($ftp, 7777));
} catch (TypeError $e) {
    echo $e->getMessage(), "\n";
}
try {
    var_dump(ftp_nlist($ftp, '/'));
} catch (TypeError $e) {
    echo $e->getMessage(), "\n";
}
try {
    var_dump(ftp_rawlist($ftp, '~'));
} catch (TypeError $e) {
    echo $e->getMessage(), "\n";
}
try {
    var_dump(ftp_mlsd($ftp, '~'));
} catch (TypeError $e) {
    echo $e->getMessage(), "\n";
}
try {
    var_dump(ftp_systype($ftp));
} catch (TypeError $e) {
    echo $e->getMessage(), "\n";
}
try {
    var_dump(ftp_fget($ftp, $ftp, 'remote', 7777));
} catch (TypeError $e) {
    echo $e->getMessage(), "\n";
}
try {
    var_dump(ftp_nb_fget($ftp, $ftp, 'remote', 7777));
} catch (TypeError $e) {
    echo $e->getMessage(), "\n";
}
try {
    var_dump(ftp_pasv($ftp, false));
} catch (TypeError $e) {
    echo $e->getMessage(), "\n";
}
try {
    var_dump(ftp_get($ftp, 'local', 'remote', 7777));
} catch (TypeError $e) {
    echo $e->getMessage(), "\n";
}
try {
    var_dump(ftp_nb_get($ftp, 'local', 'remote', 7777));
} catch (TypeError $e) {
    echo $e->getMessage(), "\n";
}
try {
    var_dump(ftp_nb_continue($ftp));
} catch (TypeError $e) {
    echo $e->getMessage(), "\n";
}
try {
    var_dump(ftp_fput($ftp, 'remote', $ftp, 9999));
} catch (TypeError $e) {
    echo $e->getMessage(), "\n";
}
try {
    var_dump(ftp_nb_fput($ftp, 'remote', $ftp, 9999));
} catch (TypeError $e) {
    echo $e->getMessage(), "\n";
}
try {
    var_dump(ftp_put($ftp, 'remote', 'local', 9999));
} catch (TypeError $e) {
    echo $e->getMessage(), "\n";
}
try {
    var_dump(ftp_append($ftp, 'remote', 'local', 9999));
} catch (TypeError $e) {
    echo $e->getMessage(), "\n";
}
try {
    var_dump(ftp_nb_put($ftp, 'remote', 'local', 9999));
} catch (TypeError $e) {
    echo $e->getMessage(), "\n";
}
try {
    var_dump(ftp_size($ftp, '~'));
} catch (TypeError $e) {
    echo $e->getMessage(), "\n";
}
try {
    var_dump(ftp_mdtm($ftp, '~'));
} catch (TypeError $e) {
    echo $e->getMessage(), "\n";
}
try {
    var_dump(ftp_rename($ftp, 'old', 'new'));
} catch (TypeError $e) {
    echo $e->getMessage(), "\n";
}
try {
    var_dump(ftp_delete($ftp, 'gone'));
} catch (TypeError $e) {
    echo $e->getMessage(), "\n";
}
try {
    var_dump(ftp_site($ftp, 'localhost'));
} catch (TypeError $e) {
    echo $e->getMessage(), "\n";
}
try {
    var_dump(ftp_close($ftp));
} catch (TypeError $e) {
    echo $e->getMessage(), "\n";
}
try {
    var_dump(ftp_set_option($ftp, 1, 2));
} catch (TypeError $e) {
    echo $e->getMessage(), "\n";
}
try {
    var_dump(ftp_get_option($ftp, 1));
} catch (TypeError $e) {
    echo $e->getMessage(), "\n";
}

fclose($ftp);
"#,
        &[],
        PhpVersion::Php85,
    );
    assert_expect(
        &out,
        r#"ftp_login(): Argument #1 ($ftp) must be of type FTP\Connection, resource given
ftp_pwd(): Argument #1 ($ftp) must be of type FTP\Connection, resource given
ftp_cdup(): Argument #1 ($ftp) must be of type FTP\Connection, resource given
ftp_chdir(): Argument #1 ($ftp) must be of type FTP\Connection, resource given
ftp_exec(): Argument #1 ($ftp) must be of type FTP\Connection, resource given
ftp_raw(): Argument #1 ($ftp) must be of type FTP\Connection, resource given
ftp_mkdir(): Argument #1 ($ftp) must be of type FTP\Connection, resource given
ftp_rmdir(): Argument #1 ($ftp) must be of type FTP\Connection, resource given
ftp_chmod(): Argument #1 ($ftp) must be of type FTP\Connection, resource given
ftp_alloc(): Argument #1 ($ftp) must be of type FTP\Connection, resource given
ftp_nlist(): Argument #1 ($ftp) must be of type FTP\Connection, resource given
ftp_rawlist(): Argument #1 ($ftp) must be of type FTP\Connection, resource given
ftp_mlsd(): Argument #1 ($ftp) must be of type FTP\Connection, resource given
ftp_systype(): Argument #1 ($ftp) must be of type FTP\Connection, resource given
ftp_fget(): Argument #1 ($ftp) must be of type FTP\Connection, resource given
ftp_nb_fget(): Argument #1 ($ftp) must be of type FTP\Connection, resource given
ftp_pasv(): Argument #1 ($ftp) must be of type FTP\Connection, resource given
ftp_get(): Argument #1 ($ftp) must be of type FTP\Connection, resource given
ftp_nb_get(): Argument #1 ($ftp) must be of type FTP\Connection, resource given
ftp_nb_continue(): Argument #1 ($ftp) must be of type FTP\Connection, resource given
ftp_fput(): Argument #1 ($ftp) must be of type FTP\Connection, resource given
ftp_nb_fput(): Argument #1 ($ftp) must be of type FTP\Connection, resource given
ftp_put(): Argument #1 ($ftp) must be of type FTP\Connection, resource given
ftp_append(): Argument #1 ($ftp) must be of type FTP\Connection, resource given
ftp_nb_put(): Argument #1 ($ftp) must be of type FTP\Connection, resource given
ftp_size(): Argument #1 ($ftp) must be of type FTP\Connection, resource given
ftp_mdtm(): Argument #1 ($ftp) must be of type FTP\Connection, resource given
ftp_rename(): Argument #1 ($ftp) must be of type FTP\Connection, resource given
ftp_delete(): Argument #1 ($ftp) must be of type FTP\Connection, resource given
ftp_site(): Argument #1 ($ftp) must be of type FTP\Connection, resource given
ftp_close(): Argument #1 ($ftp) must be of type FTP\Connection, resource given
ftp_set_option(): Argument #1 ($ftp) must be of type FTP\Connection, resource given
ftp_get_option(): Argument #1 ($ftp) must be of type FTP\Connection, resource given"#,
    );
}

/// Replays php-src ext/ftp case `bug27809`: Bug #27809 (ftp_systype returns null).
#[test]
fn test_php_src_ftp_bug27809() {
    let out = run_case(
        r#"<?php
$bug27809=true;
require 'server.inc';

$ftp = ftp_connect('127.0.0.1', $port);
if (!$ftp) die("Couldn't connect to the server");

var_dump(ftp_login($ftp, 'anonymous', 'IEUser@'));
var_dump(ftp_systype($ftp));
"#,
        &["bug27809"],
        PhpVersion::Php85,
    );
    assert_expect(
        &out,
        r#"bool(true)
string(6) "OS/400""#,
    );
}

/// Replays php-src ext/ftp case `bug37799`: Bug #37799 (ftp_ssl_connect() falls back to non-ssl connection).
#[test]
fn test_php_src_ftp_bug37799() {
    let out = run_case(
        r#"<?php
$bug37799=$ssl=1;
require 'server.inc';

$ftp = ftp_ssl_connect('127.0.0.1', $port);
if (!$ftp) die("Couldn't connect to the server");

var_dump(ftp_login($ftp, 'user', 'pass'));

ftp_close($ftp);
"#,
        &["ssl", "bug37799"],
        PhpVersion::Php85,
    );
    assert_expectf(
        &out,
        r#"Warning: ftp_login(): %rdummy|bogus msg%r in %stest.php on line 8
bool(false)"#,
    );
}

/// Replays php-src ext/ftp case `bug39458`: Bug #39458 (ftp_nlist() returns false on empty directories).
#[test]
fn test_php_src_ftp_bug39458() {
    let out = run_case(
        r#"<?php
require 'server.inc';

$ftp = ftp_connect('127.0.0.1', $port);
if (!$ftp) die("Couldn't connect to the server");

var_dump(ftp_login($ftp, 'user', 'pass'));

var_dump(ftp_nlist($ftp, ''));
var_dump(ftp_nlist($ftp, 'emptydir'));
var_dump(ftp_nlist($ftp, 'bogusdir'));

ftp_close($ftp);
"#,
        &[],
        PhpVersion::Php85,
    );
    assert_expect(
        &out,
        r#"bool(true)
array(3) {
  [0]=>
  string(5) "file1"
  [1]=>
  string(5) "file1"
  [2]=>
  string(9) "file
b0rk"
}
array(0) {
}
bool(false)"#,
    );
}

/// Replays php-src ext/ftp case `bug39458-2`: Bug #39458 (ftp_nlist() returns false on empty directories (other server behaviour)).
#[test]
fn test_php_src_ftp_bug39458_2() {
    let out = run_case(
        r#"<?php
$bug39458=1;
require 'server.inc';

$ftp = ftp_connect('127.0.0.1', $port);
if (!$ftp) die("Couldn't connect to the server");

var_dump(ftp_login($ftp, 'user', 'pass'));

var_dump(ftp_nlist($ftp, ''));
var_dump(ftp_nlist($ftp, 'emptydir'));
var_dump(ftp_nlist($ftp, 'bogusdir'));

ftp_close($ftp);
"#,
        &["bug39458"],
        PhpVersion::Php85,
    );
    assert_expect(
        &out,
        r#"bool(true)
array(3) {
  [0]=>
  string(5) "file1"
  [1]=>
  string(5) "file1"
  [2]=>
  string(9) "file
b0rk"
}
array(0) {
}
bool(false)"#,
    );
}

/// Replays php-src ext/ftp case `bug39583`: Bug #39583 (FTP always transfers in binary mode).
#[test]
fn test_php_src_ftp_bug39583() {
    let out = run_case(
        r#"<?php
$bug39583=1;
require 'server.inc';

$ftp = ftp_connect('127.0.0.1', $port);
if (!$ftp) die("Couldn't connect to the server");

var_dump(ftp_login($ftp, 'user', 'pass'));

$source_file = __FILE__;
$destination_file = basename(__FILE__);

// upload the file
$upload = ftp_put($ftp, $destination_file, $source_file, FTP_ASCII);

// check upload status
if (!$upload) {
       echo "FTP upload has failed!";
   } else {
       echo "Uploaded $source_file as $destination_file";
   }

// close the FTP stream
ftp_close($ftp);
"#,
        &["bug39583"],
        PhpVersion::Php85,
    );
    assert_expectf(
        &out,
        r#"bool(true)
Uploaded %stest.php as test.php"#,
    );
}

/// Replays php-src ext/ftp case `bug39583-2`: Bug #39583 (FTP always transfers in binary mode).
#[test]
fn test_php_src_ftp_bug39583_2() {
    let out = run_case(
        r#"<?php
require 'server.inc';

$ftp = ftp_connect('127.0.0.1', $port);
if (!$ftp) die("Couldn't connect to the server");

var_dump(ftp_login($ftp, 'user', 'pass'));

$source_file = __FILE__;
$destination_file = basename(__FILE__);

// upload the file
$upload = ftp_put($ftp, $destination_file, $source_file, FTP_BINARY);

// check upload status
if (!$upload) {
       echo "FTP upload has failed!";
   } else {
       echo "Uploaded $source_file as $destination_file";
   }

// close the FTP stream
ftp_close($ftp);
"#,
        &[],
        PhpVersion::Php85,
    );
    assert_expectf(
        &out,
        r#"bool(true)
Uploaded %stest.php as test.php"#,
    );
}

/// Replays php-src ext/ftp case `bug7216`: Bug #7216 (ftp_mkdir returns nothing).
#[test]
fn test_php_src_ftp_bug7216() {
    let out = run_case(
        r#"<?php
$bug7216=true;
require 'server.inc';

$ftp = ftp_connect('127.0.0.1', $port);
if (!$ftp) die("Couldn't connect to the server");

var_dump(ftp_login($ftp, 'anonymous', 'IEUser@'));
var_dump(ftp_mkdir($ftp, 'CVS'));
"#,
        &["bug7216"],
        PhpVersion::Php85,
    );
    assert_expect(
        &out,
        r#"bool(true)
string(3) "CVS""#,
    );
}

/// Replays php-src ext/ftp case `bug7216-2`: Bug #7216 (ftp_mkdir returns nothing (2)).
#[test]
fn test_php_src_ftp_bug7216_2() {
    let out = run_case(
        r#"<?php
require 'server.inc';

$ftp = ftp_connect('127.0.0.1', $port);
if (!$ftp) die("Couldn't connect to the server");

var_dump(ftp_login($ftp, 'anonymous', 'IEUser@'));
// test for the correct behavior this time
var_dump(ftp_mkdir($ftp, 'CVS'));
"#,
        &[],
        PhpVersion::Php85,
    );
    assert_expect(
        &out,
        r#"bool(true)
string(20) "/path/to/ftproot/CVS""#,
    );
}

/// Replays php-src ext/ftp case `bug79100`: Bug #79100 (Wrong FTP error messages).
#[test]
fn test_php_src_ftp_bug79100() {
    let out = run_case(
        r#"<?php
$bug79100 = true;
require 'server.inc';

$ftp = ftp_connect("127.0.0.1", $port);
if (!$ftp) die("Couldn't connect to the server");
var_dump(ftp_login($ftp, 'user', 'pass'));
var_dump(ftp_set_option($ftp, FTP_TIMEOUT_SEC, 1));
ftp_systype($ftp);
"#,
        &["bug79100"],
        PhpVersion::Php85,
    );
    assert_expectf(
        &out,
        r#"bool(true)
bool(true)

Warning: ftp_systype(): %rConnection|Operation%r timed out in %s on line %d"#,
    );
}

/// Replays php-src ext/ftp case `bug80901`: Bug #80901 (Info leak in ftp extension).
#[test]
fn test_php_src_ftp_bug80901() {
    let out = run_case(
        r#"<?php
$bug80901 = true;
require 'server.inc';

$ftp = ftp_connect("127.0.0.1", $port);
if (!$ftp) die("Couldn't connect to the server");
var_dump(ftp_login($ftp, 'user', 'pass'));
ftp_systype($ftp);
"#,
        &["bug80901"],
        PhpVersion::Php85,
    );
    assert_expectf(
        &out,
        r#"bool(true)

Warning: ftp_systype(): *************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************************** in %s on line %d"#,
    );
}

/// Replays php-src ext/ftp case `dead-resource`: Attempt to use a closed FTP\Connection.
#[test]
fn test_php_src_ftp_dead_resource() {
    let out = run_case(
        r#"<?php
require 'server.inc';

$ftp = ftp_connect('127.0.0.1', $port);
if (!$ftp) die("Couldn't connect to the server");
var_dump(ftp_login($ftp, 'user', 'pass'));
var_dump(ftp_close($ftp));

try {
    var_dump(ftp_login($ftp, 'user', 'pass'));
    echo "Login did not throw\n";
} catch (ValueError $ex) {
    echo "Exception: ", $ex->getMessage(), "\n";
}
"#,
        &[],
        PhpVersion::Php85,
    );
    assert_expect(
        &out,
        r#"bool(true)
bool(true)
Exception: FTP\Connection is already closed"#,
    );
}

/// Replays php-src ext/ftp case `filesize_large`: Verify php can handle filesizes >32bit.
#[test]
fn test_php_src_ftp_filesize_large() {
    let out = run_case(
        r#"<?php
require 'server.inc';

$ftp = ftp_connect('127.0.0.1', $port);
if (!$ftp) die("Couldn't connect to the server");

ftp_login($ftp, 'user', 'pass');
var_dump(ftp_size($ftp, 'largefile'));

ftp_close($ftp);
"#,
        &[],
        PhpVersion::Php85,
    );
    assert_expect(
        &out,
        r#"int(5368709120)"#,
    );
}

/// Replays php-src ext/ftp case `ftp_alloc_basic1`: Testing ftp_alloc returns true.
#[test]
fn test_php_src_ftp_ftp_alloc_basic1() {
    let out = run_case(
        r#"<?php
require 'server.inc';

$ftp = ftp_connect('127.0.0.1', $port);
if (!$ftp) die("Couldn't connect to the server");
ftp_login($ftp, 'user', 'pass');

var_dump(ftp_alloc($ftp, 1024));
"#,
        &[],
        PhpVersion::Php85,
    );
    assert_expect(
        &out,
        r#"bool(true)"#,
    );
}

/// Replays php-src ext/ftp case `ftp_alloc_basic2`: Testing ftp_alloc returns true.
#[test]
fn test_php_src_ftp_ftp_alloc_basic2() {
    let out = run_case(
        r#"<?php
require 'server.inc';

$ftp = ftp_connect('127.0.0.1', $port);
if (!$ftp) die("Couldn't connect to the server");
ftp_login($ftp, 'user', 'pass');

var_dump(ftp_alloc($ftp, 1024, $result));
var_dump($result);
"#,
        &[],
        PhpVersion::Php85,
    );
    assert_expect(
        &out,
        r#"bool(true)
string(20) "1024 bytes allocated""#,
    );
}

/// Replays php-src ext/ftp case `ftp_append`: ftp_append() create new file and append something.
#[test]
fn test_php_src_ftp_ftp_append() {
    let out = run_case(
        r#"<?php
require 'server.inc';

$ftp = ftp_connect('127.0.0.1', $port);
if (!$ftp) die("Couldn't connect to the server");

var_dump(ftp_login($ftp, 'user', 'pass'));

$fooPath = __DIR__ . '/ftp_append_foo';
file_put_contents($fooPath, 'foo');
var_dump(ftp_append($ftp, 'ftp_append_foobar', $fooPath, FTP_BINARY));

$barPath = __DIR__ . '/ftp_append_bar';
file_put_contents($barPath, 'bar');
var_dump(ftp_append($ftp, 'ftp_append_foobar', $barPath, FTP_BINARY));

$fooBarPath = __DIR__ . '/ftp_append_foobar';
var_dump(file_get_contents($fooBarPath));

ftp_close($ftp);
"#,
        &[],
        PhpVersion::Php85,
    );
    assert_expect(
        &out,
        r#"bool(true)
bool(true)
bool(true)
string(6) "foobar""#,
    );
}

/// Replays php-src ext/ftp case `ftp_chmod_basic`: Testing ftp_chmod returns file mode.
#[test]
fn test_php_src_ftp_ftp_chmod_basic() {
    let out = run_case(
        r#"<?php
require 'server.inc';

$ftp = ftp_connect('127.0.0.1', $port);
if (!$ftp) die("Couldn't connect to the server");
ftp_login($ftp, 'user', 'pass');

var_dump(ftp_chmod($ftp, 0644, 'test.txt'));
"#,
        &[],
        PhpVersion::Php85,
    );
    assert_expect(
        &out,
        r#"int(420)"#,
    );
}

/// Replays php-src ext/ftp case `ftp_close_during_transfer`: ftp_close() from a stream wrapper during a transfer throws instead of freeing the connection.
///
/// The stream wrapper's methods carry types here; see the provenance README.
#[test]
fn test_php_src_ftp_ftp_close_during_transfer() {
    let out = run_case(
        r#"<?php
require 'server.inc';

class CloseDuringWrite {
    public $context;
    public static $ftp;
    public function stream_open(string $path, string $mode, int $options, ?string &$opened_path): bool {
        return true;
    }
    public function stream_write(string $data): int {
        ftp_close(self::$ftp);
        return strlen($data);
    }
    public function stream_close(): void {}
    public function stream_eof(): bool {
        return true;
    }
}

stream_wrapper_register('reentrant', CloseDuringWrite::class);

$ftp = ftp_connect('127.0.0.1', $port);
var_dump(ftp_login($ftp, 'user', 'pass'));
CloseDuringWrite::$ftp = $ftp;

try {
    @ftp_get($ftp, 'reentrant://sink', 'a story.txt', FTP_BINARY);
} catch (\Error $e) {
    echo $e->getMessage(), "\n";
}

ftp_close($ftp);
echo "closed\n";
"#,
        &[],
        PhpVersion::Php85,
    );
    assert_expect(
        &out,
        r#"bool(true)
Cannot close FTP\Connection while a transfer is in progress
closed"#,
    );
}

/// Replays php-src ext/ftp case `ftp_connect_001`: ftp_connect - return FALSE if connection fails and Waning is generated.
#[test]
fn test_php_src_ftp_ftp_connect_001() {
    let out = run_case(
        r#"<?php
$ftp = ftp_connect('dummy-host-name', 21, 5);
var_dump($ftp);
"#,
        &[],
        PhpVersion::Php85,
    );
    assert_expectf(
        &out,
        r#"Warning: ftp_connect(): php_network_getaddresses: getaddrinfo for dummy-host-name failed: %s in %s on line %d
bool(false)"#,
    );
}

/// Replays php-src ext/ftp case `ftp_constructor`: Attempt to instantiate an FTP\Connection directly.
#[test]
fn test_php_src_ftp_ftp_constructor() {
    let out = run_case(
        r#"<?php

try {
    new FTP\Connection();
} catch (Error $ex) {
    echo "Exception: ", $ex->getMessage(), "\n";
}
"#,
        &[],
        PhpVersion::Php85,
    );
    assert_expect(
        &out,
        r#"Exception: Cannot directly construct FTP\Connection, use ftp_connect() or ftp_ssl_connect() instead"#,
    );
}

/// Replays php-src ext/ftp case `ftp_delete`: Testing ftp_delete basic functionality.
#[test]
fn test_php_src_ftp_ftp_delete() {
    let out = run_case(
        r#"<?php
require 'server.inc';

$ftp = ftp_connect('127.0.0.1', $port);
ftp_login($ftp, 'user', 'pass');
$ftp or die("Couldn't connect to the server");

echo "Test case #1: removal of existing file from FTP, should return true:", PHP_EOL;
var_dump(ftp_delete($ftp, 'file1'));

echo "Test case #2: removal of non-existent file from FTP, should return false:", PHP_EOL;
var_dump(ftp_delete($ftp, 'false-file.boo'));

ftp_close($ftp);
"#,
        &[],
        PhpVersion::Php85,
    );
    assert_expectf(
        &out,
        r#"Test case #1: removal of existing file from FTP, should return true:
bool(true)
Test case #2: removal of non-existent file from FTP, should return false:

Warning: ftp_delete(): No such file or directory in %s on line %d
bool(false)"#,
    );
}

/// Replays php-src ext/ftp case `ftp_exec_basic`: Testing ftp_exec returns true.
#[test]
fn test_php_src_ftp_ftp_exec_basic() {
    let out = run_case(
        r#"<?php
require 'server.inc';

$ftp = ftp_connect('127.0.0.1', $port);
ftp_login($ftp, 'user', 'pass');
if (!$ftp) die("Couldn't connect to the server");

var_dump(ftp_exec($ftp, 'ls -al'));
"#,
        &[],
        PhpVersion::Php85,
    );
    assert_expect(
        &out,
        r#"bool(true)"#,
    );
}

/// Replays php-src ext/ftp case `ftp_fget_basic`: FTP ftp_fget file for both binary and ASCII transfer modes.
#[test]
fn test_php_src_ftp_ftp_fget_basic() {
    let out = run_case(
        r#"<?php
require 'server.inc';

$ftp = ftp_connect('127.0.0.1', $port);
if (!$ftp) die("Couldn't connect to the server");

var_dump(ftp_login($ftp, 'user', 'pass'));

//test simple text transfer
$fp = tmpfile();
var_dump(ftp_fget($ftp, $fp ,'a story.txt', FTP_ASCII));
fseek($fp, 0);
echo fgets($fp);

$position = ftell($fp);
//test binary data transfer
var_dump(ftp_fget($ftp, $fp, 'binary data.bin', FTP_BINARY));
fseek($fp, $position);
echo json_encode(fgets($fp)), "\n";

//test non-existent file request
ftp_fget($ftp, $fp ,'a warning.txt', FTP_ASCII);

//remove file
fclose($fp);
"#,
        &[],
        PhpVersion::Php85,
    );
    assert_expectf(
        &out,
        r#"bool(true)
bool(true)
For sale: baby shoes, never worn.
bool(true)
"BINARYFoo\u0000Bar\r\n"

Warning: ftp_fget(): a warning: No such file or directory  in %stest.php on line %d"#,
    );
}

/// Replays php-src ext/ftp case `ftp_fget_basic1`: Testing ftp_fget ignore autoresume if autoseek is switched off.
#[test]
fn test_php_src_ftp_ftp_fget_basic1() {
    let out = run_case(
        r#"<?php
require 'server.inc';

$ftp = ftp_connect('127.0.0.1', $port);
ftp_login($ftp, 'user', 'pass');
if (!$ftp) die("Couldn't connect to the server");
ftp_set_option($ftp, FTP_AUTOSEEK, false);

$local_file = __DIR__ . DIRECTORY_SEPARATOR . "ftp_fget_basic1.txt";
$handle = fopen($local_file, 'w');

var_dump(ftp_fget($ftp, $handle, 'fget.txt', FTP_ASCII, FTP_AUTORESUME));
var_dump(file_get_contents($local_file));
"#,
        &[],
        PhpVersion::Php85,
    );
    assert_expect(
        &out,
        r#"bool(true)
string(12) "ASCIIFooBar
""#,
    );
}

/// Replays php-src ext/ftp case `ftp_fget_basic2`: Testing ftp_fget autoresume.
#[test]
fn test_php_src_ftp_ftp_fget_basic2() {
    let out = run_case(
        r#"<?php
require 'server.inc';

$ftp = ftp_connect('127.0.0.1', $port);
ftp_login($ftp, 'user', 'pass');
if (!$ftp) die("Couldn't connect to the server");

$local_file = __DIR__ . DIRECTORY_SEPARATOR . "ftp_fget_basic2.txt";
file_put_contents($local_file, 'ASCIIFoo');
$handle = fopen($local_file, 'a');

var_dump(ftp_fget($ftp, $handle, 'fgetresume.txt', FTP_ASCII, FTP_AUTORESUME));
var_dump(file_get_contents($local_file));
"#,
        &[],
        PhpVersion::Php85,
    );
    assert_expect(
        &out,
        r#"bool(true)
string(12) "ASCIIFooBar
""#,
    );
}

/// Replays php-src ext/ftp case `ftp_fget_basic3`: Testing ftp_fget resume parameter.
#[test]
fn test_php_src_ftp_ftp_fget_basic3() {
    let out = run_case(
        r#"<?php
require 'server.inc';

$ftp = ftp_connect('127.0.0.1', $port);
ftp_login($ftp, 'user', 'pass');
if (!$ftp) die("Couldn't connect to the server");

$local_file = __DIR__ . DIRECTORY_SEPARATOR . "ftp_fget_basic3.txt";
file_put_contents($local_file, 'ASCIIFoo');
$handle = fopen($local_file, 'a');

var_dump(ftp_fget($ftp, $handle, 'fgetresume.txt', FTP_ASCII, 8));
var_dump(file_get_contents($local_file));
"#,
        &[],
        PhpVersion::Php85,
    );
    assert_expect(
        &out,
        r#"bool(true)
string(12) "ASCIIFooBar
""#,
    );
}

/// Replays php-src ext/ftp case `ftp_fput`: Testing ftp_fput basic functionality.
#[test]
fn test_php_src_ftp_ftp_fput() {
    let out = run_case(
        r#"<?php
require 'server.inc';

$ftp = ftp_connect('127.0.0.1', $port);
ftp_login($ftp, 'user', 'pass');
$ftp or die("Couldn't connect to the server");

$destination_file = basename(__FILE__);
$source_file = fopen(__FILE__, 'r');

var_dump(ftp_fput($ftp, $destination_file, $source_file, FTP_ASCII));
"#,
        &[],
        PhpVersion::Php85,
    );
    assert_expect(
        &out,
        r#"bool(true)"#,
    );
}

/// Replays php-src ext/ftp case `ftp_fput_ascii_over_4_kib`: Testing ftp_fput basic functionality.
#[test]
fn test_php_src_ftp_ftp_fput_ascii_over_4_kib() {
    let out = run_case(
        r#"<?php
require 'server.inc';

$ftp = ftp_connect('127.0.0.1', $port);
ftp_login($ftp, 'user', 'pass');
$ftp or die("Couldn't connect to the server");

$filename = "large_file.txt";
$filepath = __DIR__ . "/" . $filename;

// Test on boundary of 2 buffers
for ($i = 4094; $i < 4098; $i++) {
    $contents = str_repeat("a", $i) . "\n" . str_repeat("b", 10);
    file_put_contents($filepath, $contents);
    var_dump(ftp_put($ftp, "large_file.txt", $filepath, FTP_ASCII));
}
"#,
        &[],
        PhpVersion::Php85,
    );
    assert_expect(
        &out,
        r#"bool(true)
bool(true)
bool(true)
bool(true)"#,
    );
}

/// Replays php-src ext/ftp case `ftp_get_ascii_crlf_boundary`: ftp_get() ASCII mode: CRLF straddling the FTP_BUFSIZE read boundary.
#[test]
fn test_php_src_ftp_ftp_get_ascii_crlf_boundary() {
    let out = run_case(
        r#"<?php
require 'server.inc';

$ftp = ftp_connect('127.0.0.1', $port);
ftp_login($ftp, 'user', 'pass');
$ftp or die("Couldn't connect to the server");

$local = __DIR__ . "/crlf_boundary_out.txt";

var_dump(ftp_get($ftp, $local, 'crlf_boundary', FTP_ASCII));
var_dump(file_get_contents($local) === str_repeat("A", 4095) . "\n" . str_repeat("B", 10));
"#,
        &[],
        PhpVersion::Php85,
    );
    assert_expect(
        &out,
        r#"bool(true)
bool(true)"#,
    );
}

/// Replays php-src ext/ftp case `ftp_get_basic`: FTP ftp_get file for both binary and ASCII transfer modes.
#[test]
fn test_php_src_ftp_ftp_get_basic() {
    let out = run_case(
        r#"<?php
require 'server.inc';

$ftp = ftp_connect('127.0.0.1', $port);
if (!$ftp) die("Couldn't connect to the server");

var_dump(ftp_login($ftp, 'user', 'pass'));

//test simple text transfer
$tmpfname = tempnam(__DIR__, "ftp_test");
var_dump(ftp_get($ftp, $tmpfname ,'a story.txt', FTP_ASCII));
echo file_get_contents($tmpfname);
unlink($tmpfname);

//test binary data transfer
$tmpfname = tempnam(__DIR__, "ftp_test");
var_dump(ftp_get($ftp, $tmpfname, 'binary data.bin', FTP_BINARY));
echo json_encode(file_get_contents($tmpfname)), "\n";
unlink($tmpfname);

//test non-existent file request
ftp_get($ftp, $tmpfname ,'a warning.txt', FTP_ASCII);
"#,
        &[],
        PhpVersion::Php85,
    );
    assert_expectf(
        &out,
        r#"bool(true)
bool(true)
For sale: baby shoes, never worn.
bool(true)
"BINARYFoo\u0000Bar\r\n"

Warning: ftp_get(): a warning: No such file or directory  in %stest.php on line %d"#,
    );
}

/// Replays php-src ext/ftp case `ftp_get_option`: Testing ftp_get_option basic functionality.
#[test]
fn test_php_src_ftp_ftp_get_option() {
    let out = run_case(
        r#"<?php
require 'server.inc';
define('FOO_BAR', 10);

$ftp = ftp_connect('127.0.0.1', $port);
ftp_login($ftp, 'user', 'pass');
$ftp or die("Couldn't connect to the server");

var_dump(ftp_get_option($ftp, FTP_TIMEOUT_SEC));
var_dump(ftp_get_option($ftp, FTP_AUTOSEEK));
var_dump(ftp_get_option($ftp, FTP_USEPASVADDRESS));

try {
    ftp_get_option($ftp, FOO_BAR);
} catch (ValueError $exception) {
    echo $exception->getMessage() . "\n";
}
"#,
        &[],
        PhpVersion::Php85,
    );
    assert_expectf(
        &out,
        r#"int(%d)
bool(true)
bool(true)
ftp_get_option(): Argument #2 ($option) must be one of FTP_TIMEOUT_SEC, FTP_AUTOSEEK, or FTP_USEPASVADDRESS"#,
    );
}

/// Replays php-src ext/ftp case `ftp_mdtm_basic`: Test the File Modification Time as described in http://tools.ietf.org/html/rfc3659#section-3.1.
#[test]
fn test_php_src_ftp_ftp_mdtm_basic() {
    let out = run_case(
        r#"<?php

require 'server.inc';

$ftp = ftp_connect('127.0.0.1', $port);
if (!$ftp) die("Couldn't connect to the server");

var_dump(ftp_login($ftp, 'user', 'pass'));


date_default_timezone_set('UTC');

$time = ftp_mdtm($ftp, "A");
echo date("F d Y H:i:s u",$time), PHP_EOL;

$time = ftp_mdtm($ftp, "B");
echo date("F d Y H:i:s u",$time), PHP_EOL;

$time = ftp_mdtm($ftp, "C");
echo date("F d Y H:i:s u",$time), PHP_EOL;

$time = ftp_mdtm($ftp, "D");
var_dump($time);

$time = ftp_mdtm($ftp, "19990929043300 File6");
echo date("F d Y H:i:s u",$time), PHP_EOL;

$time = ftp_mdtm($ftp, "MdTm 19990929043300 file6");
var_dump($time);
"#,
        &[],
        PhpVersion::Php85,
    );
    assert_expect(
        &out,
        r#"bool(true)
June 15 1998 10:00:45 000000
June 15 1998 10:00:45 000000
July 05 1998 13:23:16 000000
int(-1)
October 05 1999 21:31:02 000000
int(-1)"#,
    );
}

/// Replays php-src ext/ftp case `ftp_mlsd`: ftp_mlsd() return parsed lines.
#[test]
fn test_php_src_ftp_ftp_mlsd() {
    let out = run_case(
        r#"<?php
require 'server.inc';

$ftp = ftp_connect('127.0.0.1', $port);
if (!$ftp) die("Couldn't connect to the server");

var_dump(ftp_login($ftp, 'user', 'pass'));

var_dump(ftp_mlsd($ftp, '.'));

ftp_close($ftp);
"#,
        &[],
        PhpVersion::Php85,
    );
    assert_expectf(
        &out,
        r#"bool(true)

Warning: ftp_mlsd(): Missing pathname in MLSD response in %s on line %d

Warning: ftp_mlsd(): Malformed fact in MLSD response in %s on line %d

Warning: ftp_mlsd(): Malformed fact in MLSD response in %s on line %d
array(4) {
  [0]=>
  array(8) {
    ["name"]=>
    string(1) "."
    ["modify"]=>
    string(14) "20170127230002"
    ["perm"]=>
    string(7) "flcdmpe"
    ["type"]=>
    string(4) "cdir"
    ["unique"]=>
    string(11) "811U4340002"
    ["UNIX.group"]=>
    string(2) "33"
    ["UNIX.mode"]=>
    string(4) "0755"
    ["UNIX.owner"]=>
    string(2) "33"
  }
  [1]=>
  array(8) {
    ["name"]=>
    string(2) ".."
    ["modify"]=>
    string(14) "20170127230002"
    ["perm"]=>
    string(7) "flcdmpe"
    ["type"]=>
    string(4) "pdir"
    ["unique"]=>
    string(11) "811U4340002"
    ["UNIX.group"]=>
    string(2) "33"
    ["UNIX.mode"]=>
    string(4) "0755"
    ["UNIX.owner"]=>
    string(2) "33"
  }
  [2]=>
  array(9) {
    ["name"]=>
    string(6) "foobar"
    ["modify"]=>
    string(14) "20170126121225"
    ["perm"]=>
    string(5) "adfrw"
    ["size"]=>
    string(4) "4729"
    ["type"]=>
    string(4) "file"
    ["unique"]=>
    string(11) "811U4340CB9"
    ["UNIX.group"]=>
    string(2) "33"
    ["UNIX.mode"]=>
    string(4) "0644"
    ["UNIX.owner"]=>
    string(2) "33"
  }
  [3]=>
  array(3) {
    ["name"]=>
    string(9) "path;name"
    ["fact"]=>
    string(6) "val=ue"
    ["empty"]=>
    string(0) ""
  }
}"#,
    );
}

/// Replays php-src ext/ftp case `ftp_mlsd_empty_directory`: ftp_mlsd() must not return false on empty directories.
#[test]
fn test_php_src_ftp_ftp_mlsd_empty_directory() {
    let out = run_case(
        r#"<?php
require 'server.inc';

$ftp = ftp_connect('127.0.0.1', $port);
if (!$ftp) die("Couldn't connect to the server");

var_dump(ftp_login($ftp, 'user', 'pass'));

var_dump(ftp_mlsd($ftp, 'emptydir'));
var_dump(ftp_mlsd($ftp, 'bogusdir'));

ftp_close($ftp);
"#,
        &[],
        PhpVersion::Php85,
    );
    assert_expect(
        &out,
        r#"bool(true)
array(0) {
}
bool(false)"#,
    );
}

/// Replays php-src ext/ftp case `ftp_mlsd_missing_directory`: Testing ftp_mlsd returns false on server error.
#[test]
fn test_php_src_ftp_ftp_mlsd_missing_directory() {
    let out = run_case(
        r#"<?php
require 'server.inc';

$ftp = ftp_connect('127.0.0.1', $port);
ftp_login($ftp, 'user', 'pass');
if (!$ftp) die("Couldn't connect to the server");

var_dump(ftp_mlsd($ftp, 'no_exists/'));
"#,
        &[],
        PhpVersion::Php85,
    );
    assert_expect(
        &out,
        r#"bool(false)"#,
    );
}

/// Replays php-src ext/ftp case `ftp_nb_close_during_transfer`: ftp_close() from a stream wrapper during a non-blocking transfer throws instead of freeing the connection.
///
/// The stream wrapper's methods carry types here; see the provenance README.
#[test]
fn test_php_src_ftp_ftp_nb_close_during_transfer() {
    let out = run_case(
        r#"<?php
require 'server.inc';

class CloseDuringNbWrite {
    public $context;
    public static $ftp;
    public function stream_open(string $path, string $mode, int $options, ?string &$opened_path): bool {
        return true;
    }
    public function stream_write(string $data): int {
        ftp_close(self::$ftp);
        return strlen($data);
    }
    public function stream_close(): void {}
    public function stream_eof(): bool {
        return true;
    }
}

stream_wrapper_register('reentrantnb', CloseDuringNbWrite::class);

$ftp = ftp_connect('127.0.0.1', $port);
var_dump(ftp_login($ftp, 'user', 'pass'));
CloseDuringNbWrite::$ftp = $ftp;

try {
    @ftp_nb_get($ftp, 'reentrantnb://sink', 'a story.txt', FTP_BINARY);
} catch (\Error $e) {
    echo $e->getMessage(), "\n";
}

ftp_close($ftp);
echo "closed\n";
"#,
        &[],
        PhpVersion::Php85,
    );
    assert_expect(
        &out,
        r#"bool(true)
Cannot close FTP\Connection while a transfer is in progress
closed"#,
    );
}

/// Replays php-src ext/ftp case `ftp_nb_continue`: Testing whether ftp_nb_continue() fetches more data.
#[test]
fn test_php_src_ftp_ftp_nb_continue() {
    let out = run_case(
        r#"<?php
require 'server.inc';

$file = "mediumfile.txt";

$ftp = ftp_connect('127.0.0.1', $port);
ftp_login($ftp, 'user', 'pass');
if (!$ftp) die("Couldn't connect to the server");

$local_file = __DIR__ . DIRECTORY_SEPARATOR . $file;
touch($local_file);

$r = ftp_nb_get($ftp, $local_file, $file, FTP_BINARY);
while ($r == FTP_MOREDATA) {
    $r = ftp_nb_continue($ftp);
}
ftp_close($ftp);

echo file_get_contents($local_file);
"#,
        &[],
        PhpVersion::Php85,
    );
    assert_expect(
        &out,
        r#"This is line 0 of the test data.
This is line 1 of the test data.
This is line 2 of the test data.
This is line 3 of the test data.
This is line 4 of the test data.
This is line 5 of the test data.
This is line 6 of the test data.
This is line 7 of the test data.
This is line 8 of the test data.
This is line 9 of the test data.
This is line 10 of the test data.
This is line 11 of the test data.
This is line 12 of the test data.
This is line 13 of the test data.
This is line 14 of the test data.
This is line 15 of the test data.
This is line 16 of the test data.
This is line 17 of the test data.
This is line 18 of the test data.
This is line 19 of the test data.
This is line 20 of the test data.
This is line 21 of the test data.
This is line 22 of the test data.
This is line 23 of the test data.
This is line 24 of the test data.
This is line 25 of the test data.
This is line 26 of the test data.
This is line 27 of the test data.
This is line 28 of the test data.
This is line 29 of the test data.
This is line 30 of the test data.
This is line 31 of the test data.
This is line 32 of the test data.
This is line 33 of the test data.
This is line 34 of the test data.
This is line 35 of the test data.
This is line 36 of the test data.
This is line 37 of the test data.
This is line 38 of the test data.
This is line 39 of the test data.
This is line 40 of the test data.
This is line 41 of the test data.
This is line 42 of the test data.
This is line 43 of the test data.
This is line 44 of the test data.
This is line 45 of the test data.
This is line 46 of the test data.
This is line 47 of the test data.
This is line 48 of the test data.
This is line 49 of the test data.
This is line 50 of the test data.
This is line 51 of the test data.
This is line 52 of the test data.
This is line 53 of the test data.
This is line 54 of the test data.
This is line 55 of the test data.
This is line 56 of the test data.
This is line 57 of the test data.
This is line 58 of the test data.
This is line 59 of the test data.
This is line 60 of the test data.
This is line 61 of the test data.
This is line 62 of the test data.
This is line 63 of the test data.
This is line 64 of the test data.
This is line 65 of the test data.
This is line 66 of the test data.
This is line 67 of the test data.
This is line 68 of the test data.
This is line 69 of the test data.
This is line 70 of the test data.
This is line 71 of the test data.
This is line 72 of the test data.
This is line 73 of the test data.
This is line 74 of the test data.
This is line 75 of the test data.
This is line 76 of the test data.
This is line 77 of the test data.
This is line 78 of the test data.
This is line 79 of the test data.
This is line 80 of the test data.
This is line 81 of the test data.
This is line 82 of the test data.
This is line 83 of the test data.
This is line 84 of the test data.
This is line 85 of the test data.
This is line 86 of the test data.
This is line 87 of the test data.
This is line 88 of the test data.
This is line 89 of the test data.
This is line 90 of the test data.
This is line 91 of the test data.
This is line 92 of the test data.
This is line 93 of the test data.
This is line 94 of the test data.
This is line 95 of the test data.
This is line 96 of the test data.
This is line 97 of the test data.
This is line 98 of the test data.
This is line 99 of the test data.
This is line 100 of the test data.
This is line 101 of the test data.
This is line 102 of the test data.
This is line 103 of the test data.
This is line 104 of the test data.
This is line 105 of the test data.
This is line 106 of the test data.
This is line 107 of the test data.
This is line 108 of the test data.
This is line 109 of the test data.
This is line 110 of the test data.
This is line 111 of the test data.
This is line 112 of the test data.
This is line 113 of the test data.
This is line 114 of the test data.
This is line 115 of the test data.
This is line 116 of the test data.
This is line 117 of the test data.
This is line 118 of the test data.
This is line 119 of the test data.
This is line 120 of the test data.
This is line 121 of the test data.
This is line 122 of the test data.
This is line 123 of the test data.
This is line 124 of the test data.
This is line 125 of the test data.
This is line 126 of the test data.
This is line 127 of the test data.
This is line 128 of the test data.
This is line 129 of the test data.
This is line 130 of the test data.
This is line 131 of the test data.
This is line 132 of the test data.
This is line 133 of the test data.
This is line 134 of the test data.
This is line 135 of the test data.
This is line 136 of the test data.
This is line 137 of the test data.
This is line 138 of the test data.
This is line 139 of the test data.
This is line 140 of the test data.
This is line 141 of the test data.
This is line 142 of the test data.
This is line 143 of the test data.
This is line 144 of the test data.
This is line 145 of the test data.
This is line 146 of the test data.
This is line 147 of the test data.
This is line 148 of the test data.
This is line 149 of the test data."#,
    );
}

/// Replays php-src ext/ftp case `ftp_nb_fget_basic1`: Testing ftp_nb_fget ignore autoresume if autoseek is switched off.
#[test]
fn test_php_src_ftp_ftp_nb_fget_basic1() {
    let out = run_case(
        r#"<?php
require 'server.inc';

$ftp = ftp_connect('127.0.0.1', $port);
ftp_login($ftp, 'user', 'pass');
if (!$ftp) die("Couldn't connect to the server");
ftp_set_option($ftp, FTP_AUTOSEEK, false);

$local_file = __DIR__ . DIRECTORY_SEPARATOR . "ftp_nb_fget_basic1.txt";
$handle = fopen($local_file, 'w');

var_dump(ftp_nb_fget($ftp, $handle, 'fget.txt', FTP_ASCII, FTP_AUTORESUME));
var_dump(file_get_contents($local_file));
"#,
        &[],
        PhpVersion::Php85,
    );
    assert_expect(
        &out,
        r#"int(2)
string(12) "ASCIIFooBar
""#,
    );
}

/// Replays php-src ext/ftp case `ftp_nb_fget_basic2`: Testing ftp_nb_fget autoresume.
#[test]
fn test_php_src_ftp_ftp_nb_fget_basic2() {
    let out = run_case(
        r#"<?php
require 'server.inc';

$ftp = ftp_connect('127.0.0.1', $port);
ftp_login($ftp, 'user', 'pass');
if (!$ftp) die("Couldn't connect to the server");

$local_file = __DIR__ . DIRECTORY_SEPARATOR . "ftp_nb_fget_basic2.txt";
file_put_contents($local_file, 'ASCIIFoo');
$handle = fopen($local_file, 'a');

var_dump(ftp_nb_fget($ftp, $handle, 'fgetresume.txt', FTP_ASCII, FTP_AUTORESUME));
var_dump(file_get_contents($local_file));
"#,
        &[],
        PhpVersion::Php85,
    );
    assert_expect(
        &out,
        r#"int(2)
string(12) "ASCIIFooBar
""#,
    );
}

/// Replays php-src ext/ftp case `ftp_nb_fget_basic3`: Testing ftp_nb_fget resume parameter.
#[test]
fn test_php_src_ftp_ftp_nb_fget_basic3() {
    let out = run_case(
        r#"<?php
require 'server.inc';

$ftp = ftp_connect('127.0.0.1', $port);
ftp_login($ftp, 'user', 'pass');
if (!$ftp) die("Couldn't connect to the server");

$local_file = __DIR__ . DIRECTORY_SEPARATOR . "ftp_nb_fget_basic3.txt";
file_put_contents($local_file, 'ASCIIFoo');
$handle = fopen($local_file, 'a');

var_dump(ftp_nb_fget($ftp, $handle, 'fgetresume.txt', FTP_ASCII, 8));
var_dump(file_get_contents($local_file));
"#,
        &[],
        PhpVersion::Php85,
    );
    assert_expect(
        &out,
        r#"int(2)
string(12) "ASCIIFooBar
""#,
    );
}

/// Replays php-src ext/ftp case `ftp_nb_fput`: Testing ftp_nb_fput basic functionality.
#[test]
fn test_php_src_ftp_ftp_nb_fput() {
    let out = run_case(
        r#"<?php
require 'server.inc';

$ftp = ftp_connect('127.0.0.1', $port);
ftp_login($ftp, 'user', 'pass');
$ftp or die("Couldn't connect to the server");

$destination_file = basename(__FILE__);
$source_file = fopen(__FILE__, 'r');

var_dump(ftp_nb_fput($ftp, $destination_file, $source_file, FTP_ASCII));
"#,
        &[],
        PhpVersion::Php85,
    );
    assert_expect(
        &out,
        r#"int(1)"#,
    );
}

/// Replays php-src ext/ftp case `ftp_nb_get_during_nb_transfer`: Re-entrant ftp_nb_get() from a stream wrapper during an active non-blocking ftp_nb_get() must not corrupt the outer transfer.
///
/// The stream wrapper's methods carry types here; see the provenance README.
#[test]
fn test_php_src_ftp_ftp_nb_get_during_nb_transfer() {
    let out = run_case(
        r#"<?php
require 'server.inc';

class NbGetDuringNbGet {
    public $context;
    public static $ftp;
    public function stream_open(string $path, string $mode, int $options, ?string &$opened_path): bool {
        return true;
    }
    public function stream_write(string $data): int {
        @ftp_nb_get(self::$ftp, 'php://memory', 'a story.txt', FTP_BINARY);
        return strlen($data);
    }
    public function stream_close(): void {}
    public function stream_eof(): bool {
        return true;
    }
}

stream_wrapper_register('reentrantnbget', NbGetDuringNbGet::class);

$ftp = ftp_connect('127.0.0.1', $port);
var_dump(ftp_login($ftp, 'user', 'pass'));
NbGetDuringNbGet::$ftp = $ftp;

$r = @ftp_nb_get($ftp, 'reentrantnbget://sink', 'a story.txt', FTP_BINARY);
while ($r == FTP_MOREDATA) {
    $r = @ftp_nb_continue($ftp);
}
var_dump($r === FTP_FINISHED);

ftp_close($ftp);
echo "closed\n";
"#,
        &[],
        PhpVersion::Php85,
    );
    assert_expect(
        &out,
        r#"bool(true)
bool(true)
closed"#,
    );
}

/// Replays php-src ext/ftp case `ftp_nb_get_during_transfer`: Re-entrant ftp_nb_get() from a stream wrapper during a blocking ftp_get() must not free the active data connection.
///
/// The stream wrapper's methods carry types here; see the provenance README.
#[test]
fn test_php_src_ftp_ftp_nb_get_during_transfer() {
    let out = run_case(
        r#"<?php
require 'server.inc';

class NbGetDuringGet {
    public $context;
    public static $ftp;
    public function stream_open(string $path, string $mode, int $options, ?string &$opened_path): bool {
        return true;
    }
    public function stream_write(string $data): int {
        @ftp_nb_get(self::$ftp, 'php://memory', 'a story.txt', FTP_BINARY);
        return strlen($data);
    }
    public function stream_close(): void {}
    public function stream_eof(): bool {
        return true;
    }
}

stream_wrapper_register('reentrantget', NbGetDuringGet::class);

$ftp = ftp_connect('127.0.0.1', $port);
var_dump(ftp_login($ftp, 'user', 'pass'));
NbGetDuringGet::$ftp = $ftp;

var_dump(@ftp_get($ftp, 'reentrantget://sink', 'a story.txt', FTP_BINARY));

ftp_close($ftp);
echo "closed\n";
"#,
        &[],
        PhpVersion::Php85,
    );
    assert_expect(
        &out,
        r#"bool(true)
bool(true)
closed"#,
    );
}

/// Replays php-src ext/ftp case `ftp_nb_get_large`: Testing ftp_nb_fget can handle large files incl. resume.
#[test]
fn test_php_src_ftp_ftp_nb_get_large() {
    let out = run_case(
        r#"<?php
require 'server.inc';

$ftp = ftp_connect('127.0.0.1', $port);
ftp_login($ftp, 'user', 'pass');
if (!$ftp) die("Couldn't connect to the server");

$local_file = __DIR__ . DIRECTORY_SEPARATOR . "ftp_nb_get_large.txt";
touch($local_file);
ftp_nb_get($ftp, $local_file, 'fget_large.txt', FTP_BINARY, 5368709119);
$fp = fopen($local_file, 'r');
fseek($fp, 5368709119);
var_dump(fread($fp, 1));
var_dump(filesize($local_file));
fclose($fp);
"#,
        &[],
        PhpVersion::Php85,
    );
    assert_expect(
        &out,
        r#"string(1) "X"
int(5368709120)"#,
    );
}

/// Replays php-src ext/ftp case `ftp_nb_put`: Testing ftp_nb_put basic functionality.
#[test]
fn test_php_src_ftp_ftp_nb_put() {
    let out = run_case(
        r#"<?php
require 'server.inc';

$ftp = ftp_connect('127.0.0.1', $port);
ftp_login($ftp, 'user', 'pass');
$ftp or die("Couldn't connect to the server");

$destination_file = basename(__FILE__);
$source_file = __FILE__;

var_dump(ftp_nb_put($ftp, $destination_file, $source_file, FTP_ASCII));
"#,
        &[],
        PhpVersion::Php85,
    );
    assert_expect(
        &out,
        r#"int(1)"#,
    );
}

/// Replays php-src ext/ftp case `ftp_pasv`: Testing ftp_pasv basic functionality.
#[test]
fn test_php_src_ftp_ftp_pasv() {
    let out = run_case(
        r#"<?php
require 'server.inc';

$ftp = ftp_connect('127.0.0.1', $port);
ftp_login($ftp, 'user', 'pass');
$ftp or die("Couldn't connect to the server");

var_dump(ftp_pasv($ftp, false));
"#,
        &[],
        PhpVersion::Php85,
    );
    assert_expect(
        &out,
        r#"bool(true)"#,
    );
}

/// Replays php-src ext/ftp case `ftp_rawlist_basic1`: Testing ftp_rawlist basic functionality.
#[test]
fn test_php_src_ftp_ftp_rawlist_basic1() {
    let out = run_case(
        r#"<?php
require 'server.inc';

$ftp = ftp_connect('127.0.0.1', $port);
ftp_login($ftp, 'user', 'pass');
$ftp or die("Couldn't connect to the server");

$result = ftp_rawlist($ftp, 'www/');
var_dump(is_array($result));
var_dump($result);
ftp_close($ftp);
"#,
        &[],
        PhpVersion::Php85,
    );
    assert_expect(
        &out,
        r#"bool(true)
array(3) {
  [0]=>
  string(5) "file1"
  [1]=>
  string(5) "file1"
  [2]=>
  string(9) "file
b0rk"
}"#,
    );
}

/// Replays php-src ext/ftp case `ftp_rawlist_basic2`: Testing ftp_rawlist returns false on server error.
#[test]
fn test_php_src_ftp_ftp_rawlist_basic2() {
    let out = run_case(
        r#"<?php
require 'server.inc';

$ftp = ftp_connect('127.0.0.1', $port);
ftp_login($ftp, 'user', 'pass');
if (!$ftp) die("Couldn't connect to the server");

var_dump(ftp_rawlist($ftp, 'no_exists/'));
"#,
        &[],
        PhpVersion::Php85,
    );
    assert_expect(
        &out,
        r#"bool(false)"#,
    );
}

/// Replays php-src ext/ftp case `ftp_rename_basic1`: FTP basic ftp_rename calls.
#[test]
fn test_php_src_ftp_ftp_rename_basic1() {
    let out = run_case(
        r#"<?php
require 'server.inc';

$ftp = ftp_connect('127.0.0.1', $port);
if (!$ftp) die("Couldn't connect to the server");

ftp_login($ftp, 'user', 'pass');

var_dump(ftp_rename($ftp, 'existing_file', 'nonexisting_file'));
var_dump(ftp_rename($ftp, 'nonexisting_file', 'nonexisting_file'));
"#,
        &[],
        PhpVersion::Php85,
    );
    assert_expectf(
        &out,
        r#"bool(true)

Warning: ftp_rename(): No such file or directory in %stest.php on line 10
bool(false)"#,
    );
}

/// Replays php-src ext/ftp case `ftp_rmdir_basic`: Testing ftp_rmdir returns true.
#[test]
fn test_php_src_ftp_ftp_rmdir_basic() {
    let out = run_case(
        r#"<?php
require 'server.inc';

$ftp = ftp_connect('127.0.0.1', $port);
if (!$ftp) die("Couldn't connect to the server");
ftp_login($ftp, 'user', 'pass');

var_dump(ftp_rmdir($ftp, 'www/'));
"#,
        &[],
        PhpVersion::Php85,
    );
    assert_expect(
        &out,
        r#"bool(true)"#,
    );
}

/// Replays php-src ext/ftp case `ftp_set_option`: Testing ftp_set_option basic functionality.
#[test]
fn test_php_src_ftp_ftp_set_option() {
    let out = run_case(
        r#"<?php
require 'server.inc';

$ftp = ftp_connect('127.0.0.1', $port);
ftp_login($ftp, 'user', 'pass');
$ftp or die("Couldn't connect to the server");

var_dump(ftp_set_option($ftp, FTP_TIMEOUT_SEC, 10));
var_dump(ftp_set_option($ftp, FTP_AUTOSEEK, false));
var_dump(ftp_set_option($ftp, FTP_USEPASVADDRESS, true));
"#,
        &[],
        PhpVersion::Php85,
    );
    assert_expect(
        &out,
        r#"bool(true)
bool(true)
bool(true)"#,
    );
}

/// Replays php-src ext/ftp case `ftp_set_option_errors`: Testing ftp_set_option errors while setting up.
#[test]
fn test_php_src_ftp_ftp_set_option_errors() {
    let out = run_case(
        r#"<?php
require 'server.inc';
define('FOO_BAR', 10);

$ftp = ftp_connect('127.0.0.1', $port);
ftp_login($ftp, 'user', 'pass');
$ftp or die("Couldn't connect to the server");

$options = [
    [ 'option' => FTP_TIMEOUT_SEC, 'value' => 0 ],
	[ 'option' => FTP_TIMEOUT_SEC, 'value' => '0' ],
	[ 'option' => FTP_USEPASVADDRESS, 'value' => ['1'] ],
	[ 'option' => FTP_AUTOSEEK, 'value' => 'true' ],
	[ 'option' => FOO_BAR, 'value' => 1 ],
];
foreach ($options as $option) try {
	var_dump(ftp_set_option($ftp, $option['option'], $option['value']));
} catch (\Throwable $ex) {
	echo "Exception: ", $ex->getMessage(), "\n";
}
"#,
        &[],
        PhpVersion::Php85,
    );
    assert_expect(
        &out,
        r#"Exception: ftp_set_option(): Argument #3 ($value) must be greater than 0 for the FTP_TIMEOUT_SEC option
Exception: ftp_set_option(): Argument #3 ($value) must be of type int for the FTP_TIMEOUT_SEC option, string given
Exception: ftp_set_option(): Argument #3 ($value) must be of type bool for the FTP_USEPASVADDRESS option, array given
Exception: ftp_set_option(): Argument #3 ($value) must be of type bool for the FTP_AUTOSEEK option, string given
Exception: ftp_set_option(): Argument #2 ($option) must be one of FTP_TIMEOUT_SEC, FTP_AUTOSEEK, or FTP_USEPASVADDRESS"#,
    );
}

/// Replays php-src ext/ftp case `ftp_site_basic`: ftp_site function basic functionality.
#[test]
fn test_php_src_ftp_ftp_site_basic() {
    let out = run_case(
        r#"<?php
require 'server.inc';

$ftp = ftp_connect('127.0.0.1', $port);
$ftp or die("Couldn't connect to the server");

ftp_login($ftp, 'user', 'pass') or die("Couldn't login into the server");

var_dump(ftp_site($ftp, 'CHMOD 0600 file'));
var_dump(ftp_site($ftp, 'foo bar baz'));
"#,
        &[],
        PhpVersion::Php85,
    );
    assert_expectf(
        &out,
        r#"bool(true)

Warning: ftp_site(): Syntax error, command unrecognized. in %s on line %d
bool(false)"#,
    );
}

/// Replays php-src ext/ftp case `ftp_ssl_connect_error`: Test ftp_ssl_connect() function : error conditions.
#[test]
fn test_php_src_ftp_ftp_ssl_connect_error() {
    let out = run_case(
        r#"<?php
echo "*** Testing ftp_ssl_connect() function : error conditions ***\n";
echo "\n-- Testing ftp_ssl_connect() function on failure --\n";
var_dump(ftp_ssl_connect('totes.invalid'));

echo "\n-- Testing ftp_ssl_connect() function timeout exception for value 0 --\n";
try {
    ftp_ssl_connect('totes.invalid', 21, 0);
} catch (ValueError $exception) {
    echo $exception->getMessage() . "\n";
}

echo "===DONE===\n";
"#,
        &[],
        PhpVersion::Php85,
    );
    assert_expectf(
        &out,
        r#"*** Testing ftp_ssl_connect() function : error conditions ***

-- Testing ftp_ssl_connect() function on failure --

Warning: ftp_ssl_connect(): php_network_getaddresses: getaddrinfo for %s failed: %s in %s on line %d
bool(false)

-- Testing ftp_ssl_connect() function timeout exception for value 0 --
ftp_ssl_connect(): Argument #3 ($timeout) must be greater than 0
===DONE==="#,
    );
}

/// Replays php-src ext/ftp case `gh10521`: GH-10521 (ftp_get/ftp_nb_get resumepos offset is maximum 10GB).
#[test]
fn test_php_src_ftp_gh10521() {
    let out = run_case(
        r#"<?php
require 'server.inc';

$ftp = ftp_connect('127.0.0.1', $port);
if (!$ftp) die("Couldn't connect to the server");

var_dump(ftp_login($ftp, 'anonymous', 'IEUser@'));

$local_file = __DIR__ . DIRECTORY_SEPARATOR . "gh10521.txt";

foreach ([12345678910, 9223372036854775807] as $size) {
    $handle = fopen($local_file, 'w');
    // Doesn't actually succeed in transferring a file. The file transfer gets aborted by our fake server.
    // We just want to see if the offset was correctly received.
    ftp_fget($ftp, $handle, 'gh10521', FTP_ASCII, $size);
    fclose($handle);
}
"#,
        &[],
        PhpVersion::Php85,
    );
    assert_expectf(
        &out,
        r#"bool(true)

%s: ftp_fget(): Can't open data connection (12345678910). in %s on line %d

%s: ftp_fget(): Can't open data connection (9223372036854775807). in %s on line %d"#,
    );
}

/// Replays php-src ext/ftp case `gh10562`: GH-10562 (Memory leak with consecutive ftp_nb_fget).
#[test]
fn test_php_src_ftp_gh10562() {
    let out = run_case(
        r#"<?php
require 'server.inc';

$ftp = ftp_connect('127.0.0.1', $port);
if (!$ftp) die("Couldn't connect to the server");

var_dump(ftp_login($ftp, 'anonymous', 'IEUser@'));

$local_file = __DIR__ . DIRECTORY_SEPARATOR . "gh10562.txt";
$fout = fopen($local_file, "w");

// This requests more data, but we don't do the loop to fetch it.
$ret = ftp_nb_fget($ftp, $fout, "fget", FTP_BINARY, 0);
var_dump($ret == FTP_MOREDATA);

// This aborts the previous request, fetches the whole "a story" file.
$ret = ftp_nb_fget($ftp, $fout, "a story", FTP_BINARY, 0);
while ($ret == FTP_MOREDATA) {
    $ret = ftp_nb_continue($ftp);
}

fclose($fout);

echo file_get_contents($local_file), "\n";
"#,
        &[],
        PhpVersion::Php85,
    );
    assert_expect(
        &out,
        r#"bool(true)
bool(true)
BINARYFooBar
For sale: baby shoes, never worn."#,
    );
}

/// Replays php-src ext/ftp case `gh20601`: GH-20601 (ftp_connect timeout overflow).
#[test]
fn test_php_src_ftp_gh20601() {
    let out = run_case(
        r#"<?php
try {
	ftp_connect('127.0.0.1', 1024, PHP_INT_MAX);
} catch (\ValueError $e) {
	echo $e->getMessage();
}
"#,
        &[],
        PhpVersion::Php85,
    );
    assert_expectf(
        &out,
        r#"ftp_connect(): Argument #3 ($timeout) must be less than %d"#,
    );
}

/// Replays php-src ext/ftp case `gh20601_set_option`: GH-20601 (ftp_set_option FTP_TIMEOUT_SEC timeout overflow).
#[test]
fn test_php_src_ftp_gh20601_set_option() {
    let out = run_case(
        r#"<?php
require 'server.inc';

$ftp = ftp_connect('127.0.0.1', $port);
$ftp or die("Couldn't connect to the server");
ftp_login($ftp, 'user', 'pass');

try {
	ftp_set_option($ftp, FTP_TIMEOUT_SEC, PHP_INT_MAX);
} catch (\ValueError $e) {
	echo $e->getMessage();
}
"#,
        &[],
        PhpVersion::Php85,
    );
    assert_expectf(
        &out,
        r#"ftp_set_option(): Argument #3 ($value) must be less than %d for the FTP_TIMEOUT_SEC option"#,
    );
}

/// Replays php-src ext/ftp case `gh20601_ssl`: GH-20601 (ftp_ssl_connect timeout overflow).
#[test]
fn test_php_src_ftp_gh20601_ssl() {
    let out = run_case(
        r#"<?php
try {
	ftp_ssl_connect('127.0.0.1', 1024, PHP_INT_MAX);
} catch (\ValueError $e) {
	echo $e->getMessage();
}
"#,
        &[],
        PhpVersion::Php85,
    );
    assert_expectf(
        &out,
        r#"ftp_ssl_connect(): Argument #3 ($timeout) must be less than %d"#,
    );
}

/// Replays php-src ext/ftp case `ftp_get_ascii_bare_cr` as of PHP 8.6.0: ftp_get() ASCII mode: bare CR is preserved, CRLF folds to LF.
#[test]
fn test_php_src_ftp_ftp_get_ascii_bare_cr_php86() {
    let out = run_case(
        r#"<?php
require 'server.inc';

$ftp = ftp_connect('127.0.0.1', $port);
ftp_login($ftp, 'user', 'pass');
$ftp or die("Couldn't connect to the server");

$local = __DIR__ . "/bare_cr_out.txt";

$expected = "line1\nba\rre\nend" . str_repeat("X", 4078) . "\r" . str_repeat("Y", 10);

var_dump(ftp_get($ftp, $local, 'bare_cr', FTP_ASCII));
var_dump(file_get_contents($local) === $expected);

var_dump(ftp_get($ftp, $local, 'trailing_cr', FTP_ASCII));
var_dump(file_get_contents($local) === "trail\r");
"#,
        &[],
        PhpVersion::Php86,
    );
    assert_expect(
        &out,
        r#"bool(true)
bool(true)
bool(true)
bool(true)"#,
    );
}

/// Replays php-src ext/ftp case `ftp_get_data_accept_timeout` as of PHP 8.6.0: ftp_get()/ftp_nb_get() fail cleanly when the active data connection is never opened.
#[test]
fn test_php_src_ftp_ftp_get_data_accept_timeout_php86() {
    let out = run_case(
        r#"<?php
require 'server.inc';

$ftp = ftp_connect('127.0.0.1', $port, 1);
if (!$ftp) die("Couldn't connect to the server");

var_dump(ftp_login($ftp, 'anonymous', 'IEUser@'));
var_dump(ftp_pasv($ftp, false));

$local_file = __DIR__ . DIRECTORY_SEPARATOR . "ftp_get_data_accept_timeout.txt";

var_dump(ftp_get($ftp, $local_file, 'no_data_connection', FTP_BINARY));
var_dump(ftp_nb_get($ftp, $local_file, 'no_data_connection', FTP_BINARY) === FTP_FAILED);

ftp_close($ftp);
"#,
        &[],
        PhpVersion::Php86,
    );
    assert_expectf(
        &out,
        r#"bool(true)
bool(true)

Warning: ftp_get(): %s timed out in %s on line %d

Warning: ftp_get(): File status okay; about to open data connection. in %s on line %d
bool(false)

Warning: ftp_nb_get(): %s timed out in %s on line %d

Warning: ftp_nb_get(): File status okay; about to open data connection. in %s on line %d
bool(true)"#,
    );
}

/// Replays php-src ext/ftp case `ftp_nb_get_during_nb_transfer` as of PHP 8.6.0: Re-entrant ftp_nb_get() from a stream wrapper during an active non-blocking ftp_nb_get() must not corrupt the outer transfer.
///
/// The stream wrapper's methods carry types here; see the provenance README.
#[test]
fn test_php_src_ftp_ftp_nb_get_during_nb_transfer_php86() {
    let out = run_case(
        r#"<?php
require 'server.inc';

class NbGetDuringNbGet {
    public $context;
    public static $ftp;
    public static $error;
    public function stream_open(string $path, string $mode, int $options, ?string &$opened_path): bool {
        return true;
    }
    public function stream_write(string $data): int {
        try {
            ftp_nb_get(self::$ftp, 'php://memory', 'a story.txt', FTP_BINARY);
        } catch (Throwable $e) {
            /* recorded rather than echoed: stream_write() may run more than once */
            self::$error = $e::class . ': ' . $e->getMessage();
        }
        return strlen($data);
    }
    public function stream_close(): void {}
    public function stream_eof(): bool {
        return true;
    }
}

stream_wrapper_register('reentrantnbget', NbGetDuringNbGet::class);

$ftp = ftp_connect('127.0.0.1', $port);
var_dump(ftp_login($ftp, 'user', 'pass'));
NbGetDuringNbGet::$ftp = $ftp;

$r = @ftp_nb_get($ftp, 'reentrantnbget://sink', 'a story.txt', FTP_BINARY);
while ($r == FTP_MOREDATA) {
    $r = @ftp_nb_continue($ftp);
}
var_dump($r === FTP_FINISHED);

var_dump(NbGetDuringNbGet::$error);

ftp_close($ftp);
echo "closed\n";
"#,
        &[],
        PhpVersion::Php86,
    );
    assert_expect(
        &out,
        r#"bool(true)
bool(true)
string(68) "Error: Cannot start a transfer while another transfer is in progress"
closed"#,
    );
}

/// Replays php-src ext/ftp case `ftp_nb_get_during_transfer` as of PHP 8.6.0: Re-entrant ftp_nb_get() from a stream wrapper during a blocking ftp_get() must not free the active data connection.
///
/// The stream wrapper's methods carry types here; see the provenance README.
#[test]
fn test_php_src_ftp_ftp_nb_get_during_transfer_php86() {
    let out = run_case(
        r#"<?php
require 'server.inc';

class NbGetDuringGet {
    public $context;
    public static $ftp;
    public static $error;
    public function stream_open(string $path, string $mode, int $options, ?string &$opened_path): bool {
        return true;
    }
    public function stream_write(string $data): int {
        try {
            ftp_nb_get(self::$ftp, 'php://memory', 'a story.txt', FTP_BINARY);
        } catch (Throwable $e) {
            /* recorded rather than echoed: stream_write() may run more than once */
            self::$error = $e::class . ': ' . $e->getMessage();
        }
        return strlen($data);
    }
    public function stream_close(): void {}
    public function stream_eof(): bool {
        return true;
    }
}

stream_wrapper_register('reentrantget', NbGetDuringGet::class);

$ftp = ftp_connect('127.0.0.1', $port);
var_dump(ftp_login($ftp, 'user', 'pass'));
NbGetDuringGet::$ftp = $ftp;

var_dump(@ftp_get($ftp, 'reentrantget://sink', 'a story.txt', FTP_BINARY));

var_dump(NbGetDuringGet::$error);

ftp_close($ftp);
echo "closed\n";
"#,
        &[],
        PhpVersion::Php86,
    );
    assert_expect(
        &out,
        r#"bool(true)
bool(true)
string(68) "Error: Cannot start a transfer while another transfer is in progress"
closed"#,
    );
}

/// Replays php-src ext/ftp case `ftp_nb_transfer_during_transfer` as of PHP 8.6.0: ftp_nb_fget(), ftp_nb_fput(), ftp_nb_get() and ftp_nb_put() throw when a transfer is already in progress.
///
/// The stream wrapper's methods carry types here; see the provenance README.
#[test]
fn test_php_src_ftp_ftp_nb_transfer_during_transfer_php86() {
    let out = run_case(
        r#"<?php
require 'server.inc';

class TransferDuringNbWrite {
    public $context;
    public static $ftp;
    public static mixed $call = null;
    public function stream_open(string $path, string $mode, int $options, ?string &$opened_path): bool {
        return true;
    }
    public function stream_write(string $data): int {
        try {
            (self::$call)(self::$ftp);
        } catch (Throwable $e) {
            echo $e::class, ': ', $e->getMessage(), "\n";
        }
        return strlen($data);
    }
    public function stream_close(): void {}
    public function stream_eof(): bool {
        return true;
    }
}

stream_wrapper_register('reentrantnb', TransferDuringNbWrite::class);

$ftp = ftp_connect('127.0.0.1', $port);
var_dump(ftp_login($ftp, 'user', 'pass'));
TransferDuringNbWrite::$ftp = $ftp;

$sink = fopen('php://memory', 'w+');
/* ftp_nb_put() opens the local file before it reaches the guard, so it has to exist. */
$local = __DIR__ . '/ftp_nb_transfer_during_transfer.tmp';
file_put_contents($local, 'payload');

$calls = [
    static fn ($ftp) => ftp_nb_fget($ftp, $sink, 'a story.txt', FTP_BINARY),
    static fn ($ftp) => ftp_nb_fput($ftp, 'a story.txt', $sink, FTP_BINARY),
    static fn ($ftp) => ftp_nb_get($ftp, $local, 'a story.txt', FTP_BINARY),
    static fn ($ftp) => ftp_nb_put($ftp, 'a story.txt', $local, FTP_BINARY),
];

foreach ($calls as $call) {
    TransferDuringNbWrite::$call = $call;
    @ftp_nb_get($ftp, 'reentrantnb://sink', 'a story.txt', FTP_BINARY);
}

ftp_close($ftp);
echo "closed\n";
"#,
        &[],
        PhpVersion::Php86,
    );
    assert_expect(
        &out,
        r#"bool(true)
Error: Cannot start a transfer while another transfer is in progress
Error: Cannot start a transfer while another transfer is in progress
Error: Cannot start a transfer while another transfer is in progress
Error: Cannot start a transfer while another transfer is in progress
closed"#,
    );
}
