//! A test CA and the leaf certificates it signs.

use rcgen::{BasicConstraints, CertificateParams, DnType, IsCa, Issuer, KeyPair, KeyUsagePurpose};

/// A test CA.
pub struct TestCa {
    pub pem: String,
    issuer: Issuer<'static, KeyPair>,
}

impl TestCa {
    #[allow(clippy::new_without_default)] // test support: a new CA each time
    pub fn new() -> Self {
        let mut params = CertificateParams::new(Vec::<String>::new()).unwrap();
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        params
            .distinguished_name
            .push(DnType::CommonName, "dcontroller test CA");
        params.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
        let key = KeyPair::generate().unwrap();
        let cert = params.self_signed(&key).unwrap();
        Self {
            pem: cert.pem(),
            issuer: Issuer::new(params, key),
        }
    }

    /// A leaf for `names` valid from `not_before` to `not_after` (Unix
    /// seconds): its chain PEM and its key PEM.
    pub fn leaf(&self, names: &[&str], not_before: i64, not_after: i64) -> (String, String) {
        let mut params =
            CertificateParams::new(names.iter().map(|n| n.to_string()).collect::<Vec<_>>())
                .unwrap();
        params.not_before = time::OffsetDateTime::from_unix_timestamp(not_before).unwrap();
        params.not_after = time::OffsetDateTime::from_unix_timestamp(not_after).unwrap();
        let key = KeyPair::generate().unwrap();
        let cert = params.signed_by(&key, &self.issuer).unwrap();
        (cert.pem(), key.serialize_pem())
    }

    /// Signs a CSR (DER) as a CA would: the certificate's PEM when the CSR
    /// is well formed and asks for exactly `name`.
    pub fn sign_csr(&self, der: &[u8], name: &str) -> Result<String, String> {
        let csr = rcgen::CertificateSigningRequestParams::from_der(&der.into())
            .map_err(|e| format!("bad CSR: {e}"))?;
        let names: Vec<String> = csr
            .params
            .subject_alt_names
            .iter()
            .map(|san| match san {
                rcgen::SanType::DnsName(dns) => dns.as_str().to_owned(),
                other => format!("{other:?}"),
            })
            .collect();
        if names != [name] {
            return Err(format!("the CSR asks for {names:?}, not {name}"));
        }
        let cert = csr.signed_by(&self.issuer).map_err(|e| e.to_string())?;
        Ok(cert.pem())
    }
}
