//! Electron-style app lifecycle: quit hooks, readiness and single instance lock.

use std::{
    collections::hash_map::RandomState,
    ffi::OsString,
    hash::{BuildHasher, Hasher},
    io::{BufRead, BufReader, Write},
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use serde_json::{Value, json};

type Guard = Box<dyn Fn() -> bool + Send>;
type Hook = Box<dyn Fn() + Send>;

static READY: AtomicBool = AtomicBool::new(false);
static BEFORE_QUIT: Mutex<Vec<Guard>> = Mutex::new(Vec::new());
static WILL_QUIT: Mutex<Vec<Hook>> = Mutex::new(Vec::new());
static ALL_CLOSED: Mutex<Vec<Hook>> = Mutex::new(Vec::new());
type SecondHook = Box<dyn Fn(&[String]) + Send>;
static SECOND_INSTANCE: Mutex<Vec<SecondHook>> = Mutex::new(Vec::new());
static LOCK_HELD: AtomicBool = AtomicBool::new(false);
static RELAUNCH: Mutex<Option<Vec<OsString>>> = Mutex::new(None);
static ON_EXIT: Mutex<Option<Hook>> = Mutex::new(None);

/// Starts the app again, with the same arguments, when it exits. Like in
/// Electron it does not quit by itself: call `app::quit()` or `app::exit()`.
pub fn relaunch() {
    relaunch_with_args(std::env::args_os().skip(1).collect());
}

/// Like [`relaunch`] with other arguments.
pub fn relaunch_with_args(args: Vec<OsString>) {
    if let Ok(mut pending) = RELAUNCH.lock() {
        *pending = Some(args);
    }
}

/// Ends the process at once: no `before-quit` or `will-quit` callbacks and no
/// saved window state.
pub fn exit(code: i32) -> ! {
    finish_quit();
    std::process::exit(code);
}

/// Runs `task` as the very last thing of a quit that was not cancelled, instead
/// of a pending relaunch.
pub(crate) fn run_on_exit(task: impl Fn() + Send + 'static) {
    if let Ok(mut pending) = ON_EXIT.lock() {
        *pending = Some(Box::new(task));
    }
}

fn take_exit_task() -> Option<Hook> {
    ON_EXIT.lock().ok().and_then(|mut pending| pending.take())
}

/// Called once the state is saved and the server stopped, right before exiting.
pub(crate) fn finish_quit() {
    if let Some(task) = take_exit_task() {
        // An installer replaces the program: starting it again would block that.
        task();
        return;
    }
    let Some(args) = RELAUNCH.lock().ok().and_then(|mut pending| pending.take()) else {
        return;
    };
    // Otherwise the new instance would find this one still holding the lock.
    if LOCK_HELD.swap(false, Ordering::SeqCst) {
        let _ = std::fs::remove_file(lock_path(&crate::app::current_config().identifier));
    }
    let started = std::env::current_exe()
        .and_then(|program| std::process::Command::new(program).args(args).spawn());
    if let Err(error) = started {
        eprintln!("Could not relaunch the application: {error}");
    }
}

pub(crate) fn set_ready() {
    READY.store(true, Ordering::SeqCst);
}

pub fn is_ready() -> bool {
    READY.load(Ordering::SeqCst)
}

/// Runs before quitting; return `false` from any callback to cancel the quit.
pub fn on_before_quit(callback: impl Fn() -> bool + Send + 'static) {
    push(&BEFORE_QUIT, Box::new(callback));
}

/// Runs once the quit can no longer be cancelled.
pub fn on_will_quit(callback: impl Fn() + Send + 'static) {
    push(&WILL_QUIT, Box::new(callback));
}

/// When registered, the app no longer exits automatically after the last
/// window closes; call `app::quit()` yourself.
pub fn on_window_all_closed(callback: impl Fn() + Send + 'static) {
    push(&ALL_CLOSED, Box::new(callback));
}

/// Runs in the first instance when another one is started.
pub fn on_second_instance(callback: impl Fn(&[String]) + Send + 'static) {
    push(&SECOND_INSTANCE, Box::new(callback));
}

fn push<T>(list: &Mutex<Vec<T>>, item: T) {
    if let Ok(mut guard) = list.lock() {
        guard.push(item);
    }
}

/// Returns false when a `before-quit` callback cancelled the quit.
pub(crate) fn begin_quit() -> bool {
    let allowed = BEFORE_QUIT
        .lock()
        .map(|guard| guard.iter().all(|guard| guard()))
        .unwrap_or(true);
    if !allowed {
        // A cancelled quit also cancels the installer waiting for it.
        drop(take_exit_task());
        return false;
    }
    if let Ok(guard) = WILL_QUIT.lock() {
        guard.iter().for_each(|hook| hook());
    }
    true
}

/// Called when the last window closed. Returns true if the app should quit.
pub(crate) fn window_all_closed() -> bool {
    let Ok(guard) = ALL_CLOSED.lock() else {
        return true;
    };
    if guard.is_empty() {
        return true;
    }
    guard.iter().for_each(|hook| hook());
    false
}

fn notify_second_instance(argv: &[String]) {
    if let Ok(guard) = SECOND_INSTANCE.lock() {
        guard.iter().for_each(|callback| callback(argv));
    }
    crate::app::emit("second-instance", json!({ "argv": argv }));
}

fn lock_path(identifier: &str) -> PathBuf {
    let safe: String = identifier
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    std::env::temp_dir().join(format!("ferron-{safe}.lock"))
}

fn token() -> String {
    let mut hasher = RandomState::new().build_hasher();
    hasher.write_u32(std::process::id());
    format!(
        "{:016x}{:016x}",
        hasher.finish(),
        RandomState::new().build_hasher().finish()
    )
}

/// Tries to become the only instance. Returns false when another instance is
/// running; it is notified with this process's argv and this one should exit.
pub fn request_single_instance_lock() -> bool {
    if LOCK_HELD.load(Ordering::SeqCst) {
        return true;
    }
    let identifier = crate::app::current_config().identifier;
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let acquired = acquire(&lock_path(&identifier), &argv, notify_second_instance);
    if acquired {
        LOCK_HELD.store(true, Ordering::SeqCst);
    }
    acquired
}

fn acquire(path: &Path, argv: &[String], on_second: fn(&[String])) -> bool {
    if let Some((port, secret)) = std::fs::read_to_string(path)
        .ok()
        .and_then(|c| parse_lock(&c))
        && send_argv(port, &secret, argv)
    {
        return false;
    }
    let Ok(listener) = TcpListener::bind(("127.0.0.1", 0)) else {
        return true;
    };
    let Ok(addr) = listener.local_addr() else {
        return true;
    };
    let secret = token();
    if std::fs::write(path, format!("{}\n{secret}", addr.port())).is_err() {
        return true;
    }
    restrict_permissions(path);
    std::thread::spawn(move || serve(listener, &secret, on_second));
    true
}

#[cfg(unix)]
fn restrict_permissions(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
}

#[cfg(not(unix))]
fn restrict_permissions(_: &Path) {}

fn parse_lock(content: &str) -> Option<(u16, String)> {
    let mut lines = content.lines();
    let port = lines.next()?.trim().parse().ok()?;
    let secret = lines.next()?.trim().to_string();
    (!secret.is_empty()).then_some((port, secret))
}

fn send_argv(port: u16, secret: &str, argv: &[String]) -> bool {
    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], port));
    let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_millis(500)) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let message = json!({ "token": secret, "argv": argv });
    if writeln!(stream, "{message}").is_err() {
        return false;
    }
    let mut reply = String::new();
    BufReader::new(stream).read_line(&mut reply).is_ok() && reply.trim() == "ok"
}

fn serve(listener: TcpListener, secret: &str, on_second: fn(&[String])) {
    for stream in listener.incoming().flatten() {
        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
        let mut line = String::new();
        let mut reader = BufReader::new(&stream);
        if reader
            .by_ref()
            .take(64 * 1024)
            .read_line(&mut line)
            .is_err()
        {
            continue;
        }
        let Ok(message) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if message["token"].as_str() != Some(secret) {
            continue;
        }
        let argv: Vec<String> = message["argv"]
            .as_array()
            .map(|items| {
                items
                    .iter()
                    .filter_map(|v| v.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default();
        let _ = (&stream).write_all(b"ok\n");
        on_second(&argv);
    }
}

use std::io::Read;

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    static SEEN: Mutex<Vec<Vec<String>>> = Mutex::new(Vec::new());
    static COUNT: AtomicUsize = AtomicUsize::new(0);

    fn record(argv: &[String]) {
        SEEN.lock().unwrap().push(argv.to_vec());
        COUNT.fetch_add(1, Ordering::SeqCst);
    }

    #[test]
    fn parses_lock_contents() {
        assert_eq!(parse_lock("123\nabc"), Some((123, "abc".into())));
        assert_eq!(parse_lock("x\nabc"), None);
        assert_eq!(parse_lock("123"), None);
    }

    #[test]
    fn lock_path_is_sanitized() {
        let path = lock_path("com.ex/ample app");
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        assert_eq!(name, "ferron-com.ex_ample_app.lock");
    }

    #[test]
    fn second_instance_notifies_first_and_exits() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.lock");
        assert!(acquire(&path, &[], record));
        let argv = vec!["--flag".to_string(), "file.txt".to_string()];
        assert!(!acquire(&path, &argv, record));
        for _ in 0..50 {
            if COUNT.load(Ordering::SeqCst) > 0 {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(SEEN.lock().unwrap().last(), Some(&argv));
    }

    #[test]
    fn wrong_token_is_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("b.lock");
        assert!(acquire(&path, &[], record));
        let (port, _) = parse_lock(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert!(!send_argv(port, "wrong", &["x".into()]));
    }

    #[test]
    fn stale_lock_is_taken_over() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("c.lock");
        std::fs::write(&path, "1\nstale").unwrap();
        assert!(acquire(&path, &[], record));
    }

    #[test]
    fn before_quit_can_cancel() {
        relaunch_with_args(vec!["--one".into()]);
        relaunch_with_args(vec!["--two".into()]);
        assert_eq!(
            RELAUNCH.lock().unwrap().take(),
            Some(vec![OsString::from("--two")])
        );
        on_before_quit(|| false);
        static INSTALLED: AtomicBool = AtomicBool::new(false);
        run_on_exit(|| INSTALLED.store(true, Ordering::SeqCst));
        assert!(!begin_quit());
        assert!(take_exit_task().is_none());
        assert!(!INSTALLED.load(Ordering::SeqCst));
        BEFORE_QUIT.lock().unwrap().clear();
        static RAN: AtomicBool = AtomicBool::new(false);
        on_will_quit(|| RAN.store(true, Ordering::SeqCst));
        assert!(begin_quit());
        assert!(RAN.load(Ordering::SeqCst));
        run_on_exit(|| INSTALLED.store(true, Ordering::SeqCst));
        relaunch();
        finish_quit();
        assert!(INSTALLED.load(Ordering::SeqCst));
        // The installer replaced the relaunch, which is discarded here.
        assert!(RELAUNCH.lock().unwrap().take().is_some());
        WILL_QUIT.lock().unwrap().clear();
    }

    #[test]
    fn window_all_closed_defaults_to_quit() {
        ALL_CLOSED.lock().unwrap().clear();
        assert!(window_all_closed());
        on_window_all_closed(|| {});
        assert!(!window_all_closed());
        ALL_CLOSED.lock().unwrap().clear();
    }

    #[test]
    fn ready_flag() {
        set_ready();
        assert!(is_ready());
    }
}
