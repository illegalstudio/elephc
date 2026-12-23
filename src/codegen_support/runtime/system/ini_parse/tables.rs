//! Purpose:
//! Emits the read-only tables of the ini parser: the byte classes of the scanner, the
//! byte-to-symbol map of the one-character tokens, php-src's LALR tables and the symbol names
//! of its syntax errors, and the fixed texts of its diagnostics.
//!
//! Called from:
//! - `crate::codegen_support::runtime::data::fixed::emit_runtime_data_fixed()` through
//!   `crate::codegen_support::runtime::system::emit_ini_parse_data`.
//!
//! Key details:
//! - The LALR tables are php-src 8.5.10's `Zend/zend_ini_parser.y` run through GNU Bison
//!   3.8.2 (`bison -o ini_parser.c zend_ini_parser.y`), copied without change: the driver in
//!   `parser.rs` is bison's `yyparse()`, so the reductions and the "expecting" lists of the
//!   syntax errors are php-src's own.
//! - Symbols are bison's internal numbers: the scanner returns them directly, so no token
//!   translation runs in the driver. `SYM_*` names the ones the scanner produces.
//! - Every class bit stands for one character class of `Zend/zend_ini_scanner.l`; a byte's
//!   entry is a 16-bit mask of the classes it belongs to.

/// Bison's symbol numbers of the tokens.
pub(super) const SYM_END: i64 = 0;
pub(super) const SYM_SECTION: i64 = 3;
pub(super) const SYM_RAW: i64 = 4;
pub(super) const SYM_CONSTANT: i64 = 5;
pub(super) const SYM_NUMBER: i64 = 6;
pub(super) const SYM_STRING: i64 = 7;
pub(super) const SYM_WHITESPACE: i64 = 8;
pub(super) const SYM_LABEL: i64 = 9;
pub(super) const SYM_OFFSET: i64 = 10;
pub(super) const SYM_DOLLAR_CURLY: i64 = 11;
pub(super) const SYM_VARNAME: i64 = 12;
pub(super) const SYM_QUOTED_STRING: i64 = 13;
pub(super) const SYM_FALLBACK: i64 = 14;
pub(super) const SYM_BOOL_TRUE: i64 = 15;
pub(super) const SYM_BOOL_FALSE: i64 = 16;
pub(super) const SYM_NULL: i64 = 17;
pub(super) const SYM_END_OF_LINE: i64 = 18;
pub(super) const SYM_EQUALS: i64 = 19;
pub(super) const SYM_QUOTE: i64 = 23;
pub(super) const SYM_CLOSE_BRACE: i64 = 38;
pub(super) const SYM_CLOSE_BRACKET: i64 = 42;

/// Bison's table constants.
pub(super) const YYFINAL: i64 = 2;
pub(super) const YYLAST: i64 = 143;
pub(super) const YYNTOKENS: i64 = 45;
pub(super) const YYPACT_NINF: i64 = -46;
pub(super) const YYMAXDEPTH: i64 = 10000;

// The scanner's byte classes, one bit each.
/// `LABEL_CHAR`: `[^=\n\r\t;&|^$~(){}!"[\]\x00]`.
pub(super) const C_LABEL: u16 = 1 << 0;
/// The single-byte part of `VALUE_CHARS`: `[^$= \t\n\r;&|^~()!"'\000]`.
pub(super) const C_VALUE: u16 = 1 << 1;
/// The single-byte part of `FALLBACK_CHARS`: `[^$\n\r;"'}\\]`.
pub(super) const C_FALLBACK: u16 = 1 << 2;
/// The single-byte part of `SECTION_VALUE_CHARS`: `[^$\n\r;"'\]\\]`.
pub(super) const C_SECTION_VALUE: u16 = 1 << 3;
/// `SECTION_RAW_CHARS`: `[^\]\n\r]`.
pub(super) const C_SECTION_RAW: u16 = 1 << 4;
/// `RAW_VALUE_CHARS`: `[^\n\r;\000]`.
pub(super) const C_RAW_VALUE: u16 = 1 << 5;
/// The first byte of `CONSTANT`: `[a-zA-Z_]`.
pub(super) const C_CONSTANT_START: u16 = 1 << 6;
/// The other bytes of `CONSTANT`: `[a-zA-Z0-9_]`.
pub(super) const C_CONSTANT: u16 = 1 << 7;
/// `[0-9]`.
pub(super) const C_DIGIT: u16 = 1 << 8;
/// `TABS_AND_SPACES`: `[ \t]`.
pub(super) const C_BLANK: u16 = 1 << 9;
/// `OPERATORS`: `[&|^~()!]`.
pub(super) const C_OPERATOR: u16 = 1 << 10;
/// `TOKENS`: `[:,.[\]"'()&|^+-/*=%$!~<>?@{}]`.
pub(super) const C_TOKEN: u16 = 1 << 11;
/// `SINGLE_QUOTED_CHARS`: `[^']`.
pub(super) const C_SINGLE_QUOTED: u16 = 1 << 12;
/// A comment byte: `[^\r\n]`.
pub(super) const C_COMMENT: u16 = 1 << 13;

/// The data symbols of the tables.
pub(super) const CLASS_TABLE: &str = "_ini_class";
pub(super) const TRANSLATE_TABLE: &str = "_ini_translate";
pub(super) const PACT_TABLE: &str = "_ini_yypact";
pub(super) const DEFACT_TABLE: &str = "_ini_yydefact";
pub(super) const PGOTO_TABLE: &str = "_ini_yypgoto";
pub(super) const DEFGOTO_TABLE: &str = "_ini_yydefgoto";
pub(super) const TABLE_TABLE: &str = "_ini_yytable";
pub(super) const CHECK_TABLE: &str = "_ini_yycheck";
pub(super) const R1_TABLE: &str = "_ini_yyr1";
pub(super) const R2_TABLE: &str = "_ini_yyr2";
/// One `[pointer, length]` pair per symbol: the name a syntax error prints for it.
pub(super) const NAME_TABLE: &str = "_ini_symbol_names";

/// The fixed texts of the diagnostics, with their data symbols.
pub(super) const TEXTS: [(&str, &str); 12] = [
    ("_ini_text_syntax", "syntax error"),
    ("_ini_text_unexpected", ", unexpected "),
    ("_ini_text_expecting", ", expecting "),
    ("_ini_text_or", " or "),
    ("_ini_text_in", " in "),
    ("_ini_text_on_line", " on line "),
    ("_ini_text_unknown", "Unknown"),
    ("_ini_text_exhausted", "memory exhausted"),
    ("_ini_text_scanner_mode", "Invalid scanner mode"),
    ("_ini_text_one", "1"),
    ("_ini_text_array", "Array"),
    ("_ini_text_startup", "PHP:  "),
];

/// Returns the byte length of the diagnostic text `symbol`.
pub(super) fn text_len(symbol: &str) -> usize {
    TEXTS
        .iter()
        .find(|(name, _)| *name == symbol)
        .map(|(_, text)| text.len())
        .unwrap_or_else(|| panic!("unknown ini text {symbol}"))
}

/// `yypact`: where the actions of each state start in `yytable`.
const YYPACT: [i16; 76] = [
    -46, 118, -46, 73, -17, 81, -46, -46, -46, -46, -46, -46, -46, 0, -46, -34, 94, -46, -46, -1,
    -46, -46, -46, -46, -46, -46, -31, 102, -46, -46, 6, 59, -46, -46, -46, -46, -46, -46, -46,
    -46, 28, 28, 28, -46, 102, 25, 80, 2, -46, -46, -46, 81, -46, -46, -46, -46, 109, -46, -46,
    72, 28, 28, 28, -46, -1, 120, 102, -20, -46, -46, -46, -46, -46, -46, -46, -46,
];

/// `yydefact`: the rule each state reduces by default, 0 for a syntax error.
const YYDEFACT: [u8; 76] = [
    3, 0, 1, 10, 7, 17, 8, 2, 45, 44, 46, 47, 48, 0, 20, 0, 9, 21, 22, 0, 50, 49, 51, 52, 53, 20,
    0, 16, 27, 28, 0, 0, 4, 20, 24, 25, 12, 13, 14, 15, 0, 0, 0, 5, 33, 11, 0, 0, 20, 30, 31, 43,
    40, 19, 23, 18, 0, 37, 38, 0, 0, 0, 0, 29, 0, 0, 42, 0, 26, 39, 36, 34, 35, 6, 32, 41,
];

/// `yypgoto`: where the gotos of each nonterminal start in `yytable`.
const YYPGOTO: [i16; 14] = [-46, -46, -46, -46, -45, -46, 4, -46, -4, 14, -3, -46, 7, -18];

/// `yydefgoto`: the default goto of each nonterminal.
const YYDEFGOTO: [u8; 14] = [0, 1, 7, 15, 43, 26, 31, 16, 44, 45, 28, 67, 18, 29];

/// `yytable`: the packed actions and gotos.
const YYTABLE: [i16; 144] = [
    17, 27, 19, 20, 21, 22, 23, 24, 32, 50, 13, 47, 30, 34, 36, 37, 38, 39, 75, 73, 51, 64, 25,
    35, 49, 0, 50, 0, 55, 46, 0, 40, 20, 21, 22, 23, 24, 56, 0, 13, 41, 49, 42, 55, 52, 0, 0, 66,
    50, 0, 60, 25, 65, 55, 57, 58, 59, 0, 0, 0, 40, 0, 55, 49, 61, 62, 0, 0, 0, 41, 13, 42, 53,
    0, 70, 71, 72, 8, 9, 10, 11, 12, 54, 0, 13, 20, 21, 22, 23, 24, 0, 13, 13, 53, 0, 0, 14, 60,
    8, 9, 10, 11, 12, 63, 25, 13, 20, 21, 22, 23, 24, 61, 62, 13, 0, 0, 69, 33, 2, 0, 13, 3, 53,
    0, 0, 48, 0, 4, 5, 0, 0, 13, 68, 53, 0, 0, 6, 0, 0, 0, 0, 0, 0, 74,
];

/// `yycheck`: the symbol or state each `yytable` entry belongs to.
const YYCHECK: [i16; 144] = [
    3, 5, 19, 4, 5, 6, 7, 8, 42, 27, 11, 42, 12, 16, 15, 16, 17, 18, 38, 64, 14, 19, 23, 16, 27,
    -1, 44, -1, 31, 25, -1, 32, 4, 5, 6, 7, 8, 33, -1, 11, 41, 44, 43, 46, 38, -1, -1, 51, 66,
    -1, 25, 23, 48, 56, 40, 41, 42, -1, -1, -1, 32, -1, 65, 66, 39, 40, -1, -1, -1, 41, 11, 43,
    13, -1, 60, 61, 62, 4, 5, 6, 7, 8, 23, -1, 11, 4, 5, 6, 7, 8, -1, 11, 11, 13, -1, -1, 23,
    25, 4, 5, 6, 7, 8, 23, 23, 11, 4, 5, 6, 7, 8, 39, 40, 11, -1, -1, 44, 23, 0, -1, 11, 3, 13,
    -1, -1, 23, -1, 9, 10, -1, -1, 11, 23, 13, -1, -1, 18, -1, -1, -1, -1, -1, -1, 23,
];

/// `yyr1`: the symbol each rule reduces to.
const YYR1: [u8; 54] = [
    0, 45, 46, 46, 47, 47, 47, 47, 47, 48, 48, 49, 49, 49, 49, 49, 50, 50, 51, 51, 51, 52, 52, 52,
    52, 52, 52, 53, 53, 53, 53, 53, 53, 54, 54, 54, 54, 54, 54, 54, 55, 55, 56, 56, 57, 57, 57, 57,
    57, 58, 58, 58, 58, 58,
];

/// `yyr2`: the length of each rule's right-hand side.
const YYR2: [u8; 54] = [
    0, 2, 2, 0, 3, 3, 5, 1, 1, 1, 0, 1, 1, 1, 1, 1, 1, 0, 2, 2, 0, 1, 1, 3, 2, 2, 4, 1, 1, 3, 2,
    2, 4, 1, 3, 3, 3, 2, 2, 3, 3, 5, 1, 0, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1,
];

/// The names a syntax error prints for the tokens, as bison's `yytnamerr()` turns
/// `yytname` into text: a double-quoted alias loses its quotes.
const SYMBOL_NAMES: [&str; YYNTOKENS as usize] = [
    "end of file",
    "error",
    "invalid token",
    "TC_SECTION",
    "TC_RAW",
    "TC_CONSTANT",
    "TC_NUMBER",
    "TC_STRING",
    "TC_WHITESPACE",
    "TC_LABEL",
    "TC_OFFSET",
    "TC_DOLLAR_CURLY",
    "TC_VARNAME",
    "TC_QUOTED_STRING",
    "TC_FALLBACK",
    "BOOL_TRUE",
    "BOOL_FALSE",
    "NULL_NULL",
    "END_OF_LINE",
    "'='",
    "':'",
    "','",
    "'.'",
    "'\"'",
    "'\\''",
    "'^'",
    "'+'",
    "'-'",
    "'/'",
    "'*'",
    "'%'",
    "'$'",
    "'~'",
    "'<'",
    "'>'",
    "'?'",
    "'@'",
    "'{'",
    "'}'",
    "'|'",
    "'&'",
    "'!'",
    "']'",
    "'('",
    "')'",
];

/// Returns the bison symbol of a byte the scanner returns as a one-character token, as
/// `yytranslate` maps it; a byte the grammar never declared is "invalid token".
pub(super) fn translate(byte: u8) -> u8 {
    match byte {
        b'=' => 19,
        b':' => 20,
        b',' => 21,
        b'.' => 22,
        b'"' => 23,
        b'\'' => 24,
        b'^' => 25,
        b'+' => 26,
        b'-' => 27,
        b'/' => 28,
        b'*' => 29,
        b'%' => 30,
        b'$' => 31,
        b'~' => 32,
        b'<' => 33,
        b'>' => 34,
        b'?' => 35,
        b'@' => 36,
        b'{' => 37,
        b'}' => 38,
        b'|' => 39,
        b'&' => 40,
        b'!' => 41,
        b']' => 42,
        b'(' => 43,
        b')' => 44,
        0 => 0,
        _ => 2,
    }
}

/// Returns the class mask of `byte`.
pub(super) fn class_bits(byte: u8) -> u16 {
    let excluded = |set: &[u8]| set.contains(&byte);
    let mut bits = 0;
    if !excluded(b"=\n\r\t;&|^$~(){}!\"[]\0") {
        bits |= C_LABEL;
    }
    if !excluded(b"$= \t\n\r;&|^~()!\"'\0") {
        bits |= C_VALUE;
    }
    if !excluded(b"$\n\r;\"'}\\") {
        bits |= C_FALLBACK;
    }
    if !excluded(b"$\n\r;\"']\\") {
        bits |= C_SECTION_VALUE;
    }
    if !excluded(b"]\n\r") {
        bits |= C_SECTION_RAW;
    }
    if !excluded(b"\n\r;\0") {
        bits |= C_RAW_VALUE;
    }
    if byte.is_ascii_alphabetic() || byte == b'_' {
        bits |= C_CONSTANT_START | C_CONSTANT;
    }
    if byte.is_ascii_digit() {
        bits |= C_CONSTANT | C_DIGIT;
    }
    if byte == b' ' || byte == b'\t' {
        bits |= C_BLANK;
    }
    if b"&|^~()!".contains(&byte) {
        bits |= C_OPERATOR;
    }
    if b":,.[]\"'()&|^+-/*=%$!~<>?@{}".contains(&byte) {
        bits |= C_TOKEN;
    }
    if byte != b'\'' {
        bits |= C_SINGLE_QUOTED;
    }
    if byte != b'\r' && byte != b'\n' {
        bits |= C_COMMENT;
    }
    bits
}

/// Appends `values` as a global data symbol of `directive` entries.
fn push_array<T: std::fmt::Display>(out: &mut String, symbol: &str, directive: &str, values: &[T]) {
    out.push_str(&format!(".globl {symbol}\n{symbol}:\n"));
    for chunk in values.chunks(16) {
        let line = chunk.iter().map(ToString::to_string).collect::<Vec<_>>().join(",");
        out.push_str(&format!("    {directive} {line}\n"));
    }
}

/// Appends `text` as an `.ascii` data symbol.
fn push_text(out: &mut String, symbol: &str, text: &str) {
    let escaped = text.replace('\\', "\\\\").replace('"', "\\\"");
    out.push_str(&format!(".globl {symbol}\n{symbol}:\n    .ascii \"{escaped}\"\n"));
}

/// Returns the assembly of every ini parser table.
pub(crate) fn emit_ini_parse_data() -> String {
    let mut out = String::new();
    out.push_str(".p2align 3\n");
    for (index, name) in SYMBOL_NAMES.iter().enumerate() {
        push_text(&mut out, &format!("_ini_symbol_name_{index}"), name);
    }
    out.push_str(".p2align 3\n");
    out.push_str(&format!(".globl {NAME_TABLE}\n{NAME_TABLE}:\n"));
    for (index, name) in SYMBOL_NAMES.iter().enumerate() {
        out.push_str(&format!("    .quad _ini_symbol_name_{index}\n    .quad {}\n", name.len()));
    }
    for (symbol, text) in TEXTS {
        push_text(&mut out, symbol, text);
    }
    out.push_str(".p2align 1\n");
    let classes = (0..=255u8).map(class_bits).collect::<Vec<_>>();
    push_array(&mut out, CLASS_TABLE, ".short", &classes);
    let translated = (0..=255u8).map(translate).collect::<Vec<_>>();
    push_array(&mut out, TRANSLATE_TABLE, ".byte", &translated);
    out.push_str(".p2align 1\n");
    push_array(&mut out, PACT_TABLE, ".short", &YYPACT);
    push_array(&mut out, PGOTO_TABLE, ".short", &YYPGOTO);
    push_array(&mut out, TABLE_TABLE, ".short", &YYTABLE);
    push_array(&mut out, CHECK_TABLE, ".short", &YYCHECK);
    push_array(&mut out, DEFACT_TABLE, ".byte", &YYDEFACT);
    push_array(&mut out, DEFGOTO_TABLE, ".byte", &YYDEFGOTO);
    push_array(&mut out, R1_TABLE, ".byte", &YYR1);
    push_array(&mut out, R2_TABLE, ".byte", &YYR2);
    out.push_str(".p2align 3\n");
    out.push_str(&super::file::emit_file_data());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs bison's `yyparse()` over `tokens` with these tables and returns whether the
    /// sequence is accepted, or the "expecting" list of the syntax error.
    fn parse(tokens: &[i64]) -> Result<(), Vec<i64>> {
        let mut states = vec![0i64];
        let mut input = tokens.iter().copied().chain(std::iter::once(SYM_END));
        let mut lookahead: Option<i64> = None;
        loop {
            let state = *states.last().unwrap();
            if state == YYFINAL {
                return Ok(());
            }
            let pact = i64::from(YYPACT[state as usize]);
            let mut rule = None;
            if pact != YYPACT_NINF {
                let token = *lookahead.get_or_insert_with(|| input.next().unwrap_or(SYM_END));
                let index = pact + token;
                if (0..=YYLAST).contains(&index) && i64::from(YYCHECK[index as usize]) == token {
                    let action = i64::from(YYTABLE[index as usize]);
                    if action > 0 {
                        states.push(action);
                        lookahead = None;
                        continue;
                    }
                    rule = Some(-action);
                }
            }
            let rule = match rule {
                Some(rule) => rule,
                None => match i64::from(YYDEFACT[state as usize]) {
                    0 => {
                        let mut expected = Vec::new();
                        if pact != YYPACT_NINF {
                            let begin = if pact < 0 { -pact } else { 0 };
                            let end = (YYLAST - pact + 1).min(YYNTOKENS);
                            for symbol in begin..end {
                                if i64::from(YYCHECK[(symbol + pact) as usize]) == symbol && symbol != 1 {
                                    expected.push(symbol);
                                }
                            }
                        }
                        return Err(expected);
                    }
                    rule => rule,
                },
            };
            let length = YYR2[rule as usize] as usize;
            states.truncate(states.len() - length);
            let left = i64::from(YYR1[rule as usize]) - YYNTOKENS;
            let top = *states.last().unwrap();
            let index = i64::from(YYPGOTO[left as usize]) + top;
            let next = if (0..=YYLAST).contains(&index) && i64::from(YYCHECK[index as usize]) == top {
                i64::from(YYTABLE[index as usize])
            } else {
                i64::from(YYDEFGOTO[left as usize])
            };
            states.push(next);
        }
    }

    /// Verifies the tables accept php-src's statement forms and reproduce its "expecting"
    /// lists, which the reference binary prints for the same token sequences.
    #[test]
    fn tables_follow_php_src_grammar() {
        assert_eq!(parse(&[SYM_LABEL, SYM_EQUALS, SYM_NUMBER, SYM_END_OF_LINE]), Ok(()));
        assert_eq!(parse(&[SYM_SECTION, SYM_STRING, SYM_CLOSE_BRACKET, SYM_END_OF_LINE]), Ok(()));
        assert_eq!(
            parse(&[SYM_OFFSET, SYM_CLOSE_BRACKET, SYM_EQUALS, SYM_QUOTE, SYM_QUOTED_STRING, SYM_QUOTE]),
            Ok(())
        );
        assert_eq!(parse(&[SYM_LABEL]), Ok(()));
        // `a = "unterminated` ends inside the quotes.
        assert_eq!(
            parse(&[SYM_LABEL, SYM_EQUALS, SYM_QUOTE, SYM_QUOTED_STRING]),
            Err(vec![SYM_DOLLAR_CURLY, SYM_QUOTED_STRING, SYM_QUOTE])
        );
        // `[unterminated` ends before its `]`.
        assert_eq!(parse(&[SYM_SECTION, SYM_STRING]), Err(vec![SYM_CLOSE_BRACKET]));
        // `a = ${a` ends inside the variable.
        assert_eq!(
            parse(&[SYM_LABEL, SYM_EQUALS, SYM_DOLLAR_CURLY, SYM_VARNAME]),
            Err(vec![SYM_FALLBACK, SYM_CLOSE_BRACE])
        );
        // `a = (1` is answered with the four operators that may follow.
        assert_eq!(
            parse(&[SYM_LABEL, SYM_EQUALS, 43, SYM_NUMBER, SYM_END_OF_LINE]),
            Err(vec![25, 39, 40, 44])
        );
        // `true = 1` cannot start a statement.
        assert!(parse(&[SYM_BOOL_TRUE]).is_err());
        assert!(parse(&[SYM_EQUALS]).is_err());
    }

    /// Verifies the byte classes keep the exclusions of the scanner's definitions.
    #[test]
    fn classes_follow_the_scanner_definitions() {
        assert_eq!(class_bits(b'=') & C_LABEL, 0);
        assert_ne!(class_bits(b' ') & C_LABEL, 0);
        assert_eq!(class_bits(0) & C_VALUE, 0);
        assert_ne!(class_bits(0) & C_FALLBACK, 0);
        assert_ne!(class_bits(b'\\') & C_VALUE, 0);
        assert_eq!(class_bits(b'\\') & C_SECTION_VALUE, 0);
        assert_ne!(class_bits(b'{') & C_VALUE, 0);
        assert_eq!(class_bits(b'}') & C_FALLBACK, 0);
        assert_ne!(class_bits(0xef) & C_LABEL, 0);
        assert_eq!(translate(b'['), 2);
        assert_eq!(translate(b')'), 44);
    }
}
