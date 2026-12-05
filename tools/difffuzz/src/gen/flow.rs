//! Purpose:
//! Generator `flow`: union and nullable return types, match/switch chains, try/catch/finally with returns,
//! static and global variables, recursion, generators, by-reference parameters, foreach by value and by
//! reference, and functions returning nested arrays that callers then copy and modify.
//!
//! Called from:
//! - `gen/mod.rs` through the `GENERATORS` registry.
//!
//! Key details:
//! - A case is the concatenation of three to five independent "motifs"; each motif declares its own helpers
//!   (prefixed with the case prefix) and emits its own probes, so deleting statements stays meaningful.
//! - Probes that may throw are wrapped in `try/catch` and print the thrown class and message.

use super::Ctx;

/// Emits a probe whose exceptions are printed instead of aborting the case.
fn probe(ctx: &mut Ctx, expr: &str) {
    ctx.emit(format!("try {{ d({expr}); }} catch (Throwable $e) {{ e($e); }}"));
}

/// Builds a random nested array literal of at most `depth` levels.
fn nested(ctx: &mut Ctx, depth: u32) -> String {
    let n = 1 + ctx.rng.below(3);
    let mut items = Vec::new();
    for i in 0..n {
        let v = if depth > 0 && ctx.rng.chance(1, 2) {
            nested(ctx, depth - 1)
        } else {
            match ctx.rng.below(4) {
                0 => "'s'".to_string(),
                1 => "$x".to_string(),
                2 => "($x + 1)".to_string(),
                _ => ctx.int_lit(),
            }
        };
        if ctx.rng.chance(1, 2) {
            items.push(format!("'{}' => {v}", ["a", "b", "k", "z"][i % 4]));
        } else {
            items.push(v);
        }
    }
    format!("[{}]", items.join(", "))
}

/// Union / nullable return types selected by argument ranges.
fn motif_union(ctx: &mut Ctx) {
    let p = ctx.p.clone();
    let pool = [
        ("int", "$x * 2"),
        ("string", "'s' . $x"),
        ("null", "null"),
        ("float", "$x * 1.5"),
        ("bool", "$x > 1"),
        ("array", "[$x, $x + 1]"),
    ];
    let a = ctx.rng.below(pool.len());
    let mut b = ctx.rng.below(pool.len());
    if b == a {
        b = (b + 1) % pool.len();
    }
    let mut c = ctx.rng.below(pool.len());
    if c == a || c == b {
        c = (a + 2) % pool.len();
        if c == b {
            c = (b + 1) % pool.len();
        }
    }
    let ty = format!("{}|{}|{}", pool[a].0, pool[b].0, pool[c].0);
    ctx.decl(format!(
        "function {p}_u(int $x): {ty} {{ if ($x > 4) {{ return {}; }} if ($x > 2) {{ return {}; }} if ($x == 0) {{ return {}; }} return {}; }}",
        pool[a].1, pool[b].1, pool[c].1, pool[a].1
    ));
    // Values the declared type cannot hold would throw; those cases print the TypeError.
    for arg in ["$n", "$n + 3", "$n - 1", "$n + 8", "0"] {
        probe(ctx, &format!("{p}_u({arg})"));
    }
    let r = ctx.fresh();
    ctx.emit(format!("try {{ {r} = {p}_u($n + 3); }} catch (Throwable $e) {{ {r} = null; }}"));
    ctx.dump(&format!("is_null({r}) ? 'null' : gettype({r})"));
    ctx.dump(&format!("{r} ?? 'dflt'"));
}

/// match / switch chains with loose and strict comparisons.
fn motif_match(ctx: &mut Ctx) {
    let pool = ["0", "1", "'a'", "'1'", "null", "true", "''", "2.0", "'abc'", "[]"];
    let a = ctx.rng.pick(&pool).to_string();
    let b = ctx.rng.pick(&pool).to_string();
    let o = ctx.opaque(&a, &b);
    let v = ctx.bind_raw(&o);
    probe(ctx, &format!("match({v}) {{ 0 => 'zero', 1, '1' => 'one', 'a' => 'A', null => 'nul', default => 'other' }}"));
    probe(ctx, &format!("match(true) {{ {v} === 0 => 'z', is_string({v}) => 'str', {v} == 1 => 'loose1', default => 'd' }}"));
    if ctx.rng.chance(1, 4) {
        probe(ctx, &format!("match({v}) {{ 'abc' => 1, [] => 2 }}"));
    }
    ctx.emit(format!(
        "$o = ''; switch ({v}) {{ case 0: $o .= 'c0'; case 'a': $o .= 'ca'; break; case '1': $o .= 'c1'; break; case null: $o .= 'cn'; break; default: $o .= 'def'; }} d($o);"
    ));
    ctx.emit(format!(
        "$o = ''; switch (true) {{ case {v} == 1: $o .= 'eq1'; break; case is_array({v}): $o .= 'arr'; break; default: $o .= 'x'; }} d($o);"
    ));
    let k = ctx.int_lit();
    ctx.dump(&format!("$n > 2 ? {k} : (({v} == 0) ? 'p' : 'q')"));
}

/// try / catch / finally with returns from every part.
fn motif_try(ctx: &mut Ctx) {
    let p = ctx.p.clone();
    ctx.decl(format!("class {p}E extends Exception {{}}"));
    ctx.decl(format!("class {p}F extends {p}E {{}}"));
    let fin = ctx.rng.pick(&["echo '[fin]';", "return 'fin';", "$x++;", ""]).to_string();
    ctx.decl(format!(
        "function {p}_t(int $x) {{ try {{ if ($x > 2) {{ throw new {p}F('big', $x); }} if ($x == 0) {{ throw new {p}E('zero'); }} return 'try' . $x; }} \
         catch ({p}F $e) {{ return 'catchF:' . $e->getMessage() . $e->getCode(); }} catch ({p}E | RuntimeException $e) {{ return 'catchE:' . $e->getMessage(); }} \
         finally {{ {fin} }} }}"
    ));
    for arg in ["$n", "$n + 5", "$n - 1", "0"] {
        probe(ctx, &format!("{p}_t({arg})"));
    }
    ctx.decl(format!(
        "function {p}_t2(int $x) {{ try {{ try {{ throw new {p}E('inner'); }} finally {{ echo '[f1]'; }} }} catch ({p}E $e) {{ \
         try {{ throw new {p}F('outer', 3, $e); }} catch ({p}F $f) {{ return $f->getPrevious()->getMessage() . '>' . $f->getMessage(); }} }} return 'none'; }}"
    ));
    probe(ctx, &format!("{p}_t2($n)"));
    ctx.decl(format!(
        "function {p}_t3(int $x) {{ $r = []; foreach ([1, 2, 3] as $i) {{ try {{ if ($i == $x) {{ continue; }} $r[] = $i; }} finally {{ $r[] = -$i; }} }} return $r; }}"
    ));
    probe(ctx, &format!("{p}_t3($n + 1)"));
}

/// static and global variables.
fn motif_static(ctx: &mut Ctx) {
    let p = ctx.p.clone();
    ctx.decl(format!("function {p}_cnt() {{ static $c = 0; static $log = []; $c++; $log[] = $c * 2; return [$c, count($log)]; }}"));
    ctx.decl(format!("${p}_g = 5;"));
    ctx.decl(format!("function {p}_gl(int $x) {{ global ${p}_g; ${p}_g += $x; return ${p}_g; }}"));
    ctx.decl(format!(
        "class {p}S {{ public static int $count = 0; static function bump(): int {{ static $calls = 0; $calls++; self::$count += $calls; return self::$count; }} }}"
    ));
    for _ in 0..3 {
        ctx.dump(&format!("{p}_cnt()"));
    }
    ctx.dump(&format!("{p}_gl($n)"));
    ctx.dump(&format!("{p}_gl(2)"));
    ctx.dump(&format!("{p}S::bump()"));
    ctx.dump(&format!("{p}S::bump()"));
    ctx.dump(&format!("{p}S::$count"));
}

/// recursion over ints and nested arrays.
fn motif_recursion(ctx: &mut Ctx) {
    let p = ctx.p.clone();
    ctx.decl(format!("function {p}_fib(int $k): int {{ return $k < 2 ? $k : {p}_fib($k - 1) + {p}_fib($k - 2); }}"));
    ctx.decl(format!("function {p}_ack(int $m, int $k): int {{ if ($m == 0) return $k + 1; if ($k == 0) return {p}_ack($m - 1, 1); return {p}_ack($m - 1, {p}_ack($m, $k - 1)); }}"));
    ctx.decl(format!(
        "function {p}_depth($a): int {{ if (!is_array($a)) {{ return 0; }} $m = 0; foreach ($a as $v) {{ $m = max($m, {p}_depth($v)); }} return $m + 1; }}"
    ));
    ctx.decl(format!("function {p}_flat($a): array {{ $o = []; foreach ($a as $v) {{ if (is_array($v)) {{ $o = array_merge($o, {p}_flat($v)); }} else {{ $o[] = $v; }} }} return $o; }}"));
    ctx.dump(&format!("{p}_fib($n + 5)"));
    ctx.dump(&format!("{p}_ack(2, $n)"));
    let x = "$n";
    let _ = x;
    let lit = {
        let saved = ctx.n_var.clone();
        ctx.n_var = "$n".into();
        let s = nested(ctx, 3).replace("$x", "$n");
        ctx.n_var = saved;
        s
    };
    let v = ctx.fresh();
    ctx.emit(format!("{v} = {lit};"));
    ctx.dump(&format!("{p}_depth({v})"));
    ctx.dump(&format!("{p}_flat({v})"));
}

/// by-reference parameters.
fn motif_byref(ctx: &mut Ctx) {
    let p = ctx.p.clone();
    ctx.decl(format!("function {p}_swap(&$a, &$b): void {{ $t = $a; $a = $b; $b = $t; }}"));
    ctx.decl(format!("function {p}_push(array &$arr, $v): int {{ $arr[] = $v; return count($arr); }}"));
    ctx.decl(format!("function {p}_inc(array &$arr, string $k): void {{ $arr[$k] = ($arr[$k] ?? 0) + 1; }}"));
    ctx.decl(format!("function {p}_first(array &$arr) {{ return $arr[0] ?? null; }}"));
    ctx.emit("$p1 = $n; $p2 = 'two';");
    ctx.emit(format!("{p}_swap($p1, $p2);"));
    ctx.dump("[$p1, $p2]");
    ctx.emit("$ar = [1, 2];");
    ctx.dump(&format!("{p}_push($ar, $n)"));
    ctx.emit(format!("{p}_inc($ar, 'x'); {p}_inc($ar, 'x'); {p}_inc($ar, 'y');"));
    ctx.dump("$ar");
    ctx.emit("$copy = $ar; $copy[] = 99;");
    ctx.dump("[count($ar), count($copy)]");
    ctx.emit(format!("$m = ['in' => [1, 2]]; {p}_push($m['in'], 3);"));
    ctx.dump("$m");
    ctx.dump(&format!("{p}_first($ar)"));
}

/// foreach by value and by reference, including the dangling-reference quirk.
fn motif_foreach(ctx: &mut Ctx) {
    ctx.emit("$fa = [1, 2, 3, $n];");
    ctx.emit("foreach ($fa as $fv) { $fv *= 2; } d($fa);");
    ctx.emit("foreach ($fa as $fk => &$fv) { $fv += $fk; } d($fa);");
    ctx.emit("foreach ($fa as $fv) { } d($fa);");
    ctx.emit("unset($fv);");
    ctx.emit("$rows = [['x' => 1], ['x' => 2]]; foreach ($rows as $row) { $row['x'] = 9; $row['y'] = 1; } d($rows);");
    ctx.emit("foreach ($rows as &$row) { $row['x'] += 10; } unset($row); d($rows);");
    ctx.emit("$s = ''; foreach ($fa as $k => $v) { if ($k == 0) { $fa[] = 100; } $s .= $v . ','; } d([$s, count($fa)]);");
    ctx.emit("$s = ''; foreach ($fa as $k => &$v) { if ($k == 0) { $fa[] = 7; } $s .= $v . ','; } unset($v); d([$s, count($fa)]);");
    ctx.emit("$nested = ['a' => ['b' => [1, 2]]]; foreach ($nested['a']['b'] as $i => $x) { $nested['a']['b'][$i] = $x * 3; } d($nested);");
}

/// functions returning nested arrays that callers copy and modify.
fn motif_nested(ctx: &mut Ctx) {
    let p = ctx.p.clone();
    let lit = nested(ctx, 3);
    ctx.decl(format!("function {p}_mk(int $x): array {{ return {lit}; }}"));
    let lit2 = nested(ctx, 2);
    ctx.decl(format!("function {p}_mk2(int $x) {{ $r = {lit2}; $r['extra'] = {p}_mk($x); return $r; }}"));
    ctx.emit(format!("$r1 = {p}_mk($n);"));
    ctx.dump("$r1");
    ctx.emit("$r2 = $r1; $r2['top'] = 1; $r2[0] = 'zero';");
    ctx.dump("$r1");
    ctx.dump("$r2");
    ctx.emit(format!("$r3 = {p}_mk2($n); $r3['extra']['inj'] = [$n];"));
    ctx.dump("$r3");
    ctx.dump(&format!("{p}_mk2($n)"));
    ctx.dump(&format!("{p}_mk($n + 1) == {p}_mk($n + 1)"));
    ctx.dump(&format!("count({p}_mk($n))"));
    ctx.emit(format!("$all = []; for ($i = 0; $i < 3; $i++) {{ $all[] = {p}_mk($n + $i); }} d($all);"));
}

/// generators, if supported.
fn motif_generator(ctx: &mut Ctx) {
    let p = ctx.p.clone();
    ctx.decl(format!(
        "function {p}_gen(int $x) {{ for ($i = 0; $i < $x; $i++) {{ $got = yield $i => $i * 2; if ($got !== null) {{ yield 'got' => $got; }} }} return 99; }}"
    ));
    ctx.decl(format!("function {p}_gen2(int $x) {{ yield 1; yield from {p}_gen($x); yield 2; }}"));
    ctx.emit(format!("$s = ''; foreach ({p}_gen($n + 2) as $k => $v) {{ $s .= $k . '=' . $v . ','; }} d($s);"));
    ctx.emit(format!("$g = {p}_gen($n + 1); foreach ($g as $v) {{ }} d($g->getReturn());"));
    ctx.emit(format!("$s = ''; foreach ({p}_gen2($n + 1) as $k => $v) {{ $s .= $k . '=' . $v . ','; }} d($s);"));
    ctx.dump(&format!("iterator_to_array({p}_gen($n + 1))"));
    ctx.emit(format!("$g = {p}_gen(3); $g->current(); $r = $g->send('S'); d([$r, $g->key()]);"));
}

/// Fills the context with a flow case.
pub fn generate(ctx: &mut Ctx) {
    let motifs: [fn(&mut Ctx); 9] = [
        motif_union,
        motif_match,
        motif_try,
        motif_static,
        motif_recursion,
        motif_byref,
        motif_foreach,
        motif_nested,
        motif_generator,
    ];
    let count = 2 + ctx.rng.below(2);
    let mut chosen: Vec<usize> = Vec::new();
    while chosen.len() < count {
        let i = ctx.rng.below(motifs.len());
        if !chosen.contains(&i) {
            chosen.push(i);
        }
    }
    for i in chosen {
        motifs[i](ctx);
    }
}
