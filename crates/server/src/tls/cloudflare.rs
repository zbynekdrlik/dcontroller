//! The Cloudflare DNS API calls of the ACME DNS-01 challenge (#247,
//! fohmixer's `cloudflare.rs`): find the zone of the `[tls]` name, list,
//! add and delete the TXT records at `_acme-challenge.<name>`. The token
//! (`token.rs`) needs `Zone > DNS > Edit` on that zone. The base URL is
//! `[tls] cloudflare_api` ([`API`]; the tests point it at a double).

use axum::http::Method;
use serde_json::{Value, json};

use super::http_client::HttpClient;
use super::token::CfToken;

/// The Cloudflare API.
pub const API: &str = "https://api.cloudflare.com/client/v4";
/// The TTL of a challenge record (seconds; Cloudflare's minimum).
pub const TXT_TTL: u32 = 60;

/// The comment Cloudflare shows on this box's challenge records. Both rig
/// boxes get a certificate for the same name, so each comment carries the
/// box's own id (`acme::box_id`): a box lists and removes only records with
/// its own comment, never the other box's challenge in flight nor another
/// client's record. A record is removed by its id after the check; one an
/// interrupted attempt left is found by this comment at the next attempt.
pub fn txt_comment(box_id: &str) -> String {
    format!("dcontroller ACME DNS-01, box {box_id} (removed after the check)")
}

/// The zones a name may belong to, longest first, down to two labels
/// (`a.b.example.org` → `a.b.example.org`, `b.example.org`, `example.org`).
pub fn zone_candidates(name: &str) -> Vec<String> {
    let labels: Vec<&str> = name.split('.').collect();
    (0..labels.len().saturating_sub(1))
        .map(|skip| labels[skip..].join("."))
        .collect()
}

/// One API client for one token and one box's record comment.
pub struct Dns<'a> {
    http: &'a HttpClient,
    base: &'a str,
    token: &'a CfToken,
    comment: String,
}

impl<'a> Dns<'a> {
    /// The API at `base` (normally [`API`]) with `token`, writing and
    /// listing the records of the box `box_id` ([`txt_comment`]).
    pub fn new(http: &'a HttpClient, base: &'a str, token: &'a CfToken, box_id: &str) -> Self {
        Self {
            http,
            base,
            token,
            comment: txt_comment(box_id),
        }
    }

    /// One call: its `result`, or an error with the HTTP status and
    /// Cloudflare's first error message (never the token).
    async fn call(
        &self,
        method: Method,
        path: &str,
        body: Option<&Value>,
    ) -> Result<Value, String> {
        let what = format!("Cloudflare {method} {path}");
        let reply = self
            .http
            .send(
                method,
                &format!("{}{path}", self.base),
                Some(self.token.expose()),
                body,
            )
            .await
            .map_err(|e| format!("{what}: {e:#}"))?;
        let answer: Value = reply.json().unwrap_or(Value::Null);
        if (200..300).contains(&reply.status) && answer["success"] == json!(true) {
            return Ok(answer["result"].clone());
        }
        let message = answer["errors"][0]["message"]
            .as_str()
            .map_or_else(|| reply.snippet(), str::to_owned);
        Err(format!("{what}: HTTP {}: {message}", reply.status))
    }

    /// The id of the zone `name` belongs to (the longest zone this token sees).
    pub async fn zone_id(&self, name: &str) -> Result<String, String> {
        for candidate in zone_candidates(name) {
            let zones = self
                .call(Method::GET, &format!("/zones?name={candidate}"), None)
                .await?;
            if let Some(id) = zones[0]["id"].as_str() {
                return Ok(id.to_owned());
            }
        }
        Err(format!(
            "no Cloudflare zone for {name}: the token must see its zone (Zone > DNS > Edit)"
        ))
    }

    /// The ids of this box's TXT records at `fqdn` (their comment is its
    /// [`txt_comment`]; another box's or client's record is never touched).
    pub async fn txt_records(&self, zone: &str, fqdn: &str) -> Result<Vec<String>, String> {
        let records = self
            .call(
                Method::GET,
                &format!("/zones/{zone}/dns_records?type=TXT&name={fqdn}"),
                None,
            )
            .await?;
        Ok(records
            .as_array()
            .map(|all| {
                all.iter()
                    .filter(|r| r["comment"] == self.comment.as_str())
                    .filter_map(|r| r["id"].as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default())
    }

    /// Adds the TXT record `fqdn` = `content`: its id.
    pub async fn add_txt(&self, zone: &str, fqdn: &str, content: &str) -> Result<String, String> {
        let body = json!({
            "type": "TXT",
            "name": fqdn,
            "content": content,
            "ttl": TXT_TTL,
            "comment": self.comment,
        });
        let record = self
            .call(
                Method::POST,
                &format!("/zones/{zone}/dns_records"),
                Some(&body),
            )
            .await?;
        record["id"]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| format!("Cloudflare created a TXT record without an id: {record}"))
    }

    /// Deletes the record `id`.
    pub async fn delete(&self, zone: &str, id: &str) -> Result<(), String> {
        self.call(
            Method::DELETE,
            &format!("/zones/{zone}/dns_records/{id}"),
            None,
        )
        .await
        .map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tls::doubles::cloudflare as double;

    fn token(text: &str) -> CfToken {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t");
        std::fs::write(&path, text).unwrap();
        crate::tls::token::load(&path).unwrap().unwrap()
    }

    #[test]
    fn a_name_belongs_to_one_of_its_parent_zones() {
        assert_eq!(
            zone_candidates("_acme-challenge.dc.example.org"),
            vec![
                "_acme-challenge.dc.example.org",
                "dc.example.org",
                "example.org"
            ]
        );
        assert_eq!(zone_candidates("example.org"), vec!["example.org"]);
        assert!(zone_candidates("org").is_empty());
        assert!(zone_candidates("").is_empty());
    }

    #[tokio::test]
    async fn the_zone_the_records_and_their_removal() {
        let secret = "k".repeat(24);
        let (base, api) = double::start(&secret, &[("example.org", "zone-1")]).await;
        let http = HttpClient::new().unwrap();
        let tok = token(&secret);
        let dns = Dns::new(&http, &base, &tok, "a1");
        assert_eq!(dns.zone_id("dc.example.org").await.unwrap(), "zone-1");
        let fqdn = "_acme-challenge.dc.example.org";
        assert!(dns.txt_records("zone-1", fqdn).await.unwrap().is_empty());
        let first = dns.add_txt("zone-1", fqdn, "value-1").await.unwrap();
        let second = dns.add_txt("zone-1", fqdn, "value-2").await.unwrap();
        assert_ne!(first, second);
        assert_eq!(
            dns.txt_records("zone-1", fqdn).await.unwrap(),
            vec![first.clone(), second.clone()]
        );
        // A record another client made at the same name is not ours.
        api.lock().unwrap().records.insert(
            "foreign".into(),
            (fqdn.into(), "other".into(), "certbot".into()),
        );
        assert_eq!(
            dns.txt_records("zone-1", fqdn).await.unwrap(),
            vec![first.clone(), second.clone()]
        );
        assert!(
            dns.txt_records("zone-1", "other.example.org")
                .await
                .unwrap()
                .is_empty()
        );
        dns.delete("zone-1", &first).await.unwrap();
        assert_eq!(dns.txt_records("zone-1", fqdn).await.unwrap(), vec![second]);
        let error = dns.delete("zone-1", &first).await.unwrap_err();
        assert_eq!(
            error,
            format!(
                "Cloudflare DELETE /zones/zone-1/dns_records/{first}: HTTP 404: Record not found"
            )
        );
        let calls = api.lock().unwrap().calls.clone();
        assert_eq!(calls[0], "GET /zones?name=dc.example.org");
        assert_eq!(calls[1], "GET /zones?name=example.org");
    }

    #[tokio::test]
    async fn each_box_lists_only_its_own_records_at_the_shared_name() {
        let secret = "k".repeat(24);
        let (base, api) = double::start(&secret, &[("example.org", "zone-1")]).await;
        let http = HttpClient::new().unwrap();
        let tok = token(&secret);
        let snv = Dns::new(&http, &base, &tok, "1111aaaa2222bbbb");
        let pp = Dns::new(&http, &base, &tok, "3333cccc4444dddd");
        let fqdn = "_acme-challenge.dc.example.org";
        let snv_record = snv.add_txt("zone-1", fqdn, "snv").await.unwrap();
        let pp_record = pp.add_txt("zone-1", fqdn, "pp").await.unwrap();
        assert_eq!(
            snv.txt_records("zone-1", fqdn).await.unwrap(),
            vec![snv_record]
        );
        assert_eq!(
            pp.txt_records("zone-1", fqdn).await.unwrap(),
            vec![pp_record]
        );
        let comments: Vec<String> = api
            .lock()
            .unwrap()
            .records
            .values()
            .map(|(_, _, c)| c.clone())
            .collect();
        assert_eq!(
            comments,
            vec![
                "dcontroller ACME DNS-01, box 1111aaaa2222bbbb (removed after the check)",
                "dcontroller ACME DNS-01, box 3333cccc4444dddd (removed after the check)",
            ]
        );
        // Cloudflare's free plan takes comments of up to 100 characters.
        assert!(comments.iter().all(|c| c.len() <= 100));
    }

    #[tokio::test]
    async fn api_errors_name_the_call_and_cloudflares_message() {
        let secret = "k".repeat(24);
        let (base, api) = double::start(&secret, &[("example.org", "zone-1")]).await;
        let http = HttpClient::new().unwrap();
        let wrong = token(&"w".repeat(24));
        let error = Dns::new(&http, &base, &wrong, "a1")
            .zone_id("dc.example.org")
            .await
            .unwrap_err();
        assert_eq!(
            error,
            "Cloudflare GET /zones?name=dc.example.org: HTTP 403: Authentication error"
        );
        assert!(!error.contains(&"w".repeat(24)), "never the token");
        let tok = token(&secret);
        let dns = Dns::new(&http, &base, &tok, "a1");
        let error = dns.zone_id("dc.other.org").await.unwrap_err();
        assert!(
            error.starts_with("no Cloudflare zone for dc.other.org"),
            "{error}"
        );
        api.lock().unwrap().fail = Some((500, "Internal error".into()));
        assert_eq!(
            dns.add_txt("zone-1", "x.example.org", "v")
                .await
                .unwrap_err(),
            "Cloudflare POST /zones/zone-1/dns_records: HTTP 500: Internal error"
        );
        // Nothing answers: the call and the transport error.
        let gone = Dns::new(&http, "http://127.0.0.1:1/client/v4", &tok, "a1");
        let error = gone.zone_id("dc.example.org").await.unwrap_err();
        assert!(
            error.starts_with("Cloudflare GET /zones?name=dc.example.org: http://127.0.0.1:1"),
            "{error}"
        );
    }

    #[tokio::test]
    async fn a_success_needs_a_2xx_status_and_success_true() {
        use axum::routing::get;
        let app = axum::Router::new()
            .route(
                "/ok-false",
                get(|| async { axum::Json(json!({"success": false, "errors": [], "result": 1})) }),
            )
            .route(
                "/created",
                get(|| async {
                    (
                        axum::http::StatusCode::CREATED,
                        axum::Json(json!({"success": true, "result": {"id": "r9"}})),
                    )
                }),
            )
            .route(
                "/redirect",
                get(|| async {
                    (
                        axum::http::StatusCode::MULTIPLE_CHOICES,
                        axum::Json(json!({"success": true, "result": 1})),
                    )
                }),
            )
            .route(
                "/plain",
                get(|| async { (axum::http::StatusCode::BAD_GATEWAY, "gateway down") }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let base = format!("http://{addr}");
        let http = HttpClient::new().unwrap();
        let tok = token(&"k".repeat(24));
        let dns = Dns::new(&http, &base, &tok, "a1");
        let error = dns.call(Method::GET, "/ok-false", None).await.unwrap_err();
        assert!(
            error.starts_with("Cloudflare GET /ok-false: HTTP 200: {"),
            "{error}"
        );
        assert!(error.contains("\"success\":false"), "{error}");
        assert_eq!(
            dns.call(Method::GET, "/created", None).await.unwrap(),
            json!({"id": "r9"})
        );
        assert!(dns.call(Method::GET, "/redirect", None).await.is_err());
        assert_eq!(
            dns.call(Method::GET, "/plain", None).await.unwrap_err(),
            "Cloudflare GET /plain: HTTP 502: gateway down"
        );
    }

    #[tokio::test]
    async fn a_created_record_without_an_id_is_an_error() {
        use axum::routing::post;
        let app = axum::Router::new().route(
            "/zones/z/dns_records",
            post(|| async { axum::Json(json!({"success": true, "result": {}})) }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let http = HttpClient::new().unwrap();
        let tok = token(&"k".repeat(24));
        let base = format!("http://{addr}");
        let error = Dns::new(&http, &base, &tok, "a1")
            .add_txt("z", "x.example.org", "v")
            .await
            .unwrap_err();
        assert_eq!(error, "Cloudflare created a TXT record without an id: {}");
    }
}
