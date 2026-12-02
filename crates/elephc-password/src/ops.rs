//! Purpose:
//! Implements the core password provider's bcrypt operations.
//!
//! Called from:
//! - `crate::elephc_password_*` C entry points.
//!
//! Key details:
//! - Hashes use PHP's `$2y$` prefix and the requested cost.
//! - Verification treats malformed hashes and mismatches as `false`, never an error.
//! - No native library is linked.

/// Result of one password operation.
pub(crate) enum Outcome {
    /// Success with exact output bytes.
    Bytes(Vec<u8>),
    /// Success with one integer/bool result.
    Integer(i64),
    /// Invalid cost or an unexpected bcrypt failure.
    Internal,
}

/// Hashes a password with bcrypt and the requested cost.
pub(crate) fn hash_bcrypt(password: &[u8], cost: i64) -> Outcome {
    if !(4..=31).contains(&cost) {
        return Outcome::Internal;
    }
    match bcrypt::hash_with_result(password, cost as u32) {
        Ok(parts) => Outcome::Bytes(
            parts
                .format_for_version(bcrypt::Version::TwoY)
                .into_bytes(),
        ),
        Err(_) => Outcome::Internal,
    }
}

/// Verifies a password against a bcrypt hash.
pub(crate) fn verify_bcrypt(password: &[u8], hash: &[u8]) -> Outcome {
    let Ok(hash) = std::str::from_utf8(hash) else {
        return Outcome::Integer(0);
    };
    Outcome::Integer(i64::from(matches!(
        bcrypt::verify(password, hash),
        Ok(true)
    )))
}

/// Hashes a password with Argon2i (1) or Argon2id (2).
pub(crate) fn hash_argon2(
    password: &[u8],
    algorithm: i64,
    memory_cost: i64,
    time_cost: i64,
    threads: i64,
) -> Outcome {
    use argon2::password_hash::{PasswordHasher, SaltString};
    use rand_core::OsRng;
    use argon2::{Algorithm, Argon2, Params, Version};

    let algorithm = match algorithm {
        1 => Algorithm::Argon2i,
        2 => Algorithm::Argon2id,
        _ => return Outcome::Internal,
    };
    if memory_cost < 8 || time_cost < 1 || !(1..=0x00ff_ffff).contains(&threads) {
        return Outcome::Internal;
    }
    let Ok(params) = Params::new(
        memory_cost as u32,
        time_cost as u32,
        threads as u32,
        Some(32),
    ) else {
        return Outcome::Internal;
    };
    let argon2 = Argon2::new(algorithm, Version::V0x13, params);
    let salt = SaltString::generate(&mut OsRng);
    match argon2.hash_password(password, &salt) {
        Ok(hash) => Outcome::Bytes(hash.to_string().into_bytes()),
        Err(_) => Outcome::Internal,
    }
}

/// Verifies a password against an Argon2 PHC hash.
pub(crate) fn verify_argon2(password: &[u8], hash: &[u8]) -> Outcome {
    use argon2::password_hash::{PasswordHash, PasswordVerifier};
    use argon2::Argon2;

    let Ok(hash) = std::str::from_utf8(hash) else {
        return Outcome::Integer(0);
    };
    let Ok(parsed) = PasswordHash::new(hash) else {
        return Outcome::Integer(0);
    };
    Outcome::Integer(i64::from(matches!(
        Argon2::default().verify_password(password, &parsed),
        Ok(())
    )))
}

/// Reports whether a bcrypt hash's cost differs from `cost`.
pub(crate) fn needs_rehash_bcrypt(hash: &[u8], cost: i64) -> Outcome {
    let Ok(hash) = std::str::from_utf8(hash) else {
        return Outcome::Integer(1);
    };
    let Some(cost_text) = hash.get(4..6) else {
        return Outcome::Integer(1);
    };
    let Ok(old_cost) = cost_text.parse::<i64>() else {
        return Outcome::Integer(1);
    };
    Outcome::Integer(i64::from(old_cost != cost))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Verifies the bcrypt provider formats and accepts `$2y$` hashes.
    #[test]
    fn bcrypt_round_trip() {
        let Outcome::Bytes(hash) = hash_bcrypt(b"secret", 4) else {
            panic!("bcrypt hash failed")
        };
        let hash = std::str::from_utf8(&hash).expect("bcrypt ASCII hash");
        assert!(hash.starts_with("$2y$04$"), "{hash}");
        assert!(matches!(
            verify_bcrypt(b"secret", hash.as_bytes()),
            Outcome::Integer(1)
        ));
        assert!(matches!(
            verify_bcrypt(b"wrong", hash.as_bytes()),
            Outcome::Integer(0)
        ));
        assert!(matches!(needs_rehash_bcrypt(hash.as_bytes(), 5), Outcome::Integer(1)));
        assert!(matches!(needs_rehash_bcrypt(hash.as_bytes(), 4), Outcome::Integer(0)));
    }
    /// Verifies the core Argon2 provider accepts PHP's time_cost 1.
    #[test]
    fn argon2_accepts_low_time_cost() {
        let Outcome::Bytes(hash) = hash_argon2(b"secret", 2, 8192, 1, 1) else {
            panic!("argon2 hash failed")
        };
        let hash = std::str::from_utf8(&hash).expect("argon2 ASCII hash");
        assert!(hash.starts_with("$argon2id$"), "{hash}");
        assert!(matches!(verify_argon2(b"secret", hash.as_bytes()), Outcome::Integer(1)));
        assert!(matches!(verify_argon2(b"wrong", hash.as_bytes()), Outcome::Integer(0)));
    }

}
