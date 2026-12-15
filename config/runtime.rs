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
    menu::{NativeUi, context_menu_script},
    notification::Notification,
    server::Server,
};

pub struct Runtime {
    config: AppConfig,
    server: Server,
    native: NativeUi,
}

impl Runtime {
    pub fn new(config: AppConfig, server: Server) -> Self {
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

        let native = self.native.install(&window, &proxy)?;
        let context_script = if self.native.has_context_menu() {
            context_menu_script()
        } else {
            ""
        };
        let app_info = json!({
            "name": self.config.name,
            "identifier": self.config.identifier,
            "runtime": "100% Rust",
            "server": self.server.origin(),
            "html": self.config.html,
            "platform": std::env::consts::OS,
            "architecture": std::env::consts::ARCH,
        });
        let origin = self.server.origin();
        let navigation_origin = origin.clone();
        let builder = WebViewBuilder::new()
            .with_url(&origin)
            .with_devtools(self.config.window.devtools)
            .with_initialization_script(bridge_script())
            .with_initialization_script(context_script)
            .with_navigation_handler(move |url| url.starts_with(&navigation_origin))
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
        event_loop.run(move |event, _, control_flow| {
            *control_flow = ControlFlow::Wait;
            match event {
                Event::WindowEvent {
                    event: WindowEvent::CloseRequested,
                    ..
                } => {
                    server.shutdown();
                    *control_flow = ControlFlow::Exit;
                }
                Event::UserEvent(request) if request.method == "native.menu" => {
                    let id = request.params["id"].as_str().unwrap_or_default();
                    native.dispatch_menu(id);
                    emit(&webview, "ferron:menu", &request.params);
                }
                Event::UserEvent(request) if request.method == "native.tray" => {
                    let kind = request.params["event"].as_str().unwrap_or_default();
                    native.dispatch_tray(kind);
                    emit(&webview, "ferron:tray", &request.params);
                }
                Event::UserEvent(request) => {
                    let response = match request.method.as_str() {
                        "app.info" => IpcResponse::success(request.id, app_info.clone()),
                        "app.greet" => {
                            let name = request.params["name"].as_str().unwrap_or("Developer");
                            IpcResponse::success(
                                request.id,
                                json!({
                                    "message": format!("Hello, {name}! This response came from Rust."),
                                    "server": server.origin(),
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
                        "menu.context" => {
                            IpcResponse::success(request.id, json!(native.show_context_menu(&window)))
                        }
                        "notification.show" => match Notification::from_params(&request.params) {
                            Ok(notification) => match notification.show() {
                                Ok(()) => IpcResponse::success(request.id, Value::Null),
                                Err(error) => IpcResponse::failure(
                                    request.id,
                                    "notification_failed",
                                    error.to_string(),
                                ),
                            },
                            Err(message) => {
                                IpcResponse::failure(request.id, "invalid_params", message)
                            }
                        },
                        "window.close" => {
                            server.shutdown();
                            *control_flow = ControlFlow::Exit;
                            return;
                        }
                        _ => IpcResponse::failure(
                            request.id,
                            "method_not_found",
                            format!("Unknown native method: {}", request.method),
                        ),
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

fn emit(webview: &wry::WebView, name: &str, detail: &Value) {
    let _ = webview.evaluate_script(&format!(
        "window.dispatchEvent(new CustomEvent({}, {{ detail: {detail} }}));",
        serde_json::to_string(name).unwrap_or_default()
    ));
}

fn respond(webview: &wry::WebView, response: IpcResponse) {
    match serde_json::to_string(&response) {
        Ok(response) => {
            let _ =
                webview.evaluate_script(&format!("window.__ferronReceive?.({response});"));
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
