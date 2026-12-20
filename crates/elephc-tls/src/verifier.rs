//! Purpose:
//! Per-check server certificate verification for the elephc TLS bridge.
//! Each PHP `ssl` stream-context relaxation (`verify_peer`, `verify_peer_name`,
//! `allow_self_signed`) turns off only its own check, like php's OpenSSL layer.
//!
//! Called from:
//! - `crate::elephc_tls_connect_relaxed` builds a [`RelaxedVerifier`] from the
//!   flag word the runtime computes out of the stream context.
//!
//! Key details:
//! - Flag bits: [`SKIP_CHAIN`] (`verify_peer` false), [`SKIP_NAME`]
//!   (`verify_peer_name` false), [`ALLOW_SELF_SIGNED`] (`allow_self_signed` true).
//! - The chain check and the host-name check are two independent calls into
//!   rustls' webpki glue, so skipping one never skips the other.
//! - `allow_self_signed` only forgives a chain failure when the leaf is a
//!   depth-zero self-signed certificate (issuer DER equals subject DER) and the
//!   failure is "unknown issuer" or "CA certificate used as end entity"; its
//!   validity window is still enforced here, and any other error (expiry,
//!   unsupported algorithm, bad encoding) still fails. Like OpenSSL's default,
//!   the certificate's own self-signature is not checked.
//! - Handshake signatures are always verified with the ring algorithms, so a
//!   peer must prove possession of the key of the certificate it presents.

use std::sync::Arc;

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::client::{verify_server_cert_signed_by_trust_anchor, verify_server_name};
use rustls::crypto::{verify_tls12_signature, verify_tls13_signature, WebPkiSupportedAlgorithms};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::server::ParsedCertificate;
use rustls::{CertificateError, DigitallySignedStruct, Error as RustlsError, RootCertStore, SignatureScheme};

/// Flag bit: skip the certificate chain check (`ssl.verify_peer` is false).
pub(crate) const SKIP_CHAIN: usize = 1;
/// Flag bit: skip the host-name check (`ssl.verify_peer_name` is false).
pub(crate) const SKIP_NAME: usize = 2;
/// Flag bit: accept a depth-zero self-signed leaf (`ssl.allow_self_signed` is true).
pub(crate) const ALLOW_SELF_SIGNED: usize = 4;

/// Server certificate verifier whose checks are switched off one by one.
#[derive(Debug)]
pub(crate) struct RelaxedVerifier {
    roots: Arc<RootCertStore>,
    algs: WebPkiSupportedAlgorithms,
    flags: usize,
}

impl RelaxedVerifier {
    /// Builds a verifier trusting `roots` with the relaxations named by `flags`.
    pub(crate) fn new(roots: Arc<RootCertStore>, algs: WebPkiSupportedAlgorithms, flags: usize) -> Self {
        Self { roots, algs, flags }
    }

    /// Runs the chain check, forgiving only what `allow_self_signed` allows.
    fn check_chain(
        &self,
        parsed: &ParsedCertificate<'_>,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        now: UnixTime,
    ) -> Result<(), RustlsError> {
        let result = verify_server_cert_signed_by_trust_anchor(
            parsed,
            &self.roots,
            intermediates,
            now,
            self.algs.all,
        );
        let Err(error) = result else {
            return Ok(());
        };
        if self.leaf_is_trust_anchor(end_entity.as_ref()) && is_untrusted_root_error(&error) {
            // The server certificate itself sits in the trust store (a self-signed
            // `cafile`): OpenSSL trusts it, but webpki refuses a CA-flagged end entity.
            return match check_validity(end_entity.as_ref(), now) {
                Some(result) => result,
                None => Err(error),
            };
        }
        if self.flags & ALLOW_SELF_SIGNED == 0 || !is_untrusted_root_error(&error) {
            return Err(error);
        }
        match check_validity(end_entity.as_ref(), now) {
            Some(result) => result,
            None => Err(error),
        }
    }

    /// Reports whether `der` is a self-signed certificate whose subject and
    /// public key match a trust anchor in the store (the certificate is trusted
    /// because it was loaded from `cafile`/`capath` itself).
    fn leaf_is_trust_anchor(&self, der: &[u8]) -> bool {
        let Some((subject, rest)) = subject_and_rest(der) else {
            return false;
        };
        let (Some(spki), Some((_, subject_value, _))) = (raw_tlv(rest), read_tlv(subject)) else {
            return false;
        };
        let spki_value = read_tlv(spki).map(|(_, value, _)| value);
        self.roots.roots.iter().any(|anchor| {
            let anchor_subject = anchor.subject.as_ref();
            let anchor_spki = anchor.subject_public_key_info.as_ref();
            (anchor_subject == subject || anchor_subject == subject_value)
                && (anchor_spki == spki || Some(anchor_spki) == spki_value)
        })
    }
}

/// Checks the validity window of a self-signed certificate against `now`.
/// `None` when the certificate is not self-signed or its DER is malformed.
fn check_validity(der: &[u8], now: UnixTime) -> Option<Result<(), RustlsError>> {
    let (not_before, not_after) = self_signed_validity(der)?;
    let secs = now.as_secs() as i64;
    Some(if secs < not_before {
        Err(CertificateError::NotValidYet.into())
    } else if secs > not_after {
        Err(CertificateError::Expired.into())
    } else {
        Ok(())
    })
}

/// Reports whether `error` is what a trusted-root lookup yields for a leaf the
/// store does not know: an unknown issuer, or webpki refusing a CA-flagged
/// certificate as end entity (the shape of `openssl req -x509` certificates).
fn is_untrusted_root_error(error: &RustlsError) -> bool {
    match error {
        RustlsError::InvalidCertificate(CertificateError::UnknownIssuer) => true,
        RustlsError::InvalidCertificate(CertificateError::Other(other)) => {
            format!("{other:?}").contains("CaUsedAsEndEntity")
        }
        _ => false,
    }
}

impl ServerCertVerifier for RelaxedVerifier {
    /// Verifies the chain and the host name as two independent checks.
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        server_name: &ServerName<'_>,
        _ocsp: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, RustlsError> {
        let parsed = ParsedCertificate::try_from(end_entity)?;
        if self.flags & SKIP_CHAIN == 0 {
            self.check_chain(&parsed, end_entity, intermediates, now)?;
        }
        if self.flags & SKIP_NAME == 0 {
            if let Err(error) = verify_server_name(&parsed, server_name) {
                let not_for_name = matches!(
                    error,
                    RustlsError::InvalidCertificate(
                        CertificateError::NotValidForName
                            | CertificateError::NotValidForNameContext { .. }
                    )
                );
                if !(not_for_name && common_name_fallback_matches(end_entity.as_ref(), server_name)) {
                    return Err(error);
                }
            }
        }
        Ok(ServerCertVerified::assertion())
    }

    /// Verifies a TLS 1.2 handshake signature against the presented certificate.
    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, RustlsError> {
        verify_tls12_signature(message, cert, dss, &self.algs)
    }

    /// Verifies a TLS 1.3 handshake signature against the presented certificate.
    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, RustlsError> {
        verify_tls13_signature(message, cert, dss, &self.algs)
    }

    /// Reports the signature schemes the ring provider can verify.
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.algs.supported_schemes()
    }
}

/// Splits one DER TLV off the front of `buf`, returning `(tag, content, rest)`.
fn read_tlv(buf: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    let tag = *buf.first()?;
    let first = *buf.get(1)?;
    let (len, header) = if first < 0x80 {
        (first as usize, 2usize)
    } else {
        let n = (first & 0x7f) as usize;
        if n == 0 || n > 4 {
            return None;
        }
        let mut len = 0usize;
        for byte in buf.get(2..2 + n)? {
            len = (len << 8) | *byte as usize;
        }
        (len, 2 + n)
    };
    let end = header.checked_add(len)?;
    Some((tag, buf.get(header..end)?, buf.get(end..)?))
}

/// Returns the raw TLV bytes (header included) of the element at the front of `buf`.
fn raw_tlv(buf: &[u8]) -> Option<&[u8]> {
    let (_, _, rest) = read_tlv(buf)?;
    buf.get(..buf.len() - rest.len())
}

/// Parses an ASN.1 UTCTime or GeneralizedTime value into Unix seconds.
fn parse_asn1_time(tag: u8, value: &[u8]) -> Option<i64> {
    let text = std::str::from_utf8(value).ok()?;
    let text = text.strip_suffix('Z')?;
    let (year, rest) = match tag {
        0x17 => {
            let yy: i64 = text.get(0..2)?.parse().ok()?;
            (if yy >= 50 { 1900 + yy } else { 2000 + yy }, text.get(2..)?)
        }
        0x18 => (text.get(0..4)?.parse::<i64>().ok()?, text.get(4..)?),
        _ => return None,
    };
    let field = |i: usize| -> Option<i64> { rest.get(i..i + 2)?.parse().ok() };
    let (month, day, hour, minute) = (field(0)?, field(2)?, field(4)?, field(6)?);
    let second = field(8).unwrap_or(0);
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    // Days from civil (Howard Hinnant's algorithm).
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    Some(days * 86400 + hour * 3600 + minute * 60 + second)
}

/// Returns the raw subject Name and the bytes following it inside `tbsCertificate`
/// (subjectPublicKeyInfo, optional unique ids, extensions).
fn subject_and_rest(der: &[u8]) -> Option<(&[u8], &[u8])> {
    let (_, cert, _) = read_tlv(der)?;
    let (_, tbs, _) = read_tlv(cert)?;
    let mut rest = tbs;
    let (tag, _, after) = read_tlv(rest)?;
    if tag == 0xa0 {
        rest = after; // explicit version
    }
    let (_, _, rest) = read_tlv(rest)?; // serial number
    let (_, _, rest) = read_tlv(rest)?; // signature algorithm
    let (_, _, rest) = read_tlv(rest)?; // issuer
    let (_, _, rest) = read_tlv(rest)?; // validity
    let subject = raw_tlv(rest)?;
    let (_, _, rest) = read_tlv(rest)?;
    Some((subject, rest))
}

/// DER body of the SRVName otherName type identifier (1.3.6.1.5.5.7.8.7).
const SRV_NAME_OID: &[u8] = &[0x2b, 0x06, 0x01, 0x05, 0x05, 0x07, 0x08, 0x07];

/// Reports whether the certificate carries a subjectAltName with a service identifier:
/// a dNSName, URI or SRVName entry (php-src's `has_service_id`). An iPAddress-only SAN is
/// not one, so php still reads the CN then. Malformed input counts as "yes" so no fallback
/// is granted.
fn has_san_service_id(der: &[u8]) -> bool {
    let Some((_, rest)) = subject_and_rest(der) else {
        return true;
    };
    let Some((_, _, mut rest)) = read_tlv(rest) else {
        return true; // subjectPublicKeyInfo missing
    };
    // Skip the optional issuerUniqueID [1] / subjectUniqueID [2].
    while let Some((tag, _, after)) = read_tlv(rest) {
        if tag == 0xa1 || tag == 0xa2 {
            rest = after;
        } else {
            break;
        }
    }
    let Some((0xa3, wrapped, _)) = read_tlv(rest) else {
        return false; // no extensions at all
    };
    let Some((_, mut extensions, _)) = read_tlv(wrapped) else {
        return true;
    };
    while !extensions.is_empty() {
        let Some((_, ext, after)) = read_tlv(extensions) else {
            return true;
        };
        extensions = after;
        let Some((0x06, oid, mut tail)) = read_tlv(ext) else {
            return true;
        };
        if oid != [0x55, 0x1d, 0x11] {
            continue;
        }
        if let Some((0x01, _, after_critical)) = read_tlv(tail) {
            tail = after_critical; // BOOLEAN critical
        }
        let Some((0x04, octets, _)) = read_tlv(tail) else {
            return true;
        };
        let Some((_, mut names, _)) = read_tlv(octets) else {
            return true;
        };
        while !names.is_empty() {
            let Some((tag, _, after)) = read_tlv(names) else {
                return true;
            };
            if tag == 0x82 || tag == 0x86 {
                return true; // dNSName or uniformResourceIdentifier
            }
            if tag == 0xa0 {
                // otherName: an SRVName (RFC 4985) is a service identifier too.
                let Some((_, other, _)) = read_tlv(names) else {
                    return true;
                };
                if matches!(read_tlv(other), Some((0x06, SRV_NAME_OID, _))) {
                    return true;
                }
            }
            names = after;
        }
        return false;
    }
    false
}

/// Returns the last commonName (OID 2.5.4.3) of the certificate subject, the
/// one php's OpenSSL lookup picks, as text.
fn subject_common_name(der: &[u8]) -> Option<String> {
    let (subject, _) = subject_and_rest(der)?;
    let (_, mut rdns, _) = read_tlv(subject)?;
    let mut found = None;
    while !rdns.is_empty() {
        let (_, set, after) = read_tlv(rdns)?;
        rdns = after;
        let mut attrs = set;
        while !attrs.is_empty() {
            let (_, attr, next) = read_tlv(attrs)?;
            attrs = next;
            let (0x06, oid, value) = read_tlv(attr)? else {
                continue;
            };
            if oid == [0x55, 0x04, 0x03] {
                let (tag, text, _) = read_tlv(value)?;
                if matches!(tag, 0x0c | 0x13 | 0x16 | 0x14) {
                    found = Some(String::from_utf8_lossy(text).into_owned());
                }
            }
        }
    }
    found
}

/// Lowercase-insensitive match of `pattern` (possibly `*.rest`) against `host`,
/// following php's CN matcher: the wildcard covers exactly the leftmost label.
fn cn_matches(pattern: &str, host: &str) -> bool {
    let (pattern, host) = (pattern.to_ascii_lowercase(), host.to_ascii_lowercase());
    match pattern.strip_prefix("*.") {
        Some(suffix) => match host.split_once('.') {
            Some((label, rest)) => !label.is_empty() && rest == suffix,
            None => false,
        },
        None => pattern == host,
    }
}

/// php accepts a certificate whose subject commonName names the host when the
/// certificate lists no subjectAltName dNSName, URI or SRVName. Returns whether
/// that legacy fallback applies to `server_name` for the certificate `der`.
pub(crate) fn common_name_fallback_matches(der: &[u8], server_name: &ServerName<'_>) -> bool {
    if has_san_service_id(der) {
        return false;
    }
    let Some(cn) = subject_common_name(der) else {
        return false;
    };
    cn_matches(&cn, &server_name.to_str())
}

/// For a depth-zero self-signed certificate (issuer DER equals subject DER)
/// returns its `(notBefore, notAfter)` in Unix seconds; `None` when the DER is
/// malformed or the certificate is not self-signed.
pub(crate) fn self_signed_validity(der: &[u8]) -> Option<(i64, i64)> {
    let (_, cert, _) = read_tlv(der)?;
    let (_, tbs, _) = read_tlv(cert)?;
    let mut rest = tbs;
    let (tag, _, after) = read_tlv(rest)?;
    if tag == 0xa0 {
        rest = after; // explicit version
    }
    let (_, _, rest) = read_tlv(rest)?; // serial number
    let (_, _, rest) = read_tlv(rest)?; // signature algorithm
    let issuer = raw_tlv(rest)?;
    let (_, _, rest) = read_tlv(rest)?;
    let (_, validity, rest) = read_tlv(rest)?;
    let subject = raw_tlv(rest)?;
    if issuer != subject {
        return None;
    }
    let (nb_tag, nb, after) = read_tlv(validity)?;
    let (na_tag, na, _) = read_tlv(after)?;
    Some((parse_asn1_time(nb_tag, nb)?, parse_asn1_time(na_tag, na)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Self-signed `CN=elephc-test` certificate (CA:TRUE), valid 2026-06-01..2036-05-29.
    const SELF_SIGNED_PEM: &str = "\
-----BEGIN CERTIFICATE-----
MIIDDTCCAfWgAwIBAgIUYwEnFCptGtZ9bISKGHSDDyDeR78wDQYJKoZIhvcNAQEL
BQAwFjEUMBIGA1UEAwwLZWxlcGhjLXRlc3QwHhcNMjYwNjAxMTQzMzMzWhcNMzYw
NTI5MTQzMzMzWjAWMRQwEgYDVQQDDAtlbGVwaGMtdGVzdDCCASIwDQYJKoZIhvcN
AQEBBQADggEPADCCAQoCggEBALEueBZ5lUAbSBPd5gj6DdreVaIUC1sTKaOtK32f
gEgo8f+OvI7x0xZSB75t07Kz4luusaq1iYKegF61P8gI0ZpaNkj6uLVowj+Pu8/+
AMPrr11i38P701YLNvcOf4QWOnoDlRsjyzR+w4XbQmeNRrT1yUwkUQf64rZ3OkrD
tk4+VLizdj/eeoEXezGO/HzEY4vyFHA0ZC4GDT0yfjh77NOi7rY+7yr1DdbYzon/
JkPw3fV25m7StGsgr/a3i4ghVXUze88XSAYHWANUMmyJc2kxX33EAWB30n5yy0DN
ikN8emJqsRhpVU4MwlnD+5tPVBz9rgdXE8++I5i5uUvX65UCAwEAAaNTMFEwHQYD
VR0OBBYEFKx0E1bLjEIQqIzIzj0qhgpMIg0WMB8GA1UdIwQYMBaAFKx0E1bLjEIQ
qIzIzj0qhgpMIg0WMA8GA1UdEwEB/wQFMAMBAf8wDQYJKoZIhvcNAQELBQADggEB
AKeskQbHp//yz/LEJWqa2uCKB+05Uutg/yauByw2JGvFIdpGMXtOeFYh6PlbhVQL
rijdbW0mI0W2slefK6xsCJxFGfQY3daL2pLgoJSU0nkW7WkZh0ao292letIR9vFR
8cULtOtZZUSl8lq6Xt51mdUcCvAJgNctEI/+58YyDZBrUf0hKSjAQ2MGuZsHr8xT
S5TYFmrdKicmU53hVXsNgsCDmqENsZqP99zgqikvcrd1qfJQ95N/7thuSJtBJydk
IxMlsDmy7cFWp8ts9w+WvdxpGeZAs1M7I2N2SqTuHYVh3SJCrdA1rwtJZKTsctUJ
rmggbINQyJdm1RdcppwbOqA=
-----END CERTIFICATE-----
";

    /// Self-signed `CN=localhost` certificate (CA:TRUE, `subjectAltName=DNS:localhost`),
    /// valid 2026-11-30..2126-11-06 (GeneralizedTime notAfter).
    const SAN_SELF_SIGNED_PEM: &str = "\
-----BEGIN CERTIFICATE-----
MIIBczCCARqgAwIBAgIUOcN3lwnjVSfYCoLtqqPMdtiQp4IwCgYIKoZIzj0EAwIw
FDESMBAGA1UEAwwJbG9jYWxob3N0MCAXDTI2MTEzMDEzMTU0M1oYDzIxMjYxMTA2
MTMxNTQzWjAUMRIwEAYDVQQDDAlsb2NhbGhvc3QwWTATBgcqhkjOPQIBBggqhkjO
PQMBBwNCAAT0YvbN/PmnYgtAIQogdiLR1sShQPW3lZL1tqDqEDgFkGqAYpg3Cxn3
qxsE7uq096/sYLz0dFWBdD0rQEPvY1F4o0gwRjAdBgNVHQ4EFgQUQ+keWQ/PeET8
gl21HbICx97y6fAwDwYDVR0TAQH/BAUwAwEB/zAUBgNVHREEDTALgglsb2NhbGhv
c3QwCgYIKoZIzj0EAwIDRwAwRAIgLb1yKexvyvnuGT+ABfLikUfNclb/zGfuUKWc
P+KI/5gCIFmQsQeEyzu4kk8EzcggzbtOd4NIdQdvsEh7KN7jJlMv
-----END CERTIFICATE-----
";

    /// Decodes the single certificate of [`SELF_SIGNED_PEM`].
    fn self_signed_der() -> CertificateDer<'static> {
        let mut reader: &[u8] = SELF_SIGNED_PEM.as_bytes();
        let der = rustls_pemfile::certs(&mut reader).next().unwrap().unwrap();
        der
    }

    /// With a matching SAN, `allow_self_signed` alone accepts the leaf, a wrong
    /// name still fails, and the same leaf fails when the flag is absent.
    #[test]
    fn allow_self_signed_accepts_matching_name_only() {
        let mut reader: &[u8] = SAN_SELF_SIGNED_PEM.as_bytes();
        let der: CertificateDer<'static> =
            rustls_pemfile::certs(&mut reader).next().unwrap().unwrap();
        let now = UnixTime::since_unix_epoch(std::time::Duration::from_secs(INSIDE));
        let check = |flags: usize, host: &str| {
            let name = ServerName::try_from(host.to_string()).unwrap();
            verifier(flags).verify_server_cert(&der, &[], &name, &[], now)
        };
        assert!(check(ALLOW_SELF_SIGNED, "localhost").is_ok());
        assert!(check(ALLOW_SELF_SIGNED, "other.example").is_err());
        assert!(check(0, "localhost").is_err());
        assert!(check(SKIP_NAME, "localhost").is_err());
        assert!(check(SKIP_CHAIN, "localhost").is_ok());
        assert!(check(SKIP_CHAIN, "other.example").is_err());
        let (_, not_after) = self_signed_validity(der.as_ref()).unwrap();
        assert!(not_after > 4_000_000_000, "GeneralizedTime notAfter parsed");
    }

    /// Builds a verifier with an empty trust store (nothing is trusted).
    fn verifier(flags: usize) -> RelaxedVerifier {
        let provider = rustls::crypto::ring::default_provider();
        RelaxedVerifier::new(
            Arc::new(RootCertStore::empty()),
            provider.signature_verification_algorithms,
            flags,
        )
    }

    /// Runs the verifier for `host` at the unix time `secs`.
    fn run(flags: usize, host: &str, secs: u64) -> Result<ServerCertVerified, RustlsError> {
        let der = self_signed_der();
        let name = ServerName::try_from(host.to_string()).unwrap();
        verifier(flags).verify_server_cert(&der, &[], &name, &[], UnixTime::since_unix_epoch(std::time::Duration::from_secs(secs)))
    }

    /// 2027-01-01T00:00:00Z, inside the certificate's validity window.
    const INSIDE: u64 = 1_798_761_600;

    /// An untrusted self-signed certificate fails with no relaxation at all.
    #[test]
    fn untrusted_self_signed_fails_by_default() {
        assert!(run(0, "elephc-test", INSIDE).is_err());
    }

    /// `allow_self_signed` alone does not accept a wrong host name: the name
    /// check stays on. The certificate has a CN but no SAN, so, like php, the
    /// name matches through the CN only.
    #[test]
    fn allow_self_signed_still_checks_the_name() {
        assert!(run(ALLOW_SELF_SIGNED, "elephc-test", INSIDE).is_ok(), "CN fallback");
        assert!(run(ALLOW_SELF_SIGNED, "other.example", INSIDE).is_err());
    }

    /// Self-signed `CN=localhost` certificate with `subjectAltName=DNS:other.example`.
    const CN_AND_OTHER_SAN_PEM: &str = "\
-----BEGIN CERTIFICATE-----
MIIBeDCCAR6gAwIBAgIUAXXh7QQKt5Gg0yD1hxeDunj90ncwCgYIKoZIzj0EAwIw
FDESMBAGA1UEAwwJbG9jYWxob3N0MCAXDTI2MTEzMDEzNTQzNloYDzIxMjYxMTA2
MTM1NDM2WjAUMRIwEAYDVQQDDAlsb2NhbGhvc3QwWTATBgcqhkjOPQIBBggqhkjO
PQMBBwNCAAQuHpyokg5o6ePkWgVvunfKjNIqLfZTni7znItrtKFSMui9PydytA9I
l02JZqxOueWsiIUGiNlVzl0sAiKydDNto0wwSjAdBgNVHQ4EFgQUhSRvARz9pk0w
6BV3KRen+s12mvIwDwYDVR0TAQH/BAUwAwEB/zAYBgNVHREEETAPgg1vdGhlci5l
eGFtcGxlMAoGCCqGSM49BAMCA0gAMEUCIFHGIlKOR+744JRQu7dMJhOpunVdLo48
lR3tqxwWZFyYAiEA99GgPIrbeawELgmcyFl49r9aBX01LZyWHGKslW/guws=
-----END CERTIFICATE-----
";

    /// The CN fallback grants a match only when the certificate lists no SAN
    /// dNSName/iPAddress: a SAN-bearing certificate keeps strict SAN matching
    /// (php would also accept its CN; elephc deliberately does not).
    #[test]
    fn common_name_fallback_only_without_san_entries() {
        let cn_only = self_signed_der();
        let host = |h: &str| ServerName::try_from(h.to_string()).unwrap();
        assert!(common_name_fallback_matches(cn_only.as_ref(), &host("elephc-test")));
        assert!(common_name_fallback_matches(cn_only.as_ref(), &host("ELEPHC-TEST")));
        assert!(!common_name_fallback_matches(cn_only.as_ref(), &host("other.example")));

        let mut reader: &[u8] = SAN_SELF_SIGNED_PEM.as_bytes();
        let with_san: CertificateDer<'static> =
            rustls_pemfile::certs(&mut reader).next().unwrap().unwrap();
        assert!(!common_name_fallback_matches(with_san.as_ref(), &host("localhost")));

        let mut reader: &[u8] = CN_AND_OTHER_SAN_PEM.as_bytes();
        let mixed: CertificateDer<'static> =
            rustls_pemfile::certs(&mut reader).next().unwrap().unwrap();
        assert!(has_san_service_id(mixed.as_ref()));
        assert!(!common_name_fallback_matches(mixed.as_ref(), &host("localhost")));
        assert_eq!(subject_common_name(mixed.as_ref()).as_deref(), Some("localhost"));
    }

    /// `CN=localhost` with `subjectAltName=IP:10.1.2.3` only.
    const CN_AND_IP_SAN_PEM: &str = "\
-----BEGIN CERTIFICATE-----
MIIBbzCCARWgAwIBAgIUI7Hdr0F8zOVLf0KfmvXIsKk8JXswCgYIKoZIzj0EAwIw
FDESMBAGA1UEAwwJbG9jYWxob3N0MCAXDTI2MTIxMjE5MjQzOFoYDzIxMjYxMTE4
MTkyNDM4WjAUMRIwEAYDVQQDDAlsb2NhbGhvc3QwWTATBgcqhkjOPQIBBggqhkjO
PQMBBwNCAATlRKTdH2soKQM6V4x1okS/psAEdEVB5gq6/1SYykkJ41yf3lcg6pSz
Dr+bCs5q36tYpjRBwASuXH+XJf9oGJceo0MwQTAdBgNVHQ4EFgQUVhXN6XBXlL6r
7XUUKKREJ5YEnzQwDwYDVR0RBAgwBocECgECAzAPBgNVHRMBAf8EBTADAQH/MAoG
CCqGSM49BAMCA0gAMEUCIE6XkVd1HOwNGaxEKDzzOYMDQjtP2GZggtHhYdXsDrC8
AiEAqwBp63SrForUwXf+7HwMfr37oV/uiEhgNGZc0N2CE8U=
-----END CERTIFICATE-----
";

    /// `CN=localhost` with `subjectAltName=URI:https://other.example/x` only.
    const CN_AND_URI_SAN_PEM: &str = "\
-----BEGIN CERTIFICATE-----
MIIBgjCCASigAwIBAgIULABS08hdfOJIOpK90vPX0cRftYIwCgYIKoZIzj0EAwIw
FDESMBAGA1UEAwwJbG9jYWxob3N0MCAXDTI2MTIxMjE5MjQzOFoYDzIxMjYxMTE4
MTkyNDM4WjAUMRIwEAYDVQQDDAlsb2NhbGhvc3QwWTATBgcqhkjOPQIBBggqhkjO
PQMBBwNCAATEhdJwdn5QqyBcOrggLhfBL5BgvHOWu9M0eDlYqjVsgdSmhR/OQlJ/
9wpKWZoYzIFt9RezOBHRqBf9Jg6M3D0Ro1YwVDAdBgNVHQ4EFgQU6Uk4Xa9pZQIT
8ExbUYL0FiRz6VowIgYDVR0RBBswGYYXaHR0cHM6Ly9vdGhlci5leGFtcGxlL3gw
DwYDVR0TAQH/BAUwAwEB/zAKBggqhkjOPQQDAgNIADBFAiEAry/5MMeo1eqVIWpa
R912VdjSSpDHlzFcRdRMKGIX8BACIEDpCcMMkSUGROvpU2+ZINMYd3O340OyL2Kn
1kSzYaAE
-----END CERTIFICATE-----
";

    /// `CN=localhost` with an SRVName otherName (`_xmpp.other.example`) only.
    const CN_AND_SRV_SAN_PEM: &str = "\
-----BEGIN CERTIFICATE-----
MIIBizCCATKgAwIBAgIUIlkqICz+rYCVmTUO5j7pbqi7uzIwCgYIKoZIzj0EAwIw
FDESMBAGA1UEAwwJbG9jYWxob3N0MCAXDTI2MTIxMjE5MjQzOFoYDzIxMjYxMTE4
MTkyNDM4WjAUMRIwEAYDVQQDDAlsb2NhbGhvc3QwWTATBgcqhkjOPQIBBggqhkjO
PQMBBwNCAARMfR2b2o8FQzNOznaVORsEgpaWVQG5GOxmjbhbKR3GSOTsUdL74lyo
Y6aKqcGnYypb1buMAjiIc6enW8dGg+0zo2AwXjAdBgNVHQ4EFgQUuGXPPSvUzrh7
K83zrV1pqEuCOR4wLAYDVR0RBCUwI6AhBggrBgEFBQcIB6AVDBNfeG1wcC5vdGhl
ci5leGFtcGxlMA8GA1UdEwEB/wQFMAMBAf8wCgYIKoZIzj0EAwIDRwAwRAIgPl1F
ZaZR8baqmwkVlskAXMjAuQ+jUmx5pMG7GgkmCJ4CID+1X58QvUyksGVf6cWw8Dxk
IDSalHtgEP31si2CXo/0
-----END CERTIFICATE-----
";

    /// Decodes the single certificate of a test PEM.
    fn der_of(pem: &str) -> CertificateDer<'static> {
        let mut reader: &[u8] = pem.as_bytes();
        let der = rustls_pemfile::certs(&mut reader).next().unwrap().unwrap();
        der
    }

    /// php-src's `has_service_id` rule: an iPAddress-only SAN leaves the CN usable (php
    /// 8.5.10 accepts it), while a URI-only or SRVName-only SAN revokes it. One case each.
    #[test]
    fn common_name_fallback_follows_php_service_id_rule() {
        let host = ServerName::try_from("localhost".to_string()).unwrap();
        let ip = der_of(CN_AND_IP_SAN_PEM);
        assert!(!has_san_service_id(ip.as_ref()));
        assert!(common_name_fallback_matches(ip.as_ref(), &host), "IP-only SAN keeps the CN");
        let uri = der_of(CN_AND_URI_SAN_PEM);
        assert!(has_san_service_id(uri.as_ref()));
        assert!(!common_name_fallback_matches(uri.as_ref(), &host), "URI SAN revokes the CN");
        let srv = der_of(CN_AND_SRV_SAN_PEM);
        assert!(has_san_service_id(srv.as_ref()));
        assert!(!common_name_fallback_matches(srv.as_ref(), &host), "SRV SAN revokes the CN");
    }

    /// The CN matcher is case-insensitive and lets `*.` cover exactly one leftmost label.
    #[test]
    fn cn_matcher_handles_wildcards() {
        assert!(cn_matches("*.localhost", "a.localhost"));
        assert!(!cn_matches("*.localhost", "localhost"));
        assert!(!cn_matches("*.localhost", "a.b.localhost"));
        assert!(!cn_matches("*.localhost", ".localhost"));
        assert!(cn_matches("Example.COM", "example.com"));
    }

    /// `allow_self_signed` plus `verify_peer_name=false` accepts the leaf.
    #[test]
    fn allow_self_signed_without_name_check_accepts_the_leaf() {
        assert!(run(ALLOW_SELF_SIGNED | SKIP_NAME, "other.example", INSIDE).is_ok());
    }

    /// `allow_self_signed` never forgives an expired or not-yet-valid leaf.
    #[test]
    fn allow_self_signed_enforces_the_validity_window() {
        let flags = ALLOW_SELF_SIGNED | SKIP_NAME;
        assert!(run(flags, "x", 2_200_000_000).is_err(), "expired");
        assert!(run(flags, "x", 1_000_000_000).is_err(), "not yet valid");
    }

    /// `verify_peer_name=false` alone must not accept an untrusted chain.
    #[test]
    fn skip_name_alone_still_fails_the_chain() {
        assert!(run(SKIP_NAME, "elephc-test", INSIDE).is_err());
    }

    /// `verify_peer=false` alone must not accept a wrong host name.
    #[test]
    fn skip_chain_alone_still_checks_the_name() {
        assert!(run(SKIP_CHAIN, "other.example", INSIDE).is_err());
    }

    /// Both relaxations together accept anything, including an expired leaf.
    #[test]
    fn skip_chain_and_name_accept_everything() {
        assert!(run(SKIP_CHAIN | SKIP_NAME, "other.example", 2_200_000_000).is_ok());
    }

    /// A self-signed server certificate that is itself in the trust store (a
    /// self-signed `cafile`) verifies with no relaxation, inside its validity
    /// window only, and a store holding some other certificate does not help.
    #[test]
    fn self_signed_leaf_in_the_trust_store_is_trusted() {
        let provider = rustls::crypto::ring::default_provider();
        let der = self_signed_der();
        let mut roots = RootCertStore::empty();
        roots.add(der.clone()).unwrap();
        let verifier = RelaxedVerifier::new(Arc::new(roots), provider.signature_verification_algorithms, 0);
        let name = ServerName::try_from("elephc-test".to_string()).unwrap();
        let at = |secs: u64| UnixTime::since_unix_epoch(std::time::Duration::from_secs(secs));
        assert!(verifier.verify_server_cert(&der, &[], &name, &[], at(INSIDE)).is_ok());
        assert!(verifier.verify_server_cert(&der, &[], &name, &[], at(2_200_000_000)).is_err());

        let mut other = RootCertStore::empty();
        let mut reader: &[u8] = SAN_SELF_SIGNED_PEM.as_bytes();
        let san: CertificateDer<'static> = rustls_pemfile::certs(&mut reader).next().unwrap().unwrap();
        other.add(san).unwrap();
        let verifier = RelaxedVerifier::new(Arc::new(other), provider.signature_verification_algorithms, 0);
        assert!(verifier.verify_server_cert(&der, &[], &name, &[], at(INSIDE)).is_err());
    }

    /// Only unknown-issuer style errors are forgiven by `allow_self_signed`.
    #[test]
    fn non_self_signed_error_is_not_forgiven() {
        let err = RustlsError::InvalidCertificate(CertificateError::BadSignature);
        assert!(!is_untrusted_root_error(&err));
        let unknown = RustlsError::InvalidCertificate(CertificateError::UnknownIssuer);
        assert!(is_untrusted_root_error(&unknown));
    }

    /// The DER walker reads the validity window and rejects non-self-signed input.
    #[test]
    fn self_signed_validity_reads_the_window() {
        let der = self_signed_der();
        let (nb, na) = self_signed_validity(der.as_ref()).unwrap();
        assert_eq!(nb, 1_780_324_413); // 2026-06-01T14:33:33Z
        assert_eq!(na, 2_095_684_413); // 2036-05-29T14:33:33Z
        assert!(self_signed_validity(&der.as_ref()[..40]).is_none());
        assert!(self_signed_validity(b"").is_none());
    }
}
