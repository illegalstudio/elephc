//! Purpose:
//! Unit tests for `crypt()`: every algorithm, its malformed settings and the failure strings,
//! against results PHP 8.5 produced.
//!
//! Called from:
//! - `cargo test -p elephc-crypto` through Rust's test harness.
//!
//! Key details:
//! - `PHP_VECTORS` was produced by running PHP 8.5's `crypt()` on each password and salt; the
//!   costs and round counts stay small so the debug-build tests run quickly.

use super::{blowfish_tables::INIT_P, crypt, elephc_crypto_crypt, MAX_OUTPUT_LEN};

/// Password, salt and PHP 8.5's `crypt()` result.
const PHP_VECTORS: &[(&[u8], &[u8], &[u8])] = &[
    (b"rasmuslerdorf", b"rl", b"rl.3StKT.4T8M"),
    (b"", b"ab", b"abmF1QH4PEr.E"),
    (b"password", b"a", b"*0"),
    (b"x", b"", b"*0"),
    (b"password", b"a!", b"*0"),
    (b"password", b"a$", b"*0"),
    (b"longerthaneight", b"ab", b"abNyxOnyxSgjw"),
    (b"longerth", b"ab", b"abNyxOnyxSgjw"),
    (b"p\xe4ss\xffw\x80rd", b"zz", b"zz4Gu9PfASqzo"),
    (b"ab\x00cd", b"xy", b"xymY.41uuaUPE"),
    (b"ab", b"xy", b"xymY.41uuaUPE"),
    (b"password", b"*0", b"*1"),
    (b"password", b"*1", b"*0"),
    (b"password", b"*0abc", b"*1"),
    (b"password", b"*", b"*0"),
    (b"password", b"./", b"./xZjzHv5vzVE"),
    (b"password", b"9Z", b"9ZannrMrxnYUo"),
    (b"password", b"xy\x00zz", b"xyAjYtmfRYx/."),
    (b"password", b"abcdefgh", b"abJnggxhB/yWI"),
    (b"rasmuslerdorf", b"_J9..rasm", b"_J9..rasmBYk8r9AiWNc"),
    (b"password", b"_J9..", b"*0"),
    (b"password", b"_J9..ab", b"*0"),
    (b"password", b"_....", b"*0"),
    (b"password", b"_....abcd", b"*0"),
    (b"password", b"_J9..ra!m", b"*0"),
    (b"password", b"_J!..rasm", b"*0"),
    (b"abcdefghijabcdefghijabcdefghijabcdefghijabcdefghijabcdefghijabcdefghijabcdefghijabcdefghijabcdefghijabcdefghijabcdefghijabcdefghij", b"_J9..rasm", b"_J9..rasmSARurcrZ4FM"),
    (b"p\xe4ss\xffw\x80rd", b"_J9..rasm", b"_J9..rasmRxP7CMZNz62"),
    (b"", b"_J9..rasm", b"_J9..rasmTB5D3hoAd8A"),
    (b"password", b"_", b"*0"),
    (b"password", b"_1234567890", b"_12345678smc5mG9G.9Y"),
    (b"password", b"_/...abcd", b"_/...abcdJZJP1o1hSpg"),
    (b"rasmuslerdorf", b"$1$rasmusle$", b"$1$rasmusle$rISCgZzpwk3UhDidwXvin0"),
    (b"rasmuslerdorf", b"$1$rasmuslerdorf$", b"$1$rasmusle$rISCgZzpwk3UhDidwXvin0"),
    (b"rasmuslerdorf", b"$1$", b"$1$$9FgrOJK8xP1TnARfMcxvR."),
    (b"rasmuslerdorf", b"$1$$", b"$1$$9FgrOJK8xP1TnARfMcxvR."),
    (b"rasmuslerdorf", b"$1$ab$cd", b"$1$ab$afVUJB9fSnAcrrT4h6n7P/"),
    (b"", b"$1$salt$", b"$1$salt$UsdFqFVB.FsuinRDK5eE.."),
    (b"abcdefghijabcdefghijabcdefghijabcdefghijabcdefghijabcdefghijabcdefghijabcdefghijabcdefghijabcdefghijabcdefghijabcdefghijabcdefghij", b"$1$salt$", b"$1$salt$RFgVKA0Ca58c6DDm0nK0q0"),
    (b"p\xe4ss\xffw\x80rd", b"$1$salt$", b"$1$salt$1/cQusN1kzzFoV4rq9xh.0"),
    (b"rasmuslerdorf", b"$1$sa!t", b"$1$sa!t$atBPe3kjbRA/ljUBM4YBz."),
    (b"x", b"$1", b"*0"),
    (b"rasmuslerdorf", b"$2a$07$usesomesillystringforsalt$", b"$2a$07$usesomesillystringfore2uDLvp1Ii2e./U9C8sBjqp8I90dH6hi"),
    (b"rasmuslerdorf", b"$2y$07$usesomesillystringforsalt$", b"$2y$07$usesomesillystringfore2uDLvp1Ii2e./U9C8sBjqp8I90dH6hi"),
    (b"rasmuslerdorf", b"$2b$07$usesomesillystringforsalt$", b"$2b$07$usesomesillystringfore2uDLvp1Ii2e./U9C8sBjqp8I90dH6hi"),
    (b"rasmuslerdorf", b"$2x$07$usesomesillystringforsalt$", b"$2x$07$usesomesillystringfore2uDLvp1Ii2e./U9C8sBjqp8I90dH6hi"),
    (b"p\xe4ss\xffw\x80rd", b"$2a$05$usesomesillystringforsalt$", b"$2a$05$usesomesillystringforelaTxpyvPiPTPZJwZZbvQHjhLZJMe/o."),
    (b"p\xe4ss\xffw\x80rd", b"$2x$05$usesomesillystringforsalt$", b"$2x$05$usesomesillystringforea7Pxc.6UYDOQ/gpdmKTTO9LCNRAsKaW"),
    (b"p\xe4ss\xffw\x80rd", b"$2y$05$usesomesillystringforsalt$", b"$2y$05$usesomesillystringforelaTxpyvPiPTPZJwZZbvQHjhLZJMe/o."),
    (b"p\xe4ss\xffw\x80rd", b"$2b$05$usesomesillystringforsalt$", b"$2b$05$usesomesillystringforelaTxpyvPiPTPZJwZZbvQHjhLZJMe/o."),
    (b"\xff\xa334\xff\xff\xff\xa3345", b"$2a$05$/OK.fbVrR/bpIqNJ5ianF.", b"$2a$05$/OK.fbVrR/bpIqNJ5ianF.ZC1JEJ8Z4gPfpe1JOr/oyPXTWl9EFd."),
    (b"\xff\xa334\xff\xff\xff\xa3345", b"$2x$05$/OK.fbVrR/bpIqNJ5ianF.", b"$2x$05$/OK.fbVrR/bpIqNJ5ianF.o./n25XVfn6oAPaUvHe.Csk4zRfsYPi"),
    (b"\xa3", b"$2a$05$/OK.fbVrR/bpIqNJ5ianF.", b"$2a$05$/OK.fbVrR/bpIqNJ5ianF.Sa7shbm4.OzKpvFnX1pQLmQW96oUlCq"),
    (b"password", b"$2y$03$usesomesillystringforsalt$", b"*0"),
    (b"password", b"$2y$04$usesomesillystringforsalt$", b"$2y$04$usesomesillystringfore7hnbRJHxXVLeakoG8K30oukPsA.ztMG"),
    (b"password", b"$2y$32$usesomesillystringforsalt$", b"*0"),
    (b"password", b"$2y$31x", b"*0"),
    (b"password", b"$2y$04$short", b"*0"),
    (b"password", b"$2y$04$usesomesillystringforsal", b"$2y$04$usesomesillystringfore7hnbRJHxXVLeakoG8K30oukPsA.ztMG"),
    (b"password", b"$2y$04$usesomesillystringforsalu", b"$2y$04$usesomesillystringfore7hnbRJHxXVLeakoG8K30oukPsA.ztMG"),
    (b"password", b"$2y$04$usesomesillystringforsale", b"$2y$04$usesomesillystringfore7hnbRJHxXVLeakoG8K30oukPsA.ztMG"),
    (b"password", b"$2y$04$usesomesillystring!orsalt$", b"*0"),
    (b"password", b"$2z$04$usesomesillystringforsalt$", b"*0"),
    (b"password", b"$2$04$usesomesillystringforsalt$", b"*0"),
    (b"password", b"$2y$4$usesomesillystringforsalt$", b"*0"),
    (b"password", b"$2y$04usesomesillystringforsalt$", b"*0"),
    (b"xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx", b"$2y$04$usesomesillystringforsalt$", b"$2y$04$usesomesillystringforeLQzDoy/BExJ3NQCJ/YLqR7xD11t27hG"),
    (b"xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxy", b"$2y$04$usesomesillystringforsalt$", b"$2y$04$usesomesillystringforeLQzDoy/BExJ3NQCJ/YLqR7xD11t27hG"),
    (b"", b"$2y$04$usesomesillystringforsalt$", b"$2y$04$usesomesillystringforeJOKsEyqm5Xqa9NOqjMagJmioZQ0VGm2"),
    (b"password", b"$2y$04$usesomesillystringforsalt$extra", b"$2y$04$usesomesillystringfore7hnbRJHxXVLeakoG8K30oukPsA.ztMG"),
    (b"password", b"$2a$04$......................", b"$2a$04$......................LAtw7/ohmmBAhnXqmkuIz83Rl5Qdjhm"),
    (b"rasmuslerdorf", b"$5$rounds=5000$usesomesillystringforsalt$", b"$5$rounds=5000$usesomesillystri$KqJWpanXZHKq2BOB43TSaYhEWsQ1Lr5QNyPCDH/Tp.6"),
    (b"rasmuslerdorf", b"$6$rounds=5000$usesomesillystringforsalt$", b"$6$rounds=5000$usesomesillystri$D4IrlXatmP7rx3P3InaxBeoomnAihCKRVQP22JZ6EY47Wc6BkroIuUUBOov1i.S5KPgErtP/EN5mcO.ChWQW21"),
    (b"rasmuslerdorf", b"$5$saltstring", b"$5$saltstring$5/uwT5oC8mZziOP/YxVU0p/Oe8h6k21jA.t0vAGkz59"),
    (b"rasmuslerdorf", b"$6$saltstring", b"$6$saltstring$jRRe28CuYa4mk/iQwLNsE.29duEG6zP5eGsoozlYu/Qi9y6utgXWQQxeFF48eVCDq9b1ysyTDbTk7pLr4P6Kd."),
    (b"rasmuslerdorf", b"$5$", b"$5$$iNDkkivE3lgzLZm7oxVAs0EnePJe7RknXA9Vx.my4Z7"),
    (b"rasmuslerdorf", b"$6$$", b"$6$$OpUmkcCxZVku4Cb.r0CIzgwujSscSMTTJS75xY6Xgg9ovF6v/KNlRDFEbVNnG34X/dcHRf3KVsi4w.IYCJbr9."),
    (b"rasmuslerdorf", b"$5$rounds=999$salt$", b"*0"),
    (b"rasmuslerdorf", b"$6$rounds=1000$salt$", b"$6$rounds=1000$salt$3NI7zOKTbg.xiwC6wXiTbgdAyro6QfyB/4NFdQMCKmrObvKRclutnRHjtTWnvmQM66/B8x9RivvtIEU0KMFsF/"),
    (b"rasmuslerdorf", b"$6$rounds=1000000000$salt$", b"*0"),
    (b"rasmuslerdorf", b"$5$rounds=abc$salt$", b"$5$rounds=abc$j/E6e9mDEqoPWCvX02rcCbTCHerfjLL0lVMjJTe6/16"),
    (b"rasmuslerdorf", b"$6$rounds=1000", b"$6$rounds=1000$/cJLuinLCq2rk3DI7bUd.s.lbP6SZkNm7ILXg4AMD7bRVaGEft3c1wIu6XxhhM4leWVVzaqCLG6A0tcd3lmwk."),
    (b"rasmuslerdorf", b"$5$rounds=01000$salt$", b"$5$rounds=1000$salt$hSNtqcsqyveqOnSAX7lTxzZYMfIEc5/BbnyyTpmfGb3"),
    (b"rasmuslerdorf", b"$5$rounds=+1000$salt$", b"$5$rounds=1000$salt$hSNtqcsqyveqOnSAX7lTxzZYMfIEc5/BbnyyTpmfGb3"),
    (b"rasmuslerdorf", b"$5$rounds= 1000$salt$", b"$5$rounds=1000$salt$hSNtqcsqyveqOnSAX7lTxzZYMfIEc5/BbnyyTpmfGb3"),
    (b"rasmuslerdorf", b"$5$rounds=$salt$", b"*0"),
    (b"rasmuslerdorf", b"$6$rounds=18446744073709551617$salt$", b"*0"),
    (b"rasmuslerdorf", b"$5$rounds=-1$salt$", b"*0"),
    (b"abcdefghijabcdefghijabcdefghijabcdefghijabcdefghijabcdefghijabcdefghijabcdefghijabcdefghijabcdefghijabcdefghijabcdefghijabcdefghij", b"$5$salt$", b"$5$salt$efKjhORb25gz.oNRrQXM4K9mWM.LwhGNFuBH0yO6qO/"),
    (b"abcdefghijabcdefghijabcdefghijabcdefghijabcdefghijabcdefghijabcdefghijabcdefghijabcdefghijabcdefghijabcdefghijabcdefghijabcdefghij", b"$6$salt$", b"$6$salt$Dgp/Syp0TGmQGwI7UupVddnWgs4volohmEBPwuJA5WRzKYU9cDsDukIOFqCdDg//mxHAl3Y70o1vrj6af8LsA/"),
    (b"zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz", b"$6$salt$", b"$6$salt$V7q4ANjLiMtI2R6TP4S07EKEjHLdHSG9b8e0WGe4SpjuSNdacAZDlEDLSaLiEZXa.1OgApNBuf4ofDJyP8GH7/"),
    (b"p\xe4ss\xffw\x80rd", b"$6$salt$", b"$6$salt$mp0E1o3D1ZKMsDqDyVfv6aiYXfLWpLTdVQilncESLTNYHIv3hj2Rk9TuqpzZBARVwqHM2CjY4kK.lopB3MmxU."),
    (b"", b"$5$salt$", b"$5$salt$HrcUzzoef72uxM/YhTU5BAi419Fblqlq//zyM.rIOG0"),
    (b"rasmuslerdorf", b"$6$abcdefghijklmnopqrstuvwxyz$", b"$6$abcdefghijklmnop$utgjaqseXTk1THbK2sOauwjORN6KM/j2nsedzVlot9H96MVKfb0vHxhkAPzGV268VRhG2NFyIyP3/8.dGmHjS1"),
    (b"rasmuslerdorf", b"$6$sa!t\\x01$", b"$6$sa!t\\x01$3tpiKqy.Qs6MnrdMHrKQZLEdXZPXSjCA8xL6.tBs1XXt.QFZUbE1BFZpKZ8yYCjf8k/JJ5.mwIzztqy1Z1.Ql1"),
    (b"rasmuslerdorf", b"$6$sa\x80lt$", b"$6$sa\x80lt$NMT5WBECClIOxpOAZyMziP24vE5ILys1EaByET1okftH7PVf2R.LEOHpv2zWKqJxuqhm6M1MGZHgwNg.Qz7cd0"),
    (b"password", b"$3$abc", b"*0"),
    (b"password", b"$7$abc", b"*0"),
    (b"password", b"$", b"*0"),
    (b"password", b"$1", b"*0"),
    (b"password", b"$5", b"*0"),
    (b"password", b"$2", b"*0"),
    (b"password", b"$2y", b"*0"),
    (b"password", b"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa", b"aajfMKNH1hTm2"),
    (b"password", b"$6$ssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssssss", b"$6$ssssssssssssssss$7LReXbf5S3dWI5K/8aIa0pLwyZMOd1Hov10dwA9kVahjs2ZQxzZW6/OQ28PQZpUV0sYLvasu0QCp9m2z7emJp1"),
];

/// Renders bytes for an assertion message, escaping what is not printable ASCII.
fn show(bytes: &[u8]) -> String {
    bytes.escape_ascii().to_string()
}

/// Verifies every PHP-produced vector: the four DES, MD5, bcrypt and SHA-crypt families with
/// their malformed settings, NUL truncation, the `*0`/`*1` failure strings and unknown salts.
#[test]
fn crypt_matches_php_on_every_vector() {
    let mismatches: Vec<String> = PHP_VECTORS
        .iter()
        .enumerate()
        .filter_map(|(index, (password, salt, expected))| {
            let actual = crypt(password, salt);
            (actual != *expected).then(|| {
                format!("#{index} crypt({}, {}) = {}, PHP gives {}", show(password), show(salt), show(&actual), show(expected))
            })
        })
        .collect();
    assert!(mismatches.is_empty(), "{}", mismatches.join("\n"));
}

/// Verifies crypt_blowfish's own key-setup check: the `$2a$` countermeasure flips bit 16 of
/// the first word for a password the sign-extension bug collides with, and otherwise `$2a$`
/// and `$2y$` expand the same key.
#[test]
fn bcrypt_key_setup_matches_crypt_blowfish_self_test() {
    let key = b"\xff\xa334\xff\xff\xff\xa3345";
    let (a_expanded, a_initial) = super::blowfish::expand_key(key, super::blowfish::subtype_flags(b'a').unwrap());
    let (y_expanded, y_initial) = super::blowfish::expand_key(key, super::blowfish::subtype_flags(b'y').unwrap());
    assert_eq!(INIT_P[0] ^ a_initial[0] ^ 0x10000, 0xdb9c59bc);
    assert_eq!(y_expanded[17], 0x33343500);
    assert_eq!(a_expanded, y_expanded);
    let mut undone = a_initial;
    undone[0] ^= 0x10000;
    assert_eq!(undone, y_initial);
}

/// Verifies that a SHA-512 setting whose result would fill php-src's 123-byte buffer fails
/// before any round runs, as only a nine-digit count with a sixteen-byte salt can.
#[test]
fn sha512_result_that_fills_php_buffer_fails() {
    assert_eq!(crypt(b"x", b"$6$rounds=999999999$0123456789abcdef$"), b"*0");
    assert_eq!(crypt(b"x", b"$6$rounds=100000000$0123456789abcdef$"), b"*0");
}

/// SHA-crypt charges its password-sized P sequence and its S sequence against `memory_limit`
/// while it hashes and gives them back on return; one byte past the limit, the hash fails
/// instead of allocating.
#[test]
fn sha_crypt_charges_its_sequences_against_memory_limit() {
    use elephc_memory_contract::fake;
    fake::reset();
    // P holds the 64-byte password's length, S the 4-byte salt's, both live at once.
    fake::set_limit(68);
    assert!(crypt(&[b'p'; 64], b"$5$salt$").starts_with(b"$5$salt$"));
    assert_eq!(fake::live(), 0);
    assert_eq!(fake::refused(), 0);
    assert_eq!(crypt(&[b'p'; 65], b"$6$salt$"), b"*0");
    assert_eq!(fake::refused(), 1);
    assert_eq!(fake::live(), 0);
    fake::reset();
}

/// Verifies the C ABI: it writes the result into the caller's buffer, accepts empty inputs
/// with null pointers, and never writes past `out_cap`.
#[test]
fn c_abi_writes_into_the_callers_buffer() {
    let mut out = [0u8; MAX_OUTPUT_LEN + 6];
    let (password, salt) = (b"rasmuslerdorf", b"rl");
    // SAFETY: both inputs and the output buffer are live for the call.
    let len = unsafe {
        elephc_crypto_crypt(password.as_ptr(), password.len(), salt.as_ptr(), salt.len(), out.as_mut_ptr(), out.len())
    };
    assert_eq!(&out[..len], b"rl.3StKT.4T8M");

    // SAFETY: zero lengths never read their pointers.
    let len = unsafe { elephc_crypto_crypt(std::ptr::null(), 0, std::ptr::null(), 0, out.as_mut_ptr(), out.len()) };
    assert_eq!(&out[..len], b"*0");

    let mut short = [0u8; 4];
    // SAFETY: `short` holds the four bytes `out_cap` names.
    let len = unsafe {
        elephc_crypto_crypt(password.as_ptr(), password.len(), salt.as_ptr(), salt.len(), short.as_mut_ptr(), short.len())
    };
    assert_eq!((len, &short), (4, b"rl.3"));
}
