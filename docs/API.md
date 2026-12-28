# Ferron API reference

## JavaScript bridge

`window.ferron` is frozen and exposes:

| Member | Description |
| --- | --- |
| `invoke(method, params = {})` | Calls a Rust method. Returns a promise; rejects with an `Error` whose `code` is one of the error codes below |
| `on(event, callback)` | Subscribes to a Rust event. Returns an unsubscribe function |
| `send(channel, params = {})` | Sends a message to the Rust listeners (`ipc::on`), without an answer. The channel must be in `allowed_methods`; otherwise it is dropped silently. It never calls built-in methods |
| `off(event, callback?)` | Removes one listener, or all listeners of `event` when no callback is given |
| `platform` | `std::env::consts::OS` (`"windows"`, `"linux"`, `"macos"`) |

Menu and tray activity also fires DOM events on `window`: `ferron:menu` (`detail: { id }`) and `ferron:tray` (`detail: { event }`).

### Error codes

| Code | Meaning |
| --- | --- |
| `permission_denied` | Method is not in `[security] allowed_methods` |
| `method_not_found` | No handler or native method with that name |
| `invalid_params` | Parameters failed validation |
| `handler_error` | A handler registered with `ipc::handle` returned `Err` |
| `native_error` | The OS call failed (dialog, clipboard, path, shell) |
| `notification_failed` | The notification could not be shown |
| `unsupported` | The platform does not have this feature |
| `busy` | 64 handler calls are already running, a dialog is already open, or no thread could be started. A `handle_once` handler is kept |
| `window_open_failed` | `window.open` options were invalid or the window could not be created |

## IPC methods

Only methods in `allowed_methods` are callable. Default allowlist: every `app.*` and `window.*` method in the first two tables. The one exception is `menu.context`: with the default list, it is also callable when the app declares a context menu. A customized list must include it, and so must an `ipc::handle("menu.context")` handler.

### app

| Method | Params | Result |
| --- | --- | --- |
| `app.info` | none | `{ name, identifier, runtime, server, html, platform, architecture }` |
| `app.greet` | `{ name? }` | `{ message, server, timestamp }` |
| `app.getPath` | `{ name }` where name is `userData`, `documents`, `temp`, `appData`, `home` or `downloads` | absolute path string. `userData` is `appData/<identifier>` with unsafe characters replaced by `_` |

### window

| Method | Params | Result |
| --- | --- | --- |
| `window.minimize` / `restore` / `hide` / `show` / `focus` / `center` | none | `null` |
| `window.maximize` | none | new maximized state (boolean); toggles |
| `window.isMaximized` | none | boolean |
| `window.setAlwaysOnTop` | `{ value }` (default `true`) | `null` |
| `window.setTitle` | `{ title }` string | `null` |
| `window.setSize` | `{ width, height }` positive integers | `null` |
| `window.open` | `[window]` options (see Window options) | id string of the new window |
| `window.close` | none | `null`; the app exits when the last window closes. Ignored while the close is refused (see window events) |

The methods below are **not** in the default allowlist; add the ones you use to `allowed_methods`. Ids are the strings returned by `window.open` (the first window is `"1"`). A window info is `{ id, title, focused, visible, maximized, bounds }`; bounds are `{ x, y, width, height }` of the whole window, frame included, in logical pixels (`bounds` is `null` where the platform does not report positions, as on Wayland).

| Method | Params | Result |
| --- | --- | --- |
| `window.getAll` | none | window info of every window, ordered by id |
| `window.fromId` | `{ id }` | window info, or `null` |
| `window.getBounds` | `{ id? }` (default: the calling window) | bounds |
| `window.setBounds` | `{ id?, x?, y?, width?, height? }`; at least one of the four, integers, `x`/`y` within +-32767, `width`/`height` 1 to 16384 | `null` |
| `window.setPreventClose` | `{ value }` boolean; calling window only | `null` |
| `window.setProgressBar` | `{ progress, mode? }`; `progress` 0 to 1, or -1 to remove; `mode` is `normal`, `indeterminate`, `paused` or `error`. Calling window; Windows and macOS | `null` |
| `window.setOverlayIcon` | `{ icon }`; path relative to the app folder (`.png`/`.ico`), or `null` to remove. Calling window; Windows only | `null` |
| `window.setFullScreen` | `{ value }` boolean; calling window. Fails with `unsupported` when `fullscreenable = false`, or leaving full screen in kiosk mode | `null` |
| `window.isFullScreen` | none | boolean |

### Window options

Used in `[window]` and in `window.open` (which inherits `[window]`).

| Option | Notes |
| --- | --- |
| `max_width`, `max_height` | Set both, from 1 to 16384, not below the minimum. The default minimum is 760x520: lower `min_width`/`min_height` too for a small window |
| `minimizable`, `maximizable` | No effect on Linux |
| `closable` | `false` disables the close button. `window.close` still works. Ignored in `window.open` |
| `focusable` | Ignored in `window.open` |
| `parent` | Window id; the child stays above it and closes with it, without its own close callbacks. A page may only pass its own id |
| `modal` | Needs `parent` and `show = true`. Blocks the parent while visible on Windows; elsewhere it is only a child window |
| `icon` | `.png` or `.ico` inside the app folder. No effect on macOS |
| `persist_state` | First window only: saves size, position and maximized state to `userData/window-state.json` on close and quit. Ignored in `window.open` |
| `shadow` | Windows (frameless windows only) and macOS |
| `title_bar_style` | `"default"` or `"hidden"`; `hidden` keeps the native buttons over the page and has an effect on macOS only |
| `kiosk` | Full screen, always on top, not resizable, minimizable or maximizable. It does **not** block Alt+Tab, Alt+F4 or the Windows key; a locked down machine needs Windows Assigned Access. Ignored in `window.open`, and never applies to windows opened by a page |
| `opacity` | 0 to 1; Windows only. Ignored in `window.open` |
| `movable` | `false` stops dragging and the system menu "Move"; Win+arrow snapping and programmatic moves still work. Windows only. Ignored in `window.open` |
| `fullscreenable` | `false` refuses `window.setFullScreen`, `app::set_fullscreen`, and cannot be combined with `fullscreen` or `kiosk`. Ignored in `window.open` |
| `rounded_corners` | Windows 11 only |
| `background_material` | `"none"`, `"mica"`, `"acrylic"` or `"tabbed"`; Windows 11 22H2 only. Needs `transparent = true` and a page without an opaque background |

`devtools` and `preferences` are also ignored in `window.open`; new windows inherit `[window.preferences]`.

### Web preferences and preload

`[window.preferences]`, set by `config.toml` or Rust only:

| Option | Notes |
| --- | --- |
| `preload` | `.js` file inside the app folder, run in the top frame before the page scripts and after `window.ferron` exists. Also `BrowserWindow::preload(path)`. Read when the window is created |
| `javascript` | `false` disables JavaScript, including the bridge |
| `user_agent` | Replaces the user agent |
| `zoom_hotkeys` | Ctrl +/- and pinch zoom (default `false`) |
| `autofill` | Form autofill, Windows (default `true`) |
| `partition` | Own data folder, `userData/partitions/<name>` |

The preload shares the page's JavaScript world: there is no isolated context, so there is no `contextBridge`. Do not keep secrets in it, and expect the page to be able to change built-ins it relies on.

Not supported by the `wry` version in use: `sandbox` and `contextIsolation` switches, spellcheck, fonts and default encoding, `nodeIntegration` (there is no Node.js).

Windows opened by a page (`window.open` method or the browser's `window.open`) are limited:

- at most 16 open at once;
- a `modal` must be at least 200x150 and not transparent. It is centered (`x`/`y` are ignored), cannot be minimized, and `window.setSize`/`setBounds` cannot shrink it below that or move it off screen.

`window.open` with `page` is also subject to `app::on_new_window` and `app::on_will_navigate`.

`page` is the page of the window: an `.html` file relative to the app folder, optionally with `?query` or `#hash`. Without it the window shows `html`.

Not supported: title bar overlay (the webview covers the whole client area and `tao` has no custom non-client frame) and macOS `vibrancy`. They are unknown options and are rejected. The options marked Windows only have no effect elsewhere.

### Window events

Each page receives the events of its own window through `window.ferron.on`. No allowlist entry is needed to listen.

| Event | Payload |
| --- | --- |
| `close` | `{ id }`; a close was requested by the user or by `window.close` |
| `focus` / `blur` | `{ id }` |
| `resize` | `{ id, width, height }` (outer size) |
| `move` | `{ id, x, y }` (outer position) |
| `maximize` / `unmaximize` | `{ id }` |

Events are delivered asynchronously, so a `close` listener cannot cancel by itself. Set the flag beforehand, then release it to close:

```js
await ferron.invoke('window.setPreventClose', { value: true }); // must be allowlisted
ferron.on('close', async () => {
  if (await reallyClose()) {
    await ferron.invoke('window.setPreventClose', { value: false });
    await ferron.invoke('window.close');
  }
});
```

The flag is cleared when the page reloads. It does not block `app::quit()`, and quitting does not emit `close`.

### Page methods

Not in the default allowlist. They act on the calling window only.

| Method | Params | Result |
| --- | --- | --- |
| `window.loadURL` | `{ page }`; `.html` path relative to the app folder. External URLs are refused | `null` |
| `window.reload` / `goBack` / `goForward` | none | `null` |
| `window.canGoBack` / `canGoForward` | none | boolean |
| `window.setZoomFactor` | `{ factor }` 0.25 to 5 | `null` |
| `window.getZoomFactor` | none | number |
| `window.print` | none | `null`; opens the print dialog |

### Page events

| Event | Payload | Notes |
| --- | --- | --- |
| `dom-ready` | `{ id }` | |
| `did-finish-load` | `{ id, url }` | On Windows it also follows a load that failed after it started |
| `will-navigate` | `{ id, url }` | Navigation inside the app, including `loadURL` and history; not the first load. Cancel it from Rust with `app::on_will_navigate`; the JS event is a notice only. On Linux and macOS frames are included |
| `new-window` | `{ id, url }` | The page called the browser's `window.open` or followed a `target="_blank"` link |

The browser's own popups are always denied, so `window.open()` returns `null`. For an app page Ferron opens a new app window instead, if `window.open` is in `allowed_methods` and no `app::on_new_window` or `app::on_will_navigate` callback refuses it. Other URLs open nothing.

### dialog

| Method | Params | Result |
| --- | --- | --- |
| `dialog.openFile` | `{ title?, defaultPath?, filters?, multiple?, directory? }` | `{ canceled, paths }` |
| `dialog.saveFile` | `{ title?, defaultPath?, defaultName?, filters? }` | `{ canceled, path }` |
| `dialog.message` | `{ title?, message? }` | `null` |
| `dialog.error` | `{ title?, message? }` | `null` |

`filters` is `[{ name, extensions: ["png", "jpg"] }]`; extensions are alphanumeric or `*`. `defaultName` must not contain path separators. `defaultPath` is used only when it is an existing directory.

### shell

| Method | Params | Notes |
| --- | --- | --- |
| `shell.openExternal` | `{ url }` | Only `http`, `https` (host required) and `mailto`; no spaces or control characters; max 8192 bytes |
| `shell.openPath` | `{ path }` | Existing absolute path. Executable/script types (`exe`, `bat`, `cmd`, `ps1`, `lnk`, `url`, `sh`, `jar`, ...) are refused |
| `shell.showItemInFolder` | `{ path }` | Existing absolute path revealed in the file manager |

### clipboard

| Method | Params | Result |
| --- | --- | --- |
| `clipboard.readText` | none | text (empty string when the clipboard has no text) |
| `clipboard.writeText` | `{ text }` | `null` |

### notification and menu

| Method | Params | Result |
| --- | --- | --- |
| `notification.show` | `{ title, body? }`; `title` must be non-blank | `null` |
| `menu.context` | none | Shows the context menu set with `set_context_menu`; returns whether it was shown. Allowed automatically when a context menu is declared and the allowlist is the default |

String parameters must not contain NUL bytes and are limited to 1,000,000 bytes.

## Rust API

### `ferron::app`

| Item | Description |
| --- | --- |
| `app::when_ready(create_window: impl FnOnce() -> BrowserWindow)` | Loads `config.toml`, builds the window and runs the event loop |
| `app::emit(event: &str, payload: serde_json::Value) -> bool` | Sends an event to every window; thread-safe; `false` if the app is not running |
| `app::emit_to(id: u32, event, payload) -> bool` | Sends an event to one window; `false` if there is no such window |
| `app::get_all_windows() -> Vec<WindowInfo>` / `app::window_from_id(id) -> Option<WindowInfo>` | Snapshot of the open windows |
| `app::set_window_bounds(id, Bounds) -> bool` | Moves and resizes a window; read bounds from `WindowInfo::bounds` |
| `app::on_window_close(|id| -> bool)` | Return `false` to keep the window open |
| `app::on_window_event(|id, WindowEvent|)` | `Focus`, `Blur`, `Resize { width, height }`, `Move { x, y }`, `Maximize`, `Unmaximize`. Callbacks run on the UI thread |

### Web contents

Rust only unless listed in Page methods. `id` is the window id; each function returns `false` if there is no such window. Replies run on the UI thread: do not block it waiting for them.

| Item | Description |
| --- | --- |
| `app::load_file(id, page) -> Result<(), String>` / `app::load_url(id, url)` | Only pages of the app |
| `app::go_back(id)` / `go_forward(id)` / `reload(id)` / `print(id)` | |
| `app::set_zoom_factor(id, factor)` | 0.25 to 5 |
| `app::execute_javascript(id, code, |result| ...)` | `Ok(json)`, or `Err` if the script could not be run. On Windows an exception yields `Ok("null")` |
| `app::insert_css(id, css)` | Lasts until the page changes; works without `'unsafe-inline'` |
| `app::find_in_page(id, text, forward, |result| ...)` | Uses the engine's `window.find`: selects one match, no match count or highlight of all |
| `app::print_to_pdf(id, absolute_path, |result| ...)` | Windows only |
| `app::print_to_pdf_with(id, absolute_path, PdfOptions, |result| ...)` | Orientation, scale (0.1 to 2), paper size and margins in inches, backgrounds, header and footer |
| `app::print_silent(id, PrintOptions, |result| ...)` | Windows only; no dialog. Layout as above plus printer name, copies and page ranges. `Ok` means the job was handed to the printer |
| `app::find_all_in_page(id, text, match_case, |FindResult| ...)` | Windows only, recent WebView2 Runtime. Highlights all; `FindResult { matches, active }`, `active` from 1 |
| `app::find_next_in_page(id, forward, |FindResult| ...)` / `app::stop_find_in_page(id)` | Moves the selection / removes the highlights |
| `app::set_fullscreen(id, bool)` / `app::set_opacity(id, 0..=1)` / `app::set_movable(id, bool)` | Opacity and movable are Windows only |
| `app::capture_page(id, |png| ...)` | Windows only; visible area, PNG bytes. A hidden or minimized window may never reply |
| `app::open_dev_tools(id)` / `close_dev_tools(id)` | Debug builds and `devtools = true` only; closing has no effect on Windows |
| `app::on_web_event(|id, &WebEvent|)` | `DomReady`, `DidFinishLoad`, `WillNavigate`, `NewWindow` |
| `app::on_will_navigate(|id, url| -> bool)` / `app::on_new_window(|id, url| -> bool)` | Return `false` to refuse |

Not supported: reading the DevTools state or closing DevTools on Windows (WebView2 has no API for either), removing inserted CSS, capturing a region, and `printToPDF`, silent printing, match counts and `capturePage` on Linux and macOS (no `wry` API).

### Session

Rust only. Nothing here is reachable from a page.

`[session]` in `config.toml` (app-wide):

| Option | Notes |
| --- | --- |
| `partition` | Stores webview data in `userData/partitions/<name>` (letters, digits, `-`, `_`, `.`). Without it the webview default is used (on Windows, a folder next to the executable). Setting it on an existing app starts with empty storage |
| `incognito` | Cookies and storage in memory only |
| `proxy` | `http://host:port` or `socks5://host:port`, without authentication. Not supported on macOS (startup error) |

| Item | Description |
| --- | --- |
| `app::get_cookies(id, url: Option<&str>, |Result<Vec<Cookie>, String>|)` | Cookies of the window's session |
| `app::set_cookie(id, Cookie, |result|)` / `delete_cookie(...)` | `name` and `domain` are required (`ferron.localhost` for app pages on Windows) |
| `app::clear_browsing_data(id, |result|)` | Everything: cookies, cache and storage. Selective clearing is not available |
| `app::on_will_download(|id, url, &mut PathBuf| -> bool)` | **Every download is refused unless a callback exists and all return `true`.** The path may be changed and must stay absolute |
| `app::on_download_done(|id, url, Option<&Path>, success|)` | No path on macOS |
| `app::on_permission_request(|id, PermissionKind| -> bool)` | Camera, microphone, geolocation, notifications, clipboard read etc. **Refused unless a callback allows.** Autoplay and pointer lock keep the webview default. Which kinds are reported depends on the platform. On Windows the answer is never saved in the profile, so the callback is asked each time; a runtime too old for that always denies. Decisions already saved in a profile by an earlier version still apply until the data is cleared |

The functions taking an `id` return `false` if there is no such window; replies run on the UI thread. On Linux, once a second window uses a partition, downloads of that partition are refused for the rest of the run: the engine cannot tell which window asked. On macOS `partition` is an error.

### `ferron::protocol`

`protocol::handle(scheme, |Request { method, url, headers, body }| -> Response)` serves a custom protocol (`scheme://localhost/`, or `http://<scheme>.localhost/` on Windows) on a separate thread. Other hosts get `403`; on Windows the webview also captures real hosts such as `http://<scheme>.example.com`, which therefore cannot be reached. Headers come from the page: do not trust them. At most 64 requests run at once (`503` after that). On Linux only `GET` and `HEAD` are accepted (`501`), because request bodies are not available; register before `when_ready`. `Response::new(content_type, body)` has status 200. `ferron`, `http`, `https`, `file`, `data` and the like are refused. Only the app's origin gets CORS access. The default CSP blocks custom schemes: add the one you use to `[security] csp`. Navigation to them stays blocked.

Not supported with the `wry` version in use: `webRequest` interception, certificate verification, client certificates, proxy authentication, download progress or cancellation, changing the proxy at runtime, clearing only cache or only one storage type, and streaming responses. There is no built-in HTTP client: call your preferred crate inside an `ipc::handle`, which does not block the windows, and validate the URL there.

### `ferron::ipc`

| Item | Description |
| --- | --- |
| `ipc::handle(method, |params: Value| -> Result<Value, String>)` | Registers or replaces a handler, like `ipcMain.handle`. `Err(msg)` rejects with `handler_error`. Register before `when_ready` |
| `ipc::handle_from(method, |window_id, params|)` | Same, with the id of the calling window |
| `ipc::handle_once(method, ...)` / `ipc::remove_handler(method)` | Like `handleOnce` / `removeHandler`. Removing a handler that replaced a built-in method restores the built-in |
| `ipc::on(channel, |window_id, params|) -> u64` / `ipc::once(...)` | Messages from `ferron.send`. Listeners run one message at a time, in order; at most 1024 wait |
| `ipc::remove_listener(id)` / `ipc::remove_all_listeners(channel)` | |
| `IpcRequest`, `IpcResponse`, `IpcError` | Serializable wire types (`{ id, method, params }` / `{ id, result \| error }`) |

Handlers run on worker threads, concurrently, so they can block (files, network) without freezing the windows. Reply to the sender later with `app::emit_to(window_id, ...)`. On Windows the `dialog.*` methods also run off the UI thread (one at a time, not modal); on Linux and macOS they still block it. Calling OS UI APIs that require the main thread from a handler is not safe. `MessagePort` is not supported.

### `BrowserWindow`

`BrowserWindow::new(width, height)` plus: `load_file(path)`, `page(path)`, `title`, `position((x, y))`, `center`, `frame`, `transparent`, `always_on_top`, `fullscreen`, `show`, `skip_taskbar`, `resizable`, `max_size(w, h)`, `minimizable`, `maximizable`, `closable`, `focusable`, `icon(path)`, `persist_state`, `shadow`, `kiosk`, `opacity`, `movable`, `fullscreenable` (chainable, take `&mut self`), and `set_menu(Menu)`, `set_context_menu(Menu)`, `set_tray(Tray)`.

### `ferron::menu`

- `Menu::new()`, `.item(label, accelerator, id)`, `.disabled_item(label, id)`, `.separator()`, `.submenu(label, Menu)`, `.on_click(id, callback)`, `.ids()`. An invalid accelerator is reported as an error at startup.
- `Tray::new()`, `.tooltip(&str)`, `.menu(Menu)`, `.on_click(cb)`, `.on_double_click(cb)`.

### `ferron::notification`

`Notification::new(title).body(text).show() -> Result<()>`.

## Lifecycle: relaunch and exit

| Rust | Behavior |
|---|---|
| `app::relaunch()` / `app::relaunch_with_args(args)` | Starts the app again when it exits; does not quit by itself |
| `app::exit(code)` | Ends at once, without `before-quit`/`will-quit` or saving window state |
| `app::resources_path()` | The `resources/` folder of the app |
| `app::version()` | `version` of `package.json` at build time |

These have no IPC method: the renderer cannot call them.

## Auto update (`ferron::updater`)

Only Rust starts an update. Feed and package URLs must be HTTPS (redirects too), the version must
be newer than the running one (pre-releases only with `allow_prerelease(true)`), and the package is discarded unless its ed25519 signature matches
the public key compiled into the app. The signature covers the app name, platform, version and
package hash. All calls block, so use a separate thread.

```rust
std::thread::spawn(|| -> Result<(), ferron::updater::UpdateError> {
    let updater = ferron::updater::Updater::new(
        "https://example.com/app/update-windows-x86_64.json",
        PUBLIC_KEY,        // 64 hex characters
        "my-app",          // "name" in package.json
        ferron::app::version(), // "version" in package.json
    )?;
    if let Some(update) = updater.check()? {
        update.download()?.install()?; // quits, then runs the installer
    }
    Ok(())
});
```

Publishing:

1. Create a private key once (32 random bytes in hex, e.g. `openssl rand -hex 32`) and keep it
   outside the repository, such as in a CI secret. Losing it means installed apps cannot update.
2. With `FERRON_UPDATE_KEY` set, `cargo run --manifest-path config/Cargo.toml --bin ferron-package -- --public-key`
   prints the public key to put in the app.
3. With `FERRON_UPDATE_KEY` and `FERRON_UPDATE_BASE_URL=https://example.com/app` set,
   `ferron build` also writes `dist/update-<os>-<arch>.json`. Upload it with the package.

`install()` starts the installer only after the quit goes through: a `before-quit` callback that
cancels it cancels the installation. It only runs the installer on Windows. On Linux it returns `ManualInstall` with the path
of the verified `.deb`. No update package is produced for macOS. Key rotation, delta updates and
download progress are not supported.

## Code signing

`ferron build` signs only when a certificate is given in the environment; a signing failure stops
the build. Never commit certificates or passwords.

| Variable | Use |
|---|---|
| `FERRON_SIGN_THUMBPRINT` | Windows: certificate in the user store (preferred) |
| `FERRON_SIGN_CERT`, `FERRON_SIGN_PASSWORD` | Windows: `.pfx` file. The password is passed to `signtool` on its command line, visible to other processes of the machine |
| `FERRON_SIGN_TIMESTAMP_URL` | Windows: RFC 3161 timestamp server of your certificate authority |
| `FERRON_SIGNTOOL` | Windows: path of `signtool.exe` when not in the Windows SDK or `PATH` |
| `FERRON_SIGN_IDENTITY` | macOS: identity passed to `codesign` |

Windows signs the app and the installer; the NSIS uninstaller stays unsigned. macOS notarization
and `.deb` repository signing are not done.

## Resources

Everything in the project's `resources/` folder is packaged, whatever the extension (hidden files,
links and names that look like secrets are still left out, including `.env`, `.db`, `.bak`, key
files and `id_*`). Only web files (by extension) in `resources/` are served to the page; the rest
is for Rust, through `app::resources_path()`. There is no archive format like ASAR:
files are installed as they are and can be read or changed on disk.

## Stores

Not supported yet. What is missing:

- **Mac App Store:** sandbox entitlements, provisioning profile, Apple distribution and installer
  certificates, a signed `.pkg`, a reverse-DNS identifier of your own (today `com.ferron.<name>`),
  `LSMinimumSystemVersion` and category in `Info.plist`, and the updater disabled.
- **Microsoft Store:** an MSIX package with its manifest and tile images, the publisher identity
  from Partner Center, WebView2 handling, and the updater disabled.
- **Snap:** a `snapcraft.yaml` with the GTK/WebKitGTK runtime, confinement plugs, store account,
  and the updater disabled.

## config.toml

```toml
name = "App"                 # display name
identifier = "dev.app"       # used for userData
html = "index.html"          # relative to config.toml

[window]
title, width, height, min_width, min_height, resizable, maximized, devtools,
x, y, center, frame, transparent, always_on_top, fullscreen, show, skip_taskbar,
max_width, max_height, parent, modal, minimizable, maximizable, closable,
focusable, icon, persist_state, shadow, title_bar_style, page, kiosk,
opacity, movable, fullscreenable, rounded_corners, background_material

[window.preferences]
preload, javascript, user_agent, zoom_hotkeys, autofill, partition

[session]
partition, incognito, proxy

[server]
enabled = false              # legacy TCP server
host = "127.0.0.1"
port = 3000                  # 0 = pick a free port

[security]
allowed_methods = [...]      # exact method names; default = app.* and window.* only
csp = "..."                  # Content-Security-Policy header
```

Every table rejects unknown keys.

## File protocol

Files are served from the project folder through `ferron://app/` (`http://ferron.localhost/` on Windows). Requests are percent-decoded and then confined to the project root: parent components, backslashes, drive letters and absolute paths return `403`; missing files return `404`; only `GET` and `HEAD` are accepted. Navigation away from the app origin is blocked.
