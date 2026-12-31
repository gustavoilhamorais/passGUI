//! Shared TLS configuration for outbound HTTPS clients (Orkestia Vault and updater).

use std::sync::Arc;

/// Blocking rustls configuration using Mozilla roots (`webpki-roots`) and `aws-lc-rs`
/// (preferring post-quantum hybrid X25519MLKEM768 key exchange where offered).
pub fn tls_config() -> ureq::tls::TlsConfig {
    ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::Rustls)
        .root_certs(ureq::tls::RootCerts::WebPki)
        .unversioned_rustls_crypto_provider(Arc::new(rustls::crypto::aws_lc_rs::default_provider()))
        .build()
}
