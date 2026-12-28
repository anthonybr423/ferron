//! Building a window and its webview.

use super::*;

pub(super) fn protocol_response(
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

/// Options a page cannot change: each would let it trap the user or debug itself.
pub(super) const HOST_ONLY_OPTIONS: [&str; 9] = [
    "devtools",
    "closable",
    "focusable",
    "persist_state",
    "kiosk",
    "opacity",
    "movable",
    "fullscreenable",
    "preferences",
];

/// Overlays renderer-provided options onto the base window configuration.
/// `caller` is the only window the page may use as `parent`.
pub(super) fn merge_window_config(
    base: &WindowConfig,
    overrides: &Value,
    caller: Option<u32>,
) -> Result<WindowConfig, String> {
    let mut merged = serde_json::to_value(base).map_err(|error| error.to_string())?;
    if let (Some(target), Some(source)) = (merged.as_object_mut(), overrides.as_object()) {
        for (key, value) in source {
            if HOST_ONLY_OPTIONS.contains(&key.as_str()) {
                continue;
            }
            if key == "parent" && !value.is_null() {
                let parent = windows::parse_id(&json!({ "id": value }))?;
                if parent != caller {
                    return Err("`parent` must be the id of the calling window".into());
                }
                target.insert(key.clone(), json!(parent));
                continue;
            }
            target.insert(key.clone(), value.clone());
        }
    }
    serde_json::from_value(merged).map_err(|error| format!("Invalid window options: {error}"))
}

pub(super) fn center_window(window: &Window) {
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

#[allow(clippy::too_many_arguments)]
pub(super) fn create_window(
    key: u32,
    target: &EventLoopWindowTarget<UiEvent>,
    proxy: &EventLoopProxy<UiEvent>,
    icon: &Icon,
    config: &WindowConfig,
    default_title: &str,
    web: &Web,
    windows: &Windows,
    url: Option<&str>,
) -> crate::error::Result<WindowEntry> {
    windows::validate_options(config).map_err(crate::error::Error::Window)?;
    let url = match (url, &config.page) {
        (Some(url), _) => url.to_string(),
        (None, Some(page)) => {
            web::page_url(&web.root, &web.start_url, page).map_err(crate::error::Error::Window)?
        }
        (None, None) => web.start_url.clone(),
    };
    let parent =
        match config.parent {
            Some(key) => Some(windows.values().find(|entry| entry.key == key).ok_or_else(
                || crate::error::Error::Window("no window with that `parent`".into()),
            )?),
            None => None,
        };
    let own_icon = match &config.icon {
        Some(path) => Some(load_icon(
            &windows::app_icon_path(&web.root, path).map_err(crate::error::Error::Window)?,
        )?),
        None => None,
    };
    let mut window_builder = WindowBuilder::new()
        .with_window_icon(Some(own_icon.as_ref().unwrap_or(icon).clone()))
        .with_minimizable(config.minimizable && !config.kiosk)
        .with_maximizable(config.maximizable && !config.kiosk)
        .with_focusable(config.focusable)
        .with_title(config.title.clone().unwrap_or_else(|| default_title.into()))
        .with_inner_size(LogicalSize::new(config.width, config.height))
        .with_resizable(config.resizable && !config.kiosk)
        .with_maximized(config.maximized)
        .with_decorations(config.frame)
        .with_transparent(config.transparent)
        .with_always_on_top(config.always_on_top || config.kiosk)
        .with_visible(config.show);
    if config.fullscreen || config.kiosk {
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
    if let (Some(width), Some(height)) = (config.max_width, config.max_height) {
        window_builder = window_builder.with_max_inner_size(LogicalSize::new(width, height));
    }
    #[cfg(target_os = "windows")]
    {
        use tao::platform::windows::{WindowBuilderExtWindows, WindowExtWindows};
        window_builder = window_builder.with_skip_taskbar(config.skip_taskbar);
        if let Some(shadow) = config.shadow {
            window_builder = window_builder.with_undecorated_shadow(shadow);
        }
        if let Some(own_icon) = &own_icon {
            window_builder = window_builder.with_taskbar_icon(Some(own_icon.clone()));
        }
        // An owned window, not a WS_CHILD one clipped inside the parent.
        if let Some(parent) = parent {
            window_builder = window_builder.with_owner_window(parent.window.hwnd() as _);
        }
    }
    #[cfg(target_os = "macos")]
    {
        use tao::platform::macos::{WindowBuilderExtMacOS, WindowExtMacOS};
        if let Some(shadow) = config.shadow {
            window_builder = window_builder.with_has_shadow(shadow);
        }
        if config.title_bar_style == TitleBarStyle::Hidden {
            window_builder = window_builder
                .with_titlebar_transparent(true)
                .with_title_hidden(true)
                .with_fullsize_content_view(true);
        }
        if let Some(parent) = parent {
            window_builder = window_builder.with_parent_window(parent.window.ns_window());
        }
    }
    #[cfg(target_os = "linux")]
    {
        use tao::platform::unix::WindowBuilderExtUnix;
        window_builder = window_builder.with_skip_taskbar(config.skip_taskbar);
        if let Some(parent) = parent {
            use tao::platform::unix::WindowExtUnix;
            window_builder = window_builder.with_transient_for(parent.window.gtk_window());
        }
    }
    let window = window_builder
        .build(target)
        .map_err(|error| crate::error::Error::Window(error.to_string()))?;
    // tao ignores the builder's `closable` on Windows.
    if !config.closable {
        window.set_closable(false);
    }
    if config.center && config.x.is_none() {
        center_window(&window);
    }
    native_window::apply(&window, config);

    let window_id = window.id();
    let proxy = proxy.clone();
    let drop_proxy = proxy.clone();
    let origin = web.origin.clone();
    let load_proxy = proxy.clone();
    let navigate_proxy = proxy.clone();
    let popup_proxy = proxy.clone();
    // Set once the first page starts: the initial load is not a navigation.
    let started = Arc::new(AtomicBool::new(false));
    let loaded = started.clone();
    let loads = Arc::new(web::LoadTracker::default());
    let cancelled_loads = loads.clone();
    let (root, html, csp) = (web.root.clone(), web.html.clone(), web.csp.clone());
    let preferences = &config.preferences;
    let preload = match &preferences.preload {
        Some(path) => {
            Some(session::preload_script(&web.root, path).map_err(crate::error::Error::Window)?)
        }
        None => None,
    };
    let mut context = web
        .session
        .take_context(preferences)
        .map_err(crate::error::Error::Window)?;
    // Only WebKitGTK remembers the protocols and handlers of a shared context.
    let shared = context
        .as_ref()
        .is_some_and(|context| context.web.is_custom_protocol_registered("ferron"));
    let registered: Vec<_> = protocol::schemes()
        .into_iter()
        .filter(|scheme| {
            context
                .as_ref()
                .is_some_and(|context| context.web.is_custom_protocol_registered(scheme))
        })
        .collect();
    let ambiguous = context.as_ref().map(session::Context::ambiguous);
    let builder = match &mut context {
        Some(context) => WebViewBuilder::new_with_web_context(&mut context.web),
        None => WebViewBuilder::new(),
    };
    let mut builder = builder
        .with_url(&url)
        .with_devtools(config.devtools)
        .with_transparent(config.transparent)
        .with_initialization_script(bridge_script())
        .with_initialization_script(web::dom_ready_script())
        .with_navigation_handler(move |url| {
            // Only WebView2 reports a cancelled navigation as finished.
            let cancel = || {
                if cfg!(windows) {
                    cancelled_loads.cancel();
                }
                false
            };
            if !web::is_app_url(&url, origin.as_deref()) {
                return cancel();
            }
            if !started.load(Ordering::Relaxed) {
                return true;
            }
            let allowed = web::navigation_allowed(key, &url);
            let _ = navigate_proxy.send_event(UiEvent::Page {
                window: window_id,
                event: WebEvent::WillNavigate { url },
            });
            allowed || cancel()
        })
        // Without a handler the webview opens popups that have no navigation rules.
        .with_new_window_req_handler(move |url, _| {
            let _ = popup_proxy.send_event(UiEvent::Page {
                window: window_id,
                event: WebEvent::NewWindow { url },
            });
            wry::NewWindowResponse::Deny
        })
        .with_on_page_load_handler(move |event, url| match event {
            wry::PageLoadEvent::Started => {
                loaded.store(true, Ordering::Relaxed);
                loads.start();
                let _ = load_proxy.send_event(UiEvent::PageLoading { window: window_id });
            }
            wry::PageLoadEvent::Finished => {
                if loads.finish() {
                    let _ = load_proxy.send_event(UiEvent::Page {
                        window: window_id,
                        event: WebEvent::DidFinishLoad { url },
                    });
                }
            }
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
                Ok(request) if request.method == web::DOM_READY_METHOD => {
                    let _ = proxy.send_event(UiEvent::Page {
                        window: window_id,
                        event: WebEvent::DomReady,
                    });
                }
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
    // After the bridge, so that the preload can use `window.ferron`.
    if let Some(script) = preload {
        builder = builder.with_initialization_script(script);
    }
    if !shared {
        builder = builder.with_custom_protocol("ferron".into(), move |_id, request| {
            protocol_response(
                &root,
                &html,
                &csp,
                request.method().as_str(),
                &request.uri().to_string(),
            )
        });
    }
    builder = protocol::register(builder, &web.start_url, &registered);
    builder = web
        .session
        .apply(builder, key, preferences, !shared, ambiguous)
        .map_err(crate::error::Error::Window)?;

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
    session::keep_context(context);
    #[cfg(windows)]
    session::watch_permissions(&webview, key).map_err(crate::error::Error::Window)?;
    Ok(WindowEntry {
        key,
        maximized: Cell::new(window.is_maximized()),
        focused: Cell::new(false),
        prevent_close: Cell::new(false),
        parent: config.parent,
        modal: config.modal,
        renderer: false,
        dirty: Cell::new(false),
        state: None,
        zoom: Cell::new(1.0),
        devtools: config.devtools,
        kiosk: config.kiosk,
        fullscreenable: config.fullscreenable,
        window,
        webview,
    })
}

pub(super) fn load_icon(path: &Path) -> crate::error::Result<Icon> {
    let image =
        crate::bundle::load_rgba(path).map_err(|source| crate::error::Error::IconParse {
            path: path.to_path_buf(),
            source,
        })?;
    Icon::from_rgba(image.data, image.width, image.height).map_err(|source| {
        crate::error::Error::IconDecode {
            path: path.to_path_buf(),
            source,
        }
    })
}
