//! Window features `tao` does not offer: opacity, movable, rounded corners and
//! the Windows 11 background material, plus the full screen rules.

use tao::window::{Fullscreen, Window};

use crate::config::{BackgroundMaterial, WindowConfig};

/// Changes asked for by the Rust API, run on the UI thread.
pub(crate) enum WindowCommand {
    Fullscreen(bool),
    Opacity(f64),
    Movable(bool),
}

pub(crate) fn valid_opacity(value: f64) -> bool {
    (0.0..=1.0).contains(&value)
}

pub(crate) fn validate(config: &WindowConfig) -> Result<(), String> {
    if config.opacity.is_some_and(|value| !valid_opacity(value)) {
        return Err("`opacity` must be a number from 0 to 1".into());
    }
    if !config.fullscreenable && (config.fullscreen || config.kiosk) {
        return Err("`fullscreen` and `kiosk` need `fullscreenable`".into());
    }
    // The material is drawn behind the page, so the page must let it through.
    if config
        .background_material
        .is_some_and(|material| material != BackgroundMaterial::None)
        && !config.transparent
    {
        return Err("`background_material` requires `transparent = true`".into());
    }
    Ok(())
}

/// Kiosk windows stay full screen; `fullscreenable = false` ones never are.
pub(crate) fn set_fullscreen(
    window: &Window,
    kiosk: bool,
    fullscreenable: bool,
    value: bool,
) -> Result<(), &'static str> {
    check_fullscreen(kiosk, fullscreenable, value)?;
    window.set_fullscreen(value.then_some(Fullscreen::Borderless(None)));
    Ok(())
}

fn check_fullscreen(kiosk: bool, fullscreenable: bool, value: bool) -> Result<(), &'static str> {
    if kiosk && !value {
        return Err("a kiosk window cannot leave full screen");
    }
    if value && !fullscreenable {
        return Err("this window is not fullscreenable");
    }
    Ok(())
}

/// Applies the options of a newly created window. Failures only warn: older
/// Windows versions do not have the DWM attributes.
pub(crate) fn apply(window: &Window, config: &WindowConfig) {
    let warn = |result: Result<(), String>| {
        if let Err(message) = result {
            eprintln!("{message}");
        }
    };
    if let Some(value) = config.opacity {
        warn(set_opacity(window, value));
    }
    if !config.movable {
        warn(set_movable(window, false));
    }
    #[cfg(windows)]
    {
        if let Some(rounded) = config.rounded_corners {
            warn(win::set_corners(window, rounded));
        }
        if let Some(material) = config.background_material {
            warn(win::set_material(window, material));
        }
    }
}

#[cfg(windows)]
pub(crate) use win::{set_movable, set_opacity};

#[cfg(not(windows))]
pub(crate) fn set_opacity(_: &Window, _: f64) -> Result<(), String> {
    Err("window opacity is only supported on Windows".into())
}

#[cfg(not(windows))]
pub(crate) fn set_movable(_: &Window, _: bool) -> Result<(), String> {
    Err("`movable` is only supported on Windows".into())
}

#[cfg(windows)]
mod win {
    use std::{cell::RefCell, collections::HashMap, ffi::c_void};

    use tao::{platform::windows::WindowExtWindows, window::Window};
    use windows::Win32::{
        Foundation::{COLORREF, HWND, LPARAM, LRESULT, WPARAM},
        Graphics::Dwm::{
            DWMSBT_MAINWINDOW, DWMSBT_NONE, DWMSBT_TABBEDWINDOW, DWMSBT_TRANSIENTWINDOW,
            DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND,
            DWMWCP_ROUND, DWMWINDOWATTRIBUTE, DwmExtendFrameIntoClientArea, DwmSetWindowAttribute,
        },
        UI::{
            Controls::MARGINS,
            Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
            WindowsAndMessaging::{
                GWL_EXSTYLE, GetWindowLongW, LWA_ALPHA, SC_MOVE, STYLESTRUCT,
                SetLayeredWindowAttributes, SetWindowLongW, WM_NCDESTROY, WM_STYLECHANGING,
                WM_SYSCOMMAND, WS_EX_LAYERED,
            },
        },
    };

    use crate::config::BackgroundMaterial;

    const SUBCLASS: usize = 0xFE44;
    /// The window keeps `WS_EX_LAYERED`, which opacity needs.
    const LAYERED: usize = 1;
    const PINNED: usize = 2;

    thread_local! {
        /// Flags of each subclassed window of the UI thread. `GetWindowSubclass`
        /// would need the common controls v6 manifest.
        static FLAGS: RefCell<HashMap<isize, usize>> = RefCell::default();
    }

    fn handle(window: &Window) -> HWND {
        HWND(window.hwnd() as *mut c_void)
    }

    unsafe extern "system" fn procedure(
        window: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        _: usize,
        flags: usize,
    ) -> LRESULT {
        match message {
            // Dragging the title bar and "Move" in the system menu.
            WM_SYSCOMMAND if flags & PINNED != 0 && wparam.0 & 0xFFF0 == SC_MOVE as usize => {
                return LRESULT(0);
            }
            // `tao` rewrites the whole extended style when a window flag changes.
            WM_STYLECHANGING if flags & LAYERED != 0 && wparam.0 as i32 == GWL_EXSTYLE.0 => {
                // SAFETY: for this message `lparam` points to a `STYLESTRUCT`.
                unsafe { (*(lparam.0 as *mut STYLESTRUCT)).styleNew |= WS_EX_LAYERED.0 };
            }
            WM_NCDESTROY => {
                FLAGS.with_borrow_mut(|all| all.remove(&(window.0 as isize)));
                // SAFETY: removes this procedure from the window being destroyed.
                let _ = unsafe { RemoveWindowSubclass(window, Some(procedure), SUBCLASS) };
            }
            _ => {}
        }
        // SAFETY: forwards the message unchanged to the next procedure.
        unsafe { DefSubclassProc(window, message, wparam, lparam) }
    }

    fn set_flag(window: HWND, flag: usize, on: bool) -> Result<(), String> {
        let flags = FLAGS.with_borrow_mut(|all| {
            let flags = all.entry(window.0 as isize).or_default();
            *flags = if on { *flags | flag } else { *flags & !flag };
            *flags
        });
        // SAFETY: the handle is live, and this runs on the thread that owns it.
        let done = unsafe { SetWindowSubclass(window, Some(procedure), SUBCLASS, flags) };
        done.as_bool()
            .then_some(())
            .ok_or_else(|| "could not change the window procedure".into())
    }

    pub(crate) fn set_opacity(window: &Window, value: f64) -> Result<(), String> {
        let window = handle(window);
        set_flag(window, LAYERED, true)?;
        // SAFETY: the handle belongs to a live window.
        unsafe {
            let style = GetWindowLongW(window, GWL_EXSTYLE);
            SetWindowLongW(window, GWL_EXSTYLE, style | WS_EX_LAYERED.0 as i32);
            let alpha = (value.clamp(0.0, 1.0) * 255.0).round() as u8;
            SetLayeredWindowAttributes(window, COLORREF(0), alpha, LWA_ALPHA)
        }
        .map_err(|error| format!("Could not set the opacity: {error}"))
    }

    pub(crate) fn set_movable(window: &Window, movable: bool) -> Result<(), String> {
        set_flag(handle(window), PINNED, !movable)
    }

    fn attribute<T>(
        window: HWND,
        name: DWMWINDOWATTRIBUTE,
        value: &T,
    ) -> windows::core::Result<()> {
        // SAFETY: the pointer and size describe `value`, which outlives the call.
        unsafe {
            DwmSetWindowAttribute(
                window,
                name,
                std::ptr::from_ref(value).cast(),
                size_of::<T>() as u32,
            )
        }
    }

    pub(super) fn set_corners(window: &Window, rounded: bool) -> Result<(), String> {
        let value = if rounded {
            DWMWCP_ROUND
        } else {
            DWMWCP_DONOTROUND
        };
        attribute(handle(window), DWMWA_WINDOW_CORNER_PREFERENCE, &value)
            .map_err(|error| format!("Rounded corners need Windows 11: {error}"))
    }

    pub(super) fn set_material(
        window: &Window,
        material: BackgroundMaterial,
    ) -> Result<(), String> {
        let window = handle(window);
        let value = match material {
            BackgroundMaterial::None => DWMSBT_NONE,
            BackgroundMaterial::Mica => DWMSBT_MAINWINDOW,
            BackgroundMaterial::Acrylic => DWMSBT_TRANSIENTWINDOW,
            BackgroundMaterial::Tabbed => DWMSBT_TABBEDWINDOW,
        };
        let failed = |error| format!("Background materials need Windows 11 22H2: {error}");
        attribute(window, DWMWA_SYSTEMBACKDROP_TYPE, &value).map_err(failed)?;
        if material == BackgroundMaterial::None {
            return Ok(());
        }
        // Lets the material cover the client area too.
        let margins = MARGINS {
            cxLeftWidth: -1,
            cxRightWidth: -1,
            cyTopHeight: -1,
            cyBottomHeight: -1,
        };
        // SAFETY: `margins` is a valid input for the duration of the call.
        unsafe { DwmExtendFrameIntoClientArea(window, &margins) }.map_err(failed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_options_are_validated() {
        let check = |edit: fn(&mut WindowConfig)| {
            let mut config = WindowConfig::default();
            edit(&mut config);
            validate(&config)
        };
        assert!(check(|_| {}).is_ok());
        assert!(check(|c| c.opacity = Some(0.5)).is_ok());
        for bad in [-0.1, 1.1, f64::NAN] {
            let config = WindowConfig {
                opacity: Some(bad),
                ..WindowConfig::default()
            };
            assert!(validate(&config).is_err(), "{bad}");
        }
        assert!(check(|c| (c.fullscreenable, c.fullscreen) = (false, true)).is_err());
        assert!(check(|c| (c.fullscreenable, c.kiosk) = (false, true)).is_err());
        assert!(check(|c| c.background_material = Some(BackgroundMaterial::Mica)).is_err());
        assert!(check(|c| c.background_material = Some(BackgroundMaterial::None)).is_ok());
        assert!(
            check(|c| {
                c.background_material = Some(BackgroundMaterial::Acrylic);
                c.transparent = true;
            })
            .is_ok()
        );
    }

    #[test]
    fn full_screen_rules() {
        assert!(check_fullscreen(false, true, true).is_ok());
        assert!(check_fullscreen(false, false, false).is_ok());
        assert!(check_fullscreen(false, false, true).is_err());
        assert!(check_fullscreen(true, true, false).is_err());
    }
}
