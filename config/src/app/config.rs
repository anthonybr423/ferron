use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
};

use crate::error::{Error, Result};

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct AppConfig {
    pub name: String,
    pub identifier: String,
    pub html: PathBuf,
    pub window: WindowConfig,
    pub server: ServerConfig,
    pub security: SecurityConfig,
    pub session: SessionConfig,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            name: "Ferron".into(),
            identifier: "dev.ferron.app".into(),
            html: PathBuf::from("index.html"),
            window: WindowConfig::default(),
            server: ServerConfig::default(),
            security: SecurityConfig::default(),
            session: SessionConfig::default(),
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
#[serde(default, deny_unknown_fields)]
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
    pub max_width: Option<u32>,
    pub max_height: Option<u32>,
    /// Id of the window that owns this one.
    pub parent: Option<u32>,
    /// Blocks the parent while visible (Windows only).
    pub modal: bool,
    pub minimizable: bool,
    pub maximizable: bool,
    pub closable: bool,
    pub focusable: bool,
    /// `.png` or `.ico` file, relative to the app folder.
    pub icon: Option<String>,
    /// Remembers size, position and maximized state of the first window.
    pub persist_state: bool,
    /// `None` keeps the platform default.
    pub shadow: Option<bool>,
    pub title_bar_style: TitleBarStyle,
    /// `.html` page relative to the app folder; `None` shows `html`.
    pub page: Option<String>,
    /// Full screen and always on top.
    pub kiosk: bool,
    /// From 0 to 1 (Windows only).
    pub opacity: Option<f64>,
    /// Whether the user can drag the window (Windows only).
    pub movable: bool,
    pub fullscreenable: bool,
    /// Windows 11 only; `None` keeps the system default.
    pub rounded_corners: Option<bool>,
    /// Windows 11 22H2 only; needs `transparent`.
    pub background_material: Option<BackgroundMaterial>,
    /// Like Electron's `webPreferences`. Pages cannot change them.
    pub preferences: WebPreferences,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum BackgroundMaterial {
    None,
    Mica,
    Acrylic,
    Tabbed,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct WebPreferences {
    /// `.js` file relative to the app folder, run before the page scripts.
    pub preload: Option<String>,
    pub javascript: bool,
    pub user_agent: Option<String>,
    /// Ctrl +/- and pinch zoom.
    pub zoom_hotkeys: bool,
    /// Form autofill (Windows).
    pub autofill: bool,
    /// Separate cookies and storage; overrides `[session] partition`.
    pub partition: Option<String>,
}

impl Default for WebPreferences {
    fn default() -> Self {
        Self {
            preload: None,
            javascript: true,
            user_agent: None,
            zoom_hotkeys: false,
            autofill: true,
            partition: None,
        }
    }
}

/// App-wide network and storage settings.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct SessionConfig {
    /// Stores webview data in `userData/partitions/<name>`.
    pub partition: Option<String>,
    /// Keeps cookies and storage in memory only.
    pub incognito: bool,
    /// `http://host:port` or `socks5://host:port`.
    pub proxy: Option<String>,
}

/// Only macOS has a hidden title bar that keeps the native buttons.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum TitleBarStyle {
    #[default]
    Default,
    Hidden,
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
            max_width: None,
            max_height: None,
            parent: None,
            modal: false,
            minimizable: true,
            maximizable: true,
            closable: true,
            focusable: true,
            icon: None,
            persist_state: false,
            shadow: None,
            title_bar_style: TitleBarStyle::Default,
            page: None,
            kiosk: false,
            opacity: None,
            movable: true,
            fullscreenable: true,
            rounded_corners: None,
            background_material: None,
            preferences: WebPreferences::default(),
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct ServerConfig {
    /// The legacy TCP server is disabled by default; files are served through
    /// the in-process `ferron://` protocol instead.
    pub enabled: bool,
    pub host: String,
    /// Use port 0 to let the operating system select an available port.
    pub port: u16,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            host: "127.0.0.1".into(),
            port: 3000,
        }
    }
}

pub const DEFAULT_CSP: &str = "default-src 'self'; script-src 'self' 'unsafe-inline'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; font-src 'self'; connect-src 'self'; object-src 'none'; base-uri 'none'; frame-ancestors 'none'; form-action 'none'";

pub const DEFAULT_METHODS: [&str; 15] = [
    "app.info",
    "app.greet",
    "window.minimize",
    "window.maximize",
    "window.restore",
    "window.isMaximized",
    "window.hide",
    "window.show",
    "window.focus",
    "window.setAlwaysOnTop",
    "window.setTitle",
    "window.setSize",
    "window.center",
    "window.open",
    "window.close",
];

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct SecurityConfig {
    /// IPC methods the renderer may call; everything else is rejected.
    pub allowed_methods: Vec<String>,
    pub csp: String,
}

impl Default for SecurityConfig {
    fn default() -> Self {
        let allowed_methods: Vec<String> = DEFAULT_METHODS.iter().map(|m| m.to_string()).collect();
        Self {
            allowed_methods,
            csp: DEFAULT_CSP.into(),
        }
    }
}

impl SecurityConfig {
    pub fn is_allowed(&self, method: &str) -> bool {
        self.allowed_methods.iter().any(|m| m == method)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_fields_are_rejected() {
        assert!(toml::from_str::<AppConfig>("bogus = 1").is_err());
        assert!(toml::from_str::<AppConfig>("[window]\nwidht = 1").is_err());
        assert!(toml::from_str::<AppConfig>("[security]\nallow = []").is_err());
    }

    #[test]
    fn allowed_methods_default_and_override() {
        let config: AppConfig = toml::from_str("").unwrap();
        assert!(config.security.is_allowed("app.info"));
        assert!(!config.security.is_allowed("fs.read"));
        assert!(!config.server.enabled);
        let config: AppConfig =
            toml::from_str("[security]\nallowed_methods = [\"app.info\"]").unwrap();
        assert!(!config.security.is_allowed("window.close"));
    }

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

    #[test]
    fn session_and_preferences_parse_from_toml() {
        let config: AppConfig = toml::from_str(
            "[window.preferences]\npreload = \"preload.js\"\n[session]\nincognito = true",
        )
        .unwrap();
        assert_eq!(
            config.window.preferences.preload.as_deref(),
            Some("preload.js")
        );
        assert!(config.window.preferences.javascript && config.session.incognito);
        assert!(toml::from_str::<AppConfig>("[window.preferences]\nsandbox = true").is_err());
        assert!(toml::from_str::<AppConfig>("[session]\nbogus = 1").is_err());
    }

    #[test]
    fn invalid_toml_and_missing_file_are_errors() {
        assert!(toml::from_str::<AppConfig>("[window").is_err());
        assert!(toml::from_str::<AppConfig>("[window]\nwidth = \"x\"").is_err());
        assert!(AppConfig::load("/no/such/dir/config.toml").is_err());
    }

    #[test]
    fn allowlist_is_exact_match() {
        let security = SecurityConfig::default();
        assert!(!security.is_allowed("app.inf"));
        assert!(!security.is_allowed("APP.INFO"));
        assert!(!security.is_allowed(""));
        assert!(!security.is_allowed("shell.openExternal"));
        for method in DEFAULT_METHODS {
            assert!(security.is_allowed(method));
        }
    }

    #[test]
    fn security_section_overrides_csp() {
        let config: AppConfig = toml::from_str("[security]\ncsp = \"default-src 'none'\"").unwrap();
        assert_eq!(config.security.csp, "default-src 'none'");
        assert!(config.security.is_allowed("app.info"));
    }
}
