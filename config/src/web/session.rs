//! Electron-style `session`: partitions, proxy, cookies, browsing data,
//! downloads and permissions. All of it is controlled from Rust only.

use std::{
    cell::RefCell,
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use wry::{
    PermissionResponse, ProxyConfig, ProxyEndpoint, WebContext, WebView, WebViewBuilder, cookie,
};

pub use wry::PermissionKind;

use crate::config::{SessionConfig, WebPreferences};

/// A cookie of a window's session.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Cookie {
    pub name: String,
    pub value: String,
    pub domain: String,
    /// Empty means `/`.
    pub path: String,
    pub secure: bool,
    pub http_only: bool,
    /// Unix time in seconds; `None` lasts for the session.
    pub expires: Option<i64>,
}

impl Cookie {
    fn from_native(cookie: &cookie::Cookie<'_>) -> Self {
        Self {
            name: cookie.name().into(),
            value: cookie.value().into(),
            domain: cookie.domain().unwrap_or_default().into(),
            path: cookie.path().unwrap_or_default().into(),
            secure: cookie.secure().unwrap_or(false),
            http_only: cookie.http_only().unwrap_or(false),
            expires: cookie.expires_datetime().map(|time| time.unix_timestamp()),
        }
    }

    fn to_native(&self) -> Result<cookie::Cookie<'static>, String> {
        if self.name.is_empty() || self.domain.is_empty() {
            return Err("a cookie needs a `name` and a `domain`".into());
        }
        let path = if self.path.is_empty() {
            "/"
        } else {
            &self.path
        };
        let mut builder = cookie::Cookie::build((self.name.clone(), self.value.clone()))
            .domain(self.domain.clone())
            .path(path.to_string())
            .secure(self.secure)
            .http_only(self.http_only);
        if let Some(expires) = self.expires {
            let time = cookie::time::OffsetDateTime::from_unix_timestamp(expires)
                .map_err(|_| "`expires` is out of range".to_string())?;
            builder = builder.expires(time);
        }
        Ok(builder.build())
    }
}

type Reply<T> = Box<dyn FnOnce(Result<T, String>) + Send>;

/// Requests from the Rust API, run on the UI thread.
pub(crate) enum SessionCommand {
    Cookies {
        url: Option<String>,
        reply: Reply<Vec<Cookie>>,
    },
    SetCookie {
        cookie: Cookie,
        reply: Reply<()>,
    },
    DeleteCookie {
        cookie: Cookie,
        reply: Reply<()>,
    },
    ClearBrowsingData {
        reply: Reply<()>,
    },
}

pub(crate) fn run(webview: &WebView, command: SessionCommand) {
    let text = |error: wry::Error| error.to_string();
    match command {
        SessionCommand::Cookies { url, reply } => {
            let cookies = match url {
                Some(url) => webview.cookies_for_url(&url),
                None => webview.cookies(),
            };
            reply(
                cookies
                    .map(|list| list.iter().map(Cookie::from_native).collect())
                    .map_err(text),
            );
        }
        SessionCommand::SetCookie { cookie, reply } => reply(
            cookie
                .to_native()
                .and_then(|cookie| webview.set_cookie(&cookie).map_err(text)),
        ),
        SessionCommand::DeleteCookie { cookie, reply } => reply(
            cookie
                .to_native()
                .and_then(|cookie| webview.delete_cookie(&cookie).map_err(text)),
        ),
        SessionCommand::ClearBrowsingData { reply } => {
            reply(webview.clear_all_browsing_data().map_err(text))
        }
    }
}

type DownloadGuard = Arc<dyn Fn(u32, &str, &mut PathBuf) -> bool + Send + Sync>;
type DownloadDone = Arc<dyn Fn(u32, &str, Option<&Path>, bool) + Send + Sync>;
type PermissionGuard = Arc<dyn Fn(u32, PermissionKind) -> bool + Send + Sync>;

static DOWNLOAD_GUARDS: Mutex<Vec<DownloadGuard>> = Mutex::new(Vec::new());
static DOWNLOAD_DONE: Mutex<Vec<DownloadDone>> = Mutex::new(Vec::new());
static PERMISSION_GUARDS: Mutex<Vec<PermissionGuard>> = Mutex::new(Vec::new());

/// Approves downloads: the arguments are window id, URL and destination (which
/// may be changed; keep it absolute). Without a callback every download is
/// refused; with several, all must return `true`.
pub fn on_will_download(
    callback: impl Fn(u32, &str, &mut PathBuf) -> bool + Send + Sync + 'static,
) {
    if let Ok(mut guards) = DOWNLOAD_GUARDS.lock() {
        guards.push(Arc::new(callback));
    }
}

/// Runs when an approved download ends: window id, URL, path (not reported on
/// macOS) and whether it succeeded.
pub fn on_download_done(callback: impl Fn(u32, &str, Option<&Path>, bool) + Send + Sync + 'static) {
    if let Ok(mut listeners) = DOWNLOAD_DONE.lock() {
        listeners.push(Arc::new(callback));
    }
}

/// Decides camera, microphone, geolocation and other permission requests.
/// Without a callback they are refused; with several, all must return `true`.
pub fn on_permission_request(
    callback: impl Fn(u32, PermissionKind) -> bool + Send + Sync + 'static,
) {
    if let Ok(mut guards) = PERMISSION_GUARDS.lock() {
        guards.push(Arc::new(callback));
    }
}

fn download_allowed(id: u32, url: &str, path: &mut PathBuf) -> bool {
    let guards = DOWNLOAD_GUARDS
        .lock()
        .map(|g| g.clone())
        .unwrap_or_default();
    !guards.is_empty() && guards.iter().all(|guard| guard(id, url, path)) && path.is_absolute()
}

fn permission(id: u32, kind: PermissionKind) -> PermissionResponse {
    // Not sensitive, and without a prompt of their own.
    if matches!(kind, PermissionKind::Autoplay | PermissionKind::PointerLock) {
        return PermissionResponse::Default;
    }
    let guards = PERMISSION_GUARDS
        .lock()
        .map(|g| g.clone())
        .unwrap_or_default();
    if !guards.is_empty() && guards.iter().all(|guard| guard(id, kind)) {
        PermissionResponse::Allow
    } else {
        PermissionResponse::Deny
    }
}

/// Parses `http://host:port` or `socks5://host:port`.
fn parse_proxy(value: &str) -> Result<ProxyConfig, String> {
    let invalid = || "`proxy` must be http://host:port or socks5://host:port".to_string();
    let (scheme, address) = value.split_once("://").ok_or_else(invalid)?;
    let (host, port) = address
        .trim_end_matches('/')
        .rsplit_once(':')
        .ok_or_else(invalid)?;
    // The value becomes part of the browser's command line on Windows.
    let plain = !host.is_empty()
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '[' | ']' | ':'))
        && !host.starts_with('-')
        && port.parse::<u16>().is_ok_and(|port| port > 0);
    if !plain {
        return Err(invalid());
    }
    let endpoint = ProxyEndpoint {
        host: host.into(),
        port: port.into(),
    };
    match scheme {
        "http" => Ok(ProxyConfig::Http(endpoint)),
        "socks5" => Ok(ProxyConfig::Socks5(endpoint)),
        _ => Err(invalid()),
    }
}

fn valid_partition(name: &str) -> bool {
    (1..=64).contains(&name.len())
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        && !name.starts_with('.')
        && !name.ends_with('.')
}

thread_local! {
    /// One context per data directory, kept while the app runs (UI thread only).
    static CONTEXTS: RefCell<HashMap<PathBuf, Context>> = RefCell::new(HashMap::new());
}

/// The web context of a partition.
pub(crate) struct Context {
    directory: PathBuf,
    pub(crate) web: WebContext,
    /// Set when a second window joins on WebKitGTK: the download handler of the
    /// context can no longer tell which window asked.
    ambiguous: Arc<AtomicBool>,
}

/// Session settings shared by every window.
#[derive(Clone, Default)]
pub(crate) struct Session {
    pub(crate) identifier: String,
    pub(crate) config: SessionConfig,
}

impl Session {
    pub(crate) fn validate(&self) -> Result<(), String> {
        if let Some(proxy) = &self.config.proxy {
            parse_proxy(proxy)?;
            if cfg!(target_os = "macos") {
                return Err("`proxy` is not supported on macOS".into());
            }
        }
        Ok(())
    }

    /// The data folder of a window; `None` keeps the webview's default.
    fn data_directory(&self, preferences: &WebPreferences) -> Result<Option<PathBuf>, String> {
        let Some(name) = preferences
            .partition
            .as_ref()
            .or(self.config.partition.as_ref())
        else {
            return Ok(None);
        };
        if !valid_partition(name) {
            return Err("`partition` must be 1 to 64 letters, digits, `-`, `_` or `.`".into());
        }
        let folder = crate::native::resolve_path(&self.identifier, "userData")
            .map_err(|(_, message)| message)?;
        Ok(Some(folder.join("partitions").join(name)))
    }

    /// Takes the window's web context; return it with [`keep_context`].
    pub(crate) fn take_context(
        &self,
        preferences: &WebPreferences,
    ) -> Result<Option<Context>, String> {
        let Some(directory) = self.data_directory(preferences)? else {
            return Ok(None);
        };
        // wry ignores the data folder there, which would mix the partitions.
        if cfg!(target_os = "macos") {
            return Err("`partition` is not supported on macOS".into());
        }
        let context = CONTEXTS.with(|contexts| contexts.borrow_mut().remove(&directory));
        Ok(Some(context.unwrap_or_else(|| Context {
            web: WebContext::new(Some(directory.clone())),
            ambiguous: Arc::default(),
            directory,
        })))
    }

    /// Applies the settings to a new webview of window `id`. `downloads` is false
    /// when the shared context already has the handlers. `ambiguous` belongs to
    /// the window's context.
    pub(crate) fn apply<'a>(
        &self,
        mut builder: WebViewBuilder<'a>,
        id: u32,
        preferences: &WebPreferences,
        downloads: bool,
        ambiguous: Option<Arc<AtomicBool>>,
    ) -> Result<WebViewBuilder<'a>, String> {
        builder = builder
            .with_incognito(self.config.incognito)
            .with_hotkeys_zoom(preferences.zoom_hotkeys)
            .with_general_autofill_enabled(preferences.autofill);
        // Windows registers its own handler after the build (`watch_permissions`).
        if !cfg!(windows) {
            builder = builder.with_permission_handler(move |kind| permission(id, kind));
        }
        if let Some(proxy) = &self.config.proxy {
            builder = builder.with_proxy_config(parse_proxy(proxy)?);
        }
        if let Some(agent) = &preferences.user_agent {
            if agent.chars().any(char::is_control) {
                return Err("`user_agent` cannot have control characters".into());
            }
            builder = builder.with_user_agent(agent);
        }
        if !preferences.javascript {
            builder = builder.with_javascript_disabled();
        }
        if !downloads && let Some(ambiguous) = &ambiguous {
            ambiguous.store(true, Ordering::SeqCst);
        }
        if downloads {
            builder = builder
                .with_download_started_handler(move |url, path| {
                    let unknown = ambiguous
                        .as_ref()
                        .is_some_and(|flag| flag.load(Ordering::SeqCst));
                    !unknown && download_allowed(id, &url, path)
                })
                .with_download_completed_handler(move |url, path, success| {
                    let listeners = DOWNLOAD_DONE.lock().map(|l| l.clone()).unwrap_or_default();
                    for listener in listeners {
                        listener(id, &url, path.as_deref(), success);
                    }
                });
        }
        Ok(builder)
    }
}

impl Context {
    pub(crate) fn ambiguous(&self) -> Arc<AtomicBool> {
        self.ambiguous.clone()
    }
}

pub(crate) fn keep_context(context: Option<Context>) {
    if let Some(context) = context {
        CONTEXTS.with(|contexts| {
            contexts
                .borrow_mut()
                .insert(context.directory.clone(), context)
        });
    }
}

/// Answers the permission requests of a WebView2 window. wry's handler lets the
/// decision be saved in the profile, after which the callbacks are not asked.
#[cfg(windows)]
pub(crate) fn watch_permissions(webview: &WebView, id: u32) -> Result<(), String> {
    use webview2_com::{Microsoft::Web::WebView2::Win32::*, PermissionRequestedEventHandler};
    use windows_core::Interface;
    use wry::WebViewExtWindows;

    let handler = PermissionRequestedEventHandler::create(Box::new(move |_, args| {
        let Some(args) = args else { return Ok(()) };
        let mut native = COREWEBVIEW2_PERMISSION_KIND::default();
        // SAFETY: `args` is valid during the event and `native` is an output.
        unsafe { args.PermissionKind(&mut native)? };
        let kind = match native {
            COREWEBVIEW2_PERMISSION_KIND_MICROPHONE => PermissionKind::Microphone,
            COREWEBVIEW2_PERMISSION_KIND_CAMERA => PermissionKind::Camera,
            COREWEBVIEW2_PERMISSION_KIND_GEOLOCATION => PermissionKind::Geolocation,
            COREWEBVIEW2_PERMISSION_KIND_NOTIFICATIONS => PermissionKind::Notifications,
            COREWEBVIEW2_PERMISSION_KIND_CLIPBOARD_READ => PermissionKind::ClipboardRead,
            COREWEBVIEW2_PERMISSION_KIND_LOCAL_FONTS => PermissionKind::LocalFonts,
            COREWEBVIEW2_PERMISSION_KIND_OTHER_SENSORS => PermissionKind::Sensors,
            COREWEBVIEW2_PERMISSION_KIND_MIDI_SYSTEM_EXCLUSIVE_MESSAGES => PermissionKind::Midi,
            COREWEBVIEW2_PERMISSION_KIND_MULTIPLE_AUTOMATIC_DOWNLOADS => {
                PermissionKind::AutomaticDownloads
            }
            COREWEBVIEW2_PERMISSION_KIND_FILE_READ_WRITE => PermissionKind::FileSystemAccess,
            COREWEBVIEW2_PERMISSION_KIND_AUTOPLAY => PermissionKind::Autoplay,
            COREWEBVIEW2_PERMISSION_KIND_WINDOW_MANAGEMENT => PermissionKind::WindowManagement,
            _ => PermissionKind::Other,
        };
        let mut state = match permission(id, kind) {
            PermissionResponse::Allow => COREWEBVIEW2_PERMISSION_STATE_ALLOW,
            PermissionResponse::Deny => COREWEBVIEW2_PERMISSION_STATE_DENY,
            PermissionResponse::Default => return Ok(()),
        };
        // An older runtime that cannot stop saving gets no permission at all,
        // because an `Allow` there would outlive the callback.
        let unsaved = args
            .cast::<ICoreWebView2PermissionRequestedEventArgs3>()
            // SAFETY: a live COM object.
            .and_then(|args| unsafe { args.SetSavesInProfile(false) });
        if unsaved.is_err() {
            state = COREWEBVIEW2_PERMISSION_STATE_DENY;
        }
        // SAFETY: as above.
        unsafe { args.SetState(state) }
    }));
    let mut token = 0i64;
    // SAFETY: the handler is reference counted and kept by the webview.
    unsafe {
        webview
            .webview()
            .add_PermissionRequested(&handler, &mut token)
    }
    .map_err(|error| error.to_string())
}

/// The initialization script for the preload file of a window. Runs before
/// page scripts, in the top frame only.
pub(crate) fn preload_script(root: &Path, path: &str) -> Result<String, String> {
    let invalid = || "`preload` must be a relative .js path inside the app folder".to_string();
    let relative = Path::new(path);
    let plain = !path.contains(['\\', ':', '\0'])
        && relative.components().all(|part| {
            matches!(
                part,
                std::path::Component::Normal(_) | std::path::Component::CurDir
            )
        });
    let script = relative
        .extension()
        .and_then(|value| value.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("js"));
    if !plain || !script {
        return Err(invalid());
    }
    // An empty root means the current directory.
    let root = if root.as_os_str().is_empty() {
        Path::new(".")
    } else {
        root
    };
    let missing = |_| format!("preload not found: {path}");
    let base = root.canonicalize().map_err(missing)?;
    let file = root.join(relative).canonicalize().map_err(missing)?;
    if !file.starts_with(&base) {
        return Err(invalid());
    }
    let code = std::fs::read_to_string(file).map_err(missing)?;
    Ok(format!(
        "(() => {{\nif (window !== window.top) return;\n{code}\n}})();"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(partition: Option<&str>) -> Session {
        Session {
            identifier: "dev.x.app".into(),
            config: SessionConfig {
                partition: partition.map(Into::into),
                ..SessionConfig::default()
            },
        }
    }

    #[test]
    fn proxy_addresses_are_strict() {
        assert!(matches!(
            parse_proxy("http://127.0.0.1:8080"),
            Ok(ProxyConfig::Http(_))
        ));
        assert!(matches!(
            parse_proxy("socks5://proxy.local:1080/"),
            Ok(ProxyConfig::Socks5(_))
        ));
        for bad in [
            "127.0.0.1:8080",
            "https://a:1",
            "http://a",
            "http://:1",
            "http://a:0",
            "http://a:70000",
            "http://a --no-sandbox:1",
            "http://user@a:1",
            "http://-a:1",
        ] {
            assert!(parse_proxy(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn partitions_stay_inside_user_data() {
        let preferences = WebPreferences::default();
        assert_eq!(session(None).data_directory(&preferences), Ok(None));
        let folder = session(Some("main"))
            .data_directory(&preferences)
            .unwrap()
            .unwrap();
        assert!(folder.ends_with(Path::new("dev.x.app/partitions/main")));
        let own = WebPreferences {
            partition: Some("other".into()),
            ..WebPreferences::default()
        };
        let folder = session(Some("main")).data_directory(&own).unwrap();
        assert!(folder.unwrap().ends_with("other"));
        for bad in ["", "..", ".", "a/b", "a\\b", "c:", "x."] {
            assert!(
                session(Some(bad)).data_directory(&preferences).is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn downloads_and_permissions_are_refused_until_rust_allows() {
        // One test: the callback lists are process-wide.
        let mut path = std::env::temp_dir().join("a.zip");
        assert!(!download_allowed(920, "u", &mut path));
        assert_eq!(
            permission(920, PermissionKind::Camera),
            PermissionResponse::Deny
        );
        assert_eq!(
            permission(920, PermissionKind::Autoplay),
            PermissionResponse::Default
        );
        on_will_download(|id, url, _| id == 920 && url != "no");
        on_permission_request(|id, kind| id == 920 && kind == PermissionKind::Camera);
        assert!(download_allowed(920, "yes", &mut path));
        assert!(!download_allowed(920, "no", &mut path));
        assert!(!download_allowed(921, "yes", &mut path));
        assert!(!download_allowed(920, "yes", &mut PathBuf::from("rel")));
        assert_eq!(
            permission(920, PermissionKind::Camera),
            PermissionResponse::Allow
        );
        assert_eq!(
            permission(920, PermissionKind::Microphone),
            PermissionResponse::Deny
        );
    }

    #[test]
    fn cookies_need_a_name_and_a_domain() {
        let cookie = Cookie {
            name: "a".into(),
            value: "1".into(),
            domain: "ferron.localhost".into(),
            expires: Some(2_000_000_000),
            http_only: true,
            ..Cookie::default()
        };
        let back = Cookie::from_native(&cookie.to_native().unwrap());
        assert_eq!(
            back,
            Cookie {
                path: "/".into(),
                ..cookie.clone()
            }
        );
        assert!(
            Cookie {
                domain: String::new(),
                ..cookie.clone()
            }
            .to_native()
            .is_err()
        );
        assert!(
            Cookie {
                expires: Some(i64::MAX),
                ..cookie
            }
            .to_native()
            .is_err()
        );
    }

    #[test]
    fn preload_stays_inside_the_app_folder() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("app");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("preload.js"), "window.x = 1; // end").unwrap();
        std::fs::write(dir.path().join("out.js"), "").unwrap();
        let script = preload_script(&root, "preload.js").unwrap();
        assert!(script.contains("window !== window.top"));
        assert!(script.contains("// end\n})();"));
        for bad in ["../out.js", "missing.js", "preload.txt", "/preload.js", ""] {
            assert!(preload_script(&root, bad).is_err(), "{bad}");
        }
    }
}
