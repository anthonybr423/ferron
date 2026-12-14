use ferron::{BrowserWindow, app};

fn create_window() -> BrowserWindow {
    let mut win = BrowserWindow::new(800, 600);
    win.load_file("index.html");
    win
}

fn main() {
    app::when_ready(create_window);
}
