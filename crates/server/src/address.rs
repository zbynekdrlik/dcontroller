//! The page's older addresses (#197). A page opened under a name of
//! `[tls] also` is sent on to `[tls] name`, so an old link and the app
//! installed from it end at the one address the page has now. The API and
//! `/healthz` answer under every name: other projects read them.

use std::sync::Arc;

use axum::Router;
use axum::extract::Request;
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, Uri, header};
use axum::middleware::{Next, from_fn};
use axum::response::{IntoResponse, Response};

use crate::tls::Config;

/// The page's name and its older ones.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Names {
    name: String,
    older: Vec<String>,
}

impl Names {
    /// `None` without an older name: nothing is ever sent on.
    pub fn of(tls: Option<&Config>) -> Option<Self> {
        let tls = tls.filter(|t| !t.also.is_empty())?;
        Some(Self {
            name: tls.name.clone(),
            older: tls.also.clone(),
        })
    }

    /// Where a browser that opens a page at `uri` is sent on to; `None` for
    /// everything else. The port it came by stays (the box's own listener
    /// has the same one under each name).
    pub fn onward(&self, method: &Method, uri: &Uri, headers: &HeaderMap) -> Option<String> {
        let path = uri.path();
        let api = path == "/healthz" || path == "/api" || path.starts_with("/api/");
        if api || !matches!(*method, Method::GET | Method::HEAD) || !opens_a_page(headers) {
            return None;
        }
        let host = headers.get(header::HOST)?.to_str().ok()?;
        let (asked, port) = match host.rsplit_once(':') {
            Some((asked, port)) if port.bytes().all(|b| b.is_ascii_digit()) => (asked, Some(port)),
            _ => (host, None),
        };
        if !self.older.iter().any(|o| o.eq_ignore_ascii_case(asked)) {
            return None;
        }
        let port = port.map(|p| format!(":{p}")).unwrap_or_default();
        let rest = uri.path_and_query().map_or("/", |p| p.as_str());
        Some(format!("https://{}{port}{rest}", self.name))
    }
}

/// A navigation, as the browser says it; one too old to say so asks for
/// HTML.
fn opens_a_page(headers: &HeaderMap) -> bool {
    let said = |name: &str| headers.get(name).and_then(|v| v.to_str().ok());
    said("sec-fetch-mode").map_or_else(
        || said("accept").is_some_and(|a| a.contains("text/html")),
        |mode| mode == "navigate",
    )
}

/// `router`, its pages sent on to the one address when `tls` has older
/// names. For now and never for good (307, not stored): a browser keeps a
/// permanent one, and the way back would be shut.
pub fn one_address(router: Router, tls: Option<&Config>) -> Router {
    let Some(names) = Names::of(tls).map(Arc::new) else {
        return router;
    };
    router.layer(from_fn(move |request: Request, next: Next| {
        let names = Arc::clone(&names);
        async move {
            let to = names.onward(request.method(), request.uri(), request.headers());
            match to.and_then(|to| HeaderValue::from_str(&to).ok()) {
                Some(to) => sent_on(to),
                None => next.run(request).await,
            }
        }
    }))
}

fn sent_on(to: HeaderValue) -> Response {
    let headers = [
        (header::LOCATION, to),
        (header::CACHE_CONTROL, HeaderValue::from_static("no-store")),
    ];
    (StatusCode::TEMPORARY_REDIRECT, headers).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tower::ServiceExt as _;

    fn tls(also: &str) -> Config {
        toml::from_str(&format!(
            "listen = [\"127.0.0.1:8443\"]\nname = \"new.example.org\"\nalso = [{also}]\n"
        ))
        .unwrap()
    }

    fn router(also: &str) -> Router {
        let page = Router::new().fallback(|| async { "the page" });
        one_address(page, Some(&tls(also)))
    }

    async fn ask(router: Router, method: &str, host: &str, uri: &str, mode: &str) -> Response {
        let request = Request::builder()
            .method(method)
            .uri(uri)
            .header("host", host)
            .header("sec-fetch-mode", mode)
            .body(axum::body::Body::empty())
            .unwrap();
        router.oneshot(request).await.unwrap()
    }

    #[tokio::test]
    async fn a_page_opened_under_an_older_name_goes_on_to_the_one_address() {
        for (host, uri, to) in [
            ("old.example.org", "/", "https://new.example.org/"),
            ("OLD.example.org", "/x?y=1", "https://new.example.org/x?y=1"),
            ("old.example.org:2053", "/", "https://new.example.org:2053/"),
        ] {
            let got = ask(router("\"old.example.org\""), "GET", host, uri, "navigate").await;
            assert_eq!(got.status(), StatusCode::TEMPORARY_REDIRECT, "{host}{uri}");
            assert_eq!(got.headers()["location"], to);
            assert_eq!(got.headers()["cache-control"], "no-store");
        }
    }

    #[tokio::test]
    async fn everything_else_is_answered_under_every_name() {
        let old = "old.example.org";
        for (method, host, uri, mode) in [
            // The API and the health, opened by hand too.
            ("GET", old, "/api/devices", "navigate"),
            ("GET", old, "/api", "navigate"),
            ("GET", old, "/healthz", "navigate"),
            ("POST", old, "/api/rename", "cors"),
            // A part of a page that is open already, a program.
            ("GET", old, "/style.css", "no-cors"),
            ("POST", old, "/", "navigate"),
            // The page's own name, another one, an address.
            ("GET", "new.example.org", "/", "navigate"),
            ("GET", "older.example.org", "/", "navigate"),
            ("GET", "127.0.0.1:18080", "/", "navigate"),
        ] {
            let got = ask(router("\"old.example.org\""), method, host, uri, mode).await;
            assert_eq!(got.status(), StatusCode::OK, "{method} {host}{uri} {mode}");
        }
        // No older name: nobody is sent on.
        let got = ask(router(""), "GET", old, "/", "navigate").await;
        assert_eq!(got.status(), StatusCode::OK);
    }

    #[test]
    fn a_browser_that_does_not_say_how_it_asks_opens_a_page_by_asking_for_html() {
        let names = Names::of(Some(&tls("\"old.example.org\""))).unwrap();
        let onward = |accept: &'static str| {
            let mut h = HeaderMap::new();
            h.insert("host", HeaderValue::from_static("old.example.org"));
            h.insert("accept", HeaderValue::from_static(accept));
            names.onward(&Method::GET, &Uri::from_static("/"), &h)
        };
        assert!(onward("text/html,application/xhtml+xml").is_some());
        assert_eq!(onward("*/*"), None);
    }
}
