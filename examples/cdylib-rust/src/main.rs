//! Rust host for the elephc-generated `libauth.rs` bindings.
//!
//! The ABI is single-threaded in v3: `Runtime` is deliberately `!Send`/`!Sync`,
//! so this host keeps one runtime guard on the main thread.

#[path = "../libauth.rs"]
mod auth;

fn main() {
    let runtime = auth::Runtime::init().expect("elephc_init");

    assert_eq!(auth::add_i64(&runtime, 40, 2).expect("add_i64"), 42);
    assert_eq!(
        auth::validate_token(&runtime, b"longenoughtoken").expect("validate_token"),
        0
    );
    assert_eq!(
        auth::validate_token(&runtime, b"abc").expect("validate_token"),
        1
    );

    let failure = auth::scalar_failure(&runtime, 7).expect_err("scalar_failure");
    assert_eq!(failure.status, auth::STATUS_PHP_EXCEPTION);
    assert!(
        failure.message.contains("requested scalar failure"),
        "unexpected diagnostic: {}",
        failure.message
    );

    // Binary-safe: the embedded NUL byte must survive the roundtrip.
    assert_eq!(
        auth::roundtrip(&runtime, b"A\0B").expect("roundtrip"),
        b"A\0B".to_vec()
    );

    println!(
        "elephc cdylib-rust demo OK: scalar ABI + binary string roundtrip + recoverable error"
    );
}
