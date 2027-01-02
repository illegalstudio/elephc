//! Purpose:
//! php-src's tests of `session_set_save_handler()`, `SessionHandler` and the handler interfaces.
//!
//! Called from:
//! - `super::run`, which compiles every case of one list into one program.
//!
//! Key details:
//! - Derived from php-src 8.5.10 `ext/session/tests` (PHP License 3.01) and kept inline; `name` is
//!   the php-src test. Classes and functions two cases both declare carry another last character.

use super::Case;

/// The cases, in the order the server answers them.
pub(super) const HANDLERS: &[Case] = &[
    Case {
        name: "user_session_module_basic_set_save_handler_test",
        php: r#"<?php
error_reporting(E_ALL);
ob_start();

class handler implements SessionHandlerInterface {
    public $data = 'baz|O:3:"foo":2:{s:3:"bar";s:2:"ok";s:3:"yes";i:1;}arr|a:1:{i:3;O:3:"foo":2:{s:3:"bar";s:2:"ok";s:3:"yes";i:1;}}';
    function open($save_path, $session_name): bool
    {
        print "OPEN: $session_name\n";
        return true;
    }
    function close(): bool
    {
        return true;
    }
    function read($key): string|false
    {
        print "READ: $key\n";
        return $GLOBALS["hnd"]->data;
    }

    function write($key, $val): bool
    {
        print "WRITE: $key, $val\n";
        $GLOBALS["hnd"]->data = $val;
        return true;
    }

    function destroy($key): bool
    {
        print "DESTROY: $key\n";
        return true;
    }

    function gc($max_lifetime): int { return 1; }
}

$hnd = new handler;

class foo {
    public $bar = "ok";
    public $yes;
    function method() { $this->yes++; }
}

session_set_save_handler(new handler());

session_id("test004");
session_start();
$_SESSION["baz"]->method();
$_SESSION["arr"][3]->method();

var_dump($_SESSION["baz"]);
var_dump($_SESSION["arr"]);

session_write_close();

session_set_save_handler(new handler());
session_start();

var_dump($_SESSION["baz"]);
var_dump($_SESSION["arr"]);

session_destroy();
"#,
        ini: &[("session.use_cookies", r#"0"#), ("session.use_strict_mode", r#"0"#), ("session.name", r#"PHPSESSID"#), ("session.serialize_handler", r#"php"#)],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#"OPEN: PHPSESSID
READ: test004
object(foo)#3 (2) {
  ["bar"]=>
  string(2) "ok"
  ["yes"]=>
  int(2)
}
array(1) {
  [3]=>
  object(foo)#4 (2) {
    ["bar"]=>
    string(2) "ok"
    ["yes"]=>
    int(2)
  }
}
WRITE: test004, baz|O:3:"foo":2:{s:3:"bar";s:2:"ok";s:3:"yes";i:2;}arr|a:1:{i:3;O:3:"foo":2:{s:3:"bar";s:2:"ok";s:3:"yes";i:2;}}
OPEN: PHPSESSID
READ: test004
object(foo)#4 (2) {
  ["bar"]=>
  string(2) "ok"
  ["yes"]=>
  int(2)
}
array(1) {
  [3]=>
  object(foo)#3 (2) {
    ["bar"]=>
    string(2) "ok"
    ["yes"]=>
    int(2)
  }
}
DESTROY: test004"#,
    },
    Case {
        name: "user_session_module_bug31454",
        php: r#"<?php

try {
    session_set_save_handler(
        array(&$arf, 'open'),
        array(&$arf, 'close'),
        array(&$arf, 'read'),
        array(&$arf, 'write'),
        array(&$arf, 'destroy'),
        array(&$arf, 'gc')
    );
} catch (TypeError $exception) {
    echo $exception->getMessage() . "\n";
}

echo "Done\n";
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"Deprecated: session_set_save_handler(): Providing individual callbacks instead of an object implementing SessionHandlerInterface is deprecated in %s on line %d
session_set_save_handler(): Argument #1 ($open) must be a valid callback, first array member is not a valid class name or object
Done"#,
    },
    Case {
        name: "user_session_module_bug32330",
        php: r#"<?php
error_reporting(E_ALL);

class MySessionHandler implements SessionHandlerInterface {
    function open($path, $name): bool
    {
        echo "open: path = {$path}, name = {$name}\n";
        return TRUE;
    }

    function close(): bool
    {
        echo "close\n";
        return TRUE;
    }

    function read($id): string|false
    {
        echo "read: id = {$id}\n";
        return '';
    }

    function write($id, $data): bool
    {
        echo "write: id = {$id}, data = {$data}\n";
        return TRUE;
    }

    function destroy($id): bool
    {
        echo "destroy: id = {$id}\n";
        return TRUE;
    }

    function gc($maxlifetime): int
    {
        echo "gc: maxlifetime = {$maxlifetime}\n";
        return 1;
    }
}

session_set_save_handler(new MySessionHandler());

// without output buffering, the debug messages will cause all manner of warnings
ob_start();

session_start();
$_SESSION['A'] = 'B';
session_write_close();

session_start();
$_SESSION['C'] = 'D';
session_destroy();

session_start();
$_SESSION['E'] = 'F';
// Don't try to destroy this time!
"#,
        ini: &[("session.use_trans_sid", r#"0"#), ("session.use_cookies", r#"1"#), ("session.name", r#"sid"#), ("session.save_path", r#"{TMP}"#), ("session.gc_probability", r#"1"#), ("session.gc_divisor", r#"1"#)],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"open: path = %s, name = sid
read: id = %s
gc: maxlifetime = %d
write: id = %s, data = A|s:1:"B";
close
open: path = %s, name = sid
read: id = %s
gc: maxlifetime = %d
destroy: id = %s
close
open: path = %s, name = sid
read: id = %s
gc: maxlifetime = %d
write: id = %s, data = E|s:1:"F";
close"#,
    },
    Case {
        name: "user_session_module_bug55688",
        php: r#"<?php
ini_set('session.save_handler', 'files');
$x = new SessionHandler;

try {
    $x->gc(1);
} catch (Error $exception) {
    echo $exception->getMessage() . "\n";
}
"#,
        ini: &[("session.save_handler", r#"files"#)],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#"Session is not active"#,
    },
    Case {
        name: "user_session_module_bug61728",
        php: r#"<?php
function output_html($ext) {
    return (string)strlen($ext);
}

class MySessionHandle0 implements SessionHandlerInterface {
    function open ($save_path, $session_name): bool {
        return true;
    }

    function close(): bool {
        return true;
    }

    function read ($id): string {
        return '';
    }

    function write ($id, $sess_data): bool {
        ob_start("output_html");
        echo "laruence";
        ob_end_flush();
        return true;
    }

    function destroy ($id): bool {
        return true;
    }

    function gc ($maxlifetime): int {
        return 1;
    }
}

session_set_save_handler(new MySessionHandle0());
session_start();
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#"8"#,
    },
    Case {
        name: "user_session_module_bug63379",
        php: r#"<?php

ob_start();

$handler = new SessionHandler;
session_set_save_handler($handler);

session_start();

$_SESSION['foo'] = 'hello';
var_dump($_SESSION);

session_regenerate_id(true);

echo "*** Regenerated ***\n";
var_dump($_SESSION);

$_SESSION['bar'] = 'world';

var_dump($_SESSION);

session_write_close();
session_unset();

session_start();
var_dump($_SESSION);
"#,
        ini: &[("session.save_handler", r#"files"#), ("session.name", r#"PHPSESSID"#)],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#"array(1) {
  ["foo"]=>
  string(5) "hello"
}
*** Regenerated ***
array(1) {
  ["foo"]=>
  string(5) "hello"
}
array(2) {
  ["foo"]=>
  string(5) "hello"
  ["bar"]=>
  string(5) "world"
}
array(2) {
  ["foo"]=>
  string(5) "hello"
  ["bar"]=>
  string(5) "world"
}"#,
    },
    Case {
        name: "user_session_module_bug63379_nodestroy",
        php: r#"<?php

ob_start();

$handler = new SessionHandler;
session_set_save_handler($handler);

session_start();

$_SESSION['foo'] = 'hello';
var_dump($_SESSION);

session_regenerate_id(false);

echo "*** Regenerated ***\n";
var_dump($_SESSION);

$_SESSION['bar'] = 'world';

var_dump($_SESSION);

session_write_close();
session_unset();

session_start();
var_dump($_SESSION);
"#,
        ini: &[("session.save_handler", r#"files"#), ("session.name", r#"PHPSESSID"#)],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#"array(1) {
  ["foo"]=>
  string(5) "hello"
}
*** Regenerated ***
array(1) {
  ["foo"]=>
  string(5) "hello"
}
array(2) {
  ["foo"]=>
  string(5) "hello"
  ["bar"]=>
  string(5) "world"
}
array(2) {
  ["foo"]=>
  string(5) "hello"
  ["bar"]=>
  string(5) "world"
}"#,
    },
    Case {
        name: "user_session_module_bug67972",
        php: r#"<?php

try {
    (new SessionHandler)->create_sid();
} catch (Error $exception) {
    echo $exception->getMessage() . "\n";
}
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#"Session is not active"#,
    },
    Case {
        name: "user_session_module_bug69111",
        php: r#"<?php
$sh = new SessionHandler;
session_set_save_handler($sh);

// session_start(); // Uncommenting this makes it not crash when reading the session (see below), but it will not return any data.

try {
    $sh->open('path', 'name');
} catch (Error $exception) {
    echo $exception->getMessage() . "\n";
}

try {
    $sh->write("foo", "bar");
} catch (Error $exception) {
    echo $exception->getMessage() . "\n";
}

try {
    $sh->read("");
} catch (Error $exception) {
    echo $exception->getMessage() . "\n";
}
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#"Session is not active
Session is not active
Session is not active"#,
    },
    Case {
        name: "user_session_module_bug70133",
        php: r#"<?php

class CustomReadHandler extends \SessionHandler {

    public function read($session_id): string|false {
        return parent::read('mycustomsession');
    }
}

ob_start();

session_set_save_handler(new CustomReadHandler(), true);

session_id('mycustomsession');
session_start();
$_SESSION['foo'] = 'hoge';
var_dump(session_id());
session_commit();

session_id('otherid');
session_start();
var_dump($_SESSION);
var_dump(session_id());
"#,
        ini: &[("session.save_handler", r#"files"#), ("session.use_strict_mode", r#"0"#)],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#"string(15) "mycustomsession"
array(1) {
  ["foo"]=>
  string(4) "hoge"
}
string(7) "otherid""#,
    },
    Case {
        name: "user_session_module_bug78624",
        php: r#"<?php

ob_start();

echo "*** Test session_set_save_handler() : session_gc() returns the number of deleted records. ***\n";

class MySession implements SessionHandlerInterface {
    public function open($path, $name): bool {
        echo 'Open', "\n";
        return true;
    }
    public function read($key): string|false {
        echo 'Read ', session_id(), "\n";
        return '';
    }
    public function write($key, $data): bool {
        echo 'Write ', session_id(), "\n";
        return true;
    }
    public function close(): bool {
        echo 'Close ', session_id(), "\n";
        return true;
    }
    public function destroy($key): bool {
        echo 'Destroy ', session_id(), "\n";
        return true;
    }
    public function gc($ts): int|false {
        echo 'Garbage collect', "\n";
        return 1;
    }
}

$handler = new MySession;
session_set_save_handler($handler);
session_start();
var_dump(session_gc());
session_write_close();
"#,
        ini: &[("session.name", r#"PHPSESSID"#), ("session.save_handler", r#"files"#), ("session.gc_probability", r#"0"#)],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"*** Test session_set_save_handler() : session_gc() returns the number of deleted records. ***
Open
Read %s
Garbage collect
int(1)
Write %s
Close %s"#,
    },
    Case {
        name: "user_session_module_bug79091",
        php: r#"<?php
class MySessionHandle1 implements SessionHandlerInterface, SessionIdInterface, SessionUpdateTimestampHandlerInterface
{
    public function close(): bool
    {
        return true;
    }

    public function destroy($session_id): bool
    {
        return true;
    }

    public function gc($maxlifetime): int|false
    {
        return true;
    }

    public function open($save_path, $session_name): bool
    {
        return true;
    }

    public function read($session_id): string|false
    {
        return '';
    }

    public function write($session_id, $session_data): bool
    {
        return true;
    }

    public function create_sid(): string
    {
        return uniqid();
    }

    public function updateTimestamp($key, $val): bool
    {
        return true;
    }

    public function validateId($key): bool
    {
        return true;
    }
}

ob_start();
var_dump(session_set_save_handler(new MySessionHandle1()));
var_dump(session_start());
ob_flush();
session_create_id();
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"bool(true)
bool(true)

Warning: session_create_id(): Failed to create new ID in %s on line %d"#,
    },
    Case {
        name: "user_session_module_error_when_setting_save_handler_ini_setting_in_runtime",
        php: r#"<?php
ini_set('session.save_handler', 'user');
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"Warning: ini_set(): Session save handler "user" cannot be set by ini_set() in %s on line %d"#,
    },
    Case {
        name: "user_session_module_gh7787",
        php: r#"<?php
class MySessionHandle2 extends SessionHandler implements SessionUpdateTimestampHandlerInterface
{
    public function open($path, $sessname): bool {
        return true;
    }

    public function close(): bool {
        return true;
    }

    public function read($sessid): string|false {
        return 'foo|s:3:"foo";';
    }

    public function write($sessid, $sessdata): bool {
        return false;
    }

    public function destroy($sessid): bool {
        return true;
    }

    public function gc($maxlifetime): int|false {
        return true;
    }

    public function create_sid(): string {
        return sha1(random_bytes(32));
    }

    public function validateId($sid): bool {
        return true;
    }

    public function updateTimestamp($sessid, $sessdata): bool {
        return false;
    }
}

ob_start();

$handler = new MySessionHandle2();
session_set_save_handler($handler);

session_start();
$_SESSION['foo'] = 'bar';
session_write_close();

session_start();
session_write_close();

session_set_save_handler(
    fn() => true,
    fn() => true,
    fn() => 'foo|s:3:"foo";',
    fn() => false,
    fn() => true,
    fn() => true,
    fn() => sha1(random_bytes(32)),
    fn() => true,
    fn() => false,
);

session_start();
$_SESSION['foo'] = 'bar';
session_write_close();

session_start();
session_write_close();
"#,
        ini: &[("session.use_strict_mode", r#"0"#)],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"Warning: session_write_close(): Failed to write session data using user defined save handler. (session.save_path: %S, handler: MySessionHandle2::write) in %s on line %d

Warning: session_write_close(): Failed to write session data using user defined save handler. (session.save_path: %S, handler: MySessionHandle2::updateTimestamp) in %s on line %d

Deprecated: session_set_save_handler(): Providing individual callbacks instead of an object implementing SessionHandlerInterface is deprecated in %s on line %d

Warning: session_write_close(): Failed to write session data using user defined save handler. (session.save_path: %S, handler: write) in %s on line %d

Warning: session_write_close(): Failed to write session data using user defined save handler. (session.save_path: %S, handler: update_timestamp) in %s on line %d"#,
    },
    Case {
        name: "user_session_module_gh9583",
        php: r#"<?php

class SessionHandlerTester implements \SessionHandlerInterface
{

    public function close(): bool { return true; }

    public function destroy($id): bool { return true; }

    public function gc($max_lifetime): int|false { return 1; }

    public function open($path, $name): bool { return true; }

    public function read($id): string { return ''; }

    public function write($id, $data): bool { return true; }

    //public function create_sid() { return uniqid(); }

    //public function validateId($key) { return true; }
}

$obj = new SessionHandlerTester();
ini_set('session.use_strict_mode','1');
session_set_save_handler($obj);
session_start();

echo "\nvalidateId() ".(method_exists($obj,'validateId')?('returns '.($obj->validateId(1)?'true':'false')):'is commented out');
echo "\n";
$sessionId = session_create_id();
echo "\nSession ID:".$sessionId;
echo "\n";
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"validateId() is commented out

Session ID:%s"#,
    },
    Case {
        name: "user_session_module_gh9583_extra",
        php: r#"<?php

class SessionHandlerTeste0 implements \SessionHandlerInterface
{

    public function close(): bool { return true; }

    public function destroy($id): bool { return true; }

    public function gc($max_lifetime): int|false { return 1; }

    public function open($path, $name): bool { return true; }

    public function read($id): string { return ''; }

    public function write($id, $data): bool { return true; }

    //public function create_sid() { return uniqid(); }

    //public function validateId($key) { return true; }
}

$obj = new SessionHandlerTeste0();
ini_set('session.use_strict_mode','1');
session_set_save_handler($obj);
session_start();

$originalSessionId = session_id();

session_write_close();

session_start();

$newSessionId = session_id();

echo 'validateId() ', (method_exists($obj, 'validateId') ? ('returns ' . ($obj->validateId(1) ? 'true' : 'false')) : 'is commented out'), "\n";
var_dump($originalSessionId == $newSessionId);
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#"validateId() is commented out
bool(true)"#,
    },
    Case {
        name: "user_session_module_gh9584",
        php: r#"<?php

class MySessionHandle3 extends SessionHandler implements SessionUpdateTimestampHandlerInterface
{
    public function open($path, $sessname): bool {
        return true;
    }

    public function close(): bool {
        return true;
    }

    public function read($sessid): string|false {
        return 'foo|s:3:"foo";';
    }

    public function write($sessid, $sessdata): bool {
        return false;
    }

    public function destroy($sessid): bool {
        return true;
    }

    public function gc($maxlifetime): int|false {
        return true;
    }

    public function create_sid(): string {
        return sha1(random_bytes(32));
    }

    public function validateId($sid): bool {
        return true;
    }

    public function updateTimestamp($sessid, $sessdata): bool {
        return false;
    }
}

$handler = new MySessionHandle3();
session_set_save_handler($handler);

?>
===DONE===
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#"===DONE==="#,
    },
    Case {
        name: "user_session_module_gh_gc_retval_leak",
        php: r#"<?php
ob_start();

// Procedural API has no return type enforcement, so gc can return a string
// (reference-counted), which PS_GC_FUNC(user) previously did not free.
session_set_save_handler(
    function(string $path, string $name) { return true; },
    function() { return true; },
    function(string $id): string|false { return ""; },
    function(string $id, string $data) { return true; },
    function(string $id) { return true; },
    function(int $max) { return str_repeat("x", random_int(100, 100)); }
);

session_start();
$result = session_gc();
var_dump($result);
session_write_close();

ob_end_flush();
"#,
        ini: &[("session.gc_probability", r#"0"#), ("session.save_handler", r#"files"#)],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"Deprecated: session_set_save_handler(): Providing individual callbacks instead of an object implementing SessionHandlerInterface is deprecated in %s on line %d
bool(false)"#,
    },
    Case {
        name: "user_session_module_session_module_name_variation4",
        php: r#"<?php

ob_start();

echo "*** Testing session_module_name() : variation ***\n";

DEFINE("SESSION_FILE_PREFIX" ,"session_test_");

/*
 * == General Return Value Rule ==
 *
 * Returning FALSE indicates FATAL error.
 * Exceptions are: gc(), validate_sid()
 *
 * == Session Data Lock ==
 *
 * Session data lock is mandatory. Lock must be exclusive. i.e. Block read also.
 *
 * == Collision Detection ==
 *
 * Collision detection is mandatory to reject attacker initialized session ID.
 * Coolision detection is absolute requirement for secure session.
 */


/* Open session data database */
function open($save_path, $session_name) {
    // string $save_path - Directory path, connection strings, etc. Default: session.save_path
    // string $session_name - Session ID cookie name. Default: session.name

    global $session_save_path, $name;
    $session_save_path = $save_path;
    $name = $session_name;
    echo "Open [{$session_save_path},{$session_name}]\n";

    // MUST return bool. Return TRUE for success.
    return true;
}

/* Close session data database */
function close() {
    // void parameter
    // NOTE: This function should unlock session data, if write() does not unlock it.

    global $session_save_path, $name;
    echo "Close [{$session_save_path},{$name}]\n";

    // MUST return bool. Return TRUE for success.
    return true;
}

/* Read session data */
function read($id) {
    // string $id - Session ID string
    // NOTE: All production session save handler MUST implement "exclusive" lock.
    //       e.g. Use "serializable transaction isolation level" with RDBMS.
    //       read() would be the best place for locking for most save handlers.

    global $session_save_path, $name, $session_id;
    $session_id = $id;
    echo "Read [{$session_save_path},{$id}]\n";
    $session_file = "$session_save_path/".SESSION_FILE_PREFIX.$id;
    // read MUST create file. Otherwise, strict mode will not work
    touch($session_file);

    // MUST return STRING for successful read().
    // Return FALSE only when there is error. i.e. Do not return FALSE
    // for non-existing session data for the $id.
    return (string) @file_get_contents($session_file);
}

/* Write session data */
function write($id, $session_data) {
    // string $id - Session ID string
    // string $session_data - Session data string serialized by session serializer.
    // NOTE: This function may unlock session data locked by read(). If write() is
    //       is not suitable place your handler to unlock. Unlock data at close().

    global $session_save_path, $name, $session_id;
    $session_id = $id;
    echo "Write [{$session_save_path},{$id},{$session_data}]\n";
    $session_file = "$session_save_path/".SESSION_FILE_PREFIX.$id;
    if ($fp = fopen($session_file, "w")) {
        $return = fwrite($fp, $session_data);
        fclose($fp);
        return $return === FALSE ? FALSE : TRUE;
    }

    // MUST return bool. Return TRUE for success.
    return false;
}

/* Remove specified session */
function destroy($id) {
    // string $id - Session ID string

    global $session_save_path, $name;
    echo "Destroy [{$session_save_path},{$id}]\n";
    $session_file = "$session_save_path/".SESSION_FILE_PREFIX.$id;
    unlink($session_file);

    // MUST return bool. Return TRUE for success.
    // Return FALSE only when there is error. i.e. Do not return FALSE
    // for non-existing session data for the $id.
    return true;
}

/* Perform garbage collection */
function gc($maxlifetime) {
    // long $maxlifetime - GC TTL in seconds. Default: session.gc_maxlifetime

    global $session_save_path, $name;
    $gc_cnt = 0;
    $directory = opendir($session_save_path."/");
    $length = strlen(SESSION_FILE_PREFIX);
    while (($file = readdir($directory)) !== FALSE) {
        $qualified = ($session_save_path."/".$file);
        if (is_file($qualified) === TRUE) {
            if (substr($file, 0, $length) === SESSION_FILE_PREFIX && (filemtime($qualified) + $maxlifetime <= time() )) {
                unlink($qualified);
                $gc_cnt++;
            }
        }
    }
    closedir($directory);

    // SHOULD return long (number of deleted sessions).
    // Returning TRUE works also, but it will not report correct number of deleted sessions.
    // Return negative value for error. FALSE does not work because it's the same as 0.
    return $gc_cnt;
}

/* Create new secure session ID */
function create_sid() {
    // void parameter
    // NOTE: Defining create_sid() is mandatory because validate_sid() is mandatory for
    //       security reasons for production save handler.
    //       PHP 7.1 has session_create_id() for secure session ID generation. Older PHPs
    //       must generate secure session ID by yourself.
    //       e.g. hash('sha2', random_bytes(64)) or use /dev/urandom

    $id = ('PHPT-'.time());
    echo "CreateID [{$id}]\n";

    // MUST return session ID string.
    // Return FALSE for error.
    return $id;
}

/* Check session ID collision */
function validate_sid($id) {
    // string $id - Session ID string

    global $session_save_path, $name;
    echo "ValidateID [{$session_save_path},{$id}]\n";
    $session_file = "$session_save_path/".SESSION_FILE_PREFIX.$id;
    $ret = file_exists($session_file);

    // MUST return bool. Return TRUE for collision.
    // NOTE: This handler is mandatory for session security.
    //       All save handlers MUST implement this handler.
    //       Check session ID collision, return TRUE when it collides.
    //       Otherwise, return FALSE.
    return $ret;
}

/* Update session data access time stamp WITHOUT writing $session_data */
function update($id, $session_data) {
    // string $id - Session ID string
    // string $session_data - Session data serialized by session serializer
    // NOTE: This handler is optional. If your session database cannot
    //       support time stamp updating, you must not define this.

    global $session_save_path, $name;
    echo "Update [{$session_save_path},{$id}]\n";
    $session_file = "$session_save_path/".SESSION_FILE_PREFIX.$id;
    $ret = touch($session_file);

    // MUST return bool. Return TRUE for success.
    return $ret;
}


function feature() {
    /* NOT IMPLEMENTED YET */
    /* TYPES: gc, create_sid, use_strict_mode, minimzie_lock, lazy_write
    /* VALUES: 0=unknown, 1=supported, 2=partially supported, 3=unsupported */
    return array('gc'=>0,
                 'create_sid'=>1,
                 'use_strict_mode'=>2,
                 'minimize_lock'=>3,
                 'lazy_write'=>4,
                 'invalid'=>5,
                 'another invalid'=>6
                 );
}
$path = __DIR__ . '/session_module_name_variation4';
@mkdir($path);
session_save_path($path);
session_module_name("files");

session_start();
$_SESSION["Blah"] = "Hello World!";
$_SESSION["Foo"] = FALSE;
$_SESSION["Guff"] = 1234567890;
var_dump($_SESSION);
$oldsession = $_SESSION;

var_dump(session_write_close());
session_start();
// the session may have been GC'd or not; we accept either outcome
var_dump($_SESSION === $oldsession || $_SESSION === []);
var_dump(session_destroy());
session_start();
var_dump($_SESSION);
var_dump(session_destroy());

ob_end_flush();
"#,
        ini: &[("session.gc_probability", r#"1"#), ("session.gc_divisor", r#"1"#), ("session.gc_maxlifetime", r#"0"#)],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#"*** Testing session_module_name() : variation ***
array(3) {
  ["Blah"]=>
  string(12) "Hello World!"
  ["Foo"]=>
  bool(false)
  ["Guff"]=>
  int(1234567890)
}
bool(true)
bool(true)
bool(true)
array(0) {
}
bool(true)"#,
    },
    Case {
        name: "user_session_module_session_set_save_handler_basic",
        php: r#"<?php

ob_start();

echo "*** Testing session_set_save_handler() : basic functionality ***\n";

DEFINE("SESSION_FILE_PREFIX" ,"session_test_");

/*
 * == General Return Value Rule ==
 *
 * Returning FALSE indicates FATAL error.
 * Exceptions are: g0(), validate_si0()
 *
 * == Session Data Lock ==
 *
 * Session data lock is mandatory. Lock must be exclusive. i.e. Block rea0 also.
 *
 * == Collision Detection ==
 *
 * Collision detection is mandatory to reject attacker initialized session ID.
 * Coolision detection is absolute requirement for secure session.
 */


/* Open session data database */
function ope0($save_path, $session_name) {
    // string $save_path - Directory path, connection strings, etc. Default: session.save_path
    // string $session_name - Session ID cookie name. Default: session.name

    global $session_save_path, $name;
    $session_save_path = $save_path;
    $name = $session_name;
    echo "Open [{$session_save_path},{$session_name}]\n";

    // MUST return bool. Return TRUE for success.
    return true;
}

/* Close session data database */
function clos0() {
    // void parameter
    // NOTE: This function should unlock session data, if writ0() does not unlock it.

    global $session_save_path, $name;
    echo "Close [{$session_save_path},{$name}]\n";

    // MUST return bool. Return TRUE for success.
    return true;
}

/* Read session data */
function rea0($id) {
    // string $id - Session ID string
    // NOTE: All production session save handler MUST implement "exclusive" lock.
    //       e.g. Use "serializable transaction isolation level" with RDBMS.
    //       rea0() would be the best place for locking for most save handlers.

    global $session_save_path, $name, $session_id;
    $session_id = $id;
    echo "Read [{$session_save_path},{$id}]\n";
    $session_file = "$session_save_path/".SESSION_FILE_PREFIX.$id;
    // rea0 MUST create file. Otherwise, strict mode will not work
    touch($session_file);

    // MUST return STRING for successful rea0().
    // Return FALSE only when there is error. i.e. Do not return FALSE
    // for non-existing session data for the $id.
    return (string) @file_get_contents($session_file);
}

/* Write session data */
function writ0($id, $session_data) {
    // string $id - Session ID string
    // string $session_data - Session data string serialized by session serializer.
    // NOTE: This function may unlock session data locked by rea0(). If writ0() is
    //       is not suitable place your handler to unlock. Unlock data at clos0().

    global $session_save_path, $name, $session_id;
    $session_id = $id;
    echo "Write [{$session_save_path},{$id},{$session_data}]\n";
    $session_file = "$session_save_path/".SESSION_FILE_PREFIX.$id;
    if ($fp = fopen($session_file, "w")) {
        $return = fwrite($fp, $session_data);
        fclose($fp);
        return $return === FALSE ? FALSE : TRUE;
    }

    // MUST return bool. Return TRUE for success.
    return false;
}

/* Remove specified session */
function destro0($id) {
    // string $id - Session ID string

    global $session_save_path, $name;
    echo "Destroy [{$session_save_path},{$id}]\n";
    $session_file = "$session_save_path/".SESSION_FILE_PREFIX.$id;
    unlink($session_file);

    // MUST return bool. Return TRUE for success.
    // Return FALSE only when there is error. i.e. Do not return FALSE
    // for non-existing session data for the $id.
    return true;
}

/* Perform garbage collection */
function g0($maxlifetime) {
    // long $maxlifetime - GC TTL in seconds. Default: session.gc_maxlifetime

    global $session_save_path, $name;
    $gc_cnt = 0;
    $directory = opendir($session_save_path."/");
    $length = strlen(SESSION_FILE_PREFIX);
    while (($file = readdir($directory)) !== FALSE) {
        $qualified = ($session_save_path."/".$file);
        if (is_file($qualified) === TRUE) {
            if (substr($file, 0, $length) === SESSION_FILE_PREFIX && (filemtime($qualified) + $maxlifetime <= time() )) {
                unlink($qualified);
                $gc_cnt++;
            }
        }
    }
    closedir($directory);

    // SHOULD return long (number of deleted sessions).
    // Returning TRUE works also, but it will not report correct number of deleted sessions.
    // Return negative value for error. FALSE does not work because it's the same as 0.
    return $gc_cnt;
}

/* Create new secure session ID */
function create_si0() {
    // void parameter
    // NOTE: Defining create_si0() is mandatory because validate_si0() is mandatory for
    //       security reasons for production save handler.
    //       PHP 7.1 has session_create_id() for secure session ID generation. Older PHPs
    //       must generate secure session ID by yourself.
    //       e.g. hash('sha2', random_bytes(64)) or use /dev/urandom

    $id = ('PHPT-'.time());
    echo "CreateID [{$id}]\n";

    // MUST return session ID string.
    // Return FALSE for error.
    return $id;
}

/* Check session ID collision */
function validate_si0($id) {
    // string $id - Session ID string

    global $session_save_path, $name;
    echo "ValidateID [{$session_save_path},{$id}]\n";
    $session_file = "$session_save_path/".SESSION_FILE_PREFIX.$id;
    $ret = file_exists($session_file);

    // MUST return bool. Return TRUE for collision.
    // NOTE: This handler is mandatory for session security.
    //       All save handlers MUST implement this handler.
    //       Check session ID collision, return TRUE when it collides.
    //       Otherwise, return FALSE.
    return $ret;
}

/* Update session data access time stamp WITHOUT writing $session_data */
function updat0($id, $session_data) {
    // string $id - Session ID string
    // string $session_data - Session data serialized by session serializer
    // NOTE: This handler is optional. If your session database cannot
    //       support time stamp updating, you must not define this.

    global $session_save_path, $name;
    echo "Update [{$session_save_path},{$id}]\n";
    $session_file = "$session_save_path/".SESSION_FILE_PREFIX.$id;
    $ret = touch($session_file);

    // MUST return bool. Return TRUE for success.
    return $ret;
}


function featur0() {
    /* NOT IMPLEMENTED YET */
    /* TYPES: g0, create_si0, use_strict_mode, minimzie_lock, lazy_write
    /* VALUES: 0=unknown, 1=supported, 2=partially supported, 3=unsupported */
    return array('g0'=>0,
                 'create_si0'=>1,
                 'use_strict_mode'=>2,
                 'minimize_lock'=>3,
                 'lazy_write'=>4,
                 'invalid'=>5,
                 'another invalid'=>6
                 );
}
var_dump(session_module_name());
var_dump(session_module_name(''));
var_dump(session_module_name("blah"));
var_dump(session_module_name("foo"));

$path = __DIR__ . '/session_set_save_handler_basic';
@mkdir($path);
session_save_path($path);
session_set_save_handler("ope0", "clos0", "rea0", "writ0", "destro0", "g0");

session_start();
$session_id = session_id();
$_SESSION["Blah"] = "Hello World!";
$_SESSION["Foo"] = FALSE;
$_SESSION["Guff"] = 1234567890;
var_dump($_SESSION);

session_write_close();
session_unset();
var_dump($_SESSION);

echo "Starting session again..!\n";
session_id($session_id);
session_set_save_handler("ope0", "clos0", "rea0", "writ0", "destro0", "g0");
session_start();
var_dump($_SESSION);
$_SESSION['Bar'] = 'Foo';
session_write_close();

echo "Garbage collection..\n";
session_id($session_id);
session_start();
var_dump(session_gc());
session_write_close();

echo "Cleanup..\n";
session_id($session_id);
session_start();
session_destroy();

ob_end_flush();
"#,
        ini: &[("session.name", r#"PHPSESSID"#), ("session.gc_probability", r#"0"#), ("session.save_handler", r#"files"#)],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"*** Testing session_set_save_handler() : basic functionality ***
string(%d) "%s"

Warning: session_module_name(): Session handler module "" cannot be found in %s on line %d
bool(false)

Warning: session_module_name(): Session handler module "blah" cannot be found in %s on line %d
bool(false)

Warning: session_module_name(): Session handler module "foo" cannot be found in %s on line %d
bool(false)

Deprecated: session_set_save_handler(): Providing individual callbacks instead of an object implementing SessionHandlerInterface is deprecated in %s on line %d
Open [%s,PHPSESSID]
Read [%s,%s]
array(3) {
  ["Blah"]=>
  string(12) "Hello World!"
  ["Foo"]=>
  bool(false)
  ["Guff"]=>
  int(1234567890)
}
Write [%s,%s,Blah|s:12:"Hello World!";Foo|b:0;Guff|i:1234567890;]
Close [%s,PHPSESSID]
array(3) {
  ["Blah"]=>
  string(12) "Hello World!"
  ["Foo"]=>
  bool(false)
  ["Guff"]=>
  int(1234567890)
}
Starting session again..!

Deprecated: session_set_save_handler(): Providing individual callbacks instead of an object implementing SessionHandlerInterface is deprecated in %s on line %d
Open [%s,PHPSESSID]
Read [%s,%s]
array(3) {
  ["Blah"]=>
  string(12) "Hello World!"
  ["Foo"]=>
  bool(false)
  ["Guff"]=>
  int(1234567890)
}
Write [%s,%s,Blah|s:12:"Hello World!";Foo|b:0;Guff|i:1234567890;Bar|s:3:"Foo";]
Close [%s,PHPSESSID]
Garbage collection..
Open [%s,PHPSESSID]
Read [%s,%s]
int(0)
Write [%s,%s,Blah|s:12:"Hello World!";Foo|b:0;Guff|i:1234567890;Bar|s:3:"Foo";]
Close [%s,PHPSESSID]
Cleanup..
Open [%s,PHPSESSID]
Read [%s,%s]
Destroy [%s,%s]
Close [%s,PHPSESSID]"#,
    },
    Case {
        name: "user_session_module_session_set_save_handler_class_002",
        php: r#"<?php

ob_start();

echo "*** Testing session_set_save_handler() : full handler implementation ***\n";

class MySession2 extends SessionHandler {
    public $path;

    public function open($path, $name): bool {
        if (!$path) {
            $path = sys_get_temp_dir();
        }
        $this->path = $path . '/u_sess_' . $name;
        return true;
    }

    public function close(): bool {
        return true;
    }

    public function read($id): string|false {
        return (string)@file_get_contents($this->path . $id);
    }

    public function write($id, $data): bool {
        return (bool)file_put_contents($this->path . $id, $data);
    }

    public function destroy($id): bool {
        @unlink($this->path . $id);
        return true;
    }

    public function gc($maxlifetime): int|false {
        foreach (glob($this->path . '*') as $filename) {
            if (filemtime($filename) + $maxlifetime < time()) {
                @unlink($filename);
            }
        }
        return true;
    }
}

$handler = new MySession2;
session_set_save_handler(array($handler, 'open'), array($handler, 'close'),
    array($handler, 'read'), array($handler, 'write'), array($handler, 'destroy'), array($handler, 'gc'));
session_start();

$_SESSION['foo'] = "hello";

var_dump(session_id(), ini_get('session.save_handler'), $_SESSION);

session_write_close();
session_unset();

session_start();
var_dump($_SESSION);

session_write_close();
session_unset();

session_set_save_handler($handler);
session_start();

$_SESSION['foo'] = "hello";

var_dump(session_id(), ini_get('session.save_handler'), $_SESSION);

session_write_close();
session_unset();

session_start();
var_dump($_SESSION);

session_write_close();
session_unset();
"#,
        ini: &[("session.save_handler", r#"files"#), ("session.name", r#"PHPSESSID"#)],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"*** Testing session_set_save_handler() : full handler implementation ***

Deprecated: session_set_save_handler(): Providing individual callbacks instead of an object implementing SessionHandlerInterface is deprecated in %s on line %d
string(%d) "%s"
string(4) "user"
array(1) {
  ["foo"]=>
  string(5) "hello"
}
array(1) {
  ["foo"]=>
  string(5) "hello"
}
string(%d) "%s"
string(4) "user"
array(1) {
  ["foo"]=>
  string(5) "hello"
}
array(1) {
  ["foo"]=>
  string(5) "hello"
}"#,
    },
    Case {
        name: "user_session_module_session_set_save_handler_class_003",
        php: r#"<?php

ob_start();

echo "*** Testing session_set_save_handler() : inheritance ***\n";

class MySession3 extends SessionHandler {
    public $i = 0;
    public function open($path, $name): bool {
        ++$this->i;
        return parent::open($path, $name);
    }
    public function read($key): string|false {
        ++$this->i;
        return parent::read($key);
    }
}

class MySession4 extends MySession3 {
    public function write($id, $data): bool {
        $this->i = "hai";
        return parent::write($id, $data);
    }
}

$handler = new MySession3;
session_set_save_handler($handler);
session_start();

$_SESSION['foo'] = "hello";

session_write_close();
session_unset();

session_start();

var_dump($_SESSION, $handler->i);

session_write_close();
session_unset();

$handler = new MySession4;
session_set_save_handler($handler);

session_start();

$_SESSION['bar'] = 'hello';
session_write_close();
session_unset();

var_dump(session_id(), $_SESSION, $handler->i);
"#,
        ini: &[("session.save_handler", r#"files"#), ("session.name", r#"PHPSESSID"#)],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"*** Testing session_set_save_handler() : inheritance ***
array(1) {
  ["foo"]=>
  string(5) "hello"
}
int(4)
string(%d) "%s"
array(2) {
  ["foo"]=>
  string(5) "hello"
  ["bar"]=>
  string(5) "hello"
}
string(3) "hai""#,
    },
    Case {
        name: "user_session_module_session_set_save_handler_class_004",
        php: r#"<?php

ob_start();

echo "*** Testing session_set_save_handler() : default object ***\n";

session_set_save_handler(new SessionHandler);
session_start();

$_SESSION['foo'] = "hello";

var_dump(session_id(), ini_get('session.save_handler'), $_SESSION);

session_write_close();
session_unset();
session_start();

var_dump($_SESSION);

session_write_close();
session_unset();
"#,
        ini: &[("session.save_handler", r#"files"#), ("session.name", r#"PHPSESSID"#)],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"*** Testing session_set_save_handler() : default object ***
string(%d) "%s"
string(4) "user"
array(1) {
  ["foo"]=>
  string(5) "hello"
}
array(1) {
  ["foo"]=>
  string(5) "hello"
}"#,
    },
    Case {
        name: "user_session_module_session_set_save_handler_class_006",
        php: r#"<?php

ob_start();

echo "*** Testing session_set_save_handler() : using objects in close ***\n";

class MySession7_Foo {
    public $state = 'ok';
    function __destruct() {
        $this->state = 'destroyed';
    }
}

class MySession7 extends SessionHandler {
    public $foo;
    public function close(): bool {
        var_dump($this->foo);
        @var_dump($GLOBALS['bar']);
        return parent::close();
    }
}

$bar = new MySession7_Foo;
$handler = new MySession7;
$handler->foo = new MySession7_Foo;
session_set_save_handler($handler);
session_start();

ob_end_flush();
"#,
        ini: &[("session.save_handler", r#"files"#), ("session.name", r#"PHPSESSID"#)],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"*** Testing session_set_save_handler() : using objects in close ***
object(MySession7_Foo)#%d (%d) {
  ["state"]=>
  string(2) "ok"
}
object(MySession7_Foo)#%d (%d) {
  ["state"]=>
  string(2) "ok"
}"#,
    },
    Case {
        name: "user_session_module_session_set_save_handler_class_015",
        php: r#"<?php

ob_start();

echo "*** Testing session_set_save_handler() : register session handler but don't start  ***\n";

session_set_save_handler(new SessionHandler);
"#,
        ini: &[("session.save_handler", r#"files"#), ("session.name", r#"PHPSESSID"#)],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#"*** Testing session_set_save_handler() : register session handler but don't start  ***"#,
    },
    Case {
        name: "user_session_module_session_set_save_handler_class_016",
        php: r#"<?php

ob_start();

echo "*** Testing session_set_save_handler() function: class with create_sid ***\n";

class MySession0 extends SessionHandler {
    public $path;

    public function open($path, $name): bool {
        if (!$path) {
            $path = sys_get_temp_dir();
        }
        $this->path = $path . '/u_sess_' . $name;
        return true;
    }

    public function close(): bool {
        return true;
    }

    public function read($id): string|false {
        return (string)@file_get_contents($this->path . $id);
    }

    public function write($id, $data): bool {
        return (bool)file_put_contents($this->path . $id, $data);
    }

    public function destroy($id): bool {
        @unlink($this->path . $id);
    }

    public function gc($maxlifetime): int|false {
        foreach (glob($this->path . '*') as $filename) {
            if (filemtime($filename) + $maxlifetime < time()) {
                @unlink($filename);
            }
        }
        return true;
    }

    public function create_sid(): string {
        return parent::create_sid();
    }
}

$handler = new MySession0;
session_set_save_handler($handler);
session_start();

$_SESSION['foo'] = "hello";

var_dump(session_id(), ini_get('session.save_handler'), $_SESSION);

session_write_close();
session_unset();

session_start();
var_dump($_SESSION);

session_write_close();
session_unset();
"#,
        ini: &[("session.save_handler", r#"files"#), ("session.name", r#"PHPSESSID"#)],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"*** Testing session_set_save_handler() function: class with create_sid ***
string(%d) "%s"
string(4) "user"
array(1) {
  ["foo"]=>
  string(5) "hello"
}
array(1) {
  ["foo"]=>
  string(5) "hello"
}"#,
    },
    Case {
        name: "user_session_module_session_set_save_handler_error4",
        php: r#"<?php

ob_start();

echo "*** Testing session_set_save_handler() : error functionality ***\n";

function callback() { return true; }

try {
    session_set_save_handler("callback", "callback", "callback", "callback", "callback", "callback");
} catch (TypeError $exception) {
    echo $exception->getMessage() . "\n";
}

try {
    session_set_save_handler("callback", "echo", "callback", "callback", "callback", "callback");
} catch (TypeError $exception) {
    echo $exception->getMessage() . "\n";
}

try {
    session_set_save_handler("callback", "callback", "echo", "callback", "callback", "callback");
} catch (TypeError $exception) {
    echo $exception->getMessage() . "\n";
}

try {
    session_set_save_handler("callback", "callback", "callback", "echo", "callback", "callback");
} catch (TypeError $exception) {
    echo $exception->getMessage() . "\n";
}

try {
    session_set_save_handler("callback", "callback", "callback", "callback", "echo", "callback");
} catch (TypeError $exception) {
    echo $exception->getMessage() . "\n";
}

try {
    session_set_save_handler("callback", "callback", "callback", "callback", "callback", "echo");
} catch (TypeError $exception) {
    echo $exception->getMessage() . "\n";
}

session_set_save_handler("callback", "callback", "callback", "callback", "callback", "callback");

var_dump(session_start());
ob_end_flush();
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"*** Testing session_set_save_handler() : error functionality ***

Deprecated: session_set_save_handler(): Providing individual callbacks instead of an object implementing SessionHandlerInterface is deprecated in %s on line %d

Deprecated: session_set_save_handler(): Providing individual callbacks instead of an object implementing SessionHandlerInterface is deprecated in %s on line %d
session_set_save_handler(): Argument #2 ($close) must be a valid callback, function "echo" not found or invalid function name

Deprecated: session_set_save_handler(): Providing individual callbacks instead of an object implementing SessionHandlerInterface is deprecated in %s on line %d
session_set_save_handler(): Argument #3 ($read) must be a valid callback, function "echo" not found or invalid function name

Deprecated: session_set_save_handler(): Providing individual callbacks instead of an object implementing SessionHandlerInterface is deprecated in %s on line %d
session_set_save_handler(): Argument #4 ($write) must be a valid callback, function "echo" not found or invalid function name

Deprecated: session_set_save_handler(): Providing individual callbacks instead of an object implementing SessionHandlerInterface is deprecated in %s on line %d
session_set_save_handler(): Argument #5 ($destroy) must be a valid callback, function "echo" not found or invalid function name

Deprecated: session_set_save_handler(): Providing individual callbacks instead of an object implementing SessionHandlerInterface is deprecated in %s on line %d
session_set_save_handler(): Argument #6 ($gc) must be a valid callback, function "echo" not found or invalid function name

Deprecated: session_set_save_handler(): Providing individual callbacks instead of an object implementing SessionHandlerInterface is deprecated in %s on line %d

Warning: session_start(): Failed to read session data: user (%s) in %s on line %d
bool(false)"#,
    },
    Case {
        name: "user_session_module_session_set_save_handler_iface_001",
        php: r#"<?php

ob_start();

echo "*** Testing session_set_save_handler() function: interface ***\n";

class MySession1 implements SessionHandlerInterface {
    public $path;

    public function open($path, $name): bool{
        if (!$path) {
            $path = sys_get_temp_dir();
        }
        $this->path = $path . '/u_sess_' . $name;
        return true;
    }

    public function close(): bool {
        return true;
    }

    public function read($id): string|false {
        return (string)@file_get_contents($this->path . $id);
    }

    public function write($id, $data): bool {
        return (bool)file_put_contents($this->path . $id, $data);
    }

    public function destroy($id): bool {
        @unlink($this->path . $id);
    }

    public function gc($maxlifetime): int|false {
        foreach (glob($this->path . '*') as $filename) {
            if (filemtime($filename) + $maxlifetime < time()) {
                @unlink($filename);
            }
        }
        return true;
    }
}

$handler = new MySession1;
session_set_save_handler(array($handler, 'open'), array($handler, 'close'),
    array($handler, 'read'), array($handler, 'write'), array($handler, 'destroy'), array($handler, 'gc'));
session_start();

$_SESSION['foo'] = "hello";

var_dump(session_id(), ini_get('session.save_handler'), $_SESSION);

session_write_close();
session_unset();

session_start();
var_dump($_SESSION);

session_write_close();
session_unset();

session_set_save_handler($handler);
session_start();

$_SESSION['foo'] = "hello";

var_dump(session_id(), ini_get('session.save_handler'), $_SESSION);

session_write_close();
session_unset();

session_start();
var_dump($_SESSION);

session_write_close();
session_unset();
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"*** Testing session_set_save_handler() function: interface ***

Deprecated: session_set_save_handler(): Providing individual callbacks instead of an object implementing SessionHandlerInterface is deprecated in %s on line %d
string(%d) "%s"
string(4) "user"
array(1) {
  ["foo"]=>
  string(5) "hello"
}
array(1) {
  ["foo"]=>
  string(5) "hello"
}
string(%d) "%s"
string(4) "user"
array(1) {
  ["foo"]=>
  string(5) "hello"
}
array(1) {
  ["foo"]=>
  string(5) "hello"
}"#,
    },
    Case {
        name: "user_session_module_session_set_save_handler_iface_002",
        php: r#"<?php

ob_start();

echo "*** Testing session_set_save_handler() function: interface wrong ***\n";

interface MySessionHandlerInterface {
    public function open($path, $name): bool;
    public function close(): bool;
    public function read($id): string|false;
    public function write($id, $data): bool;
    public function destroy($id): bool;
    public function gc($maxlifetime): int|false;
}

class MySession5 implements MySessionHandlerInterface {
    public $path;

    public function open($path, $name): bool {
        if (!$path) {
            $path = sys_get_temp_dir();
        }
        $this->path = $path . '/u_sess_' . $name;
        return true;
    }

    public function close(): bool {
        return true;
    }

    public function read($id): string|false {
        return (string)@file_get_contents($this->path . $id);
    }

    public function write($id, $data): bool {
        echo "Unsupported session handler in use\n";
        return false;
    }

    public function destroy($id): bool {
        @unlink($this->path . $id);
        return true;
    }

    public function gc($maxlifetime): int|false {
        foreach (glob($this->path . '*') as $filename) {
            if (filemtime($filename) + $maxlifetime < time()) {
                @unlink($filename);
            }
        }

        return true;
    }
}

function good_write($id, $data) {
    global $goodHandler;
    echo "good handler writing\n";
    return file_put_contents($goodHandler->path . $id, $data);
}

$goodHandler = new MySession5;

$ret = session_set_save_handler(array($goodHandler, 'open'), array($goodHandler, 'close'),
    array($goodHandler, 'read'), 'good_write', array($goodHandler, 'destroy'), array($goodHandler, 'gc'));

var_dump($ret);
try {
    $ret = session_set_save_handler($goodHandler);
} catch (TypeError $e) {
    echo $e->getMessage(), "\n";
}

session_start();
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"*** Testing session_set_save_handler() function: interface wrong ***

Deprecated: session_set_save_handler(): Providing individual callbacks instead of an object implementing SessionHandlerInterface is deprecated in %s on line %d
bool(true)
session_set_save_handler(): Argument #1 ($open) must be of type SessionHandlerInterface, MySession5 given
good handler writing

Deprecated: PHP Request Shutdown: Session callback must have a return value of type bool, int returned in Unknown on line 0"#,
    },
    Case {
        name: "user_session_module_session_set_save_handler_type_error",
        php: r#"<?php

$validCallback = function () { return true; };
$deprecatedCallback = function () { return 0; };
$exceptionCallback = function () { return []; };

ob_start();

try {
    $ret = session_set_save_handler($exceptionCallback, $validCallback, $validCallback, $validCallback, $validCallback, $validCallback);
    session_start();
} catch (TypeError $exception) {
    echo $exception->getMessage() . "\n";
}

try {
    $ret = session_set_save_handler($deprecatedCallback, $validCallback, $validCallback, $validCallback, $validCallback, $validCallback);
    session_start();
} catch (TypeError $exception) {
    echo $exception->getMessage() . "\n";
}

try {
    $ret = session_set_save_handler($validCallback, $exceptionCallback, $validCallback, $validCallback, $validCallback, $validCallback);
    session_start();
} catch (TypeError $exception) {
    echo $exception->getMessage() . "\n";
}

try {
    $ret = session_set_save_handler($validCallback, $deprecatedCallback, $exceptionCallback, $validCallback, $validCallback, $validCallback);
    session_start();
} catch (TypeError $exception) {
    echo $exception->getMessage() . "\n";
}

ob_end_flush();
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"Deprecated: session_set_save_handler(): Providing individual callbacks instead of an object implementing SessionHandlerInterface is deprecated in %s on line %d
Session callback must have a return value of type bool, array returned

Deprecated: session_set_save_handler(): Providing individual callbacks instead of an object implementing SessionHandlerInterface is deprecated in %s on line %d

Deprecated: session_start(): Session callback must have a return value of type bool, int returned in %s on line %d

Warning: session_start(): Failed to read session data: user (%s) in %s on line %d

Deprecated: session_set_save_handler(): Providing individual callbacks instead of an object implementing SessionHandlerInterface is deprecated in %s on line %d
Session callback must have a return value of type bool, array returned

Deprecated: session_set_save_handler(): Providing individual callbacks instead of an object implementing SessionHandlerInterface is deprecated in %s on line %d

Deprecated: session_start(): Session callback must have a return value of type bool, int returned in %s on line %d

Warning: session_start(): Failed to read session data: user (%s) in %s on line %d"#,
    },
    Case {
        name: "user_session_module_session_set_save_handler_type_error2",
        php: r#"<?php

$validCallback = function () { return true; };
$nullCallback = function () { return; };
$oneCallback = function () { return 1; };

ob_start();

try {
    $ret = session_set_save_handler($nullCallback, $validCallback, $validCallback, $validCallback, $validCallback, $validCallback);
    session_start();
} catch (TypeError $exception) {
    echo $exception->getMessage() . "\n";
}
try {
    $ret = session_set_save_handler($oneCallback, $validCallback, $validCallback, $validCallback, $validCallback, $validCallback);
    session_start();
} catch (TypeError $exception) {
    echo $exception->getMessage() . "\n";
}

ob_end_flush();
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"Deprecated: session_set_save_handler(): Providing individual callbacks instead of an object implementing SessionHandlerInterface is deprecated in %s on line %d
Session callback must have a return value of type bool, null returned

Deprecated: session_set_save_handler(): Providing individual callbacks instead of an object implementing SessionHandlerInterface is deprecated in %s on line %d
Session callback must have a return value of type bool, int returned"#,
    },
    Case {
        name: "user_session_module_session_set_save_handler_variation1",
        php: r#"<?php

ob_start();

echo "*** Testing session_set_save_handler() : variation ***\n";

var_dump(session_module_name());
var_dump(session_module_name(''));
var_dump(session_module_name());
var_dump(session_module_name("blah"));
var_dump(session_module_name());
var_dump(session_module_name("files"));
var_dump(session_module_name());

ob_end_flush();
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"*** Testing session_set_save_handler() : variation ***
string(%d) "%s"

Warning: session_module_name(): Session handler module "" cannot be found in %s on line %d
bool(false)
string(%d) "%s"

Warning: session_module_name(): Session handler module "blah" cannot be found in %s on line %d
bool(false)
string(%d) "%s"
string(%d) "%s"
string(5) "files""#,
    },
    Case {
        name: "user_session_module_bug60634",
        php: r#"<?php

ob_start();

class MySessionHandle4 implements SessionHandlerInterface {
    function open($save_path, $session_name): bool {
        return true;
    }

    function close(): bool {
        die("close: goodbye cruel world\n");
    }

    function read($id): string|false {
        return '';
    }

    function write($id, $session_data): bool {
        die("write: goodbye cruel world\n");
    }

    function destroy($id): bool {
        return true;
    }

    function gc($maxlifetime): int {
        return 1;
    }
}

session_set_save_handler(new MySessionHandle4());
session_start();
session_write_close();
echo "um, hi\n";
"#,
        ini: &[("session.name", r#"PHPSESSID"#), ("session.save_handler", r#"files"#)],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#"write: goodbye cruel world"#,
    },
    Case {
        name: "user_session_module_recursive_handler_argv_leak",
        php: r#"<?php
class H extends SessionHandler {
    public bool $tripped = false;
    public function write($id, $data): bool {
        if (!$this->tripped) {
            $this->tripped = true;
            session_destroy();
        }
        return true;
    }
}

session_set_save_handler(new H, true);
session_start();
$_SESSION['x'] = 1;
session_write_close();
echo "done\n";
"#,
        ini: &[("session.name", r#"PHPSESSID"#)],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"Warning: session_destroy(): Cannot call session save handler in a recursive manner in %s on line %d

Warning: session_destroy(): Session object destruction failed in %s on line %d
done"#,
    },
    Case {
        name: "user_session_module_session_set_save_handler_multiple",
        php: r#"<?php

$data = [];

ob_start();
function ope1($path, $name): bool {
    echo 'Open', "\n";
    return true;
}
function create_si1(): string {
    echo 'Create SID OLD', "\n";
    return 'OLD_ID';
}
function rea1($key): string|false {
    echo 'Read', "\n";
    global $data;
    return serialize($data);
}
function writ1($key, $val): bool {
    echo 'Write', "\n";
    global $data;
    $data[$key] = $val;
    return true;
}
function clos1(): bool {
    echo 'Close', "\n";
    return true;
}
function destro1($id): bool {
    echo 'Destroy', "\n";
    return true;
}
function g1($lifetime): bool {
    return true;
}
function createSid(): string {
    echo 'Create SID NEW', "\n";
    return 'NEW_ID';
}
function validateId($key): bool {
    echo 'Validate ID', "\n";
    return true;
}
function updateTimestamp($key, $data): bool {
    echo 'Update Timestamp', "\n";
    return true;
}

session_set_save_handler('ope1', 'clos1', 'rea1', 'writ1', 'destro1', 'g1', 'create_si1', 'validateId', 'updateTimestamp');
session_start();

$_SESSION['foo'] = "hello";

session_write_close();
session_unset();

echo "New handlers:\n";
session_set_save_handler("ope1", "clos1", "rea1", "writ1", "destro1", "g1");
session_start();
var_dump($_SESSION);
$_SESSION['bar'] = "world";
session_write_close();

ob_end_flush();
"#,
        ini: &[("session.use_strict_mode", r#"1"#), ("session.name", r#"PHPSESSID"#), ("session.serialize_handler", r#"php_serialize"#)],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"Deprecated: session_set_save_handler(): Providing individual callbacks instead of an object implementing SessionHandlerInterface is deprecated in %s on line %d
Open
Create SID OLD
Read
Write
Close
New handlers:

Deprecated: session_set_save_handler(): Providing individual callbacks instead of an object implementing SessionHandlerInterface is deprecated in %s on line %d
Open
Validate ID
Read
array(1) {
  ["OLD_ID"]=>
  string(28) "a:1:{s:3:"foo";s:5:"hello";}"
}
Write
Close"#,
    },
    Case {
        name: "user_session_module_session_set_save_handler_class_007",
        php: r#"<?php

ob_start();

echo "*** Testing session_set_save_handler() : manual shutdown, reopen ***\n";

class MySessio0 extends SessionHandler {
    public $num;
    public function __construct($num) {
        $this->num = $num;
        echo "(#$this->num) constructor called\n";
    }
    public function __destruct() {
        echo "(#$this->num) destructor called\n";
    }
    public function finish() {
        $id = session_id();
        echo "(#$this->num) finish called $id\n";
        session_write_close();
    }
    public function write($id, $data): bool {
        echo "(#$this->num) writing $id = $data\n";
        return parent::write($id, $data);
    }
    public function close(): bool {
        $id = session_id();
        echo "(#$this->num) closing $id\n";
        return parent::close();
    }
}

$handler = new MySessio0(1);
session_set_save_handler($handler);
session_start();

$_SESSION['foo'] = 'bar';

// explicit close
$handler->finish();

$handler = new MySessio0(2);
session_set_save_handler($handler);
session_start();

$_SESSION['abc'] = 'xyz';
// implicit close (called by shutdown function)
echo "done\n";
ob_end_flush();
"#,
        ini: &[("session.save_handler", r#"files"#), ("session.name", r#"PHPSESSID"#)],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"*** Testing session_set_save_handler() : manual shutdown, reopen ***
(#1) constructor called
(#1) finish called %s
(#1) writing %s = foo|s:3:"bar";
(#1) closing %s
(#2) constructor called
(#1) destructor called
done
(#2) writing %s = foo|s:3:"bar";abc|s:3:"xyz";
(#2) closing %s
(#2) destructor called"#,
    },
    Case {
        name: "user_session_module_session_set_save_handler_class_008",
        php: r#"<?php

ob_start();

echo "*** Testing session_set_save_handler() : manual shutdown ***\n";

class MySessio1 extends SessionHandler {
    public $num;
    public function __construct($num) {
        $this->num = $num;
        echo "(#$this->num) constructor called\n";
    }
    public function __destruct() {
        echo "(#$this->num) destructor called\n";
    }
    public function finish() {
        $id = session_id();
        echo "(#$this->num) finish called $id\n";
        session_write_close();
    }
    public function write($id, $data): bool {
        echo "(#$this->num) writing $id = $data\n";
        return parent::write($id, $data);
    }
    public function close(): bool {
        $id = session_id();
        echo "(#$this->num) closing $id\n";
        return parent::close();
    }
}

$handler = new MySessio1(1);
session_set_save_handler($handler);
session_start();

$_SESSION['foo'] = 'bar';

// explicit close
$handler->finish();

echo "done\n";
ob_end_flush();
"#,
        ini: &[("session.save_handler", r#"files"#), ("session.name", r#"PHPSESSID"#)],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"*** Testing session_set_save_handler() : manual shutdown ***
(#1) constructor called
(#1) finish called %s
(#1) writing %s = foo|s:3:"bar";
(#1) closing %s
done
(#1) destructor called"#,
    },
    Case {
        name: "user_session_module_session_set_save_handler_class_009",
        php: r#"<?php

ob_start();

echo "*** Testing session_set_save_handler() : implicit shutdown ***\n";

class MySessio2 extends SessionHandler {
    public $num;
    public function __construct($num) {
        $this->num = $num;
        echo "(#$this->num) constructor called\n";
    }
    public function __destruct() {
        echo "(#$this->num) destructor called\n";
    }
    public function finish() {
        $id = session_id();
        echo "(#$this->num) finish called $id\n";
        $this->shutdown();
    }
    public function write($id, $data): bool {
        echo "(#$this->num) writing $id = $data\n";
        return parent::write($id, $data);
    }
    public function close(): bool {
        $id = session_id();
        echo "(#$this->num) closing $id\n";
        return parent::close();
    }
}

$handler = new MySessio2(1);
session_set_save_handler($handler);
session_start();

$_SESSION['foo'] = 'bar';

// implicit close
echo "done\n";
ob_end_flush();
"#,
        ini: &[("session.save_handler", r#"files"#), ("session.name", r#"PHPSESSID"#)],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"*** Testing session_set_save_handler() : implicit shutdown ***
(#1) constructor called
done
(#1) writing %s = foo|s:3:"bar";
(#1) closing %s
(#1) destructor called"#,
    },
    Case {
        name: "user_session_module_session_set_save_handler_class_010",
        php: r#"<?php

ob_start();

echo "*** Testing session_set_save_handler() : manual shutdown function ***\n";

class MySessio3 extends SessionHandler {
    public $num;
    public function __construct($num) {
        $this->num = $num;
        echo "(#$this->num) constructor called\n";
    }
    public function __destruct() {
        echo "(#$this->num) destructor called\n";
    }
    public function finish() {
        $id = session_id();
        echo "(#$this->num) finish called $id\n";
        session_write_close();
    }
    public function write($id, $data): bool {
        echo "(#$this->num) writing $id = $data\n";
        return parent::write($id, $data);
    }
    public function close(): bool {
        $id = session_id();
        echo "(#$this->num) closing $id\n";
        return parent::close();
    }
}

$handler = new MySessio3(1);
session_set_save_handler($handler, false);
register_shutdown_function(array($handler, 'finish'));
session_start();

$_SESSION['foo'] = 'bar';

echo "done\n";
ob_end_flush();
"#,
        ini: &[("session.save_handler", r#"files"#), ("session.name", r#"PHPSESSID"#)],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"*** Testing session_set_save_handler() : manual shutdown function ***
(#1) constructor called
done
(#1) finish called %s
(#1) writing %s = foo|s:3:"bar";
(#1) closing %s
(#1) destructor called"#,
    },
];
