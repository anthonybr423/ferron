pub mod app;
pub mod ipc;

mod browser_window;
mod dist;
mod error;
mod runtime;
mod system;
mod web;
mod window;

pub use browser_window::BrowserWindow;
pub use dist::{bundle, updater};
pub use serde_json;
pub use system::{menu, notification};
pub use web::protocol;

// Short internal paths for the modules grouped above.
pub(crate) use app::{config, lifecycle, watch};
pub(crate) use system::native;
pub(crate) use web::{printing, server, session};
pub(crate) use window as windows;
pub(crate) use window::native as native_window;

use app::config::AppConfig;
use runtime::Runtime;
use web::server::Server;
