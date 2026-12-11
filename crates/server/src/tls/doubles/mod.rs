//! Test doubles of the TLS side (#247, fohmixer's): a test CA, a local
//! Cloudflare DNS API and a local ACME CA. They use nothing of the crate,
//! so the unit tests (`tls::doubles`) and the E2E's `acme_double` example
//! (`#[path]` to this folder) share them.

pub mod ca;
pub mod cloudflare;
pub mod test_ca;
