use std::{
    collections::HashMap,
    sync::{Arc, LazyLock, RwLock},
};

use serde::{Deserialize, Serialize};
use serde_json::Value;

type Handler = Arc<dyn Fn(Value) -> Result<Value, String> + Send + Sync>;

static HANDLERS: LazyLock<RwLock<HashMap<String, Handler>>> = LazyLock::new(Default::default);

/// Registers a handler for `method`, like `ipcMain.handle`. Replaces any previous one.
pub fn handle<F>(method: &str, handler: F)
where
    F: Fn(Value) -> Result<Value, String> + Send + Sync + 'static,
{
    if let Ok(mut handlers) = HANDLERS.write() {
        handlers.insert(method.to_string(), Arc::new(handler));
    }
}

/// Whether the application registered its own handler for `method`.
pub(crate) fn is_registered(method: &str) -> bool {
    HANDLERS
        .read()
        .is_ok_and(|handlers| handlers.contains_key(method))
}

/// Runs a registered handler. Returns `None` when `method` is not registered.
pub(crate) fn dispatch(request: &IpcRequest) -> Option<IpcResponse> {
    let handler = HANDLERS.read().ok()?.get(&request.method)?.clone();
    let id = request.id.clone();
    Some(match handler(request.params.clone()) {
        Ok(result) => IpcResponse::success(id, result),
        Err(message) => IpcResponse::failure(id, "handler_error", message),
    })
}

/// Events delivered to the native event loop.
pub(crate) enum UiEvent {
    Request {
        window: tao::window::WindowId,
        request: IpcRequest,
    },
    /// A native menu item was activated. Only the runtime creates this, so the
    /// renderer cannot forge it through IPC.
    Menu {
        id: String,
    },
    /// The tray icon was clicked. Only the runtime creates this.
    Tray {
        event: &'static str,
    },
    Emit {
        event: String,
        payload: Value,
    },
    EmitTo {
        window: u32,
        event: String,
        payload: Value,
    },
    Window {
        window: u32,
        command: crate::native_window::WindowCommand,
    },
    SetBounds {
        window: u32,
        bounds: crate::windows::Bounds,
    },
    Web {
        window: u32,
        command: crate::web::WebCommand,
    },
    /// Something a page did. Only the runtime creates this.
    Page {
        window: tao::window::WindowId,
        event: crate::web::WebEvent,
    },
    /// A webview started loading a page.
    PageLoading {
        window: tao::window::WindowId,
    },
    /// Windows only: the foreground window of the desktop changed.
    #[cfg(windows)]
    ForegroundChanged,
    /// Dev only: an app file changed, reload every webview.
    Reload,
    Quit,
}

/// JavaScript that delivers an event to `window.ferron.on` listeners.
pub(crate) fn emit_script(event: &str, payload: &Value) -> String {
    format!(
        "window.__ferronEmit?.({}, {});",
        serde_json::to_string(event).unwrap_or_else(|_| "\"\"".into()),
        payload
    )
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct IpcRequest {
    pub id: String,
    pub method: String,
    #[serde(default = "empty_object")]
    pub params: Value,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct IpcResponse {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<IpcError>,
}

impl IpcResponse {
    pub fn success(id: String, result: Value) -> Self {
        Self {
            id,
            result: Some(result),
            error: None,
        }
    }

    pub fn failure(id: String, code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            id,
            result: None,
            error: Some(IpcError {
                code: code.into(),
                message: message.into(),
            }),
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct IpcError {
    pub code: String,
    pub message: String,
}

fn empty_object() -> Value {
    Value::Object(Default::default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_params_default_to_an_object() {
        let request: IpcRequest =
            serde_json::from_str(r#"{"id":"1","method":"app.info"}"#).unwrap();
        assert_eq!(request.params, serde_json::json!({}));
    }

    #[test]
    fn dispatch_ignores_unregistered_methods() {
        let request = IpcRequest {
            id: "1".into(),
            method: "test.missing".into(),
            params: Value::Null,
        };
        assert!(dispatch(&request).is_none());
    }

    #[test]
    fn dispatch_returns_handler_result_and_error() {
        handle("test.double", |params| {
            let n = params["n"].as_i64().ok_or("n required")?;
            Ok(serde_json::json!(n * 2))
        });
        let ok = IpcRequest {
            id: "1".into(),
            method: "test.double".into(),
            params: serde_json::json!({"n": 4}),
        };
        assert_eq!(
            dispatch(&ok).unwrap(),
            IpcResponse::success("1".into(), serde_json::json!(8))
        );
        let bad = IpcRequest {
            params: serde_json::json!({}),
            ..ok
        };
        let response = dispatch(&bad).unwrap();
        assert_eq!(response.error.unwrap().message, "n required");
    }

    #[test]
    fn emit_script_encodes_event_and_payload() {
        let script = emit_script("tick", &serde_json::json!({"n": 1}));
        assert_eq!(script, r#"window.__ferronEmit?.("tick", {"n":1});"#);
    }

    #[test]
    fn malformed_requests_fail_to_parse() {
        assert!(serde_json::from_str::<IpcRequest>(r#"{"method":"x"}"#).is_err());
        assert!(serde_json::from_str::<IpcRequest>("not json").is_err());
    }

    #[test]
    fn responses_omit_absent_fields() {
        let ok = serde_json::to_string(&IpcResponse::success("1".into(), Value::Null)).unwrap();
        assert!(!ok.contains("error"));
        let bad = serde_json::to_string(&IpcResponse::failure("1".into(), "c", "m")).unwrap();
        assert!(!bad.contains("result"));
    }

    #[test]
    fn handler_can_be_replaced() {
        handle("test.replace", |_| Ok(serde_json::json!(1)));
        handle("test.replace", |_| Ok(serde_json::json!(2)));
        let request = IpcRequest {
            id: "1".into(),
            method: "test.replace".into(),
            params: Value::Null,
        };
        assert_eq!(
            dispatch(&request).unwrap().result,
            Some(serde_json::json!(2))
        );
    }
}
