//! Native APIs exposed over IPC: dialog, shell, app paths and clipboard.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

pub type NativeError = (&'static str, String);
pub type NativeResult = Result<Value, NativeError>;

const MAX_TEXT: usize = 1_000_000;
const MAX_URL: usize = 8192;

fn invalid(message: impl Into<String>) -> NativeError {
    ("invalid_params", message.into())
}

fn failed(message: impl Into<String>) -> NativeError {
    ("native_error", message.into())
}

/// Returns `None` when the method is not a native API method.
pub fn dispatch(identifier: &str, method: &str, params: &Value) -> Option<NativeResult> {
    Some(match method {
        "dialog.openFile" => open_file(params),
        "dialog.saveFile" => save_file(params),
        "dialog.message" => message(params, rfd::MessageLevel::Info),
        "dialog.error" => message(params, rfd::MessageLevel::Error),
        "shell.openExternal" => open_external(params),
        "shell.openPath" => open_path(params),
        "shell.showItemInFolder" => show_item_in_folder(params),
        "app.getPath" => get_path(identifier, params),
        "clipboard.readText" => read_text(),
        "clipboard.writeText" => write_text(params),
        _ => return crate::system::dispatch(identifier, method, params),
    })
}

fn opt_str<'a>(params: &'a Value, key: &str) -> Result<Option<&'a str>, NativeError> {
    match params.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) if value.len() <= MAX_TEXT && !value.contains('\0') => {
            Ok(Some(value))
        }
        Some(_) => Err(invalid(format!(
            "`{key}` must be a string without NUL bytes"
        ))),
    }
}

fn req_str<'a>(params: &'a Value, key: &str) -> Result<&'a str, NativeError> {
    opt_str(params, key)?.ok_or_else(|| invalid(format!("`{key}` is required")))
}

type Filters = Vec<(String, Vec<String>)>;

fn filters(params: &Value) -> Result<Filters, NativeError> {
    let Some(value) = params.get("filters") else {
        return Ok(vec![]);
    };
    let list = value
        .as_array()
        .ok_or_else(|| invalid("`filters` must be an array"))?;
    list.iter()
        .map(|filter| {
            let name = filter["name"]
                .as_str()
                .ok_or_else(|| invalid("filter `name` must be a string"))?;
            let extensions = filter["extensions"]
                .as_array()
                .ok_or_else(|| invalid("filter `extensions` must be an array"))?
                .iter()
                .map(|ext| {
                    let ext = ext
                        .as_str()
                        .ok_or_else(|| invalid("extensions must be strings"))?;
                    if ext.is_empty() || !ext.chars().all(|c| c.is_ascii_alphanumeric() || c == '*')
                    {
                        return Err(invalid("invalid extension in filter"));
                    }
                    Ok(ext.to_string())
                })
                .collect::<Result<Vec<_>, _>>()?;
            Ok((name.to_string(), extensions))
        })
        .collect()
}

fn existing_dir(params: &Value) -> Result<Option<PathBuf>, NativeError> {
    Ok(opt_str(params, "defaultPath")?
        .map(PathBuf::from)
        .filter(|path| path.is_dir()))
}

fn base_dialog(params: &Value) -> Result<rfd::FileDialog, NativeError> {
    let mut dialog = rfd::FileDialog::new();
    if let Some(title) = opt_str(params, "title")? {
        dialog = dialog.set_title(title);
    }
    if let Some(dir) = existing_dir(params)? {
        dialog = dialog.set_directory(dir);
    }
    for (name, extensions) in filters(params)? {
        dialog = dialog.add_filter(name, &extensions);
    }
    Ok(dialog)
}

fn open_file(params: &Value) -> NativeResult {
    let dialog = base_dialog(params)?;
    let multiple = params["multiple"].as_bool().unwrap_or(false);
    let picked = match (params["directory"].as_bool().unwrap_or(false), multiple) {
        (true, true) => dialog.pick_folders(),
        (true, false) => dialog.pick_folder().map(|p| vec![p]),
        (false, true) => dialog.pick_files(),
        (false, false) => dialog.pick_file().map(|p| vec![p]),
    };
    Ok(match picked {
        None => json!({ "canceled": true, "paths": [] }),
        Some(paths) => json!({
            "canceled": false,
            "paths": paths.iter().map(|p| p.to_string_lossy()).collect::<Vec<_>>(),
        }),
    })
}

fn save_file(params: &Value) -> NativeResult {
    let mut dialog = base_dialog(params)?;
    if let Some(name) = opt_str(params, "defaultName")? {
        if name.contains(['/', '\\']) {
            return Err(invalid("`defaultName` must be a file name, not a path"));
        }
        dialog = dialog.set_file_name(name);
    }
    Ok(match dialog.save_file() {
        None => json!({ "canceled": true, "path": null }),
        Some(path) => json!({ "canceled": false, "path": path.to_string_lossy() }),
    })
}

fn message(params: &Value, level: rfd::MessageLevel) -> NativeResult {
    let default_title = match level {
        rfd::MessageLevel::Error => "Error",
        _ => "Message",
    };
    let title = opt_str(params, "title")?.unwrap_or(default_title);
    let body = opt_str(params, "message")?.unwrap_or("");
    rfd::MessageDialog::new()
        .set_level(level)
        .set_title(title)
        .set_description(body)
        .set_buttons(rfd::MessageButtons::Ok)
        .show();
    Ok(Value::Null)
}

/// Only http, https and mailto URLs may be opened externally.
pub fn validate_external_url(url: &str) -> Result<(), NativeError> {
    if url.is_empty() || url.len() > MAX_URL || url.chars().any(|c| c.is_control() || c == ' ') {
        return Err(invalid("invalid URL"));
    }
    let scheme = url.split_once(':').map(|(s, _)| s.to_ascii_lowercase());
    match scheme.as_deref() {
        Some("http" | "https") => {
            let rest = url.split_once("://").map(|(_, r)| r).unwrap_or("");
            let host = rest.split(['/', '?', '#']).next().unwrap_or("");
            if host.is_empty() || host.starts_with('@') {
                return Err(invalid("URL has no host"));
            }
            Ok(())
        }
        Some("mailto") if url.len() > "mailto:".len() => Ok(()),
        _ => Err(invalid("only http, https and mailto URLs are allowed")),
    }
}

fn open_external(params: &Value) -> NativeResult {
    let url = req_str(params, "url")?;
    validate_external_url(url)?;
    open::that_detached(url).map_err(|e| failed(e.to_string()))?;
    Ok(Value::Null)
}

fn existing_path(params: &Value) -> Result<PathBuf, NativeError> {
    let raw = req_str(params, "path")?;
    if raw.is_empty() {
        return Err(invalid("`path` must not be empty"));
    }
    let path = Path::new(raw);
    if !path.is_absolute() {
        return Err(invalid("`path` must be absolute"));
    }
    path.canonicalize()
        .map_err(|_| invalid("`path` does not exist"))
}

fn open_path(params: &Value) -> NativeResult {
    let path = existing_path(params)?;
    // Executable files are never launched, only folders and documents.
    if path.is_file() && is_executable_ext(&path) {
        return Err(invalid("refusing to open executable files"));
    }
    open::that_detached(&path).map_err(|e| failed(e.to_string()))?;
    Ok(Value::Null)
}

fn is_executable_ext(path: &Path) -> bool {
    const BLOCKED: &[&str] = &[
        "exe", "com", "bat", "cmd", "msi", "scr", "ps1", "vbs", "vbe", "js", "jse", "wsf", "hta",
        "lnk", "pif", "reg", "url", "cpl", "msc", "scf", "gadget", "dll", "sh", "command", "app",
        "jar", "appimage",
    ];
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| BLOCKED.contains(&e.to_ascii_lowercase().as_str()))
}

fn show_item_in_folder(params: &Value) -> NativeResult {
    let path = existing_path(params)?;
    reveal(&path).map_err(|e| failed(e.to_string()))?;
    Ok(Value::Null)
}

#[cfg(windows)]
fn reveal(path: &Path) -> std::io::Result<()> {
    use std::os::windows::process::CommandExt;
    // Strip the `\\?\` prefix from canonicalized paths; explorer does not accept it.
    let text = path.to_string_lossy();
    let text = text.strip_prefix(r"\\?\").unwrap_or(&text);
    // The path is a verified existing file, passed as one argument (no shell).
    std::process::Command::new("explorer.exe")
        .raw_arg(format!("/select,\"{text}\""))
        .spawn()
        .map(|_| ())
}

#[cfg(target_os = "macos")]
fn reveal(path: &Path) -> std::io::Result<()> {
    std::process::Command::new("open")
        .arg("-R")
        .arg(path)
        .spawn()
        .map(|_| ())
}

#[cfg(not(any(windows, target_os = "macos")))]
fn reveal(path: &Path) -> std::io::Result<()> {
    let dir = if path.is_dir() {
        path
    } else {
        path.parent().unwrap_or(path)
    };
    open::that_detached(dir)
}

/// Resolves a well-known directory name for the app.
pub fn resolve_path(identifier: &str, name: &str) -> Result<PathBuf, NativeError> {
    let missing = || failed(format!("path `{name}` is unavailable on this system"));
    match name {
        "home" => dirs::home_dir().ok_or_else(missing),
        "documents" => dirs::document_dir().ok_or_else(missing),
        "downloads" => dirs::download_dir().ok_or_else(missing),
        "appData" => dirs::data_dir().ok_or_else(missing),
        "temp" => Ok(std::env::temp_dir()),
        "userData" => {
            let folder = sanitize_identifier(identifier)?;
            dirs::data_dir().map(|d| d.join(folder)).ok_or_else(missing)
        }
        _ => Err(invalid(
            "unknown path name; use userData, documents, temp, appData, home or downloads",
        )),
    }
}

fn sanitize_identifier(identifier: &str) -> Result<String, NativeError> {
    let clean: String = identifier
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    if clean.is_empty() || clean.chars().all(|c| c == '.') {
        return Err(failed("app identifier is not usable as a folder name"));
    }
    Ok(clean)
}

fn get_path(identifier: &str, params: &Value) -> NativeResult {
    let name = req_str(params, "name")?;
    Ok(json!(resolve_path(identifier, name)?.to_string_lossy()))
}

fn read_text() -> NativeResult {
    let mut clipboard = arboard::Clipboard::new().map_err(|e| failed(e.to_string()))?;
    match clipboard.get_text() {
        Ok(text) => Ok(json!(text)),
        Err(arboard::Error::ContentNotAvailable) => Ok(json!("")),
        Err(error) => Err(failed(error.to_string())),
    }
}

fn write_text(params: &Value) -> NativeResult {
    let text = req_str(params, "text")?;
    let mut clipboard = arboard::Clipboard::new().map_err(|e| failed(e.to_string()))?;
    clipboard
        .set_text(text.to_string())
        .map_err(|e| failed(e.to_string()))?;
    Ok(Value::Null)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn err(method: &str, params: Value) -> bool {
        dispatch("a", method, &params).unwrap().is_err()
    }

    #[test]
    fn external_urls_are_restricted() {
        assert!(validate_external_url("https://example.com/a?b=1").is_ok());
        assert!(validate_external_url("HTTP://example.com").is_ok());
        assert!(validate_external_url("mailto:a@b.com").is_ok());
        for bad in [
            "file:///C:/Windows/System32/calc.exe",
            "javascript:alert(1)",
            "ms-msdt:/id",
            "calc.exe",
            "https://",
            "https:///x",
            "https://?q=1",
            "https://#frag",
            "https://@/x",
            "https://a.com && calc",
            "mailto:",
            "",
        ] {
            assert!(validate_external_url(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn paths_resolve_and_reject_unknown() {
        assert!(resolve_path("dev.x.app", "temp").is_ok());
        let user = resolve_path("dev.x.app", "userData").unwrap();
        assert!(user.ends_with("dev.x.app"));
        assert!(resolve_path("dev.x.app", "system").is_err());
    }

    #[test]
    fn identifier_is_sanitized() {
        assert_eq!(sanitize_identifier("../evil/app").unwrap(), ".._evil_app");
        assert!(sanitize_identifier("..").is_err());
        assert!(sanitize_identifier("").is_err());
    }

    #[test]
    fn params_are_validated() {
        assert!(err("shell.openExternal", json!({})));
        assert!(err("shell.openExternal", json!({"url": 5})));
        assert!(err("shell.openPath", json!({"path": "relative"})));
        assert!(err("shell.showItemInFolder", json!({"path": "/no/such/x"})));
        assert!(err("clipboard.writeText", json!({"text": 1})));
        assert!(err("app.getPath", json!({})));
        assert!(err("dialog.saveFile", json!({"defaultName": "../x"})));
        assert!(err(
            "dialog.openFile",
            json!({"filters": [{"name": "x", "extensions": ["a/b"]}]})
        ));
        assert!(dispatch("a", "nope", &json!({})).is_none());
    }

    #[test]
    fn executables_are_blocked() {
        assert!(is_executable_ext(Path::new("C:/x/run.EXE")));
        assert!(!is_executable_ext(Path::new("C:/x/doc.pdf")));
    }

    #[test]
    fn string_params_reject_nul_and_wrong_types() {
        assert!(req_str(&json!({"a": "x\0y"}), "a").is_err());
        assert!(req_str(&json!({"a": null}), "a").is_err());
        assert_eq!(req_str(&json!({"a": "ok"}), "a").unwrap(), "ok");
        assert_eq!(opt_str(&json!({}), "a").unwrap(), None);
    }

    #[test]
    fn filters_are_validated() {
        assert!(filters(&json!({})).unwrap().is_empty());
        assert!(filters(&json!({"filters": "x"})).is_err());
        assert!(filters(&json!({"filters": [{"name": "a"}]})).is_err());
        let ok = filters(&json!({"filters": [{"name": "Img", "extensions": ["png", "*"]}]}));
        assert_eq!(ok.unwrap()[0].1, vec!["png", "*"]);
    }

    #[test]
    fn open_path_rejects_missing_and_empty_paths() {
        assert!(err("shell.openPath", json!({"path": ""})));
        assert!(err("shell.openPath", json!({})));
    }

    #[test]
    fn get_path_rejects_unknown_names() {
        assert!(err("app.getPath", json!({"name": "../etc"})));
        assert!(
            dispatch("dev.x.app", "app.getPath", &json!({"name": "temp"}))
                .unwrap()
                .is_ok()
        );
    }
}
