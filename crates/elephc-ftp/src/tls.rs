//! Purpose:
//! The TLS half of `ftp_ssl_connect()`: one rustls client configuration per FTP
//! session, shared by the control connection and every data connection so the
//! data channel resumes the control channel's session.
//!
//! Called from:
//! - `crate::session::Session::login()` after `AUTH TLS` / `AUTH SSL`.
//! - `crate::data` when the data connection must be protected (`PROT P`).
//!
//! Key details:
//! - php-src creates its `SSL_CTX` without any verification settings, so OpenSSL
//!   runs with `SSL_VERIFY_NONE`: `ftp_ssl_connect()` encrypts the channel but
//!   never authenticates the peer. The verifier here accepts every certificate
//!   for the same reason, while still verifying the handshake signature with
//!   the key in that certificate. No SNI is sent because php-src never sets one.
//! - php-src refuses a protected data connection when the control connection
//!   produced no reusable session. `SessionLedger` records whether rustls ever
//!   stored one so that check has the same trigger.

use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::client::{ClientSessionMemoryCache, ClientSessionStore, Resumption};
use rustls::crypto::{verify_tls12_signature, verify_tls13_signature, WebPkiSupportedAlgorithms};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{ClientConfig, ClientConnection, DigitallySignedStruct, NamedGroup, SignatureScheme};

/// Certificate verifier matching OpenSSL's `SSL_VERIFY_NONE`.
#[derive(Debug)]
struct AcceptAnyCertificate {
    algorithms: WebPkiSupportedAlgorithms,
}

impl ServerCertVerifier for AcceptAnyCertificate {
    /// Accepts the presented chain without building or checking it.
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    /// Verifies the TLS 1.2 signature against the key in the supplied certificate.
    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls12_signature(message, cert, dss, &self.algorithms)
    }

    /// Verifies the TLS 1.3 signature against the key in the supplied certificate.
    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature(message, cert, dss, &self.algorithms)
    }

    /// Advertises the schemes supported by the configured crypto provider.
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.algorithms.supported_schemes()
    }
}

/// Session store that also remembers whether any session was ever saved.
///
/// The storage itself is rustls's bounded in-memory cache; this wrapper only adds
/// the "has the control connection produced a session" bit php-src reads from
/// `ftp->last_ssl_session`.
#[derive(Debug)]
struct SessionLedger {
    /// The actual session and ticket storage.
    cache: Arc<ClientSessionMemoryCache>,
    /// Set once a TLS 1.2 session or a TLS 1.3 ticket has been stored.
    stored: AtomicBool,
}

impl ClientSessionStore for SessionLedger {
    /// Forwards the key-exchange hint to the cache.
    fn set_kx_hint(&self, server_name: ServerName<'static>, group: NamedGroup) {
        self.cache.set_kx_hint(server_name, group);
    }

    /// Returns the cached key-exchange hint.
    fn kx_hint(&self, server_name: &ServerName<'_>) -> Option<NamedGroup> {
        self.cache.kx_hint(server_name)
    }

    /// Stores a TLS 1.2 session and records that a session exists.
    fn set_tls12_session(
        &self,
        server_name: ServerName<'static>,
        value: rustls::client::Tls12ClientSessionValue,
    ) {
        self.stored.store(true, Ordering::Release);
        self.cache.set_tls12_session(server_name, value);
    }

    /// Returns the most recent TLS 1.2 session.
    fn tls12_session(
        &self,
        server_name: &ServerName<'_>,
    ) -> Option<rustls::client::Tls12ClientSessionValue> {
        self.cache.tls12_session(server_name)
    }

    /// Forgets the TLS 1.2 session.
    fn remove_tls12_session(&self, server_name: &ServerName<'static>) {
        self.cache.remove_tls12_session(server_name);
    }

    /// Stores a TLS 1.3 ticket and records that a session exists.
    fn insert_tls13_ticket(
        &self,
        server_name: ServerName<'static>,
        value: rustls::client::Tls13ClientSessionValue,
    ) {
        self.stored.store(true, Ordering::Release);
        self.cache.insert_tls13_ticket(server_name, value);
    }

    /// Hands out one stored TLS 1.3 ticket.
    fn take_tls13_ticket(
        &self,
        server_name: &ServerName<'static>,
    ) -> Option<rustls::client::Tls13ClientSessionValue> {
        self.cache.take_tls13_ticket(server_name)
    }
}

/// TLS state owned by one FTP session.
pub(crate) struct TlsContext {
    /// Configuration shared by the control and data connections.
    config: Arc<ClientConfig>,
    /// The session store, kept to answer `has_session`.
    ledger: Arc<SessionLedger>,
    /// Cache key for resumption; never sent on the wire.
    server_name: ServerName<'static>,
}

impl TlsContext {
    /// Builds the per-session client configuration.
    ///
    /// `peer` is the control connection's remote address. It only keys the
    /// resumption cache, so the control and data connections agree on it even
    /// when the server announces a different passive address.
    pub(crate) fn new(peer: IpAddr) -> Option<Self> {
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let verifier = AcceptAnyCertificate {
            algorithms: provider.signature_verification_algorithms,
        };
        let ledger = Arc::new(SessionLedger {
            cache: Arc::new(ClientSessionMemoryCache::new(8)),
            stored: AtomicBool::new(false),
        });
        let mut config = ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .ok()?
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(verifier))
            .with_no_client_auth();
        config.enable_sni = false;
        config.resumption = Resumption::store(ledger.clone());
        Some(Self {
            config: Arc::new(config),
            ledger,
            server_name: ServerName::IpAddress(peer.into()),
        })
    }

    /// Starts a client handshake state machine for one connection.
    pub(crate) fn connection(&self) -> Option<ClientConnection> {
        ClientConnection::new(self.config.clone(), self.server_name.clone()).ok()
    }

    /// Reports whether the server has issued a session the data channel can resume.
    pub(crate) fn has_session(&self) -> bool {
        self.ledger.stored.load(Ordering::Acquire)
    }
}

#[cfg(test)]
mod tests {
    //! Purpose:
    //! Unit tests for the TLS configuration that need no peer.
    //!
    //! Called from:
    //! - `cargo test -p elephc-ftp` through Rust's test harness.
    //!
    //! Key details:
    //! - The handshake itself is covered against the in-process FTPS server in
    //!   `crate::tests`.

    use super::*;

    /// A fresh context builds a connection and has no session to resume yet.
    #[test]
    fn fresh_context_has_no_session() {
        let context = TlsContext::new("127.0.0.1".parse().unwrap()).expect("config");
        assert!(context.connection().is_some());
        assert!(!context.has_session());
        assert!(!context.config.enable_sni);
    }

    /// Keeps the advertised schemes aligned with the provider's signature verifier.
    #[test]
    fn verifier_advertises_the_provider_schemes() {
        let algorithms = rustls::crypto::ring::default_provider().signature_verification_algorithms;
        let verifier = AcceptAnyCertificate { algorithms };
        assert_eq!(verifier.supported_verify_schemes(), algorithms.supported_schemes());
    }

    /// Both TLS hooks check that a signature covers the supplied handshake message.
    #[test]
    fn verifier_rejects_a_signature_for_a_different_message() {
        use rustls::internal::msgs::codec::Codec;

        let identity = crate::tests::identity();
        let cert = rustls_pemfile::certs(&mut identity.cert_pem.as_bytes())
            .next()
            .expect("fixture certificate")
            .expect("valid certificate");
        let private_key = rustls_pemfile::private_key(&mut identity.key_pem.as_bytes())
            .expect("valid private key")
            .expect("fixture private key");
        let provider = rustls::crypto::ring::default_provider();
        let signing_key = provider.key_provider.load_private_key(private_key).expect("signing key");
        let signer = signing_key
            .choose_scheme(&[SignatureScheme::RSA_PSS_SHA256])
            .expect("RSA-PSS signer");

        let message = b"FTPS handshake signature test";
        let signature = signer.sign(message).expect("signature");
        let mut encoded = Vec::new();
        signer.scheme().encode(&mut encoded);
        u16::try_from(signature.len()).expect("signature length").encode(&mut encoded);
        encoded.extend_from_slice(&signature);
        let signature = DigitallySignedStruct::read_bytes(&encoded).expect("encoded signature");
        let verifier = AcceptAnyCertificate { algorithms: provider.signature_verification_algorithms };

        assert!(verifier.verify_tls12_signature(message, &cert, &signature).is_ok());
        assert!(verifier.verify_tls13_signature(message, &cert, &signature).is_ok());
        assert!(verifier.verify_tls12_signature(b"different message", &cert, &signature).is_err());
        assert!(verifier.verify_tls13_signature(b"different message", &cert, &signature).is_err());
    }
}
