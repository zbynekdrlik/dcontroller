//! The certificate of the `[tls]` name (#247, fohmixer's `tls.rs`): its
//! store, what it covers and until when, the TLS configuration the
//! listeners serve it with, the self-signed one served before the first is
//! issued, and when one is due for renewal.
//!
//! `<store>/tls.pem` holds the private key and the chain (the certificate
//! first) in one owner-only file, replaced whole, so a crash never leaves a
//! key and a chain that do not go together. The ACME keeper writes it; a
//! certificate put there by hand is served the same way.

use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rustls::pki_types::pem::PemObject as _;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::server::{ClientHello, ResolvesServerCert};
use rustls::sign::CertifiedKey;

/// The store's file: the key, then the chain.
pub const TLS_FILE: &str = "tls.pem";
/// A certificate is renewed when it has less than this left: 30 days.
pub const RENEW_BEFORE_SECS: i64 = 30 * 24 * 60 * 60;
/// How long the self-signed certificate is valid: a year.
pub const SELF_SIGNED_SECS: i64 = 365 * 24 * 60 * 60;

/// What a certificate covers and until when.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CertInfo {
    /// Its DNS names (subject alternative names).
    pub names: Vec<String>,
    /// Its end of validity (Unix seconds).
    pub not_after: i64,
}

impl CertInfo {
    /// Whether it names `name` (exactly; DNS names compare without case).
    pub fn covers(&self, name: &str) -> bool {
        self.names.iter().any(|n| n.eq_ignore_ascii_case(name))
    }

    /// Whole days left at `now` (negative once expired).
    pub fn days_left(&self, now: i64) -> i64 {
        (self.not_after - now).div_euclid(24 * 60 * 60)
    }

    /// Whether it is due for renewal at `now`.
    pub fn renewal_due(&self, now: i64) -> bool {
        self.not_after - now < RENEW_BEFORE_SECS
    }
}

/// A chain and its key, as PEM text, and what the certificate covers.
#[derive(Clone, PartialEq, Eq)]
pub struct Pem {
    pub chain: String,
    pub key: String,
    pub info: CertInfo,
}

impl std::fmt::Debug for Pem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Pem")
            .field("info", &self.info)
            .finish_non_exhaustive()
    }
}

/// The chain's certificates, in order.
fn chain_ders(chain: &str) -> Result<Vec<CertificateDer<'static>>, String> {
    let certs: Vec<CertificateDer<'static>> = CertificateDer::pem_slice_iter(chain.as_bytes())
        .collect::<Result<_, _>>()
        .map_err(|e| format!("the chain does not parse: {e}"))?;
    if certs.is_empty() {
        return Err("the chain holds no certificate".to_owned());
    }
    Ok(certs)
}

/// What the chain's first certificate covers and until when.
pub fn cert_info(chain: &str) -> Result<CertInfo, String> {
    let certs = chain_ders(chain)?;
    let (_, cert) = x509_parser::parse_x509_certificate(&certs[0])
        .map_err(|e| format!("the certificate does not parse: {e}"))?;
    let names = cert
        .subject_alternative_name()
        .map_err(|e| format!("the certificate's names do not parse: {e}"))?
        .map(|san| {
            san.value
                .general_names
                .iter()
                .filter_map(|name| match name {
                    x509_parser::extensions::GeneralName::DNSName(dns) => Some(dns.to_string()),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(CertInfo {
        names,
        not_after: cert.validity().not_after.timestamp(),
    })
}

/// `chain` and `key` as rustls serves them, on ring: a key that is not the
/// certificate's is an error.
pub fn certified_key(chain: &str, key: &str) -> Result<Arc<CertifiedKey>, String> {
    let certs = chain_ders(chain)?;
    let key = PrivateKeyDer::from_pem_slice(key.as_bytes())
        .map_err(|e| format!("the private key does not parse: {e}"))?;
    let signing = rustls::crypto::ring::sign::any_supported_type(&key)
        .map_err(|e| format!("the private key is not usable: {e}"))?;
    let certified = CertifiedKey::new(certs, signing);
    certified
        .keys_match()
        .map_err(|e| format!("the certificate and the key do not go together: {e}"))?;
    Ok(Arc::new(certified))
}

/// The one certificate, served to every client (any SNI, or none).
#[derive(Debug)]
struct Always(Arc<CertifiedKey>);

impl ResolvesServerCert for Always {
    fn resolve(&self, _hello: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        Some(Arc::clone(&self.0))
    }
}

/// rustls's ring provider, the one fohmixer's modules use (no C toolchain
/// beyond ring's). rustls 0.23.48 marks it deprecated because ring has no
/// post-quantum key exchange; its own crate-features default still picks
/// it the same way (`#[allow(deprecated)]` inside rustls), so this does too.
#[allow(deprecated)]
fn ring_provider() -> rustls::crypto::CryptoProvider {
    rustls::crypto::ring::default_provider()
}

/// The provider every TLS configuration here is built with.
pub fn provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(ring_provider())
}

/// Makes [`provider`] the process's default, once: the clients built
/// without one (instant-acme's, hyper-rustls's) use it then. A second call
/// (or another default already set) changes nothing.
pub fn install_provider() {
    if rustls::crypto::CryptoProvider::install_default(ring_provider()).is_err() {
        tracing::debug!("TLS: a crypto provider was already the default");
    }
}

/// The listeners' TLS configuration for `key`: rustls on ring, TLS 1.2 and
/// 1.3, ALPN offering HTTP/1.1 only (the listeners serve HTTP/1 only).
pub fn server_config(key: Arc<CertifiedKey>) -> Result<Arc<rustls::ServerConfig>, String> {
    let mut config = rustls::ServerConfig::builder_with_provider(provider())
        .with_safe_default_protocol_versions()
        .map_err(|e| format!("TLS versions: {e}"))?
        .with_no_client_auth()
        .with_cert_resolver(Arc::new(Always(key)));
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(Arc::new(config))
}

/// A checked chain and key: they parse, go together, and cover `name`.
pub fn checked(chain: String, key: String, name: &str) -> Result<Pem, String> {
    certified_key(&chain, &key)?;
    let info = cert_info(&chain)?;
    if !info.covers(name) {
        return Err(format!(
            "the certificate names {:?}, not {name}",
            info.names
        ));
    }
    Ok(Pem { chain, key, info })
}

/// A self-signed certificate for `name`, valid from a day ago for a year:
/// what the listeners serve until the first certificate is issued (never
/// stored).
pub fn self_signed(name: &str) -> Result<Pem, String> {
    let now = super::now_secs();
    let at = |secs: i64| {
        time::OffsetDateTime::from_unix_timestamp(secs).map_err(|e| format!("a time: {e}"))
    };
    let mut params = rcgen::CertificateParams::new(vec![name.to_owned()])
        .map_err(|e| format!("the self-signed certificate: {e}"))?;
    params.not_before = at(now - 24 * 60 * 60)?;
    params.not_after = at(now + SELF_SIGNED_SECS)?;
    params
        .distinguished_name
        .push(rcgen::DnType::CommonName, name);
    let key = rcgen::KeyPair::generate().map_err(|e| format!("a key: {e}"))?;
    let cert = params
        .self_signed(&key)
        .map_err(|e| format!("the self-signed certificate: {e}"))?;
    checked(cert.pem(), key.serialize_pem(), name)
}

/// Writes `data` to `path` whole: a new file next to it (`mode`), synced,
/// then a rename, then the folder synced, so a crash never leaves half a
/// file or loses the rename. A temporary file a crashed write left is
/// removed first.
pub fn replace(path: &Path, data: &[u8], mode: u32) -> io::Result<()> {
    let tmp = path.with_extension("new");
    match std::fs::remove_file(&tmp) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(mode);
    }
    #[cfg(not(unix))]
    let _ = mode;
    let mut file = options.open(&tmp)?;
    file.write_all(data)?;
    file.sync_all()?;
    std::fs::rename(&tmp, path)?;
    #[cfg(unix)]
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::File::open(dir)?.sync_all()?;
    }
    Ok(())
}

/// The PEM blocks of `text` whose label ends with `label`, joined, each as
/// written (`BEGIN` to `END` line).
fn blocks(text: &str, label: &str) -> String {
    let mut out = String::new();
    let mut inside = false;
    for line in text.lines() {
        let line = line.trim_end();
        if let Some(l) = line
            .strip_prefix("-----BEGIN ")
            .and_then(|r| r.strip_suffix("-----"))
        {
            inside = l.ends_with(label);
        }
        if inside {
            out.push_str(line);
            out.push('\n');
        }
        if line.starts_with("-----END ") {
            inside = false;
        }
    }
    out
}

/// Creates `dir` (and its parents) when missing; a new `dir` is owner-only.
pub fn make_private_dir(dir: &Path) -> io::Result<()> {
    if dir.is_dir() {
        return Ok(());
    }
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt as _;
        builder.mode(0o700);
    }
    builder.create(dir)
}

/// The certificate store: `<store>/tls.pem`, the key and the chain.
#[derive(Debug, Clone)]
pub struct CertStore {
    dir: PathBuf,
}

impl CertStore {
    /// The store in `dir`.
    pub fn new(dir: &Path) -> Self {
        Self {
            dir: dir.to_path_buf(),
        }
    }

    /// Its folder.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The file's path.
    pub fn path(&self) -> PathBuf {
        self.dir.join(TLS_FILE)
    }

    /// The stored chain and key for `name`: `Ok(None)` when there is none,
    /// an error when the file does not parse, its key and chain do not go
    /// together or it does not cover `name` (the caller logs it and gets a
    /// new one).
    pub fn load(&self, name: &str) -> io::Result<Option<Result<Pem, String>>> {
        let text = match std::fs::read_to_string(self.path()) {
            Ok(text) => text,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        Ok(Some(checked(
            blocks(&text, "CERTIFICATE"),
            blocks(&text, "PRIVATE KEY"),
            name,
        )))
    }

    /// Stores a checked chain and key in one owner-only file, replaced whole
    /// (a crash leaves the old pair or the new one, never a mix or half a
    /// file).
    pub fn save(&self, pem: &Pem) -> io::Result<()> {
        make_private_dir(&self.dir)?;
        let mut text = pem.key.clone();
        if !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str(&pem.chain);
        replace(&self.path(), text.as_bytes(), 0o600)
    }

    /// Whether the store can be written now: its folder made, a probe file
    /// written whole and removed. Checked before a certificate is ordered.
    pub fn writable(&self) -> Result<(), String> {
        let probe = self.dir.join(".probe");
        make_private_dir(&self.dir)
            .and_then(|()| replace(&probe, b"probe\n", 0o600))
            .and_then(|()| std::fs::remove_file(&probe))
            .map_err(|e| format!("the store {} cannot be written: {e}", self.dir.display()))
    }
}
