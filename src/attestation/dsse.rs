//! Purpose:
//! Implements the DSSE pre-authentication encoding and JSON envelope used by
//! build attestations.
//!
//! Called from:
//! - `crate::attestation::attest` when signing.
//! - `crate::attestation::verify` when checking.
//!
//! Key details:
//! - The signature covers `PAE(payloadType, payload)` under the FIPS 204
//!   context string in `SIGNATURE_CONTEXT`, never the envelope's formatting.
//! - Payloads are base64 strings in the wire envelope; the signed bytes are the
//!   decoded payload.
//! - `EXTERNAL_STATEMENT_CONTEXT` is the empty context used by external tools
//!   that sign raw exported statements; it is deliberately not used for DSSE.

use base64::Engine as _;
use serde::{Deserialize, Serialize};

/// The DSSE payload type carried by elephc build attestations.
pub(crate) const PAYLOAD_TYPE: &str = "application/vnd.elephc.build-attestation.v3+json";

/// FIPS 204 context string bound into every DSSE attestation signature.
pub(crate) const SIGNATURE_CONTEXT: &[u8] = b"elephc-attestation-dsse-v3";

/// Empty FIPS 204 context string for external raw statement signatures.
pub(crate) const EXTERNAL_STATEMENT_CONTEXT: &[u8] = b"";

/// One DSSE signature entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Signature {
    pub(crate) keyid: String,
    pub(crate) sig: String,
}

/// The serialized DSSE envelope.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Envelope {
    pub(crate) payload_type: String,
    pub(crate) payload: String,
    pub(crate) signatures: Vec<Signature>,
}

impl Envelope {
    /// Serializes the envelope as pretty JSON for an artifact sidecar.
    pub(crate) fn to_pretty_bytes(&self) -> Result<Vec<u8>, serde_json::Error> {
        serde_json::to_vec_pretty(self)
    }

    /// Parses one envelope from JSON bytes.
    pub(crate) fn from_slice(bytes: &[u8]) -> Result<Self, serde_json::Error> {
        serde_json::from_slice(bytes)
    }
}

/// Builds the DSSE pre-authentication encoding:
/// `DSSEv1 <len(type)> <type> <len(payload)> <payload>`.
pub(crate) fn pae(payload_type: &str, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(
        payload_type.len() + payload.len() + 32,
    );
    out.extend_from_slice(b"DSSEv1 ");
    out.extend_from_slice(payload_type.len().to_string().as_bytes());
    out.push(b' ');
    out.extend_from_slice(payload_type.as_bytes());
    out.push(b' ');
    out.extend_from_slice(payload.len().to_string().as_bytes());
    out.push(b' ');
    out.extend_from_slice(payload);
    out
}

/// Encodes bytes using standard padded base64.
pub(crate) fn base64_encode(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// Decodes standard padded base64.
pub(crate) fn base64_decode(text: &str) -> Result<Vec<u8>, base64::DecodeError> {
    base64::engine::general_purpose::STANDARD.decode(text)
}

#[cfg(test)]
mod tests {
    //! Purpose:
    //! Pins the DSSE PAE vector and the envelope's JSON shape.
    //!
    //! Called from:
    //! - `cargo test` through Rust's test harness.
    //!
    //! Key details:
    //! - The PAE vector is the one from the DSSE specification.

    use super::*;

    /// Verifies the DSSE specification's `http://example.com/HelloWorld`
    /// example byte-for-byte.
    #[test]
    fn pae_matches_the_dsse_specification_vector() {
        assert_eq!(
            pae("http://example.com/HelloWorld", b"hello world"),
            b"DSSEv1 29 http://example.com/HelloWorld 11 hello world".to_vec()
        );
    }

    /// Verifies an envelope round-trips through JSON with camelCase key names.
    #[test]
    fn envelope_round_trips_with_camel_case_fields() {
        let envelope = Envelope {
            payload_type: PAYLOAD_TYPE.to_string(),
            payload: base64_encode(b"payload"),
            signatures: vec![Signature {
                keyid: "ML-DSA-87:SHA384:abc".to_string(),
                sig: base64_encode(&[7u8; 64]),
            }],
        };
        let bytes = envelope.to_pretty_bytes().expect("serialize");
        let text = String::from_utf8(bytes.clone()).expect("utf8");
        assert!(text.contains("\"payloadType\""));
        assert!(!text.contains("\"payload_type\""));
        assert_eq!(Envelope::from_slice(&bytes).expect("parse"), envelope);
    }

    /// Verifies base64 helpers reject malformed input instead of panicking.
    #[test]
    fn base64_helpers_reject_malformed_input() {
        assert_eq!(base64_decode("aGVsbG8=").expect("valid"), b"hello");
        assert!(base64_decode("not base64!").is_err());
    }
}
