use std::{io, path::PathBuf};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("could not read configuration from {path}: {source}")]
    ConfigRead { path: PathBuf, source: io::Error },
    #[error("could not parse configuration: {0}")]
    ConfigParse(#[from] toml::de::Error),
    #[error("could not start the Rust server at {address}: {source}")]
    ServerBind { address: String, source: io::Error },
    #[error("server I/O failed: {0}")]
    ServerIo(io::Error),
    #[error("could not read the application icon from {path}: {source}")]
    IconRead { path: PathBuf, source: io::Error },
    #[error("could not parse the application icon from {path}: {source}")]
    IconParse { path: PathBuf, source: io::Error },
    #[error("the application icon contains no images: {0}")]
    IconEmpty(PathBuf),
    #[error("could not decode the application icon from {path}: {source}")]
    IconDecode {
        path: PathBuf,
        source: tao::window::BadIcon,
    },
    #[error("could not create the native window: {0}")]
    Window(String),
    #[error("could not create the webview: {0}")]
    WebView(#[from] wry::Error),
    #[error("menu error: {0}")]
    Menu(String),
    #[error("tray error: {0}")]
    Tray(String),
    #[error("notification error: {0}")]
    Notification(String),
    #[error("could not serialize an IPC message: {0}")]
    Serialization(#[from] serde_json::Error),
}

pub type Result<T> = std::result::Result<T, Error>;
