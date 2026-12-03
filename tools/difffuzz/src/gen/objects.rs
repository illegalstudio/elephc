//! Purpose:
//! Generator `objects`: small class hierarchies with typed, untyped and nullable properties, overrides,
//! interfaces, static properties and late static binding, clone, readonly, enums, `instanceof`,
//! nullsafe calls, property type coercion and objects stored in arrays.
//!
//! Called from:
//! - `gen/mod.rs` through the `GENERATORS` registry.
//!
//! Key details:
//! - Only magic-free classes are generated (no `__get`, `__call`, ...), matching the supported subset.
//! - Every probe that can throw is wrapped in `try/catch`; the exception class and message are compared.
//! - Class, enum and interface names carry the case prefix so a batch of cases never collides.

use super::Ctx;

/// Emits a probe whose exceptions are printed instead of aborting the case.
fn probe(ctx: &mut Ctx, expr: &str) {
    ctx.emit(format!("try {{ d({expr}); }} catch (Throwable $e) {{ e($e); }}"));
}

/// Hierarchy with interface, abstract base, overrides, parent calls, late static binding and statics.
fn motif_hierarchy(ctx: &mut Ctx) {
    let p = ctx.p.clone();
    let tags_ty = ctx.rng.pick(&["array", "array", ""]).to_string();
    let scale_ty = ctx.rng.pick(&["float", "float", "", "int|float"]).to_string();
    ctx.decl(format!("interface {p}I {{ function name(): string; const KIND = 'i'; }}"));
    ctx.decl(format!(
        "abstract class {p}A implements {p}I {{ public static int $made = 0; public const TAG = 'A'; \
         public function __construct(protected int $id, public ?string $label = null) {{ self::$made++; }} \
         abstract function area(): int; function name(): string {{ return static::TAG . $this->id; }} \
         function describe(): string {{ return $this->name() . ':' . $this->area() . ':' . ($this->label ?? '-'); }} \
         static function make(int $id): static {{ return new static($id); }} function who(): string {{ return self::TAG . static::TAG; }} }}"
    ));
    ctx.decl(format!(
        "class {p}B extends {p}A {{ public const TAG = 'B'; public {tags_ty} $tags = []; public $u; \
         function area(): int {{ return $this->id * 2; }} function name(): string {{ return 'B' . parent::name(); }} \
         function tag(string $t): static {{ $this->tags[] = $t; return $this; }} }}"
    ));
    ctx.decl(format!(
        "class {p}C extends {p}B {{ public const TAG = 'C'; public {scale_ty} $scale = 1.5; \
         function area(): int {{ return (int)(parent::area() * $this->scale); }} }}"
    ));
    let a = ctx.int_lit();
    ctx.emit(format!("$b = new {p}B({a}, 'lb'); $c = {p}C::make($n + 2); $objs = [$b, $c, {p}B::make($n)];"));
    probe(ctx, "$b->describe()");
    probe(ctx, "$c->describe()");
    ctx.dump(&format!("[$b->who(), $c->who(), get_class($c), $c instanceof {p}A, $c instanceof {p}I, $b instanceof {p}C, {p}A::$made, {p}C::KIND]"));
    ctx.dump("array_map(fn($o) => $o->area(), $objs)");
    ctx.dump("array_sum(array_map(fn($o) => $o->area(), $objs))");
    ctx.emit("$s = ''; foreach ($objs as $o) { $s .= $o->describe() . '|'; } d($s);");
    ctx.emit("usort($objs, fn($x, $y) => $y->area() <=> $x->area()); d(array_map(fn($o) => $o->name(), $objs));");
    ctx.dump("$b->tag('x')->tag('y')->tags");
    ctx.dump("$b->u");
    ctx.emit("$maybe = $n > 2 ? $c : null;");
    ctx.dump("$maybe?->area()");
    ctx.dump("$maybe?->label");
    ctx.dump("$maybe?->tag('q')->tags");
}

/// clone semantics: shallow copy, shared nested objects, arrays copied by value.
fn motif_clone(ctx: &mut Ctx) {
    let p = ctx.p.clone();
    ctx.decl(format!("class {p}N {{ public int $v = 1; }}"));
    ctx.decl(format!(
        "class {p}P {{ public {p}N $inner; public array $list = [1, 2]; public ?string $s = null; function __construct() {{ $this->inner = new {p}N; }} }}"
    ));
    ctx.emit(format!("$o1 = new {p}P; $o2 = clone $o1;"));
    ctx.emit("$o2->list[] = $n; $o2->s = 'c'; $o2->inner->v = 7;");
    ctx.dump("[$o1->list, $o2->list, $o1->s, $o2->s, $o1->inner->v, $o2->inner->v]");
    ctx.dump("$o1 == $o2");
    ctx.dump("$o1->inner === $o2->inner");
    ctx.emit("$o3 = $o1; $o3->s = 'alias'; d($o1->s);");
    ctx.emit("$arr = [$o1]; $arr2 = $arr; $arr2[0]->s = 'viaarr'; d($o1->s); $arr2[] = $o2; d([count($arr), count($arr2)]);");
    ctx.emit("$arr3 = [clone $o1]; $arr3[0]->s = 'cloned'; d([$o1->s, $arr3[0]->s]);");
    ctx.dump("var_export($o2->list, true)");
}

/// readonly properties and `with`-style copies.
fn motif_readonly(ctx: &mut Ctx) {
    let p = ctx.p.clone();
    ctx.decl(format!(
        "final class {p}R {{ public function __construct(public readonly int $a, public readonly array $arr = [], public readonly ?string $s = null) {{}} \
         function with(int $a): static {{ return new static($a, $this->arr, $this->s); }} }}"
    ));
    ctx.emit(format!("$r = new {p}R($n, [1, 2], 'z');"));
    probe(ctx, "$r->a = 5");
    probe(ctx, "$r->arr[] = 3");
    probe(ctx, "$r->with(10)->a + $r->a");
    ctx.dump("[$r->a, $r->arr, $r->s]");
    probe(ctx, "(clone $r)->a");
    probe(ctx, "isset($r->s)");
    probe(ctx, "isset($r->nope)");
    ctx.decl(format!("class {p}L {{ public readonly int $x; function init(int $v): void {{ $this->x = $v; }} }}"));
    ctx.emit(format!("$l = new {p}L;"));
    probe(ctx, "$l->x");
    ctx.emit("$l->init($n);");
    probe(ctx, "$l->x");
    probe(ctx, "$l->init(5)");
}

/// enums: backed and pure, cases(), from/tryFrom, methods, constants, match.
fn motif_enum(ctx: &mut Ctx) {
    let p = ctx.p.clone();
    ctx.decl(format!(
        "enum {p}Suit: string {{ case H = 'h'; case S = 's'; case D = 'd'; const Wild = self::S; \
         function label(): string {{ return ucfirst($this->name) . $this->value; }} \
         static function fromChar(string $c): self {{ return self::from($c); }} \
         function color(): string {{ return match($this) {{ self::H, self::D => 'red', self::S => 'black' }}; }} }}"
    ));
    ctx.decl(format!("enum {p}Lvl: int {{ case Low = 1; case Mid = 5; case High = 10; function next(): ?self {{ return self::tryFrom($this->value + 4); }} }}"));
    ctx.decl(format!("interface {p}HasId {{ function id(): int; }}"));
    ctx.decl(format!("enum {p}Pure implements {p}HasId {{ case One; case Two; function id(): int {{ return $this === self::One ? 1 : 2; }} }}"));
    ctx.dump(&format!("{p}Suit::cases()"));
    ctx.dump(&format!("array_map(fn($c) => $c->label(), {p}Suit::cases())"));
    ctx.dump(&format!("{p}Suit::from('h')"));
    ctx.dump(&format!("{p}Suit::tryFrom('z')"));
    probe(ctx, &format!("{p}Suit::from('z')"));
    probe(ctx, &format!("{p}Suit::fromChar($n > 2 ? 's' : 'd')->color()"));
    ctx.dump(&format!("{p}Suit::Wild === {p}Suit::S"));
    ctx.dump(&format!("{p}Suit::H instanceof {p}Suit"));
    ctx.dump(&format!("{p}Suit::H == {p}Suit::S"));
    ctx.dump(&format!("{p}Lvl::from(5)->next()"));
    ctx.dump(&format!("{p}Lvl::High->next()"));
    probe(ctx, &format!("{p}Lvl::from($n + 99)"));
    ctx.dump(&format!("[{p}Pure::One->id(), {p}Pure::Two->id(), {p}Pure::One instanceof {p}HasId, {p}Pure::Two->name]"));
    ctx.emit(format!("$e = $n > 2 ? {p}Suit::H : {p}Suit::D;"));
    ctx.dump("[$e->value, $e->name, $e->label()]");
    ctx.dump("in_array($e, [$e], true)");
    ctx.dump("json_encode($e)");
}

/// static properties and late static binding across inheritance.
fn motif_static(ctx: &mut Ctx) {
    let p = ctx.p.clone();
    ctx.decl(format!(
        "class {p}SP {{ public static array $reg = []; public static $n = 0; public const C = 'P'; \
         static function add($x): int {{ static::$reg[] = $x; static::$n++; return count(static::$reg); }} \
         static function create(): static {{ return new static; }} function k(): string {{ return static::C . self::C; }} }}"
    ));
    ctx.decl(format!("class {p}SQ extends {p}SP {{ public const C = 'Q'; }}"));
    ctx.decl(format!("class {p}SR extends {p}SP {{ public static array $reg = []; public const C = 'R'; }}"));
    ctx.emit(format!("{p}SQ::add($n); {p}SP::add(2); {p}SR::add(3); {p}SR::add(4);"));
    ctx.dump(&format!("[{p}SP::$reg, {p}SQ::$reg, {p}SR::$reg, {p}SP::$n, {p}SQ::$n, {p}SR::$n]"));
    ctx.dump(&format!("[get_class({p}SQ::create()), {p}SQ::create()->k(), {p}SR::create()->k(), {p}SP::create()->k()]"));
    ctx.emit(format!("{p}SP::$reg[] = 'direct'; $name = '{p}SQ'; d([count({p}SQ::$reg), $name::C, (new $name)->k()]);"));
}

/// property type coercion and failures.
fn motif_coercion(ctx: &mut Ctx) {
    let p = ctx.p.clone();
    ctx.decl(format!(
        "class {p}T {{ public int $i = 0; public float $f = 0.0; public ?string $s = null; public bool $b = false; public array $a = []; public int|string $u = 0; public $any; }}"
    ));
    ctx.emit(format!("$t = new {p}T;"));
    for (prop, val) in [
        ("i", "'5'"), ("i", "5.0"), ("i", "'abc'"), ("i", "true"), ("i", "null"), ("f", "3"), ("f", "'2.5'"),
        ("s", "12"), ("s", "1.5"), ("s", "false"), ("b", "'x'"), ("b", "0"), ("a", "'x'"), ("u", "1.0"), ("u", "'7'"), ("u", "true"), ("any", "[1]"),
    ] {
        ctx.emit(format!("try {{ $t->{prop} = {val}; d($t->{prop}); }} catch (Throwable $e) {{ e($e); }}"));
    }
    ctx.dump("$t");
    ctx.emit("$t->i = $n; $t->i += 2; $t->i++; $t->f += 1; $t->s = 'x'; $t->s .= $n; d([$t->i, $t->f, $t->s]);");
    ctx.emit("$t->a['k'] = 1; $t->a[] = 2; $c2 = $t->a; $c2[] = 3; d([$t->a, $c2]);");
}

/// objects stored in arrays and compared.
fn motif_array_objects(ctx: &mut Ctx) {
    let p = ctx.p.clone();
    ctx.decl(format!("class {p}V {{ public function __construct(public int $v = 0, public ?{p}V $next = null) {{}} function inc(): static {{ $this->v++; return $this; }} }}"));
    ctx.emit(format!("$list = [new {p}V(1), new {p}V(2, new {p}V(3))];"));
    ctx.emit("foreach ($list as $o) { $o->v += 10; } d([$list[0]->v, $list[1]->v, $list[1]->next->v]);");
    ctx.emit(format!("$copy = $list; $copy[0]->inc(); $copy[] = new {p}V(9); d([count($list), count($copy), $list[0]->v]);"));
    ctx.dump(&format!("$list[0] == new {p}V(12)"));
    ctx.dump("$list[0] === $copy[0]");
    ctx.dump("in_array($list[1], $copy, true)");
    ctx.dump("array_map(fn($o) => $o->v, $copy)");
    ctx.dump("$list[1]->next?->next?->v");
    ctx.emit("$byid = []; foreach ($copy as $i => $o) { $byid['k' . $i] = $o; } $byid['k0']->v = 100; d($list[0]->v);");
    ctx.emit("$m = array_filter($copy, fn($o) => $o->v > 10); d(array_keys($m));");
}

/// Fills the context with an objects case.
pub fn generate(ctx: &mut Ctx) {
    let motifs: [fn(&mut Ctx); 7] =
        [motif_hierarchy, motif_clone, motif_readonly, motif_enum, motif_static, motif_coercion, motif_array_objects];
    let count = 1 + ctx.rng.below(2);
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
