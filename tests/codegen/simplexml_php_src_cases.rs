//! Purpose:
//! Inline Rust tests ported from the PHP 8.5.8 `ext/simplexml/tests` corpus.
//!
//! Called from:
//! - `cargo test` through `tests/codegen/simplexml_php_src.rs`.
//!
//! Key details:
//! - Each test carries its PHP source and assertion inline; these cases are canonical.

use super::{assert_exact, assert_fatal_format, assert_format, run_case, run_fatal_case, skip_without_xml_native};

/// Replays the php-src `000` case.
#[test]
fn test_php_src_simplexml_000() {
    if skip_without_xml_native("test_php_src_simplexml_000") { return; }
    let out = run_case(r#"<?php

$sxe = simplexml_load_file(__DIR__.'/000.xml');

function test($what)
{
    global $sxe;
    echo "===$what\n";
    eval("var_dump(isset(\$$what));");
    eval("var_dump((bool)\$$what);");
    eval("if (isset(\$$what)) var_dump(count(\$$what));");
    eval("var_dump(\$$what);");
}

test('sxe');
test('sxe->elem1');
test('sxe->elem1[0]');
test('sxe->elem1[0]->elem2');
test('sxe->elem1[0]->elem2->bla');
test('sxe->elem1[0]["attr1"]');
test('sxe->elem1[0]->attr1');
test('sxe->elem1[1]');
test('sxe->elem1[2]');
test('sxe->elem11');
test('sxe->elem11->elem111');
test('sxe->elem11->elem111->elem1111');
test('sxe->elem22');
test('sxe->elem22->elem222');
test('sxe->elem22->attr22');
test('sxe->elem22["attr22"]');

"#);
    assert_format(&out, r#"===sxe
bool(true)
bool(true)
int(3)
object(SimpleXMLElement)#%d (3) {
  ["@attributes"]=>
  array(1) {
    ["id"]=>
    string(3) "123"
  }
  ["elem1"]=>
  array(2) {
    [0]=>
    string(36) "There is some text.Here is some more"
    [1]=>
    object(SimpleXMLElement)#%d (1) {
      ["@attributes"]=>
      array(2) {
        ["attr1"]=>
        string(2) "11"
        ["attr2"]=>
        string(2) "12"
      }
    }
  }
  ["elem11"]=>
  object(SimpleXMLElement)#%d (1) {
    ["elem111"]=>
    object(SimpleXMLElement)#%d (1) {
      ["elem1111"]=>
      object(SimpleXMLElement)#%d (0) {
      }
    }
  }
}
===sxe->elem1
bool(true)
bool(true)
int(2)
object(SimpleXMLElement)#%d (3) {
  ["@attributes"]=>
  array(2) {
    ["attr1"]=>
    string(5) "first"
    ["attr2"]=>
    string(6) "second"
  }
  ["comment"]=>
  object(SimpleXMLElement)#%d (0) {
  }
  ["elem2"]=>
  object(SimpleXMLElement)#%d (2) {
    ["@attributes"]=>
    array(2) {
      ["att25"]=>
      string(2) "25"
      ["att42"]=>
      string(2) "42"
    }
    ["elem3"]=>
    object(SimpleXMLElement)#%d (1) {
      ["elem4"]=>
      object(SimpleXMLElement)#%d (1) {
        ["test"]=>
        object(SimpleXMLElement)#%d (0) {
        }
      }
    }
  }
}
===sxe->elem1[0]
bool(true)
bool(true)
int(1)
object(SimpleXMLElement)#%d (3) {
  ["@attributes"]=>
  array(2) {
    ["attr1"]=>
    string(5) "first"
    ["attr2"]=>
    string(6) "second"
  }
  ["comment"]=>
  object(SimpleXMLElement)#%d (0) {
  }
  ["elem2"]=>
  object(SimpleXMLElement)#%d (2) {
    ["@attributes"]=>
    array(2) {
      ["att25"]=>
      string(2) "25"
      ["att42"]=>
      string(2) "42"
    }
    ["elem3"]=>
    object(SimpleXMLElement)#%d (1) {
      ["elem4"]=>
      object(SimpleXMLElement)#%d (1) {
        ["test"]=>
        object(SimpleXMLElement)#%d (0) {
        }
      }
    }
  }
}
===sxe->elem1[0]->elem2
bool(true)
bool(true)
int(1)
object(SimpleXMLElement)#%d (2) {
  ["@attributes"]=>
  array(2) {
    ["att25"]=>
    string(2) "25"
    ["att42"]=>
    string(2) "42"
  }
  ["elem3"]=>
  object(SimpleXMLElement)#%d (1) {
    ["elem4"]=>
    object(SimpleXMLElement)#%d (1) {
      ["test"]=>
      object(SimpleXMLElement)#%d (0) {
      }
    }
  }
}
===sxe->elem1[0]->elem2->bla
bool(false)
bool(false)
object(SimpleXMLElement)#%d (0) {
}
===sxe->elem1[0]["attr1"]
bool(true)
bool(true)
int(0)
object(SimpleXMLElement)#%d (1) {
  [0]=>
  string(5) "first"
}
===sxe->elem1[0]->attr1
bool(false)
bool(false)
object(SimpleXMLElement)#%d (0) {
}
===sxe->elem1[1]
bool(true)
bool(true)
int(0)
object(SimpleXMLElement)#%d (1) {
  ["@attributes"]=>
  array(2) {
    ["attr1"]=>
    string(2) "11"
    ["attr2"]=>
    string(2) "12"
  }
}
===sxe->elem1[2]
bool(false)
bool(false)
NULL
===sxe->elem11
bool(true)
bool(true)
int(1)
object(SimpleXMLElement)#%d (1) {
  ["elem111"]=>
  object(SimpleXMLElement)#%d (1) {
    ["elem1111"]=>
    object(SimpleXMLElement)#%d (0) {
    }
  }
}
===sxe->elem11->elem111
bool(true)
bool(true)
int(1)
object(SimpleXMLElement)#%d (1) {
  ["elem1111"]=>
  object(SimpleXMLElement)#%d (0) {
  }
}
===sxe->elem11->elem111->elem1111
bool(true)
bool(true)
int(1)
object(SimpleXMLElement)#%d (0) {
}
===sxe->elem22
bool(false)
bool(false)
object(SimpleXMLElement)#%d (0) {
}
===sxe->elem22->elem222
bool(false)
bool(false)
NULL
===sxe->elem22->attr22
bool(false)
bool(false)
NULL
===sxe->elem22["attr22"]
bool(false)
bool(false)
NULL"#);
}

/// Replays the php-src `001-mb` case.
#[test]
fn test_php_src_simplexml_001_mb() {
    if skip_without_xml_native("test_php_src_simplexml_001_mb") { return; }
    let out = run_case(r#"<?php

var_dump(simplexml_load_file(__DIR__.'/sxe私はガラスを食べられます.xml'));

"#);
    assert_format(&out, r#"object(SimpleXMLElement)#%d (2) {
  ["@attributes"]=>
  array(1) {
    ["id"]=>
    string(5) "elem1"
  }
  ["elem1"]=>
  object(SimpleXMLElement)#%d (3) {
    ["@attributes"]=>
    array(1) {
      ["attr1"]=>
      string(5) "first"
    }
    ["comment"]=>
    object(SimpleXMLElement)#%d (0) {
    }
    ["elem2"]=>
    object(SimpleXMLElement)#%d (1) {
      ["elem3"]=>
      object(SimpleXMLElement)#%d (1) {
        ["elem4"]=>
        object(SimpleXMLElement)#%d (1) {
          ["test"]=>
          object(SimpleXMLElement)#%d (0) {
          }
        }
      }
    }
  }
}"#);
}

/// Replays the php-src `001` case.
#[test]
fn test_php_src_simplexml_001() {
    if skip_without_xml_native("test_php_src_simplexml_001") { return; }
    let out = run_case(r#"<?php

var_dump(simplexml_load_file(__DIR__.'/sxe.xml'));

"#);
    assert_format(&out, r#"object(SimpleXMLElement)#%d (2) {
  ["@attributes"]=>
  array(1) {
    ["id"]=>
    string(5) "elem1"
  }
  ["elem1"]=>
  object(SimpleXMLElement)#%d (3) {
    ["@attributes"]=>
    array(1) {
      ["attr1"]=>
      string(5) "first"
    }
    ["comment"]=>
    object(SimpleXMLElement)#%d (0) {
    }
    ["elem2"]=>
    object(SimpleXMLElement)#%d (1) {
      ["elem3"]=>
      object(SimpleXMLElement)#%d (1) {
        ["elem4"]=>
        object(SimpleXMLElement)#%d (1) {
          ["test"]=>
          object(SimpleXMLElement)#%d (0) {
          }
        }
      }
    }
  }
}"#);
}

/// Replays the php-src `002` case.
#[test]
fn test_php_src_simplexml_002() {
    if skip_without_xml_native("test_php_src_simplexml_002") { return; }
    let out = run_case(r#"<?php

$xml =<<<EOF
<?xml version='1.0'?>
<!DOCTYPE sxe SYSTEM "notfound.dtd">
<sxe id="elem1">
 <elem1 attr1='first'>
  <!-- comment -->
  <elem2>
   <elem3>
    <elem4>
     <?test processing instruction ?>
    </elem4>
   </elem3>
  </elem2>
 </elem1>
</sxe>
EOF;

$sxe = simplexml_load_string($xml);

$copy = clone $sxe;

var_dump($copy);

"#);
    assert_format(&out, r#"object(SimpleXMLElement)#%d (2) {
  ["@attributes"]=>
  array(1) {
    ["id"]=>
    string(5) "elem1"
  }
  ["elem1"]=>
  object(SimpleXMLElement)#%d (3) {
    ["@attributes"]=>
    array(1) {
      ["attr1"]=>
      string(5) "first"
    }
    ["comment"]=>
    object(SimpleXMLElement)#%d (0) {
    }
    ["elem2"]=>
    object(SimpleXMLElement)#%d (1) {
      ["elem3"]=>
      object(SimpleXMLElement)#%d (1) {
        ["elem4"]=>
        object(SimpleXMLElement)#%d (1) {
          ["test"]=>
          object(SimpleXMLElement)#%d (0) {
          }
        }
      }
    }
  }
}"#);
}

/// Replays the php-src `003` case.
#[test]
fn test_php_src_simplexml_003() {
    if skip_without_xml_native("test_php_src_simplexml_003") { return; }
    let out = run_case(r#"<?php

$xml =<<<EOF
<?xml version='1.0'?>
<!DOCTYPE sxe SYSTEM "notfound.dtd" [
<!ENTITY included-entity "This is text included from an entity">
]>
<sxe id="elem1">
 Plain text.
 <elem1 attr1='first'>
  <!-- comment -->
  <elem2>
   <elem3>
    &included-entity;
    <elem4>
     <?test processing instruction ?>
    </elem4>
   </elem3>
  </elem2>
 </elem1>
</sxe>
EOF;

var_dump(simplexml_load_string($xml));

"#);
    assert_format(&out, r#"object(SimpleXMLElement)#%d (2) {
  ["@attributes"]=>
  array(1) {
    ["id"]=>
    string(5) "elem1"
  }
  ["elem1"]=>
  object(SimpleXMLElement)#%d (3) {
    ["@attributes"]=>
    array(1) {
      ["attr1"]=>
      string(5) "first"
    }
    ["comment"]=>
    object(SimpleXMLElement)#%d (0) {
    }
    ["elem2"]=>
    object(SimpleXMLElement)#%d (1) {
      ["elem3"]=>
      object(SimpleXMLElement)#%d (2) {
        ["included-entity"]=>
        object(SimpleXMLElement)#%d (1) {
          ["included-entity"]=>
          string(36) "This is text included from an entity"
        }
        ["elem4"]=>
        object(SimpleXMLElement)#%d (1) {
          ["test"]=>
          object(SimpleXMLElement)#%d (0) {
          }
        }
      }
    }
  }
}"#);
}

/// Replays the php-src `004` case.
#[test]
fn test_php_src_simplexml_004() {
    if skip_without_xml_native("test_php_src_simplexml_004") { return; }
    let out = run_case(r#"<?php

$sxe = simplexml_load_string(<<<EOF
<?xml version='1.0'?>
<!DOCTYPE sxe SYSTEM "notfound.dtd">
<sxe id="elem1">
 Plain text.
 <elem1 attr1='first'>
  <!-- comment -->
  <elem2>
   <![CDATA[CDATA block]]>
   <elem3>
    <elem4>
     <?test processing instruction ?>
    </elem4>
   </elem3>
  </elem2>
 </elem1>
</sxe>
EOF
);

var_dump($sxe);

$elem1 = $sxe->elem1;
$elem2 = $elem1->elem2;
var_dump(trim((string)$elem2));

"#);
    assert_format(&out, r#"object(SimpleXMLElement)#%d (2) {
  ["@attributes"]=>
  array(1) {
    ["id"]=>
    string(5) "elem1"
  }
  ["elem1"]=>
  object(SimpleXMLElement)#%d (3) {
    ["@attributes"]=>
    array(1) {
      ["attr1"]=>
      string(5) "first"
    }
    ["comment"]=>
    object(SimpleXMLElement)#%d (0) {
    }
    ["elem2"]=>
    object(SimpleXMLElement)#%d (1) {
      ["elem3"]=>
      object(SimpleXMLElement)#%d (1) {
        ["elem4"]=>
        object(SimpleXMLElement)#%d (1) {
          ["test"]=>
          object(SimpleXMLElement)#%d (0) {
          }
        }
      }
    }
  }
}
string(11) "CDATA block""#);
}

/// Replays the php-src `005` case.
#[test]
fn test_php_src_simplexml_005() {
    if skip_without_xml_native("test_php_src_simplexml_005") { return; }
    let out = run_case(r#"<?php

$sxe = simplexml_load_string(<<<EOF
<?xml version='1.0'?>
<!DOCTYPE sxe SYSTEM "notfound.dtd">
<sxe id="elem1">
 Plain text.
 <elem1 attr1='first'>
  <!-- comment -->
  <elem2>
   Here we have some text data.
   <elem3>
    And here some more.
    <elem4>
     Wow once again.
    </elem4>
   </elem3>
  </elem2>
 </elem1>
</sxe>
EOF
);

var_dump(trim($sxe->elem1->elem2));
var_dump(trim($sxe->elem1->elem2->elem3));
var_dump(trim($sxe->elem1->elem2->elem3->elem4));

echo "---Done---\n";

"#);
    assert_exact(&out, r#"string(28) "Here we have some text data."
string(19) "And here some more."
string(15) "Wow once again."
---Done---"#);
}

/// Replays the php-src `006` case.
#[test]
fn test_php_src_simplexml_006() {
    if skip_without_xml_native("test_php_src_simplexml_006") { return; }
    let out = run_case(r#"<?php

$sxe = simplexml_load_string(<<<EOF
<?xml version='1.0'?>
<!DOCTYPE sxe SYSTEM "notfound.dtd">
<sxe id="elem1">
 Plain text.
 <elem1 attr1='first'>
  Bla bla 1.
  <!-- comment -->
  <elem2>
   Here we have some text data.
   <elem3>
    And here some more.
    <elem4>
     Wow once again.
    </elem4>
   </elem3>
  </elem2>
 </elem1>
 <elem11 attr2='second'>
  Bla bla 2.
  <elem111>
   Foo Bar
  </elem111>
 </elem11>
</sxe>
EOF
);

foreach($sxe as $name => $data) {
    var_dump($name);
    var_dump(trim($data));
}

echo "===CLONE===\n";

foreach(clone $sxe as $name => $data) {
    var_dump($name);
    var_dump(trim($data));
}

echo "===ELEMENT===\n";

foreach($sxe->elem11 as $name => $data) {
    var_dump($name);
    var_dump(trim($data));
}

echo "===COMMENT===\n";

foreach($sxe->elem1 as $name => $data) {
    var_dump($name);
    var_dump(trim($data));
}

"#);
    assert_exact(&out, r#"string(5) "elem1"
string(10) "Bla bla 1."
string(6) "elem11"
string(10) "Bla bla 2."
===CLONE===
string(5) "elem1"
string(10) "Bla bla 1."
string(6) "elem11"
string(10) "Bla bla 2."
===ELEMENT===
string(6) "elem11"
string(10) "Bla bla 2."
===COMMENT===
string(5) "elem1"
string(10) "Bla bla 1.""#);
}

/// Replays the php-src `007` case.
#[test]
fn test_php_src_simplexml_007() {
    if skip_without_xml_native("test_php_src_simplexml_007") { return; }
    let out = run_case(r#"<?php

$xml =<<<EOF
<?xml version='1.0'?>
<!DOCTYPE sxe SYSTEM "notfound.dtd">
<sxe id="elem1">
 <elem1 attr1='first'>
  <!-- comment -->
  <elem2>
   <elem3>
    <elem4>
     <?test processing instruction ?>
    </elem4>
   </elem3>
  </elem2>
 </elem1>
</sxe>
EOF;

$sxe = simplexml_load_string($xml);

echo "===Property===\n";
var_dump($sxe->elem1);
echo "===Array===\n";
var_dump($sxe['id']);
var_dump($sxe->elem1['attr1']);
echo "===Set===\n";
$sxe['id'] = "Changed1";
var_dump($sxe['id']);
$sxe->elem1['attr1'] = 12;
var_dump($sxe->elem1['attr1']);
echo "===Unset===\n";
unset($sxe['id']);
var_dump($sxe['id']);
unset($sxe->elem1['attr1']);
var_dump($sxe->elem1['attr1']);
echo "===Misc.===\n";
$a = 4;
var_dump($a);
$dummy = $sxe->elem1[$a];
var_dump($a);
"#);
    assert_format(&out, r#"===Property===
object(SimpleXMLElement)#%d (3) {
  ["@attributes"]=>
  array(1) {
    ["attr1"]=>
    string(5) "first"
  }
  ["comment"]=>
  object(SimpleXMLElement)#%d (0) {
  }
  ["elem2"]=>
  object(SimpleXMLElement)#%d (1) {
    ["elem3"]=>
    object(SimpleXMLElement)#%d (1) {
      ["elem4"]=>
      object(SimpleXMLElement)#%d (1) {
        ["test"]=>
        object(SimpleXMLElement)#%d (0) {
        }
      }
    }
  }
}
===Array===
object(SimpleXMLElement)#%d (1) {
  [0]=>
  string(5) "elem1"
}
object(SimpleXMLElement)#%d (1) {
  [0]=>
  string(5) "first"
}
===Set===
object(SimpleXMLElement)#%d (1) {
  [0]=>
  string(8) "Changed1"
}
object(SimpleXMLElement)#%d (1) {
  [0]=>
  string(2) "12"
}
===Unset===
NULL
NULL
===Misc.===
int(4)
int(4)"#);
}

/// Replays the php-src `008` case.
#[test]
fn test_php_src_simplexml_008() {
    if skip_without_xml_native("test_php_src_simplexml_008") { return; }
    let out = run_case(r#"<?php

$xml =<<<EOF
<?xml version='1.0'?>
<!DOCTYPE sxe SYSTEM "notfound.dtd">
<sxe id="elem1">
 <elem1 attr1='first'>
  <!-- comment -->
  <elem2>
   <elem3>
    <elem4>
     <?test processing instruction ?>
    </elem4>
   </elem3>
  </elem2>
 </elem1>
</sxe>
EOF;

$sxe = simplexml_load_string($xml);

var_dump($sxe->xpath("elem1/elem2/elem3/elem4"));
//valid expression
var_dump($sxe->xpath("***"));
//invalid expression
var_dump($sxe->xpath("**"));
"#);
    assert_format(&out, r#"array(1) {
  [0]=>
  object(SimpleXMLElement)#%d (1) {
    ["test"]=>
    object(SimpleXMLElement)#%d (0) {
    }
  }
}

Warning: SimpleXMLElement::xpath(): XPath expression must return a node set, number returned in %s on line %d
bool(false)

Warning: SimpleXMLElement::xpath(): Invalid expression in %s on line %d
bool(false)"#);
}

/// Replays the php-src `009` case.
#[test]
fn test_php_src_simplexml_009() {
    if skip_without_xml_native("test_php_src_simplexml_009") { return; }
    let out = run_case(r#"<?php
$sxe = simplexml_load_string(<<<EOF
<?xml version='1.0'?>
<!DOCTYPE sxe SYSTEM "notfound.dtd">
<sxe id="elem1">
 Plain text.
 <elem1 attr1='first'>
  Bla bla 1.
  <!-- comment -->
  <elem2>
   Here we have some text data.
   <elem3>
    And here some more.
    <elem4>
     Wow once again.
    </elem4>
   </elem3>
  </elem2>
 </elem1>
 <elem11 attr2='second'>
  Bla bla 2.
 </elem11>
</sxe>
EOF
);
foreach($sxe->children() as $name=>$val) {
    var_dump($name);
    var_dump(get_class($val));
    var_dump(trim($val));
}
"#);
    assert_exact(&out, r#"string(5) "elem1"
string(16) "SimpleXMLElement"
string(10) "Bla bla 1."
string(6) "elem11"
string(16) "SimpleXMLElement"
string(10) "Bla bla 2.""#);
}

/// Replays the php-src `009b` case.
#[test]
fn test_php_src_simplexml_009b() {
    if skip_without_xml_native("test_php_src_simplexml_009b") { return; }
    let out = run_case(r#"<?php
$sxe = simplexml_load_string(<<<EOF
<?xml version='1.0'?>
<!DOCTYPE sxe SYSTEM "notfound.dtd">
<sxe id="elem1">
 Plain text.
 <elem1 attr1='first'>Bla bla 1.<!-- comment --><elem2>
   Here we have some text data.
  </elem2></elem1>
 <elem11 attr2='second'>Bla bla 2.</elem11>
</sxe>
EOF
);
var_dump($sxe->children());
"#);
    assert_format(&out, r#"object(SimpleXMLElement)#%d (3) {
  ["@attributes"]=>
  array(1) {
    ["id"]=>
    string(5) "elem1"
  }
  ["elem1"]=>
  string(10) "Bla bla 1."
  ["elem11"]=>
  string(10) "Bla bla 2."
}"#);
}

/// Replays the php-src `010` case.
#[test]
fn test_php_src_simplexml_010() {
    if skip_without_xml_native("test_php_src_simplexml_010") { return; }
    let out = run_case(r#"<?php

class simplexml_inherited extends SimpleXMLElement
{
}

$xml =<<<EOF
<?xml version='1.0'?>
<!DOCTYPE sxe SYSTEM "notfound.dtd">
<sxe id="elem1">
 <elem1 attr1='first'>
  <!-- comment -->
  <elem2>
   <elem3>
    <elem4>
     <?test processing instruction ?>
    </elem4>
   </elem3>
  </elem2>
 </elem1>
</sxe>
EOF;

var_dump(simplexml_load_string($xml, 'simplexml_inherited'));

"#);
    assert_format(&out, r#"object(simplexml_inherited)#%d (2) {
  ["@attributes"]=>
  array(1) {
    ["id"]=>
    string(5) "elem1"
  }
  ["elem1"]=>
  object(simplexml_inherited)#%d (3) {
    ["@attributes"]=>
    array(1) {
      ["attr1"]=>
      string(5) "first"
    }
    ["comment"]=>
    object(simplexml_inherited)#%d (0) {
    }
    ["elem2"]=>
    object(simplexml_inherited)#%d (1) {
      ["elem3"]=>
      object(simplexml_inherited)#%d (1) {
        ["elem4"]=>
        object(simplexml_inherited)#%d (1) {
          ["test"]=>
          object(simplexml_inherited)#%d (0) {
          }
        }
      }
    }
  }
}"#);
}

/// Replays the php-src `011` case.
#[test]
fn test_php_src_simplexml_011() {
    if skip_without_xml_native("test_php_src_simplexml_011") { return; }
    let out = run_case(r#"<?php

$xml =<<<EOF
<?xml version="1.0" encoding="ISO-8859-1" ?>
<foo>
  <bar>bar</bar>
  <baz>baz1</baz>
  <baz>baz2</baz>
</foo>
EOF;

$sxe = simplexml_load_string($xml);

echo "===BAR===\n";
echo $sxe->bar;
echo "\n";

echo "===BAZ===\n";
echo $sxe->baz;
echo "\n";

echo "===BAZ0===\n";
echo $sxe->baz[0];
echo "\n";

echo "===BAZ1===\n";
print $sxe->baz[1];
echo "\n";
"#);
    assert_exact(&out, r#"===BAR===
bar
===BAZ===
baz1
===BAZ0===
baz1
===BAZ1===
baz2"#);
}

/// Replays the php-src `012` case.
#[test]
fn test_php_src_simplexml_012() {
    if skip_without_xml_native("test_php_src_simplexml_012") { return; }
    let out = run_case(r#"<?php

$xml =<<<EOF
<?xml version="1.0" encoding="ISO-8859-1" ?>
<foo/>
EOF;

$sxe = simplexml_load_string($xml);

try {
    $sxe[""] = "value";
} catch (ValueError $exception) {
    echo $exception->getMessage() . "\n";
}

$sxe["attr"] = "value";

echo $sxe->asXML();

$sxe["attr"] = "new value";

echo $sxe->asXML();

try {
    $sxe[] = "error";
} catch (ValueError $exception) {
    echo $exception->getMessage() . "\n";
}

"#);
    assert_exact(&out, r#"Cannot create attribute with an empty name
<?xml version="1.0" encoding="ISO-8859-1"?>
<foo attr="value"/>
<?xml version="1.0" encoding="ISO-8859-1"?>
<foo attr="new value"/>
Cannot append to an attribute list"#);
}

/// Replays the php-src `013` case.
#[test]
fn test_php_src_simplexml_013() {
    if skip_without_xml_native("test_php_src_simplexml_013") { return; }
    let out = run_case(r#"<?php

$xml =<<<EOF
<?xml version="1.0" encoding="ISO-8859-1" ?>
<foo>bar<baz/>bar</foo>
EOF;

$sxe = simplexml_load_string($xml);

var_dump((string)$sxe);

"#);
    assert_exact(&out, r#"string(6) "barbar""#);
}

/// Replays the php-src `014` case.
#[test]
fn test_php_src_simplexml_014() {
    if skip_without_xml_native("test_php_src_simplexml_014") { return; }
    let out = run_case(r#"<?php
$xml =<<<EOF
<people>
   <person name="Joe"></person>
</people>
EOF;

$people = simplexml_load_string($xml);
var_dump($people->person['name']);
var_dump($people->person['age']);
$person = $people->person;
$person['name'] = "XXX";
var_dump($people->person['name']);
$people->person['age'] = 30;
var_dump($people->person['age']);
echo "---Unset:---\n";
unset($people->person['age']);
echo "---Unset?---\n";
var_dump($people->person['age']);
var_dump(isset($people->person['age']));
$people->person['age'] = 30;
echo "---Unsupported---\n";
var_dump($people->person['age']);
$people->person['age'] += 5;
var_dump($people->person['age']);
"#);
    assert_format(&out, r#"object(SimpleXMLElement)#%d (1) {
  [0]=>
  string(3) "Joe"
}
NULL
object(SimpleXMLElement)#%d (1) {
  [0]=>
  string(3) "XXX"
}
object(SimpleXMLElement)#%d (1) {
  [0]=>
  string(2) "30"
}
---Unset:---
---Unset?---
NULL
bool(false)
---Unsupported---
object(SimpleXMLElement)#%d (1) {
  [0]=>
  string(2) "30"
}
object(SimpleXMLElement)#%d (1) {
  [0]=>
  string(2) "35"
}"#);
}

/// Replays the php-src `014a` case.
#[test]
fn test_php_src_simplexml_014a() {
    if skip_without_xml_native("test_php_src_simplexml_014a") { return; }
    let out = run_case(r#"<?php
$xml =<<<EOF
<people>
   <person name="Joe"></person>
</people>
EOF;

$people = simplexml_load_string($xml);
var_dump($people->person[0]['name']);
var_dump($people->person[0]['age']);
$person = $people->person[0];
$person['name'] = "XXX";
var_dump($people->person[0]['name']);
$people->person[0]['age'] = 30;
var_dump($people->person[0]['age']);
echo "---Unset:---\n";
unset($people->person[0]['age']);
echo "---Unset?---\n";
var_dump($people->person[0]['age']);
var_dump(isset($people->person[0]['age']));
echo "---Unsupported---\n";
var_dump($people->person[0]['age']);
$people->person['age'] += 5;
var_dump($people->person[0]['age']);
"#);
    assert_format(&out, r#"object(SimpleXMLElement)#%d (1) {
  [0]=>
  string(3) "Joe"
}
NULL
object(SimpleXMLElement)#%d (1) {
  [0]=>
  string(3) "XXX"
}
object(SimpleXMLElement)#%d (1) {
  [0]=>
  string(2) "30"
}
---Unset:---
---Unset?---
NULL
bool(false)
---Unsupported---
NULL
object(SimpleXMLElement)#%d (1) {
  [0]=>
  string(1) "5"
}"#);
}

/// Replays the php-src `014b` case.
#[test]
fn test_php_src_simplexml_014b() {
    if skip_without_xml_native("test_php_src_simplexml_014b") { return; }
    let out = run_case(r#"<?php
$xml =<<<EOF
<people>
   <person name="Joe"></person>
   <person name="Boe"></person>
</people>
EOF;

$people = simplexml_load_string($xml);
var_dump($people->person[0]['name']);
var_dump($people->person[1]['age']);
$person = $people->person[1];
$person['name'] = "XXX";
var_dump($people->person[1]['name']);
$people->person[1]['age'] = 30;
var_dump($people->person[1]['age']);
echo "---Unset:---\n";
unset($people->person[1]['age']);
echo "---Unset?---\n";
var_dump($people->person[1]['age']);
var_dump(isset($people->person[1]['age']));
echo "---Unsupported---\n";
$people->person[1]['age'] += 5;
var_dump($people->person[1]['age']);
"#);
    assert_format(&out, r#"object(SimpleXMLElement)#%d (1) {
  [0]=>
  string(3) "Joe"
}
NULL
object(SimpleXMLElement)#%d (1) {
  [0]=>
  string(3) "XXX"
}
object(SimpleXMLElement)#%d (1) {
  [0]=>
  string(2) "30"
}
---Unset:---
---Unset?---
NULL
bool(false)
---Unsupported---
object(SimpleXMLElement)#%d (1) {
  [0]=>
  string(1) "5"
}"#);
}

/// Replays the php-src `015` case.
#[test]
fn test_php_src_simplexml_015() {
    if skip_without_xml_native("test_php_src_simplexml_015") { return; }
    let out = run_case(r#"<?php
$xml =<<<EOF
<people>
   <person name="Joe"></person>
</people>
EOF;

$xml2 =<<<EOF
<people>
   <person name="Joe"></person>
   <person name="Boe"></person>
</people>
EOF;

$people = simplexml_load_string($xml);
var_dump($people->person['name']);
var_dump($people->person[0]['name']);
//$people->person['name'] = "XXX";
//var_dump($people->person['name']);
//var_dump($people->person[0]['name']);
//$people->person[0]['name'] = "YYY";
//var_dump($people->person['name']);
//var_dump($people->person[0]['name']);
//unset($people->person[0]['name']);
//var_dump($people->person['name']);
//var_dump($people->person[0]['name']);
//var_dump(isset($people->person['name']));
//var_dump(isset($people->person[0]['name']));
$people = simplexml_load_string($xml2);
var_dump($people->person[0]['name']);
var_dump($people->person[1]['name']);
"#);
    assert_format(&out, r#"object(SimpleXMLElement)#%d (1) {
  [0]=>
  string(3) "Joe"
}
object(SimpleXMLElement)#%d (1) {
  [0]=>
  string(3) "Joe"
}
object(SimpleXMLElement)#%d (1) {
  [0]=>
  string(3) "Joe"
}
object(SimpleXMLElement)#%d (1) {
  [0]=>
  string(3) "Boe"
}"#);
}

/// Replays the php-src `016` case.
#[test]
fn test_php_src_simplexml_016() {
    if skip_without_xml_native("test_php_src_simplexml_016") { return; }
    let out = run_case(r#"<?php
$xml =<<<EOF
<people>
   <person name="Joe"></person>
</people>
EOF;

$people = simplexml_load_string($xml);
var_dump($people->person['name']);
$people->person['name'] = $people->person['name'] . 'Foo';
var_dump($people->person['name']);
$people->person['name'] .= 'Bar';
var_dump($people->person['name']);

echo "---[0]---\n";

$people = simplexml_load_string($xml);
var_dump($people->person[0]['name']);
$people->person[0]['name'] = $people->person[0]['name'] . 'Foo';
var_dump($people->person[0]['name']);
$people->person[0]['name'] .= 'Bar';
var_dump($people->person[0]['name']);

"#);
    assert_format(&out, r#"object(SimpleXMLElement)#%d (1) {
  [0]=>
  string(3) "Joe"
}
object(SimpleXMLElement)#%d (1) {
  [0]=>
  string(6) "JoeFoo"
}
object(SimpleXMLElement)#%d (1) {
  [0]=>
  string(9) "JoeFooBar"
}
---[0]---
object(SimpleXMLElement)#%d (1) {
  [0]=>
  string(3) "Joe"
}
object(SimpleXMLElement)#%d (1) {
  [0]=>
  string(6) "JoeFoo"
}
object(SimpleXMLElement)#%d (1) {
  [0]=>
  string(9) "JoeFooBar"
}"#);
}

/// Replays the php-src `016a` case.
#[test]
fn test_php_src_simplexml_016a() {
    if skip_without_xml_native("test_php_src_simplexml_016a") { return; }
    let out = run_case(r#"<?php
$xml =<<<EOF
<people>
   <person name="Foo"></person>
</people>
EOF;

$people = simplexml_load_string($xml);
var_dump($people->person['name']);
$people->person['name'] .= 'Bar';
var_dump($people->person['name']);

"#);
    assert_format(&out, r#"object(SimpleXMLElement)#%d (1) {
  [0]=>
  string(3) "Foo"
}
object(SimpleXMLElement)#%d (1) {
  [0]=>
  string(6) "FooBar"
}"#);
}

/// Replays the php-src `017` case.
#[test]
fn test_php_src_simplexml_017() {
    if skip_without_xml_native("test_php_src_simplexml_017") { return; }
    let out = run_case(r#"<?php
$xml =<<<EOF
<people>
   <person name="Joe">
     <child name="Ann" />
     <child name="Marray" />
   </person>
   <person name="Boe">
     <child name="Joe" />
     <child name="Ann" />
   </person>
</people>
EOF;
$xml1 =<<<EOF
<people>
   <person name="Joe">
     <child name="Ann" />
   </person>
</people>
EOF;

function print_xml($xml) {
  foreach($xml->children() as $person) {
    echo "person: ".$person['name']."\n";
    foreach($person->children() as $child) {
      echo "  child: ".$child['name']."\n";
    }
  }
}

function print_xml2($xml) {
  for ($i=0;$i<count($xml->person);$i++) {
    $person = $xml->person[$i];
    echo "person: ".$person['name']."\n";
    for ($j=0;$j<count($person->child);$j++) {
      echo "  child: ".$person->child[$j]['name']."\n";
    }
  }
}

echo "---11---\n";
print_xml(simplexml_load_string($xml));
echo "---12---\n";
print_xml(simplexml_load_string($xml1));
echo "---21---\n";
print_xml2(simplexml_load_string($xml));
echo "---22---\n";
print_xml2(simplexml_load_string($xml1));
"#);
    assert_exact(&out, r#"---11---
person: Joe
  child: Ann
  child: Marray
person: Boe
  child: Joe
  child: Ann
---12---
person: Joe
  child: Ann
---21---
person: Joe
  child: Ann
  child: Marray
person: Boe
  child: Joe
  child: Ann
---22---
person: Joe
  child: Ann"#);
}

/// Replays the php-src `018` case.
#[test]
fn test_php_src_simplexml_018() {
    if skip_without_xml_native("test_php_src_simplexml_018") { return; }
    let out = run_case(r#"<?php
$xml =<<<EOF
<people>
   <person name="Joe">
     Text1
     <child name="Ann" />
     Text2
     <child name="Marray" />
     Text3
   </person>
   <person name="Boe">
     <child name="Joe" />
     <child name="Ann" />
   </person>
</people>
EOF;
$xml1 =<<<EOF
<people>
   <person name="Joe">
     <child />
   </person>
</people>
EOF;

function traverse_xml($pad,$xml) {
  foreach($xml->children() as $name => $node) {
    echo $pad."<$name";
    foreach($node->attributes() as $attr => $value) {
      echo " $attr=\"$value\"";
    }
    echo ">\n";
    traverse_xml($pad."  ",$node);
    echo $pad."</$name>\n";
  }
}

traverse_xml("",simplexml_load_string($xml));
echo "----------\n";
traverse_xml("",simplexml_load_string($xml1));
echo "---Done---\n";
"#);
    assert_exact(&out, r#"<person name="Joe">
  <child name="Ann">
  </child>
  <child name="Marray">
  </child>
</person>
<person name="Boe">
  <child name="Joe">
  </child>
  <child name="Ann">
  </child>
</person>
----------
<person name="Joe">
  <child>
  </child>
</person>
---Done---"#);
}

/// Replays the php-src `019` case.
#[test]
fn test_php_src_simplexml_019() {
    if skip_without_xml_native("test_php_src_simplexml_019") { return; }
    let out = run_case(r#"<?php

$sxe = simplexml_load_string(<<<EOF
<?xml version='1.0'?>
<!DOCTYPE sxe SYSTEM "notfound.dtd">
<sxe id="elem1">
 Plain text.
 <elem1 attr1='first'>
  Bla bla 1.
  <!-- comment -->
  <elem2>
   Here we have some text data.
   <elem3>
    And here some more.
    <elem4>
     Wow once again.
    </elem4>
   </elem3>
  </elem2>
 </elem1>
 <elem11 attr2='second'>
  Bla bla 2.
  <elem111>
   Foo Bar
  </elem111>
 </elem11>
</sxe>
EOF
);

foreach($sxe->children() as $name => $data) {
    var_dump($name);
    var_dump(trim($data));
}

echo "===CLONE===\n";

foreach(clone $sxe->children() as $name => $data) {
    var_dump($name);
    var_dump(trim($data));
}

echo "===ELEMENT===\n";

foreach($sxe->elem11->children() as $name => $data) {
    var_dump($name);
    var_dump(trim($data));
}

echo "===COMMENT===\n";

foreach($sxe->elem1->children() as $name => $data) {
    var_dump($name);
    var_dump(trim($data));
}

"#);
    assert_exact(&out, r#"string(5) "elem1"
string(10) "Bla bla 1."
string(6) "elem11"
string(10) "Bla bla 2."
===CLONE===
string(5) "elem1"
string(10) "Bla bla 1."
string(6) "elem11"
string(10) "Bla bla 2."
===ELEMENT===
string(7) "elem111"
string(7) "Foo Bar"
===COMMENT===
string(5) "elem2"
string(28) "Here we have some text data.""#);
}

/// Replays the php-src `020` case.
#[test]
fn test_php_src_simplexml_020() {
    if skip_without_xml_native("test_php_src_simplexml_020") { return; }
    let out = run_case(r#"<?php

$doc = simplexml_load_string('<root><name attr="foo">bar</name></root>');
print $doc->name["attr"];
print "\n";
if ($doc->name["attr"] == "foo") {
         print "Works\n";
} else {
         print "Error\n";
}
"#);
    assert_exact(&out, r#"foo
Works"#);
}

/// Replays the php-src `021` case.
#[test]
fn test_php_src_simplexml_021() {
    if skip_without_xml_native("test_php_src_simplexml_021") { return; }
    let out = run_case(r#"<?php

$ok = 1;
$doc = simplexml_load_string('<root><exists>foo</exists></root>');
if(!isset($doc->exists)) {
    $ok *= 0;
}
if(isset($doc->doesnotexist)) {
    $ok *= 0;
}
if ($ok) {
         print "Works\n";
} else {
         print "Error\n";
}
"#);
    assert_exact(&out, r#"Works"#);
}

/// Replays the php-src `022` case.
#[test]
fn test_php_src_simplexml_022() {
    if skip_without_xml_native("test_php_src_simplexml_022") { return; }
    let out = run_case(r#"<?php

$xml =<<<EOF
<?xml version='1.0'?>
<pres><content><file glob="slide_*.xml"/></content></pres>
EOF;

$sxe = simplexml_load_string($xml);

echo "===CONTENT===\n";
var_dump($sxe->content);

echo "===FILE===\n";
var_dump($sxe->content->file);

echo "===FOREACH===\n";
foreach($sxe->content->file as $file)
{
    var_dump($file);
    var_dump($file['glob']);
}

"#);
    assert_format(&out, r#"===CONTENT===
object(SimpleXMLElement)#%d (1) {
  ["file"]=>
  object(SimpleXMLElement)#%d (1) {
    ["@attributes"]=>
    array(1) {
      ["glob"]=>
      string(11) "slide_*.xml"
    }
  }
}
===FILE===
object(SimpleXMLElement)#%d (1) {
  ["@attributes"]=>
  array(1) {
    ["glob"]=>
    string(11) "slide_*.xml"
  }
}
===FOREACH===
object(SimpleXMLElement)#%d (1) {
  ["@attributes"]=>
  array(1) {
    ["glob"]=>
    string(11) "slide_*.xml"
  }
}
object(SimpleXMLElement)#%d (1) {
  [0]=>
  string(11) "slide_*.xml"
}"#);
}

/// Replays the php-src `023` case.
#[test]
fn test_php_src_simplexml_023() {
    if skip_without_xml_native("test_php_src_simplexml_023") { return; }
    let out = run_case(r#"<?php

$xml =<<<EOF
<?xml version='1.0'?>
<!DOCTYPE talks SYSTEM "nbsp.dtd" [
<!ELEMENT root  EMPTY>
<!ATTLIST root  attr1 CDATA #IMPLIED>
<!ENTITY  nbsp   "&#38;#x00A0;">
]>
<root attr='foo&nbsp;bar&nbsp;baz'></root>
EOF;

$sxe = simplexml_load_string($xml);

var_dump($sxe);
var_dump($sxe['attr']);
"#);
    assert_format(&out, r#"object(SimpleXMLElement)#%d (1) {
  ["@attributes"]=>
  array(1) {
    ["attr"]=>
    string(%d) "foo%sbar%sbaz"
  }
}
object(SimpleXMLElement)#%d (1) {
  [0]=>
  string(%d) "foo%sbar%sbaz"
}"#);
}

/// Replays the php-src `024` case.
#[test]
fn test_php_src_simplexml_024() {
    if skip_without_xml_native("test_php_src_simplexml_024") { return; }
    let out = run_case(r#"<?php

$xml =<<<EOF
<?xml version='1.0'?>
<root>
<elem attr1='11' attr2='12' attr3='13'/>
<elem attr1='21' attr2='22' attr3='23'/>
<elem attr1='31' attr2='32' attr3='33'/>
</root>
EOF;

$sxe = simplexml_load_string($xml);

function test($xpath)
{
    global $sxe;

    echo "===$xpath===\n";
    var_dump($sxe->xpath($xpath));
}

test('elem/@attr2');
test('//@attr2');
test('//@*');
test('elem[2]/@attr2');

"#);
    assert_format(&out, r#"===elem/@attr2===
array(3) {
  [0]=>
  object(SimpleXMLElement)#%d (1) {
    ["@attributes"]=>
    array(1) {
      ["attr2"]=>
      string(2) "12"
    }
  }
  [1]=>
  object(SimpleXMLElement)#%d (1) {
    ["@attributes"]=>
    array(1) {
      ["attr2"]=>
      string(2) "22"
    }
  }
  [2]=>
  object(SimpleXMLElement)#%d (1) {
    ["@attributes"]=>
    array(1) {
      ["attr2"]=>
      string(2) "32"
    }
  }
}
===//@attr2===
array(3) {
  [0]=>
  object(SimpleXMLElement)#%d (1) {
    ["@attributes"]=>
    array(1) {
      ["attr2"]=>
      string(2) "12"
    }
  }
  [1]=>
  object(SimpleXMLElement)#%d (1) {
    ["@attributes"]=>
    array(1) {
      ["attr2"]=>
      string(2) "22"
    }
  }
  [2]=>
  object(SimpleXMLElement)#%d (1) {
    ["@attributes"]=>
    array(1) {
      ["attr2"]=>
      string(2) "32"
    }
  }
}
===//@*===
array(9) {
  [0]=>
  object(SimpleXMLElement)#%d (1) {
    ["@attributes"]=>
    array(1) {
      ["attr1"]=>
      string(2) "11"
    }
  }
  [1]=>
  object(SimpleXMLElement)#%d (1) {
    ["@attributes"]=>
    array(1) {
      ["attr2"]=>
      string(2) "12"
    }
  }
  [2]=>
  object(SimpleXMLElement)#%d (1) {
    ["@attributes"]=>
    array(1) {
      ["attr3"]=>
      string(2) "13"
    }
  }
  [3]=>
  object(SimpleXMLElement)#%d (1) {
    ["@attributes"]=>
    array(1) {
      ["attr1"]=>
      string(2) "21"
    }
  }
  [4]=>
  object(SimpleXMLElement)#%d (1) {
    ["@attributes"]=>
    array(1) {
      ["attr2"]=>
      string(2) "22"
    }
  }
  [5]=>
  object(SimpleXMLElement)#%d (1) {
    ["@attributes"]=>
    array(1) {
      ["attr3"]=>
      string(2) "23"
    }
  }
  [6]=>
  object(SimpleXMLElement)#%d (1) {
    ["@attributes"]=>
    array(1) {
      ["attr1"]=>
      string(2) "31"
    }
  }
  [7]=>
  object(SimpleXMLElement)#%d (1) {
    ["@attributes"]=>
    array(1) {
      ["attr2"]=>
      string(2) "32"
    }
  }
  [8]=>
  object(SimpleXMLElement)#%d (1) {
    ["@attributes"]=>
    array(1) {
      ["attr3"]=>
      string(2) "33"
    }
  }
}
===elem[2]/@attr2===
array(1) {
  [0]=>
  object(SimpleXMLElement)#%d (1) {
    ["@attributes"]=>
    array(1) {
      ["attr2"]=>
      string(2) "22"
    }
  }
}"#);
}

/// Replays the php-src `025` case.
#[test]
fn test_php_src_simplexml_025() {
    if skip_without_xml_native("test_php_src_simplexml_025") { return; }
    let out = run_case(r#"<?php

$xml =<<<EOF
<?xml version='1.0'?>
<xhtml:html xmlns:html='http://www.w3.org/1999/xhtml' xmlns:xhtml='http://www.w3.org/TR/REC-html40'>
<xhtml:head><xhtml:title xmlns:xhtml='http://www.w3.org/TR/REC-html401'>bla</xhtml:title></xhtml:head>
<xhtml:body html:title="b">
<html:h1>bla</html:h1>
<foo:bar xmlns:foo='foobar' xmlns:baz='foobarbaz'/>
</xhtml:body>
</xhtml:html>
EOF;

$sxe = simplexml_load_string($xml);

var_dump($sxe->getNamespaces());
var_dump($sxe->getNamespaces(true));
var_dump($sxe->getDocNamespaces());
var_dump($sxe->getDocNamespaces(true));

$xml =<<<EOF
<?xml version='1.0'?>
<html xmlns='http://www.w3.org/1999/xhtml'>
<head><title xmlns='http://www.w3.org/TR/REC-html40'>bla</title></head>
</html>
EOF;

$sxe = simplexml_load_string($xml);

var_dump($sxe->getNamespaces());
var_dump($sxe->getDocNamespaces());

$xml =<<<EOF
<?xml version='1.0'?>
<root/>
EOF;

$sxe = simplexml_load_string($xml);

var_dump($sxe->getNamespaces());
var_dump($sxe->getDocNamespaces());

"#);
    assert_exact(&out, r#"array(1) {
  ["xhtml"]=>
  string(31) "http://www.w3.org/TR/REC-html40"
}
array(3) {
  ["xhtml"]=>
  string(31) "http://www.w3.org/TR/REC-html40"
  ["html"]=>
  string(28) "http://www.w3.org/1999/xhtml"
  ["foo"]=>
  string(6) "foobar"
}
array(2) {
  ["html"]=>
  string(28) "http://www.w3.org/1999/xhtml"
  ["xhtml"]=>
  string(31) "http://www.w3.org/TR/REC-html40"
}
array(4) {
  ["html"]=>
  string(28) "http://www.w3.org/1999/xhtml"
  ["xhtml"]=>
  string(31) "http://www.w3.org/TR/REC-html40"
  ["foo"]=>
  string(6) "foobar"
  ["baz"]=>
  string(9) "foobarbaz"
}
array(1) {
  [""]=>
  string(28) "http://www.w3.org/1999/xhtml"
}
array(1) {
  [""]=>
  string(28) "http://www.w3.org/1999/xhtml"
}
array(0) {
}
array(0) {
}"#);
}

/// Replays the php-src `026` case.
#[test]
fn test_php_src_simplexml_026() {
    if skip_without_xml_native("test_php_src_simplexml_026") { return; }
    let out = run_case(r#"<?php
$xml =<<<EOF
<people>
  <person>Jane</person>
</people>
EOF;

function traverse_xml($xml, $pad = '')
{
  $name = $xml->getName();
  echo "$pad<$name";
  foreach($xml->attributes() as $attr => $value)
  {
    echo " $attr=\"$value\"";
  }
  echo ">" . trim($xml) . "\n";
  foreach($xml->children() as $node)
  {
    traverse_xml($node, $pad.'  ');
  }
  echo $pad."</$name>\n";
}


$people = simplexml_load_string($xml);
traverse_xml($people);

"#);
    assert_exact(&out, r#"<people>
  <person>Jane
  </person>
</people>"#);
}

/// Replays the php-src `027` case.
#[test]
fn test_php_src_simplexml_027() {
    if skip_without_xml_native("test_php_src_simplexml_027") { return; }
    let out = run_case(r#"<?php
$xml =<<<EOF
<people></people>
EOF;

function traverse_xml($xml, $pad = '')
{
  $name = $xml->getName();
  echo "$pad<$name";
  foreach($xml->attributes() as $attr => $value)
  {
    echo " $attr=\"$value\"";
  }
  echo ">" . trim($xml) . "\n";
  foreach($xml->children() as $node)
  {
    traverse_xml($node, $pad.'  ');
  }
  echo $pad."</$name>\n";
}


$people = simplexml_load_string($xml);
traverse_xml($people);
$people->person = 'Joe';
$people->person['gender'] = 'male';
traverse_xml($people);
$people->person = 'Jane';
traverse_xml($people);
$people->person['gender'] = 'female';
$people->person[1] = 'Joe';
$people->person[1]['gender'] = 'male';
traverse_xml($people);
$people->person[3] = 'Minni-me';
$people->person[2]['gender'] = 'male';
traverse_xml($people);
$people->person[3]['gender'] = 'error';
traverse_xml($people);
"#);
    assert_format(&out, r#"<people>
</people>
<people>
  <person gender="male">Joe
  </person>
</people>
<people>
  <person gender="male">Jane
  </person>
</people>
<people>
  <person gender="female">Jane
  </person>
  <person gender="male">Joe
  </person>
</people>

Warning: main(): Cannot add element person number 3 when only 2 such elements exist in %stest.php on line %d
<people>
  <person gender="female">Jane
  </person>
  <person gender="male">Joe
  </person>
  <person gender="male">Minni-me
  </person>
</people>
<people>
  <person gender="female">Jane
  </person>
  <person gender="male">Joe
  </person>
  <person gender="male">Minni-me
  </person>
  <person gender="error">
  </person>
</people>"#);
}

/// Replays the php-src `028` case.
#[test]
fn test_php_src_simplexml_028() {
    if skip_without_xml_native("test_php_src_simplexml_028") { return; }
    let out = run_case(r#"<?php
$xml =<<<EOF
<people></people>
EOF;

function traverse_xml($xml, $pad = '')
{
  $name = $xml->getName();
  echo "$pad<$name";
  foreach($xml->attributes() as $attr => $value)
  {
    echo " $attr=\"$value\"";
  }
  echo ">" . trim($xml) . "\n";
  foreach($xml->children() as $node)
  {
    traverse_xml($node, $pad.'  ');
  }
  echo $pad."</$name>\n";
}


$people = simplexml_load_string($xml);
traverse_xml($people);
$people->person['name'] = 'John';
traverse_xml($people);

"#);
    assert_exact(&out, r#"<people>
</people>
<people>
  <person name="John">
  </person>
</people>"#);
}

/// Replays the php-src `029` case.
#[test]
fn test_php_src_simplexml_029() {
    if skip_without_xml_native("test_php_src_simplexml_029") { return; }
    let out = run_case(r#"<?php
$xml =<<<EOF
<people>
  <person name="Joe"/>
  <person name="John">
    <children>
      <person name="Joe"/>
    </children>
  </person>
  <person name="Jane"/>
</people>
EOF;

$people = simplexml_load_string($xml);

foreach($people as $person)
{
    var_dump((string)$person['name']);
    var_dump(count($people));
    var_dump(count($person));
}

"#);
    assert_exact(&out, r#"string(3) "Joe"
int(3)
int(0)
string(4) "John"
int(3)
int(1)
string(4) "Jane"
int(3)
int(0)"#);
}

/// Replays the php-src `030` case.
#[test]
fn test_php_src_simplexml_030() {
    if skip_without_xml_native("test_php_src_simplexml_030") { return; }
    let out = run_case(r#"<?php
$xml =<<<EOF
<root s:att1="b" att1="a"
      xmlns:s="urn::test" xmlns:t="urn::test-t">
   <child1>test</child1>
   <child1>test 2</child1>
   <s:child3 />
</root>
EOF;

$sxe = simplexml_load_string($xml);

echo $sxe->child1[0]."\n";
echo $sxe->child1[1]."\n\n";

var_dump(isset($sxe->child1[1]));
unset($sxe->child1[1]);
var_dump(isset($sxe->child1[1]));
echo "\n";

$atts = $sxe->attributes("urn::test");
var_dump(isset($atts[0]));
unset($atts[0]);
var_dump(isset($atts[0]));
var_dump(isset($atts[TRUE]));

"#);
    assert_exact(&out, r#"test
test 2

bool(true)
bool(false)

bool(true)
bool(false)
bool(false)"#);
}

/// Replays the php-src `031` case.
#[test]
fn test_php_src_simplexml_031() {
    if skip_without_xml_native("test_php_src_simplexml_031") { return; }
    let out = run_case(r#"<?php
$xml =<<<EOF
<root s:att1="b" att1="a"
      xmlns:s="urn::test" xmlns:t="urn::test-t">
   <child1>test</child1>
   <child1>test 2</child1>
   <s:child3 />
</root>
EOF;

$sxe = simplexml_load_string($xml);

/* Add new attribute in a new namespace */
$sxe->addAttribute('v:att11', 'xxx', 'urn::test-v');

/* Try to add attribute again -> display warning as method is for new Attr only */
$sxe->addAttribute('v:att11', 'xxx', 'urn::test-v');

/* Add new attribute w/o namespace */
$sxe->addAttribute('att2', 'no-ns');

$d = $sxe->attributes();
/* Try to add element to attribute -> display warning and do not add */
$d->addChild('m:test', 'myval', 'urn::test');


/* Test adding elements in various configurations */
$sxe->addChild('m:test1', 'myval', 'urn::test');

/* New namespace test */
$n = $sxe->addChild('m:test2', 'myval', 'urn::testnew');

$sxe->addChild('test3', 'myval', 'urn::testnew');
$sxe->addChild('test4', 'myval');

/* Does not add prefix here although name is valid (but discouraged) - change behavior? */
$sxe->addChild('s:test5', 'myval');

echo $sxe->asXML();
"#);
    assert_format(&out, r#"Warning: SimpleXMLElement::addAttribute(): Attribute already exists in %stest.php on line %d

Warning: SimpleXMLElement::addChild(): Cannot add element to attributes in %stest.php on line %d
<?xml version="1.0"?>
<root xmlns:s="urn::test" xmlns:t="urn::test-t" xmlns:v="urn::test-v" s:att1="b" att1="a" v:att11="xxx" att2="no-ns">
   <child1>test</child1>
   <child1>test 2</child1>
   <s:child3/>
<s:test1>myval</s:test1><m:test2 xmlns:m="urn::testnew">myval</m:test2><test3 xmlns="urn::testnew">myval</test3><test4>myval</test4><test5>myval</test5></root>"#);
}

/// Replays the php-src `032` case.
#[test]
fn test_php_src_simplexml_032() {
    if skip_without_xml_native("test_php_src_simplexml_032") { return; }
    let out = run_case(r#"<?php
$xml =<<<EOF
<people>
  <person name="Joe"/>
  <person name="John">
    <children>
      <person name="Joe"/>
    </children>
  </person>
  <person name="Jane"/>
</people>
EOF;

$xml1 =<<<EOF
<people>
  <person name="John">
    <children>
      <person name="Joe"/>
    </children>
  </person>
  <person name="Jane"/>
</people>
EOF;


$people = simplexml_load_string($xml);
$people1 = simplexml_load_string($xml);
$people2 = simplexml_load_string($xml1);

var_dump($people1 == $people);
var_dump($people2 == $people);
var_dump($people2 == $people1);

"#);
    assert_exact(&out, r#"bool(false)
bool(false)
bool(false)"#);
}

/// Replays the php-src `033` case.
#[test]
fn test_php_src_simplexml_033() {
    if skip_without_xml_native("test_php_src_simplexml_033") { return; }
    let out = run_case(r#"<?php

$xml =<<<EOF
<people>
test
  <person name="Joe"/>
  <person name="John">
    <children>
      <person name="Joe"/>
    </children>
  </person>
  <person name="Jane"/>
</people>
EOF;

$foo = simplexml_load_string( "<foo />" );
$people = simplexml_load_string($xml);

var_dump((bool)$foo);
var_dump((bool)$people);
var_dump((int)$foo);
var_dump((int)$people);
var_dump((float)$foo);
var_dump((float)$people);
var_dump((string)$foo);
var_dump((string)$people);
var_dump((array)$foo);
var_dump((array)$people);
var_dump((object)$foo);
var_dump((object)$people);

"#);
    assert_format(&out, r#"bool(false)
bool(true)
int(0)
int(0)
float(0)
float(0)
string(0) ""
string(15) "
test
  
  
  
"
array(0) {
}
array(1) {
  ["person"]=>
  array(3) {
    [0]=>
    object(SimpleXMLElement)#%d (1) {
      ["@attributes"]=>
      array(1) {
        ["name"]=>
        string(3) "Joe"
      }
    }
    [1]=>
    object(SimpleXMLElement)#%d (2) {
      ["@attributes"]=>
      array(1) {
        ["name"]=>
        string(4) "John"
      }
      ["children"]=>
      object(SimpleXMLElement)#%d (1) {
        ["person"]=>
        object(SimpleXMLElement)#%d (1) {
          ["@attributes"]=>
          array(1) {
            ["name"]=>
            string(3) "Joe"
          }
        }
      }
    }
    [2]=>
    object(SimpleXMLElement)#%d (1) {
      ["@attributes"]=>
      array(1) {
        ["name"]=>
        string(4) "Jane"
      }
    }
  }
}
object(SimpleXMLElement)#%d (0) {
}
object(SimpleXMLElement)#%d (1) {
  ["person"]=>
  array(3) {
    [0]=>
    object(SimpleXMLElement)#%d (1) {
      ["@attributes"]=>
      array(1) {
        ["name"]=>
        string(3) "Joe"
      }
    }
    [1]=>
    object(SimpleXMLElement)#%d (2) {
      ["@attributes"]=>
      array(1) {
        ["name"]=>
        string(4) "John"
      }
      ["children"]=>
      object(SimpleXMLElement)#%d (1) {
        ["person"]=>
        object(SimpleXMLElement)#%d (1) {
          ["@attributes"]=>
          array(1) {
            ["name"]=>
            string(3) "Joe"
          }
        }
      }
    }
    [2]=>
    object(SimpleXMLElement)#%d (1) {
      ["@attributes"]=>
      array(1) {
        ["name"]=>
        string(4) "Jane"
      }
    }
  }
}"#);
}

/// Replays the php-src `034` case.
#[test]
fn test_php_src_simplexml_034() {
    if skip_without_xml_native("test_php_src_simplexml_034") { return; }
    let out = run_case(r#"<?php
$string = '<?xml version="1.0"?>
<foo><bar>
   <p>Blah 1</p>
   <p>Blah 2</p>
   <p>Blah 3</p>
   <tt>Blah 4</tt>
</bar></foo>
';
$foo = simplexml_load_string($string);
$p = $foo->bar->p;
echo count($p);
$p = (array)$foo->bar->p;
echo count($p);
"#);
    assert_exact(&out, r#"33"#);
}

/// Replays the php-src `035` case.
#[test]
fn test_php_src_simplexml_035() {
    if skip_without_xml_native("test_php_src_simplexml_035") { return; }
    let out = run_case(r#"<?php
$string = '<?xml version="1.0"?>
<foo><bar>
   <p>Blah 1</p>
   <p>Blah 2</p>
   <p>Blah 3</p>
   <tt>Blah 4</tt>
</bar></foo>
';
$foo = simplexml_load_string($string);
$p = $foo->bar->p;
echo $p."\n";
echo $p->__toString()."\n";
echo $p."\n";
"#);
    assert_exact(&out, r#"Blah 1
Blah 1
Blah 1"#);
}

/// Replays the php-src `036` case.
#[test]
fn test_php_src_simplexml_036() {
    if skip_without_xml_native("test_php_src_simplexml_036") { return; }
    let out = run_case(r#"<?php
class SXE extends SimpleXmlElement {
    public function count(): int {
        echo "Called Count!\n";
        return parent::count();
    }
}

$str = '<xml><c>asdf</c><c>ghjk</c></xml>';
$sxe = new SXE($str);
var_dump(count($sxe));
"#);
    assert_exact(&out, r#"Called Count!
int(2)"#);
}

/// Replays the php-src `037` case.
#[test]
fn test_php_src_simplexml_037() {
    if skip_without_xml_native("test_php_src_simplexml_037") { return; }
    let out = run_case(r#"<?php

$str = '<xml></xml>';
$sxe = new SimpleXmlElement($str);
var_dump($sxe instanceof Countable);
"#);
    assert_exact(&out, r#"bool(true)"#);
}

/// Replays the php-src `038` case.
#[test]
fn test_php_src_simplexml_038() {
    if skip_without_xml_native("test_php_src_simplexml_038") { return; }
    let out = run_case(r#"<?php
$xml =<<<EOF
<root></root>
EOF;
$root = simplexml_load_string($xml);
var_dump($root->prop = 42);
"#);
    assert_exact(&out, r#"int(42)"#);
}

/// Replays the php-src `SimpleXMLElement_addAttribute_basic` case.
#[test]
fn test_php_src_simplexml_simplexmlelement_addattribute_basic() {
    if skip_without_xml_native("test_php_src_simplexml_simplexmlelement_addattribute_basic") { return; }
    let out = run_case(r#"<?php
    $simple = simplexml_load_file(__DIR__."/book.xml");
    $simple->addAttribute('type','novels');

    var_dump($simple->attributes());
    echo "Done";
"#);
    assert_exact(&out, r#"object(SimpleXMLElement)#2 (1) {
  ["@attributes"]=>
  array(1) {
    ["type"]=>
    string(6) "novels"
  }
}
Done"#);
}

/// Replays the php-src `SimpleXMLElement_addAttribute_required_attribute_name` case.
#[test]
fn test_php_src_simplexml_simplexmlelement_addattribute_required_attribute_name() {
    if skip_without_xml_native("test_php_src_simplexml_simplexmlelement_addattribute_required_attribute_name") { return; }
    let out = run_case(r#"<?php
$a = new SimpleXMLElement("<php>testfest</php>");

try {
    $a->addAttribute( "", "" );
} catch (ValueError $exception) {
    echo $exception->getMessage() . "\n";
}

echo $a->asXML();
"#);
    assert_exact(&out, r#"SimpleXMLElement::addAttribute(): Argument #1 ($qualifiedName) must not be empty
<?xml version="1.0"?>
<php>testfest</php>"#);
}

/// Replays the php-src `SimpleXMLElement_asXML_fragment_filename` case.
#[test]
fn test_php_src_simplexml_simplexmlelement_asxml_fragment_filename() {
    if skip_without_xml_native("test_php_src_simplexml_simplexmlelement_asxml_fragment_filename") { return; }
    let out = run_case(r#"<?php

$sxe = simplexml_load_string(<<<XML
<?xml version="1.0"?>
<container>
    <container2>
        <child id="foo">bar</child>
    </container2>
</container>
XML);
$sxe->container2->asXML(__DIR__."/SimpleXMLElement_asXML_fragment_filename_output.tmp");

// Note: the strange indent is correct: the indent text node preceding container2 is not emitted.
echo file_get_contents(__DIR__."/SimpleXMLElement_asXML_fragment_filename_output.tmp");

"#);
    assert_exact(&out, r#"<container2>
        <child id="foo">bar</child>
    </container2>"#);
}

/// Replays the php-src `SimpleXMLElement_getDocNamespaces` case.
#[test]
fn test_php_src_simplexml_simplexmlelement_getdocnamespaces() {
    if skip_without_xml_native("test_php_src_simplexml_simplexmlelement_getdocnamespaces") { return; }
    let out = run_case(r#"<?php
$xml = @new SimpleXMLElement("X",1);
var_dump($xml->getDocNamespaces());
"#);
    assert_exact(&out, r#"bool(false)"#);
}

/// Replays the php-src `SimpleXMLElement_xpath` case.
#[test]
fn test_php_src_simplexml_simplexmlelement_xpath() {
    if skip_without_xml_native("test_php_src_simplexml_simplexmlelement_xpath") { return; }
    let out = run_case(r#"<?php
// gracefully recover from parsing of invalid XML; not available in PHP
const XML_PARSE_RECOVER = 1;

// we're not interested in checking concrete warnings regarding invalid XML
$xml = @simplexml_load_string("XXXXXXX^", 'SimpleXMLElement', XML_PARSE_RECOVER);

// $xml is supposed to hold a SimpleXMLElement, but not FALSE/NULL
try {
    var_dump($xml->xpath("BBBB"));
} catch (Error $e) {
    echo $e->getMessage(), "\n";
}
"#);
    assert_exact(&out, r#"SimpleXMLElement is not properly initialized"#);
}

/// Replays the php-src `SimpleXMLElement_xpath_4` case.
#[test]
fn test_php_src_simplexml_simplexmlelement_xpath_4() {
    if skip_without_xml_native("test_php_src_simplexml_simplexmlelement_xpath_4") { return; }
    let out = run_case(r#"<?php

try {
    simplexml_load_string("XXXXXXX^", $x, 0x6000000000000001);
} catch (ValueError $exception) {
    echo $exception->getMessage() . "\n";
}

"#);
    assert_format(&out, r#"Warning: Undefined variable $x in %s on line %d
simplexml_load_string(): Argument #3 ($options) is too large"#);
}

/// Replays the php-src `bug12170` case.
#[test]
fn test_php_src_simplexml_bug12170() {
    if skip_without_xml_native("test_php_src_simplexml_bug12170") { return; }
    let out = run_case(r#"<?php

$xml = <<<XML
<?xml version="1.0" encoding="utf-8"?>
<foo>
  <bar>text node</bar>
  <bar><!-- baz --></bar>
  <bar><!-- foo --></bar>
</foo>
XML;

$sxe = simplexml_load_string($xml);

var_dump(
    $sxe->xpath('//bar')
);

foreach ($sxe->xpath('//comment()') as $comment) {
    var_dump($comment->getName());
    var_dump($comment->asXML());
}

"#);
    assert_exact(&out, r#"array(3) {
  [0]=>
  object(SimpleXMLElement)#2 (1) {
    [0]=>
    string(9) "text node"
  }
  [1]=>
  object(SimpleXMLElement)#3 (1) {
    ["comment"]=>
    object(SimpleXMLElement)#5 (0) {
    }
  }
  [2]=>
  object(SimpleXMLElement)#4 (1) {
    ["comment"]=>
    object(SimpleXMLElement)#5 (0) {
    }
  }
}
string(7) "comment"
string(12) "<!-- baz -->"
string(7) "comment"
string(12) "<!-- foo -->""#);
}

/// Replays the php-src `bug24392` case.
#[test]
fn test_php_src_simplexml_bug24392() {
    if skip_without_xml_native("test_php_src_simplexml_bug24392") { return; }
    let out = run_case(r#"<?php
$s = simplexml_load_file(__DIR__.'/bug24392.xml');
foreach ($s->item as $item) {
    echo $item->title . "\n";
}
"#);
    assert_exact(&out, r#"EU Parliament to Vote on New Patent Rules
Most Powerful Amateur Rocket in Canada
GF FX 5900 Ultra vs. ATi Radeon 9800 Pro
PHP 5 Beta 1
Engaging with the OSS Community
Pure Math, Pure Joy
Windows Tech Writer Looks at Linux
US Cell Phone Users Discover SMS Spam
Verizon Sues Nextel For Espionage
Introduction to Debian"#);
}

/// Replays the php-src `bug26976` case.
#[test]
fn test_php_src_simplexml_bug26976() {
    if skip_without_xml_native("test_php_src_simplexml_bug26976") { return; }
    let out = run_case(r#"<?php

$root = simplexml_load_string(
'<?xml version="1.0"?>
<root>
 <child>a</child>
 <child>b</child>
 <child>c</child>
 <child>d</child>
</root>
');

echo $root->child[0], "\n";
echo $root->child[1], "\n";
echo $root->child[2], "\n";
echo $root->child[3], "\n";

"#);
    assert_exact(&out, r#"a
b
c
d"#);
}

/// Replays the php-src `bug27010` case.
#[test]
fn test_php_src_simplexml_bug27010() {
    if skip_without_xml_native("test_php_src_simplexml_bug27010") { return; }
    let out = run_case(r#"<?php

$xml=<<<EOF
<drinks xmlns:hot="http://www.example.com/hot">
 <hot:drink><hot:name>Coffee</hot:name></hot:drink>
 <hot:drink><hot:name>Tea</hot:name></hot:drink>
 <drink><name>Cola</name></drink>
 <drink><name>Juice</name></drink>
</drinks>
EOF;

$sxe = simplexml_load_string($xml);

foreach ($sxe as $element_name => $element) {
    print "$element_name is $element->name\n";
}

foreach ($sxe->children('http://www.example.com/hot') as $element_name => $element) {
    print "$element_name is $element->name\n";
}

"#);
    assert_exact(&out, r#"drink is Cola
drink is Juice
drink is Coffee
drink is Tea"#);
}

/// Replays the php-src `bug35785` case.
#[test]
fn test_php_src_simplexml_bug35785() {
    if skip_without_xml_native("test_php_src_simplexml_bug35785") { return; }
    let out = run_case(r#"<?php

$xml = simplexml_load_string("<root></root>");
$xml->bla->posts->name = "FooBar";
echo $xml->asXML();
$xml = simplexml_load_string("<root></root>");
var_dump(isset($xml->bla->posts));
$xml->bla->posts[0]->name = "FooBar";
echo $xml->asXML();
$xml = simplexml_load_string("<root></root>");
$xml->bla->posts[]->name = "FooBar";
echo $xml->asXML();
"#);
    assert_exact(&out, r#"<?xml version="1.0"?>
<root><bla><posts><name>FooBar</name></posts></bla></root>
bool(false)
<?xml version="1.0"?>
<root><bla><posts><name>FooBar</name></posts></bla></root>
<?xml version="1.0"?>
<root><bla><posts><name>FooBar</name></posts></bla></root>"#);
}

/// Replays the php-src `bug36611` case.
#[test]
fn test_php_src_simplexml_bug36611() {
    if skip_without_xml_native("test_php_src_simplexml_bug36611") { return; }
    let out = run_case(r#"<?php

$xml_str = <<<EOD
<?xml version="1.0" encoding="ISO-8859-1" ?>
<c_fpobel >
  <pos >
    <pos/>
  </pos>
</c_fpobel>
EOD;

$xml = simplexml_load_string($xml_str);

$val = 1;

var_dump($val);
$xml->pos["act_idx"] = $val;
var_dump($val);

"#);
    assert_exact(&out, r#"int(1)
int(1)"#);
}

/// Replays the php-src `bug37076` case.
#[test]
fn test_php_src_simplexml_bug37076() {
    if skip_without_xml_native("test_php_src_simplexml_bug37076") { return; }
    let out = run_case(r#"<?php
$xml = simplexml_load_string("<root><foo /></root>");
$xml->foo = "foo";
$xml->foo .= "bar";
print $xml->asXML();
"#);
    assert_exact(&out, r#"<?xml version="1.0"?>
<root><foo>foobar</foo></root>"#);
}

/// Replays the php-src `bug37076_1` case.
#[test]
fn test_php_src_simplexml_bug37076_1() {
    if skip_without_xml_native("test_php_src_simplexml_bug37076_1") { return; }
    let out = run_case(r#"<?php

$xml = simplexml_load_string("<root><foo /></root>");

try {
    $xml->{""} .= "bar";
} catch (ValueError $exception) {
    echo $exception->getMessage() . "\n";
}

print $xml->asXML();
"#);
    assert_exact(&out, r#"Cannot create element with an empty name
<?xml version="1.0"?>
<root><foo/></root>"#);
}

/// Replays the php-src `bug37386` case.
#[test]
fn test_php_src_simplexml_bug37386() {
    if skip_without_xml_native("test_php_src_simplexml_bug37386") { return; }
    let out = run_case(r#"<?php

$sx1 = new SimpleXMLElement("<root />");

$sx1->node[0] = 'node1';
$sx1->node[1] = 'node2';

print $sx1->asXML()."\n";
$node = $sx1->node[0];
$node[0] = 'New Value';

print $sx1->asXML();

"#);
    assert_exact(&out, r#"<?xml version="1.0"?>
<root><node>node1</node><node>node2</node></root>

<?xml version="1.0"?>
<root><node>New Value</node><node>node2</node></root>"#);
}

/// Replays the php-src `bug38347` case.
#[test]
fn test_php_src_simplexml_bug38347() {
    if skip_without_xml_native("test_php_src_simplexml_bug38347") { return; }
    let out = run_case(r#"<?php

function iterate($xml)
{
    print_r($xml);
    foreach ($xml->item as $item) {
        echo "This code will crash!";
    }
}

$xmlstr = "<xml><item>Item 1</item><item>Item 2</item></xml>";
$xml = simplexml_load_string($xmlstr);
iterate($xml->unknown);

echo "Done\n";
"#);
    assert_format(&out, r#"SimpleXMLElement Object
(
)

Warning: foreach() argument must be of type array|object, null given in %stest.php on line 6
Done"#);
}

/// Replays the php-src `bug38354` case.
#[test]
fn test_php_src_simplexml_bug38354() {
    if skip_without_xml_native("test_php_src_simplexml_bug38354") { return; }
    let out = run_case(r#"<?php

$xml = simplexml_load_string(
'<code>
    <a href="javascript:alert(\'1\');"><strong>Item Two</strong></a>
</code>'
);

foreach ($xml->xpath("//*") as $element) {
    var_dump($element->asXML());
}

echo "Done\n";
"#);
    assert_exact(&out, r#"string(104) "<?xml version="1.0"?>
<code>
    <a href="javascript:alert('1');"><strong>Item Two</strong></a>
</code>
"
string(62) "<a href="javascript:alert('1');"><strong>Item Two</strong></a>"
string(25) "<strong>Item Two</strong>"
Done"#);
}

/// Replays the php-src `bug38406` case.
#[test]
fn test_php_src_simplexml_bug38406() {
    if skip_without_xml_native("test_php_src_simplexml_bug38406") { return; }
    let out = run_case(r#"<?php

$item = new SimpleXMLElement('<something />');
$item->attribute = 'something';
var_dump($item->attribute);

$item->otherAttribute = $item->attribute;
var_dump($item->otherAttribute);

$a = array();

try {
    $item->$a = new stdclass;
} catch (TypeError $exception) {
    echo $exception->getMessage() . "\n";
}

echo "Done\n";
"#);
    assert_format(&out, r#"object(SimpleXMLElement)#%d (1) {
  [0]=>
  string(9) "something"
}
object(SimpleXMLElement)#%d (1) {
  [0]=>
  string(9) "something"
}

Warning: Array to string conversion in %s on line %d
It's not possible to assign a complex type to properties, stdClass given
Done"#);
}

/// Replays the php-src `bug38424` case.
#[test]
fn test_php_src_simplexml_bug38424() {
    if skip_without_xml_native("test_php_src_simplexml_bug38424") { return; }
    let out = run_case(r#"<?php

$xml = simplexml_load_string('<xml></xml>');

$str = "abc & def" ;

$xml["a1"] = "" ;
$xml["a1"] = htmlspecialchars($str,ENT_NOQUOTES) ;

$xml["a2"] = htmlspecialchars($str,ENT_NOQUOTES) ;

$xml["a3"] = "" ;
$xml["a3"] = $str ;

$xml["a4"] = $str ;

echo $xml->asXML();
"#);
    assert_exact(&out, r#"<?xml version="1.0"?>
<xml a1="abc &amp;amp; def" a2="abc &amp;amp; def" a3="abc &amp; def" a4="abc &amp; def"/>"#);
}

/// Replays the php-src `bug39662` case.
#[test]
fn test_php_src_simplexml_bug39662() {
    if skip_without_xml_native("test_php_src_simplexml_bug39662") { return; }
    let out = run_case(r#"<?php

$xml = '<?xml version="1.0" encoding="utf-8" ?>
<test>

</test>';

$root = simplexml_load_string($xml);
$clone = clone $root;
var_dump($root);
var_dump($clone);
var_dump($clone->asXML());

echo "Done\n";
"#);
    assert_format(&out, r#"object(SimpleXMLElement)#%d (0) {
}
object(SimpleXMLElement)#%d (0) {
}
string(%d) "<?xml version="1.0" encoding="utf-8"?>
<test>

</test>
"
Done"#);
}

/// Replays the php-src `bug39760` case.
#[test]
fn test_php_src_simplexml_bug39760() {
    if skip_without_xml_native("test_php_src_simplexml_bug39760") { return; }
    let out = run_case(r#"<?php

$xml = '<?xml version="1.0" ?>
<test>
    <level1>
        <level2a>text1</level2a>
        <level2b>text2</level2b>
   </level1>
</test>';
$test = simplexml_load_string($xml);

var_dump($test->level1->level2a);

$test2 = clone $test;
var_dump($test2->level1->level2a);

$test3 = clone $test->level1->level2a;
var_dump($test3);

echo "Done\n";
"#);
    assert_format(&out, r#"object(SimpleXMLElement)#%d (1) {
  [0]=>
  string(5) "text1"
}
object(SimpleXMLElement)#%d (1) {
  [0]=>
  string(5) "text1"
}
object(SimpleXMLElement)#%d (1) {
  [0]=>
  string(5) "text1"
}
Done"#);
}

/// Replays the php-src `bug40451` case.
#[test]
fn test_php_src_simplexml_bug40451() {
    if skip_without_xml_native("test_php_src_simplexml_bug40451") { return; }
    let out = run_case(r#"<?php

$string = <<<XML
<?xml version="1.0"?>
    <Host enable="true">
     <Name>host.server.com</Name>
     </Host>
XML;

$xml = simplexml_load_string($string);

$add = $xml->addChild('Host');
$add->Host->addAttribute('enable', 'true');

"#);
    assert_format(&out, r#"Warning: SimpleXMLElement::addAttribute(): Unable to locate parent Element in %s on line %d"#);
}

/// Replays the php-src `bug41175` case.
#[test]
fn test_php_src_simplexml_bug41175() {
    if skip_without_xml_native("test_php_src_simplexml_bug41175") { return; }
    let out = run_case(r#"<?php

$xml = new SimpleXmlElement("<img></img>");
$xml->addAttribute("src", "foo");
$xml->addAttribute("alt", "");
echo $xml->asXML();

"#);
    assert_exact(&out, r#"<?xml version="1.0"?>
<img src="foo" alt=""/>"#);
}

/// Replays the php-src `bug41582` case.
#[test]
fn test_php_src_simplexml_bug41582() {
    if skip_without_xml_native("test_php_src_simplexml_bug41582") { return; }
    let out = run_case(r#"<?php

$xml = new SimpleXMLElement('<?xml version="1.0" standalone="yes"?>
<collection></collection>');

$xml->movie[]->characters->character[0]->name = 'Miss Coder';

echo($xml->asXml());

"#);
    assert_exact(&out, r#"<?xml version="1.0" standalone="yes"?>
<collection><movie><characters><character><name>Miss Coder</name></character></characters></movie></collection>"#);
}

/// Replays the php-src `bug41861` case.
#[test]
fn test_php_src_simplexml_bug41861() {
    if skip_without_xml_native("test_php_src_simplexml_bug41861") { return; }
    let out = run_case(r##"<?php

$xml = simplexml_load_string('<root>
    <first_node_no_ns />
    <ns1:node1 xmlns:ns1="#ns1" />
    <ns2:node2 xmlns:ns2="#ns2" />
    <ns3:node3 xmlns:ns3="#ns3" />
    <last_node_no_ns />
</root>');

$name = $xml->getName();
$namespaces = $xml->getNamespaces(True);
echo "root(recursive): '$name' -- namespaces: ", implode(', ', $namespaces), "\n";
$namespaces = $xml->getNamespaces(False);
echo "root(non-recursive): '$name' -- namespaces: ", implode(', ', $namespaces), "\n";

foreach (array(null, '#ns1', '#ns2', '#ns3') as $ns)
{
    foreach ($xml->children($ns) as $child)
    {
        $name = $child->getName();
        $namespaces = $child->getNamespaces(false);

        echo "children($ns): '$name' -- namespaces: ", implode(', ', $namespaces), "\n";
    }
}
"##);
    assert_exact(&out, r#"root(recursive): 'root' -- namespaces: #ns1, #ns2, #ns3
root(non-recursive): 'root' -- namespaces: 
children(): 'first_node_no_ns' -- namespaces: 
children(): 'last_node_no_ns' -- namespaces: 
children(#ns1): 'node1' -- namespaces: #ns1
children(#ns2): 'node2' -- namespaces: #ns2
children(#ns3): 'node3' -- namespaces: #ns3"#);
}

/// Replays the php-src `bug41867` case.
#[test]
fn test_php_src_simplexml_bug41867() {
    if skip_without_xml_native("test_php_src_simplexml_bug41867") { return; }
    let out = run_case(r#"<?php

$a = simplexml_load_string("<a><b><c/></b></a>");
echo $a->getName()."\n";
echo $a->b->getName()."\n";
echo $a->b->c->getName()."\n";
"#);
    assert_exact(&out, r#"a
b
c"#);
}

/// Replays the php-src `bug41947` case.
#[test]
fn test_php_src_simplexml_bug41947() {
    if skip_without_xml_native("test_php_src_simplexml_bug41947") { return; }
    let out = run_case(r#"<?php
$xml = simplexml_load_string('<?xml version="1.0" encoding="utf-8"?><root xmlns:myns="http://myns" />');
$grandchild = $xml->addChild('child', null, 'http://myns')->addChild('grandchild', 'hello', '');

$gchild = $xml->xpath("//grandchild");
if (count($gchild) > 0) {
    echo $gchild[0]."\n";
}
"#);
    assert_exact(&out, r#"hello"#);
}

/// Replays the php-src `bug42259` case.
#[test]
fn test_php_src_simplexml_bug42259() {
    if skip_without_xml_native("test_php_src_simplexml_bug42259") { return; }
    let out = run_case(r#"<?php
$xml =<<<EOF
<xml>
  <fieldset1>
    <field1/>
    <field2/>
  </fieldset1>
  <fieldset2>
    <options>
      <option1/>
      <option2/>
      <option3/>
    </options>
    <field1/>
    <field2/>
  </fieldset2>
</xml>
EOF;

$sxe = new SimpleXMLIterator($xml);
$rit = new RecursiveIteratorIterator($sxe, RecursiveIteratorIterator::LEAVES_ONLY);
foreach ($rit as $child) {
  $path = '';
  $ancestry = $child->xpath('ancestor-or-self::*');
  foreach ($ancestry as $ancestor) {
    $path .= $ancestor->getName() . '/';
  }
  $path = substr($path, 0, strlen($path) - 1);
  echo count($ancestry) . ' steps: ' . $path . PHP_EOL;
}
"#);
    assert_exact(&out, r#"3 steps: xml/fieldset1/field1
3 steps: xml/fieldset1/field2
4 steps: xml/fieldset2/options/option1
4 steps: xml/fieldset2/options/option2
4 steps: xml/fieldset2/options/option3
3 steps: xml/fieldset2/field1
3 steps: xml/fieldset2/field2"#);
}

/// Replays the php-src `bug42369` case.
#[test]
fn test_php_src_simplexml_bug42369() {
    if skip_without_xml_native("test_php_src_simplexml_bug42369") { return; }
    let out = run_case(r#"<?php
    $xml = '<?xml version="1.0" encoding="utf-8"?>';
    $x = simplexml_load_string($xml . "<q><x>foo</x></q>");

    echo 'explicit conversion' . PHP_EOL;
    for ($i = 0; $i < 100000; $i++) {
        md5(strval($x->x));
    }

    echo 'no conversion' . PHP_EOL;
    for ($i = 0; $i < 100000; $i++) {
        md5($x->x);
    }

"#);
    assert_exact(&out, r#"explicit conversion
no conversion"#);
}

/// Replays the php-src `bug43221` case.
#[test]
fn test_php_src_simplexml_bug43221() {
    if skip_without_xml_native("test_php_src_simplexml_bug43221") { return; }
    let out = run_case(r#"<?php
$xml = simplexml_load_string('<?xml version="1.0" encoding="utf-8"?><root />');
$n = $xml->addChild("node", "value");
$n->addAttribute("a", "b");
$n->addAttribute("c", "d", "http://bar.com");
$n->addAttribute("foo:e", "f", "http://bar.com");
print_r($xml->asXml());
"#);
    assert_format(&out, r#"Warning: SimpleXMLElement::addAttribute(): Attribute requires prefix for namespace in %stest.php on line %d
<?xml version="1.0" encoding="utf-8"?>
<root><node xmlns:foo="http://bar.com" a="b" foo:e="f">value</node></root>"#);
}

/// Replays the php-src `bug44478` case.
#[test]
fn test_php_src_simplexml_bug44478() {
    if skip_without_xml_native("test_php_src_simplexml_bug44478") { return; }
    let out = run_case(r#"<?php
$xml_element = new simpleXMLElement('<root></root>');
$xml_element->node1 = 'a &#38; b';
print $xml_element->node1."\n";
$xml_element->node1 = 'a &#38; b';
print $xml_element->node1."\n";
$xml_element->addChild('node2','a &#38; b');
print $xml_element->node2."\n";
$xml_element->node2 = 'a & b';
print $xml_element->node2."\n";

print $xml_element->asXML();

"#);
    assert_exact(&out, r#"a &#38; b
a &#38; b
a & b
a & b
<?xml version="1.0"?>
<root><node1>a &amp;#38; b</node1><node2>a &amp; b</node2></root>"#);
}

/// Replays the php-src `bug45553` case.
#[test]
fn test_php_src_simplexml_bug45553() {
    if skip_without_xml_native("test_php_src_simplexml_bug45553") { return; }
    let out = run_case(r#"<?php
$xml =<<<XML
<xml xmlns:a="http://a">
    <data a:label="I am A" label="I am Nothing">test1</data>
    <a:data a:label="I am a:A" label="I am a:Nothing">test2</a:data>
</xml>
XML;

$x = simplexml_load_string($xml);
$x->registerXPathNamespace("a", "http://a");

$atts = $x->xpath("/xml/data/@a:label");
echo $atts[0] . "\n";
$atts = $x->xpath("/xml/a:data");
echo $atts[0]->attributes() . "\n";
$atts = $x->xpath("/xml/a:data/@a:label");
echo $atts[0] . "\n";
$atts = $x->xpath("/xml/a:data/@label");
echo $atts[0] . "\n";
$atts = $x->xpath("/xml/data/@label");
echo $atts[0] . "\n";
"#);
    assert_exact(&out, r#"I am A
I am a:Nothing
I am a:A
I am a:Nothing
I am Nothing"#);
}

/// Replays the php-src `bug46003` case.
#[test]
fn test_php_src_simplexml_bug46003() {
    if skip_without_xml_native("test_php_src_simplexml_bug46003") { return; }
    let out = run_case(r#"<?php
$xml =<<<XML
<r>
  <p>Test</p>
  <o d='h'>
    <xx rr='info' />
    <yy rr='data' />
  </o>
</r>
XML;

$x = simplexml_load_string($xml);

var_dump(isset($x->p));
var_dump(isset($x->p->o));
var_dump(isset($x->o->yy));
var_dump(isset($x->o->zz));
var_dump(isset($x->o->text));
var_dump(isset($x->o->xx));
"#);
    assert_exact(&out, r#"bool(true)
bool(false)
bool(true)
bool(false)
bool(false)
bool(true)"#);
}

/// Replays the php-src `bug46047` case.
#[test]
fn test_php_src_simplexml_bug46047() {
    if skip_without_xml_native("test_php_src_simplexml_bug46047") { return; }
    let out = run_case(r#"<?php
$xml = new SimpleXMLElement('<foo><bar><![CDATA[]]></bar><baz/></foo>',
  LIBXML_NOCDATA);
print_r($xml);

$xml = new SimpleXMLElement('<foo><bar></bar><baz/></foo>');
print_r($xml);

$xml = new SimpleXMLElement('<foo><bar/><baz/></foo>');
print_r($xml);
"#);
    assert_exact(&out, r#"SimpleXMLElement Object
(
    [bar] => SimpleXMLElement Object
        (
        )

    [baz] => SimpleXMLElement Object
        (
        )

)
SimpleXMLElement Object
(
    [bar] => SimpleXMLElement Object
        (
        )

    [baz] => SimpleXMLElement Object
        (
        )

)
SimpleXMLElement Object
(
    [bar] => SimpleXMLElement Object
        (
        )

    [baz] => SimpleXMLElement Object
        (
        )

)"#);
}

/// Replays the php-src `bug46048` case.
#[test]
fn test_php_src_simplexml_bug46048() {
    if skip_without_xml_native("test_php_src_simplexml_bug46048") { return; }
    let out = run_case(r#"<?php
$xml = '
<data id="1">
    <key>value</key>
</data>
';
$obj = simplexml_load_string($xml);
print_r(get_object_vars($obj));
"#);
    assert_exact(&out, r#"Array
(
    [@attributes] => Array
        (
            [id] => 1
        )

    [key] => value
)"#);
}

/// Replays the php-src `bug48601` case.
#[test]
fn test_php_src_simplexml_bug48601() {
    if skip_without_xml_native("test_php_src_simplexml_bug48601") { return; }
    let out = run_case(r#"<?php

$sxe = simplexml_load_string('<root><node1>1</node1></root>');

$nodes = $sxe->xpath("/root/node2/@test");

if (! is_array($nodes)) {
    echo "An error occurred\n";
} else {
   echo "Result Count: " . count($nodes) . "\n";
}

"#);
    assert_exact(&out, r#"Result Count: 0"#);
}

/// Replays the php-src `bug51615` case.
#[test]
fn test_php_src_simplexml_bug51615() {
    if skip_without_xml_native("test_php_src_simplexml_bug51615") { return; }
    let out = run_case(r#"<?php

$dom = new DOMDocument;
$dom->loadHTML('<span title=""y">x</span><span title=""z">x</span>', LIBXML_NOERROR);
$html = simplexml_import_dom($dom);

var_dump($html->body->span);

foreach ($html->body->span as $obj) {
    var_dump((string)$obj->title);
}

"#);
    assert_format(&out, r#"object(SimpleXMLElement)#%d (3) {
  ["@attributes"]=>
  array(2) {
    ["title"]=>
    string(0) ""
    [%r("y"{1,2})%r]=>
    string(0) ""
  }
  [0]=>
  string(1) "x"
  [1]=>
  string(1) "x"
}
string(0) ""
string(0) """#);
}

/// Replays the php-src `bug52751` case.
#[test]
fn test_php_src_simplexml_bug52751() {
    if skip_without_xml_native("test_php_src_simplexml_bug52751") { return; }
    let out = run_case(r#"<?php

$xml = <<<XML
<?xml version="1.0" encoding="utf-8"?>
<foo>
  <bar>text node</bar>
  <bar><?baz href="ftw" ?></bar>
  <bar><?foo bar ?></bar>
</foo>
XML;

$sxe = simplexml_load_string($xml);

var_dump(
    $sxe->xpath('//bar')
);

var_dump(
    $sxe->xpath('//processing-instruction(\'baz\')')
);

foreach ($sxe->xpath('//processing-instruction()') as $pi) {
    var_dump($pi->getName());
}

"#);
    assert_exact(&out, r#"array(3) {
  [0]=>
  object(SimpleXMLElement)#2 (1) {
    [0]=>
    string(9) "text node"
  }
  [1]=>
  object(SimpleXMLElement)#3 (1) {
    ["baz"]=>
    object(SimpleXMLElement)#5 (0) {
    }
  }
  [2]=>
  object(SimpleXMLElement)#4 (1) {
    ["foo"]=>
    object(SimpleXMLElement)#5 (0) {
    }
  }
}
array(1) {
  [0]=>
  object(SimpleXMLElement)#4 (0) {
  }
}
string(3) "baz"
string(3) "foo""#);
}

/// Replays the php-src `bug53033` case.
#[test]
fn test_php_src_simplexml_bug53033() {
    if skip_without_xml_native("test_php_src_simplexml_bug53033") { return; }
    let out = run_case(r#"<?php

$x = simplexml_load_string('<x>2.5</x>');
var_dump($x*1);
// type of other operand is irrelevant
var_dump($x*1.0);

// strings behave differently
$y = '2.5';
var_dump($y*1);
var_dump((string)$x*1);

"#);
    assert_exact(&out, r#"float(2.5)
float(2.5)
float(2.5)
float(2.5)"#);
}

/// Replays the php-src `bug54973` case.
#[test]
fn test_php_src_simplexml_bug54973() {
    if skip_without_xml_native("test_php_src_simplexml_bug54973") { return; }
    let out = run_case(r#"<?php
$xml = simplexml_load_string("<xml><number>9223372036854775808</number></xml>");

var_dump($xml->number);

$int = $xml->number / 1024 / 1024 / 1024;
var_dump($int);

$float = (float) $xml->number / 1024 / 1024 / 1024;
var_dump($float);
"#);
    assert_exact(&out, r#"object(SimpleXMLElement)#2 (1) {
  [0]=>
  string(19) "9223372036854775808"
}
float(8589934592)
float(8589934592)"#);
}

/// Replays the php-src `bug55098` case.
#[test]
fn test_php_src_simplexml_bug55098() {
    if skip_without_xml_native("test_php_src_simplexml_bug55098") { return; }
    let out = run_case(r#"<?php
$xmlString = "<root><a><b>1</b><b>2</b><b>3</b></a></root>";
$xml = simplexml_load_string($xmlString);

$nodes = $xml->a->b;

function test($nodes, $name, $callable) {
    echo "--- $name ---\n";
    foreach ($nodes as $nodeData) {
        echo "nodeData: " . $nodeData . "\n";
        $callable($nodes);
    }
}

test($nodes, "asXml", fn ($n) => $n->asXml());
test($nodes, "attributes", fn ($n) => $n->attributes());
test($nodes, "children", fn ($n) => $n->children());
test($nodes, "getNamespaces", fn ($n) => $n->getNamespaces());
test($nodes, "xpath", fn ($n) => $n->xpath("/root/a/b"));
test($nodes, "var_dump", fn ($n) => var_dump($n));
test($nodes, "manipulation combined with querying", function ($n) {
    $n->addAttribute("attr", "value");
    (bool) $n["attr"];
    $n->addChild("child", "value");
    $n->outer[]->inner = "foo";
    (bool) $n->outer;
    (bool) $n;
    isset($n->outer);
    isset($n["attr"]);
    unset($n->outer);
    unset($n["attr"]);
    unset($n->child);
});
"#);
    assert_exact(&out, r#"--- asXml ---
nodeData: 1
nodeData: 2
nodeData: 3
--- attributes ---
nodeData: 1
nodeData: 2
nodeData: 3
--- children ---
nodeData: 1
nodeData: 2
nodeData: 3
--- getNamespaces ---
nodeData: 1
nodeData: 2
nodeData: 3
--- xpath ---
nodeData: 1
nodeData: 2
nodeData: 3
--- var_dump ---
nodeData: 1
object(SimpleXMLElement)#3 (3) {
  [0]=>
  string(1) "1"
  [1]=>
  string(1) "2"
  [2]=>
  string(1) "3"
}
nodeData: 2
object(SimpleXMLElement)#3 (3) {
  [0]=>
  string(1) "1"
  [1]=>
  string(1) "2"
  [2]=>
  string(1) "3"
}
nodeData: 3
object(SimpleXMLElement)#3 (3) {
  [0]=>
  string(1) "1"
  [1]=>
  string(1) "2"
  [2]=>
  string(1) "3"
}
--- manipulation combined with querying ---
nodeData: 1
nodeData: 2
nodeData: 3"#);
}

/// Replays the php-src `bug61335` case.
#[test]
fn test_php_src_simplexml_bug61335() {
    if skip_without_xml_native("test_php_src_simplexml_bug61335") { return; }
    let out = run_case(r#"<?php
$rec1 = simplexml_load_string("<foo><bar>aa</bar>\n</foo>");
$rec2 = simplexml_load_string("<foo><bar>aa</bar></foo>");

if ($rec1->bar[0])      echo "NONEMPTY1\n";
if ($rec1->bar[0] . "") echo "NONEMPTY2\n";
if ($rec2->bar[0])      echo "NONEMPTY3\n";
"#);
    assert_exact(&out, r#"NONEMPTY1
NONEMPTY2
NONEMPTY3"#);
}

/// Replays the php-src `bug62328` case.
#[test]
fn test_php_src_simplexml_bug62328() {
    if skip_without_xml_native("test_php_src_simplexml_bug62328") { return; }
    let out = run_case(r#"<?php
class UberSimpleXML extends SimpleXMLElement {
    public function __toString() {
        return 'stringification';
    }
}

$xml = new UberSimpleXML('<xml/>');

var_dump((string) $xml);
var_dump($xml->__toString());
"#);
    assert_exact(&out, r#"string(15) "stringification"
string(15) "stringification""#);
}

/// Replays the php-src `bug62639` case.
#[test]
fn test_php_src_simplexml_bug62639() {
    if skip_without_xml_native("test_php_src_simplexml_bug62639") { return; }
    let out = run_case(r#"<?php

class A extends SimpleXMLElement
{
}

$xml1 = <<<XML
<?xml version="1.0"?>
<a>
    <b>
        <c>
            <value attr="Some Attr">Some Value</value>
        </c>
    </b>
</a>
XML;

$a1 = new A($xml1);

foreach ($a1->b->c->children() as $key => $value) {
    var_dump($value);
}

$xml2 = <<<XML
<?xml version="1.0"?>
<a>
    <b>
        <c><value attr="Some Attr">Some Value</value></c>
    </b>
</a>
XML;

$a2 = new A($xml2);

foreach ($a2->b->c->children() as $key => $value) {
    var_dump($value);
}"#);
    assert_exact(&out, r#"object(A)#4 (2) {
  ["@attributes"]=>
  array(1) {
    ["attr"]=>
    string(9) "Some Attr"
  }
  [0]=>
  string(10) "Some Value"
}
object(A)#6 (2) {
  ["@attributes"]=>
  array(1) {
    ["attr"]=>
    string(9) "Some Attr"
  }
  [0]=>
  string(10) "Some Value"
}"#);
}

/// Replays the php-src `bug63575` case.
#[test]
fn test_php_src_simplexml_bug63575() {
    if skip_without_xml_native("test_php_src_simplexml_bug63575") { return; }
    let out = run_case(r#"<?php
$xml = '<a><b></b></a>';

$o1 = new SimpleXMlElement($xml);
$o2 = clone $o1;

$r = current($o2->xpath('/a'));
$r->addChild('c', new SimpleXMlElement('<c></c>'));

echo $o1->asXML(), PHP_EOL, $o2->asXML();
"#);
    assert_exact(&out, r#"<?xml version="1.0"?>
<a><b/></a>

<?xml version="1.0"?>
<a><b/><c/></a>"#);
}

/// Replays the php-src `bug66084_0` case.
#[test]
fn test_php_src_simplexml_bug66084_0() {
    if skip_without_xml_native("test_php_src_simplexml_bug66084_0") { return; }
    let out = run_case(r#"<?php
echo var_dump(simplexml_load_string('<a><b/><c><x/></c></a>')), "\n";
echo var_dump(simplexml_load_string('<a><b/><d/><c><x/></c></a>')), "\n";
echo var_dump(simplexml_load_string('<a><b/><c><d/><x/></c></a>')), "\n";
echo var_dump(simplexml_load_string('<a><b/><c><d><x/></d></c></a>')), "\n";
"#);
    assert_exact(&out, r#"object(SimpleXMLElement)#1 (2) {
  ["b"]=>
  object(SimpleXMLElement)#2 (0) {
  }
  ["c"]=>
  object(SimpleXMLElement)#3 (1) {
    ["x"]=>
    object(SimpleXMLElement)#4 (0) {
    }
  }
}

object(SimpleXMLElement)#1 (3) {
  ["b"]=>
  object(SimpleXMLElement)#3 (0) {
  }
  ["d"]=>
  object(SimpleXMLElement)#2 (0) {
  }
  ["c"]=>
  object(SimpleXMLElement)#4 (1) {
    ["x"]=>
    object(SimpleXMLElement)#5 (0) {
    }
  }
}

object(SimpleXMLElement)#1 (2) {
  ["b"]=>
  object(SimpleXMLElement)#4 (0) {
  }
  ["c"]=>
  object(SimpleXMLElement)#2 (2) {
    ["d"]=>
    object(SimpleXMLElement)#3 (0) {
    }
    ["x"]=>
    object(SimpleXMLElement)#5 (0) {
    }
  }
}

object(SimpleXMLElement)#1 (2) {
  ["b"]=>
  object(SimpleXMLElement)#2 (0) {
  }
  ["c"]=>
  object(SimpleXMLElement)#4 (1) {
    ["d"]=>
    object(SimpleXMLElement)#5 (1) {
      ["x"]=>
      object(SimpleXMLElement)#3 (0) {
      }
    }
  }
}"#);
}

/// Replays the php-src `bug66084_1` case.
#[test]
fn test_php_src_simplexml_bug66084_1() {
    if skip_without_xml_native("test_php_src_simplexml_bug66084_1") { return; }
    let out = run_case(r#"<?php
echo json_encode(simplexml_load_string('<a><b/><c><x/></c></a>')->c), "\n";
echo json_encode(simplexml_load_string('<a><b/><c><x/></c></a>')), "\n";
echo json_encode(simplexml_load_string('<a><b/><d/><c><x/></c></a>')), "\n";
echo json_encode(simplexml_load_string('<a><b/><c><d/><x/></c></a>')), "\n";
echo json_encode(simplexml_load_string('<a><b/><c><d><x/></d></c></a>')), "\n";
"#);
    assert_exact(&out, r#"{"x":{}}
{"b":{},"c":{"x":{}}}
{"b":{},"d":{},"c":{"x":{}}}
{"b":{},"c":{"d":{},"x":{}}}
{"b":{},"c":{"d":{"x":{}}}}"#);
}

/// Replays the php-src `bug67116` case.
#[test]
fn test_php_src_simplexml_bug67116() {
    if skip_without_xml_native("test_php_src_simplexml_bug67116") { return; }
    let out = run_case(r#"<?php

$xml = <<<XML
<?xml version="1.0" encoding="UTF-8"?>
<aa>
    <bs>
        <b>b</b>
    </bs>
    <cs><c>b</c></cs>
    <ds><d id="d"></d></ds>
    <es>
        <e id="e"></e>
    </es>
    <fs><f id="f"></f><f id="f"></f></fs>
</aa>
XML;
$sxe = simplexml_load_string($xml);
print_r($sxe);

"#);
    assert_exact(&out, r#"SimpleXMLElement Object
(
    [bs] => SimpleXMLElement Object
        (
            [b] => b
        )

    [cs] => SimpleXMLElement Object
        (
            [c] => b
        )

    [ds] => SimpleXMLElement Object
        (
            [d] => SimpleXMLElement Object
                (
                    [@attributes] => Array
                        (
                            [id] => d
                        )

                )

        )

    [es] => SimpleXMLElement Object
        (
            [e] => SimpleXMLElement Object
                (
                    [@attributes] => Array
                        (
                            [id] => e
                        )

                )

        )

    [fs] => SimpleXMLElement Object
        (
            [f] => Array
                (
                    [0] => SimpleXMLElement Object
                        (
                            [@attributes] => Array
                                (
                                    [id] => f
                                )

                        )

                    [1] => SimpleXMLElement Object
                        (
                            [@attributes] => Array
                                (
                                    [id] => f
                                )

                        )

                )

        )

)"#);
}

/// Replays the php-src `bug67572` case.
#[test]
fn test_php_src_simplexml_bug67572() {
    if skip_without_xml_native("test_php_src_simplexml_bug67572") { return; }
    let out = run_case(r#"<?php
$foo = 'bar';
print "regular string ... ";
var_dump(empty($foo));

$xml = simplexml_load_string("<xml><something>somevalue</something></xml>");
$xml2 = simplexml_load_string("<xml>\n<something>somevalue</something>\n</xml>");

foreach($xml as $key => $value) {
    print "$key = $value ... ";
    var_dump(empty($value));
    var_dump($value == false);
}

foreach($xml2 as $key => $value) {
    print "$key = $value ... ";
    var_dump(empty($value));
    var_dump($value == false);
}
"#);
    assert_exact(&out, r#"regular string ... bool(false)
something = somevalue ... bool(false)
bool(false)
something = somevalue ... bool(false)
bool(false)"#);
}

/// Replays the php-src `bug69169` case.
#[test]
fn test_php_src_simplexml_bug69169() {
    if skip_without_xml_native("test_php_src_simplexml_bug69169") { return; }
    let out = run_case(r#"<?php
$a = '<?xml version="1.0" encoding="UTF-8"?>
<root a="b">
    <row b="y">
        <item s="t" />
    </row>
    <row p="c">
        <item y="n" />
    </row>
</root>';
$b = str_replace(array("\n", "\r", "\t"), "", $a);
$simple_xml = simplexml_load_string($b);
print_r($simple_xml);
"#);
    assert_exact(&out, r#"SimpleXMLElement Object
(
    [@attributes] => Array
        (
            [a] => b
        )

    [row] => Array
        (
            [0] => SimpleXMLElement Object
                (
                    [@attributes] => Array
                        (
                            [b] => y
                        )

                    [item] => SimpleXMLElement Object
                        (
                            [@attributes] => Array
                                (
                                    [s] => t
                                )

                        )

                )

            [1] => SimpleXMLElement Object
                (
                    [@attributes] => Array
                        (
                            [p] => c
                        )

                    [item] => SimpleXMLElement Object
                        (
                            [@attributes] => Array
                                (
                                    [y] => n
                                )

                        )

                )

        )

)"#);
}

/// Replays the php-src `bug69491` case.
#[test]
fn test_php_src_simplexml_bug69491() {
    if skip_without_xml_native("test_php_src_simplexml_bug69491") { return; }
    let out = run_case(r#"<?php
var_dump(simplexml_load_string('<a>
  <b><c/></b>
</a>'));"#);
    assert_exact(&out, r#"object(SimpleXMLElement)#1 (1) {
  ["b"]=>
  object(SimpleXMLElement)#2 (1) {
    ["c"]=>
    object(SimpleXMLElement)#3 (0) {
    }
  }
}"#);
}

/// Replays the php-src `bug72588` case.
#[test]
fn test_php_src_simplexml_bug72588() {
    if skip_without_xml_native("test_php_src_simplexml_bug72588") { return; }
    let out = run_case(r#"<?php

$tpnb = 5;
$dummy = &$tpnb;

$xmlStruct = <<<EOF
<?xml version="1.0" encoding="UTF-8"?>
<templates>
    <object type="obj_1" label="Label for object 1"></object>
    <object type="obj_2" label="Label for object 2"></object>
    <object type="obj_3" label="Label for object 3"></object>
    <object type="obj_4" label="Label for object 4"></object>
    <object type="obj_5" label="Label for object 5"></object>
    <object type="obj_6" label="Label for object 6"></object>
    <object type="obj_7" label="Label for object 7"></object>
    <object type="obj_8" label="Label for object 8"></object>
    <object type="obj_9" label="Label for object 9"></object>
    <object type="obj_10" label="Label for object 10"></object>
</templates>
EOF;
$tplxml = simplexml_load_string($xmlStruct);

var_dump($tplxml->object[$tpnb]);
"#);
    assert_format(&out, r#"object(SimpleXMLElement)#%d (1) {
  ["@attributes"]=>
  array(2) {
    ["type"]=>
    string(5) "obj_6"
    ["label"]=>
    string(18) "Label for object 6"
  }
}"#);
}

/// Replays the php-src `bug72957` case.
#[test]
fn test_php_src_simplexml_bug72957() {
    if skip_without_xml_native("test_php_src_simplexml_bug72957") { return; }
    let out = run_case(r#"<?php

$xml = new SimpleXMLElement('<root><elem>Text</elem></root>');

echo 'elem2 is: ' . ($xml->elem2 ?? 'backup string') . "\n";
echo 'elem2 is: ' . (isset($xml->elem2) ? $xml->elem2 : 'backup string') . "\n";

"#);
    assert_exact(&out, r#"elem2 is: backup string
elem2 is: backup string"#);
}

/// Replays the php-src `bug72971` case.
#[test]
fn test_php_src_simplexml_bug72971() {
    if skip_without_xml_native("test_php_src_simplexml_bug72971") { return; }
    let out = run_case(r#"<?php

$xml = new SimpleXMLElement('<root xmlns:ns="ns"><foo>bar</foo><ns:foo>ns:bar</ns:foo><ns:foo2>ns:bar2</ns:foo2></root>');
var_dump(isset($xml->foo2));
unset($xml->foo);
var_dump($xml->children('ns'));

"#);
    assert_exact(&out, r#"bool(false)
object(SimpleXMLElement)#2 (2) {
  ["foo"]=>
  string(6) "ns:bar"
  ["foo2"]=>
  string(7) "ns:bar2"
}"#);
}

/// Replays the php-src `bug72971_2` case.
#[test]
fn test_php_src_simplexml_bug72971_2() {
    if skip_without_xml_native("test_php_src_simplexml_bug72971_2") { return; }
    let out = run_case(r#"<?php

$xml = new SimpleXMLElement('<root xmlns:ns="ns"><foo>bar</foo><ns:foo>ns:bar</ns:foo></root>');

$xml->foo = 'new-bar';
var_dump($xml->foo);
var_dump($xml->children('ns')->foo);

$xml->children('ns')->foo = 'ns:new-bar';
var_dump($xml->foo);
var_dump($xml->children('ns')->foo);

"#);
    assert_exact(&out, r#"object(SimpleXMLElement)#2 (1) {
  [0]=>
  string(7) "new-bar"
}
object(SimpleXMLElement)#3 (1) {
  [0]=>
  string(6) "ns:bar"
}
object(SimpleXMLElement)#3 (1) {
  [0]=>
  string(7) "new-bar"
}
object(SimpleXMLElement)#2 (1) {
  [0]=>
  string(10) "ns:new-bar"
}"#);
}

/// Replays the php-src `bug74950` case.
#[test]
fn test_php_src_simplexml_bug74950() {
    if skip_without_xml_native("test_php_src_simplexml_bug74950") { return; }
    let out = run_fatal_case(r#"<?php
$xml=new SimpleXMLElement(0,9000000000);var_dump($xml->getDocNamespaces());echo '?>
';"#);
    assert_fatal_format(&out, r#"Fatal error: Uncaught Exception: SimpleXMLElement::__construct(): Argument #2 ($options) is invalid in %stest.php:%d
Stack trace:
#0 %stest.php(%d): SimpleXMLElement->__construct('0', 9000000000)
#1 {main}
  thrown in %stest.php on line %d"#);
}

/// Replays the php-src `bug75245` case.
#[test]
fn test_php_src_simplexml_bug75245() {
    if skip_without_xml_native("test_php_src_simplexml_bug75245") { return; }
    let out = run_case(r#"<?php
var_dump(simplexml_load_string('<test1><test2>    </test2><test3></test3></test1>'));
"#);
    assert_exact(&out, r#"object(SimpleXMLElement)#1 (2) {
  ["test2"]=>
  object(SimpleXMLElement)#2 (0) {
  }
  ["test3"]=>
  object(SimpleXMLElement)#3 (0) {
  }
}"#);
}

/// Replays the php-src `bug76712` case.
#[test]
fn test_php_src_simplexml_bug76712() {
    if skip_without_xml_native("test_php_src_simplexml_bug76712") { return; }
    let out = run_case(r#"<?php
$sxe = new SimpleXMLElement('<foo></foo>');
$sxe->addChild('bar', '');
echo $sxe->asXML();

$sxe = new SimpleXMLElement('<foo></foo>');
$sxe->addChild('bar');
$sxe->bar = '';
echo $sxe->asXML();
"#);
    assert_exact(&out, r#"<?xml version="1.0"?>
<foo><bar/></foo>
<?xml version="1.0"?>
<foo><bar/></foo>"#);
}

/// Replays the php-src `bug79971_1` case.
#[test]
fn test_php_src_simplexml_bug79971_1() {
    if skip_without_xml_native("test_php_src_simplexml_bug79971_1") { return; }
    let out = run_case(r#"<?php
if (PHP_OS_FAMILY === 'Windows') {
    $path = '/' . str_replace('\\', '/', __DIR__);
} else {
    $path = __DIR__;
}
$uri = "file://$path/bug79971_1.xml";
var_dump(simplexml_load_file("$uri%00foo"));

$sxe = simplexml_load_file($uri);
var_dump($sxe->asXML("$uri.out%00foo"));
"#);
    assert_format(&out, r#"Warning: simplexml_load_file(): URI must not contain percent-encoded NUL bytes in %s on line %d

Warning: simplexml_load_file(): I/O warning : failed to load %s
bool(false)

Warning: SimpleXMLElement::asXML(): URI must not contain percent-encoded NUL bytes in %s on line %d
bool(false)"#);
}

/// Replays the php-src `bug81325` case.
#[test]
fn test_php_src_simplexml_bug81325() {
    if skip_without_xml_native("test_php_src_simplexml_bug81325") { return; }
    let out = run_case(r#"<?php
$dom = new DOMDocument;
$dom->loadXML("foo");
$xml = simplexml_import_dom($dom);
echo 'Done
';"#);
    assert_format(&out, r#"Warning: DOMDocument::loadXML(): Start tag expected%s

Warning: simplexml_import_dom(): Invalid Nodetype%s
Done"#);
}

/// Replays the php-src `count_return_type_will_change` case.
#[test]
fn test_php_src_simplexml_count_return_type_will_change() {
    if skip_without_xml_native("test_php_src_simplexml_count_return_type_will_change") { return; }
    let out = run_case(r#"<?php

class CustomClass extends SimpleXMLElement {
    #[\ReturnTypeWillChange]
    public function count(): string {
        return "3";
    }
}

$sxe = simplexml_load_string("<root/>", CustomClass::class);
var_dump(count($sxe));

"#);
    assert_exact(&out, r#"int(3)"#);
}

/// Replays the php-src `current_error` case.
#[test]
fn test_php_src_simplexml_current_error() {
    if skip_without_xml_native("test_php_src_simplexml_current_error") { return; }
    let out = run_case(r#"<?php

$xml =<<<EOF
<?xml version='1.0'?>
<root>
<elem/>
</root>
EOF;

$sxe = simplexml_load_string($xml);

try {
    $sxe->current();
} catch (Error $exception) {
    echo $exception->getMessage() . "\n";
}

for ($sxe->rewind(); $sxe->valid(); $sxe->next()) {
    var_dump($sxe->key(), $sxe->current());
}

try {
    $sxe->current();
} catch (Error $exception) {
    echo $exception->getMessage() . "\n";
}

"#);
    assert_exact(&out, r#"Iterator not initialized or already consumed
string(4) "elem"
object(SimpleXMLElement)#3 (0) {
}
Iterator not initialized or already consumed"#);
}

/// Replays the php-src `feature55218` case.
#[test]
fn test_php_src_simplexml_feature55218() {
    if skip_without_xml_native("test_php_src_simplexml_feature55218") { return; }
    let out = run_case(r#"<?php

$x = new SimpleXMLElement(
'<?xml version="1.0" standalone="yes"?>
<people xmlns:p="http://example.org/p" >
    <person id="1" xmlns:t="http://example.org/t" >
                <t:name>John Doe</t:name>
        </person>
    <person id="2">Susie Q. Public</person>
    <o>
                <p:div>jdslkfjsldk jskdfjsmlkjfkldjkjflskj kljfslkjf sldk</p:div>
        </o>
</people>');

echo "getDocNamespaces\n";
echo "\nBackwards Compatibility:\n";
echo "recursion:\n";

var_dump ( $x->getDocNamespaces(true) ) ;
var_dump( $x->person[0]->getDocNamespaces(true) );
var_dump( $x->person[1]->getDocNamespaces(true) );

echo "\nnon recursive:\n";

var_dump( $x->getDocNamespaces(false) );
var_dump( $x->person[0]->getDocNamespaces(false) );
var_dump( $x->person[1]->getDocNamespaces(false) );

echo "\n\nUsing new 'from_root' bool set to false:\n";
echo "recursion:\n";

var_dump ( $x->getDocNamespaces(true, false) ) ;
var_dump( $x->person[0]->getDocNamespaces(true, false) );
var_dump( $x->person[1]->getDocNamespaces(true, false) );

echo "\nnon recursive:\n";

var_dump( $x->getDocNamespaces(false, false) );
var_dump( $x->person[0]->getDocNamespaces(false, false) );
var_dump( $x->person[1]->getDocNamespaces(false, false) );

"#);
    assert_exact(&out, r#"getDocNamespaces

Backwards Compatibility:
recursion:
array(2) {
  ["p"]=>
  string(20) "http://example.org/p"
  ["t"]=>
  string(20) "http://example.org/t"
}
array(2) {
  ["p"]=>
  string(20) "http://example.org/p"
  ["t"]=>
  string(20) "http://example.org/t"
}
array(2) {
  ["p"]=>
  string(20) "http://example.org/p"
  ["t"]=>
  string(20) "http://example.org/t"
}

non recursive:
array(1) {
  ["p"]=>
  string(20) "http://example.org/p"
}
array(1) {
  ["p"]=>
  string(20) "http://example.org/p"
}
array(1) {
  ["p"]=>
  string(20) "http://example.org/p"
}


Using new 'from_root' bool set to false:
recursion:
array(2) {
  ["p"]=>
  string(20) "http://example.org/p"
  ["t"]=>
  string(20) "http://example.org/t"
}
array(1) {
  ["t"]=>
  string(20) "http://example.org/t"
}
array(0) {
}

non recursive:
array(1) {
  ["p"]=>
  string(20) "http://example.org/p"
}
array(1) {
  ["t"]=>
  string(20) "http://example.org/t"
}
array(0) {
}"#);
}

/// Replays the php-src `foreach_by_reference` case.
#[test]
fn test_php_src_simplexml_foreach_by_reference() {
    if skip_without_xml_native("test_php_src_simplexml_foreach_by_reference") { return; }
    let out = run_fatal_case(r#"<?php

$xml = <<<XML
<people>
  <person>Lucy</person>
  <person>Mikasa</person>
</people>
XML;

$people = simplexml_load_string($xml);

foreach ($people as &$person) {}

"#);
    assert_fatal_format(&out, r#"Fatal error: Uncaught Error: An iterator cannot be used with foreach by reference in %s:%d
Stack trace:
#0 {main}
  thrown in %s on line %d"#);
}

/// Replays the php-src `getDocNamespaces_no_internal_declaration` case.
#[test]
fn test_php_src_simplexml_getdocnamespaces_no_internal_declaration() {
    if skip_without_xml_native("test_php_src_simplexml_getdocnamespaces_no_internal_declaration") { return; }
    let out = run_case(r#"<?php

$xml = <<<XML
<root>
    <child xmlns="urn:a">
        <a/>
        <b xmlns=""/>
        <c xmlns:a="urn:a" xmlns="urn:c"/>
    </child>
    <child2 xmlns:d="urn:d"/>
</root>
XML;

$sxe = simplexml_load_string($xml);
var_dump($sxe->getDocNamespaces(true));

$dom = new DOMDocument;
$dom->loadXML($xml);
$sxe = simplexml_import_dom($dom);
var_dump($sxe->getDocNamespaces(true));

$dom = Dom\XMLDocument::createFromString($xml);
$sxe = simplexml_import_dom($dom);
var_dump($sxe->getDocNamespaces(true));

"#);
    assert_exact(&out, r#"array(3) {
  [""]=>
  string(5) "urn:a"
  ["a"]=>
  string(5) "urn:a"
  ["d"]=>
  string(5) "urn:d"
}
array(3) {
  [""]=>
  string(5) "urn:a"
  ["a"]=>
  string(5) "urn:a"
  ["d"]=>
  string(5) "urn:d"
}
array(3) {
  [""]=>
  string(5) "urn:a"
  ["a"]=>
  string(5) "urn:a"
  ["d"]=>
  string(5) "urn:d"
}"#);
}

/// Replays the php-src `get_prop_address_not_initialized` case.
#[test]
fn test_php_src_simplexml_get_prop_address_not_initialized() {
    if skip_without_xml_native("test_php_src_simplexml_get_prop_address_not_initialized") { return; }
    let out = run_fatal_case(r#"<?php

$rc = new ReflectionClass('SimpleXMLElement');
$sxe = $rc->newInstanceWithoutConstructor();
$sxe->a['b'] = 'b';

"#);
    assert_fatal_format(&out, r#"Fatal error: Uncaught Error: SimpleXMLElement is not properly initialized in %s:%d
Stack trace:
#0 {main}
  thrown in %s on line %d"#);
}

/// Replays the php-src `gh10200` case.
#[test]
fn test_php_src_simplexml_gh10200() {
    if skip_without_xml_native("test_php_src_simplexml_gh10200") { return; }
    let out = run_case(r#"<?php

$xmlData = <<<EOF
<?xml version="1.0" encoding="utf-8"?>
<document>https://github.com/php/php-src/issues/10200 not encountered</document>
EOF;

$xml = simplexml_load_string($xmlData);
$output = get_object_vars($xml);
var_dump($output);

"#);
    assert_exact(&out, r#"array(1) {
  [0]=>
  string(59) "https://github.com/php/php-src/issues/10200 not encountered"
}"#);
}

/// Replays the php-src `gh10983` case.
#[test]
fn test_php_src_simplexml_gh10983() {
    if skip_without_xml_native("test_php_src_simplexml_gh10983") { return; }
    let out = run_case(r#"<?php

$xml = <<<XML
<form name="test"></form>
XML;

$simplexml = simplexml_load_string($xml);

var_dump($simplexml['name']);
$reflector = new ReflectionObject($simplexml['name']);
$rprops = $reflector->getProperties();

"#);
    assert_exact(&out, r#"object(SimpleXMLElement)#2 (1) {
  [0]=>
  string(4) "test"
}"#);
}

/// Replays the php-src `gh12167` case.
#[test]
fn test_php_src_simplexml_gh12167() {
    if skip_without_xml_native("test_php_src_simplexml_gh12167") { return; }
    let out = run_case(r#"<?php

$xml = <<<XML
<?xml version="1.0"?>
<container>
  <?foo pi contents ?>
</container>
XML;

$sxe = simplexml_load_string($xml);

var_dump($sxe->xpath("//processing-instruction()")[0]->getName());
var_dump((string) $sxe->xpath("//processing-instruction()")[0]);

"#);
    assert_exact(&out, r#"string(3) "foo"
string(12) "pi contents ""#);
}

/// Replays the php-src `gh12169` case.
#[test]
fn test_php_src_simplexml_gh12169() {
    if skip_without_xml_native("test_php_src_simplexml_gh12169") { return; }
    let out = run_case(r#"<?php

$xml = <<<XML
<?xml version="1.0"?>
<container>
    <!-- comment contents -->
</container>
XML;

$sxe = simplexml_load_string($xml);

var_dump($sxe->xpath("//comment()")[0]->getName());
var_dump((string) $sxe->xpath("//comment()")[0]);

"#);
    assert_exact(&out, r#"string(7) "comment"
string(18) " comment contents ""#);
}

/// Replays the php-src `gh12192` case.
#[test]
fn test_php_src_simplexml_gh12192() {
    if skip_without_xml_native("test_php_src_simplexml_gh12192") { return; }
    let out = run_case(r#"<?php

$xml = "<root><a>1</a><a>2</a></root>";
$xml = simplexml_load_string($xml);

$a = $xml->a;

foreach ($a as $test) {
    echo "Iteration\n";
    var_dump($a->key());
    var_dump($a->getName());
    var_dump((string) $test);
}

var_dump($a);

"#);
    assert_exact(&out, r#"Iteration
string(1) "a"
string(1) "a"
string(1) "1"
Iteration
string(1) "a"
string(1) "a"
string(1) "2"
object(SimpleXMLElement)#2 (2) {
  [0]=>
  string(1) "1"
  [1]=>
  string(1) "2"
}"#);
}

/// Replays the php-src `gh12208` case.
#[test]
fn test_php_src_simplexml_gh12208() {
    if skip_without_xml_native("test_php_src_simplexml_gh12208") { return; }
    let out = run_case(r#"<?php

$xml = "<root><a>1</a><a>2</a></root>";
$xml = simplexml_load_string($xml);

$a = $xml->a;

foreach ($a as $test) {
    var_dump((string) $a->current());
    var_dump((string) $a);
    var_dump((bool) $a);
}

"#);
    assert_exact(&out, r#"string(1) "1"
string(1) "1"
bool(true)
string(1) "2"
string(1) "1"
bool(true)"#);
}

/// Replays the php-src `gh12223` case.
#[test]
fn test_php_src_simplexml_gh12223() {
    if skip_without_xml_native("test_php_src_simplexml_gh12223") { return; }
    let out = run_case(r#"<?php

$xml = <<<XML
<?xml version="1.0"?>
<!DOCTYPE somedoc [
  <!ENTITY a "something">
  <!ENTITY b "&a;">
  <!ENTITY c "&b;">
]>
<somedoc>&c;</somedoc>
XML;

$sxe = simplexml_load_string($xml);

var_dump($sxe);
print_r($sxe);

"#);
    assert_exact(&out, r#"object(SimpleXMLElement)#1 (1) {
  ["c"]=>
  object(SimpleXMLElement)#2 (1) {
    ["c"]=>
    object(SimpleXMLElement)#3 (1) {
      ["b"]=>
      object(SimpleXMLElement)#4 (1) {
        ["b"]=>
        object(SimpleXMLElement)#5 (1) {
          ["a"]=>
          object(SimpleXMLElement)#6 (1) {
            ["a"]=>
            string(9) "something"
          }
        }
      }
    }
  }
}
SimpleXMLElement Object
(
    [c] => SimpleXMLElement Object
        (
            [c] => SimpleXMLElement Object
                (
                    [b] => SimpleXMLElement Object
                        (
                            [b] => SimpleXMLElement Object
                                (
                                    [a] => SimpleXMLElement Object
                                        (
                                            [a] => something
                                        )

                                )

                        )

                )

        )

)"#);
}

/// Replays the php-src `gh12231` case.
#[test]
fn test_php_src_simplexml_gh12231() {
    if skip_without_xml_native("test_php_src_simplexml_gh12231") { return; }
    let out = run_case(r#"<?php

$xml = "<container><foo/><foo/></container>";
$sxe = simplexml_load_string($xml);

var_dump($sxe->xpath("count(//foo)"));
var_dump($sxe->xpath("string(//foo)"));
var_dump($sxe->xpath("boolean(//foo)"));
var_dump(count($sxe->xpath("//foo")));

"#);
    assert_format(&out, r#"Warning: SimpleXMLElement::xpath(): XPath expression must return a node set, number returned in %s on line %d
bool(false)

Warning: SimpleXMLElement::xpath(): XPath expression must return a node set, string returned in %s on line %d
bool(false)

Warning: SimpleXMLElement::xpath(): XPath expression must return a node set, bool returned in %s on line %d
bool(false)
int(2)"#);
}

/// Replays the php-src `gh12929` case.
#[test]
fn test_php_src_simplexml_gh12929() {
    if skip_without_xml_native("test_php_src_simplexml_gh12929") { return; }
    let out = run_case(r#"<?php
$scheme = "foo1";
stream_wrapper_register($scheme, "SimpleXMLIterator");
try {
    file_get_contents($scheme . "://x");
} catch (Error $e) {
    echo $e->getMessage(), "\n";
    echo $e->getPrevious()->getMessage(), "\n";
}

$scheme = "foo2";
stream_wrapper_register($scheme, "SimpleXMLElement");
try {
    file_get_contents($scheme . "://x");
} catch (Error $e) {
    echo $e->getMessage(), "\n";
    echo $e->getPrevious()->getMessage(), "\n";
}
"#);
    assert_exact(&out, r#"It's not possible to assign a complex type to properties, resource given
SimpleXMLElement is not properly initialized
It's not possible to assign a complex type to properties, resource given
SimpleXMLElement is not properly initialized"#);
}

/// Replays the php-src `gh14638` case.
#[test]
fn test_php_src_simplexml_gh14638() {
    if skip_without_xml_native("test_php_src_simplexml_gh14638") { return; }
    let out = run_case(r#"<?php
$xml = '<?xml version="1.0" encoding="utf-8" ?>
<test>
</test>';
$root = simplexml_load_string($xml);
try {
    $root->__construct("malformed");
} catch (Exception $e) {
    // Intentionally empty
}
echo $root;
"#);
    assert_format(&out, r#"Warning: SimpleXMLElement::__construct(): Entity: line 1: parser error : Start tag expected, '<' not found in %s on line %d

Warning: SimpleXMLElement::__construct(): malformed in %s on line %d

Warning: SimpleXMLElement::__construct(): ^ in %s on line %d"#);
}

/// Replays the php-src `gh15837` case.
#[test]
fn test_php_src_simplexml_gh15837() {
    if skip_without_xml_native("test_php_src_simplexml_gh15837") { return; }
    let out = run_case(r#"<?php
$xml =<<<EOF
<xml>
<fieldset1>
</fieldset1>
<fieldset2>
<options>
</options>
</fieldset2>
</xml>
EOF;
$sxe = new SimpleXMLIterator($xml);
$rit = new RecursiveIteratorIterator($sxe, RecursiveIteratorIterator::LEAVES_ONLY);
foreach ($rit as $child) {
    $ancestry = $child->xpath('ancestor-or-self::*');
    // Exhaust internal iterator
    foreach ($ancestry as $ancestor) {
    }
}
var_dump($rit->valid());
var_dump($rit->key());
"#);
    assert_exact(&out, r#"bool(false)
NULL"#);
}

/// Replays the php-src `gh16317` case.
#[test]
fn test_php_src_simplexml_gh16317() {
    if skip_without_xml_native("test_php_src_simplexml_gh16317") { return; }
    let out = run_case(r#"<?php

class MySXE extends SimpleXMLElement {
    public function __debugInfo(): array {
        echo "invoked\n";
        return ['x' => 1];
    }
}

$sxe = simplexml_load_string('<root><a/></root>', MySXE::class);
var_dump($sxe);

"#);
    assert_exact(&out, r#"invoked
object(MySXE)#1 (1) {
  ["x"]=>
  int(1)
}"#);
}

/// Replays the php-src `gh16808` case.
#[test]
fn test_php_src_simplexml_gh16808() {
    if skip_without_xml_native("test_php_src_simplexml_gh16808") { return; }
    let out = run_case(r#"<?php
$sxe = new SimpleXMLElement("<root />");
$test = new RecursiveIteratorIterator($sxe);
var_dump($test->current());
"#);
    assert_exact(&out, r#"NULL"#);
}

/// Replays the php-src `gh17040` case.
#[test]
fn test_php_src_simplexml_gh17040() {
    if skip_without_xml_native("test_php_src_simplexml_gh17040") { return; }
    let out = run_case(r#"<?php
$dom = new DOMDocument;
$tag = $dom->appendChild($dom->createElement("style"));
$html = simplexml_import_dom($tag);
unset($html[0]);
$tag->append("foo");
echo $dom->saveXML(), "\n";
echo $dom->saveXML($tag), "\n";
var_dump($html);
"#);
    assert_exact(&out, r#"<?xml version="1.0"?>

<style>foo</style>
object(SimpleXMLElement)#3 (1) {
  [0]=>
  string(3) "foo"
}"#);
}

/// Replays the php-src `gh17153` case.
#[test]
    #[ignore = r#"requires the unsupported ext/xsl extension"#]
fn test_php_src_simplexml_gh17153() {
    if skip_without_xml_native("test_php_src_simplexml_gh17153") { return; }
    let out = run_case(r#"<?php
$sxe = simplexml_load_file(__DIR__ . '/../../xsl/tests/53965/collection.xml', SimpleXMLElement::class);
$processor = new XSLTProcessor;
$dom = new DOMDocument;
$dom->load(__DIR__ . '/../../xsl/tests/53965/collection.xsl');
$processor->importStylesheet($dom);
$result = $processor->transformToDoc($sxe, SimpleXMLElement::class);
$result->h = "x";
var_dump($result);
"#);
    assert_exact(&out, r#"object(SimpleXMLElement)#4 (4) {
  ["h1"]=>
  array(2) {
    [0]=>
    string(19) "Fight for your mind"
    [1]=>
    string(17) "Electric Ladyland"
  }
  ["h2"]=>
  array(2) {
    [0]=>
    string(20) "by Ben Harper - 1995"
    [1]=>
    string(22) "by Jimi Hendrix - 1997"
  }
  ["hr"]=>
  array(2) {
    [0]=>
    object(SimpleXMLElement)#5 (0) {
    }
    [1]=>
    object(SimpleXMLElement)#6 (0) {
    }
  }
  ["h"]=>
  string(1) "x"
}"#);
}

/// Replays the php-src `gh17409` case.
#[test]
fn test_php_src_simplexml_gh17409() {
    if skip_without_xml_native("test_php_src_simplexml_gh17409") { return; }
    let out = run_case(r#"<?php
$root = simplexml_load_string('<?xml version="1.0"?>
<root xmlns:reserved="reserved-ns">
<child reserved:attribute="Sample" />
</root>
');
// Need to use $GLOBALS such that simplexml object is destroyed
var_dump(array_merge_recursive($GLOBALS, $GLOBALS)["root"]);
"#);
    assert_exact(&out, r#"array(1) {
  ["child"]=>
  array(0) {
  }
}"#);
}

/// Replays the php-src `gh17736` case.
#[test]
fn test_php_src_simplexml_gh17736() {
    if skip_without_xml_native("test_php_src_simplexml_gh17736") { return; }
    let out = run_case(r#"<?php
$o1 = new SimpleXMLElement('<a/>');
class C {
    public int $a = 1;
}
function test($obj) {
    $ref =& $obj->a;
}
$obj = new C;
test($obj);
test($o1);
echo "Done\n";
"#);
    assert_exact(&out, r#"Done"#);
}

/// Replays the php-src `gh18304` case.
#[test]
fn test_php_src_simplexml_gh18304() {
    if skip_without_xml_native("test_php_src_simplexml_gh18304") { return; }
    let out = run_case(r#"<?php
$sxe = simplexml_load_string('<root><abc/></root>');
$field = 'abc';
$sxe->$field .= 'hello';
var_dump($sxe->$field);
"#);
    assert_format(&out, r#"object(SimpleXMLElement)#%d (1) {
  [0]=>
  string(5) "hello"
}"#);
}

/// Replays the php-src `gh18597` case.
#[test]
fn test_php_src_simplexml_gh18597() {
    if skip_without_xml_native("test_php_src_simplexml_gh18597") { return; }
    let out = run_case(r#"<?php
$sx1 = new SimpleXMLElement("<root />");
$sx1->node[0] = 'node1';
$node = $sx1->node[0];

$node[0] = '��c';

$sx1->asXML(); // Depends on the available system encodings whether this fails or not, point is, it should not crash
echo "Done\n";
"#);
    assert_exact(&out, r#"Done"#);
}

/// Replays the php-src `iterator_interaction_empty_and_var_dump` case.
#[test]
fn test_php_src_simplexml_iterator_interaction_empty_and_var_dump() {
    if skip_without_xml_native("test_php_src_simplexml_iterator_interaction_empty_and_var_dump") { return; }
    let out = run_case(r#"<?php

$xml = <<<XML
<container>
    <first><foo/></first>
</container>
XML;

$sxe = simplexml_load_string($xml);

echo "--- var_dump ---\n";

$first = $sxe->first;
$first->rewind();
var_dump($first->current()->getName());
var_dump($first);
var_dump($first->current()->getName());

echo "--- empty ---\n";

$first = $sxe->first;
$first->rewind();
var_dump($first->current()->getName());
var_dump(empty($first));
var_dump($first->current()->getName());

"#);
    assert_exact(&out, r#"--- var_dump ---
string(5) "first"
object(SimpleXMLElement)#2 (1) {
  [0]=>
  object(SimpleXMLElement)#4 (1) {
    ["foo"]=>
    object(SimpleXMLElement)#5 (0) {
    }
  }
}
string(5) "first"
--- empty ---
string(5) "first"
bool(false)
string(5) "first""#);
}

/// Replays the php-src `key_error` case.
#[test]
fn test_php_src_simplexml_key_error() {
    if skip_without_xml_native("test_php_src_simplexml_key_error") { return; }
    let out = run_case(r#"<?php

$xml =<<<EOF
<?xml version='1.0'?>
<root>
<elem/>
</root>
EOF;

$sxe = simplexml_load_string($xml);

try {
    $sxe->key();
} catch (Error $exception) {
    echo $exception->getMessage() . "\n";
}

for ($sxe->rewind(); $sxe->valid(); $sxe->next()) {
    var_dump($sxe->key(), $sxe->current());
}

try {
    $sxe->key();
} catch (Error $exception) {
    echo $exception->getMessage() . "\n";
}

"#);
    assert_exact(&out, r#"Iterator not initialized or already consumed
string(4) "elem"
object(SimpleXMLElement)#3 (0) {
}
Iterator not initialized or already consumed"#);
}

/// Replays the php-src `libxml_global_state_entity_loader_bypass` case.
#[test]
    #[ignore = r#"requires the test-only zend_test extension"#]
fn test_php_src_simplexml_libxml_global_state_entity_loader_bypass() {
    if skip_without_xml_native("test_php_src_simplexml_libxml_global_state_entity_loader_bypass") { return; }
    let out = run_case(r#"<?php

$xml = "<?xml version='1.0'?><!DOCTYPE root [<!ENTITY % bork SYSTEM \"php://nope\"> %bork;]><nothing/>";

libxml_use_internal_errors(true);
zend_test_override_libxml_global_state();

echo "--- String test ---\n";
simplexml_load_string($xml);
echo "--- Constructor test ---\n";
new SimpleXMLElement($xml);
echo "--- File test ---\n";
file_put_contents("libxml_global_state_entity_loader_bypass.tmp", $xml);
simplexml_load_file("libxml_global_state_entity_loader_bypass.tmp");

echo "Done\n";

"#);
    assert_exact(&out, r#"--- String test ---
--- Constructor test ---
--- File test ---
Done"#);
}

/// Replays the php-src `profile01` case.
#[test]
fn test_php_src_simplexml_profile01() {
    if skip_without_xml_native("test_php_src_simplexml_profile01") { return; }
    let out = run_case(r#"<?php
$root = simplexml_load_string('<?xml version="1.0"?>
<root>
 <child>Hello</child>
</root>
');

echo $root->child;
echo "\n---Done---\n";
"#);
    assert_exact(&out, r#"Hello
---Done---"#);
}

/// Replays the php-src `profile02` case.
#[test]
fn test_php_src_simplexml_profile02() {
    if skip_without_xml_native("test_php_src_simplexml_profile02") { return; }
    let out = run_case(r#"<?php
$root = simplexml_load_string('<?xml version="1.0"?>
<root>
 <child>Hello</child>
 <child>World</child>
</root>
');

foreach ($root->child as $child) {
    echo "$child ";
}
echo "\n---Done---\n";
"#);
    assert_exact(&out, r#"Hello World 
---Done---"#);
}

/// Replays the php-src `profile03` case.
#[test]
fn test_php_src_simplexml_profile03() {
    if skip_without_xml_native("test_php_src_simplexml_profile03") { return; }
    let out = run_case(r#"<?php
$root = simplexml_load_string('<?xml version="1.0"?>
<root>
 <child attribute="Sample" />
</root>
');

echo $root->child['attribute'];
echo "\n---Done---\n";
"#);
    assert_exact(&out, r#"Sample
---Done---"#);
}

/// Replays the php-src `profile04` case.
#[test]
fn test_php_src_simplexml_profile04() {
    if skip_without_xml_native("test_php_src_simplexml_profile04") { return; }
    let out = run_case(r#"<?php
$root = simplexml_load_string('<?xml version="1.0"?>
<root xmlns:reserved="reserved-ns">
 <reserved:child>Hello</reserved:child>
</root>
');

echo $root->children('reserved-ns')->child;
echo "\n---Done---\n";
"#);
    assert_exact(&out, r#"Hello
---Done---"#);
}

/// Replays the php-src `profile05` case.
#[test]
fn test_php_src_simplexml_profile05() {
    if skip_without_xml_native("test_php_src_simplexml_profile05") { return; }
    let out = run_case(r#"<?php
error_reporting(E_ALL & ~E_NOTICE);
$root = simplexml_load_string('<?xml version="1.0"?>
<root xmlns:reserved="reserved-ns">
 <reserved:child>Hello</reserved:child>
</root>
');

echo $root->children('reserved')->child;
echo "\n---Done---\n";
"#);
    assert_exact(&out, r#"---Done---"#);
}

/// Replays the php-src `profile06` case.
#[test]
fn test_php_src_simplexml_profile06() {
    if skip_without_xml_native("test_php_src_simplexml_profile06") { return; }
    let out = run_case(r#"<?php
error_reporting(E_ALL & ~E_NOTICE);
$root = simplexml_load_string('<?xml version="1.0"?>
<root xmlns:reserved="reserved-ns">
 <child reserved:attribute="Sample" />
</root>
');

$attr = $root->child->attributes('reserved-ns');
echo $attr['attribute'];
echo "\n---Done---\n";
"#);
    assert_exact(&out, r#"Sample
---Done---"#);
}

/// Replays the php-src `profile07` case.
#[test]
fn test_php_src_simplexml_profile07() {
    if skip_without_xml_native("test_php_src_simplexml_profile07") { return; }
    let out = run_case(r#"<?php
error_reporting(E_ALL & ~E_NOTICE);
$root = simplexml_load_string('<?xml version="1.0"?>
<root xmlns:reserved="reserved-ns">
 <child reserved:attribute="Sample" />
</root>
');

$rsattr = $root->child->attributes('reserved');
$myattr = $root->child->attributes('reserved-ns');

echo $rsattr['attribute'];
echo $myattr['attribute'];
echo "\n---Done---\n";
"#);
    assert_exact(&out, r#"Sample
---Done---"#);
}

/// Replays the php-src `profile08` case.
#[test]
fn test_php_src_simplexml_profile08() {
    if skip_without_xml_native("test_php_src_simplexml_profile08") { return; }
    let out = run_case(r#"<?php
error_reporting(E_ALL & ~E_NOTICE);
$root = simplexml_load_string('<?xml version="1.0"?>
<root xmlns:reserved="reserved-ns">
 <child reserved:attribute="Sample" />
</root>
');

echo $root->child['attribute'];
echo "\n---Done---\n";
"#);
    assert_exact(&out, r#"---Done---"#);
}

/// Replays the php-src `profile09` case.
#[test]
fn test_php_src_simplexml_profile09() {
    if skip_without_xml_native("test_php_src_simplexml_profile09") { return; }
    let out = run_case(r#"<?php
error_reporting(E_ALL & ~E_NOTICE);
$root = simplexml_load_string('<?xml version="1.0"?>
<root xmlns:reserved="reserved-ns">
 <reserved:child>Hello</reserved:child>
</root>
');

echo $root->child;
echo "\n---Done---\n";
"#);
    assert_exact(&out, r#"---Done---"#);
}

/// Replays the php-src `profile10` case.
#[test]
fn test_php_src_simplexml_profile10() {
    if skip_without_xml_native("test_php_src_simplexml_profile10") { return; }
    let out = run_case(r#"<?php
error_reporting(E_ALL & ~E_NOTICE);
$root = simplexml_load_string('<?xml version="1.0"?>
<root xmlns:reserved="reserved-ns" xmlns:special="special-ns">
 <child reserved:attribute="Sample" special:attribute="Test" />
</root>
');

$rsattr = $root->child->attributes('reserved-ns');
$spattr = $root->child->attributes('special-ns');

echo $rsattr['attribute'];
echo "\n";
echo $spattr['attribute'];
echo "\n---Done---\n";
"#);
    assert_exact(&out, r#"Sample
Test
---Done---"#);
}

/// Replays the php-src `profile11` case.
#[test]
fn test_php_src_simplexml_profile11() {
    if skip_without_xml_native("test_php_src_simplexml_profile11") { return; }
    let out = run_case(r#"<?php
error_reporting(E_ALL & ~E_NOTICE);
$root = simplexml_load_string('<?xml version="1.0"?>
<root xmlns:reserved="reserved-ns" xmlns:special="special-ns">
 <reserved:child>Hello</reserved:child>
 <special:child>World</special:child>
</root>
');

var_dump($root->children('reserved-ns')->child);
var_dump($root->children('special-ns')->child);
var_dump((string)$root->children('reserved-ns')->child);
var_dump((string)$root->children('special-ns')->child);
var_dump($root->child);
"#);
    assert_format(&out, r#"object(SimpleXMLElement)#%d (1) {
  [0]=>
  string(5) "Hello"
}
object(SimpleXMLElement)#%d (1) {
  [0]=>
  string(5) "World"
}
string(5) "Hello"
string(5) "World"
object(SimpleXMLElement)#%d (0) {
}"#);
}

/// Replays the php-src `profile12` case.
#[test]
fn test_php_src_simplexml_profile12() {
    if skip_without_xml_native("test_php_src_simplexml_profile12") { return; }
    let out = run_case(r#"<?php

$xml =<<<EOF
<?xml version="1.0" encoding="utf-8"?>
<soap:Envelope
xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/"
xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance"
xmlns:xsd="http://www.w3.org/2001/XMLSchema"
>
<soap:Body>
<businessList foo="bar">
<businessInfo businessKey="bla"/>
</businessList>
</soap:Body>
</soap:Envelope>
EOF;

$sxe = simplexml_load_string($xml);
$nsl = $sxe->getNamespaces();
var_dump($nsl);

$sxe = simplexml_load_string($xml, NULL, 0, $nsl['soap']);
var_dump($sxe->Body);
var_dump($sxe->Body->children(''));
var_dump($sxe->Body->children('')->businessList);

"#);
    assert_format(&out, r#"array(1) {
  ["soap"]=>
  string(41) "http://schemas.xmlsoap.org/soap/envelope/"
}
object(SimpleXMLElement)#%s (0) {
}
object(SimpleXMLElement)#%s (1) {
  ["businessList"]=>
  object(SimpleXMLElement)#%s (2) {
    ["@attributes"]=>
    array(1) {
      ["foo"]=>
      string(3) "bar"
    }
    ["businessInfo"]=>
    object(SimpleXMLElement)#%s (1) {
      ["@attributes"]=>
      array(1) {
        ["businessKey"]=>
        string(3) "bla"
      }
    }
  }
}
object(SimpleXMLElement)#%s (2) {
  ["@attributes"]=>
  array(1) {
    ["foo"]=>
    string(3) "bar"
  }
  ["businessInfo"]=>
  object(SimpleXMLElement)#%s (1) {
    ["@attributes"]=>
    array(1) {
      ["businessKey"]=>
      string(3) "bla"
    }
  }
}"#);
}

/// Replays the php-src `profile13` case.
#[test]
fn test_php_src_simplexml_profile13() {
    if skip_without_xml_native("test_php_src_simplexml_profile13") { return; }
    let out = run_case(r#"<?php

$xml =<<<EOF
<?xml version="1.0" encoding="utf-8"?>
<soap:Envelope
xmlns:soap="http://schemas.xmlsoap.org/soap/envelope/"
xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance"
xmlns:xsd="http://www.w3.org/2001/XMLSchema"
>
<soap:Body>
<businessList foo="bar">
<businessInfo businessKey="bla"/>
</businessList>
</soap:Body>
</soap:Envelope>
EOF;

$sxe = simplexml_load_string($xml);
var_dump($sxe->children('soap', true));

$sxe = simplexml_load_string($xml, NULL, 0, 'soap', true);
var_dump($sxe->Body);
var_dump($sxe->Body->children(''));
var_dump($sxe->Body->children('')->businessList);

"#);
    assert_format(&out, r#"object(SimpleXMLElement)#%d (1) {
  ["Body"]=>
  object(SimpleXMLElement)#%d (0) {
  }
}
object(SimpleXMLElement)#%d (0) {
}
object(SimpleXMLElement)#%d (1) {
  ["businessList"]=>
  object(SimpleXMLElement)#%d (2) {
    ["@attributes"]=>
    array(1) {
      ["foo"]=>
      string(3) "bar"
    }
    ["businessInfo"]=>
    object(SimpleXMLElement)#%d (1) {
      ["@attributes"]=>
      array(1) {
        ["businessKey"]=>
        string(3) "bla"
      }
    }
  }
}
object(SimpleXMLElement)#%d (2) {
  ["@attributes"]=>
  array(1) {
    ["foo"]=>
    string(3) "bar"
  }
  ["businessInfo"]=>
  object(SimpleXMLElement)#%d (1) {
    ["@attributes"]=>
    array(1) {
      ["businessKey"]=>
      string(3) "bla"
    }
  }
}"#);
}

/// Replays the php-src `simplexml_import_new_dom` case.
#[test]
fn test_php_src_simplexml_simplexml_import_new_dom() {
    if skip_without_xml_native("test_php_src_simplexml_simplexml_import_new_dom") { return; }
    let out = run_case(r#"<?php
$dom = Dom\XMLDocument::createFromFile(__DIR__."/book.xml");
$s = simplexml_import_dom($dom);
$books = $s->book;
foreach ($books as $book) {
    echo "{$book->title} was written by {$book->author}\n";
}

$s->book[0]->title = "test";
echo $dom->saveXML();

"#);
    assert_exact(&out, r#"The Grapes of Wrath was written by John Steinbeck
The Pearl was written by John Steinbeck
<?xml version="1.0" encoding="UTF-8"?>
<books>
 <book>
  <title>test</title>
  <author>John Steinbeck</author>
 </book>
 <book>
  <title>The Pearl</title>
  <author>John Steinbeck</author>
 </book>
</books>"#);
}

/// Replays the php-src `simplexml_import_old_dom` case.
#[test]
fn test_php_src_simplexml_simplexml_import_old_dom() {
    if skip_without_xml_native("test_php_src_simplexml_simplexml_import_old_dom") { return; }
    let out = run_case(r#"<?php
$dom = new domDocument;
$dom->load(__DIR__."/book.xml");
if(!$dom) {
  echo "Error while parsing the document\n";
  exit(0);
}
$s = simplexml_import_dom($dom);
$books = $s->book;
foreach ($books as $book) {
    echo "{$book->title} was written by {$book->author}\n";
}
"#);
    assert_exact(&out, r#"The Grapes of Wrath was written by John Steinbeck
The Pearl was written by John Steinbeck"#);
}

/// Replays the php-src `simplexml_load_file` case.
#[test]
fn test_php_src_simplexml_simplexml_load_file() {
    if skip_without_xml_native("test_php_src_simplexml_simplexml_load_file") { return; }
    let out = run_case(r#"<?php
    $simple = simplexml_load_file(__DIR__."/book.xml");

    var_dump($simple);
    echo "Done";
"#);
    assert_exact(&out, r#"object(SimpleXMLElement)#1 (1) {
  ["book"]=>
  array(2) {
    [0]=>
    object(SimpleXMLElement)#2 (2) {
      ["title"]=>
      string(19) "The Grapes of Wrath"
      ["author"]=>
      string(14) "John Steinbeck"
    }
    [1]=>
    object(SimpleXMLElement)#3 (2) {
      ["title"]=>
      string(9) "The Pearl"
      ["author"]=>
      string(14) "John Steinbeck"
    }
  }
}
Done"#);
}

/// Replays the php-src `simplexml_uninitialized` case.
#[test]
fn test_php_src_simplexml_simplexml_uninitialized() {
    if skip_without_xml_native("test_php_src_simplexml_simplexml_uninitialized") { return; }
    let out = run_case(r#"<?php

class MySXE extends SimpleXMLElement {
    public function __construct() {
        /* yolo */
    }
}

$sxe = new MySXE;
try {
    var_dump($sxe->count());
} catch (Error $e) {
    echo $e->getMessage(), "\n";
}
try {
    var_dump($sxe->xpath(''));
} catch (Error $e) {
    echo $e->getMessage(), "\n";
}
try {
    var_dump($sxe->getDocNamespaces());
} catch (Error $e) {
    echo $e->getMessage(), "\n";
}
try {
    var_dump($sxe->children());
} catch (Error $e) {
    echo $e->getMessage(), "\n";
}
try {
    var_dump($sxe->attributes());
} catch (Error $e) {
    echo $e->getMessage(), "\n";
}
try {
    var_dump($sxe->registerXPathNamespace('', ''));
} catch (Error $e) {
    echo $e->getMessage(), "\n";
}
try {
    var_dump($sxe->foo);
} catch (Error $e) {
    echo $e->getMessage(), "\n";
}

"#);
    assert_exact(&out, r#"SimpleXMLElement is not properly initialized
SimpleXMLElement is not properly initialized
SimpleXMLElement is not properly initialized
SimpleXMLElement is not properly initialized
SimpleXMLElement is not properly initialized
SimpleXMLElement is not properly initialized
SimpleXMLElement is not properly initialized"#);
}

/// Replays the php-src `sxe_001` case.
#[test]
fn test_php_src_simplexml_sxe_001() {
    if skip_without_xml_native("test_php_src_simplexml_sxe_001") { return; }
    let out = run_case(r#"<?php

$xml =<<<EOF
<?xml version='1.0'?>
<!DOCTYPE sxe SYSTEM "notfound.dtd">
<sxe id="elem1">
 <elem1 attr1='first'>
  <!-- comment -->
  <elem2>
   <elem3>
    <elem4>
     <?test processing instruction ?>
    </elem4>
   </elem3>
  </elem2>
 </elem1>
</sxe>
EOF;

var_dump(simplexml_load_string($xml, 'SimpleXMLIterator'));

"#);
    assert_format(&out, r#"object(SimpleXMLIterator)#%d (2) {
  ["@attributes"]=>
  array(1) {
    ["id"]=>
    string(5) "elem1"
  }
  ["elem1"]=>
  object(SimpleXMLIterator)#%d (3) {
    ["@attributes"]=>
    array(1) {
      ["attr1"]=>
      string(5) "first"
    }
    ["comment"]=>
    object(SimpleXMLIterator)#%d (0) {
    }
    ["elem2"]=>
    object(SimpleXMLIterator)#%d (1) {
      ["elem3"]=>
      object(SimpleXMLIterator)#%d (1) {
        ["elem4"]=>
        object(SimpleXMLIterator)#%d (1) {
          ["test"]=>
          object(SimpleXMLIterator)#%d (0) {
          }
        }
      }
    }
  }
}"#);
}

/// Replays the php-src `sxe_002` case.
#[test]
fn test_php_src_simplexml_sxe_002() {
    if skip_without_xml_native("test_php_src_simplexml_sxe_002") { return; }
    let out = run_case(r#"<?php

$xml =<<<EOF
<?xml version='1.0'?>
<!DOCTYPE sxe SYSTEM "notfound.dtd">
<sxe id="elem1">
 Plain text.
 <elem1 attr1='first'>
  Bla bla 1.
  <!-- comment -->
  <elem2>
   Here we have some text data.
   <elem3>
    And here some more.
    <elem4>
     Wow once again.
    </elem4>
   </elem3>
  </elem2>
 </elem1>
 <elem11 attr2='second'>
  Bla bla 2.
  <elem111>
   Foo Bar
  </elem111>
 </elem11>
</sxe>
EOF;

$sxe = simplexml_load_string($xml, 'SimpleXMLIterator');

foreach(new RecursiveIteratorIterator($sxe, 1) as $name => $data) {
    var_dump($name);
    var_dump(get_class($data));
    var_dump(trim($data));
}

echo "===DUMP===\n";

var_dump(get_class($sxe));
var_dump(trim($sxe->elem1));

"#);
    assert_exact(&out, r#"string(5) "elem1"
string(17) "SimpleXMLIterator"
string(10) "Bla bla 1."
string(5) "elem2"
string(17) "SimpleXMLIterator"
string(28) "Here we have some text data."
string(5) "elem3"
string(17) "SimpleXMLIterator"
string(19) "And here some more."
string(5) "elem4"
string(17) "SimpleXMLIterator"
string(15) "Wow once again."
string(6) "elem11"
string(17) "SimpleXMLIterator"
string(10) "Bla bla 2."
string(7) "elem111"
string(17) "SimpleXMLIterator"
string(7) "Foo Bar"
===DUMP===
string(17) "SimpleXMLIterator"
string(10) "Bla bla 1.""#);
}

/// Replays the php-src `sxe_003` case.
#[test]
fn test_php_src_simplexml_sxe_003() {
    if skip_without_xml_native("test_php_src_simplexml_sxe_003") { return; }
    let out = run_case(r#"<?php

$xml =<<<EOF
<?xml version='1.0'?>
<!DOCTYPE sxe SYSTEM "notfound.dtd">
<sxe id="elem1">
 Plain text.
 <elem1 attr1='first'>
  Bla bla 1.
  <!-- comment -->
  <elem2>
   Here we have some text data.
   <elem3>
    And here some more.
    <elem4>
     Wow once again.
    </elem4>
   </elem3>
  </elem2>
 </elem1>
 <elem11 attr2='second'>
  Bla bla 2.
  <elem111>
   Foo Bar
  </elem111>
 </elem11>
</sxe>
EOF;

$sxe = simplexml_load_string($xml, 'SimpleXMLIterator');

foreach($sxe->getChildren() as $name => $data) {
    var_dump($name);
    var_dump(get_class($data));
    var_dump(trim($data));
}

echo "===RESET===\n";

for ($sxe->rewind(); $sxe->valid(); $sxe->next()) {
    var_dump($sxe->hasChildren());
    var_dump(trim($sxe->key()));
    var_dump(trim($sxe->current()));
    foreach($sxe->getChildren() as $name => $data) {
        var_dump($name);
        var_dump(get_class($data));
        var_dump(trim($data));
    }
}

"#);
    assert_format(&out, r#"Warning: foreach() argument must be of type array|object, null given in %stest.php on line %d
===RESET===
bool(true)
string(5) "elem1"
string(10) "Bla bla 1."
string(5) "elem2"
string(17) "SimpleXMLIterator"
string(28) "Here we have some text data."
bool(true)
string(6) "elem11"
string(10) "Bla bla 2."
string(7) "elem111"
string(17) "SimpleXMLIterator"
string(7) "Foo Bar""#);
}

/// Replays the php-src `sxe_004` case.
#[test]
fn test_php_src_simplexml_sxe_004() {
    if skip_without_xml_native("test_php_src_simplexml_sxe_004") { return; }
    let out = run_case(r#"<?php

$xml =<<<EOF
<?xml version='1.0'?>
<!DOCTYPE sxe SYSTEM "notfound.dtd">
<sxe id="elem1">
 Plain text.
 <elem1 attr1='first'>
  Bla bla 1.
  <!-- comment -->
  <elem2>
   Here we have some text data.
   <elem3>
    And here some more.
    <elem4>
     Wow once again.
    </elem4>
   </elem3>
  </elem2>
 </elem1>
 <elem11 attr2='second'>
  Bla bla 2.
  <elem111>
   Foo Bar
  </elem111>
 </elem11>
</sxe>
EOF;

class SXETest extends SimpleXMLIterator
{
    function rewind(): void
    {
        echo __METHOD__ . "\n";
        parent::rewind();
    }
    function valid(): bool
    {
        echo __METHOD__ . "\n";
        return parent::valid();
    }
    function current(): SimpleXMLElement
    {
        echo __METHOD__ . "\n";
        return parent::current();
    }
    function key(): string
    {
        echo __METHOD__ . "\n";
        return parent::key();
    }
    function next(): void
    {
        echo __METHOD__ . "\n";
        parent::next();
    }
    function hasChildren(): bool
    {
        echo __METHOD__ . "\n";
        return parent::hasChildren();
    }
    function getChildren(): ?SimpleXMLIterator
    {
        echo __METHOD__ . "\n";
        return parent::getChildren();
    }
}

$sxe = new SXETest($xml);
$rit = new RecursiveIteratorIterator($sxe, RecursiveIteratorIterator::SELF_FIRST);

foreach($rit as $data) {
    var_dump(get_class($data));
    var_dump(trim($data));
}

"#);
    assert_exact(&out, r#"SXETest::rewind
SXETest::valid
SXETest::hasChildren
SXETest::valid
SXETest::current
string(7) "SXETest"
string(10) "Bla bla 1."
SXETest::getChildren
SXETest::rewind
SXETest::valid
SXETest::hasChildren
SXETest::valid
SXETest::current
string(7) "SXETest"
string(28) "Here we have some text data."
SXETest::getChildren
SXETest::rewind
SXETest::valid
SXETest::hasChildren
SXETest::valid
SXETest::current
string(7) "SXETest"
string(19) "And here some more."
SXETest::getChildren
SXETest::rewind
SXETest::valid
SXETest::hasChildren
SXETest::valid
SXETest::current
string(7) "SXETest"
string(15) "Wow once again."
SXETest::next
SXETest::valid
SXETest::next
SXETest::valid
SXETest::next
SXETest::valid
SXETest::next
SXETest::valid
SXETest::hasChildren
SXETest::valid
SXETest::current
string(7) "SXETest"
string(10) "Bla bla 2."
SXETest::getChildren
SXETest::rewind
SXETest::valid
SXETest::hasChildren
SXETest::valid
SXETest::current
string(7) "SXETest"
string(7) "Foo Bar"
SXETest::next
SXETest::valid
SXETest::next
SXETest::valid
SXETest::valid"#);
}

/// Replays the php-src `sxe_005` case.
#[test]
fn test_php_src_simplexml_sxe_005() {
    if skip_without_xml_native("test_php_src_simplexml_sxe_005") { return; }
    let out = run_case(r#"<?php

$xml =<<<EOF
<?xml version='1.0'?>
<sxe>
 <elem1/>
 <elem2/>
 <elem2/>
</sxe>
EOF;

class SXETest extends SimpleXMLIterator
{
    function count(): int
    {
        echo __METHOD__ . "\n";
        return parent::count();
    }
}

$sxe = new SXETest($xml);

var_dump(count($sxe));
var_dump(count($sxe->elem1));
var_dump(count($sxe->elem2));

"#);
    assert_exact(&out, r#"SXETest::count
int(3)
SXETest::count
int(1)
SXETest::count
int(2)"#);
}

/// Replays the php-src `xml_parsing_LIBXML_NO_XXE` case.
#[test]
fn test_php_src_simplexml_xml_parsing_libxml_no_xxe() {
    if skip_without_xml_native("test_php_src_simplexml_xml_parsing_libxml_no_xxe") { return; }
    let out = run_case(r#"<?php

$xml = <<< XML
<?xml version='1.0' encoding='utf-8'?>
<!DOCTYPE set [
    <!ENTITY foo '<foo>bar</foo>'>
    <!ENTITY xxe SYSTEM "file:///etc/passwd">
]>
<set>&foo;&xxe;</set>
XML;

var_dump(simplexml_load_string($xml, options: LIBXML_NOENT | LIBXML_NO_XXE));

"#);
    assert_exact(&out, r#"object(SimpleXMLElement)#1 (1) {
  ["foo"]=>
  string(3) "bar"
}"#);
}

/// Replays the php-src `xml_parsing_LIBXML_RECOVER` case.
#[test]
fn test_php_src_simplexml_xml_parsing_libxml_recover() {
    if skip_without_xml_native("test_php_src_simplexml_xml_parsing_libxml_recover") { return; }
    let out = run_case(r#"<?php

var_dump(simplexml_load_string('<root><child/>', options: LIBXML_RECOVER));

"#);
    assert_format(&out, r#"Warning: simplexml_load_string(): %s

Warning: simplexml_load_string(): <root><child/> in %s on line %d

Warning: simplexml_load_string():               ^ in %s on line %d
object(SimpleXMLElement)#1 (1) {
  ["child"]=>
  object(SimpleXMLElement)#2 (0) {
  }
}"#);
}
