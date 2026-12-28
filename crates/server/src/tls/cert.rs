//! What the listeners show (#247, #376): the certificate that wstack keeps
//! good for each `[tls]` name ([`wstack_https::keep`]: Let's Encrypt by a
//! record at Cloudflare, renewed 30 days before its end), and until there is
//! one a self-signed certificate of ours, so the port answers from the first
//! second and the page can be reached by whoever skips the warning.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

use rustls::server::{ClientHello, ResolvesServerCert};
use rustls::sign::CertifiedKey;
use wstack_https::{ByName, Store};

/// How long the self-signed certificate is valid: a year.
pub const SELF_SIGNED_SECS: i64 = 365 * 24 * 60 * 60;

/// A self-signed certificate for `names`, valid from a day ago for a year,
/// and its end (Unix seconds). It is never stored.
pub fn self_signed(names: &[String]) -> Result<(Arc<CertifiedKey>, i64), String> {
    let now = super::now_secs();
    let until = now + SELF_SIGNED_SECS;
    let at = |secs: i64| {
        time::OffsetDateTime::from_unix_timestamp(secs).map_err(|e| format!("a time: {e}"))
    };
    let mut params = rcgen::CertificateParams::new(names)
        .map_err(|e| format!("the self-signed certificate: {e}"))?;
    params.not_before = at(now - 24 * 60 * 60)?;
    params.not_after = at(until)?;
    if let Some(name) = names.first() {
        params
            .distinguished_name
            .push(rcgen::DnType::CommonName, name);
    }
    let key = rcgen::KeyPair::generate().map_err(|e| format!("a key: {e}"))?;
    let cert = params
        .self_signed(&key)
        .map_err(|e| format!("the self-signed certificate: {e}"))?;
    let key = rustls::pki_types::PrivatePkcs8KeyDer::from(key.serialize_der()).into();
    let signing = rustls::crypto::ring::sign::any_supported_type(&key)
        .map_err(|e| format!("the self-signed certificate's key: {e}"))?;
    let shown = CertifiedKey::new(vec![cert.der().clone()], signing);
    Ok((Arc::new(shown), until))
}

/// The certificate of every connection: the one kept for the name it asks
/// for, else our own.
#[derive(Debug)]
pub struct Shown {
    pub kept: ByName,
    pub own: Arc<CertifiedKey>,
}

impl ResolvesServerCert for Shown {
    fn resolve(&self, hello: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        let kept = self.kept.resolve(hello);
        kept.or_else(|| Some(Arc::clone(&self.own)))
    }
}

/// Who asks Cloudflare, in one word: this server on the box `host`. A renewal
/// begins by removing what an earlier one left under its word, and SNV and PP
/// get certificates for the same name: with one word for both, one box would
/// take the other's proof away while Let's Encrypt looks for it. The box's
/// name itself stays here.
pub fn asker(host: &str) -> String {
    let mut hash = DefaultHasher::new();
    host.trim().hash(&mut hash);
    format!("dcontroller-{:08x}", hash.finish() >> 32)
}

/// Whether `store` has a certificate for `name`. One that is not usable is
/// logged, and wstack gets a new one then.
pub fn stored(store: &Store, name: &str) -> bool {
    store
        .certificate(name)
        .inspect_err(|why| tracing::warn!(%name, %why, "TLS: the stored certificate is not usable"))
        .is_ok_and(|c| c.is_some())
}
