use std::{
    collections::HashMap,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{
        Arc, LazyLock, Mutex, RwLock,
        atomic::{AtomicU64, AtomicUsize, Ordering},
        mpsc,
    },
    thread,
};

use serde::{Deserialize, Serialize};
use serde_json::Value;

type Handler = Arc<dyn Fn(u32, Value) -> Result<Value, String> + Send + Sync>;
type Listener = Arc<dyn Fn(u32, Value) + Send + Sync>;

#[derive(Clone)]
struct Registered {
    handler: Handler,
    once: bool,
}

struct Subscription {
    id: u64,
    channel: String,
    listener: Listener,
    once: bool,
}

static HANDLERS: LazyLock<RwLock<HashMap<String, Registered>>> = LazyLock::new(Default::default);
static LISTENERS: Mutex<Vec<Subscription>> = Mutex::new(Vec::new());
static NEXT_LISTENER: AtomicU64 = AtomicU64::new(1);

/// Handlers running at the same time; a page cannot create threads without end.
const MAX_HANDLERS: usize = 64;
static RUNNING_HANDLERS: AtomicUsize = AtomicUsize::new(0);
/// Only one native dialog at a time.
static OPEN_DIALOGS: AtomicUsize = AtomicUsize::new(0);
/// Messages from `ferron.send` waiting for the listeners.
const MAX_QUEUED_MESSAGES: usize = 1024;

/// Registers a handler for `method`, like `ipcMain.handle`. Replaces any previous
/// one. It runs on a worker thread, so it may block without freezing the windows.
pub fn handle<F>(method: &str, handler: F)
where
    F: Fn(Value) -> Result<Value, String> + Send + Sync + 'static,
{
    register(method, Arc::new(move |_, params| handler(params)), false);
}

/// Like [`handle`], also receiving the id of the window that called.
pub fn handle_from<F>(method: &str, handler: F)
where
    F: Fn(u32, Value) -> Result<Value, String> + Send + Sync + 'static,
{
    register(method, Arc::new(handler), false);
}

/// Like [`handle`], removed by the first call, like `ipcMain.handleOnce`.
pub fn handle_once<F>(method: &str, handler: F)
where
    F: Fn(Value) -> Result<Value, String> + Send + Sync + 'static,
{
    register(method, Arc::new(move |_, params| handler(params)), true);
}

fn register(method: &str, handler: Handler, once: bool) {
    if let Ok(mut handlers) = HANDLERS.write() {
        handlers.insert(method.to_string(), Registered { handler, once });
    }
}

/// Removes the handler of `method`. Returns false when there was none.
pub fn remove_handler(method: &str) -> bool {
    HANDLERS
        .write()
        .is_ok_and(|mut handlers| handlers.remove(method).is_some())
}

/// Listens to `ferron.send(channel, params)`, like `ipcMain.on`. The callback
/// receives the sender window id. Listeners run one message at a time, in order,
/// outside the UI thread. Returns the id for [`remove_listener`].
pub fn on<F>(channel: &str, listener: F) -> u64
where
    F: Fn(u32, Value) + Send + Sync + 'static,
{
    subscribe(channel, Arc::new(listener), false)
}

/// Like [`on`], for the next message only.
pub fn once<F>(channel: &str, listener: F) -> u64
where
    F: Fn(u32, Value) + Send + Sync + 'static,
{
    subscribe(channel, Arc::new(listener), true)
}

fn subscribe(channel: &str, listener: Listener, once: bool) -> u64 {
    let id = NEXT_LISTENER.fetch_add(1, Ordering::Relaxed);
    if let Ok(mut listeners) = LISTENERS.lock() {
        listeners.push(Subscription {
            id,
            channel: channel.to_string(),
            listener,
            once,
        });
    }
    id
}

/// Removes one listener. Returns false when it is already gone.
pub fn remove_listener(id: u64) -> bool {
    LISTENERS.lock().is_ok_and(|mut listeners| {
        let before = listeners.len();
        listeners.retain(|entry| entry.id != id);
        listeners.len() != before
    })
}

pub fn remove_all_listeners(channel: &str) {
    if let Ok(mut listeners) = LISTENERS.lock() {
        listeners.retain(|entry| entry.channel != channel);
    }
}

/// Whether the application registered its own handler for `method`.
pub(crate) fn is_registered(method: &str) -> bool {
    HANDLERS
        .read()
        .is_ok_and(|handlers| handlers.contains_key(method))
}

/// The handler and whether it was a `handle_once` one, now removed.
fn take_handler(method: &str) -> Option<(Handler, bool)> {
    let found = HANDLERS.read().ok()?.get(method)?.clone();
    if !found.once {
        return Some((found.handler, false));
    }
    // Looked up again: only one call may consume it.
    let mut handlers = HANDLERS.write().ok()?;
    if handlers.get(method)?.once {
        handlers.remove(method).map(|entry| (entry.handler, true))
    } else {
        handlers
            .get(method)
            .map(|entry| (entry.handler.clone(), false))
    }
}

/// A slot in a limited group, released on drop.
pub(crate) struct Slot(&'static AtomicUsize);

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

pub(crate) fn take_slot(running: &'static AtomicUsize, max: usize) -> Option<Slot> {
    running
        .try_update(Ordering::SeqCst, Ordering::SeqCst, |count| {
            (count < max).then_some(count + 1)
        })
        .ok()
        .map(|_| Slot(running))
}

/// Runs `job` on a new thread; `fail` gets `value` back when it cannot start.
pub(crate) fn spawn_or<T: Send + 'static>(
    builder: thread::Builder,
    value: T,
    job: impl FnOnce(T) + Send + 'static,
    fail: impl FnOnce(T),
) {
    // Shared: a closure that never starts is dropped with what it owns.
    let shared = Arc::new(Mutex::new(Some(value)));
    let worker = shared.clone();
    let take = |value: &Mutex<Option<T>>| value.lock().ok().and_then(|mut value| value.take());
    let spawned = builder.spawn(move || {
        if let Some(value) = take(&worker) {
            job(value);
        }
    });
    if let Err(error) = spawned {
        eprintln!("Could not start a thread: {error}");
        if let Some(value) = take(&shared) {
            fail(value);
        }
    }
}

fn busy(id: String) -> IpcResponse {
    IpcResponse::failure(id, "busy", "Too many calls in progress")
}

/// Runs `job` on its own thread, holding `slot`, and hands the response to
/// `reply`, which is called exactly once. `unstarted` runs if there is no thread.
fn spawn_job<R: FnOnce(IpcResponse) + Send + 'static>(
    builder: thread::Builder,
    slot: Slot,
    id: String,
    job: impl FnOnce(String) -> IpcResponse + Send + 'static,
    reply: R,
    unstarted: impl FnOnce(),
) {
    let worker_id = id.clone();
    spawn_or(
        builder,
        (slot, reply),
        move |(slot, reply)| {
            let response = catch_unwind(AssertUnwindSafe(|| job(worker_id.clone())))
                .unwrap_or_else(|_| {
                    IpcResponse::failure(worker_id, "handler_error", "The handler panicked")
                });
            drop(slot);
            reply(response);
        },
        move |(slot, reply)| {
            drop(slot);
            unstarted();
            reply(busy(id));
        },
    );
}

fn ipc_thread() -> thread::Builder {
    thread::Builder::new().name("ferron-ipc".into())
}

/// Runs the registered handler of `request` for window `sender`. Returns false,
/// without calling `reply`, when the method has no handler.
pub(crate) fn dispatch(
    request: &IpcRequest,
    sender: u32,
    reply: impl FnOnce(IpcResponse) + Send + 'static,
) -> bool {
    dispatch_in(&RUNNING_HANDLERS, MAX_HANDLERS, request, sender, reply)
}

fn dispatch_in(
    running: &'static AtomicUsize,
    max: usize,
    request: &IpcRequest,
    sender: u32,
    reply: impl FnOnce(IpcResponse) + Send + 'static,
) -> bool {
    if !is_registered(&request.method) {
        return false;
    }
    // Before taking the handler: a refused call must not consume `handle_once`.
    let Some(slot) = take_slot(running, max) else {
        reply(busy(request.id.clone()));
        return true;
    };
    let Some((handler, once)) = take_handler(&request.method) else {
        return false;
    };
    let params = request.params.clone();
    let method = request.method.clone();
    let restore = once.then(|| handler.clone());
    spawn_job(
        ipc_thread(),
        slot,
        request.id.clone(),
        move |id| match handler(sender, params) {
            Ok(result) => IpcResponse::success(id, result),
            Err(message) => IpcResponse::failure(id, "handler_error", message),
        },
        reply,
        move || {
            if let (Some(handler), Ok(mut handlers)) = (restore, HANDLERS.write()) {
                handlers.entry(method).or_insert(Registered {
                    handler,
                    once: true,
                });
            }
        },
    );
    true
}

/// Runs a blocking native dialog call off the UI thread.
pub(crate) fn run_dialog(
    identifier: String,
    request: IpcRequest,
    reply: impl FnOnce(IpcResponse) + Send + 'static,
) {
    let Some(slot) = take_slot(&OPEN_DIALOGS, 1) else {
        reply(busy(request.id));
        return;
    };
    spawn_job(
        ipc_thread(),
        slot,
        request.id.clone(),
        move |id| match crate::native::dispatch(&identifier, &request.method, &request.params) {
            Some(Ok(result)) => IpcResponse::success(id, result),
            Some(Err((code, message))) => IpcResponse::failure(id, code, message),
            None => IpcResponse::failure(id, "method_not_found", "Unknown native method"),
        },
        reply,
        || {},
    );
}

type Message = (Vec<Listener>, u32, Value);

static QUEUE: LazyLock<mpsc::SyncSender<Message>> = LazyLock::new(|| {
    let (sender, receiver) = mpsc::sync_channel::<Message>(MAX_QUEUED_MESSAGES);
    let spawned = thread::Builder::new()
        .name("ferron-ipc-messages".into())
        .spawn(move || {
            for (listeners, window, params) in receiver {
                for listener in listeners {
                    if catch_unwind(AssertUnwindSafe(|| listener(window, params.clone()))).is_err()
                    {
                        eprintln!("An IPC listener panicked");
                    }
                }
            }
        });
    if let Err(error) = spawned {
        eprintln!("IPC messages are unavailable: {error}");
    }
    sender
});

/// Delivers a `ferron.send` message to the listeners of its channel.
pub(crate) fn deliver(sender: u32, channel: &str, params: Value) {
    deliver_to(&QUEUE, sender, channel, params);
}

fn deliver_to(queue: &mpsc::SyncSender<Message>, sender: u32, channel: &str, params: Value) {
    let Ok(mut subscriptions) = LISTENERS.lock() else {
        return;
    };
    let listeners: Vec<_> = subscriptions
        .iter()
        .filter(|entry| entry.channel == channel)
        .map(|entry| entry.listener.clone())
        .collect();
    if listeners.is_empty() {
        return;
    }
    // A dropped message must not consume the `once` listeners.
    if queue.try_send((listeners, sender, params)).is_ok() {
        subscriptions.retain(|entry| !(entry.once && entry.channel == channel));
    } else {
        eprintln!("Too many pending IPC messages; one was dropped");
    }
}

/// Events delivered to the native event loop.
pub(crate) enum UiEvent {
    Request {
        window: tao::window::WindowId,
        request: IpcRequest,
    },
    /// The answer of a call that ran outside the UI thread.
    Respond {
        window: tao::window::WindowId,
        response: IpcResponse,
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

    fn request(method: &str, params: Value) -> IpcRequest {
        IpcRequest {
            id: "1".into(),
            method: method.into(),
            params,
        }
    }

    fn call(method: &str, params: Value) -> Option<IpcResponse> {
        let (sender, receiver) = mpsc::channel();
        dispatch(&request(method, params), 7, move |response| {
            sender.send(response).unwrap();
        })
        .then(|| receiver.recv_timeout(WAIT).unwrap())
    }

    const WAIT: std::time::Duration = std::time::Duration::from_secs(5);

    #[test]
    fn dispatch_ignores_unregistered_methods() {
        assert!(call("test.missing", Value::Null).is_none());
    }

    #[test]
    fn dispatch_returns_handler_result_and_error() {
        handle("test.double", |params| {
            let n = params["n"].as_i64().ok_or("n required")?;
            Ok(serde_json::json!(n * 2))
        });
        assert_eq!(
            call("test.double", serde_json::json!({"n": 4})).unwrap(),
            IpcResponse::success("1".into(), serde_json::json!(8))
        );
        let response = call("test.double", serde_json::json!({})).unwrap();
        assert_eq!(response.error.unwrap().message, "n required");
    }

    #[test]
    fn handlers_do_not_block_the_caller_and_panics_are_answered() {
        let (release, wait) = mpsc::channel::<()>();
        let wait = Mutex::new(wait);
        handle("test.slow", move |_| {
            wait.lock()
                .unwrap()
                .recv_timeout(WAIT)
                .map_err(|e| e.to_string())?;
            Ok(Value::Null)
        });
        let (sender, receiver) = mpsc::channel();
        assert!(dispatch(
            &request("test.slow", Value::Null),
            1,
            move |response| {
                sender.send(response).unwrap();
            }
        ));
        // Returned while the handler still waits.
        release.send(()).unwrap();
        assert!(receiver.recv_timeout(WAIT).unwrap().error.is_none());
        handle("test.panic", |_| panic!("boom"));
        let response = call("test.panic", Value::Null).unwrap();
        assert_eq!(response.error.unwrap().code, "handler_error");
    }

    #[test]
    fn sender_once_and_remove() {
        handle_from("test.sender", |window, _| Ok(serde_json::json!(window)));
        assert_eq!(
            call("test.sender", Value::Null).unwrap().result,
            Some(serde_json::json!(7))
        );
        assert!(remove_handler("test.sender"));
        assert!(!remove_handler("test.sender"));
        assert!(call("test.sender", Value::Null).is_none());
        handle_once("test.once", |_| Ok(Value::Null));
        assert!(call("test.once", Value::Null).is_some());
        assert!(!is_registered("test.once"));
        assert!(call("test.once", Value::Null).is_none());
    }

    #[test]
    fn a_busy_answer_does_not_consume_handle_once() {
        static RUNNING: AtomicUsize = AtomicUsize::new(0);
        handle_once("test.busy-once", |_| Ok(Value::Null));
        let slot = take_slot(&RUNNING, 1).unwrap();
        let (sender, receiver) = mpsc::channel();
        let call = request("test.busy-once", Value::Null);
        assert!(dispatch_in(&RUNNING, 1, &call, 1, move |response| {
            sender.send(response).unwrap();
        }));
        let response = receiver.recv_timeout(WAIT).unwrap();
        assert_eq!(response.error.unwrap().code, "busy");
        assert!(is_registered("test.busy-once"));
        drop(slot);
        assert!(take_slot(&RUNNING, 1).is_some());
    }

    #[test]
    fn a_thread_that_cannot_start_still_answers() {
        static RUNNING: AtomicUsize = AtomicUsize::new(0);
        let (sender, receiver) = mpsc::channel();
        let (restored, was_restored) = mpsc::channel();
        // No system can reserve a stack this large.
        spawn_job(
            thread::Builder::new().stack_size(usize::MAX / 4),
            take_slot(&RUNNING, 1).unwrap(),
            "9".into(),
            |id| IpcResponse::success(id, Value::Null),
            move |response| sender.send(response).unwrap(),
            move || restored.send(()).unwrap(),
        );
        let response = receiver.recv_timeout(WAIT).unwrap();
        assert_eq!(response.error.unwrap().code, "busy");
        assert!(was_restored.recv_timeout(WAIT).is_ok());
        assert!(take_slot(&RUNNING, 1).is_some());
    }

    #[test]
    fn a_dropped_message_keeps_the_once_listener() {
        once("test.full", |_, _| {});
        let (queue, receiver) = mpsc::sync_channel(1);
        queue.try_send((Vec::new(), 0, Value::Null)).unwrap();
        deliver_to(&queue, 1, "test.full", Value::Null);
        receiver.recv().unwrap();
        deliver_to(&queue, 1, "test.full", Value::Null);
        assert_eq!(receiver.recv().unwrap().0.len(), 1);
        deliver_to(&queue, 1, "test.full", Value::Null);
        assert!(receiver.try_recv().is_err());
    }

    #[test]
    fn listeners_get_messages_in_order_until_removed() {
        let (sender, receiver) = mpsc::channel();
        let first = sender.clone();
        let id = on("test.send", move |window, params| {
            first.send(("on", window, params)).unwrap();
        });
        once("test.send", move |window, params| {
            sender.send(("once", window, params)).unwrap();
        });
        deliver(3, "test.send", serde_json::json!(1));
        deliver(3, "test.send", serde_json::json!(2));
        let got: Vec<_> = (0..3)
            .map(|_| receiver.recv_timeout(WAIT).unwrap())
            .map(|(kind, window, params)| (kind, window, params.as_i64().unwrap()))
            .collect();
        assert_eq!(got, [("on", 3, 1), ("once", 3, 1), ("on", 3, 2)]);
        assert!(remove_listener(id));
        assert!(!remove_listener(id));
        deliver(3, "test.send", Value::Null);
        assert!(receiver.recv_timeout(WAIT).is_err());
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
        assert_eq!(
            call("test.replace", Value::Null).unwrap().result,
            Some(serde_json::json!(2))
        );
    }
}
