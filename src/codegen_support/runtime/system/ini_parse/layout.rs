//! Purpose:
//! The memory layouts the routines of the ini parser share: the parse context, the semantic
//! values of the parser stack, the scanner states and the program's lookup tables.
//!
//! Called from:
//! - Every emitter of `crate::codegen_support::runtime::system::ini_parse`.
//! - `crate::codegen::lower_inst::builtins::ini_parse`, which emits the lookup tables.
//!
//! Key details:
//! - The context is one heap block of 64-bit words. The input is copied into a buffer
//!   followed by `PAD` zero bytes, as php-src's `ZEND_MMAP_AHEAD` padding, so the scanner may
//!   read a few bytes past the end without a bound check.
//! - A semantic value is four words: its type, two payload words and php-src's `Z_EXTRA`,
//!   which marks a value that started with a `TC_NUMBER`. A string is a pointer and a length
//!   into the input copy or into the arena; an integer, a double's bits or a boolean sit in
//!   the first payload word.

// Words of the parse context.
/// The input copy.
pub(super) const C_BUF: usize = 0;
/// php-src's `YYLIMIT`: the input length.
pub(super) const C_LIMIT: usize = 8;
/// `YYCURSOR`, as an index into the input.
pub(super) const C_CURSOR: usize = 16;
// Word 24 is unused: the scanner keeps `yytext` in its own frame.
/// `YYSTATE`, one of the `ST_*` scanner states.
pub(super) const C_STATE: usize = 32;
/// `SCNG(lineno)`.
pub(super) const C_LINENO: usize = 40;
/// The scanner mode: `MODE_NORMAL`, `MODE_RAW` or `MODE_TYPED`.
pub(super) const C_MODE: usize = 48;
/// Whether `$process_sections` was true.
pub(super) const C_SECTIONS: usize = 56;
/// The scanner's state stack, one byte per state, and its depth.
pub(super) const C_SSTACK: usize = 64;
pub(super) const C_SDEPTH: usize = 72;
/// The arena: the current chunk, its first free byte and its end.
pub(super) const C_ARENA: usize = 80;
pub(super) const C_ATOP: usize = 88;
pub(super) const C_AEND: usize = 96;
/// The result hash.
pub(super) const C_RESULT: usize = 104;
/// The hash of the section being filled, 0 before the first section.
pub(super) const C_ACTIVE: usize = 112;
/// The program's lookup tables (`ENV_*`).
pub(super) const C_ENV: usize = 120;
/// The name a syntax error reports, 0 for `Unknown`.
pub(super) const C_FNAME: usize = 128;
pub(super) const C_FNAME_LEN: usize = 136;
/// php-src's `yylval`: the semantic value of the last token that carried one.
pub(super) const C_LVAL: usize = 144;
/// The parser's state stack (one word per state), its value stack, and the index of their
/// top entry. Both hold `min(YYMAXDEPTH, 4 * len + 16)` entries: every entry above the first
/// is a shifted token or a nonterminal, an empty one only right after a token, and a token
/// consumes a byte but for the `END_OF_LINE` at the end and the `=` php-src rescans, so a
/// parse that bison does not stop with "memory exhausted" never needs more.
pub(super) const C_SS: usize = 176;
pub(super) const C_VS: usize = 184;
pub(super) const C_SP: usize = 200;
/// The symbols of the last syntax error: the unexpected one first, then up to four that
/// were expected.
pub(super) const C_ERR_COUNT: usize = 208;
pub(super) const C_ERR_SYMS: usize = 216;
/// bison's `yyval`: the value the reduction being run produces.
pub(super) const C_YYVAL: usize = 256;
/// The arena string the last concatenation copied into, the bytes written to it and its
/// capacity: a value that still ends there grows in place, as php-src's `zend_string_extend()`.
pub(super) const C_GROW: usize = 288;
pub(super) const C_GROW_LEN: usize = 296;
pub(super) const C_GROW_CAP: usize = 304;
/// The bytes of the context.
pub(super) const C_SIZE: usize = 312;

/// The zero bytes after the input copy, php-src's `ZEND_MMAP_AHEAD`.
pub(super) const PAD: usize = 32;

// Words of a semantic value.
pub(super) const V_TYPE: usize = 0;
pub(super) const V_A: usize = 8;
pub(super) const V_B: usize = 16;
pub(super) const V_EXTRA: usize = 24;
/// The bytes of a semantic value, as a shift.
pub(super) const VALUE_SHIFT: u32 = 5;

// Types of a semantic value.
pub(super) const T_STRING: i64 = 0;
pub(super) const T_LONG: i64 = 1;
pub(super) const T_DOUBLE: i64 = 2;
pub(super) const T_BOOL: i64 = 3;
pub(super) const T_NULL: i64 = 4;

// Scanner modes, php-src's `ZEND_INI_SCANNER_*`.
pub(super) const MODE_RAW: i64 = 1;
pub(super) const MODE_TYPED: i64 = 2;

// Scanner states, the conditions of `zend_ini_scanner.l`.
pub(super) const ST_INITIAL: i64 = 0;
pub(super) const ST_OFFSET: i64 = 1;
pub(super) const ST_SECTION_VALUE: i64 = 2;
pub(super) const ST_VALUE: i64 = 3;
pub(super) const ST_SECTION_RAW: i64 = 4;
pub(super) const ST_DOUBLE_QUOTES: i64 = 5;
pub(super) const ST_VARNAME: i64 = 6;
pub(super) const ST_RAW: i64 = 7;
pub(super) const ST_VAR_FALLBACK: i64 = 8;

// Words of the lookup tables the lowering emits.
/// The constant table: one `CONST_ROW`-byte row per constant.
pub(crate) const ENV_CONSTANTS: usize = 0;
pub(crate) const ENV_CONSTANT_COUNT: usize = 8;
/// The configuration table of `get_cfg_var()`: `[name, name_len, value, value_len]` rows.
pub(crate) const ENV_CONFIG: usize = 16;
pub(crate) const ENV_CONFIG_COUNT: usize = 24;

/// A constant row: `[name, name_len, kind, a, b]`.
pub(crate) const CONST_ROW: usize = 40;
/// A constant whose string form is the `a`/`b` pointer and length.
pub(crate) const K_STRING: i64 = 0;
/// A float constant whose bits are in `a`: its string form is formatted at run time.
pub(crate) const K_FLOAT: i64 = 1;
/// An array constant: `Array`, after php-src's "Array to string conversion" warning.
pub(crate) const K_ARRAY: i64 = 2;
/// `PHP_BINARY`, whose value is only known at run time.
pub(crate) const K_BINARY: i64 = 3;

// Runtime value tags.
pub(super) const TAG_INT: i64 = elephc_memoir::ValueTag::INT.abi_i64();
pub(super) const TAG_STRING: i64 = elephc_memoir::ValueTag::STRING.abi_i64();
pub(super) const TAG_FLOAT: i64 = elephc_memoir::ValueTag::FLOAT.abi_i64();
pub(super) const TAG_BOOL: i64 = elephc_memoir::ValueTag::BOOL.abi_i64();
pub(super) const TAG_HASH: i64 = elephc_memoir::ValueTag::ASSOC_ARRAY.abi_i64();
pub(super) const TAG_NULL: i64 = elephc_memoir::ValueTag::NULL.abi_i64();
/// The payload of a boxed `null`.
pub(super) const NULL_PAYLOAD: i64 = elephc_memoir::layout::NULL_SENTINEL;
/// The hash value type of an array of boxed or mixed values.
pub(super) const HASH_VALUE_MIXED: i64 = elephc_memoir::ValueTag::MIXED.abi_i64();
/// The key length `__rt_hash_set` reads as "the key is an integer".
pub(super) const INT_KEY: i64 = -1;
