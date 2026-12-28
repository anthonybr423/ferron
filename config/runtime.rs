use std::{
    cell::Cell,
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use serde_json::{Value, json};
use tao::{
    dpi::{LogicalPosition, LogicalSize, PhysicalSize, Size},
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy, EventLoopWindowTarget},
    window::{Icon, Window, WindowBuilder, WindowId},
};
use wry::{WebView, WebViewBuilder};

#[cfg(target_os = "macos")]
use crate::config::TitleBarStyle;
use crate::{
    config::{AppConfig, DEFAULT_METHODS, SecurityConfig, WindowConfig},
    ipc::{
        IpcRequest, IpcResponse, UiEvent, deliver, dispatch, emit_script, is_registered, run_dialog,
    },
    menu::{NativeHandles, NativeUi, context_menu_script},
    native_window::{self, WindowCommand},
    notification::Notification,
    protocol,
    server::{self, Server},
    session::{self, Session},
    system,
    web::{self, WebEvent},
    windows::{
        self, Bounds, BoundsPatch, ProgressMode, SavedState, WindowEvent as AppWindowEvent,
        WindowInfo,
    },
};

#[cfg(windows)]
const START_URL: &str = "http://ferron.localhost/";
#[cfg(not(windows))]
const START_URL: &str = "ferron://app/";

struct WindowEntry {
    /// Public id, sequential from 1.
    key: u32,
    window: Window,
    webview: WebView,
    focused: Cell<bool>,
    maximized: Cell<bool>,
    /// Set by `window.setPreventClose`; cleared when a page loads.
    prevent_close: Cell<bool>,
    parent: Option<u32>,
    modal: bool,
    /// Opened by a page, through `window.open` in either form.
    renderer: bool,
    /// Moved or resized since the geometry was last tracked.
    dirty: Cell<bool>,
    /// File and last normal geometry, when `persist_state` is on.
    state: Option<(PathBuf, Cell<SavedState>)>,
    zoom: Cell<f64>,
    devtools: bool,
    kiosk: bool,
    fullscreenable: bool,
}

type Windows = HashMap<WindowId, WindowEntry>;

/// Settings shared by every window created by the runtime.
#[derive(Clone)]
struct Web {
    start_url: String,
    origin: Option<String>,
    root: PathBuf,
    html: PathBuf,
    csp: String,
    context_menu: bool,
    session: Session,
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
            session: Session {
                identifier: self.config.identifier.clone(),
                config: self.config.session.clone(),
            },
        };
        web.session
            .validate()
            .map_err(crate::error::Error::Window)?;

        web::set_base(web.root.clone(), web.start_url.clone());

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
        #[cfg(windows)]
        watch_foreground();
        let mut next_key = 1;
        let mut first_config = self.config.window.clone();
        let mut state_file = None;
        if first_config.persist_state {
            match crate::native::resolve_path(&self.config.identifier, "userData") {
                Ok(folder) => {
                    let file = folder.join("window-state.json");
                    if let Some(state) = SavedState::load(&file) {
                        let screens: Vec<_> =
                            event_loop.available_monitors().map(screen_bounds).collect();
                        state.apply(&mut first_config, &screens);
                    }
                    state_file = Some(file);
                }
                Err(_) => eprintln!("Window state cannot be saved for this identifier"),
            }
        }
        let mut first = create_window(
            next_key,
            &event_loop,
            &proxy,
            &icon,
            &first_config,
            &default_title,
            &web,
            &windows,
            None,
        )?;
        first.state = state_file.map(|file| {
            let state = SavedState {
                x: first_config.x,
                y: first_config.y,
                width: first_config.width,
                height: first_config.height,
                maximized: first_config.maximized,
            };
            (file, Cell::new(state))
        });
        track_state(&first);
        let native = self.native.install(&first.window, &proxy)?;
        windows.insert(first.window.id(), first);
        publish(&windows);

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
                    if close_window(&mut windows, window_id)
                        && windows.is_empty()
                        && crate::lifecycle::window_all_closed()
                        && quit_app(&server, &windows)
                    {
                        *control_flow = ControlFlow::Exit;
                    }
                }
                Event::WindowEvent {
                    event: WindowEvent::Resized(_),
                    window_id,
                    ..
                } => {
                    if let Some(entry) = windows.get(&window_id)
                        && !entry.window.is_minimized()
                    {
                        entry.dirty.set(true);
                        publish(&windows);
                        let size = entry
                            .window
                            .outer_size()
                            .to_logical::<u32>(entry.window.scale_factor());
                        fire(
                            entry,
                            AppWindowEvent::Resize {
                                width: size.width,
                                height: size.height,
                            },
                        );
                        let now = entry.window.is_maximized();
                        let before = entry.maximized.replace(now);
                        if let Some(event) = AppWindowEvent::maximize_change(before, now) {
                            fire(entry, event);
                        }
                    }
                }
                Event::WindowEvent {
                    event: WindowEvent::Moved(_),
                    window_id,
                    ..
                } => {
                    if let Some(entry) = windows.get(&window_id)
                        && !entry.window.is_minimized()
                        && let Some(bounds) = bounds_of(&entry.window)
                    {
                        entry.dirty.set(true);
                        publish(&windows);
                        fire(
                            entry,
                            AppWindowEvent::Move {
                                x: bounds.x,
                                y: bounds.y,
                            },
                        );
                    }
                }
                // On Windows the webview takes keyboard focus from its parent,
                // so tao's focus events do not follow the window.
                #[cfg(not(windows))]
                Event::WindowEvent {
                    event: WindowEvent::Focused(focused),
                    window_id,
                    ..
                } => {
                    if let Some(entry) = windows.get(&window_id) {
                        set_focused(entry, focused);
                        publish(&windows);
                    }
                }
                #[cfg(windows)]
                Event::UserEvent(UiEvent::ForegroundChanged) => {
                    for entry in windows.values() {
                        set_focused(entry, is_foreground(&entry.window));
                    }
                    publish(&windows);
                }
                Event::MainEventsCleared => {
                    windows.values().for_each(flush_state);
                    publish(&windows);
                }
                Event::UserEvent(UiEvent::PageLoading { window }) => {
                    if let Some(entry) = windows.get(&window) {
                        entry.prevent_close.set(false);
                    }
                }
                Event::UserEvent(UiEvent::Web { window, command }) => {
                    if let Some(entry) = windows.values().find(|entry| entry.key == window) {
                        web::run(&entry.webview, &entry.zoom, entry.devtools, command);
                    }
                }
                Event::UserEvent(UiEvent::Page { window, event }) => {
                    let Some(entry) = windows.get(&window) else {
                        return;
                    };
                    let key = entry.key;
                    web::notify(key, &event);
                    let _ = entry
                        .webview
                        .evaluate_script(&emit_script(event.name(), &event.payload(key)));
                    // The browser's own popup was denied; open an app window instead,
                    // under the same permission as the `window.open` method.
                    if let WebEvent::NewWindow { url } = &event
                        && security.is_allowed("window.open")
                        && web::is_app_url(url, web.origin.as_deref())
                        && window_allowed(key, url)
                    {
                        next_key += 1;
                        let mut config = base_window.clone();
                        let opened = windows::restrict_renderer_window(
                            &mut config,
                            renderer_windows(&windows),
                        )
                        .and_then(|()| {
                            create_window(
                                next_key,
                                target,
                                &proxy,
                                &icon,
                                &config,
                                &default_title,
                                &web,
                                &windows,
                                Some(url),
                            )
                            .map_err(|error| error.to_string())
                        });
                        match opened {
                            Ok(mut entry) => {
                                entry.renderer = true;
                                windows.insert(entry.window.id(), entry);
                                sync_modals(&windows);
                                publish(&windows);
                            }
                            Err(error) => eprintln!("Could not open the window: {error}"),
                        }
                    }
                }
                Event::UserEvent(UiEvent::EmitTo {
                    window,
                    event,
                    payload,
                }) => {
                    if let Some(entry) = windows.values().find(|entry| entry.key == window) {
                        let _ = entry
                            .webview
                            .evaluate_script(&emit_script(&event, &payload));
                    }
                }
                Event::UserEvent(UiEvent::Window { window, command }) => {
                    if let Some(entry) = windows.values().find(|entry| entry.key == window) {
                        run_window_command(entry, command);
                    }
                }
                Event::UserEvent(UiEvent::SetBounds { window, bounds }) => {
                    if let Some(entry) = windows.values().find(|entry| entry.key == window)
                        && let Err(message) = apply_bounds(&entry.window, bounds.into())
                    {
                        eprintln!("Could not set window bounds: {message}");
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
                Event::UserEvent(UiEvent::Menu { id }) => {
                    native.dispatch_menu(&id);
                    let detail = json!({ "id": id });
                    for entry in windows.values() {
                        emit(&entry.webview, "ferron:menu", &detail);
                    }
                }
                Event::UserEvent(UiEvent::Tray { event }) => {
                    native.dispatch_tray(event);
                    let detail = json!({ "event": event });
                    for entry in windows.values() {
                        emit(&entry.webview, "ferron:tray", &detail);
                    }
                }
                Event::UserEvent(UiEvent::Respond {
                    window: id,
                    response,
                }) => {
                    if let Some(entry) = windows.get(&id) {
                        respond(&entry.webview, response);
                    }
                }
                Event::UserEvent(UiEvent::Request {
                    window: id,
                    request,
                }) => {
                    // `ferron.send` has no id and gets no answer.
                    if request.id.is_empty() {
                        if let Some(entry) = windows.get(&id)
                            && security.is_allowed(&request.method)
                        {
                            deliver(entry.key, &request.method, request.params);
                        }
                        return;
                    }
                    if !is_permitted(
                        &security,
                        &request.method,
                        web.context_menu,
                        is_registered(&request.method),
                    ) {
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
                    let Some(sender) = windows.get(&id).map(|entry| entry.key) else {
                        return;
                    };
                    let reply = proxy.clone();
                    let reply = move |response| {
                        let _ = reply.send_event(UiEvent::Respond {
                            window: id,
                            response,
                        });
                    };
                    if dispatch(&request, sender, reply.clone()) {
                        return;
                    }
                    // Dialogs block their thread. Elsewhere than Windows they
                    // must stay on the UI thread.
                    if cfg!(windows) && request.method.starts_with("dialog.") {
                        run_dialog(identifier.clone(), request, reply);
                        return;
                    }
                    if request.method == "window.close" {
                        if let Some(entry) = windows.get(&id) {
                            respond(
                                &entry.webview,
                                IpcResponse::success(request.id.clone(), Value::Null),
                            );
                        }
                        if close_window(&mut windows, id)
                            && windows.is_empty()
                            && crate::lifecycle::window_all_closed()
                            && quit_app(&server, &windows)
                        {
                            *control_flow = ControlFlow::Exit;
                        }
                        return;
                    }
                    let response = if request.method == "window.open" {
                        let caller = windows.get(&id).map(|entry| entry.key);
                        match merge_window_config(&base_window, &request.params, caller).and_then(
                            |mut config| {
                                windows::restrict_renderer_window(
                                    &mut config,
                                    renderer_windows(&windows),
                                )?;
                                if !request.params["page"].is_null()
                                    && let Some(page) = &config.page
                                {
                                    let url = web::page_url(&web.root, &web.start_url, page)?;
                                    if !caller.is_some_and(|key| window_allowed(key, &url)) {
                                        return Err("the application refused the window".into());
                                    }
                                }
                                next_key += 1;
                                create_window(
                                    next_key,
                                    target,
                                    &proxy,
                                    &icon,
                                    &config,
                                    &default_title,
                                    &web,
                                    &windows,
                                    None,
                                )
                                .map_err(|error| error.to_string())
                            },
                        ) {
                            Ok(mut entry) => {
                                entry.renderer = true;
                                let new_id = entry.key.to_string();
                                windows.insert(entry.window.id(), entry);
                                sync_modals(&windows);
                                publish(&windows);
                                IpcResponse::success(request.id.clone(), json!(new_id))
                            }
                            Err(message) => IpcResponse::failure(
                                request.id.clone(),
                                "window_open_failed",
                                message,
                            ),
                        }
                    } else if let Some(response) = window_request(&windows, id, &request) {
                        response
                    } else if let Some(response) = windows
                        .get(&id)
                        .and_then(|entry| web::request(&entry.webview, &entry.zoom, &request))
                    {
                        response
                    } else if let Some(entry) = windows.get(&id) {
                        handle_request(
                            entry,
                            &request,
                            &app_info,
                            server.as_ref(),
                            &identifier,
                            &native,
                            &web.root,
                        )
                    } else {
                        return;
                    };
                    // A modal that was hidden or shown releases or blocks its parent.
                    if matches!(request.method.as_str(), "window.hide" | "window.show") {
                        sync_modals(&windows);
                    }
                    if let Some(entry) = windows.get(&id) {
                        respond(&entry.webview, response);
                    }
                }
                _ => {}
            }
        });
    }
}

fn run_window_command(entry: &WindowEntry, command: WindowCommand) {
    let result = match command {
        WindowCommand::Fullscreen(value) => {
            native_window::set_fullscreen(&entry.window, entry.kiosk, entry.fullscreenable, value)
                .map_err(String::from)
        }
        WindowCommand::Opacity(value) => native_window::set_opacity(&entry.window, value),
        WindowCommand::Movable(value) => native_window::set_movable(&entry.window, value),
    };
    if let Err(message) = result {
        eprintln!("Could not change the window: {message}");
    }
}

/// Runs the quit sequence; false means a `before-quit` callback cancelled it.
fn quit_app(server: &Option<Server>, windows: &Windows) -> bool {
    for entry in windows.values() {
        let _ = entry
            .webview
            .evaluate_script(&emit_script("before-quit", &Value::Null));
    }
    if !crate::lifecycle::begin_quit() {
        return false;
    }
    for entry in windows.values() {
        let _ = entry
            .webview
            .evaluate_script(&emit_script("will-quit", &Value::Null));
    }
    windows.values().for_each(save_state);
    shutdown(server);
    crate::lifecycle::finish_quit();
    true
}

fn info(entry: &WindowEntry) -> WindowInfo {
    let window = &entry.window;
    WindowInfo {
        id: entry.key,
        title: window.title(),
        focused: entry.focused.get(),
        visible: window.is_visible(),
        maximized: window.is_maximized(),
        bounds: bounds_of(window),
    }
}

fn publish(windows: &Windows) {
    windows::publish(windows.values().map(info).collect());
}

/// Delivers a window event to the Rust listeners and to that window's page.
fn fire(entry: &WindowEntry, event: AppWindowEvent) {
    windows::notify(entry.key, event);
    let _ = entry
        .webview
        .evaluate_script(&emit_script(event.name(), &event.payload(entry.key)));
}

fn set_focused(entry: &WindowEntry, focused: bool) {
    if entry.focused.replace(focused) != focused {
        fire(
            entry,
            if focused {
                AppWindowEvent::Focus
            } else {
                AppWindowEvent::Blur
            },
        );
    }
}

/// Emits `close` and closes the window unless the page or Rust refused.
fn close_window(windows: &mut Windows, id: WindowId) -> bool {
    let Some(entry) = windows.get(&id) else {
        return false;
    };
    let payload = json!({ "id": entry.key.to_string() });
    let _ = entry
        .webview
        .evaluate_script(&emit_script("close", &payload));
    // Rust callbacks run even when the page already refused.
    if !windows::close_allowed(entry.key) || entry.prevent_close.get() {
        return false;
    }
    let (key, parent) = (entry.key, entry.parent);
    // Owned windows go with their owner, deepest first, without being asked.
    let links: Vec<_> = windows.values().map(|e| (e.key, e.parent)).collect();
    let mut closing = windows::descendants(&links, key);
    closing.reverse();
    closing.push(key);
    // Re-enable the parent before destroying, so that it can take the focus.
    set_enabled_except(windows, &closing);
    for key in closing {
        let found = windows.iter().find(|(_, entry)| entry.key == key);
        if let Some(id) = found.map(|(id, _)| *id)
            && let Some(entry) = windows.remove(&id)
        {
            save_state(&entry);
        }
    }
    if let Some(entry) = windows.values().find(|entry| Some(entry.key) == parent) {
        entry.window.set_focus();
    }
    publish(windows);
    true
}

fn renderer_windows(windows: &Windows) -> usize {
    windows.values().filter(|entry| entry.renderer).count()
}

/// The Rust guards for a page opening another window on `url`.
fn window_allowed(caller: u32, url: &str) -> bool {
    web::new_window_allowed(caller, url) && web::navigation_allowed(caller, url)
}

/// Disables every window that has a visible modal child.
fn sync_modals(windows: &Windows) {
    set_enabled_except(windows, &[]);
}

/// Like [`sync_modals`], ignoring the windows about to close.
fn set_enabled_except(windows: &Windows, closing: &[u32]) {
    #[cfg(windows)]
    for entry in windows.values() {
        use tao::platform::windows::WindowExtWindows;
        let blocked = windows.values().any(|child| {
            child.modal
                && child.parent == Some(entry.key)
                && !closing.contains(&child.key)
                && child.window.is_visible()
        });
        entry.window.set_enable(!blocked);
    }
    #[cfg(not(windows))]
    let _ = (windows, closing);
}

/// Remembers the geometry while the window is in its normal state.
fn track_state(entry: &WindowEntry) {
    let Some((_, state)) = &entry.state else {
        return;
    };
    let window = &entry.window;
    if window.is_minimized() || window.is_maximized() || window.fullscreen().is_some() {
        return;
    }
    // The window styles change before tao's own flags do.
    #[cfg(windows)]
    {
        use tao::platform::windows::WindowExtWindows;
        // SAFETY: the handle belongs to a live window.
        if unsafe { IsZoomed(window.hwnd()) != 0 || IsIconic(window.hwnd()) != 0 } {
            return;
        }
    }
    let size = window.inner_size().to_logical::<u32>(window.scale_factor());
    let position = bounds_of(window);
    let old = state.get();
    state.set(SavedState {
        x: position.map(|bounds| bounds.x).or(old.x),
        y: position.map(|bounds| bounds.y).or(old.y),
        width: size.width,
        height: size.height,
        maximized: false,
    });
}

fn flush_state(entry: &WindowEntry) {
    if entry.dirty.replace(false) {
        track_state(entry);
    }
}

fn save_state(entry: &WindowEntry) {
    flush_state(entry);
    if let Some((file, state)) = &entry.state {
        let mut state = state.get();
        state.maximized = entry.window.is_maximized();
        if let Err(error) = state.save(file) {
            eprintln!("Could not save the window state: {error}");
        }
    }
}

fn screen_bounds(monitor: tao::monitor::MonitorHandle) -> Bounds {
    let scale = monitor.scale_factor();
    let position = monitor.position().to_logical::<i32>(scale);
    let size = monitor.size().to_logical::<u32>(scale);
    Bounds {
        x: position.x,
        y: position.y,
        width: size.width,
        height: size.height,
    }
}

fn bounds_of(window: &Window) -> Option<Bounds> {
    let scale = window.scale_factor();
    let position = window.outer_position().ok()?.to_logical::<i32>(scale);
    let size = window.outer_size().to_logical::<u32>(scale);
    Some(Bounds {
        x: position.x,
        y: position.y,
        width: size.width,
        height: size.height,
    })
}

fn apply_bounds(window: &Window, patch: BoundsPatch) -> Result<(), String> {
    let scale = window.scale_factor();
    if patch.width.is_some() || patch.height.is_some() {
        let (outer, inner) = (window.outer_size(), window.inner_size());
        // Bounds include the frame, but only the inner size can be set. Physical
        // pixels avoid rounding the frame twice on scaled displays.
        let dimension = |wanted: Option<u32>, outer: u32, inner: u32| match wanted {
            Some(wanted) => ((f64::from(wanted) * scale).round() as u32)
                .saturating_sub(outer.saturating_sub(inner))
                .max(1),
            None => inner,
        };
        window.set_inner_size(PhysicalSize::new(
            dimension(patch.width, outer.width, inner.width),
            dimension(patch.height, outer.height, inner.height),
        ));
    }
    if patch.x.is_some() || patch.y.is_some() {
        let current = window
            .outer_position()
            .map_err(|error| error.to_string())?
            .to_logical::<i32>(scale);
        window.set_outer_position(LogicalPosition::new(
            patch.x.unwrap_or(current.x),
            patch.y.unwrap_or(current.y),
        ));
    }
    Ok(())
}

/// The methods that need the whole window list. `None` for any other method.
fn window_request(
    windows: &Windows,
    caller: WindowId,
    request: &IpcRequest,
) -> Option<IpcResponse> {
    let method = request.method.as_str();
    if !matches!(
        method,
        "window.getAll"
            | "window.fromId"
            | "window.getBounds"
            | "window.setBounds"
            | "window.setPreventClose"
    ) {
        return None;
    }
    let current = windows.get(&caller)?;
    let id = request.id.clone();
    let params = &request.params;
    let invalid = |message: String| IpcResponse::failure(id.clone(), "invalid_params", message);
    let target = match windows::parse_id(params) {
        Ok(target) => target,
        Err(message) => return Some(invalid(message.into())),
    };
    let found = match target {
        Some(key) => windows.values().find(|entry| entry.key == key),
        None => Some(current),
    };
    Some(match method {
        "window.getAll" => {
            let mut list: Vec<_> = windows.values().map(info).collect();
            list.sort_by_key(|window| window.id);
            let list: Vec<_> = list.iter().map(WindowInfo::to_json).collect();
            IpcResponse::success(id, json!(list))
        }
        "window.fromId" => match target {
            Some(_) => {
                IpcResponse::success(id, found.map_or(Value::Null, |entry| info(entry).to_json()))
            }
            None => invalid("`id` is required".into()),
        },
        "window.setPreventClose" => match params["value"].as_bool() {
            // Only for the calling window: a page cannot pin another one.
            Some(value) => {
                current.prevent_close.set(value);
                IpcResponse::success(id, Value::Null)
            }
            None => invalid("`value` must be a boolean".into()),
        },
        _ => {
            let Some(entry) = found else {
                return Some(invalid("no window with that `id`".into()));
            };
            if method == "window.getBounds" {
                match bounds_of(&entry.window) {
                    Some(bounds) => IpcResponse::success(id, json!(bounds)),
                    None => IpcResponse::failure(id, "native_error", "window position unavailable"),
                }
            } else {
                let parsed = BoundsPatch::parse(params)
                    .and_then(|patch| check_modal_bounds(entry, patch).map(|()| patch));
                match parsed {
                    Ok(patch) => match apply_bounds(&entry.window, patch) {
                        Ok(()) => IpcResponse::success(id, Value::Null),
                        Err(message) => IpcResponse::failure(id, "native_error", message),
                    },
                    Err(message) => invalid(message),
                }
            }
        }
    })
}

/// A modal opened by a page cannot be shrunk or moved out of sight.
fn check_modal_bounds(entry: &WindowEntry, patch: BoundsPatch) -> Result<(), String> {
    if !(entry.renderer && entry.modal) {
        return Ok(());
    }
    let current = bounds_of(&entry.window).ok_or("window position unavailable")?;
    let width = patch.width.unwrap_or(current.width);
    let height = patch.height.unwrap_or(current.height);
    let screens: Vec<_> = entry
        .window
        .available_monitors()
        .map(screen_bounds)
        .collect();
    let visible = windows::title_bar_visible(
        patch.x.unwrap_or(current.x),
        patch.y.unwrap_or(current.y),
        width,
        &screens,
    );
    (windows::modal_size_ok(width, height) && visible)
        .then_some(())
        .ok_or_else(|| "a modal window must stay visible and not too small".into())
}

#[cfg(windows)]
#[link(name = "user32")]
unsafe extern "system" {
    fn GetForegroundWindow() -> isize;
    fn IsZoomed(window: isize) -> i32;
    fn IsIconic(window: isize) -> i32;
    fn SetWinEventHook(
        event_min: u32,
        event_max: u32,
        module: isize,
        callback: unsafe extern "system" fn(isize, u32, isize, i32, i32, u32, u32),
        process: u32,
        thread: u32,
        flags: u32,
    ) -> isize;
}

#[cfg(windows)]
unsafe extern "system" fn foreground_changed(
    _: isize,
    _: u32,
    _: isize,
    _: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    crate::app::notify_foreground_changed();
}

/// Reports `EVENT_SYSTEM_FOREGROUND` through this thread's message loop. The
/// hook lasts as long as the process.
#[cfg(windows)]
fn watch_foreground() {
    const EVENT_SYSTEM_FOREGROUND: u32 = 3;
    // SAFETY: the callback is a static function, and the out-of-context flag (0)
    // needs no module handle.
    let hook = unsafe {
        SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            0,
            foreground_changed,
            0,
            0,
            0,
        )
    };
    if hook == 0 {
        eprintln!("Window focus events are unavailable");
    }
}

#[cfg(windows)]
fn is_foreground(window: &Window) -> bool {
    use tao::platform::windows::WindowExtWindows;
    // SAFETY: takes no arguments and only returns a handle.
    window.hwnd() == unsafe { GetForegroundWindow() }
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
    root: &Path,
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
        "window.setSize" => match parse_size(params).filter(|(width, height)| {
            !(entry.renderer && entry.modal) || windows::modal_size_ok(*width, *height)
        }) {
            Some((width, height)) => {
                window.set_inner_size(LogicalSize::new(width, height));
                IpcResponse::success(id, Value::Null)
            }
            None => IpcResponse::failure(
                id,
                "invalid_params",
                "`width` and `height` are required (a modal cannot be tiny)",
            ),
        },
        "window.setFullScreen" => match params["value"].as_bool() {
            Some(value) => match native_window::set_fullscreen(
                window,
                entry.kiosk,
                entry.fullscreenable,
                value,
            ) {
                Ok(()) => IpcResponse::success(id, Value::Null),
                Err(message) => IpcResponse::failure(id, "unsupported", message),
            },
            None => IpcResponse::failure(id, "invalid_params", "`value` must be a boolean"),
        },
        "window.isFullScreen" => IpcResponse::success(id, json!(window.fullscreen().is_some())),
        "window.center" => {
            center_window(window);
            IpcResponse::success(id, Value::Null)
        }
        "window.setProgressBar" => match windows::parse_progress(params) {
            Ok((mode, percent)) => match set_progress(window, mode, percent) {
                Ok(()) => IpcResponse::success(id, Value::Null),
                Err(message) => IpcResponse::failure(id, "unsupported", message),
            },
            Err(message) => IpcResponse::failure(id, "invalid_params", message),
        },
        "window.setOverlayIcon" => {
            let icon = match &params["icon"] {
                Value::Null => Ok(None),
                value => value
                    .as_str()
                    .ok_or_else(|| "`icon` must be a path or null".to_string())
                    .and_then(|path| windows::app_icon_path(root, path))
                    .and_then(|path| load_icon(&path).map_err(|error| error.to_string()))
                    .map(Some),
            };
            match icon {
                #[cfg(windows)]
                Ok(icon) => {
                    use tao::platform::windows::WindowExtWindows;
                    window.set_overlay_icon(icon.as_ref());
                    IpcResponse::success(id, Value::Null)
                }
                #[cfg(not(windows))]
                Ok(_) => IpcResponse::failure(id, "unsupported", "overlay icons are Windows only"),
                Err(message) => IpcResponse::failure(id, "invalid_params", message),
            }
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

/// The allowlist, plus the built-in `menu.context` (called by the runtime's
/// right-click script) when the app declared a context menu and kept the default
/// allowlist. A customized list, or an app handler under that name, is not widened.
fn is_permitted(
    security: &SecurityConfig,
    method: &str,
    has_context_menu: bool,
    has_app_handler: bool,
) -> bool {
    security.is_allowed(method)
        || (method == "menu.context"
            && has_context_menu
            && !has_app_handler
            && security.allowed_methods == DEFAULT_METHODS)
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

#[cfg(any(windows, target_os = "macos"))]
fn set_progress(window: &Window, mode: ProgressMode, percent: u64) -> Result<(), &'static str> {
    use tao::window::{ProgressBarState, ProgressState};
    window.set_progress_bar(ProgressBarState {
        state: Some(match mode {
            ProgressMode::Remove => ProgressState::None,
            ProgressMode::Normal => ProgressState::Normal,
            ProgressMode::Indeterminate => ProgressState::Indeterminate,
            ProgressMode::Paused => ProgressState::Paused,
            ProgressMode::Error => ProgressState::Error,
        }),
        progress: (mode != ProgressMode::Remove).then_some(percent),
        desktop_filename: None,
    });
    Ok(())
}

// Linux needs a Unity launcher and the installed `.desktop` file name.
#[cfg(not(any(windows, target_os = "macos")))]
fn set_progress(_: &Window, _: ProgressMode, _: u64) -> Result<(), &'static str> {
    Err("the progress bar is not supported on this platform")
}

/// Options a page cannot change: each would let it trap the user or debug itself.
const HOST_ONLY_OPTIONS: [&str; 9] = [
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
fn merge_window_config(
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

#[allow(clippy::too_many_arguments)]
fn create_window(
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

fn emit(webview: &WebView, name: &str, detail: &Value) {
    let _ = webview.evaluate_script(&format!(
        "window.dispatchEvent(new CustomEvent({}, {{ detail: {detail} }}));",
        serde_json::to_string(name).unwrap_or_default()
    ));
}

fn load_icon(path: &Path) -> crate::error::Result<Icon> {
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
  const send = (channel, params = {{}}) => {{
    if (typeof channel !== 'string' || !channel) {{
      throw new TypeError('An IPC channel name is required');
    }}
    window.ipc.postMessage(JSON.stringify({{ id: '', method: channel, params }}));
  }};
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
    value: Object.freeze({{ invoke, send, on, off, platform: {} }}),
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
        assert!(script.contains("invoke, send, on, off, platform"));
        assert!(script.contains(std::env::consts::OS));
    }

    #[test]
    fn context_menu_is_permitted_only_when_declared() {
        let security = SecurityConfig::default();
        assert!(is_permitted(&security, "menu.context", true, false));
        assert!(!is_permitted(&security, "menu.context", false, false));
        assert!(!is_permitted(&security, "shell.openExternal", true, false));
    }

    #[test]
    fn context_menu_respects_custom_allowlist_and_app_handler() {
        let mut security = SecurityConfig::default();
        assert!(!is_permitted(&security, "menu.context", true, true));
        security.allowed_methods = vec!["app.info".into()];
        assert!(!is_permitted(&security, "menu.context", true, false));
        security.allowed_methods.push("menu.context".into());
        assert!(is_permitted(&security, "menu.context", true, true));
    }

    #[test]
    fn new_window_methods_are_opt_in() {
        let security = SecurityConfig::default();
        for method in [
            "window.getAll",
            "window.fromId",
            "window.getBounds",
            "window.setBounds",
            "window.setPreventClose",
            "window.setProgressBar",
            "window.setOverlayIcon",
            "window.setFullScreen",
            "window.isFullScreen",
        ] {
            assert!(!is_permitted(&security, method, true, false), "{method}");
        }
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
            None,
        )
        .unwrap();
        assert_eq!(merged.width, 300);
        assert!(!merged.frame);
        assert_eq!(merged.title.as_deref(), Some("Aux"));
        assert_eq!(merged.height, base.height);
        assert!(merge_window_config(&base, &json!({"width": "wide"}), None).is_err());
    }

    #[test]
    fn open_options_cannot_enable_devtools() {
        let base = WindowConfig {
            devtools: false,
            ..WindowConfig::default()
        };
        let merged = merge_window_config(&base, &json!({"devtools": true}), None).unwrap();
        assert!(!merged.devtools);
    }

    #[test]
    fn open_options_cannot_gain_host_powers() {
        let base = WindowConfig::default();
        let merged = merge_window_config(
            &base,
            &json!({"closable": false, "focusable": false, "persist_state": true,
                "kiosk": true, "opacity": 0, "movable": false, "fullscreenable": false}),
            Some(2),
        )
        .unwrap();
        assert!(merged.closable && merged.focusable && !merged.persist_state);
        assert!(!merged.kiosk && merged.movable && merged.fullscreenable);
        assert_eq!(merged.opacity, None);
        let params = json!({"preferences": {"preload": "x.js", "partition": "other"}});
        let merged = merge_window_config(&base, &params, Some(2)).unwrap();
        assert!(merged.preferences.preload.is_none() && merged.preferences.partition.is_none());
        for unknown in ["titleBarOverlay", "vibrancy"] {
            let params = json!({ unknown: true });
            assert!(
                merge_window_config(&base, &params, Some(2)).is_err(),
                "{unknown}"
            );
        }
    }

    #[test]
    fn open_parent_is_limited_to_the_caller() {
        let base = WindowConfig::default();
        let open = |parent: Value| {
            merge_window_config(&base, &json!({ "parent": parent, "modal": true }), Some(2))
        };
        assert_eq!(open(json!("2")).unwrap().parent, Some(2));
        assert_eq!(open(json!(2)).unwrap().parent, Some(2));
        assert!(open(json!("1")).is_err());
        assert!(open(json!("x")).is_err());
    }

    #[test]
    fn typed_window_options_exist_in_the_config() {
        let types = include_str!("../template/ferron.d.ts").replace('\r', "");
        let body = types
            .split_once("interface FerronWindowOptions {\n")
            .and_then(|(_, rest)| rest.split_once("\n}"))
            .unwrap()
            .0;
        let known = serde_json::to_value(WindowConfig::default()).unwrap();
        let names: Vec<_> = body
            .lines()
            .filter_map(|line| line.trim().split_once("?:"))
            .map(|(name, _)| name)
            .collect();
        assert!(names.contains(&"always_on_top"));
        for name in names {
            assert!(known.get(name).is_some(), "{name}");
        }
    }

    #[test]
    fn navigation_is_limited_to_the_app_origin() {
        let allowed = |url| web::is_app_url(url, None);
        assert!(allowed("ferron://app/index.html"));
        assert!(allowed("http://ferron.localhost/"));
        assert!(!allowed("http://127.0.0.1:3000/"));
        assert!(!allowed("https://evil.com/"));
        assert!(!allowed("ferron://app.evil.com/"));
        assert!(!allowed("http://ferron.localhost.evil.com/"));
        assert!(!allowed("http://ferron.localhost@evil.com/"));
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
