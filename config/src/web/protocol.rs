//! Custom protocols, like Electron's `protocol.handle`. Registered from Rust only.
//!
//! The default CSP does not list any custom scheme: a page can only load from
//! one after the app adds it to `[security] csp`.

use std::{
    borrow::Cow,
    sync::{Arc, Mutex, atomic::AtomicUsize},
    thread,
};

use wry::{WebViewBuilder, http};

use crate::ipc::{spawn_or, take_slot};

/// Requests handled at the same time; more get `503`.
const MAX_REQUESTS: usize = 64;
static RUNNING: AtomicUsize = AtomicUsize::new(0);

/// A request made to a custom protocol.
#[derive(Clone, Debug)]
pub struct Request {
    pub method: String,
    pub url: String,
    /// Names are lowercase. Sent by the page, so do not trust them.
    pub headers: Vec<(String, String)>,
    /// Always empty on Linux, where only `GET` and `HEAD` are accepted.
    pub body: Vec<u8>,
}

/// The answer of a custom protocol handler.
#[derive(Clone, Debug)]
pub struct Response {
    pub status: u16,
    pub content_type: String,
    pub body: Vec<u8>,
}

impl Response {
    pub fn new(content_type: impl Into<String>, body: impl Into<Vec<u8>>) -> Self {
        Self {
            status: 200,
            content_type: content_type.into(),
            body: body.into(),
        }
    }
}

type Handler = Arc<dyn Fn(Request) -> Response + Send + Sync>;

static SCHEMES: Mutex<Vec<(String, Handler)>> = Mutex::new(Vec::new());

/// Serves `scheme://` (`http://<scheme>.localhost/` on Windows) with `handler`,
/// which runs on its own thread. Register before `app::when_ready`.
pub fn handle(
    scheme: &str,
    handler: impl Fn(Request) -> Response + Send + Sync + 'static,
) -> Result<(), String> {
    if !valid_scheme(scheme) {
        return Err(format!("`{scheme}` cannot be used as a custom protocol"));
    }
    let mut schemes = SCHEMES
        .lock()
        .map_err(|_| "protocol registry unavailable")?;
    schemes.retain(|(name, _)| name != scheme);
    schemes.push((scheme.into(), Arc::new(handler)));
    Ok(())
}

fn valid_scheme(scheme: &str) -> bool {
    const RESERVED: [&str; 10] = [
        "ferron",
        "http",
        "https",
        "file",
        "data",
        "blob",
        "about",
        "javascript",
        "ws",
        "wss",
    ];
    scheme.len() <= 32
        && scheme.starts_with(|c: char| c.is_ascii_lowercase())
        && scheme
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && !RESERVED.contains(&scheme)
}

/// Only the app's own pages may read the answer.
fn http_response(response: Response, origin: &str) -> http::Response<Cow<'static, [u8]>> {
    let build = |status: u16, content_type: &str, body: Vec<u8>| {
        http::Response::builder()
            .status(status)
            .header("Content-Type", content_type)
            .header("Access-Control-Allow-Origin", origin)
            .header("X-Content-Type-Options", "nosniff")
            .header("Content-Security-Policy", "default-src 'none'")
            .body(Cow::Owned(body))
    };
    build(response.status, &response.content_type, response.body).unwrap_or_else(|_| {
        build(500, "text/plain", b"Invalid response".to_vec()).expect("a valid protocol response")
    })
}

fn error(status: u16, message: &str) -> Response {
    Response {
        status,
        ..Response::new("text/plain", message)
    }
}

/// Why a request does not reach the handler.
fn refusal(method: &str, url: &str) -> Option<Response> {
    // On Windows wry also captures real hosts such as `http://<scheme>.example.com`.
    let authority = url
        .split_once("://")
        .and_then(|(_, rest)| rest.split(['/', '?', '#']).next());
    if authority != Some("localhost") {
        return Some(error(403, "Only the localhost host is served"));
    }
    // Without wry's `linux-body` the body would silently be empty.
    if cfg!(target_os = "linux") && !matches!(method, "GET" | "HEAD") {
        return Some(error(501, "Request bodies are not supported on Linux"));
    }
    None
}

/// `origin` is the app's start URL; `registered` tells which schemes the shared
/// context already has.
pub(crate) fn register<'a>(
    mut builder: WebViewBuilder<'a>,
    origin: &str,
    registered: &[String],
) -> WebViewBuilder<'a> {
    let origin = origin.trim_end_matches('/').to_string();
    let schemes = SCHEMES.lock().map(|s| s.clone()).unwrap_or_default();
    for (scheme, handler) in schemes {
        if registered.contains(&scheme) {
            continue;
        }
        let origin = origin.clone();
        builder =
            builder.with_asynchronous_custom_protocol(scheme, move |_, request, responder| {
                let url = request.uri().to_string();
                if let Some(refused) = refusal(request.method().as_str(), &url) {
                    responder.respond(http_response(refused, &origin));
                    return;
                }
                let Some(slot) = take_slot(&RUNNING, MAX_REQUESTS) else {
                    responder.respond(http_response(error(503, "Too many requests"), &origin));
                    return;
                };
                let headers = request
                    .headers()
                    .iter()
                    .map(|(name, value)| {
                        let value = String::from_utf8_lossy(value.as_bytes()).into_owned();
                        (name.as_str().to_string(), value)
                    })
                    .collect();
                let request = Request {
                    method: request.method().to_string(),
                    url,
                    headers,
                    body: request.into_body(),
                };
                let (handler, origin) = (handler.clone(), origin.clone());
                let failed_origin = origin.clone();
                spawn_or(
                    thread::Builder::new().name("ferron-protocol".into()),
                    (slot, responder),
                    move |(slot, responder)| {
                        let response =
                            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                                handler(request)
                            }))
                            .unwrap_or_else(|_| error(500, "Handler failed"));
                        drop(slot);
                        responder.respond(http_response(response, &origin));
                    },
                    move |(_, responder)| {
                        responder.respond(http_response(
                            error(503, "Too many requests"),
                            &failed_origin,
                        ));
                    },
                );
            });
    }
    builder
}

/// The registered schemes.
pub(crate) fn schemes() -> Vec<String> {
    SCHEMES
        .lock()
        .map(|schemes| schemes.iter().map(|(name, _)| name.clone()).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reserved_and_malformed_schemes_are_refused() {
        for bad in ["ferron", "https", "file", "", "A", "1x", "a b", "a:", "a.b"] {
            assert!(
                handle(bad, |_| Response::new("text/plain", "")).is_err(),
                "{bad}"
            );
        }
        assert!(handle("test-media", |_| Response::new("text/plain", "x")).is_ok());
        assert!(schemes().contains(&"test-media".to_string()));
    }

    #[test]
    fn only_localhost_reaches_the_handler() {
        assert!(refusal("GET", "media://localhost/a?b").is_none());
        for url in [
            "media://example.com/a",
            "media://localhost.example.com/",
            "media://localhost@evil.com/",
            "media://localhost:81/",
            "media:",
        ] {
            assert_eq!(refusal("GET", url).unwrap().status, 403, "{url}");
        }
        let post = refusal("POST", "media://localhost/");
        assert_eq!(post.is_some(), cfg!(target_os = "linux"));
    }

    #[test]
    fn responses_are_scoped_to_the_app_origin() {
        let response = http_response(Response::new("text/plain", "x"), "ferron://app");
        assert_eq!(
            response.headers()["Access-Control-Allow-Origin"],
            "ferron://app"
        );
        let broken = Response {
            status: 1,
            ..Response::new("bad\nheader", "x")
        };
        assert_eq!(http_response(broken, "ferron://app").status(), 500);
    }
}
