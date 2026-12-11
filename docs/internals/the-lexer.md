---
title: "The Lexer"
description: "How raw text becomes tokens."
sidebar:
  order: 3
---

**Source:** `crates/elephc-chopper/src/syntax/lexer/` — `mod.rs`, `scan.rs`, `cursor.rs`, `token.rs`, `qualified_names.rs`, `literals.rs` (with the `literals/` submodules `identifiers.rs`, `numbers.rs`, `strings.rs`)

The lexer (also called tokenizer or scanner) is the first phase of compilation. It takes raw source text and breaks it into **tokens** — the smallest meaningful units of the language.

## What is a token?

A token is a categorized piece of text. The lexer doesn't care about structure (that's the [parser's](the-parser.md) job) — it just identifies what each piece of text *is*:

```php
<?php $x = 42 + $y;
```

```
OpenTag         "<?php"
Variable("x")   "$x"
Assign           "="
IntLiteral(42)   "42"
Plus             "+"
Variable("y")   "$y"
Semicolon        ";"
Eof
```

Some tokens carry data (the variable name, the number value). Others are just markers (semicolon, plus sign).

## The Cursor

**File:** `crates/elephc-chopper/src/syntax/lexer/cursor.rs`

The cursor is the lowest-level component. It walks through the source text one character at a time, tracking the current position:

```rust
pub struct Cursor<'a> {
    bytes: &'a [u8],          // the source text as bytes
    pos: usize,               // current byte offset
    line: usize,              // current line number (1-indexed)
    col: usize,               // current column (1-indexed)
    text: Option<&'a str>,    // source as &str, sliced in O(1) by remaining()
    source_id: u32,           // identity of the physical file being scanned (0 = entry file)
}
```

It provides three essential operations:

| Method | What it does |
|---|---|
| `peek()` | Look at the current character without moving |
| `advance()` | Move to the next character, return the one we just passed |
| `remaining()` | Get the rest of the source as a string slice |

The cursor automatically tracks line and column — when it sees a `\n`, it increments `line` and resets `col` to 1. This information is stored in a `Span` and attached to every token, so error messages can say "error at line 5, column 12". A `Span` (`crates/elephc-chopper/src/syntax/span.rs`) carries both the start position (`line`, `col`) and an *exclusive* end position (`end_line`, `end_col`); the scanner fills in the end position from the cursor position after the token is consumed.

`Span` stays 16 bytes, so it has no separate field for the source file. For a token of an included or autoloaded file, `end_col` also carries that file's source identity (`Span::new_in_source`): bit 31 marks the packed form, bits 16 to 29 hold the identity, and bits 0 to 15 hold the end column. A pair that does not fit (an end column past 65535, as on a long minified line, or an identity past 16383) goes to a process-wide table instead: bit 30 is set and the low bits index the exact `(source identity, end column)` pair. A pair always gets the same index and entries are never removed, so equal positions still compare equal and spans stay usable as map keys. A root-file end column is stored bare unless it reaches bit 31, where it is interned with identity 0. Read positions through `Span::end_column()` and `Span::source_id()`, never the raw `end_col` field.

The entry file keeps identity 0. Every other physical file the compile loads takes the next identity from `Span::fresh_source_id()`: each include execution (`resolver::files::parse_file`), each Composer `autoload.files` entry and PSR-4 or SPL-rule class file (`autoload::load_autoloaded_file`), and the includes those class files pull in. Only the root include resolution (`resolver::resolve_collecting_includes_with_defines`) rewinds the counter with `Span::reset_source_ids`; an autoloaded file resolves its own includes through `resolve_collecting_includes_continuing`, which does not. Two files therefore never share an identity within one compile, so a statement at the same line and column of two class files is two distinct keys in span-keyed checker maps (`throw_access_sites`, `builtin_call_types`, `loop_storage_types`, the local binding decisions). Autoloaded files used to be lexed with identity 0, which handed one class's readonly write guard to a plain write at the same position in another class (issue #1445).

Each loader also records the file behind its identity with `Span::register_source_path`. A checker diagnostic carries only a span, and the pipeline tags lowering, export and `--emit-ir` refusals with the entry filename whatever file they come from, so the diagnostic printer (`errors::report`, `errors::report_warning`) asks `Span::source_path()` first and uses a tag only for a span with no registered source. An error inside an included or autoloaded file therefore prints as `error[path:line:col]`. The pipeline registers the entry file as identity 0 before frontend and autoload processing, so its diagnostics also name that file. The registry is per thread, like the identity counter it names.

A literal `eval` fragment parsed at EIR lowering carries its own identity from `Span::fresh_synthetic_source_id()`: a counter separate from the include one that `Span::reset_source_ids` rewinds at the start of every compile, and starting above the packed identity range. A fragment span therefore cannot alias the root file's or an included file's coordinates in span-keyed maps such as `builtin_call_types`.

## The Scanner

**File:** `crates/elephc-chopper/src/syntax/lexer/scan.rs`

The scanner applies the source profile, then reads tokens through the end of the file.
It uses Chopper to recognize whitespace and comments, operator prefixes, identifiers,
digit runs, quoted boundaries, braced interpolation expressions, and heredoc labels.
Cursor positions remain one-based character coordinates. The lexer converts these ranges
to compiler tokens and expands interpolation into concatenation.

`SpannedToken` (defined in `crates/elephc-chopper/src/syntax/lexer/token.rs`) is `(Token, TokenMetadata)` — every token is paired with metadata that carries its `Span` and, for word-like tokens, an optionally retained source spelling (see [Token metadata](#token-metadata) below).

The public lexer entry point used by the rest of the compiler is `tokenize()` in `crates/elephc-chopper/src/syntax/lexer/mod.rs`, which wraps `scan_tokens_in_source()` and returns the final `Vec<SpannedToken>`.

### The scanning algorithm

For each token, the scanner looks at the current character and decides:

1. **`"`** → Start of a double-quoted string. May contain interpolation (`$var`). Delegates to `literals::decode_double_quoted_body()`.

2. **`'`** → Start of a single-quoted string. No interpolation, only `\\` and `\'` escapes.

3. **Digit** → Start of a number. `0x` / `0X` introduces a hexadecimal integer literal; `0o` / `0O` an explicit octal (PHP 8.1+, digits `0`–`7`); `0b` / `0B` a binary (PHP 5.4+, digits `0`–`1`). Otherwise read decimal digits, with `.` followed by a digit promoting to a float, plus `e` / `E` for scientific notation. Integer literals that start with `0` and do not become floats are PHP legacy octal literals, so `0777` and `0_777` both produce decimal `511`, while `078` is rejected. A single `_` between digits acts as a visual separator (PHP 7.4+) and is stripped before parsing — separators may not appear at the start, end, or doubled. After a literal, any trailing alphanumeric character or `_` is rejected (catches `0o78`, `078`, `0xfg`, `0b12`, `1_`, `1__0`).

4. **`$`** → Start of a variable. Read the name (letters, digits, underscores).

5. **Letter or `_`** → Start of an identifier or keyword. Read the full word, then check if it's a keyword (`if`, `while`, `echo`, `function`, etc.) or a plain identifier (function name).

6. **Operator characters** (`+`, `-`, `*`, `/`, `=`, `<`, `>`, `!`, `.`, `%`, `&`, `|`, `^`, `~`, `?`, `@`) → Look ahead to handle multi-character operators (`==`, `===`, `!=`, `!==`, `<=`, `>=`, `<=>`, `<<`, `>>`, `&&`, `||`, `**`, `++`, `--`, `?->`, `??`, `??=`, `|>`, `+=`, `-=`, `*=`, `**=`, `/=`, `.=`, `%=`, `&=`, `|=`, `^=`, `<<=`, `>>=`). Note that `<` may lead to `<=`, `<=>`, `<<`, `<<=`, or `<<<` (heredoc/nowdoc — see [below](#heredoc-and-nowdoc)).

7. **Structural characters** (`(`, `)`, `{`, `}`, `[`, `]`, `;`, `,`, `?`, `:`, `\`) → Single-character tokens. Note that `?` followed by another `?` produces `??`, and `??` followed by `=` produces `??=`. `\` is tokenized separately so the parser can build qualified and fully-qualified namespace names.

### Whitespace and comments

Before each token, the scanner skips:

- **Whitespace**: spaces, tabs, newlines
- **Line comments**: `//` through end of line
- **Hash comments**: `#` through end of line — except `#[`, which opens an attribute group
- **Block comments**: `/*` through `*/`

These are discarded entirely — they don't produce tokens.

## Token types

**File:** `crates/elephc-chopper/src/syntax/lexer/token.rs`

The full set of tokens elephc recognizes:

Complete `Token` enum variants:

```text
OpenTag  InlineHtml  Semicolon  LParen  RParen  LBrace  DollarBrace  RBrace  StringLiteral  IntLiteral
FloatLiteral  Variable  Identifier  Echo  If  IfDef  Else  ElseIf
While  For  Break  Continue  Function  Return  True  False
Null  Do  Foreach  As  Try  Catch  Finally  Throw
Extends  Implements  Interface  Abstract  Final  Inf  Nan  PhpIntMax
PhpIntMin  PhpFloatMax  MPi  ME  MSqrt2  MPi2  MPi4  MLog2e
MLog10e  PhpFloatMin  PhpFloatEpsilon  Print  Switch  Case  Default  Match
Include  IncludeOnce  Require  RequireOnce  Stdin  Stdout  Stderr  Fn
Use  Namespace  Const  Global  Declare  EndDeclare  EndIf  EndWhile  EndFor
EndForeach  EndSwitch  Goto  Static  Self_
Trait  Parent  InsteadOf  InstanceOf  PhpEol  PhpOs  DirectorySeparator  DunderDir
DunderFile  DunderLine  DunderFunction  DunderClass  DunderMethod  DunderNamespace  DunderTrait  Class
Enum  New  Clone  Public  Protected  Private  ReadOnly  This
Extern  Packed  Yield  AttrOpen  Assign  DoubleArrow  Plus  Minus
Star  StarStar  Slash  Percent  Dot  Comma  Backslash  LBracket
RBracket  Question  Colon  PlusAssign  MinusAssign  StarAssign  StarStarAssign  SlashAssign
DotAssign  PercentAssign  AmpAssign  PipeAssign  CaretAssign  LessLessAssign  GreaterGreaterAssign  PlusPlus
MinusMinus  AndAnd  OrOr  And  Or  Xor  Bang  EqualEqual
EqualEqualEqual  NotEqual  LessGreater  NotEqualEqual  Less  Greater  LessEqual  GreaterEqual  Spaceship
Ampersand  Pipe  Caret  Tilde  At  LessLess  GreaterGreater  Arrow
QuestionArrow  DoubleColon  QuestionQuestion  QuestionQuestionAssign  PipeArrow  Ellipsis  Eof
```

### Token metadata

Every token in the stream is a `SpannedToken = (Token, TokenMetadata)`. `TokenMetadata` always carries the token's `Span`; for word-like tokens it can also retain the exact source spelling. Keywords are lexed case-insensitively (`Function`, `WHILE`, and `while` all produce the same token kind), so when a keyword's source casing differs from its canonical lowercase spelling, the scanner stores the original lexeme in the metadata via `TokenMetadata::with_source_spelling()`. `Token::word_spelling()` then reconstructs the exact source word — canonical spellings need no allocation, while overrides preserve source casing. The parser uses this for PHP's semi-reserved names, so a method, constant, property, or named-argument label spelled like a keyword (e.g. a method named `List` or `Match`) keeps its original spelling in the AST.

### Literals

| Token | Example | Carries |
|---|---|---|
| `IntLiteral` | `42`, `0xFF`, `0755`, `0o755`, `0b1010`, `1_000_000` | `i64` value (decimal, hex `0x`/`0X`, legacy octal with leading `0`, explicit octal `0o`/`0O`, binary `0b`/`0B`; `_` allowed between digits) |
| `FloatLiteral` | `3.14`, `.5`, `1e3`, `1_000.5`, `1e1_0` | `f64` value (`_` allowed between digits in mantissa or exponent) |
| `StringLiteral` | `"hello"`, `'world'` | `String` content (escapes resolved) |

### Variables and identifiers

| Token | Example | Carries |
|---|---|---|
| `Variable` | `$x`, `$name`, `$argc` | Name without the `$` |
| `Identifier` | `strlen`, `my_func` | The name |

### Class-related keywords and special names

| Token | Example | Carries |
|---|---|---|
| `This` | `$this` | Self-reference inside a class method |

### Keywords

```
echo  if  else  elseif  while  do  for  foreach  as
break  continue  function  return  include  require
include_once  require_once  true  false  null  print
switch  case  default  match  try  catch  finally  throw  yield  fn  use  namespace  ifdef  extern  const
global  static  declare  enddeclare  endif  endwhile  endfor  endforeach  endswitch  goto
self  class  abstract  final  interface  trait  extends  implements  new  clone
public  protected  private  readonly  parent  insteadof  instanceof  enum  packed
```

Each keyword is a distinct token variant (e.g., `Token::If`, `Token::While`, `Token::Switch`). Multi-word keyword spellings use camel-cased variants such as `Token::IncludeOnce` and `Token::RequireOnce`; `readonly` is `Token::ReadOnly`, while the alternative-syntax terminators map to `Token::EndDeclare`, `Token::EndIf`, `Token::EndWhile`, `Token::EndFor`, `Token::EndForeach`, and `Token::EndSwitch`. `declare` / `enddeclare` drive the `declare(directive=literal)` statement and its alternative `declare(...): ... enddeclare;` block form. Keywords are matched case-insensitively; non-canonical casing is preserved in `TokenMetadata` (see [Token metadata](#token-metadata)).

#### Reserved words inside a qualified name

PHP 8 lexes a whole qualified name (`Default\Theme\Palette`, `\Demo\Namespace\Subject`) as one token, so a reserved word inside it is never a keyword. elephc lexes the segments separately, so after scanning a source (or an interpolated `{$...}` fragment) `lexer::qualified_names::identify_reserved_name_segments()` turns such a word back into `Token::Identifier` with its source spelling: a word glued to a preceding `\`, or a leading word glued to a `\` that is itself glued to a further word. "Glued" is read from the token spans (no whitespace or comment between them). Every parser position then sees an ordinary name, including the keyword checks that run before a statement is dispatched (`switch` case labels, `match` arms, `else`/`endif`, member modifiers, `use function`). Three exceptions keep their tokens: a keyword separated from the `\` by a space (`new \Foo`, `use function \f`), a leading `namespace\` (the relative-name prefix), and the literal and predefined-constant tokens (`\true`, `\PHP_EOL`), which are values the parser reads as the global constant.

### Constants (keyword tokens)

```
INF  NAN  PHP_INT_MAX  PHP_INT_MIN  PHP_FLOAT_MAX  PHP_FLOAT_MIN  PHP_FLOAT_EPSILON
M_PI  M_E  M_SQRT2  M_PI_2  M_PI_4  M_LOG2E  M_LOG10E
PHP_EOL  PHP_OS  DIRECTORY_SEPARATOR
STDIN  STDOUT  STDERR
```

These are recognized as distinct tokens by the lexer, not as identifiers. Their variants include forms such as `Token::Inf`, `Token::Nan`, `Token::PhpIntMax`, `Token::PhpFloatEpsilon`, and `Token::DirectorySeparator`. Unlike keywords, these constant names are matched case-sensitively — `php_int_max` is just an ordinary identifier.

### Magic constants

```
__DIR__  __FILE__  __LINE__  __FUNCTION__
__CLASS__  __METHOD__  __NAMESPACE__  __TRAIT__
```

PHP magic constants are tokenized as `Token::DunderDir`, `Token::DunderFile`, `Token::DunderLine`, `Token::DunderFunction`, `Token::DunderClass`, `Token::DunderMethod`, `Token::DunderNamespace`, and `Token::DunderTrait`. They are matched case-insensitively, so `__dir__`, `__DIR__`, and `__DiR__` all produce the same token.

### Operators

```
+  -  *  **  /  %  .
=  =>  +=  -=  *=  **=  /=  .=  %=  &=  |=  ^=  <<=  >>=  ??=
==  ===  !=  <>  !==  <  >  <=  >=  <=>
&&  ||  and  or  xor  !
instanceof
&  |  ^  ~  @  <<  >>
??  ->  ?->  ::
|>
++  --
...
```

### Structural

```
(  )  {  }  [  ]  ;  ,  ?  :  \
```

### Special

| Token | Meaning |
|---|---|
| `OpenTag` | PHP code entry at `<?php`. Tagged source requires an opening tag; `.lfc` starts in code mode. |
| `InlineHtml` | Text outside PHP code after `?>`, emitted as output by the parser. An empty marker still records the implicit statement terminator when no text follows. |
| `AttrOpen` | `#[` — starts a PHP 8 attribute group; bare `#` is a line comment |
| `DollarBrace` | `${` opens a computed variable name, including after a member access operator |
| `Eof` | End of file — signals the parser to stop |

## String interpolation

Double-quoted strings can contain simple variables, complex `{$expr}`
interpolation, and PHP 8.x's deprecated-but-accepted `${var}` / `${expr}` forms:

```php
"Hello, $name!"
"Hello, {$name}!"
"Hello, ${name}!"
"Three: ${1 + 2}"
```

The lexer doesn't produce a single string token for this. Instead, it emits a sequence that the parser can assemble:

```
StringLiteral("Hello, ")
Dot                        (implicit concatenation)
StringFormat               (internal formatting prefix)
LParen
Variable("name")
RParen
Dot
StringLiteral("!")
```

This is handled by `literals::decode_double_quoted_body()`, which walks
through the string character by character and emits the expression fragments
needed by the parser. The `${...}` spellings are retained for PHP compatibility
even though PHP 8.2 deprecates them. A `$` that is not followed by an
identifier start (a letter, `_`, or a non-ASCII character) stays literal text,
so the `preg_replace()` references in `"$1-$2"` reach the function unchanged.

The internal `StringFormat` prefix becomes `CastType::StringFormat` in the AST.
It preserves interpolation as an explicit formatting context through folding,
source copies and EIR lowering. Ordinary concatenation remains a separate
operation, so the staged string policy can require strings for `.` without
rejecting numeric interpolation. The prefix cannot be written as a PHP keyword.

## Escape sequences

In double-quoted strings, the lexer resolves escape sequences during scanning:

| Escape | Becomes |
|---|---|
| `\n` | Newline (0x0A) |
| `\t` | Tab (0x09) |
| `\r` | Carriage return (0x0D) |
| `\\` | Literal backslash |
| `\"` | Literal double quote |
| `\$` | Literal dollar sign |
| `\e` | Escape (0x1B) |
| `\v` | Vertical tab (0x0B) |
| `\f` | Form feed (0x0C) |
| `\0` to `\777` | The byte with that octal value (one to three octal digits, kept to its low 8 bits); `\0` is the null byte |
| `\xHH` | The byte with that hex value (one or two hex digits); `\x` with no hex digit stays literal |
| `\u{...}` | The UTF-8 encoding of that Unicode code point |

Any other character after a backslash keeps the backslash: `"\q"` is the two characters `\q`.

Single-quoted strings only support `\\` and `\'` — everything else is literal.

## Heredoc and nowdoc

**File:** `crates/elephc-chopper/src/syntax/lexer/literals/strings.rs` — `scan_heredoc()`

Heredoc and nowdoc are multi-line string syntaxes from PHP. The lexer recognizes `<<<` followed by a label:

```php
$s = <<<EOT
Hello, $name!
Multiple lines here.
EOT;
```

The closing label must appear on its own line (optionally indented). The lexer handles three forms:

- **Heredoc** (`<<<LABEL`): processes escape sequences (like double-quoted strings) and produces a `StringLiteral` token
- **Quoted heredoc** (`<<<"LABEL"`): identical behavior to unquoted heredoc
- **Nowdoc** (`<<<'LABEL'`): no escape processing (like single-quoted strings)

The scanner reads everything between the opening label line and the closing label, strips any common leading indentation (matching the closing label's indent), and returns a single `StringLiteral` token. String interpolation within heredoc strings is handled the same way as in double-quoted strings.

Note that `<<<` is distinguished from `<<` (shift left) by checking whether the third character is also `<`.

## Error handling

If the scanner encounters something it can't tokenize — like an unterminated string or an invalid character — it returns a `CompileError` with the exact position (line and column). The error message is formatted by `src/errors/report.rs`.

## How it connects

The lexer's output — `Vec<SpannedToken>`, i.e. `Vec<(Token, TokenMetadata)>` — is the input to the [parser](the-parser.md). Every token carries its position in the source (start and exclusive end), so later phases can point errors back to the exact line and column.

```
Source text → Lexer → [(Token, TokenMetadata), (Token, TokenMetadata), ...] → Parser
```
