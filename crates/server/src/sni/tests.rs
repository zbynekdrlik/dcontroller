//! Tests of `[sni]` (#247): its check against the rest of the box config
//! and the HAProxy configuration rendered from it.

use super::*;

/// A box config with `[tls]` (a direct and a proxied listener) and `extra`.
fn box_config(extra: &str) -> String {
    format!(
        "bind = \"127.0.0.1:18080\"\nweb_dir = \"/opt/dcontroller/web\"\n\n\
         [tls]\nlisten = [\"10.77.9.25:2053\", \"127.0.0.1:2053\"]\nproxied = [\"127.0.0.1:2054\"]\n\
         name = \"dcontroller.newlevel.media\"\n\n{extra}"
    )
}

const SNV: &str = "[sni]\n\
    listen = [\"10.77.9.25:443\", \"127.0.0.1:443\"]\n\
    default = { address = \"127.0.0.1:4443\", send_proxy_v2 = true }\n\n\
    [[sni.route]]\n\
    name = \"dcontroller.newlevel.media\"\n\
    address = \"127.0.0.1:2054\"\n\
    send_proxy_v2 = true\n";

fn parsed(extra: &str) -> anyhow::Result<crate::Config> {
    crate::Config::parse(&box_config(extra))
}

/// The error of a box config with `extra`, which must be refused.
fn refused(extra: &str) -> String {
    format!("{:#}", parsed(extra).unwrap_err())
}

#[test]
fn a_box_config_names_the_proxys_addresses_and_backends() {
    let cfg = parsed(SNV).unwrap();
    let sni = cfg.sni.unwrap();
    assert_eq!(
        sni.listen,
        vec![
            "10.77.9.25:443".parse().unwrap(),
            "127.0.0.1:443".parse().unwrap()
        ]
    );
    assert_eq!(
        sni.default,
        Backend {
            address: "127.0.0.1:4443".parse().unwrap(),
            send_proxy_v2: true,
        }
    );
    assert_eq!(
        sni.routes,
        vec![Route {
            name: "dcontroller.newlevel.media".into(),
            address: "127.0.0.1:2054".parse().unwrap(),
            send_proxy_v2: true,
        }]
    );
    // Without `[sni]`: none (install.sh then touches nothing of the proxy).
    assert_eq!(parsed("").unwrap().sni, None);
    // With `[sni]` and no `[tls]` (another app's names only).
    let other = "[sni]\nlisten = [\"10.77.9.25:443\"]\n\
        default = { address = \"127.0.0.1:4443\", send_proxy_v2 = true }\n\
        [[sni.route]]\nname = \"other.example.org\"\naddress = \"127.0.0.1:9443\"\nsend_proxy_v2 = false\n";
    let text = format!("bind = \"127.0.0.1:18080\"\nweb_dir = \"/w\"\n{other}");
    assert!(crate::Config::parse(&text).unwrap().sni.is_some());
}

#[test]
fn the_rendered_config_passes_tls_through_by_name_and_logs_each_decision() {
    let sni = parsed(SNV).unwrap().sni.unwrap();
    let expected = "\
# dcontroller's SNI proxy on :443 (#247), run by dcontroller-sni.service.
# Written by dcontroller's install.sh from [sni] in /etc/dcontroller/config.toml
# (`dcontroller --sni-config`): edit [sni] there, the next install writes this again.
# TLS passes through: the proxy reads only the ClientHello's name.

global
    log stdout format short daemon
    user haproxy
    group haproxy
    chroot /var/lib/haproxy
    maxconn 4096

defaults
    mode tcp
    log global
    timeout connect 5s
    timeout client 1h
    timeout server 1h
    timeout client-fin 30s
    timeout server-fin 30s

frontend sni
    bind 10.77.9.25:443
    bind 127.0.0.1:443
    tcp-request inspect-delay 5s
    tcp-request content set-var(sess.sni) req.ssl_sni,lower if { req.ssl_hello_type 1 }
    tcp-request content accept if { req.ssl_hello_type 1 }
    log-format \"sni=%[var(sess.sni)] backend=%b client=%ci:%cp to=%fi:%fp server=%si:%sp bytes_in=%U bytes_out=%B time_ms=%Tt state=%ts\"
    use_backend dcontroller.newlevel.media if { var(sess.sni) -m str dcontroller.newlevel.media }
    default_backend default

backend dcontroller.newlevel.media
    server dcontroller.newlevel.media 127.0.0.1:2054 send-proxy-v2

backend default
    server default 127.0.0.1:4443 send-proxy-v2
";
    assert_eq!(render(&sni), expected);
}

#[test]
fn names_match_without_case_ipv6_is_bracketed_and_proxy_v2_only_where_asked() {
    let extra = "[sni]\nlisten = [\"10.77.8.205:443\", \"[::1]:443\"]\n\
        default = { address = \"[::1]:4443\", send_proxy_v2 = false }\n\
        [[sni.route]]\nname = \"DController.NewLevel.media\"\naddress = \"127.0.0.1:2054\"\nsend_proxy_v2 = true\n\
        [[sni.route]]\nname = \"other.example.org\"\naddress = \"[2001:db8::5]:443\"\nsend_proxy_v2 = false\n";
    let text = render(&parsed(extra).unwrap().sni.unwrap());
    for line in [
        "    bind 10.77.8.205:443\n",
        "    bind [::1]:443\n",
        "    use_backend dcontroller.newlevel.media if { var(sess.sni) -m str dcontroller.newlevel.media }\n",
        "    use_backend other.example.org if { var(sess.sni) -m str other.example.org }\n",
        "    server dcontroller.newlevel.media 127.0.0.1:2054 send-proxy-v2\n",
        "    server other.example.org [2001:db8::5]:443\n",
        "    server default [::1]:4443\n",
    ] {
        assert!(text.contains(line), "{line:?} not in:\n{text}");
    }
    // The routes keep their order, before the default.
    let first = text.find("use_backend dcontroller").unwrap();
    let second = text.find("use_backend other").unwrap();
    let default = text.find("default_backend default").unwrap();
    assert!(first < second && second < default, "{text}");
}

#[test]
fn sni_is_refused_where_it_would_listen_or_route_wrong() {
    let with = |listen: &str, default: &str, routes: &str| {
        format!("[sni]\nlisten = [{listen}]\ndefault = {default}\n{routes}")
    };
    let presenter = "{ address = \"127.0.0.1:4443\", send_proxy_v2 = true }";
    let route = |name: &str, address: &str, v2: bool| {
        format!("[[sni.route]]\nname = \"{name}\"\naddress = \"{address}\"\nsend_proxy_v2 = {v2}\n")
    };
    let dc = route("dcontroller.newlevel.media", "127.0.0.1:2054", true);
    let cases: Vec<(String, &str)> = vec![
        (with("", presenter, &dc), "at least one ip:port"),
        (with("\"10.77.9.25:0\"", presenter, &dc), "port 0"),
        // Every address of the box would include the Dante leg.
        (
            with("\"0.0.0.0:443\"", presenter, &dc),
            "name the box's LAN address",
        ),
        (
            with("\"[::]:443\"", presenter, &dc),
            "name the box's LAN address",
        ),
        (
            with("\"10.77.9.25:443\", \"10.77.9.25:443\"", presenter, &dc),
            "takes 10.77.9.25:443 again",
        ),
        // dcontroller's own ports.
        (
            with("\"127.0.0.1:18080\"", presenter, &dc),
            "takes dcontroller's own 127.0.0.1:18080",
        ),
        (
            with("\"10.77.9.25:2053\"", presenter, &dc),
            "takes dcontroller's own 10.77.9.25:2053",
        ),
        (
            with("\"127.0.0.1:2054\"", presenter, &dc),
            "takes dcontroller's own 127.0.0.1:2054",
        ),
        (
            with("\"10.77.9.25:443\"", presenter, ""),
            "at least one name",
        ),
        (
            with(
                "\"10.77.9.25:443\"",
                presenter,
                &route("localhost", "127.0.0.1:2054", true),
            ),
            "a DNS name",
        ),
        (
            with(
                "\"10.77.9.25:443\"",
                presenter,
                &format!(
                    "{dc}{}",
                    route("DCONTROLLER.newlevel.media", "127.0.0.1:2055", true)
                ),
            ),
            "twice",
        ),
        // Through the proxy every client comes from loopback: a direct
        // listener or the plain bind would take each one for the box.
        (
            with(
                "\"10.77.9.25:443\"",
                presenter,
                &route("dcontroller.newlevel.media", "127.0.0.1:2053", false),
            ),
            "every client would be the box",
        ),
        (
            with(
                "\"10.77.9.25:443\"",
                "{ address = \"127.0.0.1:18080\", send_proxy_v2 = false }",
                &dc,
            ),
            "every client would be the box",
        ),
        // A proxied listener closes a connection without the header.
        (
            with(
                "\"10.77.9.25:443\"",
                presenter,
                &route("dcontroller.newlevel.media", "127.0.0.1:2054", false),
            ),
            "send_proxy_v2 = true",
        ),
        // A loop back into the proxy, an address without a port.
        (
            with(
                "\"10.77.9.25:443\"",
                "{ address = \"10.77.9.25:443\", send_proxy_v2 = true }",
                &dc,
            ),
            "the proxy's own 10.77.9.25:443",
        ),
        (
            with(
                "\"10.77.9.25:443\"",
                "{ address = \"0.0.0.0:4443\", send_proxy_v2 = true }",
                &dc,
            ),
            "a named address and a port",
        ),
    ];
    for (extra, why) in cases {
        let error = refused(&extra);
        assert!(error.contains(why), "{extra}\n=> {error} (wanted {why})");
    }
    // Unknown keys, and a backend that does not say whether PROXY v2 goes
    // first, are refused.
    assert!(refused(&format!("{SNV}typo = 1\n")).contains("typo"));
    let unsaid =
        "[sni]\nlisten = [\"10.77.9.25:443\"]\ndefault = { address = \"127.0.0.1:4443\" }\n";
    assert!(refused(&format!("{unsaid}{dc}")).contains("send_proxy_v2"));
}
