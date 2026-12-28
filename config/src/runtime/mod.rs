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

mod bridge;
mod create;
mod requests;
mod state;
#[cfg(test)]
mod tests;

use bridge::*;
use create::*;
use requests::*;
use state::*;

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

fn shutdown(server: &Option<Server>) {
    if let Some(server) = server {
        server.shutdown();
    }
}
