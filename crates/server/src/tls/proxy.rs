//! The PROXY protocol v2 header of a proxied listener (#247, `[tls]
//! proxied`). The box's SNI proxy (HAProxy, `dcontroller-sni.service`,
//! `send-proxy-v2`) owns :443, reads only the ClientHello's name and passes
//! the TLS bytes through; before them it sends this header with the
//! client's address and the address the client reached. TLS ends here, so
//! the header is the only place the client is named: every TCP peer of the
//! listener is the proxy, on loopback.
//!
//! [`client`] reads exactly the header (never a byte of the ClientHello
//! after it) and names the client, or says why the connection is closed: a
//! peer that is not loopback (only the proxy on this box may name a
//! client), no header, a v1 (text) header, one that does not parse, a LOCAL
//! one (it names no client), one for another protocol than TCP over IPv4
//! or IPv6, or one longer than [`MAX_HEADER`]. Its wait is bounded by the
//! listener's handshake bound (`listen::Capped`).
//!
//! A process on the box can connect to the listener and name any client:
//! the box is trusted already (a loopback peer keeps its Access headers on
//! every listener, `tls::peer`), so this adds no trust.

use std::net::SocketAddr;

use ppp::v2::{Addresses, Command, Header, Protocol};
use tokio::io::{AsyncRead, AsyncReadExt as _};

use super::peer::Peer;

/// The fixed part of a v2 header: the signature, version and command,
/// family and protocol, and the length of the rest.
pub const FIXED: usize = 16;
/// The longest header taken: the addresses of TCP over IPv6 (36 bytes) and
/// room for the TLVs HAProxy may add (none with plain `send-proxy-v2`).
pub const MAX_HEADER: usize = 512;
/// How a v1 header starts.
const V1: &[u8] = b"PROXY ";

/// Reads the PROXY v2 header from `stream`, whose TCP peer is `remote`:
/// the client it names (`remote`) and the address it reached (`local`).
/// Reads nothing when `remote` is not loopback.
pub async fn client<R: AsyncRead + Unpin>(
    stream: &mut R,
    remote: SocketAddr,
) -> Result<Peer, String> {
    if !remote.ip().to_canonical().is_loopback() {
        return Err(format!(
            "the peer {remote} is not loopback: only the SNI proxy on this box connects here"
        ));
    }
    let mut header = vec![0u8; FIXED];
    stream
        .read_exact(&mut header)
        .await
        .map_err(|e| format!("no PROXY header: {e}"))?;
    let rest = fixed(&header)?;
    header.resize(FIXED + rest, 0);
    stream
        .read_exact(&mut header[FIXED..])
        .await
        .map_err(|e| format!("a PROXY v2 header cut short: {e}"))?;
    parse(&header)
}

/// Checks the fixed part `head` ([`FIXED`] bytes): how many bytes follow.
pub fn fixed(head: &[u8]) -> Result<usize, String> {
    if head.starts_with(V1) {
        return Err("a PROXY v1 header: the proxy must send v2 (send-proxy-v2)".to_owned());
    }
    if head.len() < FIXED || !head.starts_with(ppp::v2::PROTOCOL_PREFIX) {
        return Err("no PROXY header: the connection starts with other bytes".to_owned());
    }
    let rest = usize::from(u16::from_be_bytes([head[14], head[15]]));
    if FIXED + rest > MAX_HEADER {
        return Err(format!(
            "a PROXY v2 header of {} bytes, above {MAX_HEADER}",
            FIXED + rest
        ));
    }
    Ok(rest)
}

/// The client a whole v2 header names (see the module doc).
pub fn parse(header: &[u8]) -> Result<Peer, String> {
    let rest = fixed(header)?;
    if header.len() != FIXED + rest {
        return Err(format!(
            "a PROXY v2 header of {} bytes where it says {}",
            header.len(),
            FIXED + rest
        ));
    }
    let parsed =
        Header::try_from(header).map_err(|e| format!("a malformed PROXY v2 header: {e}"))?;
    if let Some(Err(e)) = parsed.tlvs().find(Result::is_err) {
        return Err(format!("a malformed PROXY v2 header: {e}"));
    }
    if parsed.command != Command::Proxy {
        return Err("a PROXY v2 LOCAL header: it names no client".to_owned());
    }
    if parsed.protocol != Protocol::Stream {
        return Err(format!(
            "a PROXY v2 header for {:?}, not TCP",
            parsed.protocol
        ));
    }
    match parsed.addresses {
        Addresses::IPv4(a) => Ok(Peer {
            remote: SocketAddr::from((a.source_address, a.source_port)),
            local: Some(SocketAddr::from((
                a.destination_address,
                a.destination_port,
            ))),
        }),
        Addresses::IPv6(a) => Ok(Peer {
            remote: SocketAddr::from((a.source_address, a.source_port)),
            local: Some(SocketAddr::from((
                a.destination_address,
                a.destination_port,
            ))),
        }),
        Addresses::Unix(_) | Addresses::Unspecified => {
            Err("a PROXY v2 header with no IP addresses: it names no client".to_owned())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ppp::v2::{Builder, Version};

    /// A v2 header naming `from` reaching `to` over TCP.
    pub(crate) fn header(from: &str, to: &str) -> Vec<u8> {
        let addresses: (SocketAddr, SocketAddr) = (from.parse().unwrap(), to.parse().unwrap());
        Builder::with_addresses(Version::Two | Command::Proxy, Protocol::Stream, addresses)
            .build()
            .unwrap()
    }

    fn loopback() -> SocketAddr {
        "127.0.0.1:41000".parse().unwrap()
    }

    #[tokio::test]
    async fn a_v2_header_names_the_client_and_the_rest_is_left_unread() {
        for (from, to) in [
            ("10.77.9.31:50000", "10.77.9.25:443"),
            ("[2001:db8::7]:50000", "[2001:db8::1]:443"),
        ] {
            let mut bytes = header(from, to);
            bytes.extend_from_slice(b"\x16\x03\x01hello");
            let mut stream = &bytes[..];
            let peer = client(&mut stream, loopback()).await.unwrap();
            assert_eq!(peer.remote, from.parse().unwrap());
            assert_eq!(peer.local, Some(to.parse().unwrap()));
            assert_eq!(stream, b"\x16\x03\x01hello", "{from}");
        }
        // A TLV after the addresses is read with the header.
        let mut bytes = Builder::with_addresses(
            Version::Two | Command::Proxy,
            Protocol::Stream,
            (
                "10.77.9.31:1".parse::<SocketAddr>().unwrap(),
                "10.77.9.25:443".parse::<SocketAddr>().unwrap(),
            ),
        )
        .write_tlv(ppp::v2::Type::NoOp, b"pad")
        .unwrap()
        .build()
        .unwrap();
        bytes.push(0x16);
        let mut stream = &bytes[..];
        assert_eq!(
            client(&mut stream, "[::1]:1".parse().unwrap())
                .await
                .unwrap()
                .remote,
            "10.77.9.31:1".parse().unwrap()
        );
        assert_eq!(stream, [0x16]);
    }

    #[tokio::test]
    async fn a_connection_without_a_v2_header_is_refused() {
        let refused = |bytes: Vec<u8>, remote: &'static str, why: &'static str| async move {
            let mut stream = &bytes[..];
            let error = client(&mut stream, remote.parse().unwrap())
                .await
                .unwrap_err();
            assert!(error.contains(why), "{error} (wanted {why})");
        };
        let good = header("10.77.9.31:50000", "10.77.9.25:443");
        // Only the SNI proxy on the box, on loopback, may name a client.
        refused(good.clone(), "10.77.9.31:50000", "not loopback").await;
        refused(good.clone(), "[::ffff:10.0.0.1]:1", "not loopback").await;
        // A TLS ClientHello with no header before it.
        let mut hello = vec![0x16, 0x03, 0x01, 0x02, 0x00, 0x01];
        hello.resize(300, 0);
        refused(hello, "127.0.0.1:1", "no PROXY header").await;
        refused(
            b"PROXY TCP4 10.77.9.31 10.77.9.25 50000 443\r\n".to_vec(),
            "127.0.0.1:1",
            "a PROXY v1 header",
        )
        .await;
        refused(
            b"GET / HTTP/1.1\r\n\r\n".to_vec(),
            "127.0.0.1:1",
            "no PROXY header",
        )
        .await;
        refused(b"\r\n\r\n".to_vec(), "127.0.0.1:1", "no PROXY header").await;
        // Cut short after the fixed part.
        refused(good[..20].to_vec(), "127.0.0.1:1", "cut short").await;
        // A version other than 2.
        let mut v3 = good.clone();
        v3[12] = 0x31;
        refused(v3, "127.0.0.1:1", "malformed").await;
        // Addresses shorter than the family needs.
        let mut short = good[..FIXED].to_vec();
        short[15] = 4;
        short.extend_from_slice(&[10, 0, 0, 1]);
        refused(short, "127.0.0.1:1", "malformed").await;
        // A TLV that runs past the header's end.
        let mut tlv = good.clone();
        tlv.extend_from_slice(&[0x04, 0x00, 0x09, 1]);
        let len = u16::try_from(tlv.len() - FIXED).unwrap().to_be_bytes();
        tlv[14..16].copy_from_slice(&len);
        refused(tlv, "127.0.0.1:1", "malformed").await;
        // A length above the bound.
        let mut long = good[..FIXED].to_vec();
        long[14..16].copy_from_slice(&u16::MAX.to_be_bytes());
        refused(long, "127.0.0.1:1", "above 512").await;
        // LOCAL (a health check) names no client; neither does UDP nor an
        // unspecified family.
        let local = Builder::with_addresses(
            Version::Two | Command::Local,
            Protocol::Unspecified,
            ppp::v2::Addresses::Unspecified,
        )
        .build()
        .unwrap();
        refused(local, "127.0.0.1:1", "LOCAL").await;
        let udp = Builder::with_addresses(
            Version::Two | Command::Proxy,
            Protocol::Datagram,
            (
                "10.77.9.31:1".parse::<SocketAddr>().unwrap(),
                "10.77.9.25:443".parse::<SocketAddr>().unwrap(),
            ),
        )
        .build()
        .unwrap();
        refused(udp, "127.0.0.1:1", "not TCP").await;
        let none = Builder::with_addresses(
            Version::Two | Command::Proxy,
            Protocol::Stream,
            ppp::v2::Addresses::Unspecified,
        )
        .build()
        .unwrap();
        refused(none, "127.0.0.1:1", "no IP addresses").await;
    }
}
