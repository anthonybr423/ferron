# Changelog

One entry per version published in `package.json`.

## 0.4.5 - 2026-12-29

### Changed
- The first build is much faster: lighter clipboard and HTTPS dependencies, no debug info for dependencies.
- The updater uses `ring` for TLS, which has no post-quantum key exchange; updates are still signature checked.

### Fixed
- `ferron test` failed in newly created projects.

## 0.4.4 - 2026-12-29

### Added
- `ferron init --bare` copies only `config/`.

### Changed
- Framework templates use the counter screen, with the Ferron and framework logos.
- New `ferron init` menu and output.

## 0.4.3 - 2026-12-29

### Fixed
- Updated application icon.

## 0.4.2 - 2026-12-29

### Changed
- New starter identity; the counter button talks to Rust over IPC.
- `ferron init` adds `icon.ico` to the project.
- Smaller starter `main.rs` and `config.toml`: fewer IPC methods are allowed by default.

## 0.4.1 - 2026-12-29
- Published to npm by GitHub Actions (Trusted Publishing). No runtime changes.

## 0.4.0 - 2026-12-28

### Added
- `ferron init` asks for the front end; new React + TypeScript template.
- Window events, cancelable `close`, modal and child windows, kiosk, opacity and more window options.
- Page per window, `loadURL`, history, zoom, print, PDF and capture.
- Async IPC handlers, `ferron.send`, preload scripts, session, downloads, permissions and custom protocols.
- Signed auto-updater, `relaunch`/`exit`, code signing and the `resources/` folder.

### Changed
- Downloads and permissions are refused unless a Rust callback allows them.
- The browser `window.open` returns `null`; app pages open as Ferron windows.
- Runtime sources are grouped under `config/src/`.

### Fixed
- The renderer could forge native menu and tray events.
- Navigation origin was compared by prefix.
- Packages only carried `index.html`, and the installer used fixed name and version.

## 0.3.0 - 2026-12-22

### Added
- App lifecycle hooks and single instance lock.
- Global shortcuts, secure storage, theme, screen and file-drop events.
- `ferron build --target`, with `.deb` on Linux and `.app` on macOS; PNG application icons.
- Hot reload in `ferron dev`, `ferron init --template` (vanilla, React, Vue, Svelte) and `ferron.d.ts`.
- CI on Windows and Linux, `docs/API.md`, this changelog and more tests.

### Fixed
- `window.ferron.on` / `off` were missing from the renderer bridge, so Rust events never arrived.
- `window.open` options could enable devtools from the renderer.
- `shell.openExternal` accepted URLs with an empty host such as `https://?x`.
- `shell.openPath` now also refuses `url`, `cpl`, `msc`, `scf` and `gadget` files.

## 0.2.6 - 2026-12-15

### Added
- Window controls: more `[window]` options, `BrowserWindow` setters, new `window.*` methods and `window.open`.
- Native menus, tray and notifications.
- Custom IPC handlers and events (`ipc::handle`).
- Native APIs: dialog, shell, clipboard and `app.getPath`.
- `[security]` section with the IPC allowlist and CSP.

### Changed
- Files are served through the `ferron://` protocol; the local TCP server is disabled by default.
- Unknown keys in `config.toml` are rejected.

### Fixed
- Default identifier and crate version alignment.

## 0.2.5 - 2026-12-14
- New application icon.
- `package.json` fix.

## 0.2.4 - 2026-12-14
- README banner loads from an absolute URL, so it shows outside GitHub.
- Added `repository` to `package.json`.

## 0.2.3 - 2026-12-14
- New application icon and `package.json` version fix.

## 0.2.2 - 2026-12-14
- First release: desktop runtime on `tao` + `wry` with `BrowserWindow`, `config.toml`, the `ferron` CLI and a Windows installer built with NSIS.
