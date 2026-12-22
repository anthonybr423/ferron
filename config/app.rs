use std::{
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
};

use serde_json::Value;
use tao::event_loop::EventLoopProxy;

use crate::{AppConfig, BrowserWindow, Runtime, Server, ipc::UiEvent};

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
    is_ready, on_before_quit, on_second_instance, on_will_quit, on_window_all_closed,
    request_single_instance_lock,
};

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
