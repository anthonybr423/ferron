//! Window ids, bounds, window events and the snapshot behind
//! `app::get_all_windows`.

pub(crate) mod native;

use std::{
    fs,
    path::{Component, Path, PathBuf},
    sync::{Arc, Mutex},
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::config::WindowConfig;

/// Largest width or height accepted by `setBounds`.
const MAX_DIMENSION: i64 = 16_384;
/// Largest distance from the desktop origin accepted by `setBounds`.
const MAX_COORDINATE: i64 = 32_767;

/// How many windows opened by pages may exist at once.
pub(crate) const MAX_RENDERER_WINDOWS: usize = 16;
/// Smallest modal a page may show: it blocks its parent, so it must be seen.
const MIN_MODAL: (u32, u32) = (200, 150);

/// Outer window rectangle (frame included) in logical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Bounds {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// State of an open window.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct WindowInfo {
    pub id: u32,
    pub title: String,
    pub focused: bool,
    pub visible: bool,
    pub maximized: bool,
    /// `None` when the platform does not report positions (Wayland).
    pub bounds: Option<Bounds>,
}

impl WindowInfo {
    /// The renderer sees ids as strings, like the result of `window.open`.
    pub(crate) fn to_json(&self) -> Value {
        let mut value = json!(self);
        value["id"] = json!(self.id.to_string());
        value
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowEvent {
    Focus,
    Blur,
    Resize { width: u32, height: u32 },
    Move { x: i32, y: i32 },
    Maximize,
    Unmaximize,
}

impl WindowEvent {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Focus => "focus",
            Self::Blur => "blur",
            Self::Resize { .. } => "resize",
            Self::Move { .. } => "move",
            Self::Maximize => "maximize",
            Self::Unmaximize => "unmaximize",
        }
    }

    pub(crate) fn payload(self, id: u32) -> Value {
        let id = id.to_string();
        match self {
            Self::Resize { width, height } => json!({ "id": id, "width": width, "height": height }),
            Self::Move { x, y } => json!({ "id": id, "x": x, "y": y }),
            _ => json!({ "id": id }),
        }
    }

    /// The event for a change of the maximized state, if there was one.
    pub(crate) fn maximize_change(before: bool, now: bool) -> Option<Self> {
        (before != now).then_some(if now {
            Self::Maximize
        } else {
            Self::Unmaximize
        })
    }
}

type CloseGuard = Arc<dyn Fn(u32) -> bool + Send + Sync>;
type Listener = Arc<dyn Fn(u32, WindowEvent) + Send + Sync>;

static REGISTRY: Mutex<Vec<WindowInfo>> = Mutex::new(Vec::new());
static CLOSE_GUARDS: Mutex<Vec<CloseGuard>> = Mutex::new(Vec::new());
static LISTENERS: Mutex<Vec<Listener>> = Mutex::new(Vec::new());

/// Runs before a window closes; return `false` from any callback to keep it open.
pub fn on_window_close(callback: impl Fn(u32) -> bool + Send + Sync + 'static) {
    if let Ok(mut guards) = CLOSE_GUARDS.lock() {
        guards.push(Arc::new(callback));
    }
}

/// Runs on every focus, blur, resize, move, maximize and unmaximize.
pub fn on_window_event(callback: impl Fn(u32, WindowEvent) + Send + Sync + 'static) {
    if let Ok(mut listeners) = LISTENERS.lock() {
        listeners.push(Arc::new(callback));
    }
}

/// Every open window, ordered by id.
pub fn get_all_windows() -> Vec<WindowInfo> {
    REGISTRY.lock().map(|list| list.clone()).unwrap_or_default()
}

pub fn window_from_id(id: u32) -> Option<WindowInfo> {
    get_all_windows().into_iter().find(|window| window.id == id)
}

pub(crate) fn publish(mut windows: Vec<WindowInfo>) {
    windows.sort_by_key(|window| window.id);
    if let Ok(mut registry) = REGISTRY.lock() {
        *registry = windows;
    }
}

// The lists are copied so that a callback can register another one.
pub(crate) fn close_allowed(id: u32) -> bool {
    let guards = CLOSE_GUARDS.lock().map(|g| g.clone()).unwrap_or_default();
    // `fold`, not `all`: every callback runs, even after one has already refused.
    #[allow(clippy::unnecessary_fold)]
    guards
        .iter()
        .fold(true, |allowed, guard| guard(id) && allowed)
}

pub(crate) fn notify(id: u32, event: WindowEvent) {
    let listeners = LISTENERS.lock().map(|l| l.clone()).unwrap_or_default();
    for listener in listeners {
        listener(id, event);
    }
}

/// The optional `id` parameter: a positive integer, as a number or a string.
pub(crate) fn parse_id(params: &Value) -> Result<Option<u32>, &'static str> {
    let id = match &params["id"] {
        Value::Null => return Ok(None),
        Value::String(text) => text.parse::<u32>().ok(),
        value => value.as_u64().and_then(|id| u32::try_from(id).ok()),
    };
    id.filter(|id| *id > 0)
        .map(Some)
        .ok_or("`id` must be a window id")
}

/// The fields of a `setBounds` call; absent ones keep their current value.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct BoundsPatch {
    pub x: Option<i32>,
    pub y: Option<i32>,
    pub width: Option<u32>,
    pub height: Option<u32>,
}

impl BoundsPatch {
    pub(crate) fn parse(params: &Value) -> Result<Self, String> {
        let field = |key: &str, min: i64, max: i64| match &params[key] {
            Value::Null => Ok(None),
            value => value
                .as_i64()
                .filter(|number| (min..=max).contains(number))
                .map(Some)
                .ok_or_else(|| format!("`{key}` must be an integer from {min} to {max}")),
        };
        let position = |key| field(key, -MAX_COORDINATE, MAX_COORDINATE);
        let size = |key| field(key, 1, MAX_DIMENSION);
        // The ranges above make these conversions lossless.
        let patch = Self {
            x: position("x")?.map(|n| n as i32),
            y: position("y")?.map(|n| n as i32),
            width: size("width")?.map(|n| n as u32),
            height: size("height")?.map(|n| n as u32),
        };
        if patch == Self::default() {
            return Err("one of `x`, `y`, `width` or `height` is required".into());
        }
        Ok(patch)
    }
}

impl From<Bounds> for BoundsPatch {
    fn from(bounds: Bounds) -> Self {
        Self {
            x: Some(bounds.x),
            y: Some(bounds.y),
            width: Some(bounds.width),
            height: Some(bounds.height),
        }
    }
}

/// Rejects option combinations that cannot work.
pub(crate) fn validate_options(config: &WindowConfig) -> Result<(), String> {
    match (config.max_width, config.max_height) {
        (None, None) => {}
        (Some(width), Some(height)) => {
            let valid = |n: u32| (1..=MAX_DIMENSION).contains(&i64::from(n));
            if !valid(width) || !valid(height) {
                return Err(format!(
                    "`max_width` and `max_height` must be from 1 to {MAX_DIMENSION}"
                ));
            }
            if config.min_width.is_some_and(|min| min > width)
                || config.min_height.is_some_and(|min| min > height)
            {
                return Err("the maximum size is smaller than the minimum size".into());
            }
        }
        _ => return Err("`max_width` and `max_height` must be set together".into()),
    }
    if config.modal && config.parent.is_none() {
        return Err("`modal` requires `parent`".into());
    }
    // A hidden modal would block its parent with nothing on screen.
    if config.modal && !config.show {
        return Err("a `modal` window cannot start hidden".into());
    }
    crate::native_window::validate(config)
}

pub(crate) fn modal_size_ok(width: u32, height: u32) -> bool {
    width >= MIN_MODAL.0 && height >= MIN_MODAL.1
}

/// Limits a window asked for by a page, when `open` such windows already exist.
/// A modal is kept opaque, large enough, centered and not minimizable.
pub(crate) fn restrict_renderer_window(
    config: &mut WindowConfig,
    open: usize,
) -> Result<(), String> {
    if open >= MAX_RENDERER_WINDOWS {
        return Err(format!(
            "pages cannot have more than {MAX_RENDERER_WINDOWS} windows open"
        ));
    }
    // Only the application may trap the user in a window.
    config.kiosk = false;
    if !config.modal {
        return Ok(());
    }
    let max_ok = modal_size_ok(
        config.max_width.unwrap_or(u32::MAX),
        config.max_height.unwrap_or(u32::MAX),
    );
    if !modal_size_ok(config.width, config.height) || !max_ok {
        return Err(format!(
            "a modal window must be at least {}x{}",
            MIN_MODAL.0, MIN_MODAL.1
        ));
    }
    if config.transparent {
        return Err("a modal window cannot be transparent".into());
    }
    (config.x, config.y, config.center) = (None, None, true);
    config.min_width = Some(config.min_width.unwrap_or(0).max(MIN_MODAL.0));
    config.min_height = Some(config.min_height.unwrap_or(0).max(MIN_MODAL.1));
    config.minimizable = false;
    Ok(())
}

/// Whether the middle of the title bar is on one of the `screens`.
pub(crate) fn title_bar_visible(x: i32, y: i32, width: u32, screens: &[Bounds]) -> bool {
    let (left, top) = (i64::from(x) + i64::from(width / 2), i64::from(y) + 10);
    screens.iter().any(|screen| {
        let inside = |point: i64, start: i32, length: u32| {
            point >= i64::from(start) && point < i64::from(start) + i64::from(length)
        };
        inside(left, screen.x, screen.width) && inside(top, screen.y, screen.height)
    })
}

/// Resolves an icon path that must stay inside the app folder.
pub(crate) fn app_icon_path(root: &Path, path: &str) -> Result<PathBuf, String> {
    let relative = Path::new(path);
    let plain = !path.contains(['\\', ':', '\0'])
        && relative
            .components()
            .all(|part| matches!(part, Component::Normal(_) | Component::CurDir));
    let image = relative
        .extension()
        .and_then(|value| value.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("png") || ext.eq_ignore_ascii_case("ico"));
    if !plain || !image {
        return Err("`icon` must be a relative .png or .ico path inside the app folder".into());
    }
    // An empty root means the current directory.
    let root = if root.as_os_str().is_empty() {
        Path::new(".")
    } else {
        root
    };
    let missing = |_| format!("icon not found: {path}");
    let base = root.canonicalize().map_err(missing)?;
    let file = root.join(relative).canonicalize().map_err(missing)?;
    // Catches links that lead outside.
    if !file.starts_with(&base) {
        return Err("`icon` must stay inside the app folder".into());
    }
    Ok(file)
}

/// Every window owned by `root`, directly or not; parents come before children.
pub(crate) fn descendants(links: &[(u32, Option<u32>)], root: u32) -> Vec<u32> {
    let mut found = vec![root];
    let mut next = 0;
    while next < found.len() {
        let parent = Some(found[next]);
        for &(id, owner) in links {
            if owner == parent && !found.contains(&id) {
                found.push(id);
            }
        }
        next += 1;
    }
    found.split_off(1)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ProgressMode {
    Remove,
    Normal,
    Indeterminate,
    Paused,
    Error,
}

/// `{ progress, mode? }`: 0 to 1 like Electron, or -1 to remove the bar.
pub(crate) fn parse_progress(params: &Value) -> Result<(ProgressMode, u64), &'static str> {
    let value = params["progress"]
        .as_f64()
        .filter(|value| *value == -1.0 || (0.0..=1.0).contains(value))
        .ok_or("`progress` must be a number from 0 to 1, or -1")?;
    let mode = match &params["mode"] {
        Value::Null => ProgressMode::Normal,
        mode => match mode.as_str() {
            Some("normal") => ProgressMode::Normal,
            Some("indeterminate") => ProgressMode::Indeterminate,
            Some("paused") => ProgressMode::Paused,
            Some("error") => ProgressMode::Error,
            _ => return Err("`mode` must be normal, indeterminate, paused or error"),
        },
    };
    Ok(if value < 0.0 {
        (ProgressMode::Remove, 0)
    } else {
        (mode, (value * 100.0).round() as u64)
    })
}

/// Geometry remembered between runs: the outer position and inner size of the
/// window while it is neither maximized nor full screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub(crate) struct SavedState {
    pub x: Option<i32>,
    pub y: Option<i32>,
    pub width: u32,
    pub height: u32,
    pub maximized: bool,
}

impl SavedState {
    /// `None` for a missing, unreadable or out of range file.
    pub(crate) fn load(path: &Path) -> Option<Self> {
        let state: Self = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
        let size = |n: u32| (1..=MAX_DIMENSION).contains(&i64::from(n));
        let position = |n: Option<i32>| n.is_none_or(|n| i64::from(n).abs() <= MAX_COORDINATE);
        (size(state.width) && size(state.height) && position(state.x) && position(state.y))
            .then_some(state)
    }

    pub(crate) fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(folder) = path.parent() {
            fs::create_dir_all(folder)?;
        }
        fs::write(path, json!(self).to_string())
    }

    /// Overrides the configured geometry. The position is dropped when the title
    /// bar would not be on any of the `screens` (logical pixels).
    pub(crate) fn apply(&self, config: &mut WindowConfig, screens: &[Bounds]) {
        let clamp = |value: u32, min: Option<u32>, max: Option<u32>| {
            value.max(min.unwrap_or(1)).min(max.unwrap_or(u32::MAX))
        };
        config.width = clamp(self.width, config.min_width, config.max_width);
        config.height = clamp(self.height, config.min_height, config.max_height);
        config.maximized = self.maximized;
        if let (Some(x), Some(y)) = (self.x, self.y)
            && title_bar_visible(x, y, config.width, screens)
        {
            (config.x, config.y) = (Some(x), Some(y));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn id_is_optional_and_validated() {
        assert_eq!(parse_id(&json!({})), Ok(None));
        assert_eq!(parse_id(&Value::Null), Ok(None));
        assert_eq!(parse_id(&json!({"id": "3"})), Ok(Some(3)));
        assert_eq!(parse_id(&json!({"id": 3})), Ok(Some(3)));
        for bad in [json!(0), json!(-1), json!(1.5), json!("x"), json!(true)] {
            assert!(parse_id(&json!({ "id": bad })).is_err());
        }
    }

    #[test]
    fn bounds_patch_is_partial_and_validated() {
        let patch = BoundsPatch::parse(&json!({"x": -20, "width": 300})).unwrap();
        assert_eq!((patch.x, patch.y), (Some(-20), None));
        assert_eq!((patch.width, patch.height), (Some(300), None));
        for bad in [
            json!({}),
            Value::Null,
            json!({"width": 0}),
            json!({"height": -5}),
            json!({"width": 1.5}),
            json!({"x": "1"}),
            json!({"y": 40_000}),
            json!({"width": 20_000}),
        ] {
            assert!(BoundsPatch::parse(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn events_have_names_payloads_and_maximize_transitions() {
        let resize = WindowEvent::Resize {
            width: 4,
            height: 5,
        };
        assert_eq!(resize.name(), "resize");
        assert_eq!(
            resize.payload(2),
            json!({"id": "2", "width": 4, "height": 5})
        );
        assert_eq!(WindowEvent::Blur.payload(1), json!({"id": "1"}));
        assert_eq!(
            WindowEvent::maximize_change(false, true),
            Some(WindowEvent::Maximize)
        );
        assert_eq!(
            WindowEvent::maximize_change(true, false),
            Some(WindowEvent::Unmaximize)
        );
        assert_eq!(WindowEvent::maximize_change(true, true), None);
    }

    #[test]
    fn callbacks_can_veto_close_and_receive_events() {
        // Scoped to one id: the callback lists are process-wide.
        static SEEN: Mutex<Vec<WindowEvent>> = Mutex::new(Vec::new());
        on_window_close(|id| id != 900);
        on_window_event(|id, event| {
            if id == 900 {
                SEEN.lock().unwrap().push(event);
            }
        });
        assert!(!close_allowed(900));
        assert!(close_allowed(901));
        notify(900, WindowEvent::Focus);
        assert_eq!(*SEEN.lock().unwrap(), [WindowEvent::Focus]);
    }

    #[test]
    fn registry_is_ordered_and_searchable() {
        let info = |id| WindowInfo {
            id,
            title: "t".into(),
            focused: false,
            visible: true,
            maximized: false,
            bounds: None,
        };
        publish(vec![info(2), info(1)]);
        let ids: Vec<_> = get_all_windows().iter().map(|w| w.id).collect();
        assert_eq!(ids, [1, 2]);
        assert_eq!(window_from_id(2).unwrap().to_json()["id"], "2");
        assert!(window_from_id(3).is_none());
    }

    #[test]
    fn window_options_are_validated() {
        let check = |edit: fn(&mut WindowConfig)| {
            let mut config = WindowConfig::default();
            edit(&mut config);
            validate_options(&config)
        };
        assert!(check(|_| {}).is_ok());
        assert!(check(|c| (c.max_width, c.max_height) = (Some(900), Some(600))).is_ok());
        assert!(check(|c| c.max_width = Some(900)).is_err());
        assert!(check(|c| (c.max_width, c.max_height) = (Some(100), Some(600))).is_err());
        assert!(check(|c| (c.max_width, c.max_height) = (Some(20_000), Some(600))).is_err());
        assert!(check(|c| c.modal = true).is_err());
        assert!(check(|c| (c.modal, c.parent) = (true, Some(1))).is_ok());
        assert!(check(|c| (c.modal, c.parent, c.show) = (true, Some(1), false)).is_err());
    }

    #[test]
    fn renderer_windows_are_limited_and_modals_stay_visible() {
        let modal = || WindowConfig {
            modal: true,
            parent: Some(1),
            x: Some(-30_000),
            y: Some(-30_000),
            min_width: None,
            min_height: None,
            ..WindowConfig::default()
        };
        let mut config = modal();
        restrict_renderer_window(&mut config, 0).unwrap();
        assert_eq!((config.x, config.y, config.center), (None, None, true));
        assert_eq!(
            (config.min_width, config.min_height),
            (Some(200), Some(150))
        );
        assert!(!config.minimizable);
        for edit in [
            (|c| c.width = 1) as fn(&mut WindowConfig),
            |c| c.height = 1,
            |c| c.transparent = true,
            |c| (c.max_width, c.max_height) = (Some(1), Some(1)),
        ] {
            let mut config = modal();
            edit(&mut config);
            assert!(restrict_renderer_window(&mut config, 0).is_err());
        }
        let mut plain = WindowConfig {
            kiosk: true,
            ..WindowConfig::default()
        };
        assert!(restrict_renderer_window(&mut plain, MAX_RENDERER_WINDOWS - 1).is_ok());
        assert!(!plain.kiosk);
        assert!(restrict_renderer_window(&mut plain, MAX_RENDERER_WINDOWS).is_err());
    }

    #[test]
    fn icons_stay_inside_the_app_folder() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("app");
        fs::create_dir_all(root.join("img")).unwrap();
        fs::write(root.join("img/a.png"), "x").unwrap();
        fs::write(dir.path().join("out.png"), "x").unwrap();
        assert!(app_icon_path(&root, "img/a.png").is_ok());
        let outside = dir.path().join("out.png");
        for bad in [
            "../out.png",
            "img/../../out.png",
            "..\\out.png",
            outside.to_str().unwrap(),
            "/etc/x.png",
            "C:x.png",
            "img/a.svg",
            "img/missing.png",
        ] {
            assert!(app_icon_path(&root, bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn closing_a_parent_reaches_every_descendant() {
        let links = [(1, None), (2, Some(1)), (3, Some(2)), (4, None)];
        assert_eq!(descendants(&links, 1), [2, 3]);
        assert!(descendants(&links, 4).is_empty());
    }

    #[test]
    fn progress_is_validated() {
        assert_eq!(
            parse_progress(&json!({"progress": 0.5})),
            Ok((ProgressMode::Normal, 50))
        );
        assert_eq!(
            parse_progress(&json!({"progress": -1, "mode": "error"})),
            Ok((ProgressMode::Remove, 0))
        );
        for bad in [
            json!({}),
            json!({"progress": 2}),
            json!({"progress": -0.5}),
            json!({"progress": "1"}),
            json!({"progress": 1, "mode": "x"}),
            json!({"progress": 1, "mode": 1}),
        ] {
            assert!(parse_progress(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn state_round_trips_and_rejects_bad_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub/state.json");
        assert_eq!(SavedState::load(&path), None);
        let state = SavedState {
            x: Some(10),
            y: Some(20),
            width: 800,
            height: 600,
            maximized: true,
        };
        state.save(&path).unwrap();
        assert_eq!(SavedState::load(&path), Some(state));
        SavedState { width: 0, ..state }.save(&path).unwrap();
        assert_eq!(SavedState::load(&path), None);
        fs::write(&path, "junk").unwrap();
        assert_eq!(SavedState::load(&path), None);
    }

    #[test]
    fn restored_state_is_clamped_and_kept_on_screen() {
        let screen = [Bounds {
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
        }];
        let mut state = SavedState {
            x: Some(100),
            y: Some(100),
            width: 10,
            height: 600,
            maximized: false,
        };
        let mut config = WindowConfig::default();
        state.apply(&mut config, &screen);
        assert_eq!((config.width, config.height), (760, 600));
        assert_eq!((config.x, config.y), (Some(100), Some(100)));
        state.x = Some(5000);
        let mut config = WindowConfig::default();
        state.apply(&mut config, &screen);
        assert_eq!((config.x, config.y), (None, None));
    }
}
