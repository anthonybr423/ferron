use std::sync::atomic::{AtomicU64, Ordering};

use ferron::serde_json::json;
use ferron::{BrowserWindow, app, ipc};

static COUNT: AtomicU64 = AtomicU64::new(0);

fn create_window() -> BrowserWindow {
    let mut win = BrowserWindow::new(800, 600);
    win.load_file("index.html");
    win
}

fn main() {
    // JS: await window.ferron.invoke('counter.increment')
    // Each method must also be listed in `allowed_methods` in config.toml.
    ipc::handle("counter.get", |_| Ok(json!(COUNT.load(Ordering::SeqCst))));
    ipc::handle("counter.increment", |_| {
        Ok(json!(COUNT.fetch_add(1, Ordering::SeqCst) + 1))
    });

    app::when_ready(create_window);
}
