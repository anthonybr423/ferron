pub mod app;
pub mod ipc;

pub use serde_json;

mod config;
mod error;
mod runtime;
mod server;

use std::path::Path;

use config::AppConfig;
use runtime::Runtime;
use server::Server;

pub struct BrowserWindow {
    pub(crate) config: AppConfig,
}

impl BrowserWindow {
    pub fn new(width: u32, height: u32) -> Self {
        let mut config = app::current_config();
        config.window.width = width;
        config.window.height = height;
        Self { config }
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
