//! Purpose:
//! Emits `__rt_ini_parse`, the LALR driver of the ini parser: bison's `yyparse()` over the
//! tables of `Zend/zend_ini_parser.y`.
//!
//! Called from:
//! - `__rt_parse_ini_core` (`super`), once per parse.
//!
//! Key details:
//! - Answers 0 when the input is accepted, 1 on a syntax error and 2 when the stacks would
//!   pass bison's `YYMAXDEPTH`, its "memory exhausted".
//! - The grammar has no error rules, so the first syntax error aborts the parse, as php-src's
//!   does. Before answering 1 the driver records the symbols bison's `yysyntax_error()` names:
//!   the unexpected lookahead, then the expected tokens of the state, or none of them when
//!   there are more than four.
//! - A reduction copies `$1` into the context's `yyval` (bison's default `$$ = $1`), lets
//!   `__rt_ini_action` rewrite it, pops the right-hand side and pushes `yyval` with the goto
//!   state.

use super::layout::*;
use super::ops::{self, CTX};
use super::tables::*;
use crate::codegen_support::runtime::portable::{Asm, Cond};
use crate::codegen_support::{abi, emit::Emitter};

/// The driver's symbol.
pub(super) const PARSE: &str = "__rt_ini_parse";

/// bison's `YYEMPTY`: no lookahead read yet.
const EMPTY: i64 = -2;
/// bison's `YYSYMBOL_YYerror`, never reported as expected.
const SYM_ERROR: i64 = 1;
/// The most symbols a syntax error names.
const ERR_MAX: i64 = 5;

// Frame slots.
const STATE: usize = 16;
const CHAR: usize = 24;
const RULE: usize = 32;
const N: usize = 40;
const FRAME: usize = 64;

/// Emits `__rt_ini_parse(ctx)`.
pub(crate) fn emit_ini_parse(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: ini parser driver ---");
    emitter.label_global(PARSE);
    abi::emit_frame_prologue(emitter, FRAME);
    let mut a = Asm::new(emitter, PARSE);
    let [t0, t1, t2, t3, t4, _] = a.t;
    let ret = a.ret;
    let context = a.arg(0);
    a.store(context, CTX);
    a.li(t0, 0);
    a.store(t0, STATE);
    ops::ctx_store(&mut a, t0, C_SP, t1);
    a.li(t0, EMPTY);
    a.store(t0, CHAR);

    a.label("setstate");
    a.note("-- push the state; past YYMAXDEPTH entries bison's stack is exhausted --");
    a.load(t4, CTX);
    a.load_word(t0, t4, C_SS);
    a.load_word(t1, t4, C_SP);
    a.load(t2, STATE);
    a.mov(t3, t1);
    a.shl(t3, 3);
    a.add(t0, t3);
    a.store_word(t2, t0, 0);
    a.li(t3, YYMAXDEPTH - 1);
    a.br(Cond::Ge, t1, t3, "exhausted");
    a.bri(Cond::Eq, t2, YYFINAL, "accept");

    a.note("-- yybackup: the action of the state, with a lookahead when it needs one --");
    a.load(t2, STATE);
    load_table(&mut a, t0, PACT_TABLE, t2, 2, t1);
    a.bri(Cond::Eq, t0, YYPACT_NINF, "default");
    a.load(t1, CHAR);
    a.bri(Cond::Ne, t1, EMPTY, "lookahead");
    a.store(t0, N);
    let context = a.arg(0);
    a.load(context, CTX);
    a.call(super::scanner::LEX);
    a.store(ret, CHAR);
    a.load(t0, N);
    a.load(t1, CHAR);
    a.label("lookahead");
    a.add(t0, t1);
    a.bri(Cond::Lt, t0, 0, "default");
    a.bri(Cond::Gt, t0, YYLAST, "default");
    load_table(&mut a, t2, CHECK_TABLE, t0, 2, t3);
    a.br(Cond::Ne, t2, t1, "default");
    load_table(&mut a, t2, TABLE_TABLE, t0, 2, t3);
    a.bri(Cond::Gt, t2, 0, "shift");
    a.li(t0, 0);
    a.sub(t0, t2);
    a.store(t0, RULE);
    a.jmp("reduce");

    a.label("shift");
    a.store(t2, STATE);
    a.load(t4, CTX);
    a.load_word(t1, t4, C_SP);
    a.addi(t1, 1);
    a.store_word(t1, t4, C_SP);
    value_address(&mut a, t0, t4, t1);
    for word in [V_TYPE, V_A, V_B, V_EXTRA] {
        a.load_word(t2, t4, C_LVAL + word);
        a.store_word(t2, t0, word);
    }
    a.li(t0, EMPTY);
    a.store(t0, CHAR);
    a.jmp("setstate");

    a.label("default");
    a.load(t2, STATE);
    load_table(&mut a, t0, DEFACT_TABLE, t2, 1, t1);
    a.bri(Cond::Eq, t0, 0, "error");
    a.store(t0, RULE);

    a.label("reduce");
    a.note("-- yyval = $1, then the rule's action --");
    a.load(t2, RULE);
    load_table(&mut a, t3, R2_TABLE, t2, 1, t1);
    a.load(t4, CTX);
    a.load_word(t1, t4, C_SP);
    a.addi(t1, 1);
    a.sub(t1, t3);
    value_address(&mut a, t0, t4, t1);
    for word in [V_TYPE, V_A, V_B, V_EXTRA] {
        a.load_word(t2, t0, word);
        a.store_word(t2, t4, C_YYVAL + word);
    }
    let (context, rule) = (a.arg(0), a.arg(1));
    a.load(rule, RULE);
    a.load(context, CTX);
    a.call(super::actions::ACTION);
    a.note("-- pop the right-hand side, then the goto of its left-hand side --");
    a.load(t2, RULE);
    load_table(&mut a, t3, R2_TABLE, t2, 1, t1);
    a.load(t4, CTX);
    a.load_word(t1, t4, C_SP);
    a.sub(t1, t3);
    a.store_word(t1, t4, C_SP);
    a.load_word(t0, t4, C_SS);
    a.shl(t1, 3);
    a.add(t0, t1);
    a.load_word(t3, t0, 0);
    a.load(t2, RULE);
    load_table(&mut a, t0, R1_TABLE, t2, 1, t1);
    a.subi(t0, YYNTOKENS as u32);
    a.store(t0, N);
    load_table(&mut a, t1, PGOTO_TABLE, t0, 2, t2);
    a.add(t1, t3);
    a.bri(Cond::Lt, t1, 0, "defgoto");
    a.bri(Cond::Gt, t1, YYLAST, "defgoto");
    load_table(&mut a, t2, CHECK_TABLE, t1, 2, t0);
    a.br(Cond::Ne, t2, t3, "defgoto");
    load_table(&mut a, t2, TABLE_TABLE, t1, 2, t0);
    a.jmp("goto");
    a.label("defgoto");
    a.load(t0, N);
    load_table(&mut a, t2, DEFGOTO_TABLE, t0, 1, t1);
    a.label("goto");
    a.store(t2, STATE);
    a.load(t4, CTX);
    a.load_word(t1, t4, C_SP);
    a.addi(t1, 1);
    a.store_word(t1, t4, C_SP);
    value_address(&mut a, t0, t4, t1);
    for word in [V_TYPE, V_A, V_B, V_EXTRA] {
        a.load_word(t2, t4, C_YYVAL + word);
        a.store_word(t2, t0, word);
    }
    a.jmp("setstate");

    emit_error(&mut a);

    a.label("accept");
    a.li(ret, 0);
    a.jmp("done");
    a.label("exhausted");
    a.li(ret, 2);
    a.label("done");
    abi::emit_frame_restore(a.e, FRAME);
    abi::emit_return(a.e);
}

/// Loads the entry `index` of the table `symbol`, whose entries are `width` bytes (1 unsigned,
/// 2 signed), into `dst`; `scratch` is clobbered.
fn load_table(a: &mut Asm<'_>, dst: &str, symbol: &str, index: &str, width: u8, scratch: &str) {
    a.symbol(dst, symbol);
    if width == 1 {
        a.ldrb(dst, dst, index);
    } else {
        a.mov(scratch, index);
        a.shl(scratch, 1);
        a.load_le(dst, dst, scratch, 2);
        a.sign_extend(dst, 2);
    }
}

/// Loads the address of the value stack entry `index` of the context in `context` into `dst`.
fn value_address(a: &mut Asm<'_>, dst: &str, context: &str, index: &str) {
    a.load_word(dst, context, C_VS);
    a.shl(index, VALUE_SHIFT);
    a.add(dst, index);
    a.shr(index, VALUE_SHIFT);
}

/// Records the symbols of a syntax error and answers 1, as bison's `yysyntax_error()` picks
/// them: the lookahead, then each token whose `yycheck` entry matches in the state's row.
fn emit_error(a: &mut Asm<'_>) {
    let [t0, t1, t2, t3, t4, t5] = a.t;
    let ret = a.ret;
    a.label("error");
    a.load(t4, CTX);
    a.li(t5, 0);
    a.load(t1, CHAR);
    a.bri(Cond::Eq, t1, EMPTY, "error_count");
    a.store_word(t1, t4, C_ERR_SYMS);
    a.li(t5, 1);
    a.load(t2, STATE);
    load_table(a, t0, PACT_TABLE, t2, 2, t1);
    a.bri(Cond::Eq, t0, YYPACT_NINF, "error_count");
    a.store(t0, N);
    a.note("-- skip the first -yyn entries, and stay within yycheck and the token range --");
    a.li(t1, 0);
    a.bri(Cond::Ge, t0, 0, "error_begin");
    a.sub(t1, t0);
    a.label("error_begin");
    a.label("error_next");
    a.load(t0, N);
    a.li(t2, YYLAST + 1);
    a.sub(t2, t0);
    a.bri(Cond::Le, t2, YYNTOKENS, "error_bound");
    a.li(t2, YYNTOKENS);
    a.label("error_bound");
    a.br(Cond::Ge, t1, t2, "error_count");
    a.mov(t3, t1);
    a.add(t3, t0);
    load_table(a, t2, CHECK_TABLE, t3, 2, t0);
    a.br(Cond::Ne, t2, t1, "error_skip");
    a.bri(Cond::Eq, t1, SYM_ERROR, "error_skip");
    a.note("-- a fifth expected token means bison names none of them --");
    a.bri(Cond::Ne, t5, ERR_MAX, "error_add");
    a.li(t5, 1);
    a.jmp("error_count");
    a.label("error_add");
    a.mov(t3, t5);
    a.shl(t3, 3);
    a.add(t3, t4);
    a.store_word(t1, t3, C_ERR_SYMS);
    a.addi(t5, 1);
    a.label("error_skip");
    a.addi(t1, 1);
    a.jmp("error_next");
    a.label("error_count");
    a.store_word(t5, t4, C_ERR_COUNT);
    a.li(ret, 1);
    a.jmp("done");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Verifies every target emits the driver with the tables and routines it calls.
    #[test]
    fn driver_is_emitted_for_every_target() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).expect("supported target");
            let mut emitter = Emitter::new(target);
            emit_ini_parse(&mut emitter);
            let assembly = emitter.output();
            for symbol in [
                PARSE,
                super::super::scanner::LEX,
                super::super::actions::ACTION,
                PACT_TABLE,
                DEFACT_TABLE,
                TABLE_TABLE,
                CHECK_TABLE,
                PGOTO_TABLE,
                DEFGOTO_TABLE,
                R1_TABLE,
                R2_TABLE,
            ] {
                assert!(assembly.contains(symbol), "{name}: {symbol}");
            }
        }
    }
}
