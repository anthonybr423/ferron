pub(crate) mod config;
pub(crate) mod lifecycle;
pub(crate) mod watch;

use std::{
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
};

use serde_json::Value;
use tao::event_loop::EventLoopProxy;

use crate::{
    AppConfig, BrowserWindow, Runtime, Server, ipc::UiEvent, native_window::WindowCommand,
    session::SessionCommand, web::WebCommand,
};

pub use crate::printing::{FindResult, Margins, PdfOptions, PrintOptions};

static CONFIG: OnceLock<AppConfig> = OnceLock::new();
static PROXY: Mutex<Option<EventLoopProxy<UiEvent>>> = Mutex::new(None);

/// Sends an event to the renderer (`window.ferron.on(event, cb)`).
/// Returns false when the app is not running yet.
pub fn emit(event: &str, payload: Value) -> bool {
    let proxy = PROXY.lock().ok().and_then(|guard| guard.clone());
    proxy.is_some_and(|proxy| {
        proxy
            .send_event(UiEvent::Emit {
                event: event.to_string(),
                payload,
            })
            .is_ok()
    })
}

pub use crate::lifecycle::{
    exit, is_ready, on_before_quit, on_second_instance, on_will_quit, on_window_all_closed,
    relaunch, relaunch_with_args, request_single_instance_lock,
};

pub use crate::windows::{
    Bounds, WindowEvent, WindowInfo, get_all_windows, on_window_close, on_window_event,
    window_from_id,
};

pub use crate::web::{WebEvent, on_new_window, on_web_event, on_will_navigate};

pub use crate::session::{
    Cookie, PermissionKind, on_download_done, on_permission_request, on_will_download,
};

/// Cookies of a window's session, all of them or those sent to `url`.
pub fn get_cookies(
    id: u32,
    url: Option<&str>,
    reply: impl FnOnce(Result<Vec<Cookie>, String>) + Send + 'static,
) -> bool {
    session_command(
        id,
        SessionCommand::Cookies {
            url: url.map(Into::into),
            reply: Box::new(reply),
        },
    )
}

pub fn set_cookie(
    id: u32,
    cookie: Cookie,
    reply: impl FnOnce(Result<(), String>) + Send + 'static,
) -> bool {
    session_command(
        id,
        SessionCommand::SetCookie {
            cookie,
            reply: Box::new(reply),
        },
    )
}

pub fn delete_cookie(
    id: u32,
    cookie: Cookie,
    reply: impl FnOnce(Result<(), String>) + Send + 'static,
) -> bool {
    session_command(
        id,
        SessionCommand::DeleteCookie {
            cookie,
            reply: Box::new(reply),
        },
    )
}

/// Removes cookies, cache and storage of the window's session.
pub fn clear_browsing_data(
    id: u32,
    reply: impl FnOnce(Result<(), String>) + Send + 'static,
) -> bool {
    session_command(
        id,
        SessionCommand::ClearBrowsingData {
            reply: Box::new(reply),
        },
    )
}

fn session_command(id: u32, session: SessionCommand) -> bool {
    command(id, WebCommand::Session(session))
}

/// The `version` of `package.json` when the app was built.
pub fn version() -> &'static str {
    env!("FERRON_APP_VERSION")
}

/// The `resources/` folder of the app, packaged with every file in it.
pub fn resources_path() -> PathBuf {
    project_root().join("resources")
}

/// Shows another page of the app folder in a window.
pub fn load_file(id: u32, page: &str) -> Result<(), String> {
    let url = crate::web::app_page_url(page)?;
    command(id, WebCommand::Load(url))
        .then_some(())
        .ok_or_else(|| "no window with that id".into())
}

/// Like [`load_file`] for a full URL, which must belong to the app.
pub fn load_url(id: u32, url: &str) -> bool {
    crate::web::is_running_app_url(url) && command(id, WebCommand::Load(url.into()))
}

pub fn go_back(id: u32) -> bool {
    command(id, WebCommand::GoBack)
}

pub fn go_forward(id: u32) -> bool {
    command(id, WebCommand::GoForward)
}

pub fn reload(id: u32) -> bool {
    command(id, WebCommand::Reload)
}

/// `factor` from 0.25 to 5; 1 is the normal size.
pub fn set_zoom_factor(id: u32, factor: f64) -> bool {
    crate::web::valid_zoom(factor) && command(id, WebCommand::SetZoom(factor))
}

/// Opens the print dialog.
pub fn print(id: u32) -> bool {
    command(id, WebCommand::Print)
}

/// Needs a debug build and the window's `devtools` option.
pub fn open_dev_tools(id: u32) -> bool {
    command(id, WebCommand::OpenDevTools)
}

/// Has no effect on Windows.
pub fn close_dev_tools(id: u32) -> bool {
    command(id, WebCommand::CloseDevTools)
}

/// Runs `code` in the page. `reply` receives the result as JSON, or why the
/// script could not be run, on the UI thread.
pub fn execute_javascript(
    id: u32,
    code: impl Into<String>,
    reply: impl FnOnce(Result<String, String>) + Send + 'static,
) -> bool {
    command(
        id,
        WebCommand::ExecuteJavaScript {
            code: code.into(),
            reply: Box::new(reply),
        },
    )
}

/// Adds a stylesheet to the current page.
pub fn insert_css(id: u32, css: impl Into<String>) -> bool {
    command(id, WebCommand::InsertCss(css.into()))
}

/// Selects the next match of `text`; `reply` receives whether there was one.
pub fn find_in_page(
    id: u32,
    text: impl Into<String>,
    forward: bool,
    reply: impl FnOnce(Result<bool, String>) + Send + 'static,
) -> bool {
    command(
        id,
        WebCommand::FindInPage {
            text: text.into(),
            forward,
            reply: Box::new(reply),
        },
    )
}

/// Saves the page as a PDF (Windows only). `path` must be absolute.
pub fn print_to_pdf(
    id: u32,
    path: impl Into<PathBuf>,
    reply: impl FnOnce(Result<(), String>) + Send + 'static,
) -> bool {
    print_to_pdf_with(id, path, PdfOptions::default(), reply)
}

/// [`print_to_pdf`] with a page layout. Returns false for invalid options.
pub fn print_to_pdf_with(
    id: u32,
    path: impl Into<PathBuf>,
    options: PdfOptions,
    reply: impl FnOnce(Result<(), String>) + Send + 'static,
) -> bool {
    let path = path.into();
    path.is_absolute()
        && options.validate().is_ok()
        && command(
            id,
            WebCommand::PrintToPdf {
                path,
                options,
                reply: Box::new(reply),
            },
        )
}

/// Prints without a dialog (Windows only). Returns false for invalid options.
pub fn print_silent(
    id: u32,
    options: PrintOptions,
    reply: impl FnOnce(Result<(), String>) + Send + 'static,
) -> bool {
    options.validate().is_ok()
        && command(
            id,
            WebCommand::PrintSilent {
                options,
                reply: Box::new(reply),
            },
        )
}

/// Highlights every match of `text` and counts them (Windows only).
/// Returns false for an empty text.
pub fn find_all_in_page(
    id: u32,
    text: impl Into<String>,
    match_case: bool,
    reply: impl FnOnce(Result<FindResult, String>) + Send + 'static,
) -> bool {
    let text = text.into();
    !text.is_empty()
        && !text.contains('\0')
        && command(
            id,
            WebCommand::FindAll {
                text,
                match_case,
                reply: Box::new(reply),
            },
        )
}

/// Moves to the next or previous match of [`find_all_in_page`].
pub fn find_next_in_page(
    id: u32,
    forward: bool,
    reply: impl FnOnce(Result<FindResult, String>) + Send + 'static,
) -> bool {
    command(
        id,
        WebCommand::FindStep {
            forward,
            reply: Box::new(reply),
        },
    )
}

/// Ends the search of [`find_all_in_page`] and removes its highlights.
pub fn stop_find_in_page(id: u32) -> bool {
    command(id, WebCommand::StopFind)
}

/// Enters or leaves full screen. A kiosk window cannot leave it, and a window
/// with `fullscreenable = false` cannot enter it.
pub fn set_fullscreen(id: u32, value: bool) -> bool {
    window_command(id, WindowCommand::Fullscreen(value))
}

/// From 0 to 1 (Windows only).
pub fn set_opacity(id: u32, value: f64) -> bool {
    crate::native_window::valid_opacity(value) && window_command(id, WindowCommand::Opacity(value))
}

/// Whether the user can drag the window (Windows only).
pub fn set_movable(id: u32, value: bool) -> bool {
    window_command(id, WindowCommand::Movable(value))
}

fn window_command(window: u32, command: WindowCommand) -> bool {
    window_from_id(window).is_some() && send(UiEvent::Window { window, command })
}

/// PNG of the visible part of the page (Windows only).
pub fn capture_page(id: u32, reply: impl FnOnce(Result<Vec<u8>, String>) + Send + 'static) -> bool {
    command(
        id,
        WebCommand::CapturePage {
            reply: Box::new(reply),
        },
    )
}

fn command(window: u32, command: WebCommand) -> bool {
    window_from_id(window).is_some() && send(UiEvent::Web { window, command })
}

/// Like [`emit`], but only to the window with this id.
/// Returns false when there is no such window.
pub fn emit_to(id: u32, event: &str, payload: Value) -> bool {
    window_from_id(id).is_some()
        && send(UiEvent::EmitTo {
            window: id,
            event: event.to_string(),
            payload,
        })
}

/// Moves and resizes a window. Returns false when there is no such window.
pub fn set_window_bounds(id: u32, bounds: Bounds) -> bool {
    window_from_id(id).is_some() && send(UiEvent::SetBounds { window: id, bounds })
}

fn send(event: UiEvent) -> bool {
    let proxy = PROXY.lock().ok().and_then(|guard| guard.clone());
    proxy.is_some_and(|proxy| proxy.send_event(event).is_ok())
}

#[cfg(windows)]
pub(crate) fn notify_foreground_changed() {
    send(UiEvent::ForegroundChanged);
}

/// Requests a quit; `on_before_quit` callbacks may cancel it.
pub fn quit() -> bool {
    let proxy = PROXY.lock().ok().and_then(|guard| guard.clone());
    proxy.is_some_and(|proxy| proxy.send_event(UiEvent::Quit).is_ok())
}

pub(crate) fn set_proxy(proxy: EventLoopProxy<UiEvent>) {
    if let Ok(mut guard) = PROXY.lock() {
        *guard = Some(proxy);
    }
}

pub fn when_ready(create_window: impl FnOnce() -> BrowserWindow) {
    let config = config_path()
        .map(AppConfig::load)
        .transpose()
        .unwrap_or_else(|error| panic!("{error}"))
        .unwrap_or_default();
    CONFIG.set(config).ok();

    let window = create_window();
    let server = window.config.server.enabled.then(|| {
        let server = Server::start(&window.config.server, &window.config.html)
            .unwrap_or_else(|error| panic!("{error}"));
        println!("Rust server running at {}", server.origin());
        server
    });
    println!("Serving HTML from {}", window.config.html.display());
    if let Err(error) = Runtime::new(window.config, server)
        .with_native(window.native)
        .run()
    {
        eprintln!("{error}");
        std::process::exit(1);
    }
}

pub(crate) fn current_config() -> AppConfig {
    CONFIG.get().cloned().unwrap_or_default()
}

pub(crate) fn project_root() -> PathBuf {
    executable_directory()
        .filter(|directory| directory.join("index.html").is_file())
        .unwrap_or_else(|| {
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .parent()
                .unwrap_or_else(|| Path::new("."))
                .to_path_buf()
        })
}

fn config_path() -> Option<PathBuf> {
    executable_directory()
        .map(|directory| directory.join("config.toml"))
        .filter(|path| path.is_file())
        .or_else(|| {
            let path = Path::new(env!("CARGO_MANIFEST_DIR"))
                .parent()
                .unwrap_or_else(|| Path::new("."))
                .join("config.toml");
            path.is_file().then_some(path)
        })
}

pub(crate) fn icon_path() -> PathBuf {
    let directory = executable_directory();
    ["icon.ico", "icon.png"]
        .into_iter()
        .filter_map(|name| directory.as_ref().map(|directory| directory.join(name)))
        .find(|path| path.is_file())
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("icon.ico"))
}

fn executable_directory() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(Path::to_path_buf))
}
