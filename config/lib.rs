pub mod app;
pub mod menu;
pub mod notification;

mod config;
mod error;
mod ipc;
mod runtime;
mod server;

use std::path::Path;

use config::AppConfig;
use menu::NativeUi;
use runtime::Runtime;
use server::Server;

pub struct BrowserWindow {
    pub(crate) config: AppConfig,
    pub(crate) native: NativeUi,
}

impl BrowserWindow {
    pub fn new(width: u32, height: u32) -> Self {
        let mut config = app::current_config();
        config.window.width = width;
        config.window.height = height;
        Self {
            config,
            native: NativeUi::default(),
        }
    }

    /// Sets the application menu bar.
    pub fn set_menu(&mut self, menu: menu::Menu) {
        self.native.menu = Some(menu);
    }

    /// Sets the menu shown on right-click inside the window.
    pub fn set_context_menu(&mut self, menu: menu::Menu) {
        self.native.context_menu = Some(menu);
    }

    /// Adds a system tray icon.
    pub fn set_tray(&mut self, tray: menu::Tray) {
        self.native.tray = Some(tray);
    }

    pub fn load_file(&mut self, path: impl AsRef<Path>) {
        let path = path.as_ref();
        self.config.html = if path.is_absolute() {
            path.to_path_buf()
        } else {
            app::project_root().join(path)
        };
    }
}
