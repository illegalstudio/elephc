#!/bin/bash
# Turns the tables of bison's p2.c (generated from php-src Zend/zend_ini_parser.y) into Rust.
src=$1
out=$2
{
  echo "//! Purpose:"
  echo "//! The LALR tables bison generated for php-src's \`Zend/zend_ini_parser.y\` (bison 3.8, 76 states,"
  echo "//! 53 rules), transcribed verbatim so the parser reports php's exact syntax errors."
  echo "//!"
  echo "//! Called from:"
  echo "//! - \`crate::parser\`."
  echo "//!"
  echo "//! Key details:"
  echo "//! - Generated from bison's C output; regenerate with \`gen_tables.sh\` if the grammar moves."
  echo "//! - Symbol numbers follow bison's \`yysymbol_kind_t\`: terminals first, then nonterminals."
  echo
  for t in yytranslate yypact yydefact yypgoto yydefgoto yytable yycheck yyr1 yyr2; do
    n=$(grep -n "^static const yytype_int[0-9]* $t\[\]" "$src" | cut -d: -f1)
    body=$(sed -n "$((n+2)),/^};/p" "$src" | sed '$d' | tr -d ' \n')
    count=$(echo "$body" | tr ',' '\n' | grep -c .)
    upper=$(echo "$t" | tr 'a-z' 'A-Z')
    echo "pub(crate) const $upper: [i16; $count] = ["
    echo "$body" | tr ',' '\n' | grep . | paste -sd, - | sed "s/,/, /g" | fold -w 96 -s | sed "s/^/    /; s/ *$//"
    echo "];"
    echo
  done
} > "$out"
