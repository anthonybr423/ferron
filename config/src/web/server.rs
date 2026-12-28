use std::{
    fs,
    io::{BufRead, BufReader, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    path::{Component, Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::Duration,
};

use percent_encoding::percent_decode_str;

use crate::{
    config::ServerConfig,
    error::{Error, Result},
};

pub struct Server {
    address: SocketAddr,
    shutdown: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Server {
    pub fn start(config: &ServerConfig, html: &Path) -> Result<Self> {
        let address = format!("{}:{}", config.host, config.port);
        let listener = TcpListener::bind(&address).map_err(|source| Error::ServerBind {
            address: address.clone(),
            source,
        })?;
        listener.set_nonblocking(true).map_err(Error::ServerIo)?;
        let address = listener.local_addr().map_err(Error::ServerIo)?;
        let shutdown = Arc::new(AtomicBool::new(false));
        let thread_shutdown = Arc::clone(&shutdown);
        let html = html.to_path_buf();
        let root = html
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .to_path_buf();

        let handle = thread::Builder::new()
            .name("ferron-http".into())
            .spawn(move || {
                while !thread_shutdown.load(Ordering::Relaxed) {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            let html = html.clone();
                            let root = root.clone();
                            thread::spawn(move || handle_connection(stream, &html, &root));
                        }
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(10));
                        }
                        Err(error) => {
                            eprintln!("Rust server accept error: {error}");
                            break;
                        }
                    }
                }
            })
            .map_err(Error::ServerIo)?;

        Ok(Self {
            address,
            shutdown,
            thread: Some(handle),
        })
    }

    pub fn origin(&self) -> String {
        format!("http://{}", self.address)
    }

    pub fn shutdown(&self) {
        self.shutdown.store(true, Ordering::Relaxed);
        let _ = TcpStream::connect(self.address);
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.shutdown();
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

fn handle_connection(stream: TcpStream, html: &Path, root: &Path) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let mut writer = match stream.try_clone() {
        Ok(writer) => writer,
        Err(_) => return,
    };
    let mut reader = BufReader::new(stream);
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).is_err() || request_line.len() > 8192 {
        return;
    }

    let mut header = String::new();
    for _ in 0..64 {
        header.clear();
        match reader.read_line(&mut header) {
            Ok(0) => break,
            Ok(_) if header == "\r\n" || header == "\n" => break,
            Ok(_) if header.len() <= 8192 => {}
            _ => return,
        }
    }

    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or_default();
    let target = parts.next().unwrap_or_default();
    if method != "GET" && method != "HEAD" {
        write_response(&mut writer, 405, "text/plain", b"Method not allowed", false);
        return;
    }

    let head = method == "HEAD";
    let (status, content_type, body) = load(root, html, target);
    write_response(&mut writer, status, content_type, &body, head);
}

/// Resolves a request target to `(status, content type, body)`, confined to `root`.
pub(crate) fn load(root: &Path, html: &Path, target: &str) -> (u16, &'static str, Vec<u8>) {
    let encoded_path = target
        .split(['?', '#'])
        .next()
        .unwrap_or("/")
        .trim_start_matches('/');
    let decoded = percent_decode_str(encoded_path).decode_utf8_lossy();
    let path = if decoded.is_empty() {
        html.to_path_buf()
    } else {
        match safe_path(root, &decoded) {
            Some(path) if path.is_dir() => path.join("index.html"),
            Some(path) => path,
            None => return (403, "text/plain", b"Forbidden".to_vec()),
        }
    };
    if is_private_resource(root, &path) {
        return (404, "text/plain", b"File not found".to_vec());
    }
    match fs::read(&path) {
        Ok(body) => (200, content_type(&path), body),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            (404, "text/plain", b"File not found".to_vec())
        }
        Err(_) => (500, "text/plain", b"Internal error".to_vec()),
    }
}

/// Files in `resources/` that are not web files are for the Rust side only.
/// Compares canonical paths: Windows accepts several spellings of a folder.
fn is_private_resource(root: &Path, path: &Path) -> bool {
    let (Ok(file), Ok(resources)) = (path.canonicalize(), root.join("resources").canonicalize())
    else {
        return false;
    };
    file.starts_with(resources)
        && !file
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| crate::bundle::is_web_file(&name.to_ascii_lowercase()))
}

pub(crate) fn safe_path(root: &Path, relative: &str) -> Option<PathBuf> {
    let mut result = root.to_path_buf();
    for component in Path::new(relative).components() {
        match component {
            Component::Normal(part) => {
                if part.to_string_lossy().contains(['\\', ':']) {
                    return None;
                }
                result.push(part)
            }
            Component::CurDir | Component::RootDir => {}
            _ => return None,
        }
    }
    Some(result)
}

fn content_type(path: &Path) -> &'static str {
    let extension = path
        .extension()
        .and_then(|value| value.to_str())
        .map(str::to_ascii_lowercase);
    match extension.as_deref() {
        Some("html" | "htm") => "text/html; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("js" | "mjs") => "text/javascript; charset=utf-8",
        Some("json") => "application/json; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("woff") => "font/woff",
        Some("woff2") => "font/woff2",
        Some("ttf") => "font/ttf",
        Some("otf") => "font/otf",
        Some("eot") => "application/vnd.ms-fontobject",
        Some("avif") => "image/avif",
        Some("bmp") => "image/bmp",
        Some("wasm") => "application/wasm",
        Some("ico") => "image/x-icon",
        _ => "application/octet-stream",
    }
}

fn write_response(
    stream: &mut TcpStream,
    status: u16,
    content_type: &str,
    body: &[u8],
    head: bool,
) {
    let reason = match status {
        200 => "OK",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        _ => "Internal Server Error",
    };
    let headers = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: no-cache\r\nX-Content-Type-Options: nosniff\r\nContent-Security-Policy: {}\r\nConnection: close\r\n\r\n",
        body.len(),
        crate::config::DEFAULT_CSP
    );
    if stream.write_all(headers.as_bytes()).is_ok() && !head {
        let _ = stream.write_all(body);
    }
}

#[cfg(test)]
mod tests {
    use std::io::Read;

    use super::*;

    #[test]
    fn load_blocks_traversal_encoded_and_absolute() {
        let dir = tempfile::tempdir().unwrap();
        let html = dir.path().join("index.html");
        fs::write(&html, "x").unwrap();
        assert_eq!(load(dir.path(), &html, "/").0, 200);
        assert_eq!(load(dir.path(), &html, "/..%2fsecret").0, 403);
        assert_eq!(load(dir.path(), &html, "/../secret").0, 403);
        assert_eq!(load(dir.path(), &html, "/C:/Windows/win.ini").0, 403);
        assert_eq!(load(dir.path(), &html, "/a\\..\\b").0, 403);
        assert_eq!(load(dir.path(), &html, "/missing.js").0, 404);
    }

    #[test]
    fn non_web_resources_are_not_served() {
        let dir = tempfile::tempdir().unwrap();
        let html = dir.path().join("index.html");
        fs::create_dir(dir.path().join("resources")).unwrap();
        for name in ["resources/data.bin", "resources/logo.png"] {
            fs::write(dir.path().join(name), "x").unwrap();
        }
        let status = |target| load(dir.path(), &html, target).0;
        assert_eq!(status("/resources/data.bin"), 404);
        assert_eq!(status("/resources/logo.png"), 200);
        #[cfg(windows)]
        for target in ["/RESOURCES/data.bin", "/resources./data.bin"] {
            assert_eq!(status(target), 404, "{target}");
        }
    }

    #[test]
    fn content_types_ignore_case() {
        for (name, expected) in [
            ("a.MJS", "text/javascript; charset=utf-8"),
            ("a.htm", "text/html; charset=utf-8"),
            ("a.Wasm", "application/wasm"),
            ("a.ttf", "font/ttf"),
            ("a.otf", "font/otf"),
            ("a.eot", "application/vnd.ms-fontobject"),
            ("a.AVIF", "image/avif"),
            ("a.bmp", "image/bmp"),
        ] {
            assert_eq!(content_type(Path::new(name)), expected, "{name}");
        }
    }

    #[test]
    fn rejects_parent_directory_traversal() {
        assert!(safe_path(Path::new("public"), "../secret.txt").is_none());
    }

    #[test]
    fn serves_the_configured_html_file() {
        let directory = tempfile::tempdir().unwrap();
        let html = directory.path().join("custom.html");
        fs::write(&html, "<h1>Custom Rust HTML</h1>").unwrap();
        let server = Server::start(
            &ServerConfig {
                enabled: true,
                host: "127.0.0.1".into(),
                port: 0,
            },
            &html,
        )
        .unwrap();

        let mut stream = TcpStream::connect(server.address).unwrap();
        stream
            .write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\n\r\n")
            .unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).unwrap();
        assert!(response.starts_with("HTTP/1.1 200 OK"));
        assert!(response.ends_with("<h1>Custom Rust HTML</h1>"));
    }
}
