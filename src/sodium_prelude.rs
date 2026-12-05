//! Purpose:
//! Injects PHP's `ext/sodium` surface as synthetic AST declarations over the
//! `elephc_sodium` bridge and the managed `libsodium` native package.
//!
//! Called from:
//! - `crate::pipeline::compile()` after include resolution and before name resolution.
//! - The codegen test harness through the same pipeline.
//!
//! Key details:
//! - Injection is pay-for-use: a program that never names a `sodium_*` function, a
//!   `SODIUM_*`/`PASSWORD_ARGON2*` constant or `SodiumException` declares nothing, links
//!   no bridge and requires no native package. `--with-sodium` forces the whole surface for
//!   opaque dynamic use. The core `password_*` bcrypt provider lives in `password_prelude`
//!   and never depends on this module.
//! - Everything here is built with `crate::synthetic_class` nodes and the parser AST;
//!   no PHP source text is parsed at compile time.
//! - The bridge crosses the C boundary as hexadecimal text because Elephc's `char*`
//!   extern ABI truncates embedded NUL bytes.

mod constants;
mod detect;
pub(crate) mod dsl;
mod mutators;
mod functions;
mod password;
mod php86;
mod spec;
mod validators;

use crate::parser::ast::{CType, Program, Stmt};
use crate::synthetic_class::{class, extern_fn};

pub(crate) use detect::program_uses_sodium;

/// Injects the sodium surface when the program references it or `--with-sodium` forces it.
pub fn inject_if_used(
    mut program: Program,
    force: bool,
    inventory: &mut crate::optimize::reachability::PreludeInventory,
) -> Program {
    if !force && !detect::program_uses_sodium(&program) {
        return program;
    }
    let mut declarations = declarations();
    inventory.record_program("sodium", &declarations);
    declarations.append(&mut program);
    declarations
}

/// Builds every declaration the injected sodium surface contributes.
pub(crate) fn declarations() -> Vec<Stmt> {
    let php86 = crate::codegen_support::compile_php_version()
        >= crate::php_version::PhpVersion::Php86;
    let mut program = extern_declarations();
    program.extend(constants::declarations(php86));
    program.push(class("SodiumException").extends("Exception").build());
    program.extend(validators::declarations());
    program.extend(functions::declarations());
    program.extend(functions::framing_helpers());
    if php86 {
        program.extend(php86::declarations());
    }
    program.extend(mutators::declarations());
    program.extend(password::helpers());
    program
}

/// The bridge symbols the prelude calls.
fn extern_declarations() -> Vec<Stmt> {
    let mut declarations = vec![
        extern_fn("elephc_sodium_call", "elephc_sodium")
            .param("op", CType::Str)
            .param("a0", CType::Str)
            .param("a1", CType::Str)
            .param("a2", CType::Str)
            .param("a3", CType::Str)
            .param("i0", CType::Int)
            .param("i1", CType::Int)
            .param("i2", CType::Int)
            .returns(CType::Str)
            .build(),
        extern_fn("elephc_sodium_pwhash", "elephc_sodium")
            .param("password", CType::Str)
            .param("salt", CType::Str)
            .param("length", CType::Int)
            .param("opslimit", CType::Int)
            .param("memlimit", CType::Int)
            .param("algorithm", CType::Int)
            .returns(CType::Str)
            .build(),
        extern_fn("elephc_sodium_pwhash_str_alg", "elephc_sodium")
            .param("password", CType::Str)
            .param("opslimit", CType::Int)
            .param("memlimit", CType::Int)
            .param("algorithm", CType::Int)
            .returns(CType::Str)
            .build(),
    ];
    // PHP 8.6's XOF, IPcrypt, KEM and IP-address families use a raw pointer/length ABI:
    // their operands and outputs are binary, so the 8.5 hexadecimal packet encoding does
    // not apply. `elephc_sodium_last_len` publishes the byte length of the most recent
    // pointer result on the calling thread.
    let ptr_return = || CType::Ptr;
    let binary = || CType::Str;
    let count = || CType::Int;
    for (name, params, returns) in [
        ("elephc_sodium_shake128", vec![("length", count()), ("message", binary()), ("message_len", count())], ptr_return()),
        ("elephc_sodium_shake256", vec![("length", count()), ("message", binary()), ("message_len", count())], ptr_return()),
        ("elephc_sodium_shake128_init", vec![("domain", count())], count()),
        ("elephc_sodium_shake128_update", vec![("handle", count()), ("message", binary()), ("message_len", count())], count()),
        ("elephc_sodium_shake128_squeeze", vec![("handle", count()), ("length", count())], ptr_return()),
        ("elephc_sodium_shake128_drop", vec![("handle", count())], CType::Void),
        ("elephc_sodium_shake256_init", vec![("domain", count())], count()),
        ("elephc_sodium_shake256_update", vec![("handle", count()), ("message", binary()), ("message_len", count())], count()),
        ("elephc_sodium_shake256_squeeze", vec![("handle", count()), ("length", count())], ptr_return()),
        ("elephc_sodium_shake256_drop", vec![("handle", count())], CType::Void),
        ("elephc_sodium_turboshake128", vec![("length", count()), ("message", binary()), ("message_len", count())], ptr_return()),
        ("elephc_sodium_turboshake256", vec![("length", count()), ("message", binary()), ("message_len", count())], ptr_return()),
        ("elephc_sodium_turboshake128_init", vec![("domain", count())], count()),
        ("elephc_sodium_turboshake128_update", vec![("handle", count()), ("message", binary()), ("message_len", count())], count()),
        ("elephc_sodium_turboshake128_squeeze", vec![("handle", count()), ("length", count())], ptr_return()),
        ("elephc_sodium_turboshake128_drop", vec![("handle", count())], CType::Void),
        ("elephc_sodium_turboshake256_init", vec![("domain", count())], count()),
        ("elephc_sodium_turboshake256_update", vec![("handle", count()), ("message", binary()), ("message_len", count())], count()),
        ("elephc_sodium_turboshake256_squeeze", vec![("handle", count()), ("length", count())], ptr_return()),
        ("elephc_sodium_turboshake256_drop", vec![("handle", count())], CType::Void),
        ("elephc_sodium_bin2ip", vec![("binary", binary()), ("len", count())], ptr_return()),
        ("elephc_sodium_ip2bin", vec![("text", binary()), ("len", count())], ptr_return()),
        ("elephc_sodium_ipcrypt_encrypt", vec![("binary", binary()), ("len", count()), ("key", binary()), ("key_len", count())], ptr_return()),
        ("elephc_sodium_ipcrypt_decrypt", vec![("binary", binary()), ("len", count()), ("key", binary()), ("key_len", count())], ptr_return()),
        ("elephc_sodium_ipcrypt_nd_encrypt", vec![("binary", binary()), ("len", count()), ("tweak", binary()), ("tweak_len", count()), ("key", binary()), ("key_len", count())], ptr_return()),
        ("elephc_sodium_ipcrypt_nd_decrypt", vec![("binary", binary()), ("len", count()), ("key", binary()), ("key_len", count())], ptr_return()),
        ("elephc_sodium_ipcrypt_ndx_encrypt", vec![("binary", binary()), ("len", count()), ("tweak", binary()), ("tweak_len", count()), ("key", binary()), ("key_len", count())], ptr_return()),
        ("elephc_sodium_ipcrypt_ndx_decrypt", vec![("binary", binary()), ("len", count()), ("key", binary()), ("key_len", count())], ptr_return()),
        ("elephc_sodium_ipcrypt_pfx_encrypt", vec![("binary", binary()), ("len", count()), ("key", binary()), ("key_len", count())], ptr_return()),
        ("elephc_sodium_ipcrypt_pfx_decrypt", vec![("binary", binary()), ("len", count()), ("key", binary()), ("key_len", count())], ptr_return()),
        ("elephc_sodium_kem_keypair", vec![], ptr_return()),
        ("elephc_sodium_kem_seed_keypair", vec![("seed", binary()), ("seed_len", count())], ptr_return()),
        ("elephc_sodium_kem_enc", vec![("public_key", binary()), ("public_key_len", count())], ptr_return()),
        ("elephc_sodium_kem_dec", vec![("ciphertext", binary()), ("ciphertext_len", count()), ("secret_key", binary()), ("secret_key_len", count())], ptr_return()),
        ("elephc_sodium_kem_mlkem768_keypair", vec![], ptr_return()),
        ("elephc_sodium_kem_mlkem768_seed_keypair", vec![("seed", binary()), ("seed_len", count())], ptr_return()),
        ("elephc_sodium_kem_mlkem768_enc", vec![("public_key", binary()), ("public_key_len", count())], ptr_return()),
        ("elephc_sodium_kem_mlkem768_dec", vec![("ciphertext", binary()), ("ciphertext_len", count()), ("secret_key", binary()), ("secret_key_len", count())], ptr_return()),
        ("elephc_sodium_last_len", vec![], count()),
    ] {
        let mut builder = extern_fn(name, "elephc_sodium");
        for (param, ty) in params {
            builder = builder.param(param, ty);
        }
        declarations.push(builder.returns(returns).build());
    }
    declarations
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::ast::StmtKind;

    /// Verifies the synthetic surface declares the exception and every helper.
    #[test]
    fn declarations_cover_the_whole_surface() {
        let previous = crate::codegen_support::compile_php_version();
        crate::codegen_support::set_compile_profile(crate::php_version::PhpVersion::Php86, false);
        let program = declarations();
        crate::codegen_support::set_compile_profile(previous, false);
        let mut classes = Vec::new();
        let mut functions = std::collections::HashSet::new();
        for statement in &program {
            match &statement.kind {
                StmtKind::ClassDecl { name, .. } => classes.push(name.as_str()),
                StmtKind::FunctionDecl { name, .. } => {
                    functions.insert(name.as_str());
                }
                _ => {}
            }
        }
        assert!(classes.contains(&"SodiumException"));
        for name in elephc_builtin_contract::SODIUM_FUNCTIONS {
            if elephc_builtin_contract::SODIUM_PHP86_FUNCTIONS.contains(name) {
                assert!(functions.contains(name), "missing PHP 8.6 function {name}");
                continue;
            }
            let helper = format!("__elephc_sodium_{}", name.trim_start_matches("sodium_"));
            assert!(functions.contains(helper.as_str()), "missing {helper}");
        }
    }

    /// Verifies the detector recognizes calls and the exception class.
    #[test]
    fn detector_matches_calls_and_the_class() {
        assert!(uses("<?php echo sodium_bin2hex('x');"));
        assert!(uses("<?php echo \\sodium_bin2hex('x');"));
        assert!(uses("<?php echo \\App\\sodium_bin2hex('x');"));
        assert!(uses("<?php try {} catch (SodiumException $e) {}"));
        assert!(uses("<?php $x = new \\SodiumException('x');"));
    }

    /// Verifies indirect callables and integer Argon2 selectors inject the same surface.
    #[test]
    fn detector_matches_indirect_callables_and_argon2_selectors() {
        assert!(uses("<?php $f = 'sodium_memzero'; $z = 'x'; $f($z);"));
        assert!(uses(
            "<?php function apply(callable $c) { $c('x'); } apply('sodium_bin2hex');"
        ));
        assert!(uses("<?php echo password_hash('x', 2, ['time_cost' => 1]);"));
        assert!(uses("<?php echo password_hash('x', 3, ['time_cost' => 1]);"));
    }

    /// Verifies unrelated names do not pull the prelude or the bridge in.
    #[test]
    fn detector_rejects_unrelated_programs() {
        assert!(!uses("<?php echo sodium_chloride();"));
        assert!(!uses("<?php function sodium_helper(): int { return 1; } echo sodium_helper();"));
        assert!(!uses("<?php echo 1 + 2;"));
        assert!(!uses("<?php echo 'sodium_memzero';"));
        assert!(!uses("<?php $f = 'sodium_chloride'; $f();"));
        assert!(!uses("<?php echo 'argon2i';"));
    }

    /// Parses one fixture and asks the real detector.
    fn uses(source: &str) -> bool {
        let tokens = crate::lexer::tokenize(source).expect("fixture tokenizes");
        let program = crate::parser::parse(&tokens).expect("fixture parses");
        detect::program_uses_sodium(&program)
    }
}
