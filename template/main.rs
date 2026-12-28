use ferron::serde_json::json;
use ferron::{BrowserWindow, app, ipc};

fn create_window() -> BrowserWindow {
    let mut win = BrowserWindow::new(800, 600);
    win.load_file("index.html");
    win
}

fn main() {
    // JS: await window.ferron.invoke('math.sum', { a: 1, b: 2 })
    ipc::handle("math.sum", |params| {
        let a = params["a"].as_f64().ok_or("a must be a number")?;
        let b = params["b"].as_f64().ok_or("b must be a number")?;
        Ok(json!(a + b))
    });

    // Rust -> JS: window.ferron.on('tick', (n) => console.log(n))
    std::thread::spawn(|| {
        for n in 0..=u64::MAX {
            std::thread::sleep(std::time::Duration::from_secs(5));
            app::emit("tick", json!(n));
        }
    });

    app::when_ready(create_window);
}
