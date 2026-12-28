pub mod app;
pub mod bundle;
pub mod ipc;
pub mod menu;
pub mod notification;
pub mod protocol;
pub mod updater;

pub use serde_json;

mod config;
mod error;
mod lifecycle;
mod native;
mod native_window;
mod printing;
mod runtime;
mod server;
mod session;
mod system;
mod watch;
mod web;
mod windows;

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

    /// The page of this window: an `.html` path relative to the app folder.
    pub fn page(&mut self, path: impl Into<String>) -> &mut Self {
        self.config.window.page = Some(path.into());
        self
    }

    /// A `.js` file relative to the app folder, run before the page scripts.
    pub fn preload(&mut self, path: impl Into<String>) -> &mut Self {
        self.config.window.preferences.preload = Some(path.into());
        self
    }

    pub fn title(&mut self, value: impl Into<String>) -> &mut Self {
        self.config.window.title = Some(value.into());
        self
    }

    pub fn position(&mut self, value: (i32, i32)) -> &mut Self {
        self.config.window.x = Some(value.0);
        self.config.window.y = Some(value.1);
        self
    }

    pub fn center(&mut self, value: bool) -> &mut Self {
        self.config.window.center = value;
        self
    }

    pub fn frame(&mut self, value: bool) -> &mut Self {
        self.config.window.frame = value;
        self
    }

    pub fn transparent(&mut self, value: bool) -> &mut Self {
        self.config.window.transparent = value;
        self
    }

    pub fn always_on_top(&mut self, value: bool) -> &mut Self {
        self.config.window.always_on_top = value;
        self
    }

    pub fn fullscreen(&mut self, value: bool) -> &mut Self {
        self.config.window.fullscreen = value;
        self
    }

    pub fn show(&mut self, value: bool) -> &mut Self {
        self.config.window.show = value;
        self
    }

    pub fn skip_taskbar(&mut self, value: bool) -> &mut Self {
        self.config.window.skip_taskbar = value;
        self
    }

    pub fn resizable(&mut self, value: bool) -> &mut Self {
        self.config.window.resizable = value;
        self
    }

    pub fn max_size(&mut self, width: u32, height: u32) -> &mut Self {
        self.config.window.max_width = Some(width);
        self.config.window.max_height = Some(height);
        self
    }

    pub fn minimizable(&mut self, value: bool) -> &mut Self {
        self.config.window.minimizable = value;
        self
    }

    pub fn maximizable(&mut self, value: bool) -> &mut Self {
        self.config.window.maximizable = value;
        self
    }

    pub fn closable(&mut self, value: bool) -> &mut Self {
        self.config.window.closable = value;
        self
    }

    pub fn focusable(&mut self, value: bool) -> &mut Self {
        self.config.window.focusable = value;
        self
    }

    /// A `.png` or `.ico` path relative to the app folder.
    pub fn icon(&mut self, path: impl Into<String>) -> &mut Self {
        self.config.window.icon = Some(path.into());
        self
    }

    pub fn persist_state(&mut self, value: bool) -> &mut Self {
        self.config.window.persist_state = value;
        self
    }

    /// Full screen, above other windows. System shortcuts still work.
    pub fn kiosk(&mut self, value: bool) -> &mut Self {
        self.config.window.kiosk = value;
        self
    }

    /// From 0 (invisible) to 1. Windows only.
    pub fn opacity(&mut self, value: f64) -> &mut Self {
        self.config.window.opacity = Some(value);
        self
    }

    /// Windows only.
    pub fn movable(&mut self, value: bool) -> &mut Self {
        self.config.window.movable = value;
        self
    }

    pub fn fullscreenable(&mut self, value: bool) -> &mut Self {
        self.config.window.fullscreenable = value;
        self
    }

    pub fn shadow(&mut self, value: bool) -> &mut Self {
        self.config.window.shadow = Some(value);
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setters_chain_and_update_window_config() {
        let mut win = BrowserWindow::new(800, 600);
        win.title("Hi")
            .position((5, 6))
            .frame(false)
            .always_on_top(true)
            .skip_taskbar(true);
        let window = &win.config.window;
        assert_eq!(window.title.as_deref(), Some("Hi"));
        assert_eq!((window.x, window.y), (Some(5), Some(6)));
        assert!(!window.frame && window.always_on_top && window.skip_taskbar);
        assert_eq!((window.width, window.height), (800, 600));
    }
}
