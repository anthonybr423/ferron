# Ferron API reference

## JavaScript bridge

`window.ferron` is frozen and exposes:

| Member | Description |
| --- | --- |
| `invoke(method, params = {})` | Calls a Rust method. Returns a promise; rejects with an `Error` whose `code` is one of the error codes below |
| `on(event, callback)` | Subscribes to a Rust event. Returns an unsubscribe function |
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
| `window_open_failed` | `window.open` options were invalid or the window could not be created |

## IPC methods

Only methods in `allowed_methods` are callable. Default allowlist: every `app.*` and `window.*` method in the first two tables.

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
| `window.open` | any `[window]` option except `devtools` | id string of the new window |
| `window.close` | none | `null`; the app exits when the last window closes |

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
| `menu.context` | none | Shows the context menu set with `set_context_menu`; returns whether it was shown |

String parameters must not contain NUL bytes and are limited to 1,000,000 bytes.

## Rust API

### `ferron::app`

| Item | Description |
| --- | --- |
| `app::when_ready(create_window: impl FnOnce() -> BrowserWindow)` | Loads `config.toml`, builds the window and runs the event loop |
| `app::emit(event: &str, payload: serde_json::Value) -> bool` | Sends an event to every window; thread-safe; `false` if the app is not running |

### `ferron::ipc`

| Item | Description |
| --- | --- |
| `ipc::handle(method, |params: Value| -> Result<Value, String>)` | Registers or replaces a handler, like `ipcMain.handle`. `Err(msg)` rejects with `handler_error`. Register before `when_ready` |
| `IpcRequest`, `IpcResponse`, `IpcError` | Serializable wire types (`{ id, method, params }` / `{ id, result \| error }`) |

### `BrowserWindow`

`BrowserWindow::new(width, height)` plus: `load_file(path)`, `title`, `position((x, y))`, `center`, `frame`, `transparent`, `always_on_top`, `fullscreen`, `show`, `skip_taskbar`, `resizable` (chainable, take `&mut self`), and `set_menu(Menu)`, `set_context_menu(Menu)`, `set_tray(Tray)`.

### `ferron::menu`

- `Menu::new()`, `.item(label, accelerator, id)`, `.disabled_item(label, id)`, `.separator()`, `.submenu(label, Menu)`, `.on_click(id, callback)`, `.ids()`. An invalid accelerator is reported as an error at startup.
- `Tray::new()`, `.tooltip(&str)`, `.menu(Menu)`, `.on_click(cb)`, `.on_double_click(cb)`.

### `ferron::notification`

`Notification::new(title).body(text).show() -> Result<()>`.

## config.toml

```toml
name = "App"                 # display name
identifier = "dev.app"       # used for userData
html = "index.html"          # relative to config.toml

[window]
title, width, height, min_width, min_height, resizable, maximized, devtools,
x, y, center, frame, transparent, always_on_top, fullscreen, show, skip_taskbar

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
