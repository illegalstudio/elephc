//! Purpose:
//! Generator `callables`: functions taking `callable`/`Closure`/untyped parameters called from several sites
//! with closures, arrow functions, first-class callables, string/array callables of differing return types.
//!
//! Called from:
//! - `gen/mod.rs` through the `GENERATORS` registry.
//!
//! Key details:
//! - Targets the shape "one callee, many call sites with different callable return types", the pattern that
//!   once made every call's result take the type of the last closure passed.
//! - Callable bodies are generated in a scope where only their parameters (and captured values) exist.

use super::{Ctx, Ty};

/// Kinds of value a generated callable returns.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Ret {
    Int,
    Str,
    Float,
    Bool,
    List,
    Null,
    Mixed,
}

const RETS: &[Ret] = &[Ret::Int, Ret::Str, Ret::Float, Ret::Bool, Ret::List, Ret::Null, Ret::Mixed];

/// Builds the return expression of a callable body with parameters `params` in scope.
fn ret_expr(ctx: &mut Ctx, ret: Ret, params: &[&str], extra: &[(&str, Ty)]) -> String {
    let saved_vars = std::mem::take(&mut ctx.vars);
    let saved_n = std::mem::replace(&mut ctx.n_var, params[0].to_string());
    for p in params {
        ctx.vars.push((p.to_string(), Ty::Int));
    }
    for (n, t) in extra {
        ctx.vars.push((n.to_string(), *t));
    }
    let e = match ret {
        Ret::Int => ctx.expr(Ty::Int, 2),
        Ret::Str => ctx.expr(Ty::Str, 2),
        Ret::Float => ctx.expr(Ty::Float, 2),
        Ret::Bool => ctx.expr(Ty::Bool, 2),
        Ret::List => ctx.expr(Ty::List, 2),
        Ret::Null => "null".to_string(),
        Ret::Mixed => {
            let a = ctx.expr(Ty::Str, 1);
            format!("({} > 3 ? {} : {})", params[0], a, params[0])
        }
    };
    ctx.vars = saved_vars;
    ctx.n_var = saved_n;
    e
}

/// Builds a callable expression returning `ret`, accepting `arity` leading arguments.
/// Non-closure forms (strings, arrays) are only produced when `closure_only` is false.
fn make_callable(ctx: &mut Ctx, ret: Ret, passed: usize, closure_only: bool) -> String {
    // Usually the callable declares exactly the arguments it is called with; sometimes it declares an
    // extra defaulted parameter or ignores a surplus argument (both valid PHP).
    let odd = ctx.rng.chance(1, 10);
    let declared = if odd { if passed >= 2 { 1 } else { 2 } } else { passed };
    let params: Vec<&str> = if declared >= 2 { vec!["$x", "$y"] } else { vec!["$x"] };
    let default_second = declared > passed || (declared >= 2 && ctx.rng.chance(1, 3));
    let plist = if default_second { "$x, $y = 5".to_string() } else { params.join(", ") };
    let tplist = if ctx.rng.chance(1, 3) {
        if default_second { "int $x, int $y = 5".to_string() } else { params.iter().map(|p| format!("int {p}")).collect::<Vec<_>>().join(", ") }
    } else {
        plist.clone()
    };
    let max_form = if closure_only { 5 } else { 11 };
    let form = ctx.rng.below(max_form);
    let id = ctx.decls.len();
    let p = ctx.p.clone();
    match form {
        0 => {
            let e = ret_expr(ctx, ret, &params, &[]);
            format!("function({tplist}) {{ return {e}; }}")
        }
        1 => {
            let e = ret_expr(ctx, ret, &params, &[]);
            format!("fn({tplist}) => {e}")
        }
        2 => {
            let e = ret_expr(ctx, ret, &params, &[]);
            format!("static fn({plist}) => {e}")
        }
        3 => {
            let e = ret_expr(ctx, ret, &params, &[("$k", Ty::Int)]);
            ctx.emit("$k = $n + 3;");
            format!("function({plist}) use ($k) {{ return {e}; }}")
        }
        4 => {
            let e = ret_expr(ctx, ret, &params, &[]);
            format!("static function({plist}) {{ return {e}; }}")
        }
        5 | 6 => {
            let name = format!("{p}_f{id}");
            let e = ret_expr(ctx, ret, &params, &[]);
            ctx.decl(format!("function {name}({tplist}) {{ return {e}; }}"));
            if form == 5 { format!("'{name}'") } else { format!("{name}(...)") }
        }
        7 | 8 => {
            let cls = format!("{p}K{id}");
            let e = ret_expr(ctx, ret, &params, &[]);
            ctx.decl(format!(
                "class {cls} {{ static function sm({plist}) {{ return {e}; }} function im({plist}) {{ return {e}; }} }}"
            ));
            if form == 7 { format!("'{cls}::sm'") } else { format!("[new {cls}, 'im']") }
        }
        9 => {
            let cls = format!("{p}K{id}");
            let e = ret_expr(ctx, ret, &params, &[]);
            ctx.decl(format!("class {cls} {{ static function sm({plist}) {{ return {e}; }} }}"));
            format!("{cls}::sm(...)")
        }
        _ => {
            let cls = format!("{p}K{id}");
            let e = ret_expr(ctx, ret, &params, &[]);
            ctx.decl(format!("class {cls} {{ function im({plist}) {{ return {e}; }} }}"));
            format!("(new {cls})->im(...)")
        }
    }
}

/// A callee declared once and then called from several sites.
struct Callee {
    name: String,
    /// Number of arguments after the callable.
    extra_args: usize,
    /// Whether the callable parameter only accepts `Closure` objects.
    closure_only: bool,
    /// Whether the callable receives its argument by reference.
    by_ref: bool,
}

/// Declares one callee function and returns its description.
fn make_callee(ctx: &mut Ctx, idx: usize) -> Callee {
    let name = format!("{}_ap{idx}", ctx.p);
    let ptype = *ctx.rng.pick(&["callable", "callable", "Closure", "", "?callable", "callable|string"]);
    let closure_only = ptype == "Closure";
    let ptxt = if ptype.is_empty() { "$f".to_string() } else { format!("{ptype} $f") };
    let shape = ctx.rng.below(7);
    let mut by_ref = false;
    let mut extra = 1;
    let body = match shape {
        0 => "return $f($x);".to_string(),
        1 => "$r = $f($x); return $r;".to_string(),
        2 => "return call_user_func($f, $x);".to_string(),
        3 => "return array_map($f, [$x, $x + 1]);".to_string(),
        4 => {
            extra = 2;
            "return $f($x, $y);".to_string()
        }
        5 => {
            by_ref = true;
            "return $f($x);".to_string()
        }
        _ => {
            let inner = format!("{}_ap{}", ctx.p, idx + 100);
            ctx.decl(format!("function {inner}({ptxt}, $x) {{ return $f($x); }}"));
            format!("return {inner}($f, $x);")
        }
    };
    let ret_ty = if ctx.rng.chance(1, 4) { ": mixed" } else { "" };
    let xparam = if by_ref { "int &$x".to_string() } else { "int $x".to_string() };
    let sig = if extra == 2 { format!("{xparam}, int $y") } else { xparam };
    ctx.decl(format!("function {name}({ptxt}, {sig}){ret_ty} {{ {body} }}"));
    Callee { name, extra_args: extra, closure_only, by_ref }
}

/// Fills the context with a callables case.
pub fn generate(ctx: &mut Ctx) {
    let ncallees = 1 + ctx.rng.below(2);
    let callees: Vec<Callee> = (0..ncallees).map(|i| make_callee(ctx, i)).collect();
    let nsites = 2 + ctx.rng.below(5);
    for _ in 0..nsites {
        let c = &callees[ctx.rng.below(callees.len())];
        let (name, extra, closure_only, by_ref) = (c.name.clone(), c.extra_args, c.closure_only, c.by_ref);
        let ret = *ctx.rng.pick(RETS);
        let cb = if by_ref {
            let k = ctx.int_lit();
            format!("function(int &$x) {{ $x += {k}; return $x * 2; }}")
        } else {
            make_callable(ctx, ret, extra, closure_only)
        };
        let arg = {
            let a = ctx.int_lit();
            let b = ctx.int_lit();
            ctx.opaque(&a, &b)
        };
        let call = if extra == 2 {
            format!("{name}({cb}, {arg}, {})", ctx.int_lit())
        } else if by_ref {
            let v = ctx.bind(Ty::Int, &arg);
            ctx.dump(&format!("{name}({cb}, {v})"));
            ctx.dump(&v);
            continue;
        } else {
            format!("{name}({cb}, {arg})")
        };
        ctx.dump(&call);
    }
    // Callables stored in variables, arrays and properties.
    if ctx.rng.chance(1, 2) {
        let a = make_callable(ctx, Ret::Int, 1, false);
        let b = make_callable(ctx, Ret::Str, 1, false);
        let c = make_callable(ctx, Ret::Mixed, 1, false);
        let f = ctx.fresh();
        ctx.emit(format!("{f} = {a};"));
        ctx.dump(&format!("{f}($n)"));
        ctx.emit(format!("{f} = {b};"));
        ctx.dump(&format!("{f}($n)"));
        let fs = ctx.fresh();
        ctx.emit(format!("{fs} = [{a}, {b}, {c}];"));
        let name = &callees[0].name;
        if callees[0].extra_args == 1 && !callees[0].by_ref && !callees[0].closure_only {
            ctx.emit(format!("foreach ({fs} as $g) {{ d({name}($g, $n)); }}"));
        }
        ctx.dump(&format!("{fs}[1]($n)"));
        ctx.dump(&format!("array_map(fn($g) => $g($n), {fs})"));
    }
    if ctx.rng.chance(1, 2) {
        let cls = format!("{}H", ctx.p);
        ctx.decl(format!(
            "class {cls} {{ public $cb; public ?Closure $c2 = null; function __construct($cb) {{ $this->cb = $cb; }} \
             function run($x) {{ return ($this->cb)($x); }} function run2($x) {{ return $this->c2 === null ? 0 : ($this->c2)($x); }} }}"
        ));
        let a = make_callable(ctx, Ret::Str, 1, true);
        let b = make_callable(ctx, Ret::Int, 1, true);
        let h = ctx.fresh();
        ctx.emit(format!("{h} = new {cls}({a});"));
        ctx.dump(&format!("{h}->run($n)"));
        ctx.emit(format!("{h}->cb = {b};"));
        ctx.dump(&format!("{h}->run($n)"));
        ctx.emit(format!("{h}->c2 = {b};"));
        ctx.dump(&format!("{h}->run2($n)"));
    }
    if ctx.rng.chance(1, 3) {
        // Returned closures of different return types from one factory function.
        let mk = format!("{}_mk", ctx.p);
        let e1 = ret_expr(ctx, Ret::Int, &["$x"], &[("$k", Ty::Int)]);
        let e2 = ret_expr(ctx, Ret::Str, &["$x"], &[("$k", Ty::Int)]);
        ctx.decl(format!(
            "function {mk}(int $k) {{ if ($k > 2) {{ return function($x) use ($k) {{ return {e1}; }}; }} return fn($x) => {e2}; }}"
        ));
        ctx.dump(&format!("{mk}($n)($n)"));
        ctx.dump(&format!("{mk}($n + 5)($n)"));
        let m = ctx.fresh();
        ctx.emit(format!("{m} = {mk}($n + 9);"));
        ctx.dump(&format!("{m}($n + 1)"));
    }
}
