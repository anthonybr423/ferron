//! IPC methods the renderer may call.

use super::*;

/// The methods that need the whole window list. `None` for any other method.
pub(super) fn window_request(
    windows: &Windows,
    caller: WindowId,
    request: &IpcRequest,
) -> Option<IpcResponse> {
    let method = request.method.as_str();
    if !matches!(
        method,
        "window.getAll"
            | "window.fromId"
            | "window.getBounds"
            | "window.setBounds"
            | "window.setPreventClose"
    ) {
        return None;
    }
    let current = windows.get(&caller)?;
    let id = request.id.clone();
    let params = &request.params;
    let invalid = |message: String| IpcResponse::failure(id.clone(), "invalid_params", message);
    let target = match windows::parse_id(params) {
        Ok(target) => target,
        Err(message) => return Some(invalid(message.into())),
    };
    let found = match target {
        Some(key) => windows.values().find(|entry| entry.key == key),
        None => Some(current),
    };
    Some(match method {
        "window.getAll" => {
            let mut list: Vec<_> = windows.values().map(info).collect();
            list.sort_by_key(|window| window.id);
            let list: Vec<_> = list.iter().map(WindowInfo::to_json).collect();
            IpcResponse::success(id, json!(list))
        }
        "window.fromId" => match target {
            Some(_) => {
                IpcResponse::success(id, found.map_or(Value::Null, |entry| info(entry).to_json()))
            }
            None => invalid("`id` is required".into()),
        },
        "window.setPreventClose" => match params["value"].as_bool() {
            // Only for the calling window: a page cannot pin another one.
            Some(value) => {
                current.prevent_close.set(value);
                IpcResponse::success(id, Value::Null)
            }
            None => invalid("`value` must be a boolean".into()),
        },
        _ => {
            let Some(entry) = found else {
                return Some(invalid("no window with that `id`".into()));
            };
            if method == "window.getBounds" {
                match bounds_of(&entry.window) {
                    Some(bounds) => IpcResponse::success(id, json!(bounds)),
                    None => IpcResponse::failure(id, "native_error", "window position unavailable"),
                }
            } else {
                let parsed = BoundsPatch::parse(params)
                    .and_then(|patch| check_modal_bounds(entry, patch).map(|()| patch));
                match parsed {
                    Ok(patch) => match apply_bounds(&entry.window, patch) {
                        Ok(()) => IpcResponse::success(id, Value::Null),
                        Err(message) => IpcResponse::failure(id, "native_error", message),
                    },
                    Err(message) => invalid(message),
                }
            }
        }
    })
}

/// A modal opened by a page cannot be shrunk or moved out of sight.
pub(super) fn check_modal_bounds(entry: &WindowEntry, patch: BoundsPatch) -> Result<(), String> {
    if !(entry.renderer && entry.modal) {
        return Ok(());
    }
    let current = bounds_of(&entry.window).ok_or("window position unavailable")?;
    let width = patch.width.unwrap_or(current.width);
    let height = patch.height.unwrap_or(current.height);
    let screens: Vec<_> = entry
        .window
        .available_monitors()
        .map(screen_bounds)
        .collect();
    let visible = windows::title_bar_visible(
        patch.x.unwrap_or(current.x),
        patch.y.unwrap_or(current.y),
        width,
        &screens,
    );
    (windows::modal_size_ok(width, height) && visible)
        .then_some(())
        .ok_or_else(|| "a modal window must stay visible and not too small".into())
}

pub(super) fn handle_request(
    entry: &WindowEntry,
    request: &IpcRequest,
    app_info: &Value,
    server: Option<&Server>,
    identifier: &str,
    native: &NativeHandles,
    root: &Path,
) -> IpcResponse {
    let window = &entry.window;
    let id = request.id.clone();
    let params = &request.params;
    match request.method.as_str() {
        "app.info" => IpcResponse::success(id, app_info.clone()),
        "app.greet" => {
            let name = params["name"].as_str().unwrap_or("Developer");
            IpcResponse::success(
                id,
                json!({
                    "message": format!("Hello, {name}! This response came from Rust."),
                    "server": server.map(Server::origin),
                    "timestamp": std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|duration| duration.as_secs())
                        .unwrap_or_default(),
                }),
            )
        }
        "window.minimize" => {
            window.set_minimized(true);
            IpcResponse::success(id, Value::Null)
        }
        "window.maximize" => {
            window.set_maximized(!window.is_maximized());
            IpcResponse::success(id, json!(window.is_maximized()))
        }
        "window.restore" => {
            window.set_minimized(false);
            window.set_maximized(false);
            IpcResponse::success(id, Value::Null)
        }
        "window.isMaximized" => IpcResponse::success(id, json!(window.is_maximized())),
        "window.hide" => {
            window.set_visible(false);
            IpcResponse::success(id, Value::Null)
        }
        "window.show" => {
            window.set_visible(true);
            IpcResponse::success(id, Value::Null)
        }
        "window.focus" => {
            window.set_focus();
            IpcResponse::success(id, Value::Null)
        }
        "window.setAlwaysOnTop" => {
            window.set_always_on_top(params["value"].as_bool().unwrap_or(true));
            IpcResponse::success(id, Value::Null)
        }
        "window.setTitle" => match params["title"].as_str() {
            Some(title) => {
                window.set_title(title);
                IpcResponse::success(id, Value::Null)
            }
            None => IpcResponse::failure(id, "invalid_params", "`title` must be a string"),
        },
        "window.setSize" => match parse_size(params).filter(|(width, height)| {
            !(entry.renderer && entry.modal) || windows::modal_size_ok(*width, *height)
        }) {
            Some((width, height)) => {
                window.set_inner_size(LogicalSize::new(width, height));
                IpcResponse::success(id, Value::Null)
            }
            None => IpcResponse::failure(
                id,
                "invalid_params",
                "`width` and `height` are required (a modal cannot be tiny)",
            ),
        },
        "window.setFullScreen" => match params["value"].as_bool() {
            Some(value) => match native_window::set_fullscreen(
                window,
                entry.kiosk,
                entry.fullscreenable,
                value,
            ) {
                Ok(()) => IpcResponse::success(id, Value::Null),
                Err(message) => IpcResponse::failure(id, "unsupported", message),
            },
            None => IpcResponse::failure(id, "invalid_params", "`value` must be a boolean"),
        },
        "window.isFullScreen" => IpcResponse::success(id, json!(window.fullscreen().is_some())),
        "window.center" => {
            center_window(window);
            IpcResponse::success(id, Value::Null)
        }
        "window.setProgressBar" => match windows::parse_progress(params) {
            Ok((mode, percent)) => match set_progress(window, mode, percent) {
                Ok(()) => IpcResponse::success(id, Value::Null),
                Err(message) => IpcResponse::failure(id, "unsupported", message),
            },
            Err(message) => IpcResponse::failure(id, "invalid_params", message),
        },
        "window.setOverlayIcon" => {
            let icon = match &params["icon"] {
                Value::Null => Ok(None),
                value => value
                    .as_str()
                    .ok_or_else(|| "`icon` must be a path or null".to_string())
                    .and_then(|path| windows::app_icon_path(root, path))
                    .and_then(|path| load_icon(&path).map_err(|error| error.to_string()))
                    .map(Some),
            };
            match icon {
                #[cfg(windows)]
                Ok(icon) => {
                    use tao::platform::windows::WindowExtWindows;
                    window.set_overlay_icon(icon.as_ref());
                    IpcResponse::success(id, Value::Null)
                }
                #[cfg(not(windows))]
                Ok(_) => IpcResponse::failure(id, "unsupported", "overlay icons are Windows only"),
                Err(message) => IpcResponse::failure(id, "invalid_params", message),
            }
        }
        "theme.get" => IpcResponse::success(id, json!(system::theme_name(window.theme()))),
        "screen.getPrimaryDisplay" => match window.primary_monitor() {
            Some(monitor) => IpcResponse::success(id, system::display_json(&monitor, true)),
            None => IpcResponse::failure(id, "native_error", "no primary display"),
        },
        "screen.getAllDisplays" => IpcResponse::success(
            id,
            json!(system::all_displays(
                window.available_monitors(),
                window.primary_monitor()
            )),
        ),
        "menu.context" => IpcResponse::success(id, json!(native.show_context_menu(window))),
        "notification.show" => match Notification::from_params(params) {
            Ok(notification) => match notification.show() {
                Ok(()) => IpcResponse::success(id, Value::Null),
                Err(error) => IpcResponse::failure(id, "notification_failed", error.to_string()),
            },
            Err(message) => IpcResponse::failure(id, "invalid_params", message),
        },
        _ => match crate::native::dispatch(identifier, &request.method, params) {
            Some(Ok(result)) => IpcResponse::success(id, result),
            Some(Err((code, message))) => IpcResponse::failure(id, code, message),
            None => IpcResponse::failure(
                id,
                "method_not_found",
                format!("Unknown native method: {}", request.method),
            ),
        },
    }
}

/// The allowlist, plus the built-in `menu.context` (called by the runtime's
/// right-click script) when the app declared a context menu and kept the default
/// allowlist. A customized list, or an app handler under that name, is not widened.
pub(super) fn is_permitted(
    security: &SecurityConfig,
    method: &str,
    has_context_menu: bool,
    has_app_handler: bool,
) -> bool {
    security.is_allowed(method)
        || (method == "menu.context"
            && has_context_menu
            && !has_app_handler
            && security.allowed_methods == DEFAULT_METHODS)
}

pub(super) fn parse_size(params: &Value) -> Option<(u32, u32)> {
    let dimension = |key: &str| {
        params[key]
            .as_u64()
            .filter(|value| *value > 0)
            .and_then(|value| u32::try_from(value).ok())
    };
    Some((dimension("width")?, dimension("height")?))
}
