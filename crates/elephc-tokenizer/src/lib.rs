//! Purpose:
//! Exports the standalone tokenizer bridge without embedding its C symbols in Magician.
//!
//! Called from:
//! - Compiled PHP through the tokenizer prelude's extern declarations.
//!
//! Key details:
//! - Magician depends directly on the shared engine, avoiding duplicate C ABI symbols.
//! - The bridge owns snapshots while the engine owns lexical and parse semantics.
//! - The highlight snapshot is charged against the program's `memory_limit` through
//!   `elephc-memory-contract`; the crate's own tests resolve the host through its `test_host!`.

pub mod abi;

#[cfg(test)]
elephc_memory_contract::test_host!();
pub use elephc_chopper::syntax::php_tokenizer::{
    token_name, tokenize, tokenize_with_warnings, ParseError, Token, TokenizeOutput, Warning, TOKEN_PARSE,
};
