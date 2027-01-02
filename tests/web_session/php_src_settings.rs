//! Purpose:
//! php-src's tests of names, IDs, cookies, cache headers and session directives.
//!
//! Called from:
//! - `super::run`, which compiles every case of one list into one program.
//!
//! Key details:
//! - Derived from php-src 8.5.10 `ext/session/tests` (PHP License 3.01) and kept inline; `name` is
//!   the php-src test. Classes and functions two cases both declare carry another last character.

use super::Case;

/// The cases, in the order the server answers them.
pub(super) const SETTINGS: &[Case] = &[
    Case {
        name: "bug51338",
        php: r#"<?php
session_start();
print_r(ob_list_handlers());
"#,
        ini: &[("session.use_only_cookies", r#"1"#), ("session.use_trans_sid", r#"1"#)],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#"Array
(
)"#,
    },
    Case {
        name: "bug66481",
        php: r#"<?php
ob_start();

var_dump(session_name("foo"));
var_dump(session_name("bar"));
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#"string(9) "PHPSESSID"
string(3) "foo""#,
    },
    Case {
        name: "bug66827",
        php: r#"<?php
$_COOKIE[session_name()] = array();
session_start();
echo 'OK';
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#"OK"#,
    },
    Case {
        name: "bug73100",
        php: r#"<?php
ob_start();
var_dump(session_start());
session_module_name("user");
var_dump(session_destroy());

try {
    session_module_name("user");
} catch (\ValueError $e) {
    echo $e->getMessage() . \PHP_EOL;
}
?>
===DONE===
"#,
        ini: &[("session.save_handler", r#"files"#)],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"bool(true)

Warning: session_module_name(): Session save handler module cannot be changed when a session is active (started from %s on line %d) in %s on line %d
bool(true)
session_module_name(): Argument #1 ($module) cannot be "user"
===DONE==="#,
    },
    Case {
        name: "bug74514",
        php: r#"<?php
/*
CLI ignores HTTP headers at all, i.e. does not output any HTTP headers,
but it still uses SG(headers_sent).

CLI works as Web server, so SG(headers_sent) cannot be ignored nor changed.
Therefore, once HTTP header is considered as sent, these functions emits
'headers already sent' errors if they try to set new values.

Older PHPs(<7.2) did not care about this misuse on Web SAPI.
*/
var_dump(session_name('foo'));
var_dump(session_name());
var_dump(session_module_name());
var_dump(session_save_path());
var_dump(session_cache_limiter());
var_dump(session_cache_expire());
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"string(%d) "%S"
string(%d) "%S"
string(%d) "%S"
string(%d) "%S"
string(%d) "%S"
int(%d)"#,
    },
    Case {
        name: "bug74541",
        php: r#"<?php
$r = new ReflectionFunction('session_start');
var_dump($r->getNumberOfParameters());
var_dump($r->getNumberOfRequiredParameters());
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#"int(1)
int(0)"#,
    },
    Case {
        name: "bug74892",
        php: r##"<?php
ob_start();
ini_set('session.trans_sid_hosts','php.net'); // This value cannot be set in the INI file
session_id('sessionidhere');
session_start();

?>
<p><a href="index.php">Click This Anchor Tag!</a></p>
<p><a href="index.php#place">External link with anchor</a></p>
<p><a href="http://php.net#foo">External link with anchor 2</a></p>
<p><a href="#place">Internal link</a></p>
"##,
        ini: &[("session.use_cookies", r#"0"#), ("session.use_only_cookies", r#"0"#), ("session.use_trans_sid", r#"1"#)],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r##"Deprecated: ini_set(): Usage of session.trans_sid_hosts INI setting is deprecated in %s on line 3
<p><a href="index.php?PHPSESSID=sessionidhere">Click This Anchor Tag!</a></p>
<p><a href="index.php?PHPSESSID=sessionidhere#place">External link with anchor</a></p>
<p><a href="http://php.net?PHPSESSID=sessionidhere#foo">External link with anchor 2</a></p>
<p><a href="#place">Internal link</a></p>"##,
    },
    Case {
        name: "bug74936",
        php: r#"<?php

session_start();
var_dump(session_cache_expire());
var_dump(session_cache_limiter());
var_dump(session_save_path());
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"int(%d)
string(%d) "%S"
string(%d) "%S""#,
    },
    Case {
        name: "bug74941",
        php: r#"<?php

ini_set('session.use_cookies', false);
ini_set('session.cache_limiter', false);

echo ".\n";

session_id('BUG74941');
var_dump(session_start());
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#".
bool(true)"#,
    },
    Case {
        name: "deprecations",
        php: r#"<?php

ob_start();

// Expecting deprecation here
ini_set("session.use_only_cookies", "0");
// Expecting no deprecation
ini_set("session.use_only_cookies", "1");

// Expecting deprecation here
ini_set("session.use_trans_sid", "1");
// Expecting no deprecation
ini_set("session.use_trans_sid", "0");

// Expecting deprecation here
ini_set("session.trans_sid_tags", "a=href");
// Expecting no deprecation (default value)
ini_set("session.trans_sid_tags", "a=href,area=href,frame=src,form=");

// Expecting deprecation here
ini_set("session.trans_sid_hosts", "php.net");
// Expecting no deprecation (default value)
ini_set("session.trans_sid_hosts", "");

// Expecting deprecation here
ini_set("session.referer_check", "php.net");
// Expecting no deprecation (default value)
ini_set("session.referer_check", "");

// Setting deprecated values directly in session_start()
// Expecting deprecation here
session_start([ 'use_cookies' => '0', 'use_only_cookies' => '0', 'use_trans_sid' => '1']);

echo SID;
"#,
        ini: &[("session.use_cookies", r#"0"#), ("session.use_only_cookies", r#"1"#), ("session.use_trans_sid", r#"0"#)],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"Deprecated: ini_set(): Disabling session.use_only_cookies INI setting is deprecated in %s on line 6

Deprecated: ini_set(): Enabling session.use_trans_sid INI setting is deprecated in %s on line 11

Deprecated: ini_set(): Usage of session.trans_sid_tags INI setting is deprecated in %s on line 16

Deprecated: ini_set(): Usage of session.trans_sid_hosts INI setting is deprecated in %s on line 21

Deprecated: ini_set(): Usage of session.referer_check INI setting is deprecated in %s on line 26

Deprecated: session_start(): Disabling session.use_only_cookies INI setting is deprecated in %s on line 32

Deprecated: session_start(): Enabling session.use_trans_sid INI setting is deprecated in %s on line 32

Deprecated: Constant SID is deprecated since 8.4, as GET/POST sessions were deprecated in %s on line %d
PHPSESSID=%s"#,
    },
    Case {
        name: "gh_16372",
        php: r#"<?php

header("X-PHP-Test: test");

echo "Sent headers\n";

session_start();
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"Sent headers

Warning: session_start(): Session cannot be started after headers have already been sent (sent from %s on line %d) in %s on line %d"#,
    },
    Case {
        name: "gh16385",
        php: r#"<?php
var_dump(session_set_cookie_params(3600, "/foo"));
"#,
        ini: &[("session.use_cookies", r#"0"#)],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"Warning: session_set_cookie_params(): Session cookies cannot be used when session.use_cookies is disabled in %s on line %d
bool(false)"#,
    },
    Case {
        name: "gh17541",
        php: r#"<?php
function errorHandler($errorNumber, $errorMessage, $fileName, $lineNumber) {
    // Destroy session while emitting warning from the bogus session name in session_start
    session_destroy();
}

set_error_handler('errorHandler');

ob_start();
var_dump(session_name("\t"));
var_dump(session_start());
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"Warning: session_destroy(): Trying to destroy uninitialized session in %s on line %d
string(9) "PHPSESSID"
bool(true)"#,
    },
    Case {
        name: "rfc1867_invalid_settings",
        php: r#"<?php
var_dump(ini_get("session.upload_progress.freq"));
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"string(%d) "1%""#,
    },
    Case {
        name: "rfc1867_invalid_settings_2",
        php: r#"<?php
var_dump(ini_get("session.upload_progress.freq"));
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"string(%d) "1%""#,
    },
    Case {
        name: "session_cache_expire_basic",
        php: r#"<?php

ob_start();

echo "*** Testing session_cache_expire() : basic functionality ***\n";

var_dump(session_cache_expire());
var_dump(session_cache_expire(1234567890));
var_dump(session_cache_expire(180));
var_dump(session_start());
var_dump(session_cache_expire());
var_dump(session_destroy());
var_dump(session_cache_expire());

echo "Done";
ob_end_flush();
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#"*** Testing session_cache_expire() : basic functionality ***
int(180)
int(180)
int(1234567890)
bool(true)
int(180)
bool(true)
int(180)
Done"#,
    },
    Case {
        name: "session_cache_expire_variation1",
        php: r#"<?php

ob_start();

echo "*** Testing session_cache_expire() : variation ***\n";

var_dump(session_cache_expire());
var_dump(session_cache_expire(1234567890));
var_dump(session_cache_expire(180));
var_dump(session_start());
var_dump(session_cache_expire());
var_dump(session_destroy());
var_dump(session_cache_expire());

echo "Done";
ob_end_flush();
"#,
        ini: &[("session.cache_expire", r#"360"#)],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#"*** Testing session_cache_expire() : variation ***
int(360)
int(360)
int(1234567890)
bool(true)
int(180)
bool(true)
int(180)
Done"#,
    },
    Case {
        name: "session_cache_expire_variation2",
        php: r#"<?php

ob_start();

echo "*** Testing session_cache_expire() : variation ***\n";

ini_set("session.cache_expire", 360);
var_dump(session_cache_expire());
var_dump(session_cache_expire(1234567890));
var_dump(session_cache_expire(180));
var_dump(session_start());
var_dump(session_cache_expire());
var_dump(session_destroy());
var_dump(session_cache_expire());

echo "Done";
ob_end_flush();
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#"*** Testing session_cache_expire() : variation ***
int(360)
int(360)
int(1234567890)
bool(true)
int(180)
bool(true)
int(180)
Done"#,
    },
    Case {
        name: "session_cache_expire_variation3",
        php: r#"<?php

ob_start();

echo "*** Testing session_cache_expire() : variation ***\n";

var_dump(ini_get("session.cache_expire"));
var_dump(session_cache_expire());
var_dump(ini_get("session.cache_expire"));
var_dump(session_cache_expire(1234567890));
var_dump(ini_get("session.cache_expire"));
var_dump(session_start());
var_dump(session_cache_expire());
var_dump(ini_get("session.cache_expire"));
var_dump(session_destroy());
var_dump(session_cache_expire());
var_dump(ini_get("session.cache_expire"));

echo "Done";
ob_end_flush();
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#"*** Testing session_cache_expire() : variation ***
string(3) "180"
int(180)
string(3) "180"
int(180)
string(10) "1234567890"
bool(true)
int(1234567890)
string(10) "1234567890"
bool(true)
int(1234567890)
string(10) "1234567890"
Done"#,
    },
    Case {
        name: "session_cache_limiter_basic",
        php: r#"<?php

ob_start();

echo "*** Testing session_cache_limiter() : basic functionality ***\n";

var_dump(session_cache_limiter());
var_dump(session_cache_limiter("public"));
var_dump(session_cache_limiter());
var_dump(session_start());
var_dump(session_destroy());

var_dump(session_cache_limiter());
var_dump(session_cache_limiter("private"));
var_dump(session_cache_limiter());
var_dump(session_start());
var_dump(session_destroy());

var_dump(session_cache_limiter());
var_dump(session_cache_limiter("nocache"));
var_dump(session_cache_limiter());
var_dump(session_start());
var_dump(session_destroy());

var_dump(session_cache_limiter());
var_dump(session_cache_limiter("private_no_expire"));
var_dump(session_cache_limiter());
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
        expect: r#"*** Testing session_cache_limiter() : basic functionality ***
string(7) "nocache"
string(7) "nocache"
string(6) "public"
bool(true)
bool(true)
string(6) "public"
string(6) "public"
string(7) "private"
bool(true)
bool(true)
string(7) "private"
string(7) "private"
string(7) "nocache"
bool(true)
bool(true)
string(7) "nocache"
string(7) "nocache"
string(17) "private_no_expire"
bool(true)
bool(true)
Done"#,
    },
    Case {
        name: "session_cache_limiter_variation1",
        php: r#"<?php

ob_start();

echo "*** Testing session_cache_limiter() : variation ***\n";

var_dump(session_cache_limiter());
var_dump(session_start());
var_dump(session_cache_limiter());
var_dump(session_cache_limiter("public"));
var_dump(session_cache_limiter());
var_dump(session_destroy());
var_dump(session_cache_limiter());

echo "Done";
ob_end_flush();
"#,
        ini: &[("session.cache_limiter", r#"nocache"#)],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"*** Testing session_cache_limiter() : variation ***
string(7) "nocache"
bool(true)
string(7) "nocache"

Warning: session_cache_limiter(): Session cache limiter cannot be changed when a session is active (started from %s on line %d) in %s on line %d
bool(false)
string(7) "nocache"
bool(true)
string(7) "nocache"
Done"#,
    },
    Case {
        name: "session_cache_limiter_variation2",
        php: r#"<?php

ob_start();

echo "*** Testing session_cache_limiter() : variation ***\n";

ini_set("session.cache_limiter", "nocache");
var_dump(session_cache_limiter());
var_dump(session_start());
var_dump(session_cache_limiter());
var_dump(session_cache_limiter("public"));
var_dump(session_cache_limiter());
var_dump(session_destroy());
var_dump(session_cache_limiter());

echo "Done";
ob_end_flush();
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"*** Testing session_cache_limiter() : variation ***
string(7) "nocache"
bool(true)
string(7) "nocache"

Warning: session_cache_limiter(): Session cache limiter cannot be changed when a session is active (started from %s on line %d) in %s on line %d
bool(false)
string(7) "nocache"
bool(true)
string(7) "nocache"
Done"#,
    },
    Case {
        name: "session_cache_limiter_variation3",
        php: r#"<?php

ob_start();

echo "*** Testing session_cache_limiter() : variation ***\n";

var_dump(ini_get("session.cache_limiter"));
var_dump(session_start());
var_dump(ini_get("session.cache_limiter"));
var_dump(session_cache_limiter("public"));
var_dump(ini_get("session.cache_limiter"));
var_dump(session_destroy());
var_dump(ini_get("session.cache_limiter"));

echo "Done";
ob_end_flush();
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"*** Testing session_cache_limiter() : variation ***
string(7) "nocache"
bool(true)
string(7) "nocache"

Warning: session_cache_limiter(): Session cache limiter cannot be changed when a session is active (started from %s on line %d) in %s on line %d
bool(false)
string(7) "nocache"
bool(true)
string(7) "nocache"
Done"#,
    },
    Case {
        name: "session_create_id_basic",
        php: r#"<?php

ob_start();

echo "*** Testing session_create_id() : basic functionality ***\n";

// No session
var_dump(session_create_id());
var_dump(session_create_id(''));
var_dump(session_create_id(','));
var_dump(session_create_id('-'));
var_dump(session_create_id('0123456789'));
var_dump(session_create_id('ABCD'));

ini_set('session.use_strict_mode', true);
$sid = session_create_id('XYZ');
var_dump($sid);
var_dump(session_id($sid));
session_start();
var_dump(session_id());
var_dump(session_id() === $sid);
session_destroy();

ini_set('session.use_strict_mode', false);
$sid = session_create_id('XYZ');
var_dump($sid);
var_dump(session_id($sid));
session_start();
var_dump(session_id());
var_dump(session_id() === $sid);
session_destroy();

echo "Done";
ob_end_flush();
"#,
        ini: &[("session.save_handler", r#"files"#), ("session.sid_length", r#"32"#)],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"*** Testing session_create_id() : basic functionality ***
string(32) "%s"
string(32) "%s"
string(33) ",%s"
string(33) "-%s"
string(42) "0123456789%s"
string(36) "ABCD%s"
string(35) "XYZ%s"
string(0) ""
string(32) "%s"
bool(false)
string(35) "XYZ%s"
string(0) ""
string(35) "XYZ%s"
bool(true)
Done"#,
    },
    Case {
        name: "session_create_id_invalid_prefix",
        php: r#"<?php

var_dump(session_create_id('_'));
var_dump(session_create_id('%'));

try {
    var_dump(session_create_id('ABTgdPs68S3M4HMaqKwj33TzqLMv5PHpWQxJbfpeogEhrJRY7o9f33pKLCmhf0tXCtoBkIu0yxXYCSHfJhPd2miPUW4MIpd91dnEiOwWDfaBnfdJZOwgvgmYLSfDGaebqmnCAoyuzlcq2j59nNRhccgJIkr9ytY3RwFTTXszpcjpx6mlJuG9GksKAhPsnnaEwSEb0eFyqvn80gYI2roKSjaFSmJxg0xgXuCF4csMo8DxiSvovho5QTKx5u7h8VyQL'));
} catch (Throwable $e) {
    echo $e::class . ': ' . $e->getMessage() . "\n";
}

try {
    var_dump(session_create_id("AB\0CD"));
} catch (Throwable $e) {
    echo $e::class . ': ' . $e->getMessage() . "\n";
}

?>
Done
"#,
        ini: &[("session.save_handler", r#"files"#), ("session.sid_length", r#"32"#)],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"Warning: session_create_id(): Prefix cannot contain special characters. Only the A-Z, a-z, 0-9, "-", and "," characters are allowed in %s on line %d
bool(false)

Warning: session_create_id(): Prefix cannot contain special characters. Only the A-Z, a-z, 0-9, "-", and "," characters are allowed in %s on line %d
bool(false)
ValueError: session_create_id(): Argument #1 ($prefix) cannot be longer than 256 characters
ValueError: session_create_id(): Argument #1 ($prefix) must not contain any null bytes
Done"#,
    },
    Case {
        name: "session_get_cookie_params_basic",
        php: r#"<?php

ob_start();

echo "*** Testing session_get_cookie_params() : basic functionality ***\n";

var_dump(session_get_cookie_params());
var_dump(session_set_cookie_params(3600, "/path", "blah", FALSE, FALSE));
var_dump(session_get_cookie_params());
var_dump(session_set_cookie_params(1234567890, "/guff", "foo", TRUE, TRUE));
var_dump(session_get_cookie_params());
var_dump(session_set_cookie_params([
  "lifetime" => 123,
  "path" => "/bar",
  "domain" => "baz",
  "secure" => FALSE,
  "httponly" => FALSE,
  "samesite" => "please"]));
var_dump(session_get_cookie_params());
var_dump(session_set_cookie_params([
  "secure" => TRUE,
  "partitioned" => TRUE]));
var_dump(session_get_cookie_params());

echo "Done";
ob_end_flush();
"#,
        ini: &[("session.cookie_lifetime", r#"0"#), ("session.cookie_path", r#"/"#), ("session.cookie_secure", r#"0"#), ("session.cookie_partitioned", r#"0"#), ("session.cookie_httponly", r#"0"#)],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"*** Testing session_get_cookie_params() : basic functionality ***
array(7) {
  ["lifetime"]=>
  int(0)
  ["path"]=>
  string(1) "/"
  ["domain"]=>
  string(0) ""
  ["secure"]=>
  bool(false)
  ["partitioned"]=>
  bool(false)
  ["httponly"]=>
  bool(false)
  ["samesite"]=>
  string(0) ""
}
bool(true)
array(7) {
  ["lifetime"]=>
  int(3600)
  ["path"]=>
  string(5) "/path"
  ["domain"]=>
  string(4) "blah"
  ["secure"]=>
  bool(false)
  ["partitioned"]=>
  bool(false)
  ["httponly"]=>
  bool(false)
  ["samesite"]=>
  string(0) ""
}
bool(true)
array(7) {
  ["lifetime"]=>
  int(%d)
  ["path"]=>
  string(5) "/guff"
  ["domain"]=>
  string(3) "foo"
  ["secure"]=>
  bool(true)
  ["partitioned"]=>
  bool(false)
  ["httponly"]=>
  bool(true)
  ["samesite"]=>
  string(0) ""
}
bool(true)
array(7) {
  ["lifetime"]=>
  int(123)
  ["path"]=>
  string(4) "/bar"
  ["domain"]=>
  string(3) "baz"
  ["secure"]=>
  bool(false)
  ["partitioned"]=>
  bool(false)
  ["httponly"]=>
  bool(false)
  ["samesite"]=>
  string(6) "please"
}
bool(true)
array(7) {
  ["lifetime"]=>
  int(123)
  ["path"]=>
  string(4) "/bar"
  ["domain"]=>
  string(3) "baz"
  ["secure"]=>
  bool(true)
  ["partitioned"]=>
  bool(true)
  ["httponly"]=>
  bool(false)
  ["samesite"]=>
  string(6) "please"
}
Done"#,
    },
    Case {
        name: "session_get_cookie_params_variation1",
        php: r#"<?php

ob_start();

echo "*** Testing session_get_cookie_params() : variation ***\n";

var_dump(session_get_cookie_params());
ini_set("session.cookie_lifetime", 3600);
var_dump(session_get_cookie_params());
ini_set("session.cookie_path", "/path");
var_dump(session_get_cookie_params());
ini_set("session.cookie_domain", "foo");
var_dump(session_get_cookie_params());
ini_set("session.cookie_secure", TRUE);
var_dump(session_get_cookie_params());
ini_set("session.cookie_httponly", TRUE);
var_dump(session_get_cookie_params());
ini_set("session.cookie_samesite", "foo");
var_dump(session_get_cookie_params());
ini_set("session.cookie_partitioned", TRUE);
var_dump(session_get_cookie_params());

echo "Done";
ob_end_flush();
"#,
        ini: &[("session.cookie_lifetime", r#"0"#), ("session.cookie_path", r#"/"#), ("session.cookie_secure", r#"0"#), ("session.cookie_partitioned", r#"0"#), ("session.cookie_httponly", r#"0"#)],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#"*** Testing session_get_cookie_params() : variation ***
array(7) {
  ["lifetime"]=>
  int(0)
  ["path"]=>
  string(1) "/"
  ["domain"]=>
  string(0) ""
  ["secure"]=>
  bool(false)
  ["partitioned"]=>
  bool(false)
  ["httponly"]=>
  bool(false)
  ["samesite"]=>
  string(0) ""
}
array(7) {
  ["lifetime"]=>
  int(3600)
  ["path"]=>
  string(1) "/"
  ["domain"]=>
  string(0) ""
  ["secure"]=>
  bool(false)
  ["partitioned"]=>
  bool(false)
  ["httponly"]=>
  bool(false)
  ["samesite"]=>
  string(0) ""
}
array(7) {
  ["lifetime"]=>
  int(3600)
  ["path"]=>
  string(5) "/path"
  ["domain"]=>
  string(0) ""
  ["secure"]=>
  bool(false)
  ["partitioned"]=>
  bool(false)
  ["httponly"]=>
  bool(false)
  ["samesite"]=>
  string(0) ""
}
array(7) {
  ["lifetime"]=>
  int(3600)
  ["path"]=>
  string(5) "/path"
  ["domain"]=>
  string(3) "foo"
  ["secure"]=>
  bool(false)
  ["partitioned"]=>
  bool(false)
  ["httponly"]=>
  bool(false)
  ["samesite"]=>
  string(0) ""
}
array(7) {
  ["lifetime"]=>
  int(3600)
  ["path"]=>
  string(5) "/path"
  ["domain"]=>
  string(3) "foo"
  ["secure"]=>
  bool(true)
  ["partitioned"]=>
  bool(false)
  ["httponly"]=>
  bool(false)
  ["samesite"]=>
  string(0) ""
}
array(7) {
  ["lifetime"]=>
  int(3600)
  ["path"]=>
  string(5) "/path"
  ["domain"]=>
  string(3) "foo"
  ["secure"]=>
  bool(true)
  ["partitioned"]=>
  bool(false)
  ["httponly"]=>
  bool(true)
  ["samesite"]=>
  string(0) ""
}
array(7) {
  ["lifetime"]=>
  int(3600)
  ["path"]=>
  string(5) "/path"
  ["domain"]=>
  string(3) "foo"
  ["secure"]=>
  bool(true)
  ["partitioned"]=>
  bool(false)
  ["httponly"]=>
  bool(true)
  ["samesite"]=>
  string(3) "foo"
}
array(7) {
  ["lifetime"]=>
  int(3600)
  ["path"]=>
  string(5) "/path"
  ["domain"]=>
  string(3) "foo"
  ["secure"]=>
  bool(true)
  ["partitioned"]=>
  bool(true)
  ["httponly"]=>
  bool(true)
  ["samesite"]=>
  string(3) "foo"
}
Done"#,
    },
    Case {
        name: "session_id_basic",
        php: r#"<?php

ob_start();

echo "*** Testing session_id() : basic functionality ***\n";

var_dump(session_id());
var_dump(session_id("test"));
var_dump(session_id());
var_dump(session_id("1234567890"));
var_dump(session_id());
// Turn off strice mode, since it does not allow uninitialized session ID
ini_set('session.use_strict_mode',false);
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
        exact: true,
        expect: r#"*** Testing session_id() : basic functionality ***
string(0) ""
string(0) ""
string(4) "test"
string(4) "test"
string(10) "1234567890"
bool(true)
string(10) "1234567890"
bool(true)
string(0) ""
Done"#,
    },
    Case {
        name: "session_id_basic2",
        php: r#"<?php

ob_start();

echo "*** Testing session_id() : basic functionality ***\n";

ini_set('session.sid_bits_per_character', 6);
ini_set('session.sid_length', 120);
session_start();
var_dump(session_id());
session_commit();

ini_set('session.sid_bits_per_character', 4);
ini_set('session.sid_length', 22);
session_start();
session_regenerate_id();
var_dump(session_id());
session_commit();

echo "Done";
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"*** Testing session_id() : basic functionality ***

Deprecated: ini_set(): session.sid_bits_per_character INI setting is deprecated in %s on line %d

Deprecated: ini_set(): session.sid_length INI setting is deprecated in %s on line %d
string(120) "%s"

Deprecated: ini_set(): session.sid_length INI setting is deprecated in %s on line %d
string(22) "%s"
Done"#,
    },
    Case {
        name: "session_id_error2",
        php: r#"<?php

ob_start();

echo "*** Testing session_id() : error functionality ***\n";

var_dump(session_id("test"));
var_dump(session_id());
var_dump(session_id("1234567890"));
var_dump(session_id());
var_dump(session_start());
var_dump(session_id("1234567890"));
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
        expect: r#"*** Testing session_id() : error functionality ***
string(0) ""
string(4) "test"
string(4) "test"
string(10) "1234567890"
bool(true)

Warning: session_id(): Session ID cannot be changed when a session is active (started from %s on line %d) in %s on line %d
bool(false)
bool(true)
string(0) ""
Done"#,
    },
    Case {
        name: "session_ini_set",
        php: r#"<?php
ob_start();

/*
 * Prototype : string ini_set(string $name, string $value)
 * Description : Set session ini
 * Source code : ext/session/session.c
 */

echo "*** Testing ini_set() for session ini: basic functionality ***\n";

var_dump(ini_set("session.save_path", ""));
var_dump(ini_set("session.name", "PHPSESSID"));
var_dump(ini_set("session.save_handler", "files"));
var_dump(ini_set("session.auto_start", "0"));
var_dump(ini_set("session.gc_probability", "1"));
var_dump(ini_set("session.gc_divisor", "100"));
var_dump(ini_set("session.gc_maxlifetime", "1440"));
var_dump(ini_set("session.serialize_handler", "php"));
var_dump(ini_set("session.cookie_path", "/"));
var_dump(ini_set("session.cookie_domain", ""));
var_dump(ini_set("session.cookie_secure", "0"));
var_dump(ini_set("session.cookie_httponly", "0"));
var_dump(ini_set("session.use_cookies", "1"));
var_dump(ini_set("session.use_only_cookies", "1"));
var_dump(ini_set("session.use_strict_mode", "0"));
var_dump(ini_set("session.referer_check", ""));
var_dump(ini_set("session.cache_limiter", "nocache"));
var_dump(ini_set("session.cache_expire", "180"));
var_dump(ini_set("session.use_trans_sid", "0"));
var_dump(ini_set("session.sid_length", "32"));
var_dump(ini_set("session.sid_bits_per_character", "4"));
var_dump(ini_set("session.lazy_write", "1"));

session_start();
var_dump("session started");

var_dump(ini_set("session.save_path", ""));
var_dump(ini_set("session.name", "PHPSESSID"));
var_dump(ini_set("session.save_handler", "files"));
var_dump(ini_set("session.auto_start", "0"));
var_dump(ini_set("session.gc_probability", "1"));
var_dump(ini_set("session.gc_divisor", "100"));
var_dump(ini_set("session.gc_maxlifetime", "1440"));
var_dump(ini_set("session.serialize_handler", "php"));
var_dump(ini_set("session.cookie_path", "/"));
var_dump(ini_set("session.cookie_domain", ""));
var_dump(ini_set("session.cookie_secure", "0"));
var_dump(ini_set("session.cookie_httponly", "0"));
var_dump(ini_set("session.use_cookies", "1"));
var_dump(ini_set("session.use_only_cookies", "1"));
var_dump(ini_set("session.use_strict_mode", "0"));
var_dump(ini_set("session.referer_check", ""));
var_dump(ini_set("session.cache_limiter", "nocache"));
var_dump(ini_set("session.cache_expire", "180"));
var_dump(ini_set("session.use_trans_sid", "0"));
var_dump(ini_set("session.sid_length", "32"));
var_dump(ini_set("session.sid_bits_per_character", "4"));
var_dump(ini_set("session.lazy_write", "1"));


echo "Done";
ob_end_flush();
"#,
        ini: &[("session.name", r#"PHPSESSID"#), ("session.save_handler", r#"files"#), ("session.gc_probability", r#"1"#), ("session.gc_divisor", r#"100"#), ("session.gc_maxlifetime", r#"1440"#), ("session.serialize_handler", r#"php"#), ("session.cookie_path", r#"/"#), ("session.cookie_secure", r#"0"#), ("session.cookie_httponly", r#"0"#), ("session.use_cookies", r#"1"#), ("session.use_only_cookies", r#"1"#), ("session.use_strict_mode", r#"0"#), ("session.cache_limiter", r#"nocache"#), ("session.cache_expire", r#"180"#), ("session.use_trans_sid", r#"0"#), ("session.sid_length", r#"32"#), ("session.sid_bits_per_character", r#"4"#), ("session.lazy_write", r#"1"#)],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"*** Testing ini_set() for session ini: basic functionality ***
string(0) ""
string(9) "PHPSESSID"
string(5) "files"
bool(false)
string(1) "1"
string(3) "100"
string(4) "1440"
string(3) "php"
string(1) "/"
string(0) ""
string(1) "0"
string(1) "0"
string(1) "1"
string(1) "1"
string(1) "0"
string(0) ""
string(7) "nocache"
string(3) "180"
string(1) "0"
string(2) "32"
string(1) "4"
string(1) "1"
string(15) "session started"

Warning: ini_set(): Session ini settings cannot be changed when a session is active (started from %s on line %d) in %s on line %d
bool(false)

Warning: ini_set(): Session ini settings cannot be changed when a session is active (started from %s on line %d) in %s on line %d
bool(false)

Warning: ini_set(): Session ini settings cannot be changed when a session is active (started from %s on line %d) in %s on line %d
bool(false)
bool(false)

Warning: ini_set(): Session ini settings cannot be changed when a session is active (started from %s on line %d) in %s on line %d
bool(false)

Warning: ini_set(): Session ini settings cannot be changed when a session is active (started from %s on line %d) in %s on line %d
bool(false)

Warning: ini_set(): Session ini settings cannot be changed when a session is active (started from %s on line %d) in %s on line %d
bool(false)

Warning: ini_set(): Session ini settings cannot be changed when a session is active (started from %s on line %d) in %s on line %d
bool(false)

Warning: ini_set(): Session ini settings cannot be changed when a session is active (started from %s on line %d) in %s on line %d
bool(false)

Warning: ini_set(): Session ini settings cannot be changed when a session is active (started from %s on line %d) in %s on line %d
bool(false)

Warning: ini_set(): Session ini settings cannot be changed when a session is active (started from %s on line %d) in %s on line %d
bool(false)

Warning: ini_set(): Session ini settings cannot be changed when a session is active (started from %s on line %d) in %s on line %d
bool(false)

Warning: ini_set(): Session ini settings cannot be changed when a session is active (started from %s on line %d) in %s on line %d
bool(false)

Warning: ini_set(): Session ini settings cannot be changed when a session is active (started from %s on line %d) in %s on line %d
bool(false)

Warning: ini_set(): Session ini settings cannot be changed when a session is active (started from %s on line %d) in %s on line %d
bool(false)

Warning: ini_set(): Session ini settings cannot be changed when a session is active (started from %s on line %d) in %s on line %d
bool(false)

Warning: ini_set(): Session ini settings cannot be changed when a session is active (started from %s on line %d) in %s on line %d
bool(false)

Warning: ini_set(): Session ini settings cannot be changed when a session is active (started from %s on line %d) in %s on line %d
bool(false)

Warning: ini_set(): Session ini settings cannot be changed when a session is active (started from %s on line %d) in %s on line %d
bool(false)

Warning: ini_set(): Session ini settings cannot be changed when a session is active (started from %s on line %d) in %s on line %d
bool(false)

Warning: ini_set(): Session ini settings cannot be changed when a session is active (started from %s on line %d) in %s on line %d
bool(false)

Warning: ini_set(): Session ini settings cannot be changed when a session is active (started from %s on line %d) in %s on line %d
bool(false)
Done"#,
    },
    Case {
        name: "session_module_name_basic",
        php: r#"<?php

ob_start();

echo "*** Testing session_module_name() : basic functionality ***\n";
var_dump(session_module_name("files"));
var_dump(session_module_name());
var_dump(session_start());
var_dump(session_module_name());
var_dump(session_destroy());
var_dump(session_module_name());

echo "Done";
ob_end_flush();
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"*** Testing session_module_name() : basic functionality ***
string(%d) "%s"
string(5) "files"
bool(true)
string(5) "files"
bool(true)
string(5) "files"
Done"#,
    },
    Case {
        name: "session_module_name_variation1",
        php: r#"<?php

ob_start();

echo "*** Testing session_module_name() : variation ***\n";
var_dump(session_module_name("blah"));
var_dump(session_start());
var_dump(session_module_name());
var_dump(session_destroy());
var_dump(session_module_name());

echo "Done";
ob_end_flush();
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"*** Testing session_module_name() : variation ***

Warning: session_module_name(): Session handler module "blah" cannot be found in %s on line %d
bool(false)
bool(true)
string(%d) "%s"
bool(true)
string(%d) "%s"
Done"#,
    },
    Case {
        name: "session_name_basic",
        php: r#"<?php

ob_start();

echo "*** Testing session_name() : error functionality ***\n";

var_dump(session_name());
var_dump(session_name("blah"));
var_dump(session_start());
var_dump(session_name());
var_dump(session_destroy());
var_dump(session_name());

echo "Done";
ob_end_flush();
"#,
        ini: &[("session.name", r#"PHPSESSID"#), ("session.save_handler", r#"files"#)],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#"*** Testing session_name() : error functionality ***
string(9) "PHPSESSID"
string(9) "PHPSESSID"
bool(true)
string(4) "blah"
bool(true)
string(4) "blah"
Done"#,
    },
    Case {
        name: "session_name_variation1",
        php: r#"<?php

ob_start();

echo "*** Testing session_name() : variation ***\n";

var_dump(session_name("\t"));
var_dump(session_start());
var_dump(session_name());
var_dump(session_destroy());
var_dump(session_name());

var_dump(session_name(""));
var_dump(session_start());
var_dump(session_name());
var_dump(session_destroy());
var_dump(session_name());

echo "Done";
ob_end_flush();
"#,
        ini: &[("session.name", r#"PHPSESSID"#), ("session.save_handler", r#"files"#)],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"*** Testing session_name() : variation ***

Warning: session_name(): session.name "	" must not be numeric, empty, contain null bytes or any of the following characters "=,;.[ \t\r\n\013\014" in %s on line %d
string(9) "PHPSESSID"
bool(true)
string(9) "PHPSESSID"
bool(true)
string(9) "PHPSESSID"

Warning: session_name(): session.name "" must not be numeric, empty, contain null bytes or any of the following characters "=,;.[ \t\r\n\013\014" in %s on line %d
string(9) "PHPSESSID"
bool(true)
string(9) "PHPSESSID"
bool(true)
string(9) "PHPSESSID"
Done"#,
    },
    Case {
        name: "session_name_variation2",
        php: r#"<?php

ob_start();

echo "*** Testing session_name() : variation ***\n";

var_dump(session_name());
var_dump(session_name("blah"));
var_dump(session_start());
var_dump(session_name());
var_dump(session_destroy());
var_dump(session_name());

echo "Done";
ob_end_flush();
"#,
        ini: &[("session.name", r#"blah"#)],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#"*** Testing session_name() : variation ***
string(4) "blah"
string(4) "blah"
bool(true)
string(4) "blah"
bool(true)
string(4) "blah"
Done"#,
    },
    Case {
        name: "session_name_variation_null_byte",
        php: r#"<?php

try {
    var_dump(session_name("AB\0CD"));
    var_dump(session_start());
} catch (ValueError $e) {
    echo $e->getMessage(). "\n";
}

echo "Done";
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#"session_name(): Argument #1 ($name) must not contain any null bytes
Done"#,
    },
    Case {
        name: "session_regenerate_id_basic",
        php: r#"<?php

ob_start();

echo "*** Testing session_regenerate_id() : basic functionality ***\n";

var_dump(session_id());
var_dump(session_regenerate_id());
var_dump(session_id());
var_dump(session_start());
var_dump(session_regenerate_id());
var_dump(session_id());
var_dump(session_destroy());
var_dump(session_regenerate_id());
var_dump(session_id());

echo "Done";
ob_end_flush();
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"*** Testing session_regenerate_id() : basic functionality ***
string(0) ""

Warning: session_regenerate_id(): Session ID cannot be regenerated when there is no active session in %s on line %d
bool(false)
string(0) ""
bool(true)
bool(true)
string(%d) "%s"
bool(true)

Warning: session_regenerate_id(): Session ID cannot be regenerated when there is no active session in %s on line %d
bool(false)
string(0) ""
Done"#,
    },
    Case {
        name: "session_regenerate_id_fastshutdown",
        php: r#"<?php
session_start();
define ("user", "foo");
var_dump(session_regenerate_id());
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#"bool(true)"#,
    },
    Case {
        name: "session_regenerate_id_variation1",
        php: r#"<?php

ob_start();

echo "*** Testing session_regenerate_id() : variation ***\n";

var_dump(session_id());
var_dump(session_regenerate_id(TRUE));
var_dump(session_id());
var_dump(session_start());
var_dump(session_regenerate_id(TRUE));
var_dump(session_id());
var_dump(session_destroy());
var_dump(session_regenerate_id(TRUE));
var_dump(session_id());

echo "Done";
ob_end_flush();
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"*** Testing session_regenerate_id() : variation ***
string(0) ""

Warning: session_regenerate_id(): Session ID cannot be regenerated when there is no active session in %s on line %d
bool(false)
string(0) ""
bool(true)
bool(true)
string(%d) "%s"
bool(true)

Warning: session_regenerate_id(): Session ID cannot be regenerated when there is no active session in %s on line %d
bool(false)
string(0) ""
Done"#,
    },
    Case {
        name: "session_set_cookie_params_basic",
        php: r#"<?php

ob_start();

echo "*** Testing session_set_cookie_params() : basic functionality ***\n";

var_dump(session_set_cookie_params(3600));
var_dump(session_start());
var_dump(session_set_cookie_params(1800));
var_dump(session_destroy());
var_dump(session_set_cookie_params(1234567890));

echo "Done";
ob_end_flush();
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"*** Testing session_set_cookie_params() : basic functionality ***
bool(true)
bool(true)

Warning: session_set_cookie_params(): Session cookie parameters cannot be changed when a session is active (started from %s on line %d) in %s on line %d
bool(false)
bool(true)
bool(true)
Done"#,
    },
    Case {
        name: "session_set_cookie_params_variation1",
        php: r#"<?php

ob_start();

echo "*** Testing session_set_cookie_params() : variation ***\n";

var_dump(ini_get("session.cookie_lifetime"));
var_dump(session_set_cookie_params(3600));
var_dump(ini_get("session.cookie_lifetime"));

var_dump(session_start());
var_dump(ini_get("session.cookie_lifetime"));
var_dump(session_set_cookie_params(1800));
var_dump(ini_get("session.cookie_lifetime"));
var_dump(session_destroy());

var_dump(ini_get("session.cookie_lifetime"));
var_dump(session_set_cookie_params(1234567890));
var_dump(ini_get("session.cookie_lifetime"));

echo "Done";
ob_end_flush();
"#,
        ini: &[("session.cookie_lifetime", r#"3600"#)],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"*** Testing session_set_cookie_params() : variation ***
string(4) "3600"
bool(true)
string(4) "3600"
bool(true)
string(4) "3600"

Warning: session_set_cookie_params(): Session cookie parameters cannot be changed when a session is active (started from %s on line %d) in %s on line %d
bool(false)
string(4) "3600"
bool(true)
string(4) "3600"
bool(true)
string(10) "1234567890"
Done"#,
    },
    Case {
        name: "session_set_cookie_params_variation2",
        php: r#"<?php

ob_start();

echo "*** Testing session_set_cookie_params() : variation ***\n";

var_dump(ini_get("session.cookie_path"));
var_dump(session_set_cookie_params(3600, "/foo"));
var_dump(ini_get("session.cookie_path"));
var_dump(session_start());
var_dump(ini_get("session.cookie_path"));
var_dump(session_set_cookie_params(3600, "/blah"));
var_dump(ini_get("session.cookie_path"));
var_dump(session_destroy());
var_dump(ini_get("session.cookie_path"));
var_dump(session_set_cookie_params(3600, "/guff"));
var_dump(ini_get("session.cookie_path"));

echo "Done";
ob_end_flush();
"#,
        ini: &[("session.cookie_path", r#"/path"#)],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"*** Testing session_set_cookie_params() : variation ***
string(5) "/path"
bool(true)
string(4) "/foo"
bool(true)
string(4) "/foo"

Warning: session_set_cookie_params(): Session cookie parameters cannot be changed when a session is active (started from %s on line %d) in %s on line %d
bool(false)
string(4) "/foo"
bool(true)
string(4) "/foo"
bool(true)
string(5) "/guff"
Done"#,
    },
    Case {
        name: "session_set_cookie_params_variation3",
        php: r#"<?php

ob_start();

echo "*** Testing session_set_cookie_params() : variation ***\n";

var_dump(ini_get("session.cookie_domain"));
var_dump(session_set_cookie_params(3600, "/path", "blah"));
var_dump(ini_get("session.cookie_domain"));
var_dump(session_start());
var_dump(ini_get("session.cookie_domain"));
var_dump(session_set_cookie_params(3600, "/path", "guff"));
var_dump(ini_get("session.cookie_domain"));
var_dump(session_destroy());
var_dump(ini_get("session.cookie_domain"));
var_dump(session_set_cookie_params(3600, "/path", "foo"));
var_dump(ini_get("session.cookie_domain"));

echo "Done";
ob_end_flush();
"#,
        ini: &[("session.cookie_domain", r#"foo"#)],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"*** Testing session_set_cookie_params() : variation ***
string(3) "foo"
bool(true)
string(4) "blah"
bool(true)
string(4) "blah"

Warning: session_set_cookie_params(): Session cookie parameters cannot be changed when a session is active (started from %s on line %d) in %s on line %d
bool(false)
string(4) "blah"
bool(true)
string(4) "blah"
bool(true)
string(3) "foo"
Done"#,
    },
    Case {
        name: "session_set_cookie_params_variation6",
        php: r#"<?php

ob_start();

echo "*** Testing session_set_cookie_params() : variation ***\n";

var_dump(ini_get("session.cookie_samesite"));
var_dump(session_set_cookie_params(["samesite" => "nothing"]));
var_dump(ini_get("session.cookie_samesite"));
var_dump(session_start());
var_dump(ini_get("session.cookie_samesite"));
var_dump(session_set_cookie_params(["samesite" => "test"]));
var_dump(ini_get("session.cookie_samesite"));
var_dump(session_destroy());
var_dump(ini_get("session.cookie_samesite"));
var_dump(session_set_cookie_params(["samesite" => "other"]));
var_dump(ini_get("session.cookie_samesite"));

echo "Done";
ob_end_flush();
"#,
        ini: &[("session.cookie_samesite", r#"test"#)],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"*** Testing session_set_cookie_params() : variation ***
string(4) "test"
bool(true)
string(7) "nothing"
bool(true)
string(7) "nothing"

Warning: session_set_cookie_params(): Session cookie parameters cannot be changed when a session is active (started from %s on line %d) in %s on line %d
bool(false)
string(7) "nothing"
bool(true)
string(7) "nothing"
bool(true)
string(5) "other"
Done"#,
    },
    Case {
        name: "session_set_cookie_params_variation7",
        php: r#"<?php

ob_start();

echo "*** Testing session_set_cookie_params() : array parameter variation ***\n";

// Invalid cases
try {
    session_set_cookie_params([]);
} catch (ValueError $exception) {
    echo $exception->getMessage() . "\n";
}

try {
    session_set_cookie_params(["unknown_key" => true, "secure_invalid" => true]);
} catch (ValueError $exception) {
    echo $exception->getMessage() . "\n";
}

var_dump(ini_get("session.cookie_secure"));
var_dump(ini_get("session.cookie_samesite"));
var_dump(session_set_cookie_params(["secure" => true, "samesite" => "please"]));
var_dump(ini_get("session.cookie_secure"));
var_dump(ini_get("session.cookie_samesite"));

var_dump(ini_get("session.cookie_lifetime"));
var_dump(session_set_cookie_params(["lifetime" => 42]));
var_dump(ini_get("session.cookie_lifetime"));

var_dump(ini_get("session.cookie_path"));

try {
    session_set_cookie_params(["path" => "newpath/"], "arg after options array");
} catch (ValueError $exception) {
    echo $exception->getMessage() . "\n";
}

var_dump(ini_get("session.cookie_path"));

echo "Done";
ob_end_flush();
"#,
        ini: &[("session.cookie_lifetime", r#"0"#), ("session.cookie_path", r#"/"#), ("session.cookie_secure", r#"0"#), ("session.cookie_httponly", r#"0"#)],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"*** Testing session_set_cookie_params() : array parameter variation ***
session_set_cookie_params(): Argument #1 ($lifetime_or_options) must contain at least 1 valid key

Warning: session_set_cookie_params(): Argument #1 ($lifetime_or_options) contains an unrecognized key "unknown_key" in %s on line %d

Warning: session_set_cookie_params(): Argument #1 ($lifetime_or_options) contains an unrecognized key "secure_invalid" in %s on line %d
session_set_cookie_params(): Argument #1 ($lifetime_or_options) must contain at least 1 valid key
string(1) "0"
string(0) ""
bool(true)
string(1) "1"
string(6) "please"
string(1) "0"
bool(true)
string(2) "42"
string(1) "/"
session_set_cookie_params(): Argument #2 ($path) must be null when argument #1 ($lifetime_or_options) is an array
string(1) "/"
Done"#,
    },
    Case {
        name: "session_set_cookie_params_variation8",
        php: r#"<?php

ob_start();

var_dump(ini_get("session.cookie_lifetime"));
var_dump(session_set_cookie_params(["lifetime" => 0]));
var_dump(ini_get("session.cookie_lifetime"));

var_dump(ini_get("session.cookie_lifetime"));
var_dump(session_set_cookie_params(["lifetime" => -10]));
var_dump(ini_get("session.cookie_lifetime"));
echo "Done";
ob_end_flush();
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"string(1) "0"
bool(true)
string(1) "0"
string(1) "0"

Warning: session_set_cookie_params(): CookieLifetime cannot be negative in %s on line %d
bool(false)
string(1) "0"
Done"#,
    },
    Case {
        name: "session_start_partitioned",
        php: r#"<?php

ob_start();

var_dump(session_start(['cookie_partitioned' => true]));
var_dump(session_start(['cookie_partitioned' => true, 'cookie_secure' => false]));
var_dump(session_start(['cookie_partitioned' => true, 'cookie_secure' => true]));

ob_end_flush();
"#,
        ini: &[("session.use_strict_mode", r#"0"#), ("session.save_handler", r#"files"#), ("session.cookie_secure", r#"0"#), ("session.cookie_partitioned", r#"0"#)],
        cookie: "",
        query: "",
        post: "",
        exact: false,
        expect: r#"Warning: session_start(): Partitioned session cookie cannot be used without also configuring it as secure in %s on line %d
bool(false)

Warning: session_start(): Partitioned session cookie cannot be used without also configuring it as secure in %s on line %d
bool(false)
bool(true)"#,
    },
    Case {
        name: "session_start_partitioned_headers",
        php: r#"<?php
session_id('12345');
session_set_cookie_params(["secure" => true, "partitioned" => true]);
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
        name: "session_status",
        php: r#"<?php

ob_start();

echo "*** Testing session_status() : active, none\n";

var_dump(PHP_SESSION_NONE != PHP_SESSION_ACTIVE);
var_dump(session_status() == PHP_SESSION_NONE);

session_start();

var_dump(session_status() == PHP_SESSION_ACTIVE);
"#,
        ini: &[],
        cookie: "",
        query: "",
        post: "",
        exact: true,
        expect: r#"*** Testing session_status() : active, none
bool(true)
bool(true)
bool(true)"#,
    },
];
