//! TLS to an HTTPS proxy. The server certificate is verified against the
//! bundled webpki roots plus the operating system's trust store, with the SNI
//! (and name check) set to the node's host. Verification is only skipped when
//! the node explicitly sets `tls_skip_verify`.

use super::Io;
use anyhow::{Context, Result};
use std::sync::Arc;
use tokio_rustls::rustls::client::danger::{
    HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier,
};
use tokio_rustls::rustls::crypto::{
    verify_tls12_signature, verify_tls13_signature, CryptoProvider,
};
use tokio_rustls::rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use tokio_rustls::rustls::{ClientConfig, DigitallySignedStruct, RootCertStore, SignatureScheme};
use tokio_rustls::TlsConnector;

fn provider() -> Arc<CryptoProvider> {
    // The ring backend is what the rest of the workspace already links.
    #[expect(
        deprecated,
        reason = "rustls 0.23.49 flags ring's lack of post-quantum key exchange"
    )]
    let provider = tokio_rustls::rustls::crypto::ring::default_provider();
    Arc::new(provider)
}

fn builder(
) -> tokio_rustls::rustls::ConfigBuilder<ClientConfig, tokio_rustls::rustls::WantsVerifier> {
    ClientConfig::builder_with_provider(provider())
        .with_safe_default_protocol_versions()
        .expect("ring supports the configured rustls protocol versions")
}

#[cfg(test)]
static TEST_ROOTS: parking_lot::Mutex<Vec<CertificateDer<'static>>> =
    parking_lot::Mutex::new(Vec::new());

/// Trust one extra root for the loopback fixtures of this crate's tests.
#[cfg(test)]
pub(crate) fn trust_for_tests(root: CertificateDer<'static>) {
    TEST_ROOTS.lock().push(root);
}

fn roots() -> RootCertStore {
    let mut roots = RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let native = rustls_native_certs::load_native_certs();
    let (added, ignored) = roots.add_parsable_certificates(native.certs);
    tracing::debug!(added, ignored, "loaded system TLS roots");
    #[cfg(test)]
    for root in TEST_ROOTS.lock().iter() {
        let _ = roots.add(root.clone());
    }
    roots
}

fn verified_config() -> Arc<ClientConfig> {
    // Tests add roots at run time, so they build a fresh store every time.
    #[cfg(test)]
    return Arc::new(
        builder()
            .with_root_certificates(roots())
            .with_no_client_auth(),
    );
    #[cfg(not(test))]
    {
        static CONFIG: std::sync::OnceLock<Arc<ClientConfig>> = std::sync::OnceLock::new();
        Arc::clone(CONFIG.get_or_init(|| {
            Arc::new(
                builder()
                    .with_root_certificates(roots())
                    .with_no_client_auth(),
            )
        }))
    }
}

/// Accepts any certificate chain but still verifies handshake signatures. Only
/// used for a node that explicitly opted out of verification.
#[derive(Debug)]
struct SkipVerification(Arc<CryptoProvider>);

impl ServerCertVerifier for SkipVerification {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, tokio_rustls::rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, tokio_rustls::rustls::Error> {
        verify_tls12_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, tokio_rustls::rustls::Error> {
        verify_tls13_signature(
            message,
            cert,
            dss,
            &self.0.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

fn unverified_config() -> Arc<ClientConfig> {
    Arc::new(
        builder()
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(SkipVerification(provider())))
            .with_no_client_auth(),
    )
}

/// TLS to a DNS-over-HTTPS server, always verified, offering HTTP/2 first.
/// The flag says whether HTTP/2 was chosen.
pub(crate) async fn connect_https(io: Box<dyn Io>, host: &str) -> Result<(Box<dyn Io>, bool)> {
    let name = ServerName::try_from(host.to_owned()).context("invalid TLS server name")?;
    let mut config = ClientConfig::clone(&verified_config());
    config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    let tls = TlsConnector::from(Arc::new(config))
        .connect(name, io)
        .await
        .context("TLS handshake with the DNS server failed")?;
    let h2 = tls.get_ref().1.alpn_protocol() == Some(b"h2");
    Ok((Box::new(tls), h2))
}

/// Run a TLS handshake with the proxy at `host` over `io`. `host` is the
/// node's bare host name or IP literal.
pub async fn connect(io: Box<dyn Io>, host: &str, skip_verify: bool) -> Result<Box<dyn Io>> {
    let name = ServerName::try_from(host.to_owned()).context("invalid TLS server name")?;
    let config = if skip_verify {
        tracing::warn!("TLS certificate verification is disabled for an upstream proxy");
        unverified_config()
    } else {
        verified_config()
    };
    let tls = TlsConnector::from(config)
        .connect(name, io)
        .await
        .context("TLS handshake with the upstream proxy failed")?;
    Ok(Box::new(tls))
}
