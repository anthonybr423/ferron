//! The JavaScript side of the IPC: the injected bridge and replies.

use super::*;

pub(super) fn emit(webview: &WebView, name: &str, detail: &Value) {
    let _ = webview.evaluate_script(&format!(
        "window.dispatchEvent(new CustomEvent({}, {{ detail: {detail} }}));",
        serde_json::to_string(name).unwrap_or_default()
    ));
}

pub(super) fn respond(webview: &WebView, response: IpcResponse) {
    match serde_json::to_string(&response) {
        Ok(response) => {
            let _ = webview.evaluate_script(&format!("window.__ferronReceive?.({response});"));
        }
        Err(error) => eprintln!("Could not serialize renderer response: {error}"),
    }
}

pub(super) fn bridge_script() -> String {
    format!(
        r#"(() => {{
  const pending = new Map();
  let nextId = 0;
  const invoke = (method, params = {{}}) => new Promise((resolve, reject) => {{
    if (typeof method !== 'string' || !method) {{
      reject(new TypeError('An IPC method name is required'));
      return;
    }}
    const id = `${{Date.now()}}-${{++nextId}}`;
    pending.set(id, {{ resolve, reject }});
    window.ipc.postMessage(JSON.stringify({{ id, method, params }}));
  }});
  const send = (channel, params = {{}}) => {{
    if (typeof channel !== 'string' || !channel) {{
      throw new TypeError('An IPC channel name is required');
    }}
    window.ipc.postMessage(JSON.stringify({{ id: '', method: channel, params }}));
  }};
  window.__ferronReceive = (response) => {{
    const request = pending.get(response.id);
    if (!request) return;
    pending.delete(response.id);
    if (response.error) {{
      const error = new Error(response.error.message);
      error.code = response.error.code;
      request.reject(error);
    }} else {{
      request.resolve(response.result);
    }}
  }};
  const listeners = new Map();
  const off = (event, callback) => {{
    if (callback === undefined) listeners.delete(event);
    else listeners.get(event)?.delete(callback);
  }};
  const on = (event, callback) => {{
    if (typeof event !== 'string' || typeof callback !== 'function') {{
      throw new TypeError('on(event, callback) requires a name and a function');
    }}
    if (!listeners.has(event)) listeners.set(event, new Set());
    listeners.get(event).add(callback);
    return () => off(event, callback);
  }};
  window.__ferronEmit = (event, payload) => {{
    for (const callback of [...(listeners.get(event) ?? [])]) {{
      try {{ callback(payload); }} catch (error) {{ console.error(error); }}
    }}
  }};
  Object.defineProperty(window, 'ferron', {{
    value: Object.freeze({{ invoke, send, on, off, platform: {} }}),
  }});
}})();"#,
        serde_json::to_string(std::env::consts::OS).unwrap_or_else(|_| "\"unknown\"".into())
    )
}
