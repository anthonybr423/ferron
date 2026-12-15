use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
};

use crate::error::{Error, Result};

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default)]
pub struct AppConfig {
    pub name: String,
    pub identifier: String,
    pub html: PathBuf,
    pub window: WindowConfig,
    pub server: ServerConfig,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            name: "Ferron".into(),
            identifier: "dev.electronrust.app".into(),
            html: PathBuf::from("index.html"),
            window: WindowConfig::default(),
            server: ServerConfig::default(),
        }
    }
}

impl AppConfig {
    pub fn load(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        let source = fs::read_to_string(path).map_err(|source| Error::ConfigRead {
            path: path.to_path_buf(),
            source,
        })?;
        let mut config: Self = toml::from_str(&source)?;
        let root = path.parent().unwrap_or_else(|| Path::new("."));
        config.html = root.join(&config.html);
        Ok(config)
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default)]
pub struct WindowConfig {
    pub title: Option<String>,
    pub width: u32,
    pub height: u32,
    pub min_width: Option<u32>,
    pub min_height: Option<u32>,
    pub resizable: bool,
    pub maximized: bool,
    pub devtools: bool,
    pub x: Option<i32>,
    pub y: Option<i32>,
    pub center: bool,
    pub frame: bool,
    pub transparent: bool,
    pub always_on_top: bool,
    pub fullscreen: bool,
    pub show: bool,
    pub skip_taskbar: bool,
}

impl Default for WindowConfig {
    fn default() -> Self {
        Self {
            title: None,
            width: 1100,
            height: 720,
            min_width: Some(760),
            min_height: Some(520),
            resizable: true,
            maximized: false,
            devtools: cfg!(debug_assertions),
            x: None,
            y: None,
            center: false,
            frame: true,
            transparent: false,
            always_on_top: false,
            fullscreen: false,
            show: true,
            skip_taskbar: false,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default)]
pub struct ServerConfig {
    pub host: String,
    /// Use port 0 to let the operating system select an available port.
    pub port: u16,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            host: "127.0.0.1".into(),
            port: 3000,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn html_path_is_relative_to_the_config_file() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("config.toml");
        fs::write(&path, "html = \"pages/home.html\"").unwrap();
        let config = AppConfig::load(path).unwrap();
        assert_eq!(config.html, directory.path().join("pages/home.html"));
    }

    #[test]
    fn partial_configuration_uses_defaults() {
        let config: AppConfig = toml::from_str("name = \"My app\"").unwrap();
        assert_eq!(config.name, "My app");
        assert_eq!(config.html, PathBuf::from("index.html"));
        assert_eq!(config.server.port, 3000);
    }

    #[test]
    fn window_options_parse_from_toml() {
        let config: AppConfig = toml::from_str(
            "[window]\nx = 10\ny = 20\nframe = false\nalways_on_top = true\ncenter = true",
        )
        .unwrap();
        assert_eq!(config.window.x, Some(10));
        assert_eq!(config.window.y, Some(20));
        assert!(!config.window.frame);
        assert!(config.window.always_on_top && config.window.center);
        assert!(config.window.show && !config.window.fullscreen);
    }
}
