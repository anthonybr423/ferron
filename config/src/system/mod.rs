//! Native system APIs exposed over IPC: global shortcuts, theme, screen and
//! secure storage. Parameters are validated before touching the OS.

pub mod menu;
pub(crate) mod native;
pub mod notification;

use std::{
    cell::RefCell,
    collections::HashMap,
    str::FromStr,
    sync::{LazyLock, Mutex},
};

use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState, hotkey::HotKey};
use serde_json::{Value, json};

use crate::native::{NativeError, NativeResult};

const MAX_ACCELERATOR: usize = 64;
const MAX_KEY: usize = 256;
const MAX_SECRET: usize = 1024;

fn invalid(message: impl Into<String>) -> NativeError {
    ("invalid_params", message.into())
}

fn failed(message: impl Into<String>) -> NativeError {
    ("native_error", message.into())
}

/// Returns `None` when the method does not belong to this module.
pub fn dispatch(identifier: &str, method: &str, params: &Value) -> Option<NativeResult> {
    Some(match method {
        "shortcut.register" => shortcut_register(params),
        "shortcut.unregister" => shortcut_unregister(params),
        "shortcut.isRegistered" => shortcut_is_registered(params),
        "secure.set" => secure_set(identifier, params),
        "secure.get" => secure_get(identifier, params),
        "secure.delete" => secure_delete(identifier, params),
        _ => return None,
    })
}

fn req_string<'a>(params: &'a Value, key: &str, max: usize) -> Result<&'a str, NativeError> {
    match params.get(key) {
        Some(Value::String(value))
            if !value.is_empty() && value.chars().count() <= max && !value.contains('\0') =>
        {
            Ok(value)
        }
        _ => Err(invalid(format!(
            "`{key}` must be a non-empty string of at most {max} characters without NUL bytes"
        ))),
    }
}

// ---------------------------------------------------------------- shortcuts

/// Parses an accelerator such as `Ctrl+Shift+K`. A modifier is required so a
/// plain key can never be hijacked system-wide.
pub fn parse_accelerator(text: &str) -> Result<HotKey, NativeError> {
    if text.is_empty()
        || text.len() > MAX_ACCELERATOR
        || !text.chars().all(|c| {
            c.is_ascii_alphanumeric()
                || matches!(
                    c,
                    '+' | '_'
                        | ' '
                        | '`'
                        | '-'
                        | '='
                        | '['
                        | ']'
                        | ';'
                        | '\''
                        | ','
                        | '.'
                        | '/'
                        | '\\'
                )
        })
    {
        return Err(invalid("invalid accelerator"));
    }
    let hotkey =
        HotKey::from_str(text).map_err(|e| invalid(format!("invalid accelerator: {e}")))?;
    if hotkey.mods.is_empty() {
        return Err(invalid("accelerator needs at least one modifier"));
    }
    Ok(hotkey)
}

struct Shortcuts {
    manager: GlobalHotKeyManager,
    keys: HashMap<String, HotKey>,
}

thread_local! {
    // The OS manager must live on the event loop thread.
    static SHORTCUTS: RefCell<Option<Shortcuts>> = const { RefCell::new(None) };
}

static NAMES: LazyLock<Mutex<HashMap<u32, String>>> = LazyLock::new(Default::default);

fn with_shortcuts<T>(
    action: impl FnOnce(&mut Shortcuts) -> Result<T, NativeError>,
) -> Result<T, NativeError> {
    SHORTCUTS.with(|cell| {
        let mut slot = cell.borrow_mut();
        if slot.is_none() {
            let manager = GlobalHotKeyManager::new().map_err(|e| failed(e.to_string()))?;
            GlobalHotKeyEvent::set_event_handler(Some(|event: GlobalHotKeyEvent| {
                if event.state != HotKeyState::Pressed {
                    return;
                }
                let name = NAMES.lock().ok().and_then(|n| n.get(&event.id).cloned());
                if let Some(accelerator) = name {
                    crate::app::emit("shortcut", json!({ "accelerator": accelerator }));
                }
            }));
            *slot = Some(Shortcuts {
                manager,
                keys: HashMap::new(),
            });
        }
        action(slot.as_mut().expect("initialized above"))
    })
}

fn shortcut_register(params: &Value) -> NativeResult {
    let text = req_string(params, "accelerator", MAX_ACCELERATOR)?;
    let hotkey = parse_accelerator(text)?;
    with_shortcuts(|state| {
        if state.keys.values().any(|k| k.id() == hotkey.id()) {
            return Ok(json!(true));
        }
        state
            .manager
            .register(hotkey)
            .map_err(|e| failed(e.to_string()))?;
        state.keys.insert(text.to_string(), hotkey);
        if let Ok(mut names) = NAMES.lock() {
            names.insert(hotkey.id(), text.to_string());
        }
        Ok(json!(true))
    })
}

fn shortcut_unregister(params: &Value) -> NativeResult {
    let text = req_string(params, "accelerator", MAX_ACCELERATOR)?;
    let hotkey = parse_accelerator(text)?;
    with_shortcuts(|state| {
        let Some(name) = state
            .keys
            .iter()
            .find(|(_, k)| k.id() == hotkey.id())
            .map(|(name, _)| name.clone())
        else {
            return Ok(json!(false));
        };
        state
            .manager
            .unregister(hotkey)
            .map_err(|e| failed(e.to_string()))?;
        state.keys.remove(&name);
        if let Ok(mut names) = NAMES.lock() {
            names.remove(&hotkey.id());
        }
        Ok(json!(true))
    })
}

fn shortcut_is_registered(params: &Value) -> NativeResult {
    let hotkey = parse_accelerator(req_string(params, "accelerator", MAX_ACCELERATOR)?)?;
    with_shortcuts(|state| Ok(json!(state.keys.values().any(|k| k.id() == hotkey.id()))))
}

// -------------------------------------------------------------------- theme

pub fn theme_name(theme: tao::window::Theme) -> &'static str {
    match theme {
        tao::window::Theme::Dark => "dark",
        _ => "light",
    }
}

// ------------------------------------------------------------------- screen

pub fn display_json(monitor: &tao::monitor::MonitorHandle, primary: bool) -> Value {
    let scale = monitor.scale_factor();
    let size = monitor.size();
    let position = monitor.position();
    json!({
        "name": monitor.name(),
        "primary": primary,
        "scaleFactor": scale,
        "bounds": { "x": position.x, "y": position.y, "width": size.width, "height": size.height },
    })
}

/// All displays; `primary` is decided by the caller-provided primary handle.
pub fn all_displays(
    monitors: impl Iterator<Item = tao::monitor::MonitorHandle>,
    primary: Option<tao::monitor::MonitorHandle>,
) -> Vec<Value> {
    monitors
        .map(|m| {
            let is_primary = primary.as_ref().is_some_and(|p| *p == m);
            display_json(&m, is_primary)
        })
        .collect()
}

// ------------------------------------------------------------ secure storage

fn service(identifier: &str) -> Result<String, NativeError> {
    if identifier.is_empty() || identifier.contains('\0') {
        return Err(failed("app identifier is not usable for secure storage"));
    }
    Ok(format!("ferron.{identifier}"))
}

fn entry(identifier: &str, params: &Value) -> Result<keyring::Entry, NativeError> {
    let key = req_string(params, "key", MAX_KEY)?;
    if key.chars().any(char::is_control) {
        return Err(invalid("`key` must not contain control characters"));
    }
    keyring::Entry::new(&service(identifier)?, key).map_err(|e| failed(e.to_string()))
}

fn secure_set(identifier: &str, params: &Value) -> NativeResult {
    let value = req_string(params, "value", MAX_SECRET)?;
    entry(identifier, params)?
        .set_password(value)
        .map_err(|e| failed(e.to_string()))?;
    Ok(Value::Null)
}

fn secure_get(identifier: &str, params: &Value) -> NativeResult {
    match entry(identifier, params)?.get_password() {
        Ok(value) => Ok(json!(value)),
        Err(keyring::Error::NoEntry) => Ok(Value::Null),
        Err(error) => Err(failed(error.to_string())),
    }
}

fn secure_delete(identifier: &str, params: &Value) -> NativeResult {
    match entry(identifier, params)?.delete_credential() {
        Ok(()) => Ok(json!(true)),
        Err(keyring::Error::NoEntry) => Ok(json!(false)),
        Err(error) => Err(failed(error.to_string())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accelerators_are_validated() {
        assert!(parse_accelerator("Ctrl+Shift+K").is_ok());
        assert!(parse_accelerator("Alt+F4").is_ok());
        for bad in [
            "",
            "K",
            "F5",
            "Ctrl+",
            "Ctrl+Nope",
            "Ctrl+K; calc",
            "a\0b",
            &"A+".repeat(40),
        ] {
            assert!(parse_accelerator(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn params_are_validated_before_the_os() {
        let bad = |m: &str, p: Value| dispatch("dev.x.app", m, &p).unwrap().is_err();
        assert!(bad("shortcut.register", json!({})));
        assert!(bad("shortcut.register", json!({"accelerator": 5})));
        assert!(bad("shortcut.isRegistered", json!({"accelerator": "K"})));
        assert!(bad("secure.set", json!({"key": "a"})));
        assert!(bad("secure.set", json!({"key": "", "value": "x"})));
        assert!(bad("secure.set", json!({"key": "a\nb", "value": "x"})));
        assert!(bad(
            "secure.set",
            json!({"key": "a", "value": "x".repeat(MAX_SECRET + 1)})
        ));
        assert!(bad("secure.get", json!({"key": 1})));
        assert!(bad("secure.delete", json!({})));
        assert!(dispatch("a", "nope", &json!({})).is_none());
    }

    #[test]
    fn service_is_namespaced_by_identifier() {
        assert_eq!(service("dev.x.app").unwrap(), "ferron.dev.x.app");
        assert!(service("").is_err());
    }

    #[test]
    fn theme_names() {
        assert_eq!(theme_name(tao::window::Theme::Dark), "dark");
        assert_eq!(theme_name(tao::window::Theme::Light), "light");
    }
}
