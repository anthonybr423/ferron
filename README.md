<p align="center">
  <img src="https://raw.githubusercontent.com/anthonybr423/ferron/main/banner-dark.png" alt="Ferron — Build desktop apps the Rust way" width="100%">
</p>

<p align="center">
  <strong>THE DESKTOP FRAMEWORK FOR THE RUST ERA</strong><br>
  <sub>Native windows. Limitless web interfaces. Zero bundled Chromium.</sub>
</p>

<p align="center">
  <a href="#quick-start"><strong>Quick Start</strong></a> &nbsp;·&nbsp;
  <a href="#why-ferron"><strong>Why Ferron</strong></a> &nbsp;·&nbsp;
  <a href="#application-api"><strong>API</strong></a> &nbsp;·&nbsp;
  <a href="#distribution"><strong>Distribution</strong></a> &nbsp;·&nbsp;
  <a href="#development"><strong>Development</strong></a>
</p>

<p align="center">
  <img src="https://img.shields.io/badge/RUST-0B0B0B?style=for-the-badge&labelColor=292929&color=F5F5F5" alt="Rust">
  <img src="https://img.shields.io/badge/NODE%2018%2B-A0A0A0?style=for-the-badge&labelColor=292929&color=0B0B0B" alt="Node.js 18+">
  <img src="https://img.shields.io/badge/WINDOWS-292929?style=for-the-badge&labelColor=0B0B0B&color=F5F5F5" alt="Windows">
</p>

<p align="center">
  <kbd>RUST NATIVE</kbd>
  <kbd>WEB FLEXIBLE</kbd>
  <kbd>DESKTOP READY</kbd>
</p>

---

Ferron turns a few lines of Rust into a real desktop application. Build your interface with the web technologies you already know, let Rust handle the native runtime, and ship a portable app or installer—without placing Node.js or Chromium inside your product.

> **Early access** — Ferron is under active development. Windows is the currently tested platform.

## Why Ferron

<table>
  <tr>
    <td width="50%">
      <h3>Small by design</h3>
      <p>Use the operating system WebView instead of shipping an entire browser with every application.</p>
    </td>
    <td width="50%">
      <h3>Familiar by choice</h3>
      <p>Create windows with an Electron-style Rust API and interfaces with HTML, CSS, and JavaScript.</p>
    </td>
  </tr>
  <tr>
    <td>
      <h3>Native at the core</h3>
      <p>Window management, hosting, lifecycle, and IPC are powered by Rust through <code>tao</code> and <code>wry</code>.</p>
    </td>
    <td>
      <h3>Ready to ship</h3>
      <p>Generate a portable executable and a Windows installer with shortcuts and uninstall support.</p>
    </td>
  </tr>
</table>

## Your application, distilled

```rust
use ferron::{BrowserWindow, app};

fn create_window() -> BrowserWindow {
    let mut win = BrowserWindow::new(800, 600);
    win.load_file("index.html");
    win
}

fn main() {
    app::when_ready(create_window);
}
```

<table>
  <tr>
    <th align="left">You write</th>
    <th align="left">Ferron handles</th>
  </tr>
  <tr>
    <td>Window dimensions</td>
    <td>Native window and system WebView</td>
  </tr>
  <tr>
    <td>Your HTML entry file</td>
    <td>Local HTTP server and asset delivery</td>
  </tr>
  <tr>
    <td>Your application logic</td>
    <td>Lifecycle, IPC, packaging, and installer generation</td>
  </tr>
</table>

## Quick start

### 01 — Prepare your environment

- [Node.js 18+](https://nodejs.org/)
- [Rust and Cargo](https://rustup.rs/)
- [Microsoft WebView2 Runtime](https://developer.microsoft.com/microsoft-edge/webview2/) on Windows

WebView2 is already installed on most modern Windows 10 and 11 systems.

### 02 — Create your application

```bash
mkdir my-app
cd my-app
npm init -y
npm install @anthonydev/ferron --save-dev
npx ferron init
```

Prefer defaults without a configuration file?

```bash
npx ferron init --no-config
```

### 03 — Open your desktop window

```bash
npm run dev
```

Your new project:

```text
my-app/
├── config/          # Ferron runtime and packaging tools
├── main.rs          # Application entry point
├── index.html       # Your interface
├── config.toml      # Optional application settings
├── package.json
└── node_modules/
```

You normally edit only **`main.rs`**, **`index.html`**, and **`config.toml`**.

## Application API

### Window options

Windows can be configured with chained setters:

```rust
let mut win = BrowserWindow::new(800, 600);
win.title("My app").frame(false).always_on_top(true).center(true);
```

Available setters: `title`, `position`, `center`, `frame`, `transparent`, `always_on_top`, `fullscreen`, `show`, `skip_taskbar`, `resizable`.

### Create a window

```rust
let win = BrowserWindow::new(800, 600);
```

The dimensions passed here override those in `config.toml`.

### Load any HTML file

```rust
win.load_file("index.html");
```

Use a different interface whenever you need one:

```rust
win.load_file("interface/home.html");
```

### Start the runtime

```rust
app::when_ready(create_window);
```

Ferron starts the local Rust server, creates the native window and WebView, and manages the application lifecycle.

## Configuration without friction

`config.toml` is **completely optional**. Keep it for control, or delete it and use Ferron's defaults.

```toml
name = "App"
identifier = "dev.app"
html = "index.html"

[window]
title = "App"
width = 1100
height = 720
min_width = 760
min_height = 520
resizable = true
maximized = false
devtools = true
# x = 100              # initial position
# y = 100
center = false         # center on screen
frame = true           # false = borderless window
transparent = false
always_on_top = false
fullscreen = false
show = true            # false = create hidden
skip_taskbar = false

[server]
host = "127.0.0.1"
port = 3000
```

> Set `port = 0` to let the operating system select a free port automatically.

## JavaScript meets Rust

Ferron exposes an asynchronous bridge through `window.ferron`.

```js
const info = await window.ferron.invoke('app.info');
console.log(info);
```

```js
try {
  const result = await window.ferron.invoke('app.greet', {
    name: 'Ferron'
  });

  console.log(result.message);
} catch (error) {
  console.error(error.message);
}
```

| Native method | Purpose |
| --- | --- |
| `app.info` | Application, server, runtime, and platform information |
| `app.greet` | Example Rust function with parameters |
| `window.minimize` | Minimize the native window |
| `window.maximize` | Toggle the maximized state |
| `window.restore` | Restore from minimized/maximized |
| `window.isMaximized` | Whether the window is maximized |
| `window.hide` / `window.show` / `window.focus` | Visibility and focus |
| `window.setTitle` | `{ title }` |
| `window.setSize` | `{ width, height }` |
| `window.center` | Center the window on its monitor |
| `window.setAlwaysOnTop` | `{ value }` |
| `window.open` | Open an extra window; accepts any `[window]` option (e.g. `{ width, height, title, frame }`) and returns its id |
| `window.close` | Close the current window; the app exits when the last window closes |
| `dialog.openFile` | Open dialog. Params: `title`, `defaultPath`, `filters: [{name, extensions}]`, `multiple`, `directory`. Returns `{canceled, paths}` |
| `dialog.saveFile` | Save dialog. Params: `title`, `defaultPath`, `defaultName`, `filters`. Returns `{canceled, path}` |
| `dialog.message` / `dialog.error` | Native message box. Params: `title`, `message` |
| `shell.openExternal` | Open a URL in the default app. Only `http`, `https` and `mailto` are accepted |
| `shell.openPath` | Open an existing absolute path (executable file types are refused) |
| `shell.showItemInFolder` | Reveal an existing absolute path in the file manager |
| `app.getPath` | Param `name`: `userData`, `documents`, `temp`, `appData`, `home` or `downloads` (`userData` is derived from `identifier`) |
| `clipboard.readText` / `clipboard.writeText` | Read the clipboard text, or write `{ text }` |

All native parameters are validated in Rust, and no shell command line is ever built from renderer input.

### Custom handlers (Rust)

Register handlers before `app::when_ready`. They are checked before the built-in methods.

```rust
use ferron::ipc;

ipc::handle("math.sum", |params| {
    let a = params["a"].as_f64().ok_or("a must be a number")?;
    let b = params["b"].as_f64().ok_or("b must be a number")?;
    Ok(ferron::serde_json::json!(a + b))
});
```

```js
const total = await window.ferron.invoke('math.sum', { a: 1, b: 2 });
```

An `Err(message)` rejects the promise with `error.code === 'handler_error'`.

### Events (Rust to JS)

```rust
ferron::app::emit("progress", ferron::serde_json::json!({ "percent": 40 }));
```

```js
const stop = window.ferron.on('progress', (data) => console.log(data.percent));
window.ferron.off('progress', callback); // or off('progress') to remove all
stop(); // on() also returns an unsubscribe function
```

`app::emit` is safe to call from any thread and returns `false` if the app is not running yet.

## Architecture

```text
┌──────────────────────────────────────────┐
│       HTML · CSS · Browser JavaScript    │
└───────────────────┬──────────────────────┘
                    │
                    ▼
┌──────────────────────────────────────────┐
│             System WebView               │
└───────────────────┬──────────────────────┘
                    │ Async IPC
                    ▼
┌──────────────────────────────────────────┐
│           Ferron Rust Runtime            │
└──────────────┬─────────────────┬─────────┘
               │                 │
               ▼                 ▼
       ┌───────────────┐ ┌──────────────────┐
       │ Native Window │ │ Local HTTP Server│
       └───────────────┘ └──────────────────┘
```

Node.js is used only by the development CLI. **Your packaged application runs without it.**

## CLI

| Command | What it does |
| --- | --- |
| `ferron init` | Create a starter project |
| `ferron init --no-config` | Scaffold without `config.toml` |
| `ferron dev` | Compile and open your application |
| `ferron build` | Build the portable app and the native package for your OS |
| `ferron build --target <os>` | `windows`, `linux` or `macos` (must match the host OS) |
| `ferron test` | Run Rust tests |
| `ferron --help` | Display command help |
| `ferron --version` | Display the CLI version |

## Distribution

One command builds your product:

```bash
npm run build
```

```text
dist/
├── your-app.exe
├── your-app-setup.exe
├── index.html
├── config.toml      # Included only when present
└── icon.ico
```

Executable names follow the `name` field in your application's `package.json`.

Packaging runs natively, so build on the OS you are targeting:

| OS | Output | Requirements |
| --- | --- | --- |
| Windows | `name-setup.exe` (NSIS, bundled) | WebView2 on end-user machines |
| Linux | `name_<version>_<arch>.deb` | `dpkg-deb` (`sudo apt install dpkg`); runtime needs `libwebkit2gtk-4.1-0` and `libgtk-3-0` |
| macOS | `Name.app` with `Info.plist` and `icon.icns` | none beyond Rust; the `.icns` is generated from your icon |

`ferron build` fails with a clear message when a required tool is missing or when `--target` does not match the host OS. The version and description in `package.json` are used for the `.deb` and `Info.plist`.

<table>
  <tr>
    <td width="50%">
      <h3>Portable</h3>
      <p>Share the complete <code>dist/</code> folder and run the executable directly.</p>
    </td>
    <td width="50%">
      <h3>Installer</h3>
      <p>Share only the setup executable. It includes application files, shortcuts, and an uninstaller.</p>
    </td>
  </tr>
</table>

End users do **not** need Node.js, npm, Rust, or Cargo. The installer checks for WebView2 and offers its download page when needed.

## Make it yours

Replace the default icon with your own `.ico` (multi-resolution) or `.png` file. Ferron looks for these, in order: `icon.png` and `icon.ico` in the project root, then `config/icon.png` and `config/icon.ico`.

Ferron applies it to the native window and tray, and converts it as needed: `.ico` for the Windows installer, `.png` for the Linux package and `.icns` for the macOS bundle. On Windows, the executable's embedded icon is always `config/icon.ico`.

## Development

Run the framework tests:

```bash
npm test
```

Check formatting and lint rules:

```bash
cargo fmt --manifest-path config/Cargo.toml --check
cargo clippy --manifest-path config/Cargo.toml --all-targets -- -D warnings
```

Create a local package:

```bash
npm pack
```

Test it in a clean application:

```bash
mkdir ferron-test
cd ferron-test
npm init -y
npm install ../anthonydev-ferron-0.2.0.tgz --save-dev
npx ferron init
npm test
npm run build
```

### Repository map

```text
cli.js              # ferron command implementation
config/             # Rust runtime, icon, packager, and NSIS tooling
template/           # Starter files copied into new applications
banner.png          # Ferron product artwork
README.md           # Product and development documentation
```

---

<p align="center">
  <strong>FERRON</strong><br>
  <sub>Your interface. Rust's power. One native application.</sub>
</p>
