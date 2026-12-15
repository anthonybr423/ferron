use std::{fs::File, io::BufReader, path::Path};

use serde_json::{Value, json};
use tao::{
    dpi::{LogicalSize, Size},
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoopBuilder},
    window::{Icon, WindowBuilder},
};
use wry::WebViewBuilder;

use crate::{
    config::AppConfig,
    ipc::{IpcRequest, IpcResponse},
    server::{self, Server},
};

#[cfg(windows)]
const START_URL: &str = "http://ferron.localhost/";
#[cfg(not(windows))]
const START_URL: &str = "ferron://app/";

fn is_internal_url(url: String) -> bool {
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
}

impl Runtime {
    pub fn new(config: AppConfig, server: Option<Server>) -> Self {
        Self { config, server }
    }

    pub fn run(self) -> crate::error::Result<()> {
        let event_loop = EventLoopBuilder::<IpcRequest>::with_user_event().build();
        let proxy = event_loop.create_proxy();
        let icon = load_icon(&crate::app::icon_path())?;
        let window_config = &self.config.window;
        let mut window_builder = WindowBuilder::new()
            .with_window_icon(Some(icon))
            .with_title(
                window_config
                    .title
                    .clone()
                    .unwrap_or_else(|| self.config.name.clone()),
            )
            .with_inner_size(LogicalSize::new(window_config.width, window_config.height))
            .with_resizable(window_config.resizable)
            .with_maximized(window_config.maximized);
        if let (Some(width), Some(height)) = (window_config.min_width, window_config.min_height) {
            window_builder = window_builder.with_min_inner_size(Size::Logical(LogicalSize::new(
                f64::from(width),
                f64::from(height),
            )));
        }
        let window = window_builder
            .build(&event_loop)
            .map_err(|error| crate::error::Error::Window(error.to_string()))?;

        let app_info = json!({
            "name": self.config.name,
            "identifier": self.config.identifier,
            "runtime": "100% Rust",
            "server": self.server.as_ref().map(Server::origin),
            "html": self.config.html,
            "platform": std::env::consts::OS,
            "architecture": std::env::consts::ARCH,
        });
        let root = self
            .config
            .html
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .to_path_buf();
        let html = self.config.html.clone();
        let csp = self.config.security.csp.clone();
        let builder = WebViewBuilder::new()
            .with_url(START_URL)
            .with_devtools(self.config.window.devtools)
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
            .with_navigation_handler(is_internal_url)
            .with_ipc_handler(move |request| {
                match serde_json::from_str::<IpcRequest>(request.body()) {
                    Ok(request) => {
                        let _ = proxy.send_event(request);
                    }
                    Err(error) => eprintln!("Invalid renderer IPC request: {error}"),
                }
            });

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

        let server = self.server;
        let security = self.config.security.clone();
        event_loop.run(move |event, _, control_flow| {
            *control_flow = ControlFlow::Wait;
            match event {
                Event::WindowEvent {
                    event: WindowEvent::CloseRequested,
                    ..
                } => {
                    if let Some(server) = &server {
                        server.shutdown();
                    }
                    *control_flow = ControlFlow::Exit;
                }
                Event::UserEvent(request) => {
                    let response = if !security.is_allowed(&request.method) {
                        IpcResponse::failure(
                            request.id,
                            "permission_denied",
                            format!("Method not allowed: {}", request.method),
                        )
                    } else {
                        match request.method.as_str() {
                        "app.info" => IpcResponse::success(request.id, app_info.clone()),
                        "app.greet" => {
                            let name = request.params["name"].as_str().unwrap_or("Developer");
                            IpcResponse::success(
                                request.id,
                                json!({
                                    "message": format!("Hello, {name}! This response came from Rust."),
                                    "server": server.as_ref().map(Server::origin),
                                    "timestamp": std::time::SystemTime::now()
                                        .duration_since(std::time::UNIX_EPOCH)
                                        .map(|duration| duration.as_secs())
                                        .unwrap_or_default(),
                                }),
                            )
                        }
                        "window.minimize" => {
                            window.set_minimized(true);
                            IpcResponse::success(request.id, Value::Null)
                        }
                        "window.maximize" => {
                            window.set_maximized(!window.is_maximized());
                            IpcResponse::success(request.id, json!(window.is_maximized()))
                        }
                        "window.close" => {
                            respond(&webview, IpcResponse::success(request.id, Value::Null));
                            if let Some(server) = &server {
                                server.shutdown();
                            }
                            *control_flow = ControlFlow::Exit;
                            return;
                        }
                        _ => IpcResponse::failure(
                            request.id,
                            "method_not_found",
                            format!("Unknown native method: {}", request.method),
                        ),
                        }
                    };
                    respond(&webview, response);
                }
                _ => {}
            }
        });
    }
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

fn respond(webview: &wry::WebView, response: IpcResponse) {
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
  Object.defineProperty(window, 'ferron', {{
    value: Object.freeze({{ invoke, platform: {} }}),
  }});
}})();"#,
        serde_json::to_string(std::env::consts::OS).unwrap_or_else(|_| "\"unknown\"".into())
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn navigation_is_limited_to_the_app_origin() {
        assert!(is_internal_url("ferron://app/index.html".into()));
        assert!(is_internal_url("http://ferron.localhost/".into()));
        assert!(!is_internal_url("http://127.0.0.1:3000/".into()));
        assert!(!is_internal_url("https://evil.com/".into()));
        assert!(!is_internal_url("ferron://app.evil.com/".into()));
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
        let post = protocol_response(dir.path(), &html, "x", "POST", "ferron://app/");
        assert_eq!(post.status(), 405);
    }
}
