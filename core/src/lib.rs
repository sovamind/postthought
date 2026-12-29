//! PostThought: tag and file mail in Outlook (Microsoft Graph) and Gmail (Gmail API).
pub mod auth;
pub mod config;
pub mod engine;
pub mod model;
pub mod plan;
pub mod provider;
pub mod rules;
pub mod skill;

/// Picks the encryption library once. Every client calls this before connecting.
// "ring" lacks post-quantum key exchange; the alternative is much harder to cross-compile.
#[allow(deprecated)]
pub(crate) fn init_tls() {
    let _ = rustls::crypto::ring::default_provider().install_default();
}
