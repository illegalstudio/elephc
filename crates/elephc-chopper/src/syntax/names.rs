//! Purpose:
//! Defines canonical PHP name handling and generated symbol naming helpers.
//! Centralizes fully-qualified names, case-folded lookup keys, and assembly-safe mangling.
//!
//! Called from:
//! - `crate::syntax::parser`, `crate::resolver`, `crate::name_resolver`, and codegen metadata passes.
//!
//! Key details:
//! - PHP symbol lookup and emitted assembly labels depend on these transformations staying stable.
//! - Composite symbols (class + member, function + static local, …) must be built with
//!   `join_symbol_fragments()`/`join_php_symbol()`. Joining mangled fragments with a bare `_`
//!   is ambiguous because mangled fragments contain `_`, which silently merged unrelated PHP
//!   declarations onto one storage cell.

/// Prefix reserved for pointer targets that are C widths rather than class names.
pub const POINTER_WIDTH_PREFIX: &str = "\0elephc-pointer-width:";

/// Encodes a width target without colliding with a PHP class name.
pub fn pointer_width_tag(width: &str) -> String {
    format!("{}{}", POINTER_WIDTH_PREFIX, width)
}

/// Converts a resolved pointer target spelling to its non-colliding internal tag.
pub fn resolved_pointer_target_tag(target: &str) -> String {
    if let Some(inner) = target.strip_prefix("ptr<").and_then(|s| s.strip_suffix('>')) {
        return format!("ptr<{}>", resolved_pointer_target_tag(inner));
    }
    if let Some(rooted) = target.strip_prefix('\\') {
        return rooted.to_string();
    }
    if crate::syntax::parser::ast::is_c_width_type_name(target) {
        return pointer_width_tag(target);
    }
    target.to_string()
}

/// Renders internal width tags with their source spelling.
pub fn display_pointer_target(target: &str) -> String {
    target.replace(POINTER_WIDTH_PREFIX, "")
}

/// Returns the innermost target named by a nested pointer type.
pub fn pointer_target_leaf(mut target: &str) -> &str {
    while let Some(inner) = target.strip_prefix("ptr<").and_then(|s| s.strip_suffix('>')) {
        target = inner;
    }
    target
}

/// Reconstructs the leaf class name stored inside a nested pointer target.
pub fn pointer_target_leaf_name(name: &Name) -> Name {
    let leaf = pointer_target_leaf(name.as_str());
    if leaf == name.as_str() {
        return name.clone();
    }
    let (kind, bare) = match leaf.strip_prefix('\\') {
        Some(bare) => (NameKind::FullyQualified, bare),
        None => (NameKind::Qualified, leaf),
    };
    Name::from_parts(kind, bare.split('\\').map(str::to_string).collect())
}

/// Encodes a canonical class name as PHP literal text without confusing private-use characters.
pub fn class_name_literal(name: &str) -> String {
    let mut literal = String::new();
    for character in name.trim_start_matches('\\').chars() {
        elephc_builtin_contract::string_literal::push_literal_char(character, &mut literal);
    }
    literal
}

/// Recovers the UTF-8 spelling of a symbol referenced through a PHP string literal.
pub fn literal_symbol_name(value: &str) -> Option<String> {
    String::from_utf8(elephc_builtin_contract::string_literal::literal_bytes(value)).ok()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
/// Kind of PHP name based on how it was written in source.
///
/// - `Unqualified`: single identifier with no namespace separator (e.g., `Foo`)
/// - `Qualified`: contains a namespace separator but is not root-anchored (e.g., `Namespace\Foo`)
/// - `FullyQualified`: begins with a root separator (e.g., `\Namespace\Foo`)
pub enum NameKind {
    Unqualified,
    Qualified,
    FullyQualified,
}

/// Compiler-private call name used after the resolver preserves a runtime include.
pub const DYNAMIC_INCLUDE_FUNCTION: &str = "__elephc_dynamic_include";

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
/// PHP name with resolution context stored alongside its text parts.
///
/// `parts` holds the raw identifier segments (e.g., `["Namespace", "Foo"]`).
/// `text` holds the canonical backslash-joined form used for lookup and symbol emission.
pub struct Name {
    pub kind: NameKind,
    pub parts: Vec<String>,
    text: String,
    /// Whether an unqualified local call may try its global basename after autoloading and folding.
    /// Explicitly qualified names and imported function aliases never carry this fallback.
    /// Keep this flag in the existing alignment padding: names are embedded in large AST builders.
    function_fallback: bool,
}

impl Name {
    /// Constructs an unqualified name from a single identifier.
    ///
    /// Sets `kind` to `NameKind::Unqualified` and `parts` to a single-element vector.
    pub fn unqualified(name: impl Into<String>) -> Self {
        Self {
            kind: NameKind::Unqualified,
            parts: vec![name.into()],
            text: String::new(),
            function_fallback: false,
        }
        .with_text()
    }

    /// Constructs a name from a list of namespace parts.
    ///
    /// Infers `NameKind::Unqualified` when `parts.len() <= 1`, otherwise `NameKind::Qualified`.
    pub fn qualified(parts: Vec<String>) -> Self {
        let kind = if parts.len() <= 1 {
            NameKind::Unqualified
        } else {
            NameKind::Qualified
        };
        Self {
            kind,
            parts,
            text: String::new(),
            function_fallback: false,
        }
        .with_text()
    }

    /// Constructs a name from explicit kind and parts.
    ///
    /// Downgrades `NameKind::Qualified` to `NameKind::Unqualified` when `parts.len() <= 1`.
    pub fn from_parts(kind: NameKind, parts: Vec<String>) -> Self {
        let kind = if parts.len() <= 1 && kind == NameKind::Qualified {
            NameKind::Unqualified
        } else {
            kind
        };
        Self {
            kind,
            parts,
            text: String::new(),
            function_fallback: false,
        }
        .with_text()
    }

    /// Returns this name with type ARGUMENTS appended to its last part: `identity` -> `identity<int>`.
    ///
    /// The instantiated name is this compiler's encoding for an instantiation — `Box<int>` is a
    /// real class name, not a decoration — so a call site that writes its type arguments encodes
    /// them the same way, and one spelling serves the parser, the checker and every diagnostic.
    /// The namespace parts are untouched: `App\identity<int>` keeps resolving as `App\identity`
    /// would.
    pub fn with_type_arguments(self, args: &[crate::syntax::parser::ast::TypeExpr]) -> Self {
        self.with_rendered_type_arguments(args, crate::syntax::generics::describe_type)
    }

    /// Appends unresolved source arguments, retaining explicit roots until name resolution.
    pub fn with_written_type_arguments(self, args: &[crate::syntax::parser::ast::TypeExpr]) -> Self {
        self.with_rendered_type_arguments(args, crate::syntax::generics::describe_written_type)
    }

    /// Appends type arguments with the selected source or canonical spelling policy.
    fn with_rendered_type_arguments(
        self, args: &[crate::syntax::parser::ast::TypeExpr],
        render: fn(&crate::syntax::parser::ast::TypeExpr) -> String,
    ) -> Self {
        if args.is_empty() {
            return self;
        }
        let rendered = args
            .iter()
            .map(render)
            .collect::<Vec<_>>()
            .join(", ");
        let mut parts = self.parts;
        if let Some(last) = parts.last_mut() {
            *last = format!("{}<{}>", last, rendered);
        }
        Self {
            kind: self.kind,
            parts,
            text: String::new(),
            function_fallback: self.function_fallback,
        }
        .with_text()
    }

    /// Builds the canonical text representation by joining parts with backslashes.
    ///
    /// Called internally after construction to populate `self.text` from `self.parts`.
    fn with_text(mut self) -> Self {
        self.text = self.parts.join("\\");
        self
    }

    /// Returns the canonical backslash-joined text representation.
    ///
    /// Result matches the string used for `php_symbol_key` and symbol emission.
    pub fn as_canonical(&self) -> String {
        self.text.clone()
    }

    /// Returns a borrowed slice of the canonical text representation.
    pub fn as_str(&self) -> &str {
        &self.text
    }

    /// Records the PHP global fallback without changing this name's canonical local binding.
    pub fn with_function_fallback(mut self) -> Self {
        self.function_fallback = true;
        self
    }

    /// Returns the global candidate retained until autoloading and polyfill pruning finish.
    pub fn function_fallback(&self) -> Option<&str> {
        self.function_fallback.then(|| self.last_segment()).flatten()
    }

    /// Returns `true` if the name is `NameKind::Unqualified`.
    pub fn is_unqualified(&self) -> bool {
        self.kind == NameKind::Unqualified
    }

    /// Returns `true` if the name is `NameKind::FullyQualified` (begins with `\`).
    pub fn is_fully_qualified(&self) -> bool {
        self.kind == NameKind::FullyQualified
    }

    /// Returns the final identifier segment, or `None` if `parts` is empty.
    ///
    /// For `FullyQualified` names this is the short name without any namespace prefix.
    pub fn last_segment(&self) -> Option<&str> {
        self.parts.last().map(String::as_str)
    }
}

impl std::fmt::Display for Name {
    /// Formats this value for display or debug output.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl std::ops::Deref for Name {
    type Target = str;

    /// Returns the borrowed target for deref coercions.
    fn deref(&self) -> &Self::Target {
        self.as_str()
    }
}

impl PartialEq<str> for Name {
    /// Compares this value with another value for equality.
    fn eq(&self, other: &str) -> bool {
        self.as_str() == other
    }
}

impl PartialEq<&str> for Name {
    /// Compares this value with another value for equality.
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == *other
    }
}

impl PartialEq<String> for Name {
    /// Compares this value with another value for equality.
    fn eq(&self, other: &String) -> bool {
        self.as_str() == other
    }
}

impl From<&str> for Name {
    /// Converts the input value into this type.
    fn from(value: &str) -> Self {
        Name::unqualified(value)
    }
}

impl From<String> for Name {
    /// Converts the input value into this type.
    fn from(value: String) -> Self {
        Name::unqualified(value)
    }
}

/// Returns the canonical declaration name for a namespaced symbol.
///
/// If `namespace` is provided and non-empty, returns `"namespace\local_name"`;
/// otherwise returns just `local_name`. Used for matching declarations to their
/// canonical PHP symbol keys.
pub fn canonical_name_for_decl(namespace: Option<&str>, local_name: &str) -> String {
    if let Some(namespace) = namespace {
        if !namespace.is_empty() {
            return format!("{}\\{}", namespace, local_name);
        }
    }
    local_name.to_string()
}

/// The `#`-separated tag that marks a compiler-generated frame or parser temporary.
///
/// Kept apart from [`GENERATED_LOCAL_MARKER`] so the predicate below can recognise the tag in
/// any `#` segment, not only the last one.
const GENERATED_LOCAL_TAG: &str = "gen";

/// Suffix appended to every local name the compiler synthesizes for its own bookkeeping.
///
/// A PHP variable name is `[A-Za-z_\x80-\xff][A-Za-z0-9_\x80-\xff]*`, so `#` cannot appear in
/// any name a program can write: the marker is unforgeable from source. That is the whole point.
/// A prefix convention such as `__elephc_` is NOT unforgeable, and hiding on it would make a
/// perfectly legal user variable such as `$__elephc_func_arg_value` disappear from
/// `get_defined_vars()` and from eval scope synchronization.
///
/// The same `#` discipline already backs the `name#cow` parameter shadows that
/// `LoweringContext::privatize_container_param` mints, so a generated local that is later
/// privatized reads `stem#gen#cow`. [`is_generated_local_name`] therefore looks for the tag in
/// every `#` segment rather than only at the end.
///
/// Marking the NAME leaves `LocalKind` alone: a generated temporary stays a `PhpLocal` and keeps
/// exactly the ownership, initialization and store behaviour it has today.
pub const GENERATED_LOCAL_MARKER: &str = "#gen";

/// Returns the storage name of a compiler-generated frame or parser temporary.
pub fn generated_local_name(stem: &str) -> String {
    format!("{stem}{GENERATED_LOCAL_MARKER}")
}

/// Returns whether a local's storage name was synthesized by the compiler.
///
/// This is the ONE predicate every PHP-visible variable enumeration consults, so AOT
/// `get_defined_vars()` and eval scope flush/reload cannot drift apart about which locals exist.
pub fn is_generated_local_name(name: &str) -> bool {
    name.split('#')
        .skip(1)
        .any(|segment| segment == GENERATED_LOCAL_TAG)
}

/// Storage name of the hidden late-static-binding argument every static method receives.
///
/// The slot holds the id of the class the call was made THROUGH, which is what `static::`,
/// `get_called_class()` and a late-static callback read. It is an ABI slot, not a PHP variable:
/// `get_defined_vars()` inside a static method must not report it, and an eval fragment must not
/// be able to name it and overwrite the frame's late-static-binding state. Marking the name is
/// enough for both, because the one shared predicate above is what every PHP-visible enumeration
/// consults; the parameter keeps its position, its `Int` type and its calling convention.
///
/// Spelled as a literal because a `const` cannot call [`generated_local_name`]. The unit tests at
/// the bottom of this module pin the two spellings in step, and this is the single definition
/// every EIR producer and every backend exact-name lookup shares, so they cannot drift apart.
pub const CALLED_CLASS_ID_LOCAL: &str = "__elephc_called_class_id#gen";

/// Storage name of the hidden capture that carries a closure's RUNTIME-bound scope.
///
/// `Closure::bind()` / `bindTo()` accept a scope that is only a string or object at run time, and
/// the compiled body cannot be cloned per class. A closure whose body addresses properties by a
/// runtime name therefore captures one extra `Int`: `0` means "no runtime scope was bound, use the
/// lexical one", any other value is the bound class id plus one. `__rt_closure_set_scope` writes it
/// into a freshly bound descriptor and the property-access gate in
/// `crate::codegen::lower_inst::objects::closure_scope_gate` reads it. Always the LAST capture, and
/// marked generated so `get_defined_vars()` and eval scope synchronization never see it.
///
/// Spelled as a literal like [`CALLED_CLASS_ID_LOCAL`]; the unit test below pins the spelling, and
/// `__rt_closure_set_scope` matches the name's bytes, so the two must change together.
pub const CLOSURE_SCOPE_LOCAL: &str = "__elephc_closure_scope#gen";

/// Name prefix of the shared outlined property-write helpers (`crate::ir_lower::erased_writes`).
pub const ERASED_WRITE_HELPER_PREFIX: &str = "__eir_erased_write@";

/// Hidden `Int` local of an outlined property-write helper holding the call site its caller
/// published (`_php_site`) when the helper was entered.
///
/// The helper's own instructions carry compiler-built spans and so publish nothing; a diagnostic
/// they raise names the published site. User code the helper runs in between (`__get`, an
/// `offsetSet()`, an error handler) publishes its own lines, so the helper puts the saved site
/// back before each instruction that can warn or enter user code. Marked generated like the
/// other hidden locals.
pub const ERASED_WRITE_SITE_LOCAL: &str = "__elephc_erased_write_site#gen";

/// Hidden `Int` parameter of an outlined property-write helper of a program that can run eval: the
/// caller's class id plus one (zero for the helper's own scope), read ONLY where a calling scope
/// is handed to the interpreter (`emit_effective_scope_name`). Everything compiled resolves from
/// the helper's lexical scope, which is shared by every scope that sees the name alike.
pub const ERASED_WRITE_SCOPE_LOCAL: &str = "__elephc_erased_write_scope#gen";

/// Storage name of the eval scope handle threaded into a scope-aware AOT eval fragment.
///
/// A literal `eval()` whose fragment writes a caller variable is lowered as its own EIR function
/// that receives the caller's scope handle by value and reads and writes selected names through
/// it. The handle is a pointer-sized bookkeeping argument, so it carries the marker and stays out
/// of `get_defined_vars()` inside the fragment.
///
/// The marker also removes an accidental collision: the unmarked spelling was byte-identical to
/// the `LocalKind::EvalScope` barrier local that `crate::ir_lower::context` declares for a
/// function that CONTAINS an eval. Those are two different things with two different kinds, and
/// only this one is a by-value parameter.
pub const EVAL_AOT_SCOPE_LOCAL: &str = "__eir_eval_scope#gen";

/// Readable stem shared by every synthetic place temporary minted during lowering.
///
/// Kept public so the lowering that recognises such a temporary by prefix and the lowering that
/// mints one agree on a single spelling.
pub const SYNTHETIC_PLACE_LOCAL_STEM: &str = "__eir_place";

/// Returns the storage name of the `index`-th synthetic place temporary.
///
/// A place rewrite desugars `f($obj->items, ...)` into `$tmp = <place>; f($tmp, ...);
/// <place> = $tmp;`, where `$tmp` is an ordinary `LocalKind::PhpLocal` so the store retains and
/// function-exit cleanup releases. Only the NAME is marked: the ownership, initialization and
/// store behaviour of the slot are exactly those of the user-written assignment it stands in for.
pub fn synthetic_place_local_name(index: usize) -> String {
    generated_local_name(&format!("{SYNTHETIC_PLACE_LOCAL_STEM}{index}"))
}

/// Returns the lowercase ASCII key used for PHP symbol lookup.
///
/// PHP symbol lookups are case-insensitive; this produces the normalized key
/// for `php_symbol_key` lookups against the symbol table.
pub fn php_symbol_key(name: &str) -> String {
    name.to_ascii_lowercase()
}

/// Whether `name` starts with `__elephc` in any case: the compiler's internal helper classes.
///
/// `php_symbol_key(name).starts_with("__elephc")`, without lowercasing the whole name into a
/// fresh string: six registries asked it of every class, each allocating.
pub fn has_internal_elephc_prefix(name: &str) -> bool {
    const PREFIX: &[u8] = b"__elephc";
    name.as_bytes()
        .get(..PREFIX.len())
        .is_some_and(|head| head.eq_ignore_ascii_case(PREFIX))
}

/// Returns an assembly-safe mangled form of a fully-qualified name.
///
/// ASCII letters and digits are preserved; `_` → `_u_` and `\` → `_N_`. Any other
/// character (including the non-ASCII bytes PHP permits in identifiers) is escaped as
/// one `_xNN_` group per UTF-8 byte. The `_x` prefix cannot collide with the `_u_`/`_N_`
/// escapes, so the mapping stays injective. Total by construction — never panics — so
/// an unusual symbol name can never crash the compiler.
pub fn mangle_fqn(name: &str) -> String {
    let mut mangled = String::new();
    for ch in name.chars() {
        match ch {
            'A'..='Z' | 'a'..='z' | '0'..='9' => mangled.push(ch),
            '_' => mangled.push_str("_u_"),
            '\\' => mangled.push_str("_N_"),
            other => {
                let mut buf = [0u8; 4];
                for byte in other.encode_utf8(&mut buf).bytes() {
                    mangled.push_str(&format!("_x{:02x}_", byte));
                }
            }
        }
    }
    mangled
}

/// Separator inserted between a symbol prefix and mangled fragments when at least one
/// fragment carries a `mangle_fqn()` escape.
///
/// A `mangle_fqn()` result is a concatenation of single alphanumerics and the escape groups
/// `_u_`, `_N_` and `_xNN_`. Every escape opens and closes with exactly one `_` and has a
/// non-empty body, so the longest run of consecutive underscores a mangled fragment can
/// contain is two (the closing `_` of one escape followed by the opening `_` of the next),
/// and a mangled fragment can neither start nor end with `__`. Three underscores therefore
/// never occur inside a mangled fragment, which makes them usable as a boundary marker.
const ESCAPED_FRAGMENT_SEPARATOR: &str = "___";

/// Separator inserted between a symbol prefix and mangled fragments when every fragment is a
/// plain alphanumeric run. Keeps the common `_method_Foo_bar` symbol shape readable.
const COMPACT_FRAGMENT_SEPARATOR: &str = "_";

/// Returns `true` when a mangled fragment is a non-empty run of ASCII alphanumerics.
///
/// Such fragments contain no `_` at all, so a single-underscore separator between them is
/// unambiguous. Any fragment that went through a `mangle_fqn()` escape fails this test.
fn is_compact_fragment(fragment: &str) -> bool {
    !fragment.is_empty() && fragment.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

/// Joins a fixed symbol prefix with already-mangled fragments so that the result is injective
/// in the fragment tuple.
///
/// `prefix` must be a compile-time literal without a trailing separator (e.g. `"_method"`);
/// `fragments` must be `mangle_fqn()` results or decimal numbers. Two separator regimes are
/// used and they can never be confused with one another:
///
/// - every fragment alphanumeric → `prefix_f1_f2`. The joined tail then contains exactly one
///   `_` per fragment and no run of two, so splitting on `_` recovers the tuple.
/// - otherwise → `prefix___f1___f2`. Fragments contain no `___`, so the runs of three or more
///   underscores mark exactly the boundaries. A boundary run has length 3 to 5 (a fragment
///   contributes at most one adjacent `_`), and the split is still unique because no
///   `mangle_fqn()` result stays valid when a trailing `_` is added or removed: an escape's
///   closing `_` cannot be dropped and a dangling `_` cannot be appended.
///
/// The two regimes are distinguished by the run length alone (the compact form never contains
/// two adjacent underscores in the joined tail, the escaped form always contains at least three).
pub fn join_symbol_fragments(prefix: &str, fragments: &[&str]) -> String {
    let separator = if fragments.iter().all(|fragment| is_compact_fragment(fragment)) {
        COMPACT_FRAGMENT_SEPARATOR
    } else {
        ESCAPED_FRAGMENT_SEPARATOR
    };
    let mut symbol = String::from(prefix);
    for fragment in fragments {
        symbol.push_str(separator);
        symbol.push_str(fragment);
    }
    symbol
}

/// Returns the byte length of the `mangle_fqn()` escape at the start of `bytes`, if any.
///
/// The escapes are `_u_`, `_N_` and `_xNN_` with two lowercase hex digits; their second byte
/// is never `_`, which is what separates them from a `join_symbol_fragments()` boundary.
fn mangled_escape_len(bytes: &[u8]) -> Option<usize> {
    match bytes {
        [b'_', b'u' | b'N', b'_', ..] => Some(3),
        [b'_', b'x', high, low, b'_', ..]
            if is_lower_hex_digit(*high) && is_lower_hex_digit(*low) =>
        {
            Some(5)
        }
        _ => None,
    }
}

/// Returns `true` for the digits `mangle_fqn()` spells a byte with (`{:02x}`).
fn is_lower_hex_digit(byte: u8) -> bool {
    byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)
}

/// Returns the PHP name a `mangle_fqn()` result spells, or `None` when `mangled` is not one.
///
/// The exact inverse of `mangle_fqn()`: `_u_` → `_`, `_N_` → `\`, and each `_xNN_` group
/// back to the UTF-8 byte it escapes.
pub fn demangle_fqn(mangled: &str) -> Option<String> {
    let bytes = mangled.as_bytes();
    let mut name = Vec::with_capacity(bytes.len());
    let mut position = 0;
    while position < bytes.len() {
        let byte = bytes[position];
        if byte.is_ascii_alphanumeric() {
            name.push(byte);
            position += 1;
            continue;
        }
        let length = mangled_escape_len(&bytes[position..])?;
        name.push(match bytes[position + 1] {
            b'u' => b'_',
            b'N' => b'\\',
            _ => u8::from_str_radix(&mangled[position + 2..position + 4], 16).ok()?,
        });
        position += length;
    }
    String::from_utf8(name).ok()
}

/// Splits the text that follows a symbol prefix back into the fragments
/// `join_symbol_fragments()` joined, or `None` when `tail` is not such a join.
///
/// A tail opening with `___` is the escaped regime: each fragment is read token by token
/// (alphanumerics and `mangle_fqn()` escapes), and a `_` that cannot open an escape ends the
/// fragment, where exactly `___` must follow. Otherwise the tail is the compact regime, one
/// `_` before each alphanumeric fragment.
pub fn split_symbol_fragments(tail: &str) -> Option<Vec<&str>> {
    if !tail.starts_with(ESCAPED_FRAGMENT_SEPARATOR) {
        let fragments: Vec<&str> = tail.strip_prefix(COMPACT_FRAGMENT_SEPARATOR)?.split('_').collect();
        return fragments.iter().all(|fragment| is_compact_fragment(fragment)).then_some(fragments);
    }
    let bytes = tail.as_bytes();
    let mut fragments = Vec::new();
    let mut position = ESCAPED_FRAGMENT_SEPARATOR.len();
    loop {
        let start = position;
        while position < bytes.len() {
            if bytes[position].is_ascii_alphanumeric() {
                position += 1;
            } else if let Some(length) = mangled_escape_len(&bytes[position..]) {
                position += length;
            } else {
                break;
            }
        }
        if position == start {
            return None;
        }
        fragments.push(&tail[start..position]);
        if position == bytes.len() {
            return Some(fragments);
        }
        if !tail[position..].starts_with(ESCAPED_FRAGMENT_SEPARATOR) {
            return None;
        }
        position += ESCAPED_FRAGMENT_SEPARATOR.len();
    }
}

/// Mangles each raw PHP name and joins them onto `prefix` with `join_symbol_fragments()`.
///
/// This is the only supported way to build a symbol or label out of more than one PHP name.
pub fn join_php_symbol(prefix: &str, names: &[&str]) -> String {
    let mangled: Vec<String> = names.iter().map(|name| mangle_fqn(name)).collect();
    let fragments: Vec<&str> = mangled.iter().map(String::as_str).collect();
    join_symbol_fragments(prefix, &fragments)
}

/// Converts an arbitrary PHP-derived name into a decorative assembly-label fragment.
///
/// Every non-alphanumeric byte collapses to `_`, so this is deliberately **not** injective:
/// `a_b` and `aéb` produce the same fragment. It may only be used for the human-readable part
/// of a label whose uniqueness is already guaranteed by a separate unique numeric id (see
/// `crate::codegen::context::FunctionContext::next_label()`). Any label that must be unique on
/// its own has to be built with `join_php_symbol()` instead.
pub fn label_fragment(value: &str) -> String {
    value
        .chars()
        .map(|ch| if ch.is_ascii_alphanumeric() { ch } else { '_' })
        .collect()
}

#[cfg(test)]
mod mangle_tests {
    use super::*;

    /// Verifies the existing `_u_`/`_N_` escapes for underscore and namespace separator
    /// are preserved unchanged by the mangling.
    #[test]
    fn mangle_fqn_preserves_existing_escapes() {
        assert_eq!(mangle_fqn("foo"), "foo");
        assert_eq!(mangle_fqn("foo_bar"), "foo_u_bar");
        assert_eq!(mangle_fqn("A\\B"), "A_N_B");
    }

    /// Verifies a non-ASCII identifier (legal in PHP) mangles into a valid assembly label
    /// instead of panicking, so unsupported characters can never crash the compiler.
    #[test]
    fn mangle_fqn_escapes_non_ascii_without_panicking() {
        let mangled = mangle_fqn("价格");
        assert!(
            mangled.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'),
            "mangled name must be an assembler-safe label, got {mangled}"
        );
    }

    /// Verifies `demangle_fqn()` inverts `mangle_fqn()` for every escape kind, and refuses
    /// text no `mangle_fqn()` call produces.
    #[test]
    fn demangle_fqn_inverts_mangle_fqn() {
        for name in [
            "", "foo", "foo_bar", "A\\B", "App\\My_Class", "__construct", "_", "___", "价格",
            "App\\Éngine", "a_\\_b", "_x5f_", "_u_", "12",
        ] {
            assert_eq!(demangle_fqn(&mangle_fqn(name)).as_deref(), Some(name), "{name:?}");
        }
        for text in ["_", "a_b", "_u", "_x5F_", "_xg0_", "a-b", "__", "_N"] {
            assert_eq!(demangle_fqn(text), None, "{text:?}");
        }
    }

    /// Verifies `split_symbol_fragments()` recovers the joined fragments in both separator
    /// regimes, over the same adversarial names the injectivity tests use.
    #[test]
    fn split_symbol_fragments_inverts_the_joiner() {
        let names = [
            "a", "b", "a_", "_a", "a_b", "a__b", "a_u", "u_b", "_", "__", "___", "_S_", "_u_",
            "_N_", "A\\b", "a\\b", "aéb", "a_é", "é", "x_init", "init", "prop", "local", "1",
            "12", "价格", "a价", "_x5f_", "\\_",
        ];
        for left in names {
            for right in names {
                let mangled = [mangle_fqn(left), mangle_fqn(right)];
                let fragments = [mangled[0].as_str(), mangled[1].as_str()];
                let symbol = join_symbol_fragments("_k", &fragments);
                let tail = symbol.strip_prefix("_k").expect("the joiner keeps the prefix");
                assert_eq!(
                    split_symbol_fragments(tail),
                    Some(fragments.to_vec()),
                    "{symbol:?}"
                );
            }
        }
        for tail in ["", "_", "__a", "___", "___a__b", "___a____", "_a__b", "_a_", "___a___"] {
            assert_eq!(split_symbol_fragments(tail), None, "{tail:?}");
        }
    }

    /// Verifies distinct names mangle to distinct labels, so escaping does not collapse
    /// different symbols onto the same assembly label.
    #[test]
    fn mangle_fqn_distinguishes_distinct_names() {
        assert_ne!(mangle_fqn("价"), mangle_fqn("格"));
        assert_ne!(mangle_fqn("价"), mangle_fqn("a"));
        assert_ne!(mangle_fqn("a_b"), mangle_fqn("a\\b"));
    }

    /// Verifies the documented separator invariant the joiner relies on: no `mangle_fqn()`
    /// result ever contains three consecutive underscores, and none starts or ends with two.
    #[test]
    fn mangled_fragments_never_contain_the_escaped_separator() {
        let adversarial = [
            "_", "__", "___", "____", "_S_", "_u_", "_N_", "_x5f_", "\\", "\\\\", "_\\_",
            "a_\\_b", "__construct", "价_格", "_é_", "\\_\\_",
        ];
        for name in adversarial {
            let mangled = mangle_fqn(name);
            assert!(
                !mangled.contains(ESCAPED_FRAGMENT_SEPARATOR),
                "mangle_fqn({name:?}) = {mangled:?} contains the fragment separator"
            );
            assert!(
                !mangled.starts_with("__") && !mangled.ends_with("__"),
                "mangle_fqn({name:?}) = {mangled:?} must not start or end with two underscores"
            );
        }
    }

    /// Verifies the adversarial `_S_` case called out for naive separator schemes: the PHP name
    /// `_S_` mangles to a string containing `_S_`, so `_S_` would be an unusable separator,
    /// while the `___` separator survives it.
    #[test]
    fn joiner_survives_the_self_referential_separator_name() {
        assert!(mangle_fqn("_S_").contains("_S_"));
        assert_ne!(
            join_php_symbol("_p", &["a", "_S_b"]),
            join_php_symbol("_p", &["a_S", "b"])
        );
        assert_ne!(
            join_php_symbol("_p", &["a", "___b"]),
            join_php_symbol("_p", &["a___", "b"])
        );
    }

    /// Verifies the compact regime is used only for alphanumeric fragments and keeps the
    /// historical readable symbol shape.
    #[test]
    fn joiner_keeps_alphanumeric_symbols_compact() {
        assert_eq!(method_symbol("Exception", "run"), "_method_Exception_run");
        assert_eq!(static_method_symbol("Foo", "bar"), "_static_Foo_bar");
        assert_eq!(static_property_symbol("Foo", "bar"), "_static_prop_Foo_bar");
        assert_eq!(enum_case_symbol("Suit", "Hearts"), "_enum_case_Suit_Hearts");
        assert_eq!(static_local_symbol("f", "x"), "_static_local_f_x");
        assert_eq!(interface_method_wrapper_symbol(1, 2, "run"), "_ifacewrap_1_2_run");
    }

    /// Verifies the reported static-property collision (`a::$u_b` versus `a_u::$b`) now maps to
    /// two distinct `.comm` symbols instead of merging both classes onto one storage cell.
    #[test]
    fn static_property_symbols_do_not_collide_on_underscore_boundaries() {
        assert_ne!(
            static_property_symbol("a", "u_b"),
            static_property_symbol("a_u", "b")
        );
    }

    /// Verifies the reported method / static-method / enum-case collisions, which previously
    /// made valid PHP fail to assemble with a duplicate-symbol error.
    #[test]
    fn member_symbols_do_not_collide_on_underscore_boundaries() {
        assert_ne!(method_symbol("a", "u_b"), method_symbol("a_u", "b"));
        assert_ne!(
            static_method_symbol("a", "u_b"),
            static_method_symbol("a_u", "b")
        );
        assert_ne!(enum_case_symbol("a", "u_b"), enum_case_symbol("a_u", "b"));
        assert_ne!(
            interface_method_wrapper_symbol(1, 2, "u_b"),
            interface_method_wrapper_symbol(1, 2, "b")
        );
    }

    /// Verifies the static-local storage and initialization-flag namespaces stay disjoint, so a
    /// PHP static named `$x_init` can no longer alias the init flag of static `$x`.
    #[test]
    fn static_local_flag_symbols_cannot_be_spelled_by_a_php_variable() {
        assert_ne!(
            static_local_symbol("f", "x_init"),
            static_local_init_symbol("f", "x")
        );
        assert_ne!(
            static_local_symbol("f", "x"),
            static_local_init_symbol("f", "x")
        );
        assert_ne!(
            static_local_init_symbol("f", "x_init"),
            static_local_init_symbol("f_init", "x")
        );
    }

    /// Verifies static locals of two distinct functions never share one storage cell, including
    /// the non-ASCII case where the old fragment helper collapsed `é` to `_`.
    #[test]
    fn static_local_symbols_do_not_collide_across_functions() {
        assert_ne!(
            static_local_symbol("a", "b_c"),
            static_local_symbol("aéb", "c")
        );
        assert_ne!(
            static_local_symbol("a_b", "c"),
            static_local_symbol("a", "b_c")
        );
        assert_ne!(
            static_local_symbol("A::m", "x"),
            static_local_symbol("A", "m_x")
        );
    }

    /// Verifies the distinct symbol kinds cannot spell one another, in particular the
    /// static-method / static-local overlap that shared the `_static_` prefix and produced an
    /// `invalid symbol redefinition` on a class and function with the same name.
    #[test]
    fn symbol_kinds_stay_in_disjoint_namespaces() {
        assert_ne!(static_method_symbol("A", "m"), static_local_symbol("A", "m"));
        assert_ne!(
            static_method_symbol("prop", "x"),
            static_property_symbol("prop", "x")
        );
        assert_ne!(
            static_method_symbol("local", "x"),
            static_local_symbol("local", "x")
        );
        assert_ne!(
            format!("{}_epilogue", method_symbol("A", "m")),
            method_symbol("A", "m_epilogue")
        );
        assert_ne!(
            format!("{}__genbody", method_symbol("A", "m")),
            method_symbol("A", "m__genbody")
        );
    }

    /// Verifies the joiner is injective over an exhaustive cross product of adversarial name
    /// pairs, which is the property every composite symbol builder depends on.
    #[test]
    fn joiner_is_injective_over_adversarial_name_pairs() {
        let names = [
            "a", "b", "a_", "_a", "a_b", "a__b", "a_u", "u_b", "_", "__", "___", "_S_", "_u_",
            "_N_", "A\\b", "a\\b", "aéb", "a_é", "é", "x_init", "init", "prop", "local", "1",
            "12", "价格", "a价", "_x5f_", "\\_",
        ];
        let mut seen: crate::fast_hash::FastMap<String, (&str, &str)> =
            crate::fast_hash::FastMap::default();
        for left in names {
            for right in names {
                let symbol = join_php_symbol("_k", &[left, right]);
                if let Some(previous) = seen.insert(symbol.clone(), (left, right)) {
                    panic!("{previous:?} and {:?} both produce {symbol:?}", (left, right));
                }
            }
        }
    }

    /// Verifies three-fragment joins stay injective too, covering interface wrappers and the
    /// eval-bridge class/declaring-class/member labels.
    #[test]
    fn joiner_is_injective_over_adversarial_name_triples() {
        let names = ["a", "b", "a_b", "_", "_u_", "aéb", "a\\b", "1", "12"];
        let mut seen: crate::fast_hash::FastMap<String, (&str, &str, &str)> =
            crate::fast_hash::FastMap::default();
        for first in names {
            for second in names {
                for third in names {
                    let symbol = join_php_symbol("_k", &[first, second, third]);
                    if let Some(previous) = seen.insert(symbol.clone(), (first, second, third)) {
                        panic!(
                            "{previous:?} and {:?} both produce {symbol:?}",
                            (first, second, third)
                        );
                    }
                }
            }
        }
    }

    /// Verifies `label_fragment()` stays a pure decoration helper: it is documented as
    /// non-injective, and this pins the collision so nobody grows a uniqueness assumption on it.
    #[test]
    fn label_fragment_is_decorative_and_not_injective() {
        assert_eq!(label_fragment("a_b"), "a_b");
        assert_eq!(label_fragment("aéb"), label_fragment("a_b"));
    }
}

/// Separator that makes a compiler-generated EIR function name unreachable from PHP source.
///
/// A PHP identifier is `[A-Za-z_\x80-\xff][A-Za-z0-9_\x80-\xff]*`, so `@` can never occur in a
/// user function name. Building a generated name out of `@`-separated fragments therefore makes
/// the name collision-free by construction instead of by an allocation loop that would have to
/// know every name the program can still declare.
pub const INTERNAL_SYMBOL_SEPARATOR: char = '@';

/// Returns the reserved EIR function name for one compiler-generated helper.
///
/// `kind` names the generator (`clone_apply`, `clone_set`, ...) and `parts` are the dense ids
/// that make the helper unique within that generator. The result is deterministic, so two
/// compilations of the same program produce the same symbol, and it can never be shadowed by a
/// PHP `function` declaration: see [`INTERNAL_SYMBOL_SEPARATOR`].
pub fn internal_generated_function_name(kind: &str, parts: &[u64]) -> String {
    let mut name = String::from(INTERNAL_SYMBOL_SEPARATOR);
    name.push_str(kind);
    for part in parts {
        name.push(INTERNAL_SYMBOL_SEPARATOR);
        name.push_str(&part.to_string());
    }
    name
}

/// Returns the global function symbol label for a given PHP function name.
///
/// Format: `_fn_<mangled_fqn>`. Used for user-defined function entry points.
pub fn function_symbol(name: &str) -> String {
    format!("_fn_{}", mangle_fqn(name))
}

/// The PHP prelude function `__rt_diag_warning` calls to offer an engine-raised diagnostic to a
/// `set_error_handler()` callback.
///
/// Named here rather than spelled at each use because three unrelated places have to agree on
/// it: the prelude that DECLARES it, `ir_lower` which decides the runtime feature bit from
/// whether it survived pruning, and the runtime emitter that calls `function_symbol` on it.
pub const DIAG_RENDER_FUNCTION: &str = "__elephc_diag_render";

/// The nullary PHP prelude function every process-exit site calls to run the
/// `register_shutdown_function()` queue.
///
/// Named here for the same reason as [`DIAG_RENDER_FUNCTION`]: three unrelated places have to
/// agree on it — `error_handling_prelude` which DECLARES it, `codegen::lower_inst::builtins::
/// system::lower_exit` and `codegen::frame::emit_main_epilogue` which call `function_symbol` on
/// it, and `codegen::context` which decides from the surviving function list whether the call
/// has a target at all.
pub const SHUTDOWN_RUN_FUNCTION: &str = "__elephc_shutdown_run";

/// Names the EIR validator called before a generator allocates its lazy coroutine.
pub fn generator_parameter_guard_name(name: &str) -> String {
    format!("__eir_generator_parameter_guard{}{}", INTERNAL_SYMBOL_SEPARATOR, name)
}

/// Returns the variant-active dispatch helper symbol for a given PHP function name.
///
/// Format: `_fn_variant_active_<mangled_fqn>`. Used for functions with conditional
/// compilation branches that need runtime variant selection.
pub fn function_variant_active_symbol(name: &str) -> String {
    format!("_fn_variant_active_{}", mangle_fqn(name))
}

/// Returns the EIR global storage symbol for a PHP global name.
///
/// Format: `_eir_global_<mangled_fqn>`. Used by the IR backend for `LoadGlobal`
/// and `StoreGlobal` storage that is distinct from user function labels.
pub fn ir_global_symbol(name: &str) -> String {
    format!("_eir_global_{}", mangle_fqn(name.trim_start_matches('\\')))
}
/// Returns the written-marker symbol that records whether a program global was assigned.
///
/// A separate symbol keeps the value slot's ABI unchanged while `$GLOBALS` projection and
/// undefined-global diagnostics can distinguish "assigned null" from "never defined".
pub fn ir_global_written_symbol(name: &str) -> String {
    format!("_eir_global_written_{}", mangle_fqn(name.trim_start_matches('\\')))
}

/// Returns the runtime guard symbol for a `define()` constant name.
///
/// The encoding is stable so duplicate `define()` checks use deterministic BSS
/// sentinel names across compiler versions.
pub fn define_seen_symbol(name: &str) -> String {
    let mut symbol = String::from("_define_seen");
    for byte in name.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' => symbol.push(byte as char),
            b'_' => symbol.push_str("_u"),
            b'\\' => symbol.push_str("_ns"),
            _ => symbol.push_str(&format!("_x{:02x}", byte)),
        }
    }
    symbol
}

/// Returns the function epilogue symbol for a given PHP function name.
///
/// Format: `_fn_<mangled_fqn>_epilogue`. Appends `_epilogue` to `function_symbol`.
pub fn function_epilogue_symbol(name: &str) -> String {
    format!("{}_epilogue", function_symbol(name))
}

/// Returns the instance method symbol for a class/method pair.
///
/// Format: `_method_<class>_<method>` for alphanumeric names, `_method___<class>___<method>`
/// once either name needs a `mangle_fqn()` escape. Used for virtual dispatch and method table
/// entries; the epilogue label appends `_epilogue` to this symbol.
pub fn method_symbol(class_name: &str, method_name: &str) -> String {
    join_php_symbol("_method", &[class_name, method_name])
}

/// Returns the generated `vtable_methods` key of a slot retired by a widening override.
///
/// `#` cannot appear in a PHP identifier, so the key never collides with a method name, and the
/// inherited parameter count keeps the keys of successive widenings of one method distinct.
pub fn narrowed_vtable_slot_key(method_key: &str, inherited_param_count: usize) -> String {
    format!("{method_key}#abi{inherited_param_count}")
}

/// Returns the EIR function name of the adapter behind one retired vtable slot.
///
/// `source_abi` selects the entry published in the source-visible vtable when the retired
/// signature carries generated `func_args` slots that the physical entry receives.
pub fn narrowed_vtable_adapter_name(owner: &str, slot_key: &str, source_abi: bool) -> String {
    let prefix = if source_abi { "_vtnarrow_src" } else { "_vtnarrow" };
    join_php_symbol(prefix, &[owner, slot_key])
}

/// Returns the interface method wrapper symbol for a class/interface/method triplet.
///
/// Format: `_ifacewrap_<class_id>_<interface_id>_<method>`. Used by the runtime to route
/// interface method calls through concrete implementation wrappers. The two ids are decimal
/// numbers and join as plain fragments.
pub fn interface_method_wrapper_symbol(
    class_id: u64,
    interface_id: u64,
    method_name: &str,
) -> String {
    let class_id = class_id.to_string();
    let interface_id = interface_id.to_string();
    join_symbol_fragments(
        "_ifacewrap",
        &[&class_id, &interface_id, &mangle_fqn(method_name)],
    )
}

/// Returns the static method symbol for a class/method pair.
///
/// Format: `_static_<class>_<method>`, escaping to `_static___<class>___<method>` when either
/// name is not purely alphanumeric. Used for static method dispatch and method table entries.
pub fn static_method_symbol(class_name: &str, method_name: &str) -> String {
    join_php_symbol("_static", &[class_name, method_name])
}

/// Returns the static property symbol for a class/property pair.
///
/// Format: `_static_prop_<class>_<property>`, escaping to `_static_prop___<class>___<property>`
/// when either name is not purely alphanumeric. Used for static property access and the
/// property lookup table.
pub fn static_property_symbol(class_name: &str, property_name: &str) -> String {
    join_php_symbol("_static_prop", &[class_name, property_name])
}

/// Returns the storage symbol for one function-scoped `static $var` declaration.
///
/// Format: `_static_local_<function>_<variable>`, escaping to
/// `_static_local___<function>___<variable>` when either name is not purely alphanumeric.
/// The dedicated `_static_local` prefix keeps this namespace disjoint from
/// `static_method_symbol()`, which used to share the `_static_` prefix and made a class's
/// static method collide with a same-named function's static local.
pub fn static_local_symbol(function_name: &str, variable_name: &str) -> String {
    join_php_symbol("_static_local", &[function_name, variable_name])
}

/// Returns the one-shot initialization flag symbol paired with `static_local_symbol()`.
///
/// Format: `_static_local_init_<function>_<variable>`. Derived from the same injective
/// (function, variable) encoding rather than by suffixing the storage symbol, so no PHP-legal
/// variable name can spell another static's flag symbol.
pub fn static_local_init_symbol(function_name: &str, variable_name: &str) -> String {
    join_php_symbol("_static_local_init", &[function_name, variable_name])
}

/// Returns the synthetic accessor-method name for a property's `get` hook.
///
/// Format: `__propget_<property>`. The parser compiles a `get { ... }` / `get => expr` hook into a
/// method of this name; codegen routes external `$obj-><property>` reads to a call of it.
pub fn property_hook_get_method(property_name: &str) -> String {
    format!("__propget_{}", property_name)
}

/// Returns the synthetic accessor-method name for a property's `set` hook.
///
/// Format: `__propset_<property>`. The parser compiles a `set { ... }` hook into a method of this
/// name taking the assigned value; codegen routes external `$obj-><property> = v` writes to it.
pub fn property_hook_set_method(property_name: &str) -> String {
    format!("__propset_{}", property_name)
}

/// Returns the enum case symbol for an enum/case pair.
///
/// Format: `_enum_case_<enum>_<case>`, escaping to `_enum_case___<enum>___<case>` when either
/// name is not purely alphanumeric (namespaced enums always take the escaped form). Used for
/// enum case lookup and the enum case table.
pub fn enum_case_symbol(enum_name: &str, case_name: &str) -> String {
    join_php_symbol("_enum_case", &[enum_name, case_name])
}

/// Returns the request-active binding cell for one compiled class-like symbol.
///
/// The kind is part of the cell identity because PHP maintains distinct class,
/// interface, trait and enum namespaces. This is storage identity only: the
/// zero-initialized cell does not make the declaration active.
pub fn classlike_activation_symbol(
    kind: crate::syntax::parser::ast::ClassLikeKind,
    name: &str,
) -> String {
    let kind = match kind {
        crate::syntax::parser::ast::ClassLikeKind::Class => "class",
        crate::syntax::parser::ast::ClassLikeKind::Interface => "interface",
        crate::syntax::parser::ast::ClassLikeKind::Trait => "trait",
        crate::syntax::parser::ast::ClassLikeKind::Enum => "enum",
        crate::syntax::parser::ast::ClassLikeKind::Function => "function",
    };
    let name = php_symbol_key(name.trim_start_matches('\\'));
    join_php_symbol("_classlike_active", &[kind, &name])
}

#[cfg(test)]
mod tests {
    use super::{
        generated_local_name, is_generated_local_name, synthetic_place_local_name,
        CALLED_CLASS_ID_LOCAL, CLOSURE_SCOPE_LOCAL, EVAL_AOT_SCOPE_LOCAL, GENERATED_LOCAL_MARKER,
        SYNTHETIC_PLACE_LOCAL_STEM,
    };

    /// The allocation-free prefix test answers what lowercasing the whole name answered.
    #[test]
    fn internal_prefix_matches_the_folded_test() {
        for name in ["__elephc", "__ELEPHC_helper", "__Elephc\\X", "__eleph", "", "App\\__elephc", "__élephc"] {
            assert_eq!(
                super::has_internal_elephc_prefix(name),
                super::php_symbol_key(name).starts_with("__elephc"),
                "{name}"
            );
        }
    }

    /// Only names carrying the unforgeable marker segment count as compiler-generated.
    #[test]
    fn generated_local_marker_is_not_forgeable_from_php_source() {
        assert!(is_generated_local_name(&generated_local_name("__elephc_func_args")));
        assert!(is_generated_local_name(&generated_local_name("__elephc_foreach_3_9")));
        // A PHP variable name cannot contain `#`, so every legal source spelling stays visible.
        for visible in [
            "__elephc_func_args",
            "__elephc_func_arg_value",
            "__elephc_napp_1_2_0",
            "gen",
            "items",
        ] {
            assert!(!is_generated_local_name(visible), "{visible}");
        }
    }

    /// A privatized generated temporary keeps its marker behind the `#cow` shadow suffix.
    #[test]
    fn generated_local_marker_survives_the_cow_parameter_shadow() {
        let shadow = format!("{}#cow", generated_local_name("__elephc_func_argc"));
        assert!(is_generated_local_name(&shadow), "{shadow}");
        assert!(!is_generated_local_name("items#cow"));
        assert!(GENERATED_LOCAL_MARKER.starts_with('#'));
    }

    /// Every centrally spelled generated local carries the marker and its readable stem.
    ///
    /// The two constants are literals because a `const` cannot call `generated_local_name`, so
    /// this test is what keeps the hand-written spelling and the helper from drifting apart.
    #[test]
    fn centrally_spelled_generated_locals_match_the_helper() {
        assert_eq!(
            CALLED_CLASS_ID_LOCAL,
            generated_local_name("__elephc_called_class_id")
        );
        assert_eq!(EVAL_AOT_SCOPE_LOCAL, generated_local_name("__eir_eval_scope"));
        assert_eq!(
            CLOSURE_SCOPE_LOCAL,
            generated_local_name("__elephc_closure_scope")
        );
        // `__rt_closure_set_scope` matches this exact 26-byte spelling.
        assert_eq!(CLOSURE_SCOPE_LOCAL.len(), 26);
        for name in [CALLED_CLASS_ID_LOCAL, EVAL_AOT_SCOPE_LOCAL, CLOSURE_SCOPE_LOCAL] {
            assert!(is_generated_local_name(name), "{name}");
        }
        // The unmarked spellings are what PHP source could write, and they stay visible.
        assert!(!is_generated_local_name("__elephc_called_class_id"));
        assert!(!is_generated_local_name("__eir_eval_scope"));
    }

    /// A synthetic place temporary is marked hidden while keeping its prefix recognisable.
    ///
    /// `crate::ir_lower::expr` still classifies these temporaries by their readable stem, so the
    /// marker has to be a SUFFIX: a name that lost the prefix would silently re-enable the
    /// `array_splice()` receiver widening the prefix check exists to refuse.
    #[test]
    fn synthetic_place_locals_are_marked_and_keep_their_prefix() {
        for index in [0usize, 1, 42] {
            let name = synthetic_place_local_name(index);
            assert!(is_generated_local_name(&name), "{name}");
            assert!(name.starts_with(SYNTHETIC_PLACE_LOCAL_STEM), "{name}");
            assert_eq!(name, format!("__eir_place{index}{GENERATED_LOCAL_MARKER}"));
        }
        // Distinct counters keep distinct storage: the marker is not part of the identity.
        assert_ne!(synthetic_place_local_name(1), synthetic_place_local_name(2));
        // A user variable that merely spells the stem is not a generated temporary.
        assert!(!is_generated_local_name(SYNTHETIC_PLACE_LOCAL_STEM));
    }
}

/// Identifies compiler-only aliases to ordinary stored cells during append updates.
const APPEND_UPDATE_ALIAS_PREFIX: &str = "__elephc_append_update_cell_";

/// Constructs an unforgeable temporary-cell alias and records its write role and storage shape.
pub fn generated_append_update_alias(
    span: crate::syntax::span::Span,
    index: usize,
    leaf: bool,
    associative_parent: bool,
) -> String {
    let role = if leaf {
        "leaf"
    } else if associative_parent {
        "parent_hash"
    } else {
        "parent"
    };
    generated_local_name(&format!("{}{}_{}_{}_{}_{}", APPEND_UPDATE_ALIAS_PREFIX, span.source_id(), span.line, span.col, index, role))
}

/// Returns the compiler cell-alias role; PHP source cannot spell the generated-local suffix.
pub fn append_update_alias_kind(name: &str) -> Option<bool> {
    let stem = name.strip_suffix(GENERATED_LOCAL_MARKER)?;
    if !stem.starts_with(APPEND_UPDATE_ALIAS_PREFIX) { return None; }
    if stem.ends_with("_leaf") { Some(true) }
    else if stem.ends_with("_parent") || stem.ends_with("_parent_hash") { Some(false) }
    else { None }
}

/// Returns whether a pending parent must begin in associative storage before callbacks run.
pub fn append_update_alias_prefers_hash(name: &str) -> bool {
    name.strip_suffix(GENERATED_LOCAL_MARKER)
        .is_some_and(|stem| stem.starts_with(APPEND_UPDATE_ALIAS_PREFIX) && stem.ends_with("_parent_hash"))
}

/// Distinguishes continuation after an intermediate loss from final-place cancellation.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum AppendLiveGuardRole { ParentPre, ParentPost, FinalPre, FinalPost }

impl AppendLiveGuardRole {
    /// Encodes the role in the existing unforgeable generated-local protocol.
    fn suffix(self) -> &'static str {
        match self {
            Self::ParentPre => "parent_pre", Self::ParentPost => "parent_post",
            Self::FinalPre => "final_pre", Self::FinalPost => "final_post",
        }
    }

    /// Only loss of the final selected place cancels the PHP expression.
    pub fn is_final(self) -> bool { matches!(self, Self::FinalPre | Self::FinalPost) }
}

/// Constructs an unread marker around conversion or a diagnosed parent read.
pub fn generated_append_live_guard(
    span: crate::syntax::span::Span, index: usize, role: AppendLiveGuardRole,
) -> String {
    generated_local_name(&format!(
        "__elephc_append_live_guard_{}_{}_{}_{}_{}",
        span.source_id(), span.line, span.col, index, role.suffix(),
    ))
}

/// Decodes only a compiler-generated marker whose complete role is known.
pub fn append_live_guard_role(name: &str) -> Option<AppendLiveGuardRole> {
    if !is_append_live_guard(name) { return None; }
    let stem = name.strip_suffix(GENERATED_LOCAL_MARKER)?;
    [AppendLiveGuardRole::ParentPre, AppendLiveGuardRole::ParentPost,
        AppendLiveGuardRole::FinalPre, AppendLiveGuardRole::FinalPost]
        .into_iter().find(|role| stem.ends_with(role.suffix()))
}

/// Recognizes only compiler-generated guards, never a PHP variable with a similar name.
pub fn is_append_live_guard(name: &str) -> bool {
    name.strip_suffix(GENERATED_LOCAL_MARKER)
        .is_some_and(|stem| stem.starts_with("__elephc_append_live_guard_"))
}

/// Constructs the unforgeable result local for a prefix increment of an append target.
pub fn generated_append_prefix_increment_result(
    span: crate::syntax::span::Span,
    index: usize,
) -> String {
    generated_local_name(&format!(
        "__elephc_append_prefix_result_{}_{}_{}_{}",
        span.source_id(), span.line, span.col, index,
    ))
}

/// Recognizes only parser-generated prefix-increment append result locals.
pub fn is_append_prefix_increment_result(name: &str) -> bool {
    name.strip_suffix(GENERATED_LOCAL_MARKER)
        .is_some_and(|stem| stem.starts_with("__elephc_append_prefix_result_"))
}

#[cfg(test)]
mod written_type_argument_tests {
    use super::{Name, NameKind};
    use crate::syntax::parser::ast::TypeExpr;

    /// Parser-owned roots survive nesting, while resolved specialization identities stay canonical.
    #[test]
    fn generic_native_storage_carriers_written_roots_stay_explicit() {
        let argument = TypeExpr::GenericClass {
            name: Name::from_parts(NameKind::FullyQualified, vec!["Lib".into(), "Wrapper".into()]),
            args: vec![TypeExpr::Named(Name::from_parts(NameKind::FullyQualified, vec!["Thing".into()]))],
        };
        let base = Name::unqualified("keep");
        assert_eq!(base.clone().with_written_type_arguments(&[argument.clone()]).as_str(),
            "keep<\\Lib\\Wrapper<\\Thing>>");
        assert_eq!(base.with_type_arguments(&[argument]).as_str(), "keep<Lib\\Wrapper<Thing>>");
    }
}
