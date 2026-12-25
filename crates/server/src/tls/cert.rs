//! What the listeners show (#247, #376): the certificate that wstack keeps
//! good for the `[tls]` name ([`wstack_https::keep`]: Let's Encrypt by a
//! record at Cloudflare, renewed 30 days before its end), and until there is
//! one a self-signed certificate of ours, so the port answers from the first
//! second and the page can be reached by whoever skips the warning.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::ErrorKind;
use std::path::Path;
use std::sync::Arc;

use rustls::server::{ClientHello, ResolvesServerCert};
use rustls::sign::CertifiedKey;
use wstack_https::{Certificate, Kept, Store};

/// How long the self-signed certificate is valid: a year.
pub const SELF_SIGNED_SECS: i64 = 365 * 24 * 60 * 60;
/// Where the versions before #376 kept the key and the chain, in the store's
/// folder.
pub const BEFORE_WSTACK: &str = "tls.pem";

/// A self-signed certificate for `name`, valid from a day ago for a year,
/// and its end (Unix seconds). It is never stored.
pub fn self_signed(name: &str) -> Result<(Arc<CertifiedKey>, i64), String> {
    let now = super::now_secs();
    let until = now + SELF_SIGNED_SECS;
    let at = |secs: i64| {
        time::OffsetDateTime::from_unix_timestamp(secs).map_err(|e| format!("a time: {e}"))
    };
    let mut params = rcgen::CertificateParams::new(vec![name.to_owned()])
        .map_err(|e| format!("the self-signed certificate: {e}"))?;
    params.not_before = at(now - 24 * 60 * 60)?;
    params.not_after = at(until)?;
    params
        .distinguished_name
        .push(rcgen::DnType::CommonName, name);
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

/// The certificate of every connection: the kept one, else our own.
#[derive(Debug)]
pub struct Shown {
    pub kept: Kept,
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

/// Whether `store` has a certificate for `name`. The one that a version before #376 left in
/// `dir` is taken over first, so none is asked for again; its file stays, for
/// a step back. What is wrong with either is logged, and wstack gets a new
/// one then.
pub fn stored(store: &Store, dir: &Path, name: &str) -> bool {
    match store.certificate(name) {
        Ok(Some(_)) => return true,
        Ok(None) => {}
        Err(why) => {
            tracing::warn!(%name, %why, "TLS: the stored certificate is not usable");
            return false;
        }
    }
    let before = dir.join(BEFORE_WSTACK);
    let pem = match std::fs::read_to_string(&before) {
        Ok(pem) => pem,
        Err(e) if e.kind() == ErrorKind::NotFound => return false,
        Err(e) => {
            tracing::warn!(file = %before.display(), error = %e, "TLS: the certificate of the version before is not taken over");
            return false;
        }
    };
    let kept = Certificate::read(pem, name).and_then(|c| store.keep_certificate(&c));
    match &kept {
        Ok(()) => {
            tracing::info!(%name, file = %before.display(), "TLS: took over the certificate of the version before");
        }
        Err(why) => {
            tracing::warn!(%name, file = %before.display(), %why, "TLS: the certificate of the version before is not taken over");
        }
    }
    kept.is_ok()
}
