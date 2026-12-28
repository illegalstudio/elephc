---
title: "The Parser"
description: "How tokens become an AST with Pratt parsing."
sidebar:
  order: 4
---

**Source:** `crates/elephc-chopper/src/syntax/parser/` — `expr/`, `stmt/`, `control.rs`, `attributes.rs`, `keyword_name.rs`, `ast/`, `mod.rs`

The parser takes the token stream from the [lexer](the-lexer.md) and builds an **Abstract Syntax Tree** (AST) — a tree structure that represents the program's meaning, not just its text.

## What is an AST?

An AST strips away syntactic noise (parentheses, semicolons, braces) and captures the **structure** of the program:

```php
echo 1 + 2 * 3;
```

The tokens are flat: `Echo, Int(1), Plus, Int(2), Star, Int(3), Semicolon`. But the AST is a tree:

```
Echo
 └── BinaryOp(Add)
      ├── IntLiteral(1)
      └── BinaryOp(Mul)
           ├── IntLiteral(2)
           └── IntLiteral(3)
```

The tree encodes that `2 * 3` happens before `+ 1` — **operator precedence** is baked into the structure. The parser is responsible for getting this right.

## The AST types

**File:** `crates/elephc-chopper/src/syntax/parser/ast/`

The AST has two main node types:

### Expressions (`Expr`)

Things that have a value:

| Variant | Example | Notes |
|---|---|---|
| `IntLiteral(i64)` | `42` | |
| `FloatLiteral(f64)` | `3.14` | |
| `StringLiteral(String)` | `"hello"` | Escapes already resolved by lexer |
| `BoolLiteral(bool)` | `true`, `false` | |
| `Null` | `null` | |
| `Variable(String)` | `$x` | Name without `$` |
| `Reference(Expr)` | `[&$x]`, `$arr[0] = &$x` | `&$place` inside an array literal or an array/property reference assignment. The wrapper marks storage aliasing; ordinary expression contexts lower its inner value. |
| `BinaryOp { left, op, right }` | `$a + $b` | See operator table below |
| `InstanceOf { value, target }` | `$obj instanceof User`, `$obj instanceof $className` | Class/interface runtime type check. The target is either a named class/interface target or a dynamic target expression. |
| `Negate(Expr)` | `-$x` | Unary minus |
| `Not(Expr)` | `!$x` | Logical NOT |
| `BitNot(Expr)` | `~$x` | Bitwise NOT (complement) |
| `Throw(Expr)` | `throw new Exception("boom")` | Throw expression node used both in statements and expression positions such as `??` or ternaries |
| `Print(Expr)` | `print $x` | PHP print expression. It writes the operand and returns `1`; statement-form `print $x;` is represented as `ExprStmt(Print(...))`. |
| `NullCoalesce { value, default }` | `$x ?? $y` | Returns `$x` if non-null, otherwise `$y` |
| `Pipe { value, callable }` | `$x |> trim(...)`, `$x |> (fn($v) => $v + 1)` | PHP 8.5 pipe operator. Dedicated node, not a `BinOp`, so later passes can preserve left-hand evaluation before the callable target and emit pipe-specific diagnostics. Arrow functions used as targets must be parenthesized. |
| `Assignment { target, value, result_target, prelude, conditional_value_temp }` | `$x = 1`, `$arr[$i] ??= "fallback"` | Assignment expression. Complex targets can carry prelude statements and synthetic temporaries so side effects are evaluated once while the assignment still returns the assigned value. |
| `PreIncrement(String)` | `++$i` | Returns new value |
| `PostIncrement(String)` | `$i++` | Returns old value |
| `PreDecrement(String)` | `--$i` | |
| `PostDecrement(String)` | `$i--` | |
| `FunctionCall { name, args }` | `strlen($s)`, `Tools\fmt($s)`, `\strlen($s)` | Parsed as a structured name so later phases can resolve namespace aliases and fully-qualified names |
| `Yield { key, value }` | `yield`, `yield $v`, `yield $k => $v` | Yield expression inside a generator body. The parser keeps optional key/value expressions; later checker/codegen emits the enclosing function or closure as a stackful, Fiber-backed `Generator` coroutine. |
| `YieldFrom(Expr)` | `yield from inner()` | Contextual `yield from` delegation. The lexer leaves `from` as an identifier and the parser recognizes it only immediately after `yield`. |
| `ArrayLiteral(Vec<Expr>)` | `[1, 2, 3]`, `[...$arr, 4]` | Indexed array; elements may include `Spread` expressions |
| `ArrayLiteralAssoc(Vec<(Expr, Expr)>)` | `["a" => 1]` | Associative array |
| `ArrayLiteralMixed(Vec<ArrayEntry>)` | `[...$left, "key" => $value]` | Mixed spread and explicit keyed entries, preserved in source order |
| `Match { subject, arms, default }` | `match($x) { 1, 2 => "low", 3 => "high" }` | Match expression (returns a value). `arms` is `Vec<(Vec<Expr>, Expr)>`, so each arm can have multiple comma-separated patterns before `=>`, and `default` is optional (`Option<Box<Expr>>`) |
| `ArrayAccess { array, index }` | `$arr[0]`, `$str[-1]` | Same AST node is used for indexed arrays, associative-array lookups, and string indexing |
| `Ternary { condition, then_expr, else_expr }` | `$a ? $b : $c` | |
| `ShortTernary { value, default }` | `$a ?: $fallback` | PHP short ternary / Elvis form. Codegen evaluates `value` once, returns it if truthy, otherwise returns `default`. |
| `ErrorSuppress(Expr)` | `@file_get_contents("missing.txt")` | PHP error-control prefix expression. Codegen wraps the operand in a runtime warning-suppression scope. |
| `Cast { target, expr }` | `(int)$x` | |
| `Closure { params, variadic, variadic_by_ref, variadic_type, return_type, body, is_arrow, is_static, by_ref_return, captures, capture_refs }` | `function(int $x = 1) use ($y, &$z): string { ... }`, `fn(int $x): int => $x * 2`, or `static function(): int { ... }` | Anonymous function / arrow function. Params is `Vec<(String, Option<TypeExpr>, Option<Expr>, bool)>` - name, declared type, default, is_ref. `variadic` is an optional parameter name, `variadic_by_ref` marks a by-reference variadic (`&...$args`), and `variadic_type` its optional declared element type (`int ...$xs`). `return_type` stores the optional declared closure / arrow return `TypeExpr`. `captures` stores by-value captures and `capture_refs` stores `use (&$var)` captures. Arrow functions are still represented as `Closure`, parse with `is_arrow = true`, and do not carry explicit `use (...)` captures in the AST. `is_static` is set when the closure is prefixed with the `static` keyword (PHP `static function () {}` / `static fn () => ...`); the type checker rejects any reference to `$this` inside a static closure. `by_ref_return` is set when the closure is declared `fn &()` / `function &()`, so it returns a reference (alias) to the returned lvalue rather than a copy. |
| `NamedArg { name, value }` | `foo(name: "Alice")` | Named call argument. The parser preserves source order; later phases validate names against the declared parameter list and normalize known-signature calls for ABI lowering. |
| `ClosureCall { var, args }` | `$fn(1, 2)` | Calling a closure stored in a variable |
| `ExprCall { callee, args }` | `$arr[0](1, 2)` | Calling the result of an expression (e.g., array access returning a callable) |
| `Spread(Expr)` | `...$arr` | Spread/unpack operator — expands an array into individual arguments or elements |
| `IncludeValue { path, once, required }` | `$x = require 'f.php';`, `return include $p;` | Transient node for an `include`/`require` used in expression position. The resolver fully expands it (inlining the included file in the caller's scope and capturing its top-level `return`), so no later phase ever sees it. |
| `ConstRef(Name)` | `MAX_RETRIES`, `Config\PORT`, `\App\Config\PORT` | Reference to a user-defined constant |
| `NewObject { class_name, args }` | `new Point(1, 2)`, `new App\Model\User()` | Object instantiation |
| `NewGeneric { class_type, args }` | `new Box<int>(5)` | Construction of a generic class at explicit type arguments; `class_type` is always a `TypeExpr::GenericClass`. Lives only between parsing and monomorphization, which rewrites it to an ordinary `NewObject` naming the instantiated class. |
| `NewDynamic { name_expr, args }` | `new $cls(1, 2)` | Object instantiation where the class name comes from a runtime string expression. Resolved through the runtime class table at codegen time (`__rt_new_by_name`). |
| `NewScopedObject { receiver, args }` | `new self()`, `new static()`, `new parent()` | Object instantiation against a static receiver. Distinct from `NewObject` (which carries a fixed `Name`) so codegen can honour late static binding for `static`. |
| `NewDynamicObject { class_name, fallback_class, required_parent, args }` | (internal) | Synthetic factory used by compiler-provided methods that construct an object from a runtime class-string while constraining it to a known parent class. Not produced from source syntax. |
| `Clone(Expr)` | `clone $obj` | PHP `clone` prefix expression. Parsed at unary precedence; produces a shallow copy (invoking `__clone` when defined). |
| `PropertyAccess { object, property }` | `$p->x` | Property access via `->` |
| `DynamicPropertyAccess { object, property }` | `$p->{$name}`, `$p->$name` | Dynamic property access where the property name is an expression. Dynamic method calls (`$obj->$m(...)`, `$obj->{$expr}(...)`) are supported by desugaring to `call_user_func([$obj, $m], ...args)`; named arguments are rejected in dynamic calls because the target signature is unknown at compile time. |
| `NullsafePropertyAccess { object, property }` | `$p?->x` | Nullsafe property access via `?->` |
| `NullsafeDynamicPropertyAccess { object, property }` | `$p?->{$name}` | Nullsafe dynamic property access. If the receiver is null, the property expression and the rest of the chain are skipped. |
| `StaticPropertyAccess { receiver, property }` | `Point::$count`, `self::$count`, `parent::$count`, `static::$count` | Class-scoped property access via `::`, where `receiver` is a named class, `Self_`, `Static`, or `Parent` |
| `MethodCall { object, method, args }` | `$p->move(1, 2)` | Instance method call |
| `NullsafeMethodCall { object, method, args }` | `$p?->move(1, 2)` | Nullsafe instance method call; PHP rejects `?->method(...)` closure creation, so elephc reports `Cannot combine nullsafe operator with Closure creation` for that form |
| `NullsafeDynamicMethodCall { object, method, args }` | `$p?->$m(1, 2)`, `$p?->{$expr}(1, 2)` | Nullsafe dynamic method call where the method name is a runtime expression. If the receiver is null, the method-name expression, arguments, and the rest of the chain are skipped. Dedicated node (unlike the non-nullsafe form, which desugars to `call_user_func`) so the null short-circuit is preserved. |
| `StaticMethodCall { receiver, method, args }` | `Point::origin()`, `self::boot()`, `parent::boot()`, `static::boot()` | Static-style call via `::`, where `receiver` is a named class, `Self_`, `Static`, or `Parent` |
| `FirstClassCallable(CallableTarget)` | `strlen(...)`, `Tools\fmt(...)`, `Math::twice(...)` | PHP-style first-class callable syntax; the target is preserved structurally instead of being parsed as a call |
| `This` | `$this` | Reference to the current object inside a method |
| `PtrCast { target_type, expr }` | `ptr_cast<Point>($p)` | Pointer-tag cast parsed specially after `ptr_cast<T>` |
| `BufferNew { element_type, len }` | `buffer_new<int>(256)` | Compiler extension for contiguous hot-path buffers |
| `MagicConstant(MagicConstant)` | `__DIR__`, `__CLASS__` | Parsed from case-insensitive magic-constant tokens. `__LINE__` is lowered immediately to `IntLiteral`; the remaining magic constants are lowered by `src/magic_constants.rs` before type checking. |
| `ClassConstant { receiver }` | `MyClass::class`, `\App\C::class`, `self::class`, `parent::class`, `static::class` | The PHP `::class` reflection literal. Codegen lowers it to a string literal carrying the fully-qualified class name. `static::class` follows late static binding. |
| `ObjectClassName { object }` | `$object::class`, `make_object()::class` | Runtime `::class` lookup for an object-valued expression. The object expression remains structural so later passes evaluate it once and read its concrete runtime class. |
| `ScopedConstantAccess { receiver, name }` | `MyClass::LIMIT`, `self::DEFAULT_SIZE` | User-declared class constant access through `::`; later phases resolve the receiver and constant metadata. |
| `Runtime(RuntimeExpr)` | (runtime fragments) | Source-level syntax retained for interpretation before compiler-specific desugaring (`ast/runtime.rs`): unary plus, computed object-member calls, static members with a computed class or member, explicit generic calls, and statement-position writes. Built by the shared parser in runtime fragment mode and consumed by Magician's AST lowering. |

### Statements (`Stmt`)

The parser also emits synthetic statement groups. Their structure can carry
checker specializations, such as nested appends into an empty array, and
source-map boundaries. File and namespace statement lists expose groups that
contain declarations before function discovery. Name resolution reuses the same
rule for transformed programs. Both stages preserve ordinary lowered groups. Flattening
every synthetic group can change types, autovivification and source maps.


Things that do something:

Each `Stmt` also carries a source `span` and an `attributes` list. The list is populated only for declaration statements that can legally be decorated with PHP attributes; attributes before non-declaration statements are rejected during parsing.

| Variant | Example |
|---|---|
| `Echo(Expr)` | `echo $x;`; multi-argument `echo $a, $b;` lowers to a `Synthetic` sequence of `Echo` statements |
| `Assign { name, value }` | `$x = 42;` |
| `RefAssign { target, source }` | `$y =& $x;`, `$y =& $obj->prop;`, `$y =& $arr[$k];` — reference aliasing where `target` is a plain variable name and `source` is the aliased lvalue: a plain variable, a property access, an array element, or a call to a by-reference-returning callee |
| `If { condition, then_body, elseif_clauses, else_body }` | `if (...) { } elseif (...) { } else { }` |
| `While { condition, body }` | `while (...) { }` |
| `DoWhile { body, condition }` | `do { } while (...);` |
| `For { init, condition, update, body }` | `for (...; ...; ...) { }` — `init`, `condition`, and `update` are all optional, so `for (;;) { }` is valid. A condition list has no node of its own: `for (…; a, b; …) { body }` parses as `for (…; ; …) { a; if (!b) break; body }` |
| `Foreach { array, key_var, value_var, value_by_ref, body }` | `foreach ($arr as $v) { }`, `foreach ($arr as $k => $v) { }`, or `foreach ($arr as &$v) { }` |
| `Switch { subject, cases, default }` | `switch ($x) { case 1: ...; default: ... }`. `default` is kept apart from the cases and its source position is recovered later from the span of its first statement, so an empty `default:` written before another case (`default: case 2: ...`) receives one empty `Synthetic(vec![])` carrying the label's span; an empty `default:` written last stays empty |
| `ArrayAssign { array, index, value }` | `$arr[0] = 5;` |
| `NestedArrayAssign { target, value }` | `$arr[0][1] = 5;`, `$obj->items[0] = 5;` |
| `ArrayPush { array, value }` | `$arr[] = 5;` |
| `TypedAssign { type_expr, name, value }` | `int $x = 42;`, `buffer<int> $xs = buffer_new<int>(8);` |
| `FunctionDecl { name, type_params, params, param_attributes, variadic, variadic_by_ref, variadic_type, return_type, by_ref_return, body }` | `function foo(int $a, &$b, string $c = "x"): string { }`, `function &ref(): int { ... }` , params is `Vec<(String, Option<TypeExpr>, Option<Expr>, bool)>` where the tuple stores name, declared type, default value, and `is_ref` (pass by reference). `param_attributes` stores the PHP 8 attribute groups attached to each parameter (aligned with `params`, plus the variadic when present). `variadic` is `Option<String>` for variadic parameters (`...$args`), `variadic_by_ref` is `true` for a by-reference variadic (`&...$args`), `variadic_type` is the optional declared element type on that variadic (`int ...$xs`), `return_type` is an optional declared `TypeExpr`, and `by_ref_return` is `true` when declared `function &f()` so calls return a reference (alias) to the returned lvalue rather than a copy |
| `FunctionVariantGroup { name, variants }` | Internal resolver metadata for include-loaded hidden function implementations behind one public name |
| `FunctionVariantMark { name, variant }` | Internal include-body marker that activates the hidden function variant loaded at that runtime include point |
| `Return(Option<Expr>)` | `return $x;` or `return;` |
| `Break(usize)` | `break;`, `break 2;` |
| `Continue(usize)` | `continue;`, `continue 2;` |
| `Goto(String)` | `goto name;`. Exists only until `goto` lowering, which runs on each file right after conditional compilation and rewrites every jump into loops and `continue N` |
| `GotoLabel(String)` | `name:` at statement position. Validated and removed by `goto` lowering; later passes treat one as a statement that does nothing |
| `Include { path, once, required }` | `include 'file.php';` |
| `IncludeOnceMark { label }` | Internal resolver lowering for regular `include` / `require`, marking the resolved file as loaded for later `*_once` guards |
| `IncludeOnceGuard { label, body }` | Internal resolver lowering for `include_once` / `require_once`; codegen checks a per-file flag before emitting the guarded body |
| `Throw(Expr)` | `throw new Exception("boom");` |
| `Synthetic(Vec<Stmt>)` | Internal lowering only; a source construct that has already been expanded into one or more ordinary statements before final codegen |
| `Try { try_body, catches, finally_body }` | `try { ... } catch (Exception $e) { ... } finally { ... }` |
| `ConstDecl { name, value }` | `const MAX = 100;`, `const MIN = 1, MAX = MIN + 9;` (a declarator list yields one `ConstDecl` per name, spliced into the enclosing file or namespace statement list) |
| `IfDef { symbol, then_body, else_body }` | `ifdef DEBUG { ... } else { ... }` |
| `NamespaceDecl { name: Option<Name> }` | `namespace App\Core;`, `namespace;` |
| `NamespaceBlock { name: Option<Name>, body }` | `namespace App\Core { ... }`, `namespace { ... }` |
| `UseDecl { imports }` | `use App\Lib\Tool;`, `use function App\fn as helper;`, `use Vendor\Pkg\{Thing, Other as Alias};` — `use const` imports also accept predefined-constant names the lexer eagerly tokenizes (e.g. `use const PHP_INT_MAX;`), which never reach the parser as identifiers |
| `ListUnpack { vars, value }` | `[$a, $b] = [1, 2];` for simple local positional destructuring; skipped, keyed, nested, and non-local destructuring patterns lower to `Synthetic` assignment statements |
| `Global { vars }` | `global $x, $y;` — declares variables as referencing global storage |
| `StaticVar { name, init }` | `static $count = 0;` — declares a variable that persists across function calls. `static $count;` without an initializer is also accepted and desugars to `init = null`, matching PHP |
| `ClassDecl { name, generics, extends, implements, is_abstract, is_final, is_readonly_class, trait_uses, properties, constants, methods }` | `final readonly class Point extends Shape implements Named { use NamedTrait; ... }` |
| `EnumDecl { name, generics, backing_type, cases, implements, trait_uses, methods, constants }` | `enum Status: int { case Ok = 1; case Err = 2; }` , `trait_uses` holds `use Trait;` clauses inside the enum body, flattened into enum method metadata by the checker |
| `PackedClassDecl { name, fields }` | `packed class Vec2 { public float $x; public float $y; }` |
| `InterfaceDecl { name, generics, extends, properties, methods, constants }` | `interface Named extends Stringable { public string $name { get; } public function name(): string; }` |
| `TraitDecl { name, generics, trait_uses, properties, constants, methods }` | `trait Named { public const KIND = "name"; ... }` — `generics` holds the type parameters of `trait Holder<T>`, `None` for an ordinary trait |
| `PropertyAssign { object, property, value }` | `$p->x = 10;` |
| `StaticPropertyAssign { receiver, property, value }` | `Counter::$count = 10;`, `self::$count = 10;` |
| `StaticPropertyArrayPush { receiver, property, value }` | `Counter::$items[] = 10;`, `self::$items[] = 10;` |
| `StaticPropertyArrayAssign { receiver, property, index, value }` | `Counter::$items[0] = 10;`, `self::$items[0] = 10;` |
| `PropertyArrayPush { object, property, value }` | `$p->items[] = 10;` |
| `PropertyArrayAssign { object, property, index, value }` | `$p->items[0] = 10;` |
| `ExternFunctionDecl { name, params, return_type, library }` | `extern function foo(int $x): int;` or entries inside `extern "lib" { ... }` — `params` is `Vec<ExternParam>`, where each `ExternParam` stores `{ name, c_type }`, and `return_type` is a `CType` |
| `ExternClassDecl { name, fields }` | `extern class Point { public int $x; }` |
| `ExternGlobalDecl { name, c_type }` | `extern global ptr $environ;` — the declared type is a C-facing `CType`, not a `PhpType` |
| `ExprStmt(Expr)` | `my_func();` (expression used as statement) |

Constructor property promotion is normalized during class-body parsing. A parameter such as `public int $id` in `__construct` becomes a `ClassProperty` plus a synthetic leading `PropertyAssign` statement equivalent to `$this->id = $id;`. Parameter defaults stay on the constructor signature rather than `ClassProperty.default`, matching PHP's distinction between promoted parameter defaults and property defaults. By-reference promoted parameters preserve a `by_ref` flag on the generated property so codegen can bind the property slot to the referenced argument or to a heap reference cell when a default value is used. Later passes otherwise see ordinary properties and ordinary constructor assignments.

There is no `Declare` statement kind. `declare(directive=literal, ...)` is parsed by `crates/elephc-chopper/src/syntax/parser/stmt/declare.rs` and lowered directly to `Synthetic`: the statement form `declare(strict_types=1);` becomes an empty `Synthetic(vec![])`, while the block form `declare(ticks=1) { ... }` (single statement, braced block, or alternative `: ... enddeclare;` syntax) becomes a `Synthetic` wrapping the body statements so they execute in the enclosing scope. Directive values must be literals; the parser enforces PHP's rules that `strict_types` takes only `0` or `1`, must be the very first statement in the script, and cannot use block mode. `encoding` is compile-time syntax only. `ticks` sets the value `crates/elephc-chopper/src/syntax/parser/ticks.rs` tracks for the file: after each statement, `parse_stmt` asks that module to wrap the statement as `Synthetic([stmt, \__elephc_tick(N);])` when php-src would emit a `TICKS` opcode after it (per item for `echo`/`global`/`static`/`unset` lists), and the internal `__elephc_tick` builtin lowers to a Core operation that counts statements and runs the tick functions. `strict_types` is applied: once the directive passes those checks, the parser records it on its per-file source profile (`crate::source::declare_strict_types`), which stamps `Stmt::strict_types` on every statement parsed afterwards. Because PHP requires the directive to be the file's first statement, "afterwards" is exactly "the rest of this file", and the flag survives include/autoload merging so the type checker can pick strict or coercive parameter binding per call site (`src/types/param_binding.rs`).

### Statement dispatch

At statement level, parsing is split between `parser/mod.rs` and the `stmt/` submodules:

- `parse()` in `mod.rs` special-cases `extern` so one `extern "lib" { ... }` block can expand into multiple AST statements.
- Everything else flows through `stmt::parse_stmt()`, which selects the parser entry point from the current token.

| Current token | Parse as |
|---|---|
| `Class` / `Abstract Class` / `Final Class` / `Readonly Class` / combined class modifiers | Class declaration |
| `Enum` followed by a name | Enum declaration (`enum` is a soft keyword: without a following name it falls through to the expression-statement arm) |
| `Packed` | Packed-class declaration |
| `Interface` | Interface declaration |
| `Trait` | Trait declaration |
| `Function` | Function declaration |
| `Namespace` | Namespace declaration, or an expression statement when `\` follows (a relative name such as `namespace\helper();`) |
| `Use` | Namespace import declaration |
| `Declare` | `declare(...)` directive; lowers to `Synthetic` (see above) |
| `Return` | Return statement |
| `Throw` | Throw statement |
| `Echo` | Echo statement |
| `Print` | Generic expression statement containing `Print(...)` |
| `Yield` | Generic expression statement containing a `Yield` / `YieldFrom` expression |
| `@` | Error-suppressed expression statement |
| `++` / `--` | Increment/decrement expression statement |
| `If` / `While` / `Do` / `For` / `Foreach` / `Switch` / `Try` | Control-flow statement |
| `Const` / `Global` / `Static` | Declaration-like statement |
| `[` | List destructuring (`[$a, $b] = expr;`) |
| `Variable` / `This` / `Identifier` / `Backslash` / `Self_` / `Parent` / `Static::...` / `Question` / `New` / `LParen` / `Match` / soft-keyword `Enum` | Assignment, property write, call, typed assignment, or generic expression statement |

This is intentionally narrower than full PHP statement syntax. In the current subset, expression statements only enter through the token arms handled by `stmt::parse_stmt()` above; starting a statement with tokens such as `fn`, a literal, or a unary `-` / `!` / `~` operator still produces an "unexpected token at statement position" parser error unless that construct appears inside another statement form. Statements starting with `match`, `new`, or `(` are accepted through the expression-statement arm.

## Error recovery

The parser does not stop at the first syntax error anymore. It now performs conservative synchronization at statement boundaries and block boundaries so one malformed statement does not necessarily prevent later statements from being parsed and reported.

Current recovery behavior is intentionally simple:
- top-level parsing can skip forward to the next plausible statement boundary after a syntax error
- block parsing (`{ ... }`) can resynchronize on `;`, `}`, and `EOF`
- the parser still prefers correctness over aggressive recovery, so heavily malformed input may still collapse into fewer diagnostics than an IDE-style parser would produce
- before recursive parsing starts, `reject_excessive_nesting()` scans the token stream against a hard cap (`MAX_COMPILER_NESTING = 1024` bracket depth) and rejects deeper input with "maximum compiler nesting depth exceeded", so pathological nesting cannot overflow the parser's stack
- that cap only works if the compiler can actually WALK 1024 levels. Every recursive AST pass costs a frame per level — the parser, `optimize::fold::fold_expr`, the magic-constant walker, `Checker::infer_type`, the optimizer's rewriters, EIR lowering — and the default main-thread stack ran out around 140, so `$a = [[[…1…]]]` at 200 levels aborted the process instead of reaching the diagnostic (issue #686). `compiler_stack::with_compiler_stack` runs a compile with `COMPILER_STACK_BYTES` (256 MiB) of stack, reserved rather than committed, so the depth costs only the pages it actually touches. It is a memory mapping obtained on demand rather than a worker thread, so the body keeps its return value, may borrow non-`Send` data, and panics through the caller normally — and there is no spawn that could fail and leave the run short of stack
- **every recursive PHASE wraps itself in `with_compiler_stack`**, at the one function each of its spellings funnels through: `parser::parse`, `conditional::apply`, `magic_constants::substitute_file_and_scope_constants`, the include resolver (`resolver::resolve_collecting_includes_with_defines`, which covers `has_includes`, declaration discovery and resolution), `autoload::run_collecting_included_with_defines`, `name_resolver::resolve`, `optimize::fold_constants` and `fold_constants_for_target` (including its second fold), `types::check_types_with_options`, `optimize::propagate_constants`, the three control-flow passes, the `optimize::PostTypecheckOptimizer` constructors and its `propagate` / `prune` / `normalize` / `eliminate_dead_code` phases (the form the CLI pipeline calls), `func_args::desugar`, the PHP-profile scans (`php_profile::floor_violation` and `php_profile::report`), every stdlib prelude's `inject_if_used*` / `inject_if_web` entry and the usage detectors the pipeline calls directly (`pdo_prelude::program_uses_pdo`, `mysqli_prelude::program_uses_mysqli`, `object_cast_prelude::program_uses_object_cast`, `opcache_prelude::collect_preload_symbols`), `optimize::prune_unreachable_declarations` and `ir_lower`'s program lowering. An embedder calling one phase on a small worker thread is therefore safe without knowing this exists, which is what `tests/embedder_stack_tests.rs` pins: each phase, at depth 1024, on a 256 KiB thread. The size is set by those fixtures rather than inherited, so the codegen suite's 32 MiB `RUST_MIN_STACK` cannot hide a missing wrapper
- **a DRIVER wraps itself too**: `main` and the codegen test harness. Not for the phases — those carry their own budget — but for what a driver does between them with an AST that deep. Moving it, cloning it and dropping it all recurse through derived `Clone` and `Drop` code, which no guard can be placed inside; removing the harness's wrapper aborts the 1024-level fixture in `ExprKind::clone`. Wrapping the whole run also means the phases inside it reuse that reservation instead of taking one each, which is what `COMPILER_STACK_HEADROOM` (half the reservation) decides
- the two derived walks are not equally hungry, and the difference is measured rather than assumed: at depth 1024, `Drop` of a whole `Program` completes on a **256 KiB** thread, while `Clone` of one needs the driver's reservation. So an embedder that merely holds a phase's result and lets it fall out of scope is fine on an ordinary worker thread; one that CLONES it is the case the wrapper exists for. `tests/embedder_stack_tests.rs` keeps every deep value's whole lifetime inside its small thread, destructor included, so that claim is exercised rather than described

### Binary operators (`BinOp`)

```
Add  Sub  Mul  Div  Mod  Pow  Concat
Eq  NotEq  StrictEq  StrictNotEq  Lt  Gt  LtEq  GtEq  Spaceship
And  Or  Xor
BitAnd  BitOr  BitXor  ShiftLeft  ShiftRight
NullCoalesce
```

`instanceof` is represented as `ExprKind::InstanceOf` rather than `BinOp` because PHP has special RHS grammar: named targets (`User`, `self`, `parent`, `static`) are resolved like class names, while variable/property/array targets and parenthesized expressions are evaluated dynamically.

### Type expressions (`TypeExpr`)

Parsed type annotations use `TypeExpr` before the checker resolves them into
`PhpType` values:

```
Int  Float  Bool  False  Str  Void  Never  Iterable
Array(Box<TypeExpr>)  AssocArray { key, value }
Ptr(Option<Name>)  Buffer(Box<TypeExpr>)  Named(Name)
GenericClass { name, args }  CallableSig { params, ret }
Nullable(Box<TypeExpr>)  Union(Vec<TypeExpr>)  Intersection(Vec<TypeExpr>)
```

A nested pointer target is encoded in the `Ptr` name, for example
`ptr<ptr<u8>>` becomes `Ptr(Some(Name::unqualified("ptr<u8>")))`. Class-name consumers
unwrap nested target strings with `names::pointer_target_leaf` or `pointer_target_leaf_name`.

`Iterable` represents PHP's `iterable` pseudo-type in parameter, return,
property, and typed-local annotations. `False` is PHP's literal `false` type,
kept distinct from `bool` for flow narrowing. `Array` carries the element
type of a typed array annotation. Nullable shorthand (`?T`), explicit unions
(`T|U`), and PHP 8.1 intersections (`A&B`, where every member must be a
class/interface type) are represented separately so the checker can reject
invalid forms such as `?T|U` and normalize accepted declarations.

`AssocArray` is the declared `array<K, V>` hash layout, distinct from the
packed `array<T>` represented by `Array`. `GenericClass` names a class or
interface with type arguments; specialization rewrites it to an ordinary
`Named` type. `CallableSig` carries parameter and return annotations for
checking and inference while preserving ordinary callable descriptor storage.

Generic function and method declarations carry `type_params`; explicit calls
carry `type_args`. Class-like declarations carry optional `generics` metadata.
`NewGeneric { class_type, args }`, generic static receivers, and generic
`instanceof` targets are transient forms rewritten to ordinary concrete class
references by specialization before EIR lowering. See
[Generics](../beyond-php/generics.md).

### Class-related types

`ClassDecl` uses several supporting types:

| Type | Fields | Description |
|---|---|---|
| `Visibility` | `Public`, `Protected`, `Private` | Enum for property/method visibility |
| `Attribute` | `name`, `args`, `span` | A PHP 8 attribute entry from a `#[...]` group. The parser validates names and optional argument expressions. Class, method, property, and method-parameter names plus supported literal args feed `class_attribute_names()`, `class_attribute_args()`, `class_get_attributes()`, and the supported Reflection `getAttributes()` APIs. Method parameter names, positions, optional/variadic/by-reference flags, declared-type presence, and method-parameter attributes feed the supported `ReflectionMethod::getParameters()` / `ReflectionParameter` slice. |
| `AttributeGroup` | `attributes`, `span` | One bracketed attribute group. Declaration sites can carry one or more groups. |
| `EnumCaseDecl` | `name`, `value`, `span`, `attributes` | A backed or unit enum case declaration, with declaration-level attributes preserved in the AST. |
| `ClassConst` | `name`, `visibility`, `is_final`, `type_expr`, `value`, `span`, `attributes` | A class, interface, or trait constant declaration. A declarator list (`const A = 1, B = 2;`) yields one entry per name, and `span` covers that entry's own declarator (`B = 2`). |
| `ClassProperty` | `name`, `visibility`, `set_visibility`, `type_expr`, `hooks`, `readonly`, `is_final`, `is_static`, `is_abstract`, `by_ref`, `is_promoted`, `default`, `span`, `attributes` | A property declaration inside a class, trait, or interface, optionally carrying separate setter visibility, a parsed property type declaration, hook contract, static-property marker, by-reference promotion marker, or declaration-level attributes. A declarator list (`public int $a = 1, $b;`) yields one entry per name, and a class-body entry's `span` covers its own declarator (`$a = 1`) |
| `ClassMethod` | `name`, `type_params`, `visibility`, `is_static`, `is_abstract`, `is_final`, `has_body`, `params`, `param_attributes`, `variadic`, `return_type`, `body`, `span`, `attributes` | A method declaration inside a class, trait, or interface, including source-order parameter attribute groups |
| `CatchClause` | `exception_types`, `variable`, `body` | A catch arm. `exception_types` supports both single-type and PHP-style multi-catch (`TypeA | TypeB`), and `variable` is optional for PHP 8-style `catch (Exception)` |
| `StaticReceiver` | `Named(Name)`, `Generic(TypeExpr)`, `Self_`, `Static`, `Parent`, `Dynamic(Box<Expr>)` | Left-hand side of `ClassName::method()`, `self::method()`, `static::method()`, and `parent::method()`. `Generic` holds a generic class named with type arguments (`Box<int>::of(1)`) until monomorphization collapses it to `Named`. `Dynamic` is the runtime class-name expression of `$class::$property` and `$class::CONST` (a `$class::method()` call and `new $class()` are parsed into other nodes); constant folding rewrites a string-literal static-property receiver (`"Foo"::$p`) to `Named`, the type checker rejects every other dynamic receiver in compiled code, and `eval()` runs the PHP form through Magician's own parser |
| `TraitUse` | `trait_names`, `type_args`, `adaptations`, `span` | A `use TraitA, TraitB { ... }` clause inside a class or trait body; `type_args` holds the type arguments of `use Holder<int>`, aligned with `trait_names` |
| `TraitAdaptation` | `Alias { trait_name: Option<Name>, method, alias: Option<String>, visibility: Option<Visibility> }`, `InsteadOf { trait_name: Option<Name>, method, instead_of: Vec<Name> }` | PHP-style trait conflict resolution and aliasing |
| `UseItem` / `UseKind` | `kind`, `name`, `alias` | Namespace import entries for `use`, `use function`, `use const`, and group-use declarations |
| `CallableTarget` | `Function(Name)`, `StaticMethod { receiver, method }`, `Method { object, method }` | Structured target of first-class callable syntax such as `foo(...)` or `Cls::bar(...)` |

Dynamic first-class callable forms (`$callback(...)`, `($expression)(...)`, and
`factory()(...)`) become a fully qualified `Closure` static call with an internal method marker
with the source expression as its sole argument. This preserves one evaluation
and lets existing AST walkers visit it. The checker and EIR lowering recognize this marker separately from `fromCallable`,
so invalid dynamic values raise `Error` while the explicit factory raises `TypeError`.
Both paths validate once and use `NormalizeCallable`, whose result owns a descriptor
reference and participates in temporary cleanup.

Every AST node carries a `Span` from the source, so error messages in later phases can point to the right location. A `Span` stores the start position (`line`, `col`) plus an exclusive end position (`end_line`, `end_col`); the expression parser widens the end through the last consumed token (e.g. through a call's closing `)` or a binary expression's right operand) while keeping the start anchored, so diagnostics can underline the full expression extent.

## The Pratt parser

**File:** `crates/elephc-chopper/src/syntax/parser/expr/`

Parsing expressions with operators is the hardest part. Consider:

```php
1 + 2 * 3 ** 4
```

This should parse as `1 + (2 * (3 ** 4))` because `**` binds tighter than `*`, which binds tighter than `+`. And `**` is right-associative (`2 ** 3 ** 4` = `2 ** (3 ** 4)`), while `+` and `*` are left-associative.

elephc uses a **Pratt parser** (also called top-down operator precedence parser) to handle this elegantly. The key idea: every operator has a **binding power** — a pair of numbers (left, right) that determine how tightly it grabs its operands.

### Binding power table

```
Operator          Left BP    Right BP    Associativity
─────────────────────────────────────────────────────
or                  1          2         left
xor                 3          4         left
and                 5          6         left
assignment          7          6         RIGHT (lvalue targets)
? : / ?:            7          7         right-ish ternary parse
??                  9          8         RIGHT (null coalescing)
||                 11         12         left
&&                 13         14         left
|  (bitwise OR)    15         16         left
^  (bitwise XOR)   17         18         left
&  (bitwise AND)   19         20         left
== != <> === !==   21         22         left
<=>                21         22         left (compiled source)
< > <= >=          23         24         left
<=>                23         24         left (runtime eval fragments)
|>                 24         25         left (dedicated Pipe node)
<< >>              25         26         left
.  (concat)        27         28         left
+ -                29         30         left
* / %              31         32         left
instanceof         35         special    left, named-or-dynamic RHS
unary (- ! ~ @ clone)  35                prefix
**                 37         36         RIGHT (r < l)
```

**Left-associative** operators have `right_bp > left_bp`. This means `1 + 2 + 3` parses as `(1 + 2) + 3`.

**Right-associative** operators have `right_bp < left_bp`. This means `2 ** 3 ** 4` parses as `2 ** (3 ** 4)`.

In compiled source, `<=>` groups with equality, so `1 <=> 2 < 3` parses as
`1 <=> (2 < 3)`. Runtime eval fragments retain the interpreter's ordering
precedence for `<=>`.

For `??`, the Pratt table still uses `BinOp::NullCoalesce` to assign binding power, but the parser builds a dedicated `ExprKind::NullCoalesce { value, default }` node rather than a generic `BinaryOp`.

For `instanceof`, the Pratt loop handles the keyword at expression level and then parses either a class/interface target name or a dynamic target expression. Its binding power matches PHP's behavior where `!$obj instanceof User` parses as `!($obj instanceof User)`. A dynamic target follows PHP's class-reference grammar: a parenthesized `(expr)` group is the whole target, and a variable chain may use property fetches, array dimensions and static properties but never a call, so `$obj instanceof Foo::$method()` is rejected rather than parsed as a call.

For `|>`, the Pratt loop handles `Token::PipeArrow` before the generic `BinOp` table and builds `ExprKind::Pipe { value, callable }`. The binding power `(24, 25)` places it below concatenation, shifts, and arithmetic, but above comparisons, `??`, ternary, logical operators, and assignment. This matches PHP 8.5 and keeps pipe-specific validation, such as requiring parenthesized arrow-function targets, out of generic binary-operator lowering.

The word-form logical operators (`and`, `xor`, `or`) have PHP's lower precedence. The symbolic `&&` and `||` continue to bind more tightly.

The full ternary form builds `ExprKind::Ternary`. The omitted-middle form `expr ?: fallback` builds `ExprKind::ShortTernary` so later phases can preserve PHP's single-evaluation rule for the left-hand expression.

Assignment expressions build `ExprKind::Assignment { target, value, result_target, prelude, conditional_value_temp }`. Their binding power matches PHP's low-precedence assignment slot, so `$x = true and false` parses as `($x = true) and false`, while `$x = $y = 1` remains right-associative. The low `(7, 6)` power is bypassed when the left operand is already an assignment target (`is_assignment_expression_target`: a variable, property, dynamic property, static property, or array access over one of those) — PHP's grammar admits an assignment wherever a `variable` has just been parsed, which is what makes `false !== $pos = strrpos($s, '/')` parse as `false !== ($pos = strrpos($s, '/'))` and lets `if (!$a = foo())` compile. Standalone variable assignment statements still lower to `StmtKind::Assign` unless a lower-precedence word logical operator requires the whole statement to be represented as an expression statement.

For non-local expression targets, the parser emits hidden assignment prelude statements when a receiver, index, or RHS must be evaluated exactly once before the final write. The lowered `target` is the write target, `result_target` is the expression read after the write, and `prelude` contains temporary assignments such as the captured result of `idx()` in `$items[idx()] = value()` or the RHS value in `$items[$i] = ($i = 1)`. This keeps codegen on the normal assignment paths while preserving PHP's evaluation order for plain and compound assignment expressions. For `??=`, `conditional_value_temp` reserves a hidden temporary that codegen fills only in the null branch, preserving PHP's conditional RHS evaluation for targets such as `$items[$i] ??= ($i = 1)`.

### The algorithm

```
parse_expr_bp(min_bp):
    1. Parse prefix (literal, variable, unary op, parenthesized expr, ...)
       → this is the "left" node

    2. Loop:
       a. Look at the next token — is it an infix operator?
       b. Get its (left_bp, right_bp)
       c. If left_bp < min_bp → stop (operator doesn't bind tight enough)
       d. Consume the operator
       e. Parse right side: parse_expr_bp(right_bp)
       f. Build BinaryOp(left, op, right) → this becomes the new "left"
       g. Continue loop

    3. The `?` arm handles both full ternary (`? :`) and short ternary (`?:`)

    Return left
```

### Walkthrough: `1 + 2 * 3`

```
parse_expr_bp(0):
  prefix → IntLiteral(1)

  loop iteration 1:
    next token: +  → (left_bp=29, right_bp=30)
    29 >= 0? yes → consume +
    parse_expr_bp(30):
      prefix → IntLiteral(2)
      loop iteration:
        next token: *  → (left_bp=31, right_bp=32)
        31 >= 30? yes → consume *
        parse_expr_bp(32):
          prefix → IntLiteral(3)
          loop: no more operators
          return IntLiteral(3)
        build: Mul(Int(2), Int(3))
      loop: no more operators
      return Mul(Int(2), Int(3))
    build: Add(Int(1), Mul(Int(2), Int(3)))

  loop: no more operators
  return Add(Int(1), Mul(Int(2), Int(3)))
```

Result: `1 + (2 * 3)` — correct!

The beauty of Pratt parsing is that you add a new operator by adding one line to the binding power table. No grammar rules to rewrite, no ambiguity to resolve.

### Prefix parsing

Before looking for infix operators, the parser handles **prefix** constructs — things that start an expression:

| Prefix | What it parses |
|---|---|
| `IntLiteral` | Return `IntLiteral` node |
| `FloatLiteral` | Return `FloatLiteral` node |
| `StringLiteral` | Return `StringLiteral` node |
| `true` / `false` | Return `BoolLiteral` node |
| `null` | Return `Null` node |
| `Variable` | Return `Variable` node (with postfix `++`/`--` check) |
| `throw` | Parse the following expression at the lowest precedence and wrap it in `ExprKind::Throw` |
| `print` | Parse the operand at ternary-level precedence (bp=7, above word logical operators) and wrap it in `ExprKind::Print` |
| `yield` | Parse `yield`, `yield expr`, `yield key => value`, or contextual `yield from expr` |
| `-` (minus) | Parse inner expr at unary precedence (bp=35), return `Negate` |
| `!` (not) | Parse inner expr at unary precedence (bp=35), return `Not` |
| `~` (bitwise not) | Parse inner expr at unary precedence (bp=35), return `BitNot` |
| `@` (error control) | Parse inner expr at unary precedence (bp=35), return `ErrorSuppress` |
| `clone` | Parse inner expr at unary precedence (bp=35), return `Clone` |
| `++` / `--` | Return `PreIncrement` / `PreDecrement` for a bare variable; a non-variable l-value (`++$obj->p`, `++$a[0]`) desugars to `ExprKind::Assignment` with a prelude instead |
| `(int)` / `(float)` / ... | Parse inner expr, return `Cast` |
| `(` | Parse inner expr, expect `)`, return inner expr (and allow a later postfix call like `(expr)(args)`) |
| `[` | Parse comma-separated exprs, expect `]`, return `ArrayLiteral` |
| `match` + `(` | Parse `match (...) { ... }` → `Match` |
| `Identifier` / `\Identifier` / qualified name + `(` | Parse as function call with arguments |
| `Identifier` / `\Identifier` / qualified name + `(...)` | Parse as first-class callable → `FirstClassCallable(CallableTarget::Function)` |
| `Identifier` / `\Identifier` / qualified name (no `(`) | Parse as constant reference → `ConstRef` |
| `namespace` + `\` + name | A relative name, parsed like the three rows above. The name parser resolves it on the spot to the fully qualified name in the namespace being parsed (`namespace\helper()` in `App` is `\App\helper()`). `parser::relative_names` tracks that namespace structurally: `namespace X;` sets it, a braced `namespace X { ... }` sets it for its body and restores the previous one at its `}`, and every parsed file starts in the global namespace |
| `function` + `(` | Parse anonymous function (closure) → `Closure` |
| `fn` + `(` | Parse arrow function → `Closure` (with `is_arrow = true`) |
| `static` + `function` / `fn` + `(` | Parse static closure → `Closure` (with `is_static = true`); the type checker rejects `$this` inside the body |
| `new` + qualified name | Parse object instantiation → `NewObject`; the argument list is optional, so parenthesis-free `new Foo;` produces `NewObject` with no arguments |
| `new` + `class` / `new` + `readonly class` | Parse anonymous class — the body is hoisted to a synthetic top-level class declaration and the expression becomes an instantiation of that synthetic class |
| `new` + `$var` | Parse dynamic object instantiation → `NewDynamic` (class named by a runtime variable); the argument list is optional |
| `new` + `self` / `static` / `parent` | Parse scoped object instantiation → `NewScopedObject`; the argument list is optional |
| `<receiver>::class` | Parse `MyClass::class`, `\App\C::class`, `self::class`, `parent::class`, `static::class` → `ClassConstant` |
| `<object-expression>::class` | Parse `$object::class`, `make_object()::class` → `ObjectClassName` |
| `$this` + `(` | Parse an invocation of the current object → `ExprCall` whose callee is `This` (the same node as `($this)(...)`), which reaches `__invoke` only, never `__call` |
| `$this` | Return `This` node |
| `...` + expr | Parse spread/unpack → `Spread` |
| `ptr_cast` + `<Type>` + `(` | Parse pointer cast syntax → `PtrCast` |
| `buffer_new` + `<Type>` + `(` | Parse contiguous-buffer allocation → `BufferNew` |
| `__DIR__` / `__FILE__` / other magic constants | Parse magic constants → `MagicConstant` (`__LINE__` becomes `IntLiteral`) |

### Postfix: calls, array access, and member access

After parsing a prefix, the parser checks for postfix operators:

- `(` for calling the result of an expression (`ExprCall`)
- `[` for array access
- `->` for property access or method call
- `?->` for nullsafe property access or method call
- `::` for enum-case lookup, static method call, or static-method first-class callable (when the prefix is a parsed name)
- `::` on a dynamic (non-name) receiver: `$obj::class` / `expr::class` builds `ObjectClassName`, and `$cls::method(args)` / `$cls::$method(args)` desugar to `call_user_func([$cls, $method], ...args)`; any other dynamic `$class::X` access is rejected
- `++` / `--` in expression position on a property, static property, or array element: the postfix form desugars through `desugar_lvalue_incdec()` to an `ExprKind::Assignment` whose prelude captures the old value into a hidden `__elephc_incdec_*` temporary, so `$k = $this->i++;` reads the pre-increment value

Member names after `->` / `?->` may be a plain identifier, a variable (`->$name`), a brace-enclosed expression (`->{$expr}`), or — per PHP 8's semi-reserved rule — any keyword (`->class`, `->print`, `->static`, ...), whose exact source spelling is preserved via the lexer's `TokenMetadata` and the shared bareword mapper in `crates/elephc-chopper/src/syntax/parser/keyword_name.rs`. The same mapper serves named-argument labels, `::` scoped access, and method/constant declaration names.

At statement level, the `stmt/` module (`stmt/oop/`) also parses `trait` declarations and class/trait-body `use` clauses. That `use` handling is intentionally context-sensitive so it does not interfere with closure capture lists like `function () use ($x) { ... }`.

```php
$arr[0]          →  ArrayAccess { array: Variable("arr"), index: IntLiteral(0) }
$arr[$i + 1]     →  ArrayAccess { array: Variable("arr"), index: BinaryOp(Add, ...) }
$p->x            →  PropertyAccess { object: Variable("p"), property: "x" }
$p->move(1, 2)   →  MethodCall { object: Variable("p"), method: "move", args: [...] }
$p?->x           →  NullsafePropertyAccess { object: Variable("p"), property: "x" }
$p?->move(1, 2)  →  NullsafeMethodCall { object: Variable("p"), method: "move", args: [...] }
Point::origin()  →  StaticMethodCall { receiver: Named("Point"), method: "origin", args: [] }
\Lib\Factory::make() → StaticMethodCall { receiver: Named("\\Lib\\Factory"), method: "make", args: [] }
parent::boot()   →  StaticMethodCall { receiver: Parent, method: "boot", args: [] }
```

## Statement parsing

**Files:** `crates/elephc-chopper/src/syntax/parser/stmt/`, `crates/elephc-chopper/src/syntax/parser/control.rs`

Statement parsing is simpler — after `parse()` has peeled off top-level `extern` blocks, `parse_stmt()` in `stmt/mod.rs` looks at the current token to decide what kind of statement to parse:

| Current token | Parse as |
|---|---|
| `Echo` | `Echo` statement — parse one or more comma-separated expressions, expect `;` |
| `Print` | Expression statement — parse `Print(...)`, expect `;` |
| `Throw` | `Throw` statement — parse one expression, expect `;` |
| `Yield` | Expression statement — parse a `yield` / `yield from` expression, expect `;` |
| `@` | Error-suppressed expression statement |
| `++` / `--` | Increment/decrement expression statement |
| `IfDef` | Build-time conditional statement |
| `Variable` | Assignment, compound assignment, array assign/push, or expression statement |
| `This` | Property write (`$this->x = ...;`), property array write/push, method call, or expression statement |
| `If` | `If` with optional `elseif` chain and `else` |
| `Try` | `Try` with one or more `catch` clauses and optional `finally` |
| `While` | `While` loop |
| `Do` | `DoWhile` loop |
| `For` | `For` loop with init/condition/update |
| `Foreach` | `Foreach` loop |
| `Switch` | `Switch` statement with cases and optional default |
| `Function` | Function declaration with parameters and body |
| `Class` / `Abstract Class` / `Final Class` / `Readonly Class` / combined class modifiers | Class declaration with properties and methods |
| `Enum` followed by a name | Enum declaration (soft keyword — a bare `enum` otherwise parses as an ordinary name in an expression statement) |
| `Packed` | Packed class declaration |
| `Interface` | Interface declaration |
| `Trait` | Trait declaration with trait uses, properties, and methods |
| `Extern` | Handled one level up in `parser/mod.rs` via `parse_extern_stmts()` |
| `Return` | Return with optional expression |
| `Break` | Break statement with optional positive integer level |
| `Continue` | Continue statement with optional positive integer level |
| `Goto` | `goto` followed by a plain label name and `;` (`parser/stmt/goto.rs`) |
| `Identifier` followed by `Colon` | A jump label (`name:`), checked before the expression-statement fallback |
| `Include` / `Require` / `IncludeOnce` / `RequireOnce` | Include statement (path is parsed as an expression and later folded by the resolver when it is a compile-time string) |
| `Const` | Constant declaration (`const NAME = value;`) |
| `Namespace` | Namespace declaration (`namespace App\Core;` or `namespace App\Core { ... }`); `namespace` followed by `\` is a relative name instead (`namespace\helper();`) and parses as an expression statement |
| `Use` | Namespace import declaration (`use Foo\Bar;`, `use function Foo\bar as baz;`) |
| `Declare` | `declare(...)` directive statement or block; lowers to `Synthetic` |
| `Global` | Global variable declaration (`global $x, $y;`) |
| `Static` | Static variable declaration (`static $count = 0;` or `static $count;`); `static ::`-scoped forms (`static::$prop = ...;`, `static::$prop++;`, `static::method();`) parse as scoped assignment, increment/decrement, or expression statements instead |
| `[` | List destructuring (`[$a, , $c] = expr;`, `["id" => $id] = expr;`); the legacy `list($a, $b) = expr;` spelling is also accepted |
| `Identifier` / `Self_` / `Parent` / `Backslash` / `Question` / `New` / `LParen` / `Match` | Typed assignment, scoped property write, postfix assignment, or expression statement (function call, `new`, `match`, parenthesized expression) |
| Internal lowering, no source token | `Synthetic` statement sequence used for temporary-backed lowering of effectful compound assignment targets |

### Assignment parsing

When the parser sees a `Variable`, it looks ahead to decide:

```php
$x = 42;         →  Assign { name: "x", value: IntLiteral(42) }
$x += 5;         →  Assign { name: "x", value: BinaryOp(Add, Variable("x"), IntLiteral(5)) }
$x <<= 1;        →  Assign { name: "x", value: BinaryOp(ShiftLeft, Variable("x"), IntLiteral(1)) }
$x ??= 5;        →  Assign { name: "x", value: NullCoalesce(Variable("x"), IntLiteral(5)) }
$x = true and false; → ExprStmt(BinaryOp(Assignment(Variable("x"), BoolLiteral(true)), And, BoolLiteral(false)))
echo ($x += 1);  →  Echo(Assignment(Variable("x"), BinaryOp(Add, Variable("x"), IntLiteral(1))))
$arr[0] = 5;     →  ArrayAssign { array: "arr", index: IntLiteral(0), value: IntLiteral(5) }
$arr[0] += 5;    →  ArrayAssign { array: "arr", index: IntLiteral(0), value: BinaryOp(Add, ArrayGet(...), IntLiteral(5)) }
$arr[] = 5;      →  ArrayPush { array: "arr", value: IntLiteral(5) }
$x++;            →  ExprStmt(PostIncrement("x"))
```

Compound assignments (`+=`, `-=`, `*=`, `**=`, `/=`, `.=`, `%=`, `&=`, `|=`, `^=`, `<<=`, `>>=`) are desugared into regular assignments with binary operations. Null coalescing assignment (`??=`) is represented as a regular assignment with a `NullCoalesce` value; EIR lowering recognizes this shape and emits a conditional store so the right-hand side is only evaluated when the current target value is `null`. For one element of a local, property, or static-property array, the store itself is conditional too: the element is probed once and written only when the probe produced `null`, as in PHP. In expression form, the type checker and optimizer treat `ExprKind::Assignment`, its hidden prelude, and its conditional value temp as observable assignment machinery so the assignment cannot be folded away or hidden by stale constant-propagation facts.

Compound assignments can target variables, object properties, static properties, and non-append array elements. For simple targets, the parser lowers directly to the final assignment node. For effectful non-local targets such as `$obj->items[next_key()] += 1`, the parser emits a `StmtKind::Synthetic` sequence that stores the receiver or index expressions in hidden temporaries, then performs the read-modify-write using those temporaries. This preserves PHP's single-evaluation behavior without making codegen duplicate the target expressions.

### `try` / `catch` / `finally`

`control.rs` parses exception handling statements with this general shape:

```php
try {
    // body
} catch (TypeA | TypeB $e) {
    // handler
} catch (Exception) {
    // optional variable binding omitted
} finally {
    // cleanup
}
```

Each `catch` becomes a `CatchClause { exception_types, variable, body }`. `exception_types` always stores a vector, so single-type catches are just a one-element list.

## How it connects

The parser's output — `Program` (which is `Vec<Stmt>`) — first feeds into per-file magic-constant lowering, then elephc's build-time conditional pass for `ifdef`, then per-file `goto` lowering, then into the [resolver](how-elephc-works.md), then into the dedicated name-resolution pass that canonicalizes namespace-aware names, and finally into the [type checker](the-type-checker.md):

```
[(Token, TokenMetadata), ...] → Parser → Program (Vec<Stmt>) → MagicConstants → Conditional → Goto lowering → Resolver → NameResolver → Type Checker
```
