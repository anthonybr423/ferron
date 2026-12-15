use std::{
    path::{Path, PathBuf},
    sync::OnceLock,
};

use crate::{AppConfig, BrowserWindow, Runtime, Server};

static CONFIG: OnceLock<AppConfig> = OnceLock::new();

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
        .run() {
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
    executable_directory()
        .map(|directory| directory.join("icon.ico"))
        .filter(|path| path.is_file())
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("icon.ico"))
}

fn executable_directory() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(Path::to_path_buf))
}
