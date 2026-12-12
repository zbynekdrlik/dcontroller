//! The ACME CA and Cloudflare DNS API doubles for the E2E (#247): the
//! unit tests' doubles (`src/tls/doubles`), served on fixed loopback
//! addresses so the suite's server gets its certificate from them as a box
//! gets one from Let's Encrypt (the same client, the same DNS-01 steps).
//!
//! Usage: `acme_double <acme ip:port> <cloudflare ip:port> <token file> <zone> <ca pem out>`
//!
//! The Cloudflare double accepts the token in `<token file>` and holds the
//! one zone `<zone>`; the test CA's certificate is written to `<ca pem
//! out>` once both answer (the spec trusts it), then it runs until killed.

#[allow(dead_code)]
#[path = "../src/tls/doubles/mod.rs"]
mod doubles;

use std::net::SocketAddr;

#[tokio::main]
async fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [acme, cloudflare, token_file, zone, ca_out] = args.as_slice() else {
        eprintln!(
            "usage: acme_double <acme ip:port> <cloudflare ip:port> <token file> <zone> <ca pem out>"
        );
        std::process::exit(2);
    };
    let parse = |a: &str| -> SocketAddr {
        a.parse().unwrap_or_else(|e| {
            eprintln!("acme_double: {a}: {e}");
            std::process::exit(2)
        })
    };
    let token = std::fs::read_to_string(token_file)
        .unwrap_or_else(|e| {
            eprintln!("acme_double: reading {token_file}: {e}");
            std::process::exit(1)
        })
        .trim()
        .to_owned();
    let bind = |addr: SocketAddr| async move {
        tokio::net::TcpListener::bind(addr)
            .await
            .unwrap_or_else(|e| {
                eprintln!("acme_double: binding {addr}: {e}");
                std::process::exit(1)
            })
    };
    let (cf_base, dns) = doubles::cloudflare::serve(
        bind(parse(cloudflare)).await,
        &token,
        &[(zone.as_str(), "zone-e2e")],
    );
    let (directory, ca) = doubles::ca::serve(bind(parse(acme)).await, dns);
    let pem = ca.lock().unwrap().test_ca.pem.clone();
    if let Err(e) = std::fs::write(ca_out, pem) {
        eprintln!("acme_double: writing {ca_out}: {e}");
        std::process::exit(1);
    }
    println!("acme_double: directory {directory}, cloudflare {cf_base}, CA in {ca_out}");
    std::future::pending::<()>().await;
}
