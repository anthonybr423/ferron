//! Page loading, navigation and the other `webContents` features.

use std::{
    cell::Cell,
    path::{Component, Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};

use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use serde_json::{Value, json};
use wry::WebView;

use crate::ipc::{IpcRequest, IpcResponse};

const MIN_ZOOM: f64 = 0.25;
const MAX_ZOOM: f64 = 5.0;
/// Characters of a file name that stay as they are in a URL.
const SEGMENT: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'~');

/// Something a window's page did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WebEvent {
    DidFinishLoad { url: String },
    DomReady,
    WillNavigate { url: String },
    NewWindow { url: String },
}

impl WebEvent {
    pub(crate) fn name(&self) -> &'static str {
        match self {
            Self::DidFinishLoad { .. } => "did-finish-load",
            Self::DomReady => "dom-ready",
            Self::WillNavigate { .. } => "will-navigate",
            Self::NewWindow { .. } => "new-window",
        }
    }

    pub(crate) fn payload(&self, id: u32) -> Value {
        let id = id.to_string();
        match self {
            Self::DomReady => json!({ "id": id }),
            Self::DidFinishLoad { url } | Self::WillNavigate { url } | Self::NewWindow { url } => {
                json!({ "id": id, "url": url })
            }
        }
    }
}

type Listener = Arc<dyn Fn(u32, &WebEvent) + Send + Sync>;
type Guard = Arc<dyn Fn(u32, &str) -> bool + Send + Sync>;

static LISTENERS: Mutex<Vec<Listener>> = Mutex::new(Vec::new());
static NAVIGATE_GUARDS: Mutex<Vec<Guard>> = Mutex::new(Vec::new());
static NEW_WINDOW_GUARDS: Mutex<Vec<Guard>> = Mutex::new(Vec::new());
/// App folder and start URL of the running app.
static BASE: Mutex<Option<(PathBuf, String)>> = Mutex::new(None);

/// Runs on every page load, DOM ready, navigation and new window request.
pub fn on_web_event(callback: impl Fn(u32, &WebEvent) + Send + Sync + 'static) {
    if let Ok(mut listeners) = LISTENERS.lock() {
        listeners.push(Arc::new(callback));
    }
}

/// Runs before a window navigates inside the app; return `false` to cancel.
/// Navigation outside the app is always blocked and never reaches this.
pub fn on_will_navigate(callback: impl Fn(u32, &str) -> bool + Send + Sync + 'static) {
    if let Ok(mut guards) = NAVIGATE_GUARDS.lock() {
        guards.push(Arc::new(callback));
    }
}

/// Runs when a page calls the browser's `window.open` for an app page;
/// return `false` to refuse the window.
pub fn on_new_window(callback: impl Fn(u32, &str) -> bool + Send + Sync + 'static) {
    if let Ok(mut guards) = NEW_WINDOW_GUARDS.lock() {
        guards.push(Arc::new(callback));
    }
}

pub(crate) fn notify(id: u32, event: &WebEvent) {
    // Copied so that a callback can register another one.
    let listeners = LISTENERS.lock().map(|l| l.clone()).unwrap_or_default();
    for listener in listeners {
        listener(id, event);
    }
}

fn all_allow(guards: &Mutex<Vec<Guard>>, id: u32, url: &str) -> bool {
    let guards = guards.lock().map(|g| g.clone()).unwrap_or_default();
    // `fold`, not `all`: every callback runs, even after one has already refused.
    #[allow(clippy::unnecessary_fold)]
    guards
        .iter()
        .fold(true, |allowed, guard| guard(id, url) && allowed)
}

pub(crate) fn navigation_allowed(id: u32, url: &str) -> bool {
    all_allow(&NAVIGATE_GUARDS, id, url)
}

pub(crate) fn new_window_allowed(id: u32, url: &str) -> bool {
    all_allow(&NEW_WINDOW_GUARDS, id, url)
}

fn is_internal_url(url: &str) -> bool {
    url.starts_with("ferron://app/")
        || url == "ferron://app"
        || url.starts_with("http://ferron.localhost/")
        || url == "http://ferron.localhost"
}

/// Scheme, host and port of a URL. `None` for anything with user information.
fn origin_of(url: &str) -> Option<(String, String, u16)> {
    let (scheme, rest) = url.split_once("://")?;
    let scheme = scheme.to_ascii_lowercase();
    let authority = rest.split(['/', '?', '#', '\\']).next()?;
    if authority.contains('@') {
        return None;
    }
    let default_port = match scheme.as_str() {
        "http" => 80,
        "https" => 443,
        _ => return None,
    };
    let (host, port) = match authority.rsplit_once(':') {
        // A `]` after the colon means it belongs to an IPv6 address.
        Some((host, port)) if !port.contains(']') => (host, port.parse().ok()?),
        _ => (authority, default_port),
    };
    (!host.is_empty()).then(|| (scheme, host.to_ascii_lowercase(), port))
}

/// Whether a window may show `url`: the app protocol, or the app's own server.
pub(crate) fn is_app_url(url: &str, server: Option<&str>) -> bool {
    is_internal_url(url)
        || server
            .and_then(origin_of)
            .is_some_and(|server| origin_of(url) == Some(server))
}

pub(crate) fn set_base(root: PathBuf, start_url: String) {
    if let Ok(mut base) = BASE.lock() {
        *base = Some((root, start_url));
    }
}

/// [`is_app_url`] against the running app's start URL (the server, when enabled).
pub(crate) fn is_running_app_url(url: &str) -> bool {
    let base = BASE.lock().ok().and_then(|base| base.clone());
    is_app_url(url, base.as_ref().map(|(_, start_url)| start_url.as_str()))
}

/// The URL of a page of the running app.
pub(crate) fn app_page_url(page: &str) -> Result<String, String> {
    let base = BASE.lock().ok().and_then(|base| base.clone());
    let (root, start_url) = base.ok_or("the app is not running")?;
    page_url(&root, &start_url, page)
}

/// Turns `dir/page.html?query#hash` into a URL, for an `.html` file that exists
/// inside the app folder.
pub(crate) fn page_url(root: &Path, start_url: &str, page: &str) -> Result<String, String> {
    let invalid = || "the page must be a relative .html path inside the app folder".to_string();
    let (path, suffix) = page.split_at(page.find(['?', '#']).unwrap_or(page.len()));
    if path.contains(['\\', ':', '\0']) || suffix.chars().any(|c| c.is_control() || c == ' ') {
        return Err(invalid());
    }
    let relative = Path::new(path);
    let mut segments = Vec::new();
    for part in relative.components() {
        match part {
            Component::Normal(part) => {
                let part = part.to_str().ok_or_else(invalid)?;
                segments.push(utf8_percent_encode(part, SEGMENT).to_string());
            }
            Component::CurDir => {}
            _ => return Err(invalid()),
        }
    }
    let html = relative
        .extension()
        .and_then(|value| value.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("html") || ext.eq_ignore_ascii_case("htm"));
    if !html {
        return Err(invalid());
    }
    // An empty root means the current directory.
    let root = if root.as_os_str().is_empty() {
        Path::new(".")
    } else {
        root
    };
    let missing = |_| format!("page not found: {path}");
    let base = root.canonicalize().map_err(missing)?;
    let file = root.join(relative).canonicalize().map_err(missing)?;
    // Catches links that lead outside.
    if !file.starts_with(&base) {
        return Err(invalid());
    }
    Ok(format!(
        "{}/{}{suffix}",
        start_url.trim_end_matches('/'),
        segments.join("/")
    ))
}

/// Tells which `Finished` notification ends the load in progress.
#[derive(Default)]
pub(crate) struct LoadTracker {
    loading: AtomicBool,
    cancelled: AtomicUsize,
}

impl LoadTracker {
    pub(crate) fn start(&self) {
        self.loading.store(true, Ordering::Relaxed);
    }

    /// A navigation was refused and will report `Finished` on its own.
    pub(crate) fn cancel(&self) {
        self.cancelled.fetch_add(1, Ordering::Relaxed);
    }

    /// Whether a page that had started has now finished.
    pub(crate) fn finish(&self) -> bool {
        let ordering = Ordering::Relaxed;
        let cancelled = self
            .cancelled
            .try_update(ordering, ordering, |count| count.checked_sub(1));
        cancelled.is_err() && self.loading.swap(false, ordering)
    }
}

type Reply<T> = Box<dyn FnOnce(T) + Send>;

/// Requests from the Rust API, run on the UI thread.
pub(crate) enum WebCommand {
    Load(String),
    GoBack,
    GoForward,
    Reload,
    SetZoom(f64),
    Print,
    OpenDevTools,
    CloseDevTools,
    ExecuteJavaScript {
        code: String,
        reply: Reply<Result<String, String>>,
    },
    InsertCss(String),
    FindInPage {
        text: String,
        forward: bool,
        reply: Reply<Result<bool, String>>,
    },
    PrintToPdf {
        path: PathBuf,
        reply: Reply<Result<(), String>>,
    },
    CapturePage {
        reply: Reply<Result<Vec<u8>, String>>,
    },
    Session(crate::session::SessionCommand),
}

pub(crate) fn valid_zoom(factor: f64) -> bool {
    (MIN_ZOOM..=MAX_ZOOM).contains(&factor)
}

fn set_zoom(webview: &WebView, zoom: &Cell<f64>, factor: f64) -> Result<(), String> {
    webview.zoom(factor).map_err(|error| error.to_string())?;
    zoom.set(factor);
    Ok(())
}

/// A constructed stylesheet does not need `'unsafe-inline'` in the CSP.
fn css_script(css: &str) -> String {
    format!(
        "(() => {{ const sheet = new CSSStyleSheet(); sheet.replaceSync({}); \
         document.adoptedStyleSheets = [...document.adoptedStyleSheets, sheet]; }})();",
        json!(css)
    )
}

fn find_script(text: &str, forward: bool) -> String {
    format!("window.find({}, false, {}, true)", json!(text), !forward)
}

fn evaluate(webview: &WebView, code: &str, reply: Reply<Result<String, String>>) {
    // Shared so that a call that fails to start can still answer.
    let reply = Arc::new(Mutex::new(Some(reply)));
    let take = |reply: &Mutex<Option<Reply<Result<String, String>>>>| {
        reply.lock().ok().and_then(|mut reply| reply.take())
    };
    let done = reply.clone();
    let result = webview.evaluate_script_with_callback(code, move |value| {
        if let Some(reply) = take(&done) {
            reply(Ok(value));
        }
    });
    if let Err(error) = result
        && let Some(reply) = take(&reply)
    {
        reply(Err(error.to_string()));
    }
}

/// `devtools` is the window's own option.
pub(crate) fn run(webview: &WebView, zoom: &Cell<f64>, devtools: bool, command: WebCommand) {
    let report = |result: wry::Result<()>| {
        if let Err(error) = result {
            eprintln!("Web contents command failed: {error}");
        }
    };
    match command {
        WebCommand::Load(url) => report(webview.load_url(&url)),
        WebCommand::GoBack => report(webview.go_back()),
        WebCommand::GoForward => report(webview.go_forward()),
        WebCommand::Reload => report(webview.reload()),
        WebCommand::SetZoom(factor) => {
            if let Err(error) = set_zoom(webview, zoom, factor) {
                eprintln!("Could not set the zoom: {error}");
            }
        }
        WebCommand::Print => report(webview.print()),
        WebCommand::OpenDevTools => {
            // wry only has the inspector in debug builds.
            #[cfg(debug_assertions)]
            if devtools {
                webview.open_devtools();
            }
        }
        WebCommand::CloseDevTools =>
        {
            #[cfg(debug_assertions)]
            if devtools {
                webview.close_devtools();
            }
        }
        WebCommand::ExecuteJavaScript { code, reply } => evaluate(webview, &code, reply),
        WebCommand::InsertCss(css) => report(webview.evaluate_script(&css_script(&css))),
        WebCommand::FindInPage {
            text,
            forward,
            reply,
        } => evaluate(
            webview,
            &find_script(&text, forward),
            Box::new(move |result| reply(result.map(|found| found == "true"))),
        ),
        WebCommand::PrintToPdf { path, reply } => print_to_pdf(webview, &path, reply),
        WebCommand::CapturePage { reply } => capture_page(webview, reply),
        WebCommand::Session(command) => crate::session::run(webview, command),
    }
    #[cfg(not(debug_assertions))]
    let _ = devtools;
}

#[cfg(windows)]
fn print_to_pdf(webview: &WebView, path: &Path, reply: Reply<Result<(), String>>) {
    use std::{cell::RefCell, rc::Rc};
    use webview2_com::{
        Microsoft::Web::WebView2::Win32::ICoreWebView2_7, PrintToPdfCompletedHandler,
    };
    use windows_core::{HSTRING, Interface};
    use wry::WebViewExtWindows;

    // Shared so that a call that fails to start can still answer.
    let reply = Rc::new(RefCell::new(Some(reply)));
    let done = reply.clone();
    let handler = PrintToPdfCompletedHandler::create(Box::new(move |result, ok| {
        if let Some(reply) = done.borrow_mut().take() {
            reply(match result {
                Ok(()) if ok => Ok(()),
                Ok(()) => Err("the PDF could not be written".into()),
                Err(error) => Err(error.to_string()),
            });
        }
        Ok(())
    }));
    let started = webview
        .webview()
        .cast::<ICoreWebView2_7>()
        .and_then(|view| {
            // SAFETY: the strings and the handler outlive the call.
            unsafe { view.PrintToPdf(&HSTRING::from(path), None, &handler) }
        });
    if let Err(error) = started
        && let Some(reply) = reply.borrow_mut().take()
    {
        reply(Err(error.to_string()));
    }
}

#[cfg(windows)]
fn capture_page(webview: &WebView, reply: Reply<Result<Vec<u8>, String>>) {
    use ::windows::Win32::{
        System::Com::{IStream, STREAM_SEEK_SET},
        UI::Shell::SHCreateMemStream,
    };
    use std::{cell::RefCell, rc::Rc};
    use webview2_com::{
        CapturePreviewCompletedHandler,
        Microsoft::Web::WebView2::Win32::COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG,
    };
    use wry::WebViewExtWindows;

    fn read(stream: &IStream) -> windows_core::Result<Vec<u8>> {
        let mut data = Vec::new();
        let mut chunk = [0u8; 64 * 1024];
        // SAFETY: the buffer and its length match, and `read` is a valid output.
        unsafe {
            stream.Seek(0, STREAM_SEEK_SET, None)?;
            loop {
                let mut read = 0u32;
                stream
                    .Read(
                        chunk.as_mut_ptr().cast(),
                        chunk.len() as u32,
                        Some(&mut read),
                    )
                    .ok()?;
                if read == 0 {
                    return Ok(data);
                }
                data.extend_from_slice(&chunk[..read as usize]);
            }
        }
    }

    // SAFETY: creates an empty stream owned by the returned value.
    let Some(stream) = (unsafe { SHCreateMemStream(None) }) else {
        reply(Err("could not create the image buffer".into()));
        return;
    };
    let reply = Rc::new(RefCell::new(Some(reply)));
    let done = reply.clone();
    let image = stream.clone();
    let handler = CapturePreviewCompletedHandler::create(Box::new(move |result| {
        if let Some(reply) = done.borrow_mut().take() {
            reply(
                result
                    .and_then(|()| read(&image))
                    .map_err(|error| error.to_string()),
            );
        }
        Ok(())
    }));
    // SAFETY: the stream and the handler are reference counted COM objects.
    let started = unsafe {
        webview.webview().CapturePreview(
            COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG,
            &stream,
            &handler,
        )
    };
    if let Err(error) = started
        && let Some(reply) = reply.borrow_mut().take()
    {
        reply(Err(error.to_string()));
    }
}

#[cfg(not(windows))]
fn print_to_pdf(_: &WebView, _: &Path, reply: Reply<Result<(), String>>) {
    reply(Err("printing to PDF is only supported on Windows".into()));
}

#[cfg(not(windows))]
fn capture_page(_: &WebView, reply: Reply<Result<Vec<u8>, String>>) {
    reply(Err("page capture is only supported on Windows".into()));
}

/// The renderer methods; they act on the calling window only.
/// `None` for any other method.
pub(crate) fn request(
    webview: &WebView,
    zoom: &Cell<f64>,
    request: &IpcRequest,
) -> Option<IpcResponse> {
    let id = request.id.clone();
    let params = &request.params;
    let done = |result: Result<Value, String>| {
        Some(match result {
            Ok(value) => IpcResponse::success(id.clone(), value),
            Err(message) => IpcResponse::failure(id.clone(), "native_error", message),
        })
    };
    let invalid =
        |message: String| Some(IpcResponse::failure(id.clone(), "invalid_params", message));
    let unit = |result: wry::Result<()>| {
        result
            .map(|()| Value::Null)
            .map_err(|error| error.to_string())
    };
    let flag = |result: wry::Result<bool>| {
        result
            .map(|value| json!(value))
            .map_err(|error| error.to_string())
    };
    match request.method.as_str() {
        "window.loadURL" => match params["page"]
            .as_str()
            .ok_or_else(|| "`page` must be a string".to_string())
            .and_then(app_page_url)
        {
            Ok(url) => done(unit(webview.load_url(&url))),
            Err(message) => invalid(message),
        },
        "window.reload" => done(unit(webview.reload())),
        "window.goBack" => done(unit(webview.go_back())),
        "window.goForward" => done(unit(webview.go_forward())),
        "window.canGoBack" => done(flag(webview.can_go_back())),
        "window.canGoForward" => done(flag(webview.can_go_forward())),
        "window.setZoomFactor" => match params["factor"].as_f64().filter(|f| valid_zoom(*f)) {
            Some(factor) => done(set_zoom(webview, zoom, factor).map(|()| Value::Null)),
            None => invalid(format!(
                "`factor` must be a number from {MIN_ZOOM} to {MAX_ZOOM}"
            )),
        },
        "window.getZoomFactor" => done(Ok(json!(zoom.get()))),
        "window.print" => done(unit(webview.print())),
        _ => None,
    }
}

/// Tells the runtime that the DOM is ready. A page forging it only repeats the event.
pub(crate) const DOM_READY_METHOD: &str = "ferron:dom-ready";

pub(crate) fn dom_ready_script() -> String {
    format!(
        "window.addEventListener('DOMContentLoaded', () => window.ipc.postMessage(\
         JSON.stringify({{ id: '0', method: '{DOM_READY_METHOD}' }})), {{ once: true }});"
    )
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::config::SecurityConfig;

    #[test]
    fn server_origin_is_compared_by_scheme_host_and_port() {
        let server = Some("http://127.0.0.1:3000");
        for url in [
            "http://127.0.0.1:3000",
            "http://127.0.0.1:3000/a?b#c",
            "HTTP://127.0.0.1:3000/",
        ] {
            assert!(is_app_url(url, server), "{url}");
        }
        for url in [
            "http://127.0.0.1:3000@evil.example/",
            "http://user@127.0.0.1:3000/",
            "http://127.0.0.1:30000/",
            "http://127.0.0.1:3000.evil.example/",
            "http://127.0.0.1/",
            "https://127.0.0.1:3000/",
            "http://127.0.0.10:3000/",
            "http://evil.example/http://127.0.0.1:3000",
            "about:blank",
            "javascript:alert(1)",
        ] {
            assert!(!is_app_url(url, server), "{url}");
        }
        assert!(!is_app_url("http://127.0.0.1:3000/", None));
        assert!(is_app_url("http://[::1]:5/x", Some("http://[::1]:5")));
        assert!(!is_app_url("http://[::1]:6/x", Some("http://[::1]:5")));
    }

    #[test]
    fn pages_stay_inside_the_app_folder() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("app");
        fs::create_dir_all(root.join("sub")).unwrap();
        fs::write(root.join("sub/a b.html"), "x").unwrap();
        fs::write(root.join("notes.txt"), "x").unwrap();
        fs::write(dir.path().join("out.html"), "x").unwrap();
        let url = |page: &str| page_url(&root, "ferron://app/", page);
        assert_eq!(
            url("./sub/a b.html?x=1#top").unwrap(),
            "ferron://app/sub/a%20b.html?x=1#top"
        );
        let outside = dir.path().join("out.html");
        for bad in [
            "",
            "../out.html",
            "sub/../../out.html",
            "..\\out.html",
            "%2e%2e/out.html",
            "/sub/a b.html",
            outside.to_str().unwrap(),
            "http://evil.example/a.html",
            "notes.txt",
            "missing.html",
            "sub/a b.html?q=a b",
        ] {
            assert!(url(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_cancelled_navigation_does_not_finish_the_current_load() {
        let loads = LoadTracker::default();
        loads.start();
        loads.cancel();
        assert!(!loads.finish());
        assert!(loads.finish());
        assert!(!loads.finish());
        loads.cancel();
        assert!(!loads.finish());
        loads.start();
        assert!(loads.finish());
    }

    #[test]
    fn web_events_and_guards() {
        // Scoped to one id: the callback lists are process-wide.
        on_will_navigate(|id, url| id != 910 || !url.ends_with("no"));
        on_new_window(|id, _| id != 910);
        assert!(!navigation_allowed(910, "ferron://app/no"));
        assert!(navigation_allowed(910, "ferron://app/yes"));
        assert!(!new_window_allowed(910, "ferron://app/"));
        assert!(new_window_allowed(911, "ferron://app/"));
        let event = WebEvent::WillNavigate { url: "u".into() };
        assert_eq!(event.name(), "will-navigate");
        assert_eq!(event.payload(2), json!({"id": "2", "url": "u"}));
        assert_eq!(WebEvent::DomReady.payload(1), json!({"id": "1"}));
    }

    #[test]
    fn web_methods_are_opt_in_and_dangerous_ones_do_not_exist() {
        let security = SecurityConfig::default();
        for method in [
            "window.loadURL",
            "window.reload",
            "window.goBack",
            "window.goForward",
            "window.canGoBack",
            "window.canGoForward",
            "window.setZoomFactor",
            "window.getZoomFactor",
            "window.print",
        ] {
            assert!(!security.is_allowed(method), "{method}");
        }
    }

    #[test]
    fn scripts_quote_their_input() {
        assert!(css_script("a{content:\"x\"}").contains(r#"replaceSync("a{content:\"x\"}")"#));
        assert_eq!(
            find_script("a\")", false),
            r#"window.find("a\")", false, true, true)"#
        );
        assert!(valid_zoom(1.0) && !valid_zoom(0.0) && !valid_zoom(f64::NAN));
    }
}
