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

In a terminal, `init` asks for the FrontEnd (arrow keys and Enter; Esc or Ctrl+C creates nothing):

```text
FrontEnd:
> React
  Vanilla
  Vue
  React + TypeScript
  Svelte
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

Native UI is declared on the window as well:

```rust
use ferron::menu::{Menu, Tray};

let menu = Menu::new()
    .submenu("File", Menu::new().item("Quit", "Ctrl+Q", "quit").on_click("quit", || std::process::exit(0)));
win.set_menu(menu);                 // application menu bar
win.set_context_menu(Menu::new().item("Reload", "", "reload"));  // right-click menu
win.set_tray(Tray::new().tooltip("My app").on_click(|| println!("tray clicked")));
```

`Menu` offers `item(label, accelerator, id)`, `disabled_item(label, id)`, `separator()`, `submenu(label, menu)` and `on_click(id, callback)`. `Tray` offers `tooltip`, `menu`, `on_click` and `on_double_click`; it uses `icon.ico`. Menu and tray activity is also delivered to JavaScript as `ferron:menu` and `ferron:tray` DOM events (`event.detail`).

### Notifications

```rust
use ferron::notification::Notification;

Notification::new("Done").body("Export finished").show().ok();
```

From JavaScript use `notification.show` with `{ title, body }`.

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

Ferron creates the native window and WebView, serves your files through the in-process `ferron://app/` protocol (`http://ferron.localhost/` on Windows) and manages the application lifecycle. Requests that try to leave the project folder (`..`, encoded separators, absolute or drive paths) are answered with `403`.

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
# Legacy TCP server. Disabled by default: files are served via ferron://app.
enabled = false
host = "127.0.0.1"
port = 3000

[security]
# IPC methods the renderer may call; everything else gets "permission_denied".
allowed_methods = ["app.info", "app.greet", "window.minimize", "window.maximize", "window.restore", "window.isMaximized", "window.hide", "window.show", "window.focus", "window.setAlwaysOnTop", "window.setTitle", "window.setSize", "window.center", "window.open", "window.close"]
csp = "default-src 'self'; ..."   # Content-Security-Policy sent with every file
```

> `[window]` also accepts `devtools`, `x`, `y`, `center`, `frame`, `transparent`, `always_on_top`, `fullscreen`, `show` and `skip_taskbar`. Unknown keys are rejected.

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
| `window.open` | Open an extra window; accepts any `[window]` option except `devtools` (e.g. `{ width, height, title, frame }`) and returns its id |
| `notification.show` | `{ title, body }` desktop notification |
| `menu.context` | Show the Rust context menu at the cursor |
| `window.close` | Close the current window; the app exits when the last window closes |
| `dialog.openFile` | Open dialog. Params: `title`, `defaultPath`, `filters: [{name, extensions}]`, `multiple`, `directory`. Returns `{canceled, paths}` |
| `dialog.saveFile` | Save dialog. Params: `title`, `defaultPath`, `defaultName`, `filters`. Returns `{canceled, path}` |
| `dialog.message` / `dialog.error` | Native message box. Params: `title`, `message` |
| `shell.openExternal` | Open a URL in the default app. Only `http`, `https` and `mailto` are accepted |
| `shell.openPath` | Open an existing absolute path (executable file types are refused) |
| `shell.showItemInFolder` | Reveal an existing absolute path in the file manager |
| `app.getPath` | Param `name`: `userData`, `documents`, `temp`, `appData`, `home` or `downloads` (`userData` is derived from `identifier`) |
| `clipboard.readText` / `clipboard.writeText` | Read the clipboard text, or write `{ text }` |
| `shortcut.register` / `shortcut.unregister` / `shortcut.isRegistered` | Global shortcuts. Param `accelerator` (e.g. `Ctrl+Shift+K`, at least one modifier required). Pressing one fires the JS event `shortcut` with `{ accelerator }` |
| `theme.get` | Returns `"light"` or `"dark"`. The `theme-changed` event fires with `{ theme }` when the OS theme changes |
| `screen.getPrimaryDisplay` / `screen.getAllDisplays` | `{ name, primary, scaleFactor, bounds: { x, y, width, height } }` (physical pixels) for one or all monitors |
| `secure.set` / `secure.get` / `secure.delete` | OS keyring storage (Credential Manager, Keychain, Secret Service) namespaced by `identifier`. Params `key` and, for `set`, `value` (max 1024 chars). `get` returns `null` when missing |

Files dropped onto the window fire the JS event `file-drop` with `{ paths: [...] }`; the webview never navigates to dropped files.

Like every native method, these must be listed in `[security] allowed_methods` to be callable.

All native parameters are validated in Rust, and no shell command line is ever built from renderer input.

> **Allowlist.** Only the methods listed in `[security] allowed_methods` can be called from the page. The default list covers `app.*` and `window.*` only. To use `dialog.*`, `shell.*`, `clipboard.*`, `app.getPath`, `notification.show` or your own `ipc::handle` methods, add them to `allowed_methods` (`menu.context` is allowed automatically when the app declares a context menu and keeps the default list; a customized list, or your own `ipc::handle("menu.context")`, must include it). Calls to anything else reject with `error.code === 'permission_denied'`. Windows opened with `window.open` cannot enable `devtools`.

### Custom handlers (Rust)

Register handlers before `app::when_ready`. They are checked before the built-in methods (and still need to be in `allowed_methods`).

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

### App lifecycle

```rust
use ferron::app;

if !app::request_single_instance_lock() {
    return; // another instance is running and was notified
}
app::on_second_instance(|argv| println!("second instance: {argv:?}"));
app::on_before_quit(|| true);          // return false to cancel the quit
app::on_will_quit(|| println!("bye")); // quit can no longer be cancelled
app::on_window_all_closed(|| { app::quit(); }); // opt out of the automatic exit
app::quit();
app::is_ready(); // true once the event loop is running
```

Without an `on_window_all_closed` callback the app quits when the last window closes. The second instance sends its argv over a loopback socket protected by a random token stored in a lock file. In JS: `ferron.on('second-instance', ({ argv }) => ...)`, `ferron.on('before-quit', ...)` and `ferron.on('will-quit', ...)`.

See [docs/API.md](docs/API.md) for the complete reference and [CHANGELOG.md](CHANGELOG.md) for release notes.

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
       │ Native Window │ │ ferron:// files  │
       └───────────────┘ └──────────────────┘
```

Node.js is used only by the development CLI. **Your packaged application runs without it.**

## CLI

| Command | What it does |
| --- | --- |
| `ferron init` | Create a starter project (FrontEnd menu in a terminal, empty page otherwise) |
| `ferron init --no-config` | Scaffold without `config.toml` |
| `ferron init --bare` | Copy only `config/`; you provide `main.rs` and the pages |
| `ferron init --template <name>` | Start from `react`, `vanilla`, `vue`, `react-ts` or `svelte`, skipping the menu |
| `ferron dev` | Compile and open your application, reloading it when HTML/CSS/JS files change |
| `ferron build` | Build the portable app and the native package for your OS |
| `ferron build --target <os>` | `windows`, `linux` or `macos` (must match the host OS) |
| `ferron test` | Run Rust tests |
| `ferron --help` | Display command help |
| `ferron --version` | Display the CLI version |

### Hot reload

`ferron dev` sets `FERRON_DEV=1`. In debug builds the runtime then polls your project folder (HTML, CSS, JS, TS, TSX, JSON and image files; `config`, `target`, `node_modules` and `.git` are ignored) and reloads every window when something changes. Release builds never start the watcher.

### Templates and TypeScript types

`ferron init --template react|vanilla|vue|react-ts|svelte` writes a starter page whose counter talks to Rust over IPC, with the Ferron and framework logos; `react-ts` also writes `App.tsx` and `tsconfig.json`. The framework templates import ES modules from `esm.sh` (network required) and add a matching `csp` to `config.toml`; the Svelte template compiles its component in the browser.

The `react-ts` template compiles `App.tsx` in the browser with Sucrase, which strips types without checking them. It has no bundler, so `App.tsx` cannot use relative imports. For React types in your editor, run `npm i -D @types/react@18 @types/react-dom@18`.

`ferron init` also copies `ferron.d.ts` (types for `window.ferron`: typed `invoke` for every built-in method, `on`, `off`, `platform`) and a `jsconfig.json` that includes it, so editors autocomplete `window.ferron`.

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

Executable names follow the `name` field in your application's `package.json`; `ferron build` requires that file, and `ferron init` creates a minimal one when it is missing.

### What goes into the package

- **Included**, keeping subfolders: HTML, CSS, JS, MJS, TSX, JSON, WASM, images and fonts, plus `config.toml` and the app icon. `index.html` is required. Your own root `icon.ico` / `icon.png` is shipped unchanged.
- **Excluded**: hidden files, symlinks, `node_modules`, `package.json`, `package-lock.json`, `jsconfig.json`, `tsconfig*.json`, the root `config`, `dist`, `target`, `coverage`, `test-results` and `playwright-report` folders, and other file types.
- **Left out as possible secrets**: names such as `credentials*`, `secret*`, `client_secret*`, `service-account*`, `*.pem` and `*.key`. `ferron build` lists what it packaged and what it left out for this reason.

The secret filter only looks at names. Everything packaged can be read by your users, so check the list and never keep secrets in web files.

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
