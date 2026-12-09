// Generated lexer core of the INI scanner: the rules of php-src Zend/zend_ini_scanner.l,
// one numbered action each. The numbered actions are carried out in scanner.rs.
//
// Regenerate with: re2c --lang rust -c --case-inverted --no-generation-date -o scan_gen.rs scan.re
// (--case-inverted is php-src's own flag: a "double quoted" literal matches either case.)

/*!conditions:re2c*/

fn re2c_scan(st: &mut Cursor) -> u32 {
/*!re2c
re2c:define:YYCTYPE = u8;
re2c:define:YYPEEK = "st.peek()";
re2c:define:YYSKIP = "st.cursor += 1;";
re2c:define:YYBACKUP = "st.marker = st.cursor;";
re2c:define:YYRESTORE = "st.cursor = st.marker;";
re2c:define:YYGETCONDITION = "st.state";
re2c:define:YYFILL = "if st.cursor > st.limit { return 0; }";
re2c:yyfill:parameter = 0;
re2c:yyfill:check = 0;
re2c:eof = -1;

LNUM = [0-9]+;
DNUM = ([0-9]*[.][0-9]+)|([0-9]+[.][0-9]*);
NUMBER = [-]?LNUM|DNUM;
ANY_CHAR = [^];
NEWLINE = ("\r"|"\n"|"\r\n");
TABS_AND_SPACES = [ \t];
WHITESPACE = [ \t]+;
CONSTANT = [a-zA-Z_][a-zA-Z0-9_]*;
LABEL_CHAR = [^=\n\r\t;&|^$~(){}!"[\]\x00];
LABEL = (LABEL_CHAR+);
TOKENS = [:,.[\]"'()&|^+\-/*=%$!~<>?@{}];
OPERATORS = [&|^~()!];
DOLLAR_CURLY = "${";

SECTION_RAW_CHARS = [^\]\n\r];
SINGLE_QUOTED_CHARS = [^'];
RAW_VALUE_CHARS = [^\n\r;\x00];

LITERAL_DOLLAR = ("$"([^{\x00]|("\\"ANY_CHAR)));
VALUE_CHARS = ([^$= \t\n\r;&|^~()!"'\x00]|LITERAL_DOLLAR);
FALLBACK_CHARS = ([^$\n\r;"'}\\]|("\\"ANY_CHAR)|LITERAL_DOLLAR);
SECTION_VALUE_CHARS = ([^$\n\r;"'\]\\]|("\\"ANY_CHAR)|LITERAL_DOLLAR);

<INITIAL>"[" { return 1; }
<ST_VALUE,ST_SECTION_VALUE,ST_OFFSET>"'"SINGLE_QUOTED_CHARS+"'" { return 2; }
<ST_SECTION_RAW,ST_SECTION_VALUE>"]"TABS_AND_SPACES*NEWLINE? { return 3; }
<INITIAL>LABEL"["TABS_AND_SPACES* { return 4; }
<ST_OFFSET>TABS_AND_SPACES*"]" { return 5; }
<ST_DOUBLE_QUOTES,ST_SECTION_VALUE,ST_VALUE,ST_OFFSET,ST_VAR_FALLBACK>DOLLAR_CURLY { return 6; }
<ST_VARNAME>":-" { return 7; }
<ST_VARNAME>LABEL_CHAR { return 8; }
<ST_VARNAME,ST_VAR_FALLBACK>"}" { return 9; }
<INITIAL,ST_VALUE>("true"|"on"|"yes")TABS_AND_SPACES* { return 10; }
<INITIAL,ST_VALUE>("false"|"off"|"no"|"none")TABS_AND_SPACES* { return 11; }
<INITIAL,ST_VALUE>("null")TABS_AND_SPACES* { return 12; }
<INITIAL>LABEL { return 13; }
<INITIAL>TABS_AND_SPACES*[=]TABS_AND_SPACES* { return 14; }
<ST_RAW>RAW_VALUE_CHARS { return 15; }
<ST_SECTION_RAW>SECTION_RAW_CHARS+ { return 16; }
<ST_VALUE,ST_RAW>TABS_AND_SPACES*NEWLINE { return 17; }
<ST_SECTION_VALUE,ST_VALUE,ST_VAR_FALLBACK,ST_OFFSET>CONSTANT { return 18; }
<ST_SECTION_VALUE,ST_VALUE,ST_VAR_FALLBACK,ST_OFFSET>NUMBER { return 19; }
<INITIAL>TOKENS { return 20; }
<ST_VALUE>OPERATORS TABS_AND_SPACES* { return 21; }
<ST_VALUE>[=] { return 22; }
<ST_VALUE>VALUE_CHARS+ { return 23; }
<ST_VAR_FALLBACK>FALLBACK_CHARS+ { return 24; }
<ST_SECTION_VALUE,ST_OFFSET>SECTION_VALUE_CHARS+ { return 25; }
<ST_SECTION_VALUE,ST_VALUE,ST_VAR_FALLBACK,ST_OFFSET>TABS_AND_SPACES*["] { return 26; }
<ST_DOUBLE_QUOTES>["]TABS_AND_SPACES* { return 27; }
<ST_DOUBLE_QUOTES>[^] { return 28; }
<ST_SECTION_VALUE,ST_VALUE,ST_OFFSET,ST_VAR_FALLBACK>WHITESPACE { return 29; }
<INITIAL,ST_RAW>TABS_AND_SPACES+ { return 30; }
<INITIAL>TABS_AND_SPACES*NEWLINE { return 31; }
<INITIAL,ST_VALUE,ST_RAW>TABS_AND_SPACES*[;][^\r\n]*NEWLINE { return 32; }
<ST_VALUE,ST_RAW>[^] { return 33; }
<*>[^] { return 0; }
*/
}
