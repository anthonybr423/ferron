//! Window geometry, persistence and focus.

use super::*;

#[cfg(windows)]
#[link(name = "user32")]
unsafe extern "system" {
    fn GetForegroundWindow() -> isize;
    fn IsZoomed(window: isize) -> i32;
    fn IsIconic(window: isize) -> i32;
    fn SetWinEventHook(
        event_min: u32,
        event_max: u32,
        module: isize,
        callback: unsafe extern "system" fn(isize, u32, isize, i32, i32, u32, u32),
        process: u32,
        thread: u32,
        flags: u32,
    ) -> isize;
}

#[cfg(windows)]
unsafe extern "system" fn foreground_changed(
    _: isize,
    _: u32,
    _: isize,
    _: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    crate::app::notify_foreground_changed();
}

/// Remembers the geometry while the window is in its normal state.
pub(super) fn track_state(entry: &WindowEntry) {
    let Some((_, state)) = &entry.state else {
        return;
    };
    let window = &entry.window;
    if window.is_minimized() || window.is_maximized() || window.fullscreen().is_some() {
        return;
    }
    // The window styles change before tao's own flags do.
    #[cfg(windows)]
    {
        use tao::platform::windows::WindowExtWindows;
        // SAFETY: the handle belongs to a live window.
        if unsafe { IsZoomed(window.hwnd()) != 0 || IsIconic(window.hwnd()) != 0 } {
            return;
        }
    }
    let size = window.inner_size().to_logical::<u32>(window.scale_factor());
    let position = bounds_of(window);
    let old = state.get();
    state.set(SavedState {
        x: position.map(|bounds| bounds.x).or(old.x),
        y: position.map(|bounds| bounds.y).or(old.y),
        width: size.width,
        height: size.height,
        maximized: false,
    });
}

pub(super) fn flush_state(entry: &WindowEntry) {
    if entry.dirty.replace(false) {
        track_state(entry);
    }
}

pub(super) fn save_state(entry: &WindowEntry) {
    flush_state(entry);
    if let Some((file, state)) = &entry.state {
        let mut state = state.get();
        state.maximized = entry.window.is_maximized();
        if let Err(error) = state.save(file) {
            eprintln!("Could not save the window state: {error}");
        }
    }
}

pub(super) fn screen_bounds(monitor: tao::monitor::MonitorHandle) -> Bounds {
    let scale = monitor.scale_factor();
    let position = monitor.position().to_logical::<i32>(scale);
    let size = monitor.size().to_logical::<u32>(scale);
    Bounds {
        x: position.x,
        y: position.y,
        width: size.width,
        height: size.height,
    }
}

pub(super) fn bounds_of(window: &Window) -> Option<Bounds> {
    let scale = window.scale_factor();
    let position = window.outer_position().ok()?.to_logical::<i32>(scale);
    let size = window.outer_size().to_logical::<u32>(scale);
    Some(Bounds {
        x: position.x,
        y: position.y,
        width: size.width,
        height: size.height,
    })
}

pub(super) fn apply_bounds(window: &Window, patch: BoundsPatch) -> Result<(), String> {
    let scale = window.scale_factor();
    if patch.width.is_some() || patch.height.is_some() {
        let (outer, inner) = (window.outer_size(), window.inner_size());
        // Bounds include the frame, but only the inner size can be set. Physical
        // pixels avoid rounding the frame twice on scaled displays.
        let dimension = |wanted: Option<u32>, outer: u32, inner: u32| match wanted {
            Some(wanted) => ((f64::from(wanted) * scale).round() as u32)
                .saturating_sub(outer.saturating_sub(inner))
                .max(1),
            None => inner,
        };
        window.set_inner_size(PhysicalSize::new(
            dimension(patch.width, outer.width, inner.width),
            dimension(patch.height, outer.height, inner.height),
        ));
    }
    if patch.x.is_some() || patch.y.is_some() {
        let current = window
            .outer_position()
            .map_err(|error| error.to_string())?
            .to_logical::<i32>(scale);
        window.set_outer_position(LogicalPosition::new(
            patch.x.unwrap_or(current.x),
            patch.y.unwrap_or(current.y),
        ));
    }
    Ok(())
}

/// Reports `EVENT_SYSTEM_FOREGROUND` through this thread's message loop. The
/// hook lasts as long as the process.
#[cfg(windows)]
pub(super) fn watch_foreground() {
    const EVENT_SYSTEM_FOREGROUND: u32 = 3;
    // SAFETY: the callback is a static function, and the out-of-context flag (0)
    // needs no module handle.
    let hook = unsafe {
        SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            0,
            foreground_changed,
            0,
            0,
            0,
        )
    };
    if hook == 0 {
        eprintln!("Window focus events are unavailable");
    }
}

#[cfg(windows)]
pub(super) fn is_foreground(window: &Window) -> bool {
    use tao::platform::windows::WindowExtWindows;
    // SAFETY: takes no arguments and only returns a handle.
    window.hwnd() == unsafe { GetForegroundWindow() }
}

#[cfg(any(windows, target_os = "macos"))]
pub(super) fn set_progress(
    window: &Window,
    mode: ProgressMode,
    percent: u64,
) -> Result<(), &'static str> {
    use tao::window::{ProgressBarState, ProgressState};
    window.set_progress_bar(ProgressBarState {
        state: Some(match mode {
            ProgressMode::Remove => ProgressState::None,
            ProgressMode::Normal => ProgressState::Normal,
            ProgressMode::Indeterminate => ProgressState::Indeterminate,
            ProgressMode::Paused => ProgressState::Paused,
            ProgressMode::Error => ProgressState::Error,
        }),
        progress: (mode != ProgressMode::Remove).then_some(percent),
        desktop_filename: None,
    });
    Ok(())
}

// Linux needs a Unity launcher and the installed `.desktop` file name.
#[cfg(not(any(windows, target_os = "macos")))]
pub(super) fn set_progress(_: &Window, _: ProgressMode, _: u64) -> Result<(), &'static str> {
    Err("the progress bar is not supported on this platform")
}
