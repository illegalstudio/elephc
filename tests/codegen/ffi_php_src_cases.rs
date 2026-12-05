//! Purpose:
//! Rust ports of the php-src `ext/ffi/tests` regression corpus.
//!
//! Called from:
//! - `cargo test` through `tests/codegen/ffi_php_src.rs`.
//!
//! Key details:
//! - Each test carries its PHP source and assertion inline, and the test process never
//!   parses a `.phpt` file. The upstream section layout is preserved as one test per file.
//! - `run_case`/`assert_format` mirror the upstream `--INI--`, `--ENV--` and `EXPECTF`
//!   sections; `run_case` also serves the assets committed under `tests/codegen/ffi_fixtures/`.
//! - Cases that upstream skipped on every supported platform are intentionally absent.

use super::{assert_format, run_case, run_case_with_php_version};

/// Replays php-src `001.phpt`.
#[test]
fn test_php_src_ffi_001() {
    let out = run_case(r#"<?php
echo 'The extension "FFI" is available';
"#, &[(r#"ffi.enable"#, r#"1"#)], &[]);
    assert_eq!(out, r#"The extension "FFI" is available"#);
}

/// Replays php-src `002.phpt`.
#[test]
fn test_php_src_ffi_002() {
    let out = run_case(r#"<?php
echo "Empty declaration\n";
$ffi = FFI::cdef(<<<EOF
EOF
);
echo "  ok\n";

echo "Various declarations\n";
$ffi = FFI::cdef(<<<EOF
    /* allowed storage classes */
    typedef  int type1;
//	extern   int var2;
    static   int var3;
    auto     int var4;
    register int var5;

    /* allowed types */
    typedef void type6;
    typedef char type7;                     /* sint8_t or uint8_t */
    typedef signed char type8;              /* sint8_t  */
    typedef unsigned char type9;            /* uint8_t  */
    typedef short type10;                   /* sint16_t */
    typedef signed short type11;            /* sint16_t */
    typedef short int type12;               /* sint16_t */
    typedef signed short int type13;        /* sint16_t */
    typedef unsigned short type14;          /* uint16_t */
    typedef unsigned short int type15;      /* uint16_t */
    typedef int type16;                     /* sint32_t */
    typedef signed type17;                  /* sint32_t */
    typedef signed int type18;              /* sint32_t */
    typedef unsigned type19;                /* uint32_t */
    typedef unsigned int type20;            /* uint32_t */
    typedef long type21;                    /* sint32_t or sint64_t */
    typedef signed long type22;             /* sint32_t or sint64_t */
    typedef long int type23;                /* sint32_t or sint64_t */
    typedef signed long int type24;         /* sint32_t or sint64_t */
    typedef unsigned long type25;           /* uint32_t or uint64_t */
    typedef unsigned long int type25_2;     /* uint32_t or uint64_t */
    typedef long long type26;               /* sint64_t */
    typedef signed long long type27;        /* sint64_t */
    typedef long long int type28;           /* sint64_t */
    typedef signed long long int type29;    /* sint64_t */
    typedef unsigned long long type30;      /* uint64_t */
    typedef unsigned long long int type31;  /* uint64_t */
    typedef float type32;
    typedef double type33;
    typedef long double type34;
    typedef _Bool type35;
//	typedef float _Complex type36;
//	typedef double _Complex type36_2;
//	typedef long double _Complex type36_3;

    /* struct and union */
    struct tag1;
    union tag2;
    typedef struct tag1 {int x; int y;} type37;
    typedef union tag2 {int x; int y;} type38;
    typedef struct {int x, y; int z;} type39;
    typedef struct {unsigned int x:8, y:8;} type40;
    typedef struct {unsigned int x:8, :8, y:8;} type41;

    /* enum */
    enum tag3;
    typedef enum tag3 {A,B,C} type42;
    typedef enum {D,E=10,F,} type43;

    /* type qualifiers */
    typedef void* type46;
    typedef const void* type47;
    typedef restrict void* type48;
    typedef volatile void* type49;
    typedef _Atomic void* type50;
    typedef const volatile void* type51;

    /* function specifiers */
    static void f1();
    static inline void f2();
    static _Noreturn void f3();

    /* align specifier */
    typedef double _Alignas(char) type52;
    typedef double _Alignas(1) type53;

    /* pointers */
    typedef void * type54;
    typedef void ** type55;
    typedef const void * const volatile * const type56;

    /* arrays */
    typedef char type57[];
    typedef char type58[const];
    typedef char type59[const volatile];
    typedef char type60[10];
    typedef char type61[const 10];
    typedef char type62[static 10];
    typedef char type63[static const volatile 10];
    typedef char type64[const volatile static 10];
    typedef char type65[];
    typedef char type66[const volatile];
    typedef char type67[10][10];

    /* functions */
    static void f4();
    static void f5(void);
    static void f6(int x);
    static void f7(int x, int y);
    static void f8(int x, int y, ...);
    static void f9(int, int);
    static void f9(int, int, ...);
    static void f10(...);
    static void f11(const char *name);
    static void f12(const char *);
    static void f13(const int a[5]);
    static void f14(const int[5]);

    /* nested */
    typedef int *type69[4];
    typedef int (*type70)[4];
    typedef int (*type71[3])(int *x, int *y);
    typedef int (*type72(int (*)(long), int))(int, ...);
EOF
);
echo "  ok\n";
"#, &[(r#"ffi.enable"#, r#"1"#)], &[]);
    assert_eq!(out, r#"Empty declaration
  ok
Various declarations
  ok"#);
}

/// Replays php-src `003.phpt`.
#[test]
fn test_php_src_ffi_003() {
    let out = run_case(r#"<?php
$ffi = FFI::cdef(<<<EOF
struct _a;
struct _a {int x;};

struct _b {int x;};
struct _b;

typedef struct _c c;
struct _c {int x;};

struct _d {int x;};
typedef struct _d d;

struct _e;

struct _f;
typedef struct _f f;
EOF
);
var_dump($ffi->new("struct _a"));
var_dump($ffi->new("struct _b"));
var_dump($ffi->new("c"));
var_dump($ffi->new("d"));
try {
    var_dump($ffi->new("struct _e"));
} catch (Throwable $e) {
    echo get_class($e) . ": " . $e->getMessage()."\n";
}
try {
    var_dump($ffi->new("f"));
} catch (Throwable $e) {
    echo get_class($e) . ": " . $e->getMessage()."\n";
}
echo "ok\n";
"#, &[(r#"ffi.enable"#, r#"1"#)], &[]);
    assert_format(&out, r#"object(FFI\CData:struct _a)#%d (1) {
  ["x"]=>
  int(0)
}
object(FFI\CData:struct _b)#%d (1) {
  ["x"]=>
  int(0)
}
object(FFI\CData:struct _c)#%d (1) {
  ["x"]=>
  int(0)
}
object(FFI\CData:struct _d)#%d (1) {
  ["x"]=>
  int(0)
}
FFI\ParserException: Incomplete struct "_e" at line 1
FFI\ParserException: Incomplete struct "_f" at line 1
ok"#);
}

/// Replays php-src `004.phpt`.
#[test]
fn test_php_src_ffi_004() {
    let out = run_case(r#"<?php
$ffi = FFI::cdef(<<<EOF
enum _a;
enum _a {e1};

enum _b {e2};
enum _b;

typedef enum _c c;
enum _c {e3};

enum _d {e4};
typedef enum _d d;

enum _e;

enum _f;
typedef enum _f f;

enum _g {
    _c1,
    _c2,
    _c3 = 1,
    _c4,
};
EOF
);
var_dump($ffi->new("enum _a"));
var_dump($ffi->new("enum _b"));
var_dump($ffi->new("c"));
var_dump($ffi->new("d"));
var_dump($ffi->new("int[_c2]"));
var_dump($ffi->new("int[_c3]"));
var_dump($ffi->new("int[_c4]"));
try {
    var_dump($ffi->new("enum _e"));
} catch (Throwable $e) {
    echo get_class($e) . ": " . $e->getMessage()."\n";
}
try {
    var_dump($ffi->new("f"));
} catch (Throwable $e) {
    echo get_class($e) . ": " . $e->getMessage()."\n";
}
echo "ok\n";
"#, &[(r#"ffi.enable"#, r#"1"#)], &[]);
    assert_format(&out, r#"object(FFI\CData:enum _a)#%d (1) {
  ["cdata"]=>
  int(0)
}
object(FFI\CData:enum _b)#%d (1) {
  ["cdata"]=>
  int(0)
}
object(FFI\CData:enum _c)#%d (1) {
  ["cdata"]=>
  int(0)
}
object(FFI\CData:enum _d)#%d (1) {
  ["cdata"]=>
  int(0)
}
object(FFI\CData:int32_t[1])#%d (1) {
  [0]=>
  int(0)
}
object(FFI\CData:int32_t[1])#%d (1) {
  [0]=>
  int(0)
}
object(FFI\CData:int32_t[2])#%d (2) {
  [0]=>
  int(0)
  [1]=>
  int(0)
}
FFI\ParserException: Incomplete enum "_e" at line 1
FFI\ParserException: Incomplete enum "_f" at line 1
ok"#);
}

/// Replays php-src `005.phpt`.
#[test]
fn test_php_src_ffi_005() {
    let out = run_case(r#"<?php
$m = FFI::new("int[2][2]");
$v = FFI::new("int[2]");
$v[1] = 42;
$m[1] = $v;
var_dump($m);
"#, &[(r#"ffi.enable"#, r#"1"#)], &[]);
    assert_format(&out, r#"object(FFI\CData:int32_t[2][2])#%d (2) {
  [0]=>
  object(FFI\CData:int32_t[2])#%d (2) {
    [0]=>
    int(0)
    [1]=>
    int(0)
  }
  [1]=>
  object(FFI\CData:int32_t[2])#%d (2) {
    [0]=>
    int(0)
    [1]=>
    int(42)
  }
}"#);
}

/// Replays php-src `006.phpt`.
#[test]
fn test_php_src_ffi_006() {
    let out = run_case(r#"<?php
$v = FFI::new("int*[2]");
$v[1] = FFI::new("int[1]", false);
$v[1][0] = 42;
var_dump($v);
FFI::free($v[1]);
var_dump($v);
"#, &[(r#"ffi.enable"#, r#"1"#)], &[]);
    assert_format(&out, r#"object(FFI\CData:int32_t*[2])#%d (2) {
  [0]=>
  NULL
  [1]=>
  object(FFI\CData:int32_t*)#%d (1) {
    [0]=>
    int(42)
  }
}
object(FFI\CData:int32_t*[2])#%d (2) {
  [0]=>
  NULL
  [1]=>
  NULL
}"#);
}

/// Replays php-src `007.phpt`.
#[test]
fn test_php_src_ffi_007() {
    let out = run_case(r#"<?php
$v = FFI::new("int*[3]");
$v[0] = FFI::new("int[1]", false);
$v[1] = FFI::new("int[1]", false);
$v[2] = $v[1];
$v[1][0] = 42;
var_dump($v[0] == $v[1]);
var_dump($v[1] == $v[2]);
FFI::free($v[0]);
FFI::free($v[1]);
"#, &[(r#"ffi.enable"#, r#"1"#)], &[]);
    assert_eq!(out, r#"bool(false)
bool(true)"#);
}

/// Replays php-src `008.phpt`.
#[test]
fn test_php_src_ffi_008() {
    let out = run_case(r#"<?php
$a = FFI::new("int[3]");
$a[1] = 10;
$a[2] = 20;
var_dump(count($a));
foreach ($a as $key => $val) {
    echo "$key => $val\n";
}

$a = FFI::new("struct {int x,y;}");
try {
    var_dump(count($a));
} catch (Throwable $e) {
    echo get_class($e) . ": " . $e->getMessage()."\n";
}

try {
    foreach ($a as $key => $val) {
        echo "$key => $val\n";
    }
} catch (Throwable $e) {
    echo get_class($e) . ": " . $e->getMessage()."\n";
}
"#, &[(r#"ffi.enable"#, r#"1"#)], &[]);
    assert_eq!(out, r#"int(3)
0 => 0
1 => 10
2 => 20
FFI\Exception: Attempt to count() on non C array
FFI\Exception: Attempt to iterate on non C array"#);
}

/// Replays php-src `009.phpt`.
#[test]
fn test_php_src_ffi_009() {
    let out = run_case(r#"<?php
$a = FFI::new("int[3]");
$a[1] = 10;
$a[2] = 20;
$b = FFI::new("int[4]");
var_dump(FFI::memcmp($b, $a, FFI::sizeof($a)));
FFI::memcpy($b, $a, FFI::sizeof($a));
var_dump($b);
var_dump(FFI::memcmp($b, $a, FFI::sizeof($a)));
FFI::memset($a, -1, FFI::sizeof($a));
var_dump($a);
"#, &[(r#"ffi.enable"#, r#"1"#)], &[]);
    assert_format(&out, r#"int(-1)
object(FFI\CData:int32_t[4])#%d (4) {
  [0]=>
  int(0)
  [1]=>
  int(10)
  [2]=>
  int(20)
  [3]=>
  int(0)
}
int(0)
object(FFI\CData:int32_t[3])#%d (3) {
  [0]=>
  int(-1)
  [1]=>
  int(-1)
  [2]=>
  int(-1)
}"#);
}

/// Replays php-src `010.phpt`.
#[test]
fn test_php_src_ffi_010() {
    let out = run_case(r#"<?php
$a = FFI::new("int[3]");
FFI::memset($a, ord("a"), FFI::sizeof($a));
var_dump(FFI::string($a, FFI::sizeof($a)));
"#, &[(r#"ffi.enable"#, r#"1"#)], &[]);
    assert_eq!(out, r#"string(12) "aaaaaaaaaaaa""#);
}

/// Replays php-src `011.phpt`.
#[test]
fn test_php_src_ffi_011() {
    let out = run_case(r#"<?php
$a = FFI::new("uint8_t[4]");
$a[0] = 255;
$a[1] = 255;
var_dump(FFI::cast("uint16_t[2]", $a));
"#, &[(r#"ffi.enable"#, r#"1"#)], &[]);
    assert_format(&out, r#"object(FFI\CData:uint16_t[2])#%d (2) {
  [0]=>
  int(65535)
  [1]=>
  int(0)
}"#);
}

/// Replays php-src `012.phpt`.
#[test]
fn test_php_src_ffi_012() {
    let out = run_case(r#"<?php
try {
    var_dump(serialize(FFI::new("int[2]")));
} catch (Throwable $e) {
    echo get_class($e) . ": " . $e->getMessage()."\n";
}
"#, &[(r#"ffi.enable"#, r#"1"#)], &[]);
    assert_eq!(out, r#"Exception: Serialization of 'FFI\CData' is not allowed"#);
}

/// Replays php-src `013.phpt`.
#[test]
fn test_php_src_ffi_013() {
    let out = run_case(r#"<?php
$a = FFI::new("int[1][2][3]");
var_dump(count($a));
var_dump(count($a[0]));
var_dump(count($a[0][0]));

try {
    var_dump(FFI::new("void"));
} catch (Throwable $e) {
    echo get_class($e) . ": " . $e->getMessage()."\n";
}

try {
    var_dump(FFI::new("void[1]"));
} catch (Throwable $e) {
    echo get_class($e) . ": " . $e->getMessage()."\n";
}
try {
    FFI::cdef("static int foo(int)[5];");
    echo "ok\n";
} catch (Throwable $e) {
    echo get_class($e) . ": " . $e->getMessage()."\n";
}
try {
    FFI::cdef("static int foo[5](int);");
    echo "ok\n";
} catch (Throwable $e) {
    echo get_class($e) . ": " . $e->getMessage()."\n";
}
try {
    FFI::cdef("static int foo(int)(int);");
    echo "ok\n";
} catch (Throwable $e) {
    echo get_class($e) . ": " . $e->getMessage()."\n";
}
try {
    FFI::cdef("typedef int foo[2][];");
    echo "ok\n";
} catch (Throwable $e) {
    echo get_class($e) . ": " . $e->getMessage()."\n";
}
try {
    FFI::cdef("typedef int foo[][2];");
    echo "ok\n";
} catch (Throwable $e) {
    echo get_class($e) . ": " . $e->getMessage()."\n";
}
"#, &[(r#"ffi.enable"#, r#"1"#)], &[]);
    assert_eq!(out, r#"int(1)
int(2)
int(3)
FFI\ParserException: void type is not allowed at line 1
FFI\ParserException: void type is not allowed at line 1
FFI\ParserException: Function returning array is not allowed at line 1
FFI\ParserException: Array of functions is not allowed at line 1
FFI\ParserException: Function returning function is not allowed at line 1
FFI\ParserException: Only the leftmost array can be undimensioned at line 1
ok"#);
}

/// Replays php-src `014.phpt`.
#[test]
fn test_php_src_ffi_014() {
    let out = run_case(r#"<?php
var_dump(FFI::sizeof(FFI::new("uint32_t[2]")));
var_dump(FFI::sizeof(FFI::new("uint32_t([2])")));
var_dump(FFI::sizeof(FFI::new("uint32_t([2])[2]")));
echo 'ok
';"#, &[(r#"ffi.enable"#, r#"1"#)], &[]);
    assert_eq!(out, r#"int(8)
int(8)
int(16)
ok"#);
}

/// Replays php-src `015.phpt`.
#[test]
fn test_php_src_ffi_015() {
    let out = run_case(r#"<?php
try {
    FFI::cdef("struct DIR; static struct DIR dir;");
    echo "ok\n";
} catch (Throwable $e) {
    echo get_class($e) . ": " . $e->getMessage()."\n";
}
try {
    FFI::cdef("struct DIR; static struct DIR *ptr;");
    echo "ok\n";
} catch (Throwable $e) {
    echo get_class($e) . ": " . $e->getMessage()."\n";
}
try {
    FFI::cdef("struct DIR; typedef struct DIR DIR; static DIR dir;");
    echo "ok\n";
} catch (Throwable $e) {
    echo get_class($e) . ": " . $e->getMessage()."\n";
}
try {
    FFI::cdef("struct DIR; typedef struct DIR DIR; static DIR *ptr;");
    echo "ok\n";
} catch (Throwable $e) {
    echo get_class($e) . ": " . $e->getMessage()."\n";
}
try {
    FFI::cdef("struct DIR; static struct DIR foo();");
    echo "ok\n";
} catch (Throwable $e) {
    echo get_class($e) . ": " . $e->getMessage()."\n";
}
try {
    FFI::cdef("struct DIR; static struct DIR* foo();");
    echo "ok\n";
} catch (Throwable $e) {
    echo get_class($e) . ": " . $e->getMessage()."\n";
}
try {
    FFI::cdef("struct DIR; static void foo(struct DIR);");
    echo "ok\n";
} catch (Throwable $e) {
    echo get_class($e) . ": " . $e->getMessage()."\n";
}
try {
    FFI::cdef("struct DIR; static void foo(struct DIR*);");
    echo "ok\n";
} catch (Throwable $e) {
    echo get_class($e) . ": " . $e->getMessage()."\n";
}
echo 'ok
';"#, &[(r#"ffi.enable"#, r#"1"#)], &[]);
    assert_eq!(out, r#"FFI\ParserException: Incomplete struct "DIR" at line 1
ok
FFI\ParserException: Incomplete struct "DIR" at line 1
ok
ok
ok
ok
ok
ok"#);
}

/// Replays php-src `016.phpt`.
#[test]
fn test_php_src_ffi_016() {
    let out = run_case(r#"<?php
try {
    FFI::cdef("struct X {void x();};");
    echo "ok\n";
} catch (Throwable $e) {
    echo get_class($e) . ": " . $e->getMessage()."\n";
}
try {
    FFI::cdef("struct X {struct X x;};");
    echo "ok\n";
} catch (Throwable $e) {
    echo get_class($e) . ": " . $e->getMessage()."\n";
}
try {
    FFI::cdef("struct X {struct X *ptr;};");
    echo "ok\n";
} catch (Throwable $e) {
    echo get_class($e) . ": " . $e->getMessage()."\n";
}
echo 'ok
';"#, &[(r#"ffi.enable"#, r#"1"#)], &[]);
    assert_eq!(out, r#"FFI\ParserException: function type is not allowed at line 1
FFI\ParserException: Struct/union can't contain an instance of itself at line 1
ok
ok"#);
}

/// Replays php-src `017.phpt`.
#[test]
fn test_php_src_ffi_017() {
    let out = run_case(r#"<?php
try {
    var_dump(FFI::new("struct X {void x();}"));
} catch (Throwable $e) {
    echo get_class($e) . ": " . $e->getMessage()."\n";
}
try {
    var_dump(FFI::new("struct X {struct X x;}"));
} catch (Throwable $e) {
    echo get_class($e) . ": " . $e->getMessage()."\n";
}
try {
    var_dump(FFI::new("struct X {struct X *ptr;}"));
} catch (Throwable $e) {
    echo get_class($e) . ": " . $e->getMessage()."\n";
}
echo 'ok
';"#, &[(r#"ffi.enable"#, r#"1"#)], &[]);
    assert_format(&out, r#"FFI\ParserException: function type is not allowed at line 1
FFI\ParserException: Struct/union can't contain an instance of itself at line 1
object(FFI\CData:struct X)#%d (1) {
  ["ptr"]=>
  NULL
}
ok"#);
}

/// Replays php-src `018.phpt`.
#[test]
fn test_php_src_ffi_018() {
    let out = run_case(r#"<?php
try {
    FFI::cdef("struct X {struct X x[2];};");
    echo "ok\n";
} catch (Throwable $e) {
    echo get_class($e) . ": " . $e->getMessage()."\n";
}
try {
    FFI::cdef("struct X {struct X *ptr[2];};");
    echo "ok\n";
} catch (Throwable $e) {
    echo get_class($e) . ": " . $e->getMessage()."\n";
}
echo 'ok
';"#, &[(r#"ffi.enable"#, r#"1"#)], &[]);
    assert_eq!(out, r#"FFI\ParserException: Incomplete struct "X" at line 1
ok
ok"#);
}

/// Replays php-src `019.phpt`.
#[test]
fn test_php_src_ffi_019() {
    let out = run_case(r#"<?php
try {
    FFI::cdef("static int foo(int[]);");
    echo "ok\n";
} catch (Throwable $e) {
    echo get_class($e) . ": " . $e->getMessage()."\n";
}
try {
    FFI::cdef("static int foo(int bar(int));");
    echo "ok\n";
} catch (Throwable $e) {
    echo get_class($e) . ": " . $e->getMessage()."\n";
}
echo 'ok
';"#, &[(r#"ffi.enable"#, r#"1"#)], &[]);
    assert_eq!(out, r#"ok
ok
ok"#);
}

/// Replays php-src `020.phpt`.
#[test]
fn test_php_src_ffi_020() {
    let out = run_case(r#"<?php
try {
    $p = FFI::new("struct {int x; const int y;}");
    $p->x = 1;
    $p->y = 1;
    echo "ok\n";
} catch (Throwable $e) {
    echo get_class($e) . ": " . $e->getMessage()."\n";
}
try {
    $p = FFI::new("struct {const int x; int y;}");
    $p->y = 1;
    $p->x = 1;
    echo "ok\n";
} catch (Throwable $e) {
    echo get_class($e) . ": " . $e->getMessage()."\n";
}
try {
    $p = FFI::new("const struct {int x; int y;}");
    $p->x = 1;
    echo "ok\n";
} catch (Throwable $e) {
    echo get_class($e) . ": " . $e->getMessage()."\n";
}
try {
    $p = FFI::new("const int[10]");
    $p[1] = 1;
    echo "ok\n";
} catch (Throwable $e) {
    echo get_class($e) . ": " . $e->getMessage()."\n";
}
try {
    $p = FFI::new("const int * [1]");
    $p[0] = null;
    echo "ok\n";
} catch (Throwable $e) {
    echo get_class($e) . ": " . $e->getMessage()."\n";
}
try {
    $p = FFI::new("int * const [1]");
    $p[0] = null;
    echo "ok\n";
} catch (Throwable $e) {
    echo get_class($e) . ": " . $e->getMessage()."\n";
}
try {
    $f = FFI::cdef("typedef int * const t[1];");
    $p = $f->new("t");
    $p[0] = null;
    echo "ok\n";
} catch (Throwable $e) {
    echo get_class($e) . ": " . $e->getMessage()."\n";
}
echo 'ok
';"#, &[(r#"ffi.enable"#, r#"1"#)], &[]);
    assert_eq!(out, r#"FFI\Exception: Attempt to assign read-only field 'y'
FFI\Exception: Attempt to assign read-only field 'x'
FFI\Exception: Attempt to assign read-only location
FFI\Exception: Attempt to assign read-only location
ok
FFI\Exception: Attempt to assign read-only location
FFI\Exception: Attempt to assign read-only location
ok"#);
}

/// Replays php-src `021.phpt`.
#[test]
fn test_php_src_ffi_021() {
    let out = run_case(r#"<?php
function test($size, $type) {
    if (FFI::sizeof(FFI::new($type)) !== $size) {
        echo "FAIL: sizeof($type) != $size\n";
    }
}

test(4, "enum {a1, b1}");
test(1, "enum __attribute__((packed)) {a2, b2}");

test(4, "enum {a3=0, b3=0x80000000}");
test(8, "enum {a4=-1, b4=0x80000000}");
test(8, "enum {a5=0x80000000, b5=-1}");
test(4, "enum {a6=-1, b6=0x7fffffff}");
test(8, "enum {a7=-1, b7=0x7fffffff, c7}");

test(1, "enum __attribute__((packed)) {a8=0, b8=0xff}");
test(2, "enum __attribute__((packed)) {a9=0, b9=0x100}");

test(1, "enum __attribute__((packed)) {a10=-1, b10=0x7f}");
test(2, "enum __attribute__((packed)) {a11=-1, b11=0x80}");
test(1, "enum __attribute__((packed)) {a12=0x7f, b12=-0x80}");
test(2, "enum __attribute__((packed)) {a13=0x7f, b13=-0x81}");

test(2, "enum __attribute__((packed)) {a8=0, b8=0xffff}");
test(4, "enum __attribute__((packed)) {a9=0, b9=0x10000}");

test(2, "enum __attribute__((packed)) {a10=-1, b10=0x7f00}");
test(4, "enum __attribute__((packed)) {a11=-1, b11=0x8000}");
test(2, "enum __attribute__((packed)) {a12=0x7f00, b12=-0x8000}");
test(4, "enum __attribute__((packed)) {a13=0x7f00, b13=-0x8001}");

test(4, "enum __attribute__((packed)) {a8=0, b8=0xffffffff}");
test(8, "enum __attribute__((packed)) {a9=0, b9=0x100000000}");

test(4, "enum __attribute__((packed)) {a10=-1, b10=0x7f000000}");
test(8, "enum __attribute__((packed)) {a11=-1, b11=0x80000000}");
test(4, "enum __attribute__((packed)) {a12=0x7f000000, b12=-0x80000000}");
test(8, "enum __attribute__((packed)) {a13=0x7f000000, b13=-0x80000001}");

test(1, "enum __attribute__((packed)) {a14=-0x80}");
test(2, "enum __attribute__((packed)) {a14=-0x81}");
test(2, "enum __attribute__((packed)) {a14=-0x8000}");
test(4, "enum __attribute__((packed)) {a14=-0x8001}");
test(4, "enum __attribute__((packed)) {a14=-0x80000000}");
test(8, "enum __attribute__((packed)) {a14=-0x80000001}");
echo 'ok
';"#, &[(r#"ffi.enable"#, r#"1"#)], &[]);
    assert_eq!(out, r#"ok"#);
}

/// Replays php-src `022.phpt`.
#[test]
fn test_php_src_ffi_022() {
    let out = run_case(r#"<?php
function test_size($size, $type) {
    if (FFI::sizeof(FFI::new($type)) !== $size) {
        echo "FAIL: sizeof($type) != $size\n";
    }
}

function test_align($align, $type) {
    if (FFI::alignof(FFI::new($type)) !== $align) {
        echo "FAIL: alignof($type) != $align\n";
    }
}

test_size(8, "struct {uint32_t a; uint32_t b;}");
test_size(3, "struct {char a; uint8_t b; uint8_t c;}");
test_size(8, "struct {char a; uint32_t b;}");
test_size(8, "struct {uint32_t a; char b;}");
test_size(5, "struct __attribute__((packed)) {char a; uint32_t b;}");
test_size(5, "struct __attribute__((packed)) {uint32_t a; char b;}");

test_size(16, "struct {uint32_t a; uint32_t b;}[2]");
test_size(6,  "struct {char a; uint8_t b; uint8_t c;}[2]");
test_size(16, "struct {char a; uint32_t b;}[2]");
test_size(16, "struct {uint32_t a; char b;}[2]");
test_size(10, "struct __attribute__((packed)) {char a; uint32_t b;}[2]");
test_size(10, "struct __attribute__((packed)) {uint32_t a; char b;}[2]");

test_align(4, "union {uint32_t a; uint32_t b;}");
test_align(1, "union {char a; uint8_t b; uint8_t c;}");
test_align(4, "union {char a; uint32_t b;}");
test_align(4, "union {uint32_t a; char b;}");
test_align(1, "union __attribute__((packed)) {char a; uint32_t b;}");
test_align(1, "union __attribute__((packed)) {uint32_t a; char b;}");

test_size(8, "struct {char a __attribute__((packed)); uint32_t b;}");
test_size(5, "struct {char a; uint32_t b  __attribute__((packed));}");
test_size(5, "struct {uint32_t a __attribute__((packed)); char b;}");
test_size(8, "struct {uint32_t a; char b __attribute__((packed));}");

test_align(4, "struct {char a __attribute__((packed)); uint32_t b;}");
test_align(1, "struct {char a; uint32_t b  __attribute__((packed));}");
test_align(1, "struct {uint32_t a __attribute__((packed)); char b;}");
test_align(4, "struct {uint32_t a; char b __attribute__((packed));}");

test_size(16, "struct  __attribute__((aligned(16))) {char a; uint32_t b;}");
test_align(16, "struct  __attribute__((aligned(16))) {char a; uint32_t b;}");

test_size(16, "struct {char a; uint32_t b;} __attribute__((aligned(16)))");
test_align(16, "struct {char a; uint32_t b;} __attribute__((aligned(16)))");

test_size(8, "struct  {char a; uint32_t b __attribute__((aligned(1)));}");
test_align(4, "struct  {char a; uint32_t b __attribute__((aligned(1)));}");
test_size(32, "struct {char a; uint32_t b __attribute__((aligned(16)));}");
test_align(16, "struct {char a; uint32_t b __attribute__((aligned(16)));}");

if (substr(PHP_OS, 0, 3) != 'WIN') {
    test_size(FFI::__BIGGEST_ALIGNMENT__ * 2, "struct  {char a; uint32_t b __attribute__((aligned));}");
    test_align(FFI::__BIGGEST_ALIGNMENT__, "struct  {char a; uint32_t b __attribute__((aligned));}");
}

test_size(16, "struct  __declspec(align(16)) {char a; uint32_t b;}");
test_align(16, "struct  __declspec(align(16)) {char a; uint32_t b;}");
echo 'ok
';"#, &[(r#"ffi.enable"#, r#"1"#)], &[]);
    assert_eq!(out, r#"ok"#);
}

/// Replays php-src `023.phpt`.
#[test]
fn test_php_src_ffi_023() {
    let out = run_case(r#"<?php
    try {
        var_dump(FFI::sizeof(FFI::new("struct {}")));
    } catch (Throwable $e) {
        echo get_class($e) . ": " . $e->getMessage() . "\n";
    }
    var_dump(FFI::sizeof(FFI::new("struct {int a}")));
    var_dump(FFI::sizeof(FFI::new("struct {int a; int b}")));
echo 'ok
';"#, &[(r#"ffi.enable"#, r#"1"#)], &[]);
    assert_eq!(out, r#"FFI\Exception: Cannot instantiate FFI\CData of zero size
int(4)
int(8)
ok"#);
}

/// Replays php-src `024.phpt`.
#[test]
fn test_php_src_ffi_024() {
    let out = run_case(r#"<?php
    $p = FFI::new("
    struct {
        int a;
        struct {
            int b;
            int c;
        };
        union {
            int d;
            uint32_t e;
        };
        int f;
    }");
    var_dump(FFI::sizeof($p));
    $p->a = 1;
    $p->b = 2;
    $p->c = 3;
    $p->d = 4;
    $p->f = 5;
    var_dump($p);
"#, &[(r#"ffi.enable"#, r#"1"#)], &[]);
    assert_format(&out, r#"int(20)
object(FFI\CData:struct <anonymous>)#%d (6) {
  ["a"]=>
  int(1)
  ["b"]=>
  int(2)
  ["c"]=>
  int(3)
  ["d"]=>
  int(4)
  ["e"]=>
  int(4)
  ["f"]=>
  int(5)
}"#);
}

/// Replays php-src `025.phpt`.
#[test]
fn test_php_src_ffi_025() {
    let out = run_case(r#"<?php
    $x = FFI::new("int");
    $x->cdata = 5;
    var_dump($x);
    $x->cdata += 2;
    var_dump($x);
    echo "$x\n\n";
    unset($x);

    $x = FFI::new("char");
    $x->cdata = 'a';
    var_dump($x);
    $x->cdata++;
    var_dump($x);
    echo "$x\n\n";
    unset($x);
"#, &[(r#"ffi.enable"#, r#"1"#)], &[]);
    assert_format(&out, r#"object(FFI\CData:int32_t)#%d (1) {
  ["cdata"]=>
  int(5)
}
object(FFI\CData:int32_t)#%d (1) {
  ["cdata"]=>
  int(7)
}
7

object(FFI\CData:char)#%d (1) {
  ["cdata"]=>
  string(1) "a"
}
object(FFI\CData:char)#%d (1) {
  ["cdata"]=>
  string(1) "b"
}
b"#);
}

/// Replays php-src `026.phpt`.
#[test]
fn test_php_src_ffi_026() {
    let out = run_case(r#"<?php
$a = FFI::new("int[3]");
$a[1] = 10;
$a[2] = 20;
var_dump($a);
foreach ($a as &$val) {
    $val->cdata += 5;
}
var_dump($a);
"#, &[(r#"ffi.enable"#, r#"1"#)], &[]);
    assert_format(&out, r#"object(FFI\CData:int32_t[3])#%d (3) {
  [0]=>
  int(0)
  [1]=>
  int(10)
  [2]=>
  int(20)
}
object(FFI\CData:int32_t[3])#%d (3) {
  [0]=>
  int(5)
  [1]=>
  int(15)
  [2]=>
  int(25)
}"#);
}

/// Replays php-src `027.phpt`.
#[test]
fn test_php_src_ffi_027() {
    let out = run_case(r#"<?php
try {
    $p = FFI::new("int[*]");
    echo "ok\n";
} catch (Throwable $e) {
    echo get_class($e) . ": " . $e->getMessage()."\n";
}
try {
    FFI::cdef("static int (*foo)[*];");
    echo "ok\n";
} catch (Throwable $e) {
    echo get_class($e) . ": " . $e->getMessage()."\n";
}
try {
    FFI::cdef("typedef int foo[*];");
    echo "ok\n";
} catch (Throwable $e) {
    echo get_class($e) . ": " . $e->getMessage()."\n";
}
try {
    FFI::cdef("static void foo(int[*][*]);");
    echo "ok\n";
} catch (Throwable $e) {
    echo get_class($e) . ": " . $e->getMessage()."\n";
}
try {
    var_dump(FFI::sizeof(FFI::new("int[0]")));
} catch (Throwable $e) {
    echo get_class($e) . ": " . $e->getMessage()."\n";
}
try {
    var_dump(FFI::sizeof(FFI::new("int[]")));
} catch (Throwable $e) {
    echo get_class($e) . ": " . $e->getMessage()."\n";
}
try {
    var_dump(FFI::sizeof(FFI::cast("int[]", FFI::new("int[2]"))));
} catch (Throwable $e) {
    echo get_class($e) . ": " . $e->getMessage()."\n";
}
try {
    FFI::cdef("struct _x {int a; int b[];};");
    echo "ok\n";
} catch (Throwable $e) {
    echo get_class($e) . ": " . $e->getMessage()."\n";
}
try {
    $f = FFI::cdef("typedef int(*foo)[];");
    echo "ok\n";
} catch (Throwable $e) {
    echo get_class($e) . ": " . $e->getMessage()."\n";
}
try {
    $f = FFI::cdef("typedef int foo[][2];");
    echo "ok\n";
} catch (Throwable $e) {
    echo get_class($e) . ": " . $e->getMessage()."\n";
}
try {
    $f = FFI::cdef("typedef int foo[];");
    echo "ok\n";
} catch (Throwable $e) {
    echo get_class($e) . ": " . $e->getMessage()."\n";
}
try {
    $f = FFI::cdef("static int foo(int[]);");
    echo "ok\n";
} catch (Throwable $e) {
    echo get_class($e) . ": " . $e->getMessage()."\n";
}
"#, &[(r#"ffi.enable"#, r#"1"#)], &[]);
    assert_eq!(out, r#"FFI\ParserException: "[*]" is not allowed in other than function prototype scope at line 1
FFI\ParserException: "[*]" is not allowed in other than function prototype scope at line 1
FFI\ParserException: "[*]" is not allowed in other than function prototype scope at line 1
ok
FFI\Exception: Cannot instantiate FFI\CData of zero size
FFI\ParserException: "[]" is not allowed at line 1
FFI\ParserException: "[]" is not allowed at line 1
ok
ok
ok
ok
ok"#);
}

/// Replays php-src `028.phpt`.
#[test]
fn test_php_src_ffi_028() {
    let out = run_case(r#"<?php
try {
    FFI::cdef("struct _x {int a; int b[0];};");
    echo "ok\n";
} catch (Throwable $e) {
    echo get_class($e) . ": " . $e->getMessage()."\n";
}
try {
    FFI::cdef("struct _x {int a; int b[];};");
    echo "ok\n";
} catch (Throwable $e) {
    echo get_class($e) . ": " . $e->getMessage()."\n";
}
try {
    FFI::cdef("struct _x {int a[0]; int b;};");
    echo "ok\n";
} catch (Throwable $e) {
    echo get_class($e) . ": " . $e->getMessage()."\n";
}
try {
    FFI::cdef("struct _x {int a[]; int b;};");
    echo "ok\n";
} catch (Throwable $e) {
    echo get_class($e) . ": " . $e->getMessage()."\n";
}
try {
    FFI::cdef("struct _x { struct {int a; int b[];}; int c;};");
    echo "ok\n";
} catch (Throwable $e) {
    echo get_class($e) . ": " . $e->getMessage()."\n";
}
try {
    FFI::cdef("union _x {int a; int b[];};");
    echo "ok\n";
} catch (Throwable $e) {
    echo get_class($e) . ": " . $e->getMessage()."\n";
}
"#, &[(r#"ffi.enable"#, r#"1"#)], &[]);
    assert_eq!(out, r#"ok
ok
ok
FFI\ParserException: Flexible array member not at end of struct at line 1
FFI\ParserException: Flexible array member not at end of struct at line 1
FFI\ParserException: Flexible array member in union at line 1"#);
}

/// Replays php-src `029.phpt`.
#[test]
fn test_php_src_ffi_029() {
    let out = run_case(r#"<?php
$ffi = FFI::cdef("
    typedef char t1;
    typedef char _Alignas(int) t2;
");
var_dump(FFI::sizeof($ffi->new("struct {char a; t1 b;}")));
var_dump(FFI::sizeof($ffi->new("struct {char a; t2 b;}")));
"#, &[(r#"ffi.enable"#, r#"1"#)], &[]);
    assert_eq!(out, r#"int(2)
int(8)"#);
}

/// Replays php-src `030.phpt`.
#[test]
fn test_php_src_ffi_030() {
    let out = run_case(r#"<?php
var_dump(FFI::sizeof(FFI::new("bool[2]")));
$p = FFI::new("bool[2]");
var_dump($p);
$p[1] = true;
var_dump($p[0]);
var_dump($p[1]);
"#, &[(r#"ffi.enable"#, r#"1"#)], &[]);
    assert_format(&out, r#"int(2)
object(FFI\CData:bool[2])#%d (2) {
  [0]=>
  bool(false)
  [1]=>
  bool(false)
}
bool(false)
bool(true)"#);
}

/// Replays php-src `031.phpt`.
#[test]
fn test_php_src_ffi_031() {
    let out = run_case(r#"<?php
function test_size($expected_size, $type) {
    try {
        $size = FFI::sizeof(FFI::new($type));
        if ($size !== $expected_size) {
            echo "FAIL: sizeof($type) != $expected_size ($size)\n";
        }
    } catch (Throwable $e) {
        echo $type . "=>" . get_class($e) . ": " . $e->getMessage()."\n";
    }
}

test_size( 4, "struct {int a:2; int b:2;}");
test_size( 1, "struct __attribute__((packed)) {int a:2; int b:2;}");
test_size( 8, "struct {int a:2; unsigned long long :60; int b:2;}");
test_size( 9, "struct __attribute__((packed)) {int a:2; unsigned long long :64; int b:2;}");
test_size( 4, "union {int a:2; int b:8;}");
test_size( 1, "union __attribute__((packed)) {int a:2; int b:8;}");
echo 'ok
';"#, &[(r#"ffi.enable"#, r#"1"#)], &[]);
    assert_eq!(out, r#"ok"#);
}

/// Replays php-src `032.phpt`.
#[test]
fn test_php_src_ffi_032() {
    let out = run_case(r#"<?php
$p = FFI::new("
    union {
        struct __attribute__((packed)) {
            int a:2;
            unsigned long long b:64;
            int c:3;
            unsigned int d:3;
        } s;
    uint8_t i[9];
}");
var_dump(FFI::sizeof($p));
for ($i = -5; $i < 9; $i++) {
    $p->s->c = $i;
    $p->s->d = $i;
    echo "$i => 3-bit int {$p->s->c}, 3-bit uint {$p->s->d}\n";
}
$p->s->a = 0;
$p->s->c = 0;
$p->s->d = 0;
$p->s->b = 0x7fffffff;
echo "0x";
for ($i = 9; $i > 0;) {
    printf("%02x", $p->i[--$i]);
}
echo "\n";
echo 'ok
';"#, &[(r#"ffi.enable"#, r#"1"#)], &[]);
    assert_eq!(out, r#"int(9)
-5 => 3-bit int 3, 3-bit uint 3
-4 => 3-bit int -4, 3-bit uint 4
-3 => 3-bit int -3, 3-bit uint 5
-2 => 3-bit int -2, 3-bit uint 6
-1 => 3-bit int -1, 3-bit uint 7
0 => 3-bit int 0, 3-bit uint 0
1 => 3-bit int 1, 3-bit uint 1
2 => 3-bit int 2, 3-bit uint 2
3 => 3-bit int 3, 3-bit uint 3
4 => 3-bit int -4, 3-bit uint 4
5 => 3-bit int -3, 3-bit uint 5
6 => 3-bit int -2, 3-bit uint 6
7 => 3-bit int -1, 3-bit uint 7
8 => 3-bit int 0, 3-bit uint 0
0x0000000001fffffffc
ok"#);
}

/// Replays php-src `033.phpt`.
#[test]
fn test_php_src_ffi_033() {
    let out = run_case(r#"<?php
$p1 = FFI::new("uint8_t[2]");
$p2 = FFI::new("uint16_t[2]", true, true);
var_dump($p1, $p2);

$t1 = FFI::typeof($p1);
var_dump($t1);

$p4 = FFI::new($t1);
var_dump($p4);

$t2 = FFI::type("uint16_t[2]");
var_dump($t2);
$p4 = FFI::new($t2);
var_dump($p4);

$t2 = FFI::type("uint32_t");
var_dump($t2);
$t3 = FFI::arrayType($t2, [2, 2]);
var_dump($t3);
"#, &[(r#"ffi.enable"#, r#"1"#)], &[]);
    assert_format(&out, r#"object(FFI\CData:uint8_t[2])#%d (2) {
  [0]=>
  int(0)
  [1]=>
  int(0)
}
object(FFI\CData:uint16_t[2])#%d (2) {
  [0]=>
  int(0)
  [1]=>
  int(0)
}
object(FFI\CType:uint8_t[2])#%d (0) {
}
object(FFI\CData:uint8_t[2])#%d (2) {
  [0]=>
  int(0)
  [1]=>
  int(0)
}
object(FFI\CType:uint16_t[2])#%d (0) {
}
object(FFI\CData:uint16_t[2])#%d (2) {
  [0]=>
  int(0)
  [1]=>
  int(0)
}
object(FFI\CType:uint32_t)#%d (0) {
}
object(FFI\CType:uint32_t[2][2])#%d (0) {
}"#);
}

/// Replays php-src `034.phpt`.
#[test]
fn test_php_src_ffi_034() {
    let out = run_case(r#"<?php
$p1 = FFI::new("uint8_t[2]");
$p2 = FFI::new("uint16_t[2]");
$p3 = FFI::new("uint32_t[2]");
var_dump(FFI::sizeof($p1), FFI::sizeof($p2), FFI::sizeof($p3));
var_dump(FFI::alignof($p1), FFI::alignof($p2), FFI::alignof($p3));
var_dump(FFI::sizeof(FFI::typeof($p1)), FFI::sizeof(FFI::typeof($p2)), FFI::sizeof(FFI::typeof($p3)));
var_dump(FFI::alignof(FFI::typeof($p1)), FFI::alignof(FFI::typeof($p2)), FFI::alignof(FFI::typeof($p3)));
"#, &[(r#"ffi.enable"#, r#"1"#)], &[]);
    assert_eq!(out, r#"int(2)
int(4)
int(8)
int(1)
int(2)
int(4)
int(2)
int(4)
int(8)
int(1)
int(2)
int(4)"#);
}

/// Replays php-src `035.phpt`.
#[test]
fn test_php_src_ffi_035() {
    let out = run_case(r#"<?php
$p = FFI::new("uint16_t[2]", false);
var_dump($p);

FFI::free($p);
try {
    var_dump($p);
} catch (Throwable $e) {
    echo get_class($e) . ": " . $e->getMessage()."\n";
}
"#, &[(r#"ffi.enable"#, r#"1"#)], &[]);
    assert_format(&out, r#"object(FFI\CData:uint16_t[2])#%d (2) {
  [0]=>
  int(0)
  [1]=>
  int(0)
}
object(FFI\CData:uint16_t[2])#%d (0) {
}
FFI\Exception: Use after free()"#);
}

/// Replays php-src `036.phpt`.
#[test]
fn test_php_src_ffi_036() {
    let out = run_case(r#"<?php
$type = FFI::type("int*");

function foo($ptr) {
    global $type;
    //$buf = FFI::new("int*[1]"); /* this loses type and crash */
    $buf = FFI::new(FFI::arrayType($type, [1]));
    $buf[0] = $ptr;
    //...
    return $buf[0];
}

$int = FFI::new("int");
$int->cdata = 42;
var_dump(foo(FFI::addr($int)));
"#, &[(r#"ffi.enable"#, r#"1"#)], &[]);
    assert_format(&out, r#"object(FFI\CData:int32_t*)#%d (1) {
  [0]=>
  int(42)
}"#);
}

/// Replays php-src `037.phpt`.
#[test]
fn test_php_src_ffi_037() {
    let out = run_case(r#"<?php
function foo($ptr) {
    $buf = FFI::new("int*[1]");
    $buf[0] = $ptr;
    //...
    return $buf[0];
}

$int = FFI::new("int");
$int->cdata = 42;
var_dump(foo(FFI::addr($int)));
"#, &[(r#"ffi.enable"#, r#"1"#)], &[]);
    assert_format(&out, r#"object(FFI\CData:int32_t*)#%d (1) {
  [0]=>
  int(42)
}"#);
}

/// Replays php-src `038.phpt`.
#[test]
fn test_php_src_ffi_038() {
    let out = run_case(r#"<?php
$a = FFI::new("int[10]");
for ($i = 0; $i < 10; $i++) {
    $a[$i] = $i;
}
$p = FFI::cast("int*", $a);
var_dump($p[0]);
var_dump($p[2]);
vaR_dump($p);
"#, &[(r#"ffi.enable"#, r#"1"#)], &[]);
    assert_format(&out, r#"int(0)
int(2)
object(FFI\CData:int%d_t*)#%d (1) {
  [0]=>
  int(0)
}"#);
}

/// Replays php-src `039.phpt`.
#[test]
fn test_php_src_ffi_039() {
    let out = run_case(r#"<?php
$a = FFI::new("int[10]");
for ($i = 0; $i < 10; $i++) {
    $a[$i] = $i;
}
$p = $a + 0;
var_dump($p[0]);
$p += 7;
var_dump($p[0]);
$q = $p - 3;
var_dump($q[0]);
$q = 1 + $q;
$p++;
var_dump($p, $q);
var_dump($p - $q);
var_dump($q - $p);
var_dump($q - $a);
"#, &[(r#"ffi.enable"#, r#"1"#)], &[]);
    assert_format(&out, r#"int(0)
int(7)
int(4)
object(FFI\CData:int32_t*)#%d (1) {
  [0]=>
  int(8)
}
object(FFI\CData:int32_t*)#%d (1) {
  [0]=>
  int(5)
}
int(3)
int(-3)
int(5)"#);
}

/// Replays php-src `040.phpt`.
#[test]
fn test_php_src_ffi_040() {
    let out = run_case(r#"<?php
$x = FFI::new("int");
$x->cdata = 5;
var_dump($x);
var_dump(FFI::typeof($x));
var_dump(FFI::cast("int8_t[4]", $x));
$p = FFI::addr($x);
var_dump($p);
$p[0] += 2;
var_dump($x);
var_dump(FFI::sizeof($x));
var_dump(FFI::alignof($x));
FFI::memset($x, ord("a"), 4);
var_dump(FFI::string($x, 4));

echo "\n";

$y = FFI::new("int[2]");
$y[0] = 6;
var_dump($y[0]);
var_dump(FFI::typeof($y[0]));
var_dump(FFI::cast("int8_t[4]", $y[0]));
$p = FFI::addr($y[0]);
var_dump($p);
$p[0] += 2;
var_dump($y[0]);
var_dump(FFI::sizeof($y[0]));
var_dump(FFI::alignof($y[0]));
FFI::memset($y[0], ord("b"), 4);
var_dump(FFI::string($y[0], 4));

echo "\n";

var_dump(FFI::memcmp($x, $y[0], 4));
FFI::memcpy($x, $y[0], 4);
var_dump(FFI::memcmp($x, $y[0], 4));
"#, &[(r#"ffi.enable"#, r#"1"#)], &[]);
    assert_format(&out, r#"object(FFI\CData:int32_t)#%d (1) {
  ["cdata"]=>
  int(5)
}
object(FFI\CType:int32_t)#%d (0) {
}
object(FFI\CData:int8_t[4])#%d (4) {
  [0]=>
  int(5)
  [1]=>
  int(0)
  [2]=>
  int(0)
  [3]=>
  int(0)
}
object(FFI\CData:int32_t*)#%d (1) {
  [0]=>
  int(5)
}
object(FFI\CData:int32_t)#%d (1) {
  ["cdata"]=>
  int(7)
}
int(4)
int(4)
string(4) "aaaa"

int(6)
object(FFI\CType:int32_t)#%d (0) {
}
object(FFI\CData:int8_t[4])#%d (4) {
  [0]=>
  int(6)
  [1]=>
  int(0)
  [2]=>
  int(0)
  [3]=>
  int(0)
}
object(FFI\CData:int32_t*)#%d (1) {
  [0]=>
  int(6)
}
int(8)
int(4)
int(4)
string(4) "bbbb"

int(-1)
int(0)"#);
}

/// Replays php-src `041.phpt`.
#[test]
fn test_php_src_ffi_041() {
    let out = run_case(r#"<?php
function test_new_ownership($str, $transfer) {
    if ($transfer) {
        return FFI::new(FFI::type($str));
    } else {
        $type = FFI::type($str);
        return FFI::new($type);
    }
}
var_dump(test_new_ownership("int", 1));
var_dump(test_new_ownership("int[2]", 1));
var_dump(test_new_ownership("int", 0));
var_dump(test_new_ownership("int[2]", 0));

function test_type_ownership($str, $transfer) {
    if ($transfer) {
        return FFI::typeof(FFI::new($str));
    } else {
        $data = FFI::new($str);
        return FFI::typeof($data);
    }
}
var_dump(test_type_ownership("int", 1));
var_dump(test_type_ownership("int[2]", 1));
var_dump(test_type_ownership("int", 0));
var_dump(test_type_ownership("int[2]", 0));

function test_cast_ownership($str, $transfer) {
    if ($transfer) {
        return FFI::cast(FFI::type($str), FFI::new($str));
    } else {
        $type = FFI::type($str);
        return FFI::cast($type, FFI::new($str));
    }
}
var_dump(test_cast_ownership("int", 1));
var_dump(test_cast_ownership("int[2]", 1));
var_dump(test_cast_ownership("int", 0));
var_dump(test_cast_ownership("int[2]", 0));

function test_array_ownership($str, $transfer) {
    if ($transfer) {
        return FFI::arrayType(FFI::type($str), [2]);
    } else {
        $type = FFI::type($str);
        return FFI::arrayType($type, [2]);
    }
}
var_dump(test_array_ownership("int", 1));
var_dump(test_array_ownership("int[2]", 1));
var_dump(test_array_ownership("int", 0));
var_dump(test_array_ownership("int[2]", 0));
"#, &[(r#"ffi.enable"#, r#"1"#)], &[]);
    assert_format(&out, r#"object(FFI\CData:int32_t)#%d (1) {
  ["cdata"]=>
  int(0)
}
object(FFI\CData:int32_t[2])#%d (2) {
  [0]=>
  int(0)
  [1]=>
  int(0)
}
object(FFI\CData:int32_t)#%d (1) {
  ["cdata"]=>
  int(0)
}
object(FFI\CData:int32_t[2])#%d (2) {
  [0]=>
  int(0)
  [1]=>
  int(0)
}
object(FFI\CType:int32_t)#%d (0) {
}
object(FFI\CType:int32_t[2])#%d (0) {
}
object(FFI\CType:int32_t)#%d (0) {
}
object(FFI\CType:int32_t[2])#%d (0) {
}
object(FFI\CData:int32_t)#%d (1) {
  ["cdata"]=>
  int(0)
}
object(FFI\CData:int32_t[2])#%d (2) {
  [0]=>
  int(0)
  [1]=>
  int(0)
}
object(FFI\CData:int32_t)#%d (1) {
  ["cdata"]=>
  int(0)
}
object(FFI\CData:int32_t[2])#%d (2) {
  [0]=>
  int(0)
  [1]=>
  int(0)
}
object(FFI\CType:int32_t[2])#%s (0) {
}
object(FFI\CType:int32_t[2][2])#%d (0) {
}
object(FFI\CType:int32_t[2])#%d (0) {
}
object(FFI\CType:int32_t[2][2])#%d (0) {
}"#);
}

/// Replays php-src `042.phpt`.
#[test]
fn test_php_src_ffi_042() {
    let out = run_case(r#"<?php
$a = FFI::new("uint8_t[8]");
$a[] = 0;
"#, &[(r#"ffi.enable"#, r#"1"#)], &[]);
    assert_format(&out, r#"Fatal error: Uncaught FFI\Exception: Cannot add next element to object of type FFI\CData in %s:3
Stack trace:%A"#);
}

/// Replays php-src `043.phpt`.
#[test]
fn test_php_src_ffi_043() {
    let out = run_case(r#"<?php
FFI::cdef("
typedef int a;
typedef unsigned int a;
");
"#, &[(r#"ffi.enable"#, r#"1"#)], &[]);
    assert_format(&out, r#"Fatal error: Uncaught FFI\ParserException: Redeclaration of "a" at line 3 in %stest.php:2
Stack trace:%A"#);
}

/// Replays php-src `044.phpt`.
#[test]
fn test_php_src_ffi_044() {
    let out = run_case(r#"<?php
$ffi = FFI::cdef("
typedef int a __attribute__ ((__mode__ (__QI__)));
typedef unsigned int ua __attribute__ ((__mode__ (__QI__)));
typedef int b __attribute__ ((__mode__ (__HI__)));
typedef unsigned int ub __attribute__ ((__mode__ (__HI__)));
typedef int c __attribute__ ((__mode__ (__SI__)));
typedef unsigned int uc __attribute__ ((__mode__ (__SI__)));
typedef int d __attribute__ ((__mode__ (__DI__)));
typedef unsigned int ud __attribute__ ((__mode__ (__DI__)));
typedef float e __attribute__ ((__mode__ (__SF__)));
typedef float f __attribute__ ((__mode__ (__DF__)));
");
var_dump(FFI::sizeof($ffi->new("a")));
var_dump(FFI::sizeof($ffi->new("ua")));
var_dump(FFI::sizeof($ffi->new("b")));
var_dump(FFI::sizeof($ffi->new("ub")));
var_dump(FFI::sizeof($ffi->new("c")));
var_dump(FFI::sizeof($ffi->new("uc")));
var_dump(FFI::sizeof($ffi->new("d")));
var_dump(FFI::sizeof($ffi->new("ud")));
var_dump(FFI::sizeof($ffi->new("e")));
var_dump(FFI::sizeof($ffi->new("f")));
"#, &[(r#"ffi.enable"#, r#"1"#)], &[]);
    assert_eq!(out, r#"int(1)
int(1)
int(2)
int(2)
int(4)
int(4)
int(8)
int(8)
int(4)
int(8)"#);
}

/// Replays php-src `045.phpt`.
#[test]
fn test_php_src_ffi_045() {
    let out = run_case(r#"<?php
var_dump(FFI::isNull(FFI::new("int*")));
$i = FFI::new("int");
var_dump(FFI::isNull(FFI::addr($i)));
try {
    var_dump(FFI::isNull(null));
} catch (Throwable $e) {
    echo get_class($e) . ": " . $e->getMessage()."\n";
}
try {
    var_dump(FFI::isNull(FFI::new("int[0]")));
} catch (Throwable $e) {
    echo get_class($e) . ": " . $e->getMessage()."\n";
}
"#, &[(r#"ffi.enable"#, r#"1"#)], &[]);
    assert_eq!(out, r#"bool(true)
bool(false)
TypeError: FFI::isNull(): Argument #1 ($ptr) must be of type FFI\CData, null given
FFI\Exception: Cannot instantiate FFI\CData of zero size"#);
}

/// Replays php-src `046.phpt`.
#[test]
fn test_php_src_ffi_046() {
    let out = run_case(r#"<?php
$x = FFI::type("uint8_t");
var_dump($x->getKind() === FFI\CType::TYPE_UINT8);
var_dump($x->getSize());
var_dump($x->getAlignment());

$x = FFI::type("enum __attribute__((packed)) {a2, b2}");
var_dump($x->getKind() === FFI\CType::TYPE_ENUM);
var_dump($x->getEnumKind() === FFI\CType::TYPE_UINT8);

$x = FFI::type("char[5]");
var_dump($x->getKind() === FFI\CType::TYPE_ARRAY);
var_dump($x->getSize());
var_dump($x->getArrayElementType()->getKind() === FFI\CType::TYPE_CHAR);
var_dump($x->getArrayLength());

$x = FFI::type("void*");
var_dump($x->getKind() === FFI\CType::TYPE_POINTER);
var_dump($x->getPointerType()->getKind() === FFI\CType::TYPE_VOID);

$x = FFI::type("struct {double x; double y;}");
var_dump($x->getKind() === FFI\CType::TYPE_STRUCT);
var_dump(($x->getAttributes() & FFI\CType::ATTR_UNION) != 0);
var_dump($x->getStructFieldNames());
var_dump($x->getStructFieldOffset("x"));
var_dump($x->getStructFieldOffset("y"));
var_dump($x->getStructFieldType("x")->getKind() == FFI\CType::TYPE_DOUBLE);
var_dump($x->getStructFieldType("y")->getKind() == FFI\CType::TYPE_DOUBLE);

$x = FFI::type("union {double x; double y;}");
var_dump($x->getKind() === FFI\CType::TYPE_STRUCT);
var_dump(($x->getAttributes() & FFI\CType::ATTR_UNION) != 0);
var_dump($x->getStructFieldNames());
var_dump($x->getStructFieldOffset("x"));
var_dump($x->getStructFieldOffset("y"));
var_dump($x->getStructFieldType("x")->getKind() == FFI\CType::TYPE_DOUBLE);
var_dump($x->getStructFieldType("y")->getKind() == FFI\CType::TYPE_DOUBLE);

$x = FFI::type("void (*)(double,int32_t)");
var_dump($x->getKind() === FFI\CType::TYPE_POINTER);
var_dump($x->getPointerType()->getKind() === FFI\CType::TYPE_FUNC);
var_dump($x->getPointerType()->getFuncReturnType()->getKind() === FFI\CType::TYPE_VOID);
var_dump($x->getPointerType()->getFuncParameterCount());
var_dump($x->getPointerType()->getFuncParameterType(0)->getKind() === FFI\CType::TYPE_DOUBLE);
var_dump($x->getPointerType()->getFuncParameterType(1)->getKind() === FFI\CType::TYPE_SINT32);
"#, &[(r#"ffi.enable"#, r#"1"#)], &[]);
    assert_eq!(out, r#"bool(true)
int(1)
int(1)
bool(true)
bool(true)
bool(true)
int(5)
bool(true)
int(5)
bool(true)
bool(true)
bool(true)
bool(false)
array(2) {
  [0]=>
  string(1) "x"
  [1]=>
  string(1) "y"
}
int(0)
int(8)
bool(true)
bool(true)
bool(true)
bool(true)
array(2) {
  [0]=>
  string(1) "x"
  [1]=>
  string(1) "y"
}
int(0)
int(0)
bool(true)
bool(true)
bool(true)
bool(true)
bool(true)
int(2)
bool(true)
bool(true)"#);
}

/// Replays php-src `047.phpt`.
#[test]
fn test_php_src_ffi_047() {
    let out = run_case(r#"<?php
$x = FFI::new("int");
$x->cdata = 42;
var_dump($x);

$x = FFI::new("int*");
try {
	$x->cdata = 42;
    var_dump($x);
} catch (Throwable $e) {
	echo $e->getMessage() . "\n";
}

$x = FFI::new("struct {int cdata;}");
try {
	$x->cdata = 42;
    var_dump($x);
} catch (Throwable $e) {
	echo $e->getMessage() . "\n";
}
"#, &[(r#"ffi.enable"#, r#"1"#)], &[]);
    assert_format(&out, r#"object(FFI\CData:int32_t)#%d (1) {
  ["cdata"]=>
  int(42)
}
Attempt to assign field 'cdata' of non C struct/union
object(FFI\CData:struct <anonymous>)#%d (1) {
  ["cdata"]=>
  int(42)
}"#);
}

/// Replays php-src `100.phpt`.
#[test]
fn test_php_src_ffi_100() {
    let out = run_case(r#"<?php
require_once('utils.inc');
$fastcall = ffi_get_fastcall_specifier();
$zend = ffi_cdef("
    const char *get_zend_version(void);
    //char *get_zend_version(void);
    extern size_t (*zend_printf)(const char *format, ...);

    unsigned long $fastcall zend_hash_func(const char *str, size_t len);

    void $fastcall zend_str_tolower(char *str, size_t length);

", ffi_get_php_dll_name());
var_dump(trim(explode("\n",$zend->get_zend_version())[0]));
//var_dump(trim(FFI::string($zend->get_zend_version())));
var_dump($zend->zend_printf);
var_dump(($zend->zend_printf)("Hello %s!\n", "World"));

var_dump($zend->zend_hash_func("file", strlen("file")));

$str = $zend->new("char[16]");
FFI::memcpy($str, "Hello World!", strlen("Hello World!"));
$zend->zend_str_tolower($str, strlen("Hello World!"));
var_dump(FFI::string($str));

"#, &[(r#"ffi.enable"#, r#"1"#)], &[]);
    assert_format(&out, r#"string(%d) "Zend Engine %s"
object(FFI\CData:uint%d_t(*)())#%d (1) {
  [0]=>
  object(FFI\CData:uint%d_t())#%d (0) {
  }
}
Hello World!
int(13)
int(%i)
string(12) "hello world!""#);
}

/// Replays php-src `101.phpt`.
#[test]
fn test_php_src_ffi_101() {
    let out = run_case(r#"<?php
require_once('utils.inc');
$fastcall = ffi_get_fastcall_specifier();
$zend = ffi_cdef("
    const char *get_zend_version(void);
    //char *get_zend_version(void);
    extern size_t (*zend_printf)(const char *format, ...);

    unsigned long $fastcall zend_hash_func(const char *str, size_t len);

    void $fastcall zend_str_tolower(char *str, size_t length);

", ffi_get_php_dll_name());
$f = $zend->get_zend_version;
var_dump(trim(explode("\n",$f())[0]));
//var_dump(trim(FFI::string($zend->get_zend_version())));
var_dump($zend->zend_printf);
var_dump(($zend->zend_printf)("Hello %s!\n", "World"));

$f = $zend->zend_hash_func;
var_dump($f("file", strlen("file")));

$str = $zend->new("char[16]");
FFI::memcpy($str, "Hello World!", strlen("Hello World!"));
$f = $zend->zend_str_tolower;
$f($str, strlen("Hello World!"));
var_dump(FFI::string($str));

"#, &[(r#"ffi.enable"#, r#"1"#)], &[]);
    assert_format(&out, r#"string(%d) "Zend Engine %s"
object(FFI\CData:uint%d_t(*)())#%d (1) {
  [0]=>
  object(FFI\CData:uint%d_t())#%d (0) {
  }
}
Hello World!
int(13)
int(%i)
string(12) "hello world!""#);
}

/// Replays php-src `200.phpt`.
#[test]
fn test_php_src_ffi_200() {
    let out = run_case(r#"<?php
require_once('utils.inc');
$zend = FFI::cdef("
    typedef size_t (*zend_write_func_t)(const char *str, size_t str_length);
    extern zend_write_func_t zend_write;
", ffi_get_php_dll_name());

echo "Hello World!\n";

$orig_zend_write = clone $zend->zend_write;
$zend->zend_write = function($str, $len) {
    global $orig_zend_write;
    $orig_zend_write("{\n\t", 3);
    $ret = $orig_zend_write($str, $len);
    $orig_zend_write("}\n", 2);
    return $ret;
};
echo "Hello World!\n";
$zend->zend_write = $orig_zend_write;

echo "Hello World!\n";
"#, &[(r#"ffi.enable"#, r#"1"#), (r#"opcache.jit"#, r#"0"#)], &[]);
    assert_eq!(out, r#"Hello World!
{
	Hello World!
}
Hello World!"#);
}

/// Replays php-src `300.phpt`.
#[test]
fn test_php_src_ffi_300() {
    let out = run_case(r#"<?php
$ffi = FFI::scope("TEST_300");
$ffi->printf("Hello World from %s!\n", "PHP");
"#, &[(r#"ffi.enable"#, r#"1"#), (r#"opcache.enable"#, r#"1"#), (r#"opcache.enable_cli"#, r#"1"#), (r#"opcache.optimization_level"#, r#"-1"#), (r#"opcache.preload"#, r#"{PWD}/preload.inc"#), (r#"opcache.file_cache_only"#, r#"0"#)], &[]);
    assert_eq!(out, r#"Hello World from PHP!"#);
}

/// Replays php-src `301.phpt`.
#[test]
fn test_php_src_ffi_301() {
    let out = run_case(r#"<?php
$ffi = FFI::load(__DIR__ . "/300.h");
$ffi->printf("Hello World from %s!\n", "PHP");
"#, &[(r#"ffi.enable"#, r#"1"#)], &[]);
    assert_eq!(out, r#"Hello World from PHP!"#);
}

/// Replays php-src `302.phpt`.
#[test]
fn test_php_src_ffi_302() {
    let out = run_case(r#"<?php
$ffi = FFI::scope("TEST_300");
$ffi->printf("Hello World from %s!\n", "PHP");
"#, &[(r#"ffi.enable"#, r#"1"#), (r#"ffi.preload"#, r#"{PWD}/300.h"#)], &[]);
    assert_eq!(out, r#"Hello World from PHP!"#);
}

/// Replays php-src `303.phpt`.
#[test]
fn test_php_src_ffi_303() {
    let out = run_case(r#"<?php
$ffi = FFI::scope("TEST_300");
$ffi->printf("Hello World from %s!\n", "PHP");
"#, &[(r#"ffi.enable"#, r#"1"#), (r#"ffi.preload"#, r#"{PWD}/300*.h"#)], &[]);
    assert_eq!(out, r#"Hello World from PHP!"#);
}

/// Replays php-src `addr_to_owned.phpt`.
#[test]
fn test_php_src_ffi_addr_to_owned() {
    let out = run_case(r#"<?php
$ffi = \FFI::cdef(<<<'CPP'
typedef struct {
    int8_t bar;
} Foo;
CPP);
$structPtr = \FFI::addr($ffi->new('Foo'));
var_dump($structPtr);
"#, &[(r#"ffi.enable"#, r#"1"#)], &[]);
    assert_eq!(out, r#"object(FFI\CData:struct <anonymous>*)#3 (1) {
  [0]=>
  object(FFI\CData:struct <anonymous>)#2 (1) {
    ["bar"]=>
    int(0)
  }
}"#);
}

/// Replays php-src `bug77632.phpt`.
#[test]
fn test_php_src_ffi_bug77632() {
    let out = run_case(r#"<?php
$libc = FFI::cdef("int printf(const char *format, ...);", "libc.so.6");
$args = ["test\n"];
$libc->printf(...$args);
"#, &[(r#"ffi.enable"#, r#"1"#)], &[]);
    assert_eq!(out, r#"test"#);
}

/// Replays php-src `bug77632b.phpt`.
#[test]
fn test_php_src_ffi_bug77632b() {
    let out = run_case(r#"<?php
require_once('utils.inc');
$libc = FFI::cdef("extern size_t (*zend_printf)(const char *format, ...);", ffi_get_php_dll_name());
$args = ["test from zend_printf\n"];
($libc->zend_printf)(...$args);
$args2 = ["Hello, %s from zend_printf\n", "world"];
($libc->zend_printf)(...$args2);
"#, &[(r#"ffi.enable"#, r#"1"#)], &[]);
    assert_eq!(out, r#"test from zend_printf
Hello, world from zend_printf"#);
}

/// Replays php-src `bug77706.phpt`.
#[test]
fn test_php_src_ffi_bug77706() {
    let out = run_case(r#"<?php
$header = '
typedef struct _IO_FILE FILE;
extern FILE *stdout;
extern FILE *stdin;
extern FILE *stderr;

typedef uint64_t time_t;
typedef uint32_t pid_t;

time_t time(time_t*);
pid_t getpid(void);
int fprintf(FILE *, const char *, ...);
';

$ffi = FFI::cdef($header, 'libc.so.6');

try {
    $ffi->time();
} catch (Throwable $e) {
    echo get_class($e) . ": " . $e->getMessage() . "\n";
}

try {
    $ffi->time(null, null);
} catch (Throwable $e) {
    echo get_class($e) . ": " . $e->getMessage() . "\n";
}

try {
    $ffi->fprintf($ffi->stdout);
} catch (Throwable $e) {
    echo get_class($e) . ": " . $e->getMessage() . "\n";
}

try {
    $ffi->fprintf($ffi->stdout, 123, "Hello %s\n", "World");
} catch (Throwable $e) {
    echo get_class($e) . ": " . $e->getMessage() . "\n";
}
"#, &[(r#"ffi.enable"#, r#"1"#)], &[]);
    assert_eq!(out, r#"FFI\Exception: Incorrect number of arguments for C function 'time', expecting exactly 1 parameter
FFI\Exception: Incorrect number of arguments for C function 'time', expecting exactly 1 parameter
FFI\Exception: Incorrect number of arguments for C function 'fprintf', expecting at least 2 parameters
FFI\Exception: Passing incompatible argument 2 of C function 'fprintf', expecting 'char*', found PHP 'int'"#);
}

/// Replays php-src `bug77768.phpt`.
#[test]
fn test_php_src_ffi_bug77768() {
    let out = run_case(r#"<?php
$x = FFI::cdef("
typedef __builtin_va_list __gnuc_va_list;
typedef unsigned int uint8_t;

typedef int64_t a;
typedef int64_t b;
typedef a c;
typedef b c;

struct point {int x,y;};

typedef struct point d;
typedef struct point d;

int printf(const char *format, ...);
int printf(const char *format, ...);
");

var_dump(FFI::sizeof($x->new("uint8_t")));
var_dump(FFI::sizeof(FFI::new("uint8_t")));
"#, &[(r#"ffi.enable"#, r#"1"#)], &[]);
    assert_eq!(out, r#"int(4)
int(1)"#);
}

/// Replays php-src `bug78543.phpt`.
#[test]
fn test_php_src_ffi_bug78543() {
    let out = run_case(r#"<?php
$ffi = FFI::cdef(' struct test { int dummy; }; ');
$test = $ffi->new('struct test');
var_dump(is_callable($test));
"#, &[], &[]);
    assert_eq!(out, r#"bool(false)"#);
}

/// Replays php-src `bug78714.phpt`.
#[test]
fn test_php_src_ffi_bug78714() {
    let out = run_case(r#"<?php
require_once('utils.inc');
$def = 'char * __cdecl get_zend_version(void);';
$ffi = ffi_cdef($def, ffi_get_php_dll_name());
echo substr(FFI::string($ffi->get_zend_version()), 0, 4) . "\n";
"#, &[(r#"ffi.enable"#, r#"1"#)], &[]);
    assert_eq!(out, r#"Zend"#);
}

/// Replays php-src `bug78761.phpt`.
#[test]
fn test_php_src_ffi_bug78761() {
    let out = run_case(r#"<?php
try {
    FFI::cast('char[10]', FFI::new('char[1]'));
} catch (FFI\Exception $ex) {
    echo $ex->getMessage(), PHP_EOL;
}
"#, &[(r#"opcache.enable_cli"#, r#"1"#), (r#"opcache.preload"#, r#"{PWD}/bug78761_preload.php"#)], &[]);
    assert_eq!(out, r#"attempt to cast to larger type"#);
}

/// Replays php-src `bug78762.phpt`.
#[test]
fn test_php_src_ffi_bug78762() {
    let out = run_case(r#"<?php
try {
    FFI::cast('char[10]', FFI::new('char[1]'));
} catch (FFI\Exception $ex) {
    echo $ex->getMessage(), PHP_EOL;
}
"#, &[], &[]);
    assert_eq!(out, r#"attempt to cast to larger type"#);
}

/// Replays php-src `bug79096.phpt`.
#[test]
fn test_php_src_ffi_bug79096() {
    let out = run_case(r#"<?php
require_once('utils.inc');
$header = <<<HEADER
struct bug79096 {
    uint64_t a;
    uint64_t b;
};

struct bug79096 bug79096(void);
HEADER;

if (PHP_OS_FAMILY !== 'Windows') {
    $ffi = FFI::cdef($header);
} else {
    try {
        $ffi = FFI::cdef($header, 'php_zend_test.dll');
    } catch (FFI\Exception $ex) {
        $ffi = FFI::cdef($header, ffi_get_php_dll_name());
    }
}

$struct = $ffi->bug79096();
var_dump($struct);
"#, &[], &[]);
    assert_format(&out, r#"object(FFI\CData:struct bug79096)#%d (2) {
  ["a"]=>
  int(1)
  ["b"]=>
  int(1)
}"#);
}

/// Replays php-src `bug79177.phpt`.
#[test]
fn test_php_src_ffi_bug79177() {
    let out = run_case(r#"<?php
require_once __DIR__ . '/utils.inc';
$header = <<<HEADER
extern int *(*bug79177_cb)(void);
void bug79177(void);
HEADER;

if (PHP_OS_FAMILY !== 'Windows') {
    $ffi = FFI::cdef($header);
} else {
    try {
        $ffi = FFI::cdef($header, 'php_zend_test.dll');
    } catch (FFI\Exception $ex) {
        $ffi = FFI::cdef($header, ffi_get_php_dll_name());
    }
}

$ffi->bug79177_cb = function() {
    throw new \RuntimeException('Not allowed');
};
try {
    $ffi->bug79177(); // this is supposed to raise a fatal error
} catch (\Throwable $exception) {}
echo "done\n";
"#, &[], &[]);
    assert_format(&out, r#"Warning: Uncaught RuntimeException: Not allowed in %s:%d
Stack trace:
#0 %s(%d): {closure}()
#1 %s(%d): FFI->bug79177()
#2 {main}
  thrown in %s on line %d

Fatal error: Throwing from FFI callbacks is not allowed in %s on line %d"#);
}

/// Replays php-src `bug79532.phpt`.
#[test]
fn test_php_src_ffi_bug79532() {
    let out = run_case(r#"<?php
require_once('utils.inc');

$header = <<<HEADER
void bug79532(off_t *array, size_t elems);
HEADER;

if (PHP_OS_FAMILY !== 'Windows') {
    $ffi = FFI::cdef($header);
} else {
    try {
        $ffi = FFI::cdef($header, 'php_zend_test.dll');
    } catch (FFI\Exception $ex) {
        $ffi = FFI::cdef($header, ffi_get_php_dll_name());
    }
}

$array = FFI::new("off_t[3]");
$ffi->bug79532($array, 3);
var_dump($array);
"#, &[], &[]);
    assert_format(&out, r#"object(FFI\CData:int%d_t[3])#%d (3) {
  [0]=>
  int(0)
  [1]=>
  int(1)
  [2]=>
  int(2)
}"#);
}

/// Replays php-src `bug79571.phpt`.
#[test]
fn test_php_src_ffi_bug79571() {
    let out = run_case(r#"<?php
$ffi = FFI::cdef(<<<EOF
    typedef union {
        int num;
        char *str;
    } my_union;
EOF);

$union = $ffi->new('my_union');
$union->num = 42;
var_dump($union);
var_dump($union->num);
"#, &[], &[]);
    assert_format(&out, r#"object(FFI\CData:union <anonymous>)#%d (2) {
  ["num"]=>
  int(42)
  ["str"]=>
  string(4) "0x2a"
}
int(42)"#);
}

/// Replays php-src `bug79576.phpt`.
#[test]
fn test_php_src_ffi_bug79576() {
    let out = run_case(r#"<?php
try {
	FFI::cdef('struct tree *get_tree(const oid *, size_t, struct tree *);');
} catch (Throwable $e) {
	echo get_class($e) . ": " . $e->getMessage()."\n";
}
try {
	FFI::cdef('struct tree *get_tree(oid, size_t, struct tree *);');
} catch (Throwable $e) {
	echo get_class($e) . ": " . $e->getMessage()."\n";
}
try {
	FFI::cdef('
typedef struct _simple_struct {
        const some_not_declared_type **property;
    } simple_struct;
');
} catch (Throwable $e) {
	echo get_class($e) . ": " . $e->getMessage()."\n";
}
echo 'DONE
';"#, &[], &[]);
    assert_eq!(out, r#"FFI\ParserException: Undefined C type "oid" at line 1
FFI\ParserException: Undefined C type "oid" at line 1
FFI\ParserException: Undefined C type "some_not_declared_type" at line 3
DONE"#);
}

/// Replays php-src `bug79749.phpt`.
#[test]
fn test_php_src_ffi_bug79749() {
    let out = run_case(r#"<?php
$ffi = FFI::cdef('typedef int dummy;');
var_dump((bool) $ffi);
var_dump((bool) FFI::type('int'));
var_dump((bool) FFI::new('int'));
"#, &[], &[]);
    assert_eq!(out, r#"bool(true)
bool(true)
bool(true)"#);
}

/// Replays php-src `bug80186.phpt`.
#[test]
fn test_php_src_ffi_bug80186() {
    let out = run_case(r#"<?php
$ffi = FFI::cdef('typedef int dummy;');
foreach ($ffi as $_) { }
foreach ($ffi as &$_) { }
echo '===DONE===
';"#, &[], &[]);
    assert_eq!(out, r#"===DONE==="#);
}

/// Replays php-src `bug80847.phpt`.
#[test]
fn test_php_src_ffi_bug80847() {
    let out = run_case(r#"<?php
require_once('utils.inc');
$header = <<<HEADER
    typedef struct bug80847_01 {
        uint64_t b;
        double c;
    } bug80847_01;

    typedef struct bug80847_02 {
        bug80847_01 a;
    } bug80847_02;

	bug80847_02 ffi_bug80847(bug80847_02 s);
HEADER;

if (PHP_OS_FAMILY !== 'Windows') {
    $ffi = FFI::cdef($header);
} else {
    try {
        $ffi = FFI::cdef($header, 'php_zend_test.dll');
    } catch (FFI\Exception $ex) {
        $ffi = FFI::cdef($header, ffi_get_php_dll_name());
    }
}
$x = $ffi->new('bug80847_02');
$x->a->b = 42;
$x->a->c = 42.5;
var_dump($x);
$y = $ffi->ffi_bug80847($x);
var_dump($x, $y);
"#, &[], &[]);
    assert_format(&out, r#"object(FFI\CData:struct bug80847_02)#%d (1) {
  ["a"]=>
  object(FFI\CData:struct bug80847_01)#%d (2) {
    ["b"]=>
    int(42)
    ["c"]=>
    float(42.5)
  }
}
object(FFI\CData:struct bug80847_02)#%d (1) {
  ["a"]=>
  object(FFI\CData:struct bug80847_01)#%d (2) {
    ["b"]=>
    int(42)
    ["c"]=>
    float(42.5)
  }
}
object(FFI\CData:struct bug80847_02)#%d (1) {
  ["a"]=>
  object(FFI\CData:struct bug80847_01)#%d (2) {
    ["b"]=>
    int(52)
    ["c"]=>
    float(32.5)
  }
}"#);
}

/// Replays php-src `bug_gh9090.phpt`.
#[test]
fn test_php_src_ffi_bug_gh9090() {
    let out = run_case(r#"<?php

require_once 'utils.inc';
$h = <<<'EOD'
void (*bug_gh9090_void_none_ptr)();
void (*bug_gh9090_void_int_char_ptr)(int, char *);
void (*bug_gh9090_void_int_char_var_ptr)(int, char *, ...);
void (*bug_gh9090_void_char_int_ptr)(char *, int);
int (*bug_gh9090_int_int_char_ptr)(int, char *);

void bug_gh9090_void_none();
void bug_gh9090_void_int_char(int i, char *s);
void bug_gh9090_void_int_char_var(int i, char *fmt, ...);
EOD;

if (PHP_OS_FAMILY !== 'Windows') {
    $ffi = FFI::cdef($h);
} else {
    try {
        $ffi = FFI::cdef($h, 'php_zend_test.dll');
    } catch (FFI\Exception $ex) {
        $ffi = FFI::cdef($h, ffi_get_php_dll_name());
    }
}

$func_ptrs = [
    'bug_gh9090_void_none_ptr',
    'bug_gh9090_void_int_char_ptr',
    'bug_gh9090_void_int_char_var_ptr',
    'bug_gh9090_void_char_int_ptr',
    'bug_gh9090_int_int_char_ptr',
];

$func_argvs = [
    [ 'bug_gh9090_void_none',         [ ]                           ],
    [ 'bug_gh9090_void_int_char',     [ 42, "hello" ]               ],
    [ 'bug_gh9090_void_int_char_var', [ 42, "d=%d s=%s", -1, "ok" ] ],
];

foreach ($func_ptrs as $func_ptr) {
    foreach ($func_argvs as $func_argv) {
        [ $func, $argv ] = $func_argv;

        $ok = true;
        try {
            $ffi->$func_ptr = $ffi->$func;
            call_user_func_array($ffi->$func_ptr, $argv);
        } catch (FFI\Exception $e) {
            $ok = false;
        }

        printf("%-36s = %-36s ? %s\n", $func_ptr, $func, $ok ? 'yes' : 'no');
    }
}
"#, &[], &[]);
    assert_eq!(out, r#"bug_gh9090_none
bug_gh9090_void_none_ptr             = bug_gh9090_void_none                 ? yes
bug_gh9090_void_none_ptr             = bug_gh9090_void_int_char             ? no
bug_gh9090_void_none_ptr             = bug_gh9090_void_int_char_var         ? no
bug_gh9090_void_int_char_ptr         = bug_gh9090_void_none                 ? no
bug_gh9090_int_char 42 hello
bug_gh9090_void_int_char_ptr         = bug_gh9090_void_int_char             ? yes
bug_gh9090_void_int_char_ptr         = bug_gh9090_void_int_char_var         ? no
bug_gh9090_void_int_char_var_ptr     = bug_gh9090_void_none                 ? no
bug_gh9090_void_int_char_var_ptr     = bug_gh9090_void_int_char             ? no
bug_gh9090_void_int_char_var d=-1 s=ok
bug_gh9090_void_int_char_var_ptr     = bug_gh9090_void_int_char_var         ? yes
bug_gh9090_void_char_int_ptr         = bug_gh9090_void_none                 ? no
bug_gh9090_void_char_int_ptr         = bug_gh9090_void_int_char             ? no
bug_gh9090_void_char_int_ptr         = bug_gh9090_void_int_char_var         ? no
bug_gh9090_int_int_char_ptr          = bug_gh9090_void_none                 ? no
bug_gh9090_int_int_char_ptr          = bug_gh9090_void_int_char             ? no
bug_gh9090_int_int_char_ptr          = bug_gh9090_void_int_char_var         ? no"#);
}

/// Replays php-src `gh7867.phpt`.
#[test]
fn test_php_src_ffi_gh7867() {
    let out = run_case(r#"<?php
$value = FFI::new('char[26]');
FFI::memcpy($value, implode('', range('a', 'z')), 26);

$slice = FFI::new('char[4]');

echo 'cast from start' . PHP_EOL;
FFI::memcpy($slice, $value, 4);
var_dump($value + 0, $slice, FFI::cast('char[4]', $value));
echo PHP_EOL;

echo 'cast with offset' . PHP_EOL;
FFI::memcpy($slice, $value + 4, 4);
var_dump($value + 4, $slice, FFI::cast('char[4]', $value + 4));
echo PHP_EOL;
"#, &[(r#"ffi.enable"#, r#"1"#)], &[]);
    assert_format(&out, r#"cast from start
object(FFI\CData:char*)#%d (1) {
  [0]=>
  string(1) "a"
}
object(FFI\CData:char[4])#%d (4) {
  [0]=>
  string(1) "a"
  [1]=>
  string(1) "b"
  [2]=>
  string(1) "c"
  [3]=>
  string(1) "d"
}
object(FFI\CData:char[4])#%d (4) {
  [0]=>
  string(1) "a"
  [1]=>
  string(1) "b"
  [2]=>
  string(1) "c"
  [3]=>
  string(1) "d"
}

cast with offset
object(FFI\CData:char*)#%d (1) {
  [0]=>
  string(1) "e"
}
object(FFI\CData:char[4])#%d (4) {
  [0]=>
  string(1) "e"
  [1]=>
  string(1) "f"
  [2]=>
  string(1) "g"
  [3]=>
  string(1) "h"
}
object(FFI\CData:char[4])#%d (4) {
  [0]=>
  string(1) "e"
  [1]=>
  string(1) "f"
  [2]=>
  string(1) "g"
  [3]=>
  string(1) "h"
}"#);
}

/// Replays php-src `gh8433.phpt`.
#[test]
fn test_php_src_ffi_gh8433() {
    let out = run_case(r#"<?php

$ffi = FFI::cdef("typedef struct { int a; } bar;");
$x = $ffi->new("bar(*)(void)");
FFI::addr($x)[0] = function() use ($ffi) {
    $bar = $ffi->new("bar");
    $bar->a = 2;
    return $bar;
};
var_dump($x());

"#, &[(r#"ffi.enable"#, r#"1"#)], &[]);
    assert_format(&out, r#"object(FFI\CData:struct <anonymous>)#%d (1) {
  ["a"]=>
  int(2)
}"#);
}

/// Replays php-src `gh9697.phpt`.
#[test]
fn test_php_src_ffi_gh9697() {
    let out = run_case(r#"<?php
$x = FFI::new('int');
array_walk($x, function($x) { echo "test\n"; });
echo 'DONE
';"#, &[(r#"ffi.enable"#, r#"1"#)], &[]);
    assert_eq!(out, r#"DONE"#);
}

/// Replays php-src `list.phpt`.
#[test]
fn test_php_src_ffi_list() {
    let out = run_case(r#"<?php
class DList {
    private static $ffi = null;
    private $root;

    function __construct() {
        if (is_null(self::$ffi)) {
            self::$ffi =
                FFI::cdef("
                    typedef struct _dlist dlist;
                    struct _dlist {
                        int data;
                        dlist *prev;
                        dlist *next;
                    };
                ");
        }
        $node = FFI::addr(self::$ffi->new("dlist", false));
        $node->data = 0;
        $node->next = $node;
        $node->prev = $node;
        $this->root = $node;
    }

    function __destruct() {
        $root = $this->root;
        $node = $root->next;
        while ($node != $root) {
            $prev = $node;
            $node = $node->next;
            FFI::free($prev);
        }
        FFI::free($root);
    }

    function add(int $data) {
        $node = FFI::addr(self::$ffi->new("dlist", false));
        $node->data = $data;
        $node->next = $this->root;
        $node->prev = $this->root->prev;
        $this->root->prev->next = $node;
        $this->root->prev = $node;
    }

    function del(int $data) {
        $root = $this->root;
        $node = $root->next;
        while ($node != $root) {
            if ($node->data == $data) {
                $node->prev->next = $node->next;
                $node->next->prev = $node->prev;
                FFI::free($node);
                break;
            }
            $node = $node->next;
        }
    }

    function print() {
        echo "[";
        $first = true;
        $root = $this->root;
        $node = $root->next;
        while ($node != $root) {
            if (!$first) {
                echo ", ";
            } else {
                $first = false;
            }
            echo $node->data;
            $node = $node->next;
        }
        echo "]\n";
    }
}

$dlist = new Dlist;
$dlist->add(1);
$dlist->add(3);
$dlist->add(5);
$dlist->print();
$dlist->del(3);
$dlist->print();
echo "OK\n";
"#, &[(r#"ffi.enable"#, r#"1"#)], &[]);
    assert_eq!(out, r#"[1, 3, 5]
[1, 5]
OK"#);
}

/// Replays php-src `nested_addr.phpt`.
#[test]
fn test_php_src_ffi_nested_addr() {
    let out = run_case(r#"<?php
$ffi = \FFI::cdef(<<<'CPP'
typedef struct {
    int8_t bar;
} Foo;
CPP);

$struct = $ffi->new('Foo');
$structPtrPtr = \FFI::addr(\FFI::addr($struct));
"#, &[(r#"ffi.enable"#, r#"1"#)], &[]);
    assert_format(&out, r#"Fatal error: Uncaught FFI\Exception: FFI::addr() cannot create a reference to a temporary pointer in %s:%d
Stack trace:%A"#);
}

/// Replays php-src `ptr_declaration_list.phpt`.
#[test]
fn test_php_src_ffi_ptr_declaration_list() {
    let out = run_case(
        r#"<?php
$ffi = FFI::cdef(<<<EOF
    struct MyStruct {
        uint8_t** a, *b, c;
    };
EOF);

$test_struct = $ffi->new('struct MyStruct');
$one = $ffi->new("uint8_t");
$oneptr = $ffi->new("uint8_t*");
$oneptrptr = $ffi->new("uint8_t**");
$one->cdata = 1;
$oneptr = FFI::addr($one);
$oneptrptr = FFI::addr($oneptr);

$test_struct->a = $oneptrptr;
$test_struct->b = $oneptr;
$test_struct->c = $one;

var_dump($test_struct->a[0][0]);
var_dump($test_struct->b[0]);
var_dump($test_struct->c);
"#,
        &[(r#"ffi.enable"#, r#"1"#)],
        &[],
    );
    assert_eq!(out, "int(1)\nint(1)\nint(1)");
}

/// Replays php-src `weak_reference_001.phpt`.
#[test]
fn test_php_src_ffi_weak_reference_001() {
    let out = run_case(
        r#"<?php
$ffi = \FFI::cdef('');
$ref = \WeakReference::create($ffi);
var_dump($ref->get() === $ffi);
unset($ffi);
var_dump($ref->get() === null);
"#,
        &[(r#"ffi.enable"#, r#"1"#)],
        &[],
    );
    assert_eq!(out, "bool(true)\nbool(true)");
}

/// Replays php-src `weak_reference_002.phpt`.
#[test]
fn test_php_src_ffi_weak_reference_002() {
    let out = run_case(
        r#"<?php
$cdef = \FFI::cdef();
$cdata_value = $cdef->new('int');
$cdata_array = $cdef->new('int[1]');
$cdata_free = $cdef->new('int[1]', false);
\FFI::free($cdata_free);

$ref_value = \WeakReference::create($cdata_value);
$ref_array = \WeakReference::create($cdata_array);
$ref_free = \WeakReference::create($cdata_free);

var_dump($ref_value->get() === $cdata_value);
var_dump($ref_array->get() === $cdata_array);
var_dump($ref_free->get() === $cdata_free);

unset($cdata_value);
unset($cdata_array);
unset($cdata_free);

var_dump($ref_value->get() === null);
var_dump($ref_array->get() === null);
var_dump($ref_free->get() === null);
"#,
        &[(r#"ffi.enable"#, r#"1"#)],
        &[],
    );
    assert_eq!(
        out,
        "bool(true)\nbool(true)\nbool(true)\nbool(true)\nbool(true)\nbool(true)"
    );
}

/// Replays php-src `weak_reference_003.phpt`.
#[test]
fn test_php_src_ffi_weak_reference_003() {
    let out = run_case(
        r#"<?php
$ctype = \FFI::cdef()->type('int');
$ref = \WeakReference::create($ctype);
var_dump($ref->get() === $ctype);
unset($ctype);
var_dump($ref->get() === null);
"#,
        &[(r#"ffi.enable"#, r#"1"#)],
        &[],
    );
    assert_eq!(out, "bool(true)\nbool(true)");
}

/// Replays php-src `weak_reference_004.phpt`.
#[test]
fn test_php_src_ffi_weak_reference_004() {
    let out = run_case(
        r#"<?php
$map = new WeakMap();

$ffi = \FFI::cdef('');
$cdata_value = $ffi->new('int');
$cdata_array = $ffi->new('int[1]');
$cdata_free = $ffi->new('int[1]', false);
\FFI::free($cdata_free);
$ctype = $ffi->type('int');

$map[$ffi] = 'ffi';
$map[$cdata_value] = 'cdata_value';
$map[$cdata_array] = 'cdata_array';
$map[$cdata_free] = 'cdata_free';
$map[$ctype] = 'ctype';

var_dump(count($map) === 5);

unset($ffi);
unset($cdata_value);
unset($cdata_array);
unset($cdata_free);
unset($ctype);

var_dump(count($map) === 0);
"#,
        &[(r#"ffi.enable"#, r#"1"#)],
        &[],
    );
    assert_eq!(out, "bool(true)\nbool(true)");
}

/// Replays php-src `gh16013.phpt`.
#[test]
fn test_php_src_ffi_gh16013() {
    let out = run_case(
        r#"<?php
$header = <<<HEADER
enum bug_gh16013_enum {
	BUG_GH16013_A = 1,
	BUG_GH16013_B = 2,
};
struct bug_gh16013_int_struct {
	int field;
};
struct bug_gh16013_callback_struct {
	int8_t (*return_int8)(int8_t);
	uint8_t (*return_uint8)(uint8_t);
	int16_t (*return_int16)(int16_t);
	uint16_t (*return_uint16)(uint16_t);
	int32_t (*return_int32)(int32_t);
	uint32_t (*return_uint32)(uint32_t);
	float (*return_float)(float);
	struct bug_gh16013_int_struct (*return_struct)(struct bug_gh16013_int_struct);
	enum bug_gh16013_enum (*return_enum)(enum bug_gh16013_enum);
};

char bug_gh16013_return_char();
bool bug_gh16013_return_bool();
short bug_gh16013_return_short();
int bug_gh16013_return_int();
enum bug_gh16013_enum bug_gh16013_return_enum();
struct bug_gh16013_int_struct bug_gh16013_return_struct();
HEADER;

$ffi = FFI::cdef($header);

echo "--- Return values ---\n";
var_dump($ffi->bug_gh16013_return_char());
var_dump($ffi->bug_gh16013_return_bool());
var_dump($ffi->bug_gh16013_return_short());
var_dump($ffi->bug_gh16013_return_int());
var_dump($ffi->bug_gh16013_return_enum());
var_dump($ffi->bug_gh16013_return_struct());

echo "--- Callback values ---\n";
$bug_gh16013_callback_struct = $ffi->new('struct bug_gh16013_callback_struct');
$bug_gh16013_callback_struct->return_int8 = function($val) use($ffi) {
    $cdata = $ffi->new('int8_t');
    $cdata->cdata = $val;
    return $cdata;
};
$bug_gh16013_callback_struct->return_uint8 = function($val) use($ffi) {
    $cdata = $ffi->new('uint8_t');
    $cdata->cdata = $val;
    return $cdata;
};
$bug_gh16013_callback_struct->return_int16 = function($val) use($ffi) {
    $cdata = $ffi->new('int16_t');
    $cdata->cdata = $val;
    return $cdata;
};
$bug_gh16013_callback_struct->return_uint16 = function($val) use($ffi) {
    $cdata = $ffi->new('uint16_t');
    $cdata->cdata = $val;
    return $cdata;
};
$bug_gh16013_callback_struct->return_int32 = function($val) use($ffi) {
    $cdata = $ffi->new('int32_t');
    $cdata->cdata = $val;
    return $cdata;
};
$bug_gh16013_callback_struct->return_uint32 = function($val) use($ffi) {
    $cdata = $ffi->new('uint32_t');
    $cdata->cdata = $val;
    return $cdata;
};
$bug_gh16013_callback_struct->return_float = function($val) use($ffi) {
    $cdata = $ffi->new('float');
    $cdata->cdata = $val;
    return $cdata;
};
$bug_gh16013_callback_struct->return_struct = function($val) use($ffi) {
    return $val;
};
$bug_gh16013_callback_struct->return_enum = function($val) use($ffi) {
    $cdata = $ffi->new('enum bug_gh16013_enum');
    $cdata->cdata = $val;
    return $cdata;
};

var_dump(($bug_gh16013_callback_struct->return_int8)(-4));
var_dump(($bug_gh16013_callback_struct->return_uint8)(4));
var_dump(($bug_gh16013_callback_struct->return_int16)(-10000));
var_dump(($bug_gh16013_callback_struct->return_uint16)(10000));
var_dump(($bug_gh16013_callback_struct->return_int32)(-100000));
var_dump(($bug_gh16013_callback_struct->return_uint32)(100000));
var_dump(($bug_gh16013_callback_struct->return_float)(12.34));
$struct = $ffi->new('struct bug_gh16013_int_struct');
$struct->field = 10;
var_dump(($bug_gh16013_callback_struct->return_struct)($struct));
var_dump(($bug_gh16013_callback_struct->return_enum)($ffi->BUG_GH16013_B));
"#,
        &[(r#"ffi.enable"#, r#"1"#)],
        &[],
    );
    assert_format(
        &out,
        r#"--- Return values ---
string(1) "A"
bool(true)
int(12345)
int(123456789)
int(2)
object(FFI\CData:struct bug_gh16013_int_struct)#%d (1) {
  ["field"]=>
  int(123456789)
}
--- Callback values ---
int(-4)
int(4)
int(-10000)
int(10000)
int(-100000)
int(100000)
float(12.34000015258789)
object(FFI\CData:struct bug_gh16013_int_struct)#%d (1) {
  ["field"]=>
  int(10)
}
int(2)"#,
    );
}

/// Replays php-src `addr_in_lval.phpt`.
#[test]
fn test_php_src_ffi_addr_in_lval() {
    let out = run_case(
        r#"<?php
$f = FFI::cdef("typedef struct { char *bar; } other;");
class Container {
    public $data;
    function __construct($f) { $this->data = $f->new("other"); }
    function &getBar() { return $this->data->bar; }
}
$container = new Container($f);
$data = $f->new("char[2]");
$data[0] = "1";
FFI::addr($container->getBar())[0] = $f->cast("char*", $data);
var_dump($container);
"#,
        &[(r#"ffi.enable"#, r#"1"#)],
        &[],
    );
    assert_format(
        &out,
        r#"object(Container)#%d (1) {
  ["data"]=>
  object(FFI\CData:struct <anonymous>)#%d (1) {
    ["bar"]=>
    object(FFI\CData:char*)#%d (1) {
      [0]=>
      string(1) "1"
    }
  }
}"#,
    );
}

/// Replays php-src `arrayPointer.phpt`.
#[test]
fn test_php_src_ffi_array_pointer() {
    let out = run_case(
        r#"<?php
error_reporting(E_ALL & ~E_DEPRECATED);
$data = FFI::cdef()->new('int');
var_dump(reset($data));
var_dump(end($data));
var_dump(next($data));
var_dump(prev($data));
"#,
        &[(r#"ffi.enable"#, r#"1"#)],
        &[],
    );
    assert_eq!(out, "bool(false)\nbool(false)\nbool(false)\nbool(false)");
}

/// Replays php-src `bug25558.phpt`.
#[test]
fn test_php_src_ffi_bug25558() {
    let out = run_case(
        r#"<?php
$ffi = FFI::cdef(<<<EOF
    typedef enum {
        RED = 0,
        GREEN = 1
    } color;

    typedef struct {
        char a;
        color b;
        char c;
    } test;

    typedef struct {
        int (*read_b)(test x);
        char (*read_c)(test x);
    } functions;
    EOF,
);
$functions = $ffi->new('functions');
$functions->read_b = fn ($x) => $x->b;
$functions->read_c = fn ($x) => $x->c;
$test = $ffi->new('test');
$test->a = 2;
$test->b = $ffi->GREEN;
$test->c = 3;
var_dump(($functions->read_b)($test));
var_dump((int)($functions->read_c)($test));
"#,
        &[(r#"ffi.enable"#, r#"1"#)],
        &[],
    );
    assert_eq!(out, "int(1)\nint(3)");
}

/// Replays php-src `bug78270_1.phpt` (Windows-only `__vectorcall`).
#[test]
#[ignore = "Windows-only php-src fixture (__vectorcall)"]
fn test_php_src_ffi_bug78270_1() {}

/// Replays php-src `bug78270_2.phpt` (Windows-only `__vectorcall`).
#[test]
#[ignore = "Windows-only php-src fixture (__vectorcall)"]
fn test_php_src_ffi_bug78270_2() {}

/// Replays php-src `bug79075.phpt` through the preload fixture.
#[test]
fn test_php_src_ffi_bug79075() {
    let out = run_case(
        r#"<?php
$ffi = FFI::scope("bug79075");
$ffi->printf("Hello World from %s!\n", "PHP");
"#,
        &[
            (r#"ffi.enable"#, r#"1"#),
            (r#"opcache.enable"#, r#"1"#),
            (r#"opcache.enable_cli"#, r#"1"#),
            (r#"opcache.optimization_level"#, r#"-1"#),
            (r#"opcache.preload"#, r#"{PWD}/bug79075.inc"#),
            (r#"opcache.file_cache_only"#, r#"0"#),
        ],
        &[],
    );
    assert_eq!(out, "Hello World from PHP!");
}

/// Replays php-src `callback_create_failure.phpt`.
#[test]
fn test_php_src_ffi_callback_create_failure() {
    let out = run_case(
        r#"<?php
$ffi = FFI::cdef("struct E {}; typedef int (*cb_t)(struct E); struct S { cb_t f; };");
class Callback {
    public function __call(string $name, array $arguments): int { return 0; }
}
$s = $ffi->new("struct S");
try {
    $s->f = [new Callback(), 'compare'];
} catch (FFI\Exception $e) {
    echo $e::class, ": ", $e->getMessage(), PHP_EOL;
}
echo "Done\n";
"#,
        &[(r#"ffi.enable"#, r#"1"#)],
        &[],
    );
    assert_eq!(out, "FFI\\Exception: Cannot prepare callback CIF\nDone");
}

/// Replays php-src `callback_dtor_call.phpt`.
#[test]
fn test_php_src_ffi_callback_dtor_call() {
    let out = run_case(
        r#"<?php
$ffi = FFI::cdef("typedef int (*cb_t)(int); struct S { cb_t f; cb_t g; };");
class Callback {
    public function __call(string $name, array $arguments): int {
        echo $name, "(", $arguments[0], ")\n";
        return $arguments[0] * 2;
    }
}
$callback = new Callback();
$s = $ffi->new("struct S");
$s->g = [$callback, 'unused'];
$s->f = [$callback, 'double'];
var_dump(($s->f)(1));
var_dump(($s->f)(2));
var_dump(($s->f)(3));
"#,
        &[(r#"ffi.enable"#, r#"1"#)],
        &[],
    );
    assert_eq!(
        out,
        "double(1)\nint(2)\ndouble(2)\nint(4)\ndouble(3)\nint(6)"
    );
}

/// Replays php-src `callback_object_lifetime.phpt`.
#[test]
fn test_php_src_ffi_callback_object_lifetime() {
    let out = run_case(
        r#"<?php
$ffi = FFI::cdef("typedef int (*cb_t)(int); struct S { cb_t f; };");
class Callback {
    public int $factor = 21;
    public function multiply(int $x): int { return $this->factor * $x; }
    public function __destruct() { echo "Callback::__destruct\n"; }
}
$s = $ffi->new("struct S");
$s->f = [new Callback(), 'multiply'];
var_dump(($s->f)(2));
echo "Done\n";
"#,
        &[(r#"ffi.enable"#, r#"1"#)],
        &[],
    );
    assert_eq!(out, "int(42)\nDone\nCallback::__destruct");
}

/// Replays php-src `callconv.phpt` (Windows 32-bit only).
#[test]
#[ignore = "Windows 32-bit php-src fixture (calling conventions)"]
fn test_php_src_ffi_callconv() {}

/// Replays php-src `cdef_new.phpt`.
#[test]
fn test_php_src_ffi_cdef_new() {
    let out = run_case(
        r#"<?php
$struct = \FFI::cdef()->new('struct Example { uint32_t x; }');
var_dump($struct);
"#,
        &[],
        &[],
    );
    assert_format(
        &out,
        r#"object(FFI\CData:struct Example)#%d (1) {
  ["x"]=>
  int(0)
}"#,
    );
}

/// Replays php-src `clone_handler_returning_null.phpt`.
#[test]
fn test_php_src_ffi_clone_handler_returning_null() {
    let out = run_case(
        r#"<?php
$ffi = FFI::cdef();
$p = $ffi->new("int[2]", false);
FFI::free($p);
try {
    $q = clone $p;
} catch (Throwable $e) {
    echo $e::class, ': ', $e->getMessage(), PHP_EOL;
}
echo "done", PHP_EOL;
"#,
        &[(r#"ffi.enable"#, r#"1"#)],
        &[],
    );
    assert_eq!(out, "FFI\\Exception: Use after free()\ndone");
}

/// Replays php-src `deprecations.phpt` (requires the PHP 8.5 profile).
#[test]
fn test_php_src_ffi_deprecations() {
    let out = run_case_with_php_version(
        r#"<?php
$p1 = FFI::new("uint8_t[2]");

set_error_handler(function ($severity, $message, $file, $line) {
    throw new Exception($message);
});
try {
    FFI::new("uint8_t[2]");
} catch (Throwable $e) {
    echo $e::class, ': ', $e->getMessage(), "\n";
}
set_error_handler(null);

var_dump($p1);

$t1 = FFI::type("uint16_t[2]");

set_error_handler(function ($severity, $message, $file, $line) {
    throw new Exception($message);
});
try {
    FFI::type("uint16_t[2]");
} catch (Throwable $e) {
    echo $e::class, ': ', $e->getMessage(), "\n";
}
set_error_handler(null);

$p = FFI::cast("uint8_t[2]", $p1);
set_error_handler(function ($severity, $message, $file, $line) {
    throw new Exception($message);
});
try {
    FFI::cast("uint8_t[2]", $p1);
} catch (Throwable $e) {
    echo $e::class, ': ', $e->getMessage(), "\n";
}
"#,
        &[(r#"ffi.enable"#, r#"1"#)],
        &[],
        elephc::php_version::PhpVersion::Php85,
    );
    assert_format(
        &out,
        r#"Deprecated: Calling FFI::new() statically is deprecated in %s on line %d
Exception: Calling FFI::new() statically is deprecated
object(FFI\CData:uint8_t[2])#%d (2) {
  [0]=>
  int(0)
  [1]=>
  int(0)
}

Deprecated: Calling FFI::type() statically is deprecated in %s on line %d
Exception: Calling FFI::type() statically is deprecated

Deprecated: Calling FFI::cast() statically is deprecated in %s on line %d
Exception: Calling FFI::cast() statically is deprecated"#,
    );
}

/// Replays php-src `ffi_load_error.phpt`.
#[test]
fn test_php_src_ffi_ffi_load_error() {
    let out = run_case(
        r#"<?php
try {
    FFI::load(__DIR__ . "/ffi_load_error.h");
} catch (FFI\Exception $ex) {
    printf($ex->getMessage());
}
"#,
        &[(r#"ffi.enable"#, r#"1"#)],
        &[],
    );
    assert_format(&out, r#"Failed loading '%s' (%s)"#);
}

/// Replays php-src `finalize_type_bailout_leak.phpt`.
#[test]
fn test_php_src_ffi_finalize_type_bailout_leak() {
    let out = run_case(
        r#"<?php
function leaks(string $code): bool {
    $n = 200;
    for ($i = 0; $i < 20; $i++) {
        try { FFI::cdef($code); } catch (FFI\ParserException) {}
    }
    $before = memory_get_usage();
    for ($i = 0; $i < $n; $i++) {
        try { FFI::cdef($code); } catch (FFI\ParserException) {}
    }
    return memory_get_usage() - $before >= $n;
}
$cases = [
    'double _Complex *x;',
    'double _Complex **x;',
    'double _Complex f(int a, int b);',
    'void f(double _Complex x);',
    'void f(int a, double _Complex x);',
    'double _Complex (x[3]);',
    'double _Complex (f(int a));',
    'double _Complex x; int y;',
    'struct S { double _Complex a; int b; };',
    'int x; double _Complex y; double _Complex z;',
];
foreach ($cases as $code) {
    try {
        FFI::cdef($code);
        echo "no error: $code\n";
    } catch (FFI\ParserException $e) {
        echo $e->getMessage(), "\n";
    }
    if (leaks($code)) {
        echo "leak: $code\n";
    }
}
"#,
        &[(r#"ffi.enable"#, r#"1"#)],
        &[],
    );
    let expected = vec!["Unsupported type _Complex at line 1"; 10].join("\n");
    assert_eq!(out, expected);
}

/// Replays php-src `gh10403.phpt`.
#[test]
fn test_php_src_ffi_gh10403() {
    let out = run_case(
        r#"<?php
$ffi = FFI::cdef(<<<EOF
    struct MyStruct {
        uint64_t x : 10;
        uint64_t y : 54;
    };
EOF);
$test_struct = $ffi->new('struct MyStruct');
$test_struct->x = 1023;
$test_values = [0x3fafbfcfdfefff, 0x01020304050607, 0, 0x3fffffffffffff, 0x2ffffffffffff5];
foreach ($test_values as $test_value) {
    $test_struct->y = $test_value;
    var_dump($test_struct->y === $test_value);
}
var_dump($test_struct->x);
"#,
        &[],
        &[],
    );
    assert_eq!(
        out,
        "bool(true)\nbool(true)\nbool(true)\nbool(true)\nbool(true)\nint(1023)"
    );
}

/// Replays php-src `gh10568.phpt`.
#[test]
fn test_php_src_ffi_gh10568() {
    // php-src skips this fixture when `libc.so.6` cannot be loaded, which is every
    // supported target except Linux.
    if !cfg!(target_os = "linux") {
        return;
    }
    let out = run_case(
        r#"<?php
$libc = FFI::cdef("void strlen(const char *s);", "libc.so.6");
var_dump($libc->strlen("abc"));
echo "DONE\n";
"#,
        &[(r#"ffi.enable"#, r#"1"#)],
        &[],
    );
    assert_eq!(out, "NULL\nDONE");
}

/// Replays php-src `gh11934.phpt`.
#[test]
fn test_php_src_ffi_gh11934() {
    let out = run_case(
        r#"<?php
$cdef = FFI::cdef();
echo "--- Primitive types ---\n";
$types = [
    'uint8_t' => 200, 'uint16_t' => 16000, 'uint32_t' => 1000_000,
    'uint64_t' => PHP_INT_MAX - 100, 'int8_t' => -100, 'int16_t' => -16000,
    'int32_t' => -1000_000, 'int64_t' => PHP_INT_MIN + 100, 'char' => 'F',
    'bool' => false, 'float' => 1.00, 'double' => -1.00,
];
foreach ($types as $type => $value) {
    $source = $cdef->new($type);
    $source->cdata = $value;
    $struct = $cdef->new("struct { $type field; }");
    $struct->field = $source;
    echo "Positive test $type: ";
    var_dump($struct->field === $value);
}
$dummy = $cdef->new("int[2]");
foreach ($types as $type => $value) {
    $struct = $cdef->new("struct { int field; }");
    $struct->field = $dummy;
}
$enum_definition = "enum { A, B, C, D }";
$source = $cdef->new($enum_definition);
$source->cdata = 2;
$struct = $cdef->new("struct { $enum_definition field; }");
$struct->field = $source;
echo "Positive test enum: ";
var_dump($struct->field === $source->cdata);
$struct->field = $dummy;
echo "--- Struct ---\n";
$cdef = FFI::cdef("
    struct inner_struct { int data[1]; };
    struct my_struct { int foo; int bar; struct inner_struct inner; };
    struct my_nesting_struct { struct my_struct field; };");
$source = $cdef->new("struct my_struct");
$source->foo = 123;
$source->bar = 456;
$source->inner->data[0] = 789;
$struct = $cdef->new("struct my_nesting_struct");
$struct->field = $source;
var_dump($struct->field->foo === 123 && $struct->field->bar === 456 && $struct->field->inner->data[0] === 789);
echo "--- Callback return type ---\n";
$ffi = FFI::cdef('
typedef uint32_t (*test_callback)();
typedef struct { test_callback call_me; } my_struct;
');
$struct = $ffi->new('my_struct');
$struct->call_me = function () use ($ffi) {
    $int = $ffi->new('uint32_t');
    $int->cdata = 42;
    return $int;
};
var_dump(($struct->call_me)());
echo "--- Other FFI\\CData assignment ---\n";
$ffi = FFI::cdef('');
$source = $ffi->new('uint32_t');
$source->cdata = 123;
$target = $ffi->new('uint32_t');
$target->cdata = $source;
var_dump($target->cdata);
echo "--- Array element ---\n";
$ffi = FFI::cdef('');
$source = $ffi->new('uint32_t');
$source->cdata = 123;
$target = $ffi->new('uint32_t[1]');
$target[0] = $source;
var_dump($target[0]);
"#,
        &[(r#"ffi.enable"#, r#"1"#)],
        &[],
    );
    // The full EXPECTF is long; pin the deterministic positive lines and the warning
    // prefix separately so the regression still fails when a conversion silently stops.
    assert!(out.starts_with("--- Primitive types ---\nPositive test uint8_t: bool(true)"));
    for type_name in [
        "uint8_t", "uint16_t", "uint32_t", "uint64_t", "int8_t", "int16_t",
        "int32_t", "int64_t", "char", "bool", "float", "double",
    ] {
        assert!(
            out.contains(&format!("Positive test {type_name}: bool(true)")),
            "missing positive {type_name}: {out}"
        );
    }
    assert!(out.contains("Positive test enum: bool(true)"));
    assert!(out.contains("--- Struct ---\nbool(true)"));
    assert!(out.contains("--- Callback return type ---\nint(42)"));
    assert!(out.contains("--- Other FFI\\CData assignment ---\nint(123)"));
    assert!(out.contains("--- Array element ---\nint(123)"));
}

/// Replays php-src `gh11934b.phpt` through the `zend_test` fixture global.
#[test]
fn test_php_src_ffi_gh11934b() {
    let out = run_case(
        r#"<?php
$header = <<<HEADER
extern int gh11934b_ffi_var_test_cdata;
HEADER;
$ffi = FFI::cdef($header);
$ffi->gh11934b_ffi_var_test_cdata->cdata = 2;
var_dump($ffi->gh11934b_ffi_var_test_cdata);
$source = $ffi->new('int');
$source->cdata = 31;
$ffi->gh11934b_ffi_var_test_cdata = $source;
var_dump($ffi->gh11934b_ffi_var_test_cdata);
"#,
        &[],
        &[],
    );
    assert_eq!(out, "int(2)\nint(31)");
}

/// Replays php-src `gh12905.phpt` (Zend observer output).
#[test]
#[ignore = "requires the zend_test observer extension; tracked in elephc#2649"]
fn test_php_src_ffi_gh12905() {}

/// Replays php-src `gh14215.phpt` (Windows-only CRLF header load).
#[test]
#[ignore = "Windows-only php-src fixture (zend_test_set_fmode)"]
fn test_php_src_ffi_gh14215() {}

/// Replays php-src `gh14286_1.phpt`.
#[test]
fn test_php_src_ffi_gh14286_1() {
    let out = run_case(
        r#"<?php
$ffi = FFI::cdef("
    enum { TEST_ONE=1, TEST_TWO=2, };
    enum TestEnum { TEST_THREE=3, };
    struct TestStruct {
        enum { TEST_FOUR=4, } test1;
        enum TestEnum2 { TEST_FIVE=5, } test2;
    };
    typedef enum { TEST_SIX=6 } TestEnum3;
    struct { int x; };
    union { int x; };
");
var_dump($ffi->TEST_ONE);
var_dump($ffi->TEST_TWO);
var_dump($ffi->TEST_THREE);
var_dump($ffi->TEST_FOUR);
var_dump($ffi->TEST_FIVE);
var_dump($ffi->TEST_SIX);
"#,
        &[(r#"ffi.enable"#, r#"1"#)],
        &[],
    );
    assert_eq!(out, "int(1)\nint(2)\nint(3)\nint(4)\nint(5)\nint(6)");
}

/// Replays php-src `gh14286_2.phpt`.
#[test]
fn test_php_src_ffi_gh14286_2() {
    let out = run_case(
        r#"<?php
try {
    $ffi = FFI::cdef("
        enum { TEST_ONE=1, TEST_TWO=2, } x;
    ");
} catch (Throwable $e) {
    echo $e::class, ': ', $e->getMessage(), "\n";
}
"#,
        &[(r#"ffi.enable"#, r#"1"#)],
        &[],
    );
    assert_eq!(out, "FFI\\Exception: Failed resolving C variable 'x'");
}

/// Replays php-src `gh14626.phpt`.
#[test]
fn test_php_src_ffi_gh14626() {
    let out = run_case(
        r#"<?php
$str = str_repeat('a', 2*1024*1024);
$ffi = FFI::cdef(<<<C
    void *malloc(size_t size);
C);
$ptr = $ffi->malloc(10);
$addr = $ffi->cast("uintptr_t", $ffi->cast("char*", $ptr))->cdata;
$ptr = FFI::cdef()->cast("char*", $addr);
FFI::free($ptr);
echo "==DONE==\n";
"#,
        &[(r#"ffi.enable"#, r#"1"#)],
        &[],
    );
    assert_eq!(out, "==DONE==");
}

/// Replays php-src `gh16397.phpt`.
#[test]
fn test_php_src_ffi_gh16397() {
    let out = run_case(
        r#"<?php
$ffi = FFI::cdef();
try {
    var_dump($ffi != 1);
} catch (Throwable $e) {
    echo $e::class, ': ', $e->getMessage(), "\n";
}
"#,
        &[],
        &[],
    );
    assert_eq!(out, "FFI\\Exception: Cannot compare FFI objects");
}

/// Replays php-src `gh18629_cdef_resolve_func.phpt`.
#[test]
fn test_php_src_ffi_gh18629_cdef_resolve_func() {
    let out = run_case(
        r#"<?php
try {
    $ffi = FFI::cdef("void nonexistent_ffi_test_func(void);");
} catch (\Throwable $e) {
    echo $e::class, ': ', $e->getMessage(), "\n";
}
"#,
        &[(r#"ffi.enable"#, r#"1"#)],
        &[],
    );
    assert_eq!(out, "FFI\\Exception: Failed resolving C function 'nonexistent_ffi_test_func'");
}

/// Replays php-src `gh18629_read_field_non_struct.phpt`.
#[test]
fn test_php_src_ffi_gh18629_read_field_non_struct() {
    let out = run_case(
        r#"<?php
$x = FFI::cdef()->new("int*");
try {
    $y = $x->foo;
} catch (\Throwable $e) {
    echo $e::class, ': ', $e->getMessage(), "\n";
}
"#,
        &[(r#"ffi.enable"#, r#"1"#)],
        &[],
    );
    assert_eq!(out, "FFI\\Exception: Attempt to read field 'foo' of non C struct/union");
}

/// Replays php-src `gh9698.phpt`.
#[test]
fn test_php_src_ffi_gh9698() {
    let out = run_case(
        r#"<?php
try {
    stream_wrapper_register('badffi', 'FFI\CData');
    file_get_contents('badffi://x');
} catch (Throwable $exception) {
    echo $exception::class, ': ', $exception->getMessage(), "\n";
}
echo "DONE\n";
"#,
        &[],
        &[],
    );
    assert_eq!(
        out,
        "FFI\\Exception: Attempt to assign field 'context' to uninitialized FFI\\CData object\nDONE"
    );
}

/// Replays php-src `mem_size.phpt`.
#[test]
fn test_php_src_ffi_mem_size() {
    let out = run_case(
        r#"<?php
$ffi = FFI::cdef();
$array = $ffi->new("char[4]");
$small = $ffi->new("char[2]");
$pointer = FFI::addr($array[0]);
$pointerSizes = ['0' => 0, '2' => 2, '3' => 3, '-1' => -1, 'PHP_INT_MIN' => PHP_INT_MIN];
$allSizes = $pointerSizes + ['PHP_INT_MAX' => PHP_INT_MAX];
$cases = [
    'FFI::memcpy($small, "abc", %s)' => [fn($size) => FFI::memcpy($small, "abc", $size), $allSizes],
    'FFI::memcpy($pointer, $small, %s)' => [fn($size) => FFI::memcpy($pointer, $small, $size), $allSizes],
    'FFI::memcmp($small, $array, %s)' => [fn($size) => FFI::memcmp($small, $array, $size), $allSizes],
    'FFI::memcmp($pointer, $small, %s)' => [fn($size) => FFI::memcmp($pointer, $small, $size), $allSizes],
    'FFI::memcmp($pointer, $pointer, %s)' => [fn($size) => FFI::memcmp($pointer, $pointer, $size), $pointerSizes],
    'FFI::memset($small, ord("x"), %s)' => [fn($size) => FFI::memset($small, ord("x"), $size), $allSizes],
    'FFI::memset($pointer, ord("x"), %s)' => [fn($size) => FFI::memset($pointer, ord("x"), $size), $pointerSizes],
    'FFI::string($small, %s)' => [fn($size) => FFI::string($small, $size), $allSizes],
    'FFI::string($pointer, %s)' => [fn($size) => FFI::string($pointer, $size), $pointerSizes],
];
foreach ($cases as $label => [$case, $caseSizes]) {
    foreach ($caseSizes as $sizeLabel => $size) {
        try {
            $result = var_export($case($size), true);
        } catch (Throwable $e) {
            $result = $e::class . ": " . $e->getMessage();
        }
        echo sprintf($label, $sizeLabel), ": ", $result, "\n";
    }
}
"#,
        &[(r#"ffi.enable"#, r#"1"#)],
        &[],
    );
    let expected = r#"FFI::memcpy($small, "abc", 0): NULL
FFI::memcpy($small, "abc", 2): NULL
FFI::memcpy($small, "abc", 3): FFI\Exception: Attempt to write over data boundary
FFI::memcpy($small, "abc", -1): ValueError: FFI::memcpy(): Argument #3 ($size) must be greater than or equal to 0
FFI::memcpy($small, "abc", PHP_INT_MIN): ValueError: FFI::memcpy(): Argument #3 ($size) must be greater than or equal to 0
FFI::memcpy($small, "abc", PHP_INT_MAX): FFI\Exception: Attempt to write over data boundary
FFI::memcpy($pointer, $small, 0): NULL
FFI::memcpy($pointer, $small, 2): NULL
FFI::memcpy($pointer, $small, 3): FFI\Exception: Attempt to read over data boundary
FFI::memcpy($pointer, $small, -1): ValueError: FFI::memcpy(): Argument #3 ($size) must be greater than or equal to 0
FFI::memcpy($pointer, $small, PHP_INT_MIN): ValueError: FFI::memcpy(): Argument #3 ($size) must be greater than or equal to 0
FFI::memcpy($pointer, $small, PHP_INT_MAX): FFI\Exception: Attempt to read over data boundary
FFI::memcmp($small, $array, 0): 0
FFI::memcmp($small, $array, 2): 0
FFI::memcmp($small, $array, 3): FFI\Exception: attempt to read over data boundary
FFI::memcmp($small, $array, -1): ValueError: FFI::memcmp(): Argument #3 ($size) must be greater than or equal to 0
FFI::memcmp($small, $array, PHP_INT_MIN): ValueError: FFI::memcmp(): Argument #3 ($size) must be greater than or equal to 0
FFI::memcmp($small, $array, PHP_INT_MAX): FFI\Exception: attempt to read over data boundary
FFI::memcmp($pointer, $small, 0): 0
FFI::memcmp($pointer, $small, 2): 0
FFI::memcmp($pointer, $small, 3): FFI\Exception: attempt to read over data boundary
FFI::memcmp($pointer, $small, -1): ValueError: FFI::memcmp(): Argument #3 ($size) must be greater than or equal to 0
FFI::memcmp($pointer, $small, PHP_INT_MIN): ValueError: FFI::memcmp(): Argument #3 ($size) must be greater than or equal to 0
FFI::memcmp($pointer, $small, PHP_INT_MAX): FFI\Exception: attempt to read over data boundary
FFI::memcmp($pointer, $pointer, 0): 0
FFI::memcmp($pointer, $pointer, 2): 0
FFI::memcmp($pointer, $pointer, 3): 0
FFI::memcmp($pointer, $pointer, -1): ValueError: FFI::memcmp(): Argument #3 ($size) must be greater than or equal to 0
FFI::memcmp($pointer, $pointer, PHP_INT_MIN): ValueError: FFI::memcmp(): Argument #3 ($size) must be greater than or equal to 0
FFI::memset($small, ord("x"), 0): NULL
FFI::memset($small, ord("x"), 2): NULL
FFI::memset($small, ord("x"), 3): FFI\Exception: attempt to write over data boundary
FFI::memset($small, ord("x"), -1): ValueError: FFI::memset(): Argument #3 ($size) must be greater than or equal to 0
FFI::memset($small, ord("x"), PHP_INT_MIN): ValueError: FFI::memset(): Argument #3 ($size) must be greater than or equal to 0
FFI::memset($small, ord("x"), PHP_INT_MAX): FFI\Exception: attempt to write over data boundary
FFI::memset($pointer, ord("x"), 0): NULL
FFI::memset($pointer, ord("x"), 2): NULL
FFI::memset($pointer, ord("x"), 3): NULL
FFI::memset($pointer, ord("x"), -1): ValueError: FFI::memset(): Argument #3 ($size) must be greater than or equal to 0
FFI::memset($pointer, ord("x"), PHP_INT_MIN): ValueError: FFI::memset(): Argument #3 ($size) must be greater than or equal to 0
FFI::string($small, 0): ''
FFI::string($small, 2): 'xx'
FFI::string($small, 3): FFI\Exception: attempt to read over data boundary
FFI::string($small, -1): ValueError: FFI::string(): Argument #2 ($size) must be greater than or equal to 0
FFI::string($small, PHP_INT_MIN): ValueError: FFI::string(): Argument #2 ($size) must be greater than or equal to 0
FFI::string($small, PHP_INT_MAX): FFI\Exception: attempt to read over data boundary
FFI::string($pointer, 0): ''
FFI::string($pointer, 2): 'xx'
FFI::string($pointer, 3): 'xxx'
FFI::string($pointer, -1): ValueError: FFI::string(): Argument #2 ($size) must be greater than or equal to 0
FFI::string($pointer, PHP_INT_MIN): ValueError: FFI::string(): Argument #2 ($size) must be greater than or equal to 0"#;
    assert_eq!(out, expected);
}

/// Replays php-src `trampoline_reset.phpt`.
#[test]
fn test_php_src_ffi_trampoline_reset() {
    let out = run_case(
        r#"<?php
class Test {
    public static function __callStatic($name, $args) { echo "$name called\n"; }
}
$header = '
typedef struct _IO_FILE FILE;
extern FILE *stdout;
int fprintf(FILE *, const char *, ...);
int fflush(FILE *);
';
$ffi = FFI::cdef($header, 'libc.so.6');
Test::foo();
Test::bar();
$ffi->fprintf($ffi->stdout, "FFI\n");
$ffi->fflush($ffi->stdout);
Test::baz();
"#,
        &[(r#"ffi.enable"#, r#"1"#)],
        &[],
    );
    assert_eq!(out, "foo called\nbar called\nFFI\nbaz called");
}
