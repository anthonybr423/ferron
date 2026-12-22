# Changelog

## 0.3.0

### Added
- App lifecycle hooks and single instance lock, global shortcuts, secure storage, theme, screen and file-drop events.
- Cross-platform packaging (`ferron build --target`), hot reload in `ferron dev` and `ferron init --template`.

### Added
- GitHub Actions workflow running `cargo fmt --check`, `clippy -D warnings` and `cargo test --lib` on Windows and Linux, plus a CLI smoke test.
- `docs/API.md` with the full IPC, Rust and configuration reference.
- More tests for URL validation, native parameters, config parsing, allowlist matching, IPC and the `ferron://` protocol.

### Fixed
- `window.ferron.on` / `off` were documented but missing from the renderer bridge, so Rust events never arrived.
- `window.open` options could enable devtools from the renderer.
- `shell.openExternal` accepted URLs with an empty host such as `https://?x`.
- `shell.openPath` now also refuses `url`, `cpl`, `msc`, `scf` and `gadget` files.
- Clippy warnings in `menu.rs`.

### Documentation
- README now documents menu, tray, notifications, `[security]`, the allowlist and the `ferron://` protocol.

## 0.2.6
- Version bump with new configuration options and `[security]` section.

## 0.2.0
- Native APIs over IPC (dialog, shell, clipboard, `app.getPath`), extensible `ipc::handle`, events and `window.open`.
