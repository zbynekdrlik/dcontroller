//! Puts a certificate of a test CA into the server's store, as wstack keeps
//! it, for the browser tests (#376): `store_certificate <store> <name> <ca.pem>`.
//! The CA's certificate is written to `<ca.pem>`, which the tests trust.

#[path = "../src/tls/test_ca.rs"]
mod test_ca;

use std::path::Path;

const DAY: i64 = 24 * 60 * 60;

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [store, name, ca_file] = args.as_slice() else {
        anyhow::bail!("usage: store_certificate <store> <name> <ca.pem>");
    };
    let ca = test_ca::TestCa::new();
    let now = dcontroller::tls::now_secs();
    let (chain, key) = ca.leaf(&[name], now - DAY, now + 90 * DAY);
    let store = wstack_https::Store::new(Path::new(store));
    wstack_https::Certificate::read(format!("{chain}{key}"), name)
        .and_then(|c| store.keep_certificate(&c))
        .map_err(anyhow::Error::msg)?;
    std::fs::write(ca_file, &ca.pem)?;
    Ok(())
}
