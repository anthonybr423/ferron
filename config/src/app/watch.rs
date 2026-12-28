//! Dev-only file watcher used for hot reload. Never started in release builds.

use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

const WATCHED: &[&str] = &[
    "html", "htm", "css", "js", "mjs", "ts", "tsx", "json", "svg", "png", "jpg", "jpeg", "gif",
    "webp", "woff2",
];
const IGNORED_DIRS: &[&str] = &["target", "node_modules", ".git", "config", "dist"];
const MAX_DEPTH: usize = 8;

pub(crate) type Snapshot = HashMap<PathBuf, SystemTime>;

/// Hot reload runs only in debug builds started through `ferron dev`.
pub(crate) fn enabled() -> bool {
    cfg!(debug_assertions) && std::env::var_os("FERRON_DEV").is_some_and(|value| value == "1")
}

pub(crate) fn snapshot(root: &Path) -> Snapshot {
    let mut files = Snapshot::new();
    walk(root, 0, &mut files);
    files
}

fn walk(dir: &Path, depth: usize, files: &mut Snapshot) {
    if depth > MAX_DEPTH {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            let name = entry.file_name();
            if !IGNORED_DIRS.iter().any(|ignored| name == *ignored) {
                walk(&path, depth + 1, files);
            }
        } else if kind.is_file() {
            let watched = path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| WATCHED.iter().any(|w| ext.eq_ignore_ascii_case(w)));
            if let Some(modified) = watched
                .then(|| entry.metadata().and_then(|meta| meta.modified()).ok())
                .flatten()
            {
                files.insert(path, modified);
            }
        }
    }
}

/// Polls `root` and calls `on_change` whenever a watched file changes.
/// Stops when `on_change` returns false.
pub(crate) fn watch(
    root: PathBuf,
    interval: Duration,
    on_change: impl Fn() -> bool + Send + 'static,
) {
    std::thread::spawn(move || {
        let mut previous = snapshot(&root);
        loop {
            std::thread::sleep(interval);
            let current = snapshot(&root);
            if current != previous {
                previous = current;
                if !on_change() {
                    return;
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_detects_changes_and_skips_ignored_dirs() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("index.html"), "a").unwrap();
        fs::write(dir.path().join("notes.txt"), "a").unwrap();
        fs::create_dir(dir.path().join("target")).unwrap();
        fs::write(dir.path().join("target").join("x.js"), "a").unwrap();
        let first = snapshot(dir.path());
        assert_eq!(first.len(), 1);

        for name in ["App.tsx", "util.ts"] {
            fs::write(dir.path().join(name), "a").unwrap();
        }
        assert_eq!(snapshot(dir.path()).len(), 3);

        fs::write(dir.path().join("style.css"), "a").unwrap();
        assert_ne!(first, snapshot(dir.path()));
    }

    #[test]
    fn watch_is_disabled_without_the_dev_flag() {
        if std::env::var_os("FERRON_DEV").is_none() {
            assert!(!enabled());
        }
    }
}
