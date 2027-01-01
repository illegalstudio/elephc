//! Purpose:
//! php-src's tests of what a session stores, encodes, decodes and collects.
//!
//! Called from:
//! - `super::run`, which compiles every case of one list into one program.
//!
//! Key details:
//! - Derived from php-src 8.5.10 `ext/session/tests` (PHP License 3.01) and kept inline; `name` is
//!   the php-src test. Classes and functions two cases both declare carry another last character.

use super::Case;

/// The cases, in the order the server answers them.
pub(super) const STORAGE: &[Case] = &[
    Case {
        name: "001",
        php: r#"<?php
error_reporting(E_ALL);

#[AllowDynamicProperties]
class foo {
    public $bar = "ok";

    function method() { $this->yes = "done"; }
}

$baz = new foo;
$baz->method();

$arr[3] = new foo;
$arr[3]->method();

session_start();

$_SESSION["baz"] = $baz;
$_SESSION["arr"] = $arr;

print session_encode()."\n";

session_destroy();
"#,
        ini: &[("session.use_cookies", r#"0"#), ("session.serialize_handler", r#"php"#), ("session.save_handler", r#"files"#)],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#"baz|O:3:"foo":2:{s:3:"bar";s:2:"ok";s:3:"yes";s:4:"done";}arr|a:1:{i:3;O:3:"foo":2:{s:3:"bar";s:2:"ok";s:3:"yes";s:4:"done";}}"#,
    },
    Case {
        name: "002",
        php: r#"<?php
error_reporting(E_ALL);
session_unset();
print "ok\n";
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#"ok"#,
    },
    Case {
        name: "003",
        php: r#"<?php
error_reporting(E_ALL);

class fo0 {
    public $bar = "ok";
    public $yes;
    function method() { $this->yes++; }
}

session_id("test003");
session_start();
session_decode('baz|O:3:"fo0":2:{s:3:"bar";s:2:"ok";s:3:"yes";i:1;}arr|a:1:{i:3;O:3:"fo0":2:{s:3:"bar";s:2:"ok";s:3:"yes";i:1;}}');

$_SESSION["baz"]->method();
$_SESSION["arr"][3]->method();

var_dump($_SESSION["baz"]);
var_dump($_SESSION["arr"]);
session_destroy();
"#,
        ini: &[("session.use_cookies", r#"0"#), ("session.use_strict_mode", r#"0"#), ("session.serialize_handler", r#"php"#), ("session.save_handler", r#"files"#)],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#"object(fo0)#1 (2) {
  ["bar"]=>
  string(2) "ok"
  ["yes"]=>
  int(2)
}
array(1) {
  [3]=>
  object(fo0)#2 (2) {
    ["bar"]=>
    string(2) "ok"
    ["yes"]=>
    int(2)
  }
}"#,
    },
    Case {
        name: "006",
        php: r#"<?php
error_reporting(E_ALL);
ob_start();

session_id("test006");
session_start();

class a {
    public $test = "hallo";
}

class b {
    public $a;
    function __construct(&$a) {
        $this->a = &$a;
    }
}

$a = new a();
$b = new b($a);

echo "original values:\n";
var_dump($a,$b);

$_SESSION["a"] = $a;
$_SESSION["b"] = $b;
session_write_close();

unset($_SESSION["a"], $_SESSION["b"]);

session_start();

echo "values after session:\n";
var_dump($a,$b);

session_destroy();
"#,
        ini: &[("session.use_cookies", r#"0"#), ("session.use_strict_mode", r#"0"#), ("session.serialize_handler", r#"php"#), ("session.save_handler", r#"files"#)],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"original values:
object(a)#%d (1) {
  ["test"]=>
  string(5) "hallo"
}
object(b)#%d (1) {
  ["a"]=>
  &object(a)#%d (1) {
    ["test"]=>
    string(5) "hallo"
  }
}
values after session:
object(a)#%d (1) {
  ["test"]=>
  string(5) "hallo"
}
object(b)#%d (1) {
  ["a"]=>
  &object(a)#%d (1) {
    ["test"]=>
    string(5) "hallo"
  }
}"#,
    },
    Case {
        name: "009",
        php: r#"<?php
error_reporting(E_ALL);
ob_start();

session_id("test009");

### Phase 1 cleanup
session_start();
session_destroy();

### Phase 2 $_SESSION["c"] does not contain any value
session_id("test009");
session_start();
var_dump($_SESSION);
$_SESSION["name"] = "foo";
var_dump($_SESSION);
session_write_close();

### Phase 3 $_SESSION["c"] is set
session_start();
var_dump($_SESSION);
unset($_SESSION["name"]);
var_dump($_SESSION);
session_write_close();

### Phase 4 final

session_start();
var_dump($_SESSION);
session_destroy();
"#,
        ini: &[("session.use_cookies", r#"0"#), ("session.use_strict_mode", r#"0"#), ("session.serialize_handler", r#"php"#), ("session.save_handler", r#"files"#)],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#"array(0) {
}
array(1) {
  ["name"]=>
  string(3) "foo"
}
array(1) {
  ["name"]=>
  string(3) "foo"
}
array(0) {
}
array(0) {
}"#,
    },
    Case {
        name: "010",
        php: r#"<?php
error_reporting(E_ALL);

$session_array = explode(";", (string)@session_encode());
print "I live\n";
"#,
        ini: &[("session.use_cookies", r#"0"#)],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#"I live"#,
    },
    Case {
        name: "011",
        php: r#"<?php
error_reporting(E_ALL);

@session_decode("garbage data and no session started");
@session_decode("userid|s:5:\"mazen\";chatRoom|s:1:\"1\";");
print "I live\n";
"#,
        ini: &[("session.use_cookies", r#"0"#)],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#"I live"#,
    },
    Case {
        name: "013",
        php: r#"<?php
error_reporting(E_ALL);

session_id("test013");
session_start();
session_destroy();
session_id("test013-2");
session_start();
session_destroy();

print "I live\n";
"#,
        ini: &[("session.use_cookies", r#"0"#), ("session.use_strict_mode", r#"0"#), ("session.serialize_handler", r#"php"#), ("session.save_handler", r#"files"#)],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#"I live"#,
    },
    Case {
        name: "014",
        php: r#"<?php
error_reporting(E_ALL);

session_id("test014");
session_start();

?>
<a href="/link">
<?php
ini_set("session.use_trans_sid","1");
?>
<a href="/link">
<?php
ini_set("session.use_trans_sid","0");
?>
<a href="/link">
<?php
session_destroy();
"#,
        ini: &[("session.use_trans_sid", r#"0"#), ("session.use_cookies", r#"0"#), ("session.use_strict_mode", r#"0"#), ("session.name", r#"PHPSESSID"#), ("session.serialize_handler", r#"php"#), ("session.save_handler", r#"files"#)],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"<a href="/link">

Warning: ini_set(): Session ini settings cannot be changed when a session is active (started from %s on line %d) in %s on line %d
<a href="/link">

Warning: ini_set(): Session ini settings cannot be changed when a session is active (started from %s on line %d) in %s on line %d
<a href="/link">"#,
    },
    Case {
        name: "017",
        php: r#"<?php

error_reporting(E_ALL);

class Kill {
    function __construct() {
        $_SESSION = [];
        session_start();
    }
}
$k = new Kill();

print "I live\n";
"#,
        ini: &[("session.use_cookies", r#"0"#), ("session.serialize_handler", r#"php"#), ("session.save_handler", r#"files"#)],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#"I live"#,
    },
    Case {
        name: "018",
        php: r#"<?php

error_reporting(E_ALL);

session_id("test018");
session_start();
?>
<form accept-charset="ISO-8859-15, ISO-8859-1" action=url.php>
<?php
session_destroy();
"#,
        ini: &[("session.use_cookies", r#"0"#), ("session.use_only_cookies", r#"0"#), ("session.use_strict_mode", r#"0"#), ("session.use_trans_sid", r#"1"#), ("session.name", r#"PHPSESSID"#), ("session.serialize_handler", r#"php"#), ("session.save_handler", r#"files"#)],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#"<form accept-charset="ISO-8859-15, ISO-8859-1" action=url.php><input type="hidden" name="PHPSESSID" value="test018" />"#,
    },
    Case {
        name: "023",
        php: r#"<?php
error_reporting(E_ALL);

class fo1 {
    public $bar = "ok";
    public $yes;
    function method() { $this->yes++; }
}

session_id("test023");
session_start();
session_decode('baz|O:3:"fo1":2:{s:3:"bar";s:2:"ok";s:3:"yes";i:1;}arr|a:1:{i:3;O:3:"fo1":2:{s:3:"bar";s:2:"ok";s:3:"yes";i:1;}}');
$baz = $_SESSION['baz'];
$arr = $_SESSION['arr'];

$baz->method();
$arr[3]->method();

var_dump($baz);
var_dump($arr);
session_destroy();
"#,
        ini: &[("session.use_cookies", r#"0"#), ("session.use_strict_mode", r#"0"#), ("session.serialize_handler", r#"php"#), ("session.save_handler", r#"files"#)],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#"object(fo1)#1 (2) {
  ["bar"]=>
  string(2) "ok"
  ["yes"]=>
  int(2)
}
array(1) {
  [3]=>
  object(fo1)#2 (2) {
    ["bar"]=>
    string(2) "ok"
    ["yes"]=>
    int(2)
  }
}"#,
    },
    Case {
        name: "027",
        php: r#"<?php
error_reporting(E_ALL);
ob_start();

session_id("test027");

### Phase 1 cleanup
session_start();
session_destroy();

### Phase 2 $_SESSION["c"] does not contain any value
session_id("test027");
session_start();
var_dump($_SESSION);
$_SESSION["name"] = "foo";
var_dump($_SESSION);
session_write_close();

### Phase 3 $_SESSION["c"] is set
session_start();
var_dump($_SESSION);
unset($_SESSION["name"]);
var_dump($_SESSION);
session_write_close();

### Phase 4 final

session_start();
var_dump($_SESSION);
session_destroy();
"#,
        ini: &[("session.use_cookies", r#"0"#), ("session.use_strict_mode", r#"0"#), ("session.serialize_handler", r#"php"#), ("session.save_handler", r#"files"#)],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#"array(0) {
}
array(1) {
  ["name"]=>
  string(3) "foo"
}
array(1) {
  ["name"]=>
  string(3) "foo"
}
array(0) {
}
array(0) {
}"#,
    },
    Case {
        name: "029",
        php: r#"<?php
error_reporting(E_ALL);

session_decode("garbage data and no session started");
session_decode("userid|s:5:\"mazen\";chatRoom|s:1:\"1\";");
print "I live\n";
"#,
        ini: &[("session.use_cookies", r#"0"#)],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"Warning: session_decode(): Session data cannot be decoded when there is no active session in %s on line %d

Warning: session_decode(): Session data cannot be decoded when there is no active session in %s on line %d
I live"#,
    },
    Case {
        name: "bug24592",
        php: r#"<?php
@session_start();

$foo = $_SESSION['foo'];
$bar = $_SESSION['bar'];

var_dump($foo, $bar, $_SESSION);

$_SESSION['foo'] = $foo;
$_SESSION['bar'] = $bar;

var_dump($_SESSION);
"#,
        ini: &[("session.save_handler", r#"files"#)],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"Warning: Undefined array key "foo" in %s on line %d

Warning: Undefined array key "bar" in %s on line %d
NULL
NULL
array(0) {
}
array(2) {
  ["foo"]=>
  NULL
  ["bar"]=>
  NULL
}"#,
    },
    Case {
        name: "bug36459",
        php: r#"<?php
error_reporting(E_ALL);

session_start();

# Do not remove \r from this tests, they are essential!
?>
<html>
  <head>
    <title>Bug #36459 Incorrect adding PHPSESSID to links, which contains \r\n</title>
  </head>
  <body>
    <p>See source html code</p>
    <a href="/b2w/www/ru/adm/pages/?action=prev&rec_id=8&pid=2"
       style="font: normal 11pt Times New Roman">incorrect link</a><br />
    <br />
    <a href="/b2w/www/ru/adm/pages/?action=prev&rec_id=8&pid=2" style="font: normal 11pt Times New Roman">correct link</a>
  </body>
</html>
"#,
        ini: &[("session.use_trans_sid", r#"1"#), ("session.use_cookies", r#"0"#), ("session.use_only_cookies", r#"0"#), ("session.name", r#"sid"#)],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"<html>
  <head>
    <title>Bug #36459 Incorrect adding PHPSESSID to links, which contains \r\n</title>
  </head>
  <body>
    <p>See source html code</p>
    <a href="/b2w/www/ru/adm/pages/?action=prev&rec_id=8&pid=2&sid=%s"
       style="font: normal 11pt Times New Roman">incorrect link</a><br />
    <br />
    <a href="/b2w/www/ru/adm/pages/?action=prev&rec_id=8&pid=2&sid=%s" style="font: normal 11pt Times New Roman">correct link</a>
  </body>
</html>"#,
    },
    Case {
        name: "bug38377",
        php: r#"<?php
session_start();
session_regenerate_id();
session_destroy();
echo "Done\n";
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#"Done"#,
    },
    Case {
        name: "bug42596",
        php: r#"<?php
$sessdir = __DIR__.'/bug42596/';
@rmdir($sessdir);
mkdir($sessdir);
$save_path = '0;0777;'.$sessdir;
umask(0);
session_save_path($save_path);
session_start();
echo "hello world\n";
session_write_close();

foreach (glob($sessdir. "*") as $sessfile) {
  var_dump(decoct(fileperms($sessfile)));
  unlink($sessfile);
}
rmdir($sessdir);
"#,
        ini: &[("session.use_cookies", r#"0"#), ("session.use_trans_sid", r#"1"#), ("session.name", r#"PHPSESSID"#), ("session.serialize_handler", r#"php"#), ("session.save_handler", r#"files"#)],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#"hello world
string(6) "100777""#,
    },
    Case {
        name: "bug70876",
        php: r#"<?php
ini_set('session.use_strict_mode', true);
session_start();
session_regenerate_id();

echo "ok";
"#,
        ini: &[("session.save_handler", r#"files"#)],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#"ok"#,
    },
    Case {
        name: "bug71683",
        php: r#"<?php
ob_start();
echo "ok\n";
"#,
        ini: &[("session.save_handler", r#"files"#), ("session.use_only_cookies", r#"0"#)],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#"ok"#,
    },
    Case {
        name: "bug72681",
        php: r#"<?php
ini_set('session.serialize_handler', 'php');
session_start();
$GLOBALS['ryat'] = $_SESSION;
$_SESSION['ryat'] = 'ryat|O:8:"stdClass":0:{}';
session_write_close();
session_start();
var_dump($ryat);
var_dump($_SESSION);
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#"array(0) {
}
array(1) {
  ["ryat"]=>
  string(24) "ryat|O:8:"stdClass":0:{}"
}"#,
    },
    Case {
        name: "bug73529",
        php: r#"<?php
ob_start();

ini_set("session.serialize_handler", "php_serialize");
session_start();

$result1 = session_decode('foo|s:3:"bar";');
$session1 = $_SESSION;
session_destroy();

ini_set("session.serialize_handler", "php");
session_start();

$result2 = session_decode(serialize(["foo" => "bar"]));
$session2 = $_SESSION;
session_destroy();

echo ob_get_clean();

var_dump($result1);
var_dump($session1);
var_dump($result2);
var_dump($session2);
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"Warning: session_decode(): Failed to decode session object. Session has been destroyed in %s on line %d

Warning: session_destroy(): Trying to destroy uninitialized session in %s on line %d

Warning: session_decode(): Failed to decode session object. Session has been destroyed in %s on line %d

Warning: session_destroy(): Trying to destroy uninitialized session in %s on line %d
bool(false)
array(0) {
}
bool(false)
array(0) {
}"#,
    },
    Case {
        name: "bug79031",
        php: r#"<?php

class SerializableClass implements Serializable {
    public $sharedProp;
    public function __construct($prop)
    {
        $this->sharedProp = $prop;
    }
    public function __set($key, $value)
    {
        $this->$key = $value;
    }
    public function serialize()
    {
        return serialize(get_object_vars($this));
    }
    public function unserialize($data)
    {
        $ar = unserialize($data);
        if ($ar === false) {
            return;
        }
        foreach ($ar as $k => $v) {
            $this->__set($k, $v);
        }
    }
}

// Shared object that acts as property of two another objects stored in session
$testPropertyObj = new stdClass();
$testPropertyObj->name = 'test';

// Two instances of \SerializableClass that shares property
$sessionObject = [
    'obj1' => new SerializableClass($testPropertyObj),
    'obj2' => new SerializableClass($testPropertyObj),
];
session_start();
$_SESSION = $sessionObject;

$sessionString = session_encode();
session_decode($sessionString);
echo $sessionString;
echo "\n\n";
var_dump($_SESSION);
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#"obj1|C:17:"SerializableClass":65:{a:1:{s:10:"sharedProp";O:8:"stdClass":1:{s:4:"name";s:4:"test";}}}obj2|C:17:"SerializableClass":28:{a:1:{s:10:"sharedProp";r:3;}}

array(2) {
  ["obj1"]=>
  object(SerializableClass)#4 (1) {
    ["sharedProp"]=>
    object(stdClass)#5 (1) {
      ["name"]=>
      string(4) "test"
    }
  }
  ["obj2"]=>
  object(SerializableClass)#6 (1) {
    ["sharedProp"]=>
    object(stdClass)#5 (1) {
      ["name"]=>
      string(4) "test"
    }
  }
}"#,
    },
    Case {
        name: "bug79413",
        php: r#"<?php
session_start();
$old = session_id();
$new = session_create_id();
var_dump($new !== $old);
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#"bool(true)"#,
    },
    Case {
        name: "bug80774",
        php: r#"<?php
session_name("foo\\bar");
session_id('12345');
session_start();
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#""#,
    },
    Case {
        name: "gh16290",
        php: r#"<?php
session_set_cookie_params(PHP_INT_MAX, '/', null, false, true);
echo "DONE";
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#"DONE"#,
    },
    Case {
        name: "gh16590",
        php: r#"<?php

class C {
    function __serialize() {
        $_SESSION = [];
        return [];
    }
}

session_start();

$_SESSION['Lz'] = new C;
for ($i = 0; $i < 2; $i++) {
    $_SESSION[$i] = $i;
}

var_dump(session_encode());
"#,
        ini: &[("session.use_cookies", r#"0"#), ("session.serialize_handler", r#"php"#), ("session.save_handler", r#"files"#)],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"Warning: session_encode(): Skipping numeric key 0 in %s on line %d

Warning: session_encode(): Skipping numeric key 1 in %s on line %d
string(15) "Lz|O:1:"C":0:{}""#,
    },
    Case {
        name: "session_decode_basic",
        php: r#"<?php

ob_start();

echo "*** Testing session_decode() : basic functionality ***\n";

// Get an unset variable
$unset_var = 10;
unset($unset_var);

class classA
{
    public function __toString() {
        return "Hello World!";
    }
}

$heredoc = <<<EOT
Hello World!
EOT;

$fp = fopen(__FILE__, "r");

// Unexpected values to be passed as arguments
$inputs = array(

       // Integer data
/*1*/  0,
       1,
       12345,
       -2345,

       // Float data
/*5*/  10.5,
       -10.5,
       12.3456789000e10,
       12.3456789000E-10,
       .5,

       // Null data
/*10*/ NULL,
       null,

       // Boolean data
/*12*/ true,
       false,
       TRUE,
       FALSE,

       // Empty strings
/*16*/ "",
       '',

       // Invalid string data
/*18*/ "Nothing",
       'Nothing',
       $heredoc,

       // Object data
/*21*/ new classA(),

       // Undefined data
/*22*/ @$undefined_var,

       // Unset data
/*23*/ @$unset_var,

       // Resource variable
/*24*/ $fp
);

var_dump(session_start());
$iterator = 1;
foreach($inputs as $input) {
    echo "\n-- Iteration $iterator --\n";
    $_SESSION["data"] = $input;
    $encoded = session_encode();
    var_dump(session_decode($encoded));
    var_dump($_SESSION);
    $iterator++;
};

var_dump(session_destroy());
fclose($fp);
echo "Done";
ob_end_flush();
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#"*** Testing session_decode() : basic functionality ***
bool(true)

-- Iteration 1 --
bool(true)
array(1) {
  ["data"]=>
  int(0)
}

-- Iteration 2 --
bool(true)
array(1) {
  ["data"]=>
  int(1)
}

-- Iteration 3 --
bool(true)
array(1) {
  ["data"]=>
  int(12345)
}

-- Iteration 4 --
bool(true)
array(1) {
  ["data"]=>
  int(-2345)
}

-- Iteration 5 --
bool(true)
array(1) {
  ["data"]=>
  float(10.5)
}

-- Iteration 6 --
bool(true)
array(1) {
  ["data"]=>
  float(-10.5)
}

-- Iteration 7 --
bool(true)
array(1) {
  ["data"]=>
  float(123456789000)
}

-- Iteration 8 --
bool(true)
array(1) {
  ["data"]=>
  float(1.23456789E-9)
}

-- Iteration 9 --
bool(true)
array(1) {
  ["data"]=>
  float(0.5)
}

-- Iteration 10 --
bool(true)
array(1) {
  ["data"]=>
  NULL
}

-- Iteration 11 --
bool(true)
array(1) {
  ["data"]=>
  NULL
}

-- Iteration 12 --
bool(true)
array(1) {
  ["data"]=>
  bool(true)
}

-- Iteration 13 --
bool(true)
array(1) {
  ["data"]=>
  bool(false)
}

-- Iteration 14 --
bool(true)
array(1) {
  ["data"]=>
  bool(true)
}

-- Iteration 15 --
bool(true)
array(1) {
  ["data"]=>
  bool(false)
}

-- Iteration 16 --
bool(true)
array(1) {
  ["data"]=>
  string(0) ""
}

-- Iteration 17 --
bool(true)
array(1) {
  ["data"]=>
  string(0) ""
}

-- Iteration 18 --
bool(true)
array(1) {
  ["data"]=>
  string(7) "Nothing"
}

-- Iteration 19 --
bool(true)
array(1) {
  ["data"]=>
  string(7) "Nothing"
}

-- Iteration 20 --
bool(true)
array(1) {
  ["data"]=>
  string(12) "Hello World!"
}

-- Iteration 21 --
bool(true)
array(1) {
  ["data"]=>
  object(classA)#2 (0) {
  }
}

-- Iteration 22 --
bool(true)
array(1) {
  ["data"]=>
  NULL
}

-- Iteration 23 --
bool(true)
array(1) {
  ["data"]=>
  NULL
}

-- Iteration 24 --
bool(true)
array(1) {
  ["data"]=>
  int(0)
}
bool(true)
Done"#,
    },
    Case {
        name: "session_decode_basic_serialize",
        php: r#"<?php

ob_start();

echo "*** Testing session_decode() : basic functionality ***\n";

// Get an unset variable
$unset_var = 10;
unset($unset_var);

class class0
{
    public function __toString() {
        return "Hello World!";
    }
}

$heredoc = <<<EOT
Hello World!
EOT;

$fp = fopen(__FILE__, "r");

// Unexpected values to be passed as arguments
$inputs = array(

       // Integer data
/*1*/  0,
       1,
       12345,
       -2345,

       // Float data
/*5*/  10.5,
       -10.5,
       12.3456789000e10,
       12.3456789000E-10,
       .5,

       // Null data
/*10*/ NULL,
       null,

       // Boolean data
/*12*/ true,
       false,
       TRUE,
       FALSE,

       // Empty strings
/*16*/ "",
       '',

       // Invalid string data
/*18*/ "Nothing",
       'Nothing',
       $heredoc,

       // Object data
/*21*/ new class0(),

       // Undefined data
/*22*/ @$undefined_var,

       // Unset data
/*23*/ @$unset_var,

       // Resource variable
/*24*/ $fp
);

ini_set('session.serialize_handler', 'php_serialize');
var_dump(session_start());
$iterator = 1;
foreach($inputs as $input) {
    echo "\n-- Iteration $iterator --\n";
    $_SESSION["data"] = $input;
    $encoded = session_encode();
    var_dump(session_decode($encoded));
    var_dump($_SESSION);
    $iterator++;
};

var_dump(session_destroy());
fclose($fp);
echo "Done";
ob_end_flush();
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#"*** Testing session_decode() : basic functionality ***
bool(true)

-- Iteration 1 --
bool(true)
array(1) {
  ["data"]=>
  int(0)
}

-- Iteration 2 --
bool(true)
array(1) {
  ["data"]=>
  int(1)
}

-- Iteration 3 --
bool(true)
array(1) {
  ["data"]=>
  int(12345)
}

-- Iteration 4 --
bool(true)
array(1) {
  ["data"]=>
  int(-2345)
}

-- Iteration 5 --
bool(true)
array(1) {
  ["data"]=>
  float(10.5)
}

-- Iteration 6 --
bool(true)
array(1) {
  ["data"]=>
  float(-10.5)
}

-- Iteration 7 --
bool(true)
array(1) {
  ["data"]=>
  float(123456789000)
}

-- Iteration 8 --
bool(true)
array(1) {
  ["data"]=>
  float(1.23456789E-9)
}

-- Iteration 9 --
bool(true)
array(1) {
  ["data"]=>
  float(0.5)
}

-- Iteration 10 --
bool(true)
array(1) {
  ["data"]=>
  NULL
}

-- Iteration 11 --
bool(true)
array(1) {
  ["data"]=>
  NULL
}

-- Iteration 12 --
bool(true)
array(1) {
  ["data"]=>
  bool(true)
}

-- Iteration 13 --
bool(true)
array(1) {
  ["data"]=>
  bool(false)
}

-- Iteration 14 --
bool(true)
array(1) {
  ["data"]=>
  bool(true)
}

-- Iteration 15 --
bool(true)
array(1) {
  ["data"]=>
  bool(false)
}

-- Iteration 16 --
bool(true)
array(1) {
  ["data"]=>
  string(0) ""
}

-- Iteration 17 --
bool(true)
array(1) {
  ["data"]=>
  string(0) ""
}

-- Iteration 18 --
bool(true)
array(1) {
  ["data"]=>
  string(7) "Nothing"
}

-- Iteration 19 --
bool(true)
array(1) {
  ["data"]=>
  string(7) "Nothing"
}

-- Iteration 20 --
bool(true)
array(1) {
  ["data"]=>
  string(12) "Hello World!"
}

-- Iteration 21 --
bool(true)
array(1) {
  ["data"]=>
  object(class0)#2 (0) {
  }
}

-- Iteration 22 --
bool(true)
array(1) {
  ["data"]=>
  NULL
}

-- Iteration 23 --
bool(true)
array(1) {
  ["data"]=>
  NULL
}

-- Iteration 24 --
bool(true)
array(1) {
  ["data"]=>
  int(0)
}
bool(true)
Done"#,
    },
    Case {
        name: "session_decode_variation4",
        php: r#"<?php

ob_start();

echo "*** Testing session_decode() : variation ***\n";

var_dump(session_start());
var_dump($_SESSION);
$_SESSION["foo"] = 1234567890;
$_SESSION["bar"] = "Blah!";
$_SESSION["guff"] = 123.456;
var_dump($_SESSION);
$encoded = "A2Zvb2k6MTIzNDU2Nzg5MDs=";
var_dump(session_decode(base64_decode($encoded)));
var_dump($_SESSION);
var_dump(session_destroy());

echo "Done";
ob_end_flush();
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"*** Testing session_decode() : variation ***
bool(true)
array(0) {
}
array(3) {
  ["foo"]=>
  int(1234567890)
  ["bar"]=>
  string(5) "Blah!"
  ["guff"]=>
  float(123.456)
}

Warning: session_decode(): Failed to decode session object. Session has been destroyed in %s on line %d
bool(false)
array(0) {
}

Warning: session_destroy(): Trying to destroy uninitialized session in %s on line %d
bool(false)
Done"#,
    },
    Case {
        name: "session_encode_error2",
        php: r#"<?php

ob_start();

echo "*** Testing session_encode() : error functionality ***\n";

// Unexpected values to be passed as arguments
$inputs = array(

       // Integer data
/*1*/  0,
       1,
       12345,
       -2345,

       // Empty strings
       '',

       // Invalid string data
       'Nothing',
);

$iterator = 1;
foreach($inputs as $input) {
    echo "\n-- Iteration $iterator --\n";
    var_dump(session_start());
    try {
        $_SESSION[$input] = "Hello World!";
    } catch (Error $e) {
        echo $e->getMessage(), "\n";
    }
    var_dump(session_encode());
    var_dump(session_destroy());
    $iterator++;
};

echo "Done";
ob_end_flush();
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"*** Testing session_encode() : error functionality ***

-- Iteration 1 --
bool(true)

Warning: session_encode(): Skipping numeric key 0 in %s on line %d
bool(false)
bool(true)

-- Iteration 2 --
bool(true)

Warning: session_encode(): Skipping numeric key 1 in %s on line %d
bool(false)
bool(true)

-- Iteration 3 --
bool(true)

Warning: session_encode(): Skipping numeric key 12345 in %s on line %d
bool(false)
bool(true)

-- Iteration 4 --
bool(true)

Warning: session_encode(): Skipping numeric key -2345 in %s on line %d
bool(false)
bool(true)

-- Iteration 5 --
bool(true)
string(21) "|s:12:"Hello World!";"
bool(true)

-- Iteration 6 --
bool(true)
string(28) "Nothing|s:12:"Hello World!";"
bool(true)
Done"#,
    },
    Case {
        name: "session_encode_serialize",
        php: r#"<?php
ob_start();

ini_set('session.serialize_handler', 'php_serialize');
var_dump(session_start());
$_SESSION[-3] = 'foo';
$_SESSION[3] = 'bar';
$_SESSION['var'] = 123;
var_dump(session_encode());
session_write_close();

// Should finish without errors
echo 'Done'.PHP_EOL;
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#"bool(true)
string(51) "a:3:{i:-3;s:3:"foo";i:3;s:3:"bar";s:3:"var";i:123;}"
Done"#,
    },
    Case {
        name: "session_encode_variation1",
        php: r#"<?php

ob_start();

echo "*** Testing session_encode() : variation ***\n";

var_dump(session_encode());
var_dump(session_start());
var_dump(session_encode());
var_dump(session_write_close());
var_dump(session_encode());
var_dump(session_start());
var_dump(session_encode());
var_dump(session_destroy());
var_dump(session_encode());

echo "Done";
ob_end_flush();
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"*** Testing session_encode() : variation ***

Warning: session_encode(): Cannot encode non-existent session in %s on line %d
bool(false)
bool(true)
bool(false)
bool(true)
bool(false)
bool(true)
bool(false)
bool(true)

Warning: session_encode(): Cannot encode non-existent session in %s on line %d
bool(false)
Done"#,
    },
    Case {
        name: "session_encode_variation3",
        php: r#"<?php

ob_start();

echo "*** Testing session_encode() : variation ***\n";

var_dump(session_start());

$array = array(1,2,3);
$_SESSION["foo"] = &$array;
var_dump(session_encode());
var_dump(session_destroy());

echo "Done";
ob_end_flush();
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#"*** Testing session_encode() : variation ***
bool(true)
string(34) "foo|a:3:{i:0;i:1;i:1;i:2;i:2;i:3;}"
bool(true)
Done"#,
    },
    Case {
        name: "session_encode_variation6",
        php: r#"<?php

ob_start();

echo "*** Testing session_encode() : variation ***\n";

var_dump(session_start());
$_SESSION[] = 1234567890;
var_dump(session_encode());
var_dump(session_destroy());
var_dump(session_start());
$_SESSION[1234567890] = "Hello World!";
var_dump(session_encode());
var_dump(session_destroy());
var_dump(session_start());
$_SESSION[-1234567890] = 1234567890;
var_dump(session_encode());
var_dump(session_destroy());

echo "Done";
ob_end_flush();
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"*** Testing session_encode() : variation ***
bool(true)

Warning: session_encode(): Skipping numeric key 0 in %s on line %d
bool(false)
bool(true)
bool(true)

Warning: session_encode(): Skipping numeric key 1234567890 in %s on line %d
bool(false)
bool(true)
bool(true)

Warning: session_encode(): Skipping numeric key -1234567890 in %s on line %d
bool(false)
bool(true)
Done"#,
    },
    Case {
        name: "session_encode_variation7",
        php: r#"<?php

ob_start();

echo "*** Testing session_encode() : variation ***\n";

var_dump(session_start());
$_SESSION["foo"] = 1234567890;
$encoded = session_encode();
var_dump(base64_encode($encoded));
var_dump(session_destroy());

echo "Done";
ob_end_flush();
"#,
        ini: &[("session.serialize_handler", r#"php_binary"#)],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#"*** Testing session_encode() : variation ***
bool(true)
string(24) "A2Zvb2k6MTIzNDU2Nzg5MDs="
bool(true)
Done"#,
    },
    Case {
        name: "session_gc_basic",
        php: r#"<?php

ob_start();

echo "*** Testing session_gc() : basic functionality ***\n";

var_dump(session_gc());

var_dump(session_start());
var_dump(session_gc(), session_gc() >= -1);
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
        expect: r#"*** Testing session_gc() : basic functionality ***

Warning: session_gc(): Session cannot be garbage collected when there is no active session in %s on line %d
bool(false)
bool(true)
int(%d)
bool(true)
bool(true)
string(0) ""
Done"#,
    },
    Case {
        name: "session_gc_probability_ini",
        php: r#"<?php

$gc_settings = [
    [
        'gc_probability' => -1,
        'gc_divisor' => -1
    ],
    [
        'gc_probability' => -1,
        'gc_divisor' => 1
    ],
    [
        'gc_probability' => 1,
        'gc_divisor' => -1
    ],
    [
        'gc_probability' => 1,
        'gc_divisor' => 0
    ],
];

ob_start();
foreach($gc_settings as $gc_setting) {
try {
    session_start($gc_setting);
    session_write_close();
    } catch (Throwable $e) {
        echo $e::class, ': '. $e->getMessage(), "\n";
    }
}
ob_end_flush();
?>
Done
"#,
        ini: &[("session.gc_maxlifetime", r#"1"#)],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"Warning: session_start(): session.gc_probability must be greater than or equal to 0 in %s on line %d

Warning: session_start(): Setting option "gc_probability" failed in %s on line %d

Warning: session_start(): session.gc_divisor must be greater than 0 in %s on line %d

Warning: session_start(): Setting option "gc_divisor" failed in %s on line %d

Warning: session_start(): session.gc_probability must be greater than or equal to 0 in %s on line %d

Warning: session_start(): Setting option "gc_probability" failed in %s on line %d

Warning: session_start(): session.gc_divisor must be greater than 0 in %s on line %d

Warning: session_start(): Setting option "gc_divisor" failed in %s on line %d

Warning: session_start(): session.gc_divisor must be greater than 0 in %s on line %d

Warning: session_start(): Setting option "gc_divisor" failed in %s on line %d
Done"#,
    },
    Case {
        name: "session_save_path_basic",
        php: r#"<?php

ob_start();

echo "*** Testing session_save_path() : error functionality ***\n";

$directory = __DIR__;
var_dump(session_save_path());
var_dump(session_save_path($directory));
var_dump(session_save_path());

echo "Done";
ob_end_flush();
"#,
        ini: &[("session.gc_probability", r#"0"#), ("session.name", r#"PHPSESSID"#)],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"*** Testing session_save_path() : error functionality ***
string(0) ""
string(0) ""
string(%d) "%s"
Done"#,
    },
    Case {
        name: "session_save_path_variation3",
        php: r#"<?php

ob_start();

echo "*** Testing session_save_path() : variation ***\n";

ini_set("session.save_path", "/blah");
var_dump(session_save_path());
var_dump(session_start());
var_dump(session_save_path());
var_dump(session_destroy());
var_dump(session_save_path());

echo "Done";
ob_end_flush();
"#,
        ini: &[("session.save_handler", r#"files"#), ("session.gc_probability", r#"0"#)],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"*** Testing session_save_path() : variation ***
string(5) "/blah"

Warning: session_start(): open(%s, O_RDWR) failed: No such file or directory (2) in %s on line %d

Warning: session_start(): Failed to read session data: files (path: %sblah) in %s on line %d
bool(false)
string(5) "/blah"

Warning: session_destroy(): Trying to destroy uninitialized session in %s on line %d
bool(false)
string(5) "/blah"
Done"#,
    },
    // A `php_binary` key over 127 bytes is skipped before anything is numbered, so the object it
    // held is written under the next key instead of leaving a reference to nothing.
    Case {
        name: "binary_long_key_shared_object",
        php: r#"<?php
session_start();
$o = new stdClass;
$o->v = 1;
$_SESSION[str_repeat('k', 128)] = $o;
$_SESSION['ok'] = $o;
$_SESSION['again'] = $o;
$data = session_encode();
echo str_replace("\x02", '#', str_replace("\x05", '#', $data)), "\n";
var_dump(session_decode($data), $_SESSION['ok'] === $_SESSION['again']);
session_destroy();
"#,
        ini: &[("session.serialize_handler", r#"php_binary"#)],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#"#okO:8:"stdClass":1:{s:1:"v";i:1;}#againr:1;
bool(true)
bool(true)"#,
    },
    // A `Serializable` class writes what it likes. A private string that reads as a
    // back-reference to an earlier value comes back unchanged, next to a real reference.
    Case {
        name: "private_payload_like_a_reference",
        php: r#"<?php
class Own implements Serializable {
    public function __construct(public string $data = "") {}
    public function serialize() { return $this->data; }
    public function unserialize($data) { $this->data = $data; }
}
session_start();
$_SESSION['a'] = new stdClass;
$_SESSION['b'] = new Own("r:1;");
$_SESSION['c'] = $_SESSION['a'];
$_SESSION['d'] = new Own("a:1:{i:0;R:1;}");
$data = session_encode();
echo $data, "\n";
var_dump(session_decode($data), $_SESSION['b']->data, $_SESSION['d']->data, $_SESSION['a'] === $_SESSION['c']);
session_destroy();
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#"a|O:8:"stdClass":0:{}b|C:3:"Own":4:{r:1;}c|r:1;d|C:3:"Own":14:{a:1:{i:0;R:1;}}
bool(true)
string(4) "r:1;"
string(14) "a:1:{i:0;R:1;}"
bool(true)"#,
    },
];
