//! Purpose:
//! php-src's tests of starting, reading, unsetting, committing and destroying a session.
//!
//! Called from:
//! - `super::run`, which compiles every case of one list into one program.
//!
//! Key details:
//! - Derived from php-src 8.5.10 `ext/session/tests` (PHP License 3.01) and kept inline; `name` is
//!   the php-src test. Classes and functions two cases both declare carry another last character.

use super::Case;

/// The cases, in the order the server answers them.
pub(super) const LIFECYCLE: &[Case] = &[
    Case {
        name: "bug61470",
        php: r#"<?php
ob_start();
ini_set('session.save_path', __DIR__);
$path = ini_get('session.save_path') . '/sess_';
session_start();
// starts session & creates and locks file
$file1 = $path . session_id();
var_dump(is_file($file1));

session_regenerate_id();
// starts new session, but file is not create!
$file2 = $path . session_id();
var_dump(is_file($file2));

// cleanup
@unlink($file1);
@unlink($file2);
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#"bool(true)
bool(true)"#,
    },
    Case {
        name: "bug65475",
        php: r#"<?php
ob_start();

echo "Testing file module".PHP_EOL;
session_start();
$_SESSION['foo'] = 1234;
$_SESSION['cnt'] = 1;
$session_id = session_id();
session_write_close();

session_start();
var_dump($session_id === session_id());
$_SESSION['cnt']++;
session_write_close();

session_start();
var_dump($session_id === session_id());
var_dump($_SESSION['cnt']); // Should be int(2)
session_write_close();
"#,
        ini: &[("session.save_handler", r#"files"#), ("session.name", r#"PHPSESSID"#)],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#"Testing file module
bool(true)
bool(true)
int(2)"#,
    },
    Case {
        name: "bug67694",
        php: r#"<?php
ob_start();
$data = date('r');

session_start();
$id = session_id();
$_SESSION['init'] = $data;

session_write_close();

session_id($id);
session_start();

session_regenerate_id(false);

$newid = session_id();
var_dump($newid != $id);

session_write_close();

unset($_SESSION);

session_id($newid);
session_start();

var_dump(isset($_SESSION['init']) && $data == $_SESSION['init']);
"#,
        ini: &[("session.save_handler", r#"files"#), ("session.name", r#"PHPSESSID"#), ("session.use_cookies", r#"0"#)],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#"bool(true)
bool(true)"#,
    },
    Case {
        name: "bug68063",
        php: r#"<?php
// Empty session ID may happen by browser bugs

// Could also be set with a cookie like "PHPSESSID=; path=/"
session_id('');

// Start the session with empty string should result in new session ID
var_dump(session_start());

// Returns newly created session ID
var_dump(session_id());
"#,
        ini: &[("session.use_strict_mode", r#"0"#), ("session.sid_length", r#"40"#), ("session.sid_bits_per_character", r#"4"#)],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"bool(true)
string(40) "%s""#,
    },
    Case {
        name: "bug71972",
        php: r#"<?php
ob_start();
session_start();

$_SESSION['boogie'] = 1;

$_SESSION['obj1'] = new stdClass();
function cyclic_ref($num) {
    $_SESSION['obj'.$num] = new stdClass();
    $_SESSION['obj'.$num]->test = new stdClass();//NOTE: No bug if try commenting out this too.
    $_SESSION['obj'.$num]->obj1 = $_SESSION['obj1'];
}

for ( $x=2; $x < 20; $x++) {
    cyclic_ref($x);
}

var_dump(session_decode(session_encode()) == $_SESSION);
"#,
        ini: &[("session.save_handler", r#"files"#)],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#"bool(true)"#,
    },
    Case {
        name: "bug71974",
        php: r#"<?php
ob_start();
session_start()
?>
<a href="some.php">abc</a>
"#,
        ini: &[("session.save_handler", r#"files"#), ("session.use_cookies", r#"1"#), ("session.use_only_cookies", r#"0"#), ("session.use_trans_sid", r#"1"#), ("session.use_strict_mode", r#"0"#)],
        cookie: r#"PHPSESSID=1234567890123456789012345678901234567890"#,
        query: "",
        post: "",
        exact: true,
        expect: r#"<a href="some.php">abc</a>"#,
    },
    Case {
        name: "bug72940",
        php: r#"<?php
ob_start();

ini_set('session.use_strict_mode', 0);
ini_set('session.use_cookies', 1);
ini_set('session.use_only_cookies', 0);
session_start();
var_dump(session_id(), SID);
session_destroy();

ini_set('session.use_strict_mode', 0);
ini_set('session.use_cookies', 0);
ini_set('session.use_only_cookies', 0);
session_start();
var_dump(session_id(), SID);
session_destroy();
"#,
        ini: &[("session.name", r#"PHPSESSID"#), ("session.save_handler", r#"files"#)],
        cookie: r#"PHPSESSID=bug72940test"#,
        query: r#"PHPSESSID=bug72940get"#,
        post: "",
        exact: false,
        expect: r#"Deprecated: ini_set(): Disabling session.use_only_cookies INI setting is deprecated in %s on line 6

Deprecated: Constant SID is deprecated since 8.4, as GET/POST sessions were deprecated in %s on line %d
string(12) "bug72940test"
string(0) ""

Deprecated: ini_set(): Disabling session.use_only_cookies INI setting is deprecated in %s on line 13

Deprecated: Constant SID is deprecated since 8.4, as GET/POST sessions were deprecated in %s on line %d
string(11) "bug72940get"
string(21) "PHPSESSID=bug72940get""#,
    },
    Case {
        name: "bug73273",
        php: r#"<?php
session_start();
$_SESSION['test'] = true;
$var = $_SESSION;
session_unset();
var_dump($var);
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#"array(1) {
  ["test"]=>
  bool(true)
}"#,
    },
    Case {
        name: "bug79221",
        php: r#"<?php

session_start();
var_dump($_SESSION);
session_destroy();
"#,
        ini: &[("session.name", r#"PHPSESSID"#), ("session.serialize_handler", r#"php"#), ("session.use_strict_mode", r#"0"#), ("session.use_cookies", r#"1"#), ("session.use_only_cookies", r#"0"#)],
        cookie: r#"PHPSESSID=session-upload"#,
        query: "",
        post: "",
        exact: true,
        expect: r#"array(0) {
}"#,
    },
    Case {
        name: "gh18634_2",
        php: r#"<?php
session_start();
$_SESSION['foo|bar'] = 'value';
session_write_close();
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"Warning: session_write_close(): Failed to write session data. Data contains invalid key "foo|bar" in %s on line %d"#,
    },
    Case {
        name: "session_abort_basic",
        php: r#"<?php

ob_start();

echo "*** Testing session_abort() : basic functionality ***\n";

session_start();
$session_id = session_id();
$_SESSION['foo'] = 123;
session_commit();

session_id($session_id);
session_start();
$_SESSION['bar'] = 456;
var_dump($_SESSION);
session_abort();

session_id($session_id);
session_start();
var_dump($_SESSION); // Should only have 'foo'

echo "Done".PHP_EOL;
"#,
        ini: &[("session.name", r#"PHPSESSID"#), ("session.save_handler", r#"files"#)],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#"*** Testing session_abort() : basic functionality ***
array(2) {
  ["foo"]=>
  int(123)
  ["bar"]=>
  int(456)
}
array(1) {
  ["foo"]=>
  int(123)
}
Done"#,
    },
    Case {
        name: "session_basic1",
        php: r#"<?php

ob_start();

echo "*** Testing basic session functionality : variation1 ***\n";

$session_id = 'session-basic1';
session_id($session_id);
$path = __DIR__;
var_dump(session_save_path($path));

echo "*** Without lazy_write ***\n";
var_dump(session_id($session_id));
$config = ['lazy_write'=>FALSE];
var_dump(session_start($config));
var_dump($config);
var_dump(session_write_close());
var_dump(session_id());

echo "*** With lazy_write ***\n";
var_dump(session_id($session_id));
var_dump(session_start(['lazy_write'=>TRUE]));
var_dump(session_commit());
var_dump(session_id());

echo "*** Cleanup ***\n";
var_dump(session_id($session_id));
var_dump(session_start());
var_dump(session_destroy());

ob_end_flush();
"#,
        ini: &[("session.use_strict_mode", r#"0"#), ("session.save_handler", r#"files"#), ("session.gc_probability", r#"1"#), ("session.gc_divisor", r#"1000"#), ("session.gc_maxlifetime", r#"300"#), ("session.name", r#"PHPSESSID"#)],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#"*** Testing basic session functionality : variation1 ***
string(0) ""
*** Without lazy_write ***
string(14) "session-basic1"
bool(true)
array(1) {
  ["lazy_write"]=>
  bool(false)
}
bool(true)
string(14) "session-basic1"
*** With lazy_write ***
string(14) "session-basic1"
bool(true)
bool(true)
string(14) "session-basic1"
*** Cleanup ***
string(14) "session-basic1"
bool(true)
bool(true)"#,
    },
    Case {
        name: "session_basic2",
        php: r#"<?php

ob_start();

echo "*** Testing basic session functionality : variation2 ***\n";

$session_id = 'session-basic2';
session_id($session_id);
$path = __DIR__;
var_dump(session_save_path($path));

echo "*** Without lazy_write ***\n";
var_dump(session_id($session_id));
var_dump(session_start(['lazy_write'=>FALSE]));
$session_id_new1 = session_id();
var_dump($session_id_new1 !== $session_id);
var_dump(session_write_close());
var_dump(session_id());

echo "*** With lazy_write ***\n";
var_dump(session_id($session_id));
var_dump(session_start(['lazy_write'=>TRUE]));
$session_id_new2 = session_id();
var_dump($session_id_new1 !== $session_id_new2);
var_dump(session_commit());
var_dump(session_id());

echo "*** Cleanup ***\n";
ini_set('session.use_strict_mode',0);
var_dump(session_id($session_id_new1));
var_dump(session_start());
var_dump(session_destroy());
var_dump(session_id($session_id_new2));
var_dump(session_start());
var_dump(session_destroy());

ob_end_flush();
"#,
        ini: &[("session.use_strict_mode", r#"1"#), ("session.save_handler", r#"files"#), ("session.gc_probability", r#"1"#), ("session.gc_divisor", r#"1000"#), ("session.gc_maxlifetime", r#"300"#), ("session.sid_length", r#"32"#), ("session.name", r#"PHPSESSID"#)],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"*** Testing basic session functionality : variation2 ***
string(0) ""
*** Without lazy_write ***
string(14) "session-basic2"
bool(true)
bool(true)
bool(true)
string(32) "%s"
*** With lazy_write ***
string(32) "%s"
bool(true)
bool(true)
bool(true)
string(32) "%s"
*** Cleanup ***
string(32) "%s"
bool(true)
bool(true)
string(0) ""
bool(true)
bool(true)"#,
    },
    Case {
        name: "session_commit_basic",
        php: r#"<?php

ob_start();

echo "*** Testing session_commit() : basic functionality ***\n";

var_dump(session_start());
var_dump($_SESSION);
var_dump(session_commit());
var_dump($_SESSION);
var_dump(session_start());
var_dump($_SESSION);
var_dump(session_destroy());
var_dump($_SESSION);

echo "Done";
ob_end_flush();
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#"*** Testing session_commit() : basic functionality ***
bool(true)
array(0) {
}
bool(true)
array(0) {
}
bool(true)
array(0) {
}
bool(true)
array(0) {
}
Done"#,
    },
    Case {
        name: "session_commit_variation1",
        php: r#"<?php

ob_start();

echo "*** Testing session_commit() : variation ***\n";

var_dump(session_start());
var_dump(session_commit());
var_dump(session_commit());
var_dump(session_commit());
var_dump(session_commit());
var_dump(session_commit());
var_dump(session_start());
var_dump(session_destroy());

echo "Done";
ob_end_flush();
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#"*** Testing session_commit() : variation ***
bool(true)
bool(true)
bool(false)
bool(false)
bool(false)
bool(false)
bool(true)
bool(true)
Done"#,
    },
    Case {
        name: "session_commit_variation2",
        php: r#"<?php

ob_start();

echo "*** Testing session_commit() : variation ***\n";

var_dump(session_start());
var_dump($_SESSION);
var_dump(session_commit());
var_dump($_SESSION);
var_dump(session_start());
var_dump($_SESSION);
var_dump(session_commit());
var_dump($_SESSION);
var_dump(session_start());
var_dump($_SESSION);
var_dump(session_commit());
var_dump($_SESSION);
var_dump(session_start());
var_dump(session_destroy());

echo "Done";
ob_end_flush();
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#"*** Testing session_commit() : variation ***
bool(true)
array(0) {
}
bool(true)
array(0) {
}
bool(true)
array(0) {
}
bool(true)
array(0) {
}
bool(true)
array(0) {
}
bool(true)
array(0) {
}
bool(true)
bool(true)
Done"#,
    },
    Case {
        name: "session_commit_variation4",
        php: r#"<?php

ob_start();

echo "*** Testing session_commit() : variation ***\n";

var_dump(ini_get('session.use_strict_mode'));
var_dump(session_id("session-commit-variation4"));
var_dump(session_start());
var_dump(session_id());
var_dump(session_commit());
var_dump(session_id());
var_dump(session_start());
var_dump(ini_get('session.use_strict_mode'));
var_dump(session_id());
var_dump(session_commit());
var_dump(session_id());
var_dump(session_start());
var_dump(session_id());
var_dump(session_commit());
var_dump(session_id());
var_dump(session_start());
var_dump(session_destroy());
var_dump(ini_get('session.use_strict_mode'));

echo "Done";
ob_end_flush();
"#,
        ini: &[("session.use_strict_mode", r#"0"#)],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#"*** Testing session_commit() : variation ***
string(1) "0"
string(0) ""
bool(true)
string(25) "session-commit-variation4"
bool(true)
string(25) "session-commit-variation4"
bool(true)
string(1) "0"
string(25) "session-commit-variation4"
bool(true)
string(25) "session-commit-variation4"
bool(true)
string(25) "session-commit-variation4"
bool(true)
string(25) "session-commit-variation4"
bool(true)
bool(true)
string(1) "0"
Done"#,
    },
    Case {
        name: "session_commit_variation5",
        php: r#"<?php

ob_start();

echo "*** Testing session_commit() : variation ***\n";

$id = md5(uniqid());
var_dump(session_id($id));
var_dump(session_start());
var_dump(session_id());
var_dump($id === session_id());
var_dump(session_commit());
var_dump($id === session_id());
var_dump(session_id());
var_dump(session_start());
var_dump($id === session_id());
var_dump(session_id());
var_dump(session_commit());
var_dump($id === session_id());
var_dump(session_id());
var_dump(session_start());
var_dump($id === session_id());
var_dump(session_id());
var_dump(session_commit());
var_dump($id === session_id());
var_dump(session_id());
var_dump(session_start());
var_dump(session_destroy());

echo "Done";
ob_end_flush();
"#,
        ini: &[("session.use_strict_mode", r#"0"#)],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"*** Testing session_commit() : variation ***
string(0) ""
bool(true)
string(32) "%s"
bool(true)
bool(true)
bool(true)
string(32) "%s"
bool(true)
bool(true)
string(32) "%s"
bool(true)
bool(true)
string(32) "%s"
bool(true)
bool(true)
string(32) "%s"
bool(true)
bool(true)
string(32) "%s"
bool(true)
bool(true)
Done"#,
    },
    Case {
        name: "session_destroy_variation1",
        php: r#"<?php

ob_start();

echo "*** Testing session_destroy() : variation ***\n";

var_dump(session_start());
var_dump(session_destroy());
var_dump(session_destroy());
var_dump(session_destroy());
var_dump(session_destroy());
var_dump(session_destroy());

echo "Done";
ob_end_flush();
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"*** Testing session_destroy() : variation ***
bool(true)
bool(true)

Warning: session_destroy(): Trying to destroy uninitialized session in %s on line %d
bool(false)

Warning: session_destroy(): Trying to destroy uninitialized session in %s on line %d
bool(false)

Warning: session_destroy(): Trying to destroy uninitialized session in %s on line %d
bool(false)

Warning: session_destroy(): Trying to destroy uninitialized session in %s on line %d
bool(false)
Done"#,
    },
    Case {
        name: "session_destroy_variation2",
        php: r#"<?php

ob_start();

echo "*** Testing session_destroy() : variation ***\n";

var_dump(session_start());
var_dump(session_destroy());
var_dump(session_start());
var_dump(session_destroy());
var_dump(session_start());
var_dump(session_destroy());
var_dump(session_start());
var_dump(session_destroy());
var_dump(session_start());
var_dump(session_destroy());

echo "Done";
ob_end_flush();
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#"*** Testing session_destroy() : variation ***
bool(true)
bool(true)
bool(true)
bool(true)
bool(true)
bool(true)
bool(true)
bool(true)
bool(true)
bool(true)
Done"#,
    },
    Case {
        name: "session_destroy_variation3",
        php: r#"<?php

ob_start();

echo "*** Testing session_destroy() : variation ***\n";

var_dump(session_start());
var_dump(session_id());
var_dump(session_destroy());
var_dump(session_id());
var_dump(session_start());
var_dump(session_id());
var_dump(session_destroy());
var_dump(session_id());

echo "Done";
ob_end_flush();
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"*** Testing session_destroy() : variation ***
bool(true)
string(%d) "%s"
bool(true)
string(0) ""
bool(true)
string(%d) "%s"
bool(true)
string(0) ""
Done"#,
    },
    Case {
        name: "session_reset_basic",
        php: r#"<?php

ob_start();

echo "*** Testing session_abort() : basic functionality ***\n";

session_start();
$session_id = session_id();
$_SESSION['foo'] = 123;
session_commit();

session_id($session_id);
session_start();
$_SESSION['bar'] = 456;
var_dump($_SESSION);
session_reset();

var_dump($_SESSION); // Should only have 'foo'

echo "Done".PHP_EOL;
"#,
        ini: &[("session.name", r#"PHPSESSID"#), ("session.save_handler", r#"files"#)],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#"*** Testing session_abort() : basic functionality ***
array(2) {
  ["foo"]=>
  int(123)
  ["bar"]=>
  int(456)
}
array(1) {
  ["foo"]=>
  int(123)
}
Done"#,
    },
    Case {
        name: "session_start_error",
        php: r#"<?php

ob_start();

try {
    session_start(['option' => new stdClass()]);
} catch (TypeError $exception) {
    echo $exception->getMessage() . "\n";
}

$read_and_close = "false";

try {
    session_start([$read_and_close]);
} catch (ValueError $exception) {
    echo $exception::class, ': ', $exception->getMessage() . "\n";
}

var_dump(session_start(['option' => false]));

ob_end_flush();
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"session_start(): Option "option" must be of type string|int|bool, stdClass given
ValueError: session_start(): Argument #1 ($options) must be of type array with keys as string

Warning: session_start(): Setting option "option" failed in %s on line %d
bool(true)"#,
    },
    Case {
        name: "session_start_read_and_close",
        php: r#"<?php

ob_start();

$valuesEnablingReadAndClose = [true, 1, "1", "777", 777, -1];

$valuesDisablingReadAndClose = ["true", false, "false", 0, "0", "no", "00000"];

foreach ($valuesEnablingReadAndClose as $value) {
    session_start(["read_and_close" => $value]);
    var_dump(session_status() === PHP_SESSION_NONE);
}

foreach ($valuesDisablingReadAndClose as $value) {
    try {
    	session_start(["read_and_close" => $value]);
    } catch (TypeError $e) {
    	echo $e::class, ': ', $e->getMessage(), PHP_EOL;
    }
    var_dump(session_status() === PHP_SESSION_ACTIVE);
    session_write_close();
}

try {
    session_start(["read_and_close" => 1.0]);
} catch (TypeError $e) {
    echo $e::class, ': ', $e->getMessage(), PHP_EOL;
}

ob_end_flush();
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"bool(true)
bool(true)
bool(true)
bool(true)
bool(true)
bool(false)

Notice: session_start(): Ignoring session_start() because a session is already active (started from %s on line %d) in %s on line %d
bool(true)
bool(true)
TypeError: session_start(): Option "read_and_close" value must be of type compatible with int, "false" given
bool(false)
bool(true)
bool(true)
TypeError: session_start(): Option "read_and_close" value must be of type compatible with int, "no" given
bool(false)
bool(true)
TypeError: session_start(): Option "read_and_close" must be of type string|int|bool, float given"#,
    },
    Case {
        name: "session_start_variation1",
        php: r#"<?php

ob_start();

echo "*** Testing session_start() : variation ***\n";

var_dump(session_start());
var_dump(session_start());
var_dump(session_start());
var_dump(session_start());
var_dump(session_start());

session_destroy();
echo "Done";
ob_end_flush();
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"*** Testing session_start() : variation ***
bool(true)

Notice: session_start(): Ignoring session_start() because a session is already active (started from %s on line %d) in %s on line %d
bool(true)

Notice: session_start(): Ignoring session_start() because a session is already active (started from %s on line %d) in %s on line %d
bool(true)

Notice: session_start(): Ignoring session_start() because a session is already active (started from %s on line %d) in %s on line %d
bool(true)

Notice: session_start(): Ignoring session_start() because a session is already active (started from %s on line %d) in %s on line %d
bool(true)
Done"#,
    },
    Case {
        name: "session_start_variation2",
        php: r#"<?php

ob_start();

echo "*** Testing session_start() : variation ***\n";

var_dump(session_start());
var_dump(session_destroy());
var_dump(session_start());
var_dump(session_destroy());
var_dump(session_start());
var_dump(session_destroy());
var_dump(session_start());
var_dump(session_destroy());
var_dump(session_start());
var_dump(session_destroy());

echo "Done";
ob_end_flush();
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#"*** Testing session_start() : variation ***
bool(true)
bool(true)
bool(true)
bool(true)
bool(true)
bool(true)
bool(true)
bool(true)
bool(true)
bool(true)
Done"#,
    },
    Case {
        name: "session_start_variation3",
        php: r#"<?php

ob_start();

echo "*** Testing session_start() : variation ***\n";

var_dump(session_start());
var_dump(session_write_close());
var_dump(session_start());
var_dump(session_write_close());
var_dump(session_start());
var_dump(session_write_close());
var_dump(session_start());
var_dump(session_write_close());
var_dump(session_start());
var_dump(session_write_close());
var_dump(session_destroy());

echo "Done";
ob_end_flush();
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"*** Testing session_start() : variation ***
bool(true)
bool(true)
bool(true)
bool(true)
bool(true)
bool(true)
bool(true)
bool(true)
bool(true)
bool(true)

Warning: session_destroy(): Trying to destroy uninitialized session in %s on line %d
bool(false)
Done"#,
    },
    Case {
        name: "session_start_variation4",
        php: r#"<?php

ob_start();

echo "*** Testing session_start() : variation ***\n";

$_SESSION['blah'] = 'foo';
var_dump($_SESSION);
session_start();
var_dump($_SESSION);

session_destroy();
echo "Done";
ob_end_flush();
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#"*** Testing session_start() : variation ***
array(1) {
  ["blah"]=>
  string(3) "foo"
}
array(0) {
}
Done"#,
    },
    Case {
        name: "session_start_variation5",
        php: r#"<?php

ob_start();

echo "*** Testing session_start() : variation ***\n";

session_start();

$_SESSION['colour'] = 'green';
$_SESSION['animal'] = 'cat';
$_SESSION['person'] = 'julia';
$_SESSION['age'] = 6;

var_dump($_SESSION);
var_dump(session_write_close());
var_dump($_SESSION);

session_start();
session_destroy();
echo "Done";
ob_end_flush();
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#"*** Testing session_start() : variation ***
array(4) {
  ["colour"]=>
  string(5) "green"
  ["animal"]=>
  string(3) "cat"
  ["person"]=>
  string(5) "julia"
  ["age"]=>
  int(6)
}
bool(true)
array(4) {
  ["colour"]=>
  string(5) "green"
  ["animal"]=>
  string(3) "cat"
  ["person"]=>
  string(5) "julia"
  ["age"]=>
  int(6)
}
Done"#,
    },
    Case {
        name: "session_start_variation6",
        php: r#"<?php

ob_start();

echo "*** Testing session_start() : variation ***\n";

session_start();

$_SESSION['colour'] = 'green';
$_SESSION['animal'] = 'cat';
$_SESSION['person'] = 'julia';
$_SESSION['age'] = 6;

var_dump($_SESSION);
var_dump(session_write_close());
var_dump($_SESSION);
session_start();
var_dump($_SESSION);

session_destroy();
echo "Done";
ob_end_flush();
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#"*** Testing session_start() : variation ***
array(4) {
  ["colour"]=>
  string(5) "green"
  ["animal"]=>
  string(3) "cat"
  ["person"]=>
  string(5) "julia"
  ["age"]=>
  int(6)
}
bool(true)
array(4) {
  ["colour"]=>
  string(5) "green"
  ["animal"]=>
  string(3) "cat"
  ["person"]=>
  string(5) "julia"
  ["age"]=>
  int(6)
}
array(4) {
  ["colour"]=>
  string(5) "green"
  ["animal"]=>
  string(3) "cat"
  ["person"]=>
  string(5) "julia"
  ["age"]=>
  int(6)
}
Done"#,
    },
    Case {
        name: "session_start_variation7",
        php: r#"<?php

ob_start();

echo "*** Testing session_start() : variation ***\n";

session_start();

$_SESSION['colour'] = 'green';
$_SESSION['animal'] = 'cat';
$_SESSION['person'] = 'julia';
$_SESSION['age'] = 6;

var_dump($_SESSION);
var_dump(session_destroy());
var_dump($_SESSION);
session_start();
var_dump($_SESSION);

session_destroy();
echo "Done";
ob_end_flush();
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#"*** Testing session_start() : variation ***
array(4) {
  ["colour"]=>
  string(5) "green"
  ["animal"]=>
  string(3) "cat"
  ["person"]=>
  string(5) "julia"
  ["age"]=>
  int(6)
}
bool(true)
array(4) {
  ["colour"]=>
  string(5) "green"
  ["animal"]=>
  string(3) "cat"
  ["person"]=>
  string(5) "julia"
  ["age"]=>
  int(6)
}
array(0) {
}
Done"#,
    },
    Case {
        name: "session_start_variation8",
        php: r#"<?php

ob_start();

echo "*** Testing session_start() : variation ***\n";

var_dump(session_id());
var_dump(session_start());
var_dump(session_id());
var_dump(session_destroy());
var_dump(session_id());

echo "Done";
ob_end_flush();
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"*** Testing session_start() : variation ***
string(0) ""
bool(true)
string(%d) "%s"
bool(true)
string(0) ""
Done"#,
    },
    Case {
        name: "session_unset_basic",
        php: r#"<?php

ob_start();

echo "*** Testing session_unset() : basic functionality ***\n";

var_dump(session_start());
$_SESSION["foo"] = "Hello World!";
var_dump($_SESSION);
var_dump(session_unset());
var_dump($_SESSION);
var_dump(session_destroy());
var_dump($_SESSION);

echo "Done";
ob_end_flush();
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#"*** Testing session_unset() : basic functionality ***
bool(true)
array(1) {
  ["foo"]=>
  string(12) "Hello World!"
}
bool(true)
array(0) {
}
bool(true)
array(0) {
}
Done"#,
    },
    Case {
        name: "session_unset_variation1",
        php: r#"<?php

ob_start();

echo "*** Testing session_unset() : variation ***\n";

var_dump(session_unset());
var_dump(session_start());
var_dump(session_unset());
$_SESSION["foo"] = "Hello World!";
var_dump($_SESSION);
var_dump(session_destroy());
var_dump(session_unset());
var_dump($_SESSION);
var_dump(session_unset());

echo "Done";
ob_end_flush();
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#"*** Testing session_unset() : variation ***
bool(false)
bool(true)
bool(true)
array(1) {
  ["foo"]=>
  string(12) "Hello World!"
}
bool(true)
bool(false)
array(1) {
  ["foo"]=>
  string(12) "Hello World!"
}
bool(false)
Done"#,
    },
    Case {
        name: "session_write_close_basic",
        php: r#"<?php

ob_start();

echo "*** Testing session_write_close() : basic functionality ***\n";

var_dump(session_start());
var_dump($_SESSION);
var_dump(session_write_close());
var_dump($_SESSION);
var_dump(session_start());
var_dump($_SESSION);
var_dump(session_destroy());
var_dump($_SESSION);

echo "Done";
ob_end_flush();
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#"*** Testing session_write_close() : basic functionality ***
bool(true)
array(0) {
}
bool(true)
array(0) {
}
bool(true)
array(0) {
}
bool(true)
array(0) {
}
Done"#,
    },
    Case {
        name: "session_write_close_variation1",
        php: r#"<?php

ob_start();

echo "*** Testing session_write_close() : variation ***\n";

var_dump(session_start());
var_dump(session_write_close());
var_dump(session_write_close());
var_dump(session_write_close());
var_dump(session_write_close());
var_dump(session_write_close());
var_dump(session_start());
var_dump(session_destroy());

echo "Done";
ob_end_flush();
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#"*** Testing session_write_close() : variation ***
bool(true)
bool(true)
bool(false)
bool(false)
bool(false)
bool(false)
bool(true)
bool(true)
Done"#,
    },
    Case {
        name: "session_write_close_variation2",
        php: r#"<?php

ob_start();

echo "*** Testing session_write_close() : variation ***\n";

var_dump(session_start());
var_dump($_SESSION);
var_dump(session_write_close());
var_dump($_SESSION);
var_dump(session_start());
var_dump($_SESSION);
var_dump(session_write_close());
var_dump($_SESSION);
var_dump(session_start());
var_dump($_SESSION);
var_dump(session_write_close());
var_dump($_SESSION);
var_dump(session_start());
var_dump(session_destroy());

echo "Done";
ob_end_flush();
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#"*** Testing session_write_close() : variation ***
bool(true)
array(0) {
}
bool(true)
array(0) {
}
bool(true)
array(0) {
}
bool(true)
array(0) {
}
bool(true)
array(0) {
}
bool(true)
array(0) {
}
bool(true)
bool(true)
Done"#,
    },
    Case {
        name: "session_write_close_variation4",
        php: r#"<?php

ob_start();

echo "*** Testing session_write_close() : variation ***\n";

var_dump(session_id("test"));
var_dump(session_start());
var_dump(session_id());
var_dump(session_write_close());
var_dump(session_id());
var_dump(session_start());
var_dump(session_id());
var_dump(session_write_close());
var_dump(session_id());
var_dump(session_start());
var_dump(session_id());
var_dump(session_write_close());
var_dump(session_id());
var_dump(session_start());
var_dump(session_destroy());

echo "Done";
ob_end_flush();
"#,
        ini: &[("session.use_strict_mode", r#"0"#)],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#"*** Testing session_write_close() : variation ***
string(0) ""
bool(true)
string(4) "test"
bool(true)
string(4) "test"
bool(true)
string(4) "test"
bool(true)
string(4) "test"
bool(true)
string(4) "test"
bool(true)
string(4) "test"
bool(true)
bool(true)
Done"#,
    },
];
