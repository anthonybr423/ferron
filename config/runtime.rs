use std::{
    collections::HashMap,
    fs::File,
    io::BufReader,
    path::{Path, PathBuf},
};

use serde_json::{Value, json};
use tao::{
    dpi::{LogicalPosition, LogicalSize, Size},
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy, EventLoopWindowTarget},
    window::{Icon, Window, WindowBuilder, WindowId},
};
use wry::{WebView, WebViewBuilder};

use crate::{
    config::{AppConfig, WindowConfig},
    ipc::{IpcRequest, IpcResponse, UiEvent, dispatch, emit_script},
    menu::{NativeHandles, NativeUi, context_menu_script},
    notification::Notification,
    server::{self, Server},
    system,
};

#[cfg(windows)]
const START_URL: &str = "http://ferron.localhost/";
#[cfg(not(windows))]
const START_URL: &str = "ferron://app/";

struct WindowEntry {
    window: Window,
    webview: WebView,
}

/// Settings shared by every window created by the runtime.
#[derive(Clone)]
struct Web {
    start_url: String,
    origin: Option<String>,
    root: PathBuf,
    html: PathBuf,
    csp: String,
    context_menu: bool,
}

fn is_internal_url(url: &str) -> bool {
    url.starts_with("ferron://app/")
        || url == "ferron://app"
        || url.starts_with("http://ferron.localhost/")
        || url == "http://ferron.localhost"
}

fn protocol_response(
    root: &Path,
    html: &Path,
    csp: &str,
    method: &str,
    uri: &str,
) -> wry::http::Response<std::borrow::Cow<'static, [u8]>> {
    let (status, content_type, body) = if method != "GET" && method != "HEAD" {
        (405, "text/plain", b"Method not allowed".to_vec())
    } else {
        let target = uri
            .split_once("://")
            .and_then(|(_, rest)| rest.find('/').map(|index| &rest[index..]))
            .unwrap_or("/");
        server::load(root, html, target)
    };
    wry::http::Response::builder()
        .status(status)
        .header("Content-Type", content_type)
        .header("Cache-Control", "no-cache")
        .header("X-Content-Type-Options", "nosniff")
        .header("Content-Security-Policy", csp)
        .body(std::borrow::Cow::Owned(body))
        .expect("a valid protocol response")
}

pub struct Runtime {
    config: AppConfig,
    server: Option<Server>,
    native: NativeUi,
}

impl Runtime {
    pub fn new(config: AppConfig, server: Option<Server>) -> Self {
        Self {
            config,
            server,
            native: NativeUi::default(),
        }
    }

    pub(crate) fn with_native(mut self, native: NativeUi) -> Self {
        self.native = native;
        self
    }

    pub fn run(self) -> crate::error::Result<()> {
        let event_loop = EventLoopBuilder::<UiEvent>::with_user_event().build();
        let proxy = event_loop.create_proxy();
        crate::app::set_proxy(proxy.clone());
        let icon = load_icon(&crate::app::icon_path())?;
        let origin = self.server.as_ref().map(Server::origin);
        let default_title = self.config.name.clone();
        let web = Web {
            start_url: origin.clone().unwrap_or_else(|| START_URL.to_string()),
            origin: origin.clone(),
            root: self
                .config
                .html
                .parent()
                .unwrap_or_else(|| Path::new("."))
                .to_path_buf(),
            html: self.config.html.clone(),
            csp: self.config.security.csp.clone(),
            context_menu: self.native.has_context_menu(),
        };

        if crate::watch::enabled() {
            let proxy = proxy.clone();
            crate::watch::watch(
                web.root.clone(),
                std::time::Duration::from_millis(500),
                move || proxy.send_event(UiEvent::Reload).is_ok(),
            );
            println!("Hot reload watching {}", web.root.display());
        }

        let mut windows: HashMap<WindowId, WindowEntry> = HashMap::new();
        let first = create_window(
            &event_loop,
            &proxy,
            &icon,
            &self.config.window,
            &default_title,
            &web,
        )?;
        let native = self.native.install(&first.window, &proxy)?;
        windows.insert(first.window.id(), first);

        let app_info = json!({
            "name": self.config.name,
            "identifier": self.config.identifier,
            "runtime": "100% Rust",
            "server": origin,
            "html": self.config.html,
            "platform": std::env::consts::OS,
            "architecture": std::env::consts::ARCH,
        });
        let base_window = self.config.window.clone();
        let security = self.config.security.clone();
        let identifier = self.config.identifier.clone();
        let server = self.server;
        crate::lifecycle::set_ready();
        event_loop.run(move |event, target, control_flow| {
            *control_flow = ControlFlow::Wait;
            match event {
                Event::WindowEvent {
                    event: WindowEvent::CloseRequested,
                    window_id,
                    ..
                } => {
                    windows.remove(&window_id);
                    if windows.is_empty()
                        && crate::lifecycle::window_all_closed()
                        && quit_app(&server, &windows)
                    {
                            *control_flow = ControlFlow::Exit;
                        }
                }
                Event::UserEvent(UiEvent::Quit) => {
                    if quit_app(&server, &windows) {
                        *control_flow = ControlFlow::Exit;
                    }
                }
                Event::UserEvent(UiEvent::Reload) => {
                    for entry in windows.values() {
                        let _ = entry.webview.evaluate_script("location.reload();");
                    }
                }
                Event::WindowEvent {
                    event: WindowEvent::ThemeChanged(theme),
                    ..
                } => {
                    let payload = json!({ "theme": system::theme_name(theme) });
                    for entry in windows.values() {
                        let _ = entry
                            .webview
                            .evaluate_script(&emit_script("theme-changed", &payload));
                    }
                }
                Event::UserEvent(UiEvent::Emit { event, payload }) => {
                    for entry in windows.values() {
                        let _ = entry
                            .webview
                            .evaluate_script(&emit_script(&event, &payload));
                    }
                }
                Event::UserEvent(UiEvent::Request { request, .. })
                    if request.method == "native.menu" =>
                {
                    let id = request.params["id"].as_str().unwrap_or_default();
                    native.dispatch_menu(id);
                    for entry in windows.values() {
                        emit(&entry.webview, "ferron:menu", &request.params);
                    }
                }
                Event::UserEvent(UiEvent::Request { request, .. })
                    if request.method == "native.tray" =>
                {
                    let kind = request.params["event"].as_str().unwrap_or_default();
                    native.dispatch_tray(kind);
                    for entry in windows.values() {
                        emit(&entry.webview, "ferron:tray", &request.params);
                    }
                }
                Event::UserEvent(UiEvent::Request {
                    window: id,
                    request,
                }) => {
                    if !security.is_allowed(&request.method) {
                        if let Some(entry) = windows.get(&id) {
                            respond(
                                &entry.webview,
                                IpcResponse::failure(
                                    request.id.clone(),
                                    "permission_denied",
                                    format!("Method not allowed: {}", request.method),
                                ),
                            );
                        }
                        return;
                    }
                    if let Some(response) = dispatch(&request) {
                        if let Some(entry) = windows.get(&id) {
                            respond(&entry.webview, response);
                        }
                        return;
                    }
                    if request.method == "window.close" {
                        if let Some(entry) = windows.get(&id) {
                            respond(
                                &entry.webview,
                                IpcResponse::success(request.id.clone(), Value::Null),
                            );
                        }
                        windows.remove(&id);
                        if windows.is_empty()
                        && crate::lifecycle::window_all_closed()
                        && quit_app(&server, &windows)
                    {
                                *control_flow = ControlFlow::Exit;
                            }
                        return;
                    }
                    let response = if request.method == "window.open" {
                        match merge_window_config(&base_window, &request.params).and_then(
                            |config| {
                                create_window(target, &proxy, &icon, &config, &default_title, &web)
                                    .map_err(|error| error.to_string())
                            },
                        ) {
                            Ok(entry) => {
                                let new_id = format!("{:?}", entry.window.id());
                                windows.insert(entry.window.id(), entry);
                                IpcResponse::success(request.id.clone(), json!(new_id))
                            }
                            Err(message) => IpcResponse::failure(
                                request.id.clone(),
                                "window_open_failed",
                                message,
                            ),
                        }
                    } else if let Some(entry) = windows.get(&id) {
                        handle_request(
                            entry,
                            &request,
                            &app_info,
                            server.as_ref(),
                            &identifier,
                            &native,
                        )
                    } else {
                        return;
                    };
                    if let Some(entry) = windows.get(&id) {
                        respond(&entry.webview, response);
                    }
                }
                _ => {}
            }
        });
    }
}

/// Runs the quit sequence; false means a `before-quit` callback cancelled it.
fn quit_app(server: &Option<Server>, windows: &HashMap<WindowId, WindowEntry>) -> bool {
    for entry in windows.values() {
        let _ = entry.webview.evaluate_script(&emit_script("before-quit", &Value::Null));
    }
    if !crate::lifecycle::begin_quit() {
        return false;
    }
    for entry in windows.values() {
        let _ = entry.webview.evaluate_script(&emit_script("will-quit", &Value::Null));
    }
    shutdown(server);
    true
}

fn shutdown(server: &Option<Server>) {
    if let Some(server) = server {
        server.shutdown();
    }
}

fn handle_request(
    entry: &WindowEntry,
    request: &IpcRequest,
    app_info: &Value,
    server: Option<&Server>,
    identifier: &str,
    native: &NativeHandles,
) -> IpcResponse {
    let window = &entry.window;
    let id = request.id.clone();
    let params = &request.params;
    match request.method.as_str() {
        "app.info" => IpcResponse::success(id, app_info.clone()),
        "app.greet" => {
            let name = params["name"].as_str().unwrap_or("Developer");
            IpcResponse::success(
                id,
                json!({
                    "message": format!("Hello, {name}! This response came from Rust."),
                    "server": server.map(Server::origin),
                    "timestamp": std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|duration| duration.as_secs())
                        .unwrap_or_default(),
                }),
            )
        }
        "window.minimize" => {
            window.set_minimized(true);
            IpcResponse::success(id, Value::Null)
        }
        "window.maximize" => {
            window.set_maximized(!window.is_maximized());
            IpcResponse::success(id, json!(window.is_maximized()))
        }
        "window.restore" => {
            window.set_minimized(false);
            window.set_maximized(false);
            IpcResponse::success(id, Value::Null)
        }
        "window.isMaximized" => IpcResponse::success(id, json!(window.is_maximized())),
        "window.hide" => {
            window.set_visible(false);
            IpcResponse::success(id, Value::Null)
        }
        "window.show" => {
            window.set_visible(true);
            IpcResponse::success(id, Value::Null)
        }
        "window.focus" => {
            window.set_focus();
            IpcResponse::success(id, Value::Null)
        }
        "window.setAlwaysOnTop" => {
            window.set_always_on_top(params["value"].as_bool().unwrap_or(true));
            IpcResponse::success(id, Value::Null)
        }
        "window.setTitle" => match params["title"].as_str() {
            Some(title) => {
                window.set_title(title);
                IpcResponse::success(id, Value::Null)
            }
            None => IpcResponse::failure(id, "invalid_params", "`title` must be a string"),
        },
        "window.setSize" => match parse_size(params) {
            Some((width, height)) => {
                window.set_inner_size(LogicalSize::new(width, height));
                IpcResponse::success(id, Value::Null)
            }
            None => IpcResponse::failure(id, "invalid_params", "`width` and `height` are required"),
        },
        "window.center" => {
            center_window(window);
            IpcResponse::success(id, Value::Null)
        }
        "theme.get" => IpcResponse::success(id, json!(system::theme_name(window.theme()))),
        "screen.getPrimaryDisplay" => match window.primary_monitor() {
            Some(monitor) => IpcResponse::success(id, system::display_json(&monitor, true)),
            None => IpcResponse::failure(id, "native_error", "no primary display"),
        },
        "screen.getAllDisplays" => IpcResponse::success(
            id,
            json!(system::all_displays(
                window.available_monitors(),
                window.primary_monitor()
            )),
        ),
        "menu.context" => IpcResponse::success(id, json!(native.show_context_menu(window))),
        "notification.show" => match Notification::from_params(params) {
            Ok(notification) => match notification.show() {
                Ok(()) => IpcResponse::success(id, Value::Null),
                Err(error) => IpcResponse::failure(id, "notification_failed", error.to_string()),
            },
            Err(message) => IpcResponse::failure(id, "invalid_params", message),
        },
        _ => match crate::native::dispatch(identifier, &request.method, params) {
            Some(Ok(result)) => IpcResponse::success(id, result),
            Some(Err((code, message))) => IpcResponse::failure(id, code, message),
            None => IpcResponse::failure(
                id,
                "method_not_found",
                format!("Unknown native method: {}", request.method),
            ),
        },
    }
}

fn parse_size(params: &Value) -> Option<(u32, u32)> {
    let dimension = |key: &str| {
        params[key]
            .as_u64()
            .filter(|value| *value > 0)
            .and_then(|value| u32::try_from(value).ok())
    };
    Some((dimension("width")?, dimension("height")?))
}

/// Overlays renderer-provided options onto the base window configuration.
fn merge_window_config(base: &WindowConfig, overrides: &Value) -> Result<WindowConfig, String> {
    let mut merged = serde_json::to_value(base).map_err(|error| error.to_string())?;
    if let (Some(target), Some(source)) = (merged.as_object_mut(), overrides.as_object()) {
        for (key, value) in source {
            // A renderer must not be able to turn devtools on for itself.
            if key == "devtools" {
                continue;
            }
            target.insert(key.clone(), value.clone());
        }
    }
    serde_json::from_value(merged).map_err(|error| format!("Invalid window options: {error}"))
}

fn center_window(window: &Window) {
    if let Some(monitor) = window.current_monitor() {
        let scale = monitor.scale_factor();
        let screen = monitor.size().to_logical::<f64>(scale);
        let origin = monitor.position().to_logical::<f64>(scale);
        let size = window.outer_size().to_logical::<f64>(window.scale_factor());
        window.set_outer_position(LogicalPosition::new(
            origin.x + (screen.width - size.width) / 2.0,
            origin.y + (screen.height - size.height) / 2.0,
        ));
    }
}

fn create_window(
    target: &EventLoopWindowTarget<UiEvent>,
    proxy: &EventLoopProxy<UiEvent>,
    icon: &Icon,
    config: &WindowConfig,
    default_title: &str,
    web: &Web,
) -> crate::error::Result<WindowEntry> {
    let mut window_builder = WindowBuilder::new()
        .with_window_icon(Some(icon.clone()))
        .with_title(config.title.clone().unwrap_or_else(|| default_title.into()))
        .with_inner_size(LogicalSize::new(config.width, config.height))
        .with_resizable(config.resizable)
        .with_maximized(config.maximized)
        .with_decorations(config.frame)
        .with_transparent(config.transparent)
        .with_always_on_top(config.always_on_top)
        .with_visible(config.show);
    if config.fullscreen {
        window_builder =
            window_builder.with_fullscreen(Some(tao::window::Fullscreen::Borderless(None)));
    }
    if let (Some(x), Some(y)) = (config.x, config.y) {
        window_builder = window_builder.with_position(LogicalPosition::new(x, y));
    }
    if let (Some(width), Some(height)) = (config.min_width, config.min_height) {
        window_builder = window_builder.with_min_inner_size(Size::Logical(LogicalSize::new(
            f64::from(width),
            f64::from(height),
        )));
    }
    #[cfg(target_os = "windows")]
    {
        use tao::platform::windows::WindowBuilderExtWindows;
        window_builder = window_builder.with_skip_taskbar(config.skip_taskbar);
    }
    #[cfg(target_os = "linux")]
    {
        use tao::platform::unix::WindowBuilderExtUnix;
        window_builder = window_builder.with_skip_taskbar(config.skip_taskbar);
    }
    let window = window_builder
        .build(target)
        .map_err(|error| crate::error::Error::Window(error.to_string()))?;
    if config.center && config.x.is_none() {
        center_window(&window);
    }

    let window_id = window.id();
    let proxy = proxy.clone();
    let drop_proxy = proxy.clone();
    let origin = web.origin.clone();
    let (root, html, csp) = (web.root.clone(), web.html.clone(), web.csp.clone());
    let mut builder = WebViewBuilder::new()
        .with_url(&web.start_url)
        .with_devtools(config.devtools)
        .with_transparent(config.transparent)
        .with_initialization_script(bridge_script())
        .with_custom_protocol("ferron".into(), move |_id, request| {
            protocol_response(
                &root,
                &html,
                &csp,
                request.method().as_str(),
                &request.uri().to_string(),
            )
        })
        .with_navigation_handler(move |url| {
            is_internal_url(&url) || origin.as_deref().is_some_and(|o| url.starts_with(o))
        })
        .with_drag_drop_handler(move |event| {
            if let wry::DragDropEvent::Drop { paths, .. } = event {
                let paths: Vec<_> = paths.iter().map(|p| p.to_string_lossy()).collect();
                let _ = drop_proxy.send_event(UiEvent::Emit {
                    event: "file-drop".into(),
                    payload: json!({ "paths": paths }),
                });
            }
            // Never let the webview navigate to a dropped file.
            true
        })
        .with_ipc_handler(move |request| {
            match serde_json::from_str::<IpcRequest>(request.body()) {
                Ok(request) => {
                    let _ = proxy.send_event(UiEvent::Request {
                        window: window_id,
                        request,
                    });
                }
                Err(error) => eprintln!("Invalid renderer IPC request: {error}"),
            }
        });
    if web.context_menu {
        builder = builder.with_initialization_script(context_menu_script());
    }

    #[cfg(any(
        target_os = "windows",
        target_os = "macos",
        target_os = "ios",
        target_os = "android"
    ))]
    let webview = builder.build(&window)?;
    #[cfg(not(any(
        target_os = "windows",
        target_os = "macos",
        target_os = "ios",
        target_os = "android"
    )))]
    let webview = {
        use tao::platform::unix::WindowExtUnix;
        use wry::WebViewBuilderExtUnix;
        let vbox = window.default_vbox().expect("a GTK window container");
        builder.build_gtk(vbox)?
    };
    Ok(WindowEntry { window, webview })
}

fn emit(webview: &WebView, name: &str, detail: &Value) {
    let _ = webview.evaluate_script(&format!(
        "window.dispatchEvent(new CustomEvent({}, {{ detail: {detail} }}));",
        serde_json::to_string(name).unwrap_or_default()
    ));
}

fn load_icon(path: &Path) -> crate::error::Result<Icon> {
    let file = File::open(path).map_err(|source| crate::error::Error::IconRead {
        path: path.to_path_buf(),
        source,
    })?;
    let icon = ico::IconDir::read(BufReader::new(file)).map_err(|source| {
        crate::error::Error::IconParse {
            path: path.to_path_buf(),
            source,
        }
    })?;
    let entry = icon
        .entries()
        .iter()
        .max_by_key(|entry| entry.width() * entry.height())
        .ok_or_else(|| crate::error::Error::IconEmpty(path.to_path_buf()))?;
    let image = entry
        .decode()
        .map_err(|source| crate::error::Error::IconParse {
            path: path.to_path_buf(),
            source,
        })?;
    Icon::from_rgba(image.rgba_data().to_vec(), image.width(), image.height()).map_err(|source| {
        crate::error::Error::IconDecode {
            path: path.to_path_buf(),
            source,
        }
    })
}

fn respond(webview: &WebView, response: IpcResponse) {
    match serde_json::to_string(&response) {
        Ok(response) => {
            let _ = webview.evaluate_script(&format!("window.__ferronReceive?.({response});"));
        }
        Err(error) => eprintln!("Could not serialize renderer response: {error}"),
    }
}

fn bridge_script() -> String {
    format!(
        r#"(() => {{
  const pending = new Map();
  let nextId = 0;
  const invoke = (method, params = {{}}) => new Promise((resolve, reject) => {{
    if (typeof method !== 'string' || !method) {{
      reject(new TypeError('An IPC method name is required'));
      return;
    }}
    const id = `${{Date.now()}}-${{++nextId}}`;
    pending.set(id, {{ resolve, reject }});
    window.ipc.postMessage(JSON.stringify({{ id, method, params }}));
  }});
  window.__ferronReceive = (response) => {{
    const request = pending.get(response.id);
    if (!request) return;
    pending.delete(response.id);
    if (response.error) {{
      const error = new Error(response.error.message);
      error.code = response.error.code;
      request.reject(error);
    }} else {{
      request.resolve(response.result);
    }}
  }};
  const listeners = new Map();
  const off = (event, callback) => {{
    if (callback === undefined) listeners.delete(event);
    else listeners.get(event)?.delete(callback);
  }};
  const on = (event, callback) => {{
    if (typeof event !== 'string' || typeof callback !== 'function') {{
      throw new TypeError('on(event, callback) requires a name and a function');
    }}
    if (!listeners.has(event)) listeners.set(event, new Set());
    listeners.get(event).add(callback);
    return () => off(event, callback);
  }};
  window.__ferronEmit = (event, payload) => {{
    for (const callback of [...(listeners.get(event) ?? [])]) {{
      try {{ callback(payload); }} catch (error) {{ console.error(error); }}
    }}
  }};
  Object.defineProperty(window, 'ferron', {{
    value: Object.freeze({{ invoke, on, off, platform: {} }}),
  }});
}})();"#,
        serde_json::to_string(std::env::consts::OS).unwrap_or_else(|_| "\"unknown\"".into())
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bridge_exposes_invoke_events_and_platform() {
        let script = bridge_script();
        assert!(script.contains("__ferronEmit"));
        assert!(script.contains("invoke, on, off, platform"));
        assert!(script.contains(std::env::consts::OS));
    }

    #[test]
    fn size_requires_positive_dimensions() {
        assert_eq!(
            parse_size(&json!({"width": 400, "height": 300})),
            Some((400, 300))
        );
        assert_eq!(parse_size(&json!({"width": 0, "height": 300})), None);
        assert_eq!(parse_size(&json!({"width": 400})), None);
    }

    #[test]
    fn open_options_override_the_base_config() {
        let base = WindowConfig::default();
        let merged = merge_window_config(
            &base,
            &json!({"width": 300, "frame": false, "title": "Aux"}),
        )
        .unwrap();
        assert_eq!(merged.width, 300);
        assert!(!merged.frame);
        assert_eq!(merged.title.as_deref(), Some("Aux"));
        assert_eq!(merged.height, base.height);
        assert!(merge_window_config(&base, &json!({"width": "wide"})).is_err());
    }

    #[test]
    fn open_options_cannot_enable_devtools() {
        let base = WindowConfig {
            devtools: false,
            ..WindowConfig::default()
        };
        let merged = merge_window_config(&base, &json!({"devtools": true})).unwrap();
        assert!(!merged.devtools);
    }

    #[test]
    fn navigation_is_limited_to_the_app_origin() {
        assert!(is_internal_url("ferron://app/index.html"));
        assert!(is_internal_url("http://ferron.localhost/"));
        assert!(!is_internal_url("http://127.0.0.1:3000/"));
        assert!(!is_internal_url("https://evil.com/"));
        assert!(!is_internal_url("ferron://app.evil.com/"));
        assert!(!is_internal_url("http://ferron.localhost.evil.com/"));
        assert!(!is_internal_url("http://ferron.localhost@evil.com/"));
    }

    #[test]
    fn protocol_blocks_traversal_and_sets_csp() {
        let dir = tempfile::tempdir().unwrap();
        let html = dir.path().join("index.html");
        std::fs::write(&html, "ok").unwrap();
        let ok = protocol_response(
            dir.path(),
            &html,
            "default-src 'self'",
            "GET",
            "ferron://app/",
        );
        assert_eq!(ok.status(), 200);
        assert!(ok.headers().contains_key("Content-Security-Policy"));
        let bad = protocol_response(dir.path(), &html, "x", "GET", "ferron://app/../secret");
        assert_eq!(bad.status(), 403);
        for uri in [
            "ferron://app/%2e%2e/secret",
            "ferron://app/..%2fsecret",
            "ferron://app/a/../../secret",
            "ferron://app/..%5csecret",
            "ferron://app/C:/Windows/win.ini",
        ] {
            let r = protocol_response(dir.path(), &html, "x", "GET", uri);
            assert_eq!(r.status(), 403, "{uri}");
        }
        let post = protocol_response(dir.path(), &html, "x", "POST", "ferron://app/");
        assert_eq!(post.status(), 405);
    }
}
