use std::{collections::HashMap, fs::File, io::BufReader, str::FromStr, sync::Arc};

use tao::{event_loop::EventLoopProxy, window::Window};
use tray_icon::{
    MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent,
    menu::{
        Menu as NativeMenu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu,
        accelerator::Accelerator,
    },
};

use crate::{
    error::{Error, Result},
    ipc::IpcRequest,
};

pub type Callback = Arc<dyn Fn() + Send + Sync>;

#[derive(Clone)]
enum Entry {
    Item {
        id: String,
        label: String,
        accelerator: Option<String>,
        enabled: bool,
    },
    Separator,
    Submenu {
        label: String,
        menu: Menu,
    },
}

/// Declarative menu used for the application menu, the context menu and the tray.
///
/// ```ignore
/// let menu = Menu::new()
///     .item("Quit", "Ctrl+Q", "quit")
///     .on_click("quit", || std::process::exit(0));
/// ```
#[derive(Clone, Default)]
pub struct Menu {
    entries: Vec<Entry>,
    callbacks: HashMap<String, Callback>,
}

impl Menu {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds an item. `accelerator` may be empty (for example `"Ctrl+Q"`).
    pub fn item(mut self, label: &str, accelerator: &str, id: &str) -> Self {
        let accelerator = Some(accelerator.trim())
            .filter(|value| !value.is_empty())
            .map(str::to_owned);
        self.entries.push(Entry::Item {
            id: id.to_owned(),
            label: label.to_owned(),
            accelerator,
            enabled: true,
        });
        self
    }

    pub fn disabled_item(mut self, label: &str, id: &str) -> Self {
        self.entries.push(Entry::Item {
            id: id.to_owned(),
            label: label.to_owned(),
            accelerator: None,
            enabled: false,
        });
        self
    }

    pub fn separator(mut self) -> Self {
        self.entries.push(Entry::Separator);
        self
    }

    pub fn submenu(mut self, label: &str, menu: Menu) -> Self {
        self.entries.push(Entry::Submenu {
            label: label.to_owned(),
            menu,
        });
        self
    }

    /// Registers a Rust callback for the item with the given id.
    pub fn on_click(mut self, id: &str, callback: impl Fn() + Send + Sync + 'static) -> Self {
        self.callbacks.insert(id.to_owned(), Arc::new(callback));
        self
    }

    /// Ids of every item, including those in submenus.
    pub fn ids(&self) -> Vec<String> {
        let mut ids = Vec::new();
        for entry in &self.entries {
            match entry {
                Entry::Item { id, .. } => ids.push(id.clone()),
                Entry::Submenu { menu, .. } => ids.extend(menu.ids()),
                Entry::Separator => {}
            }
        }
        ids
    }

    fn all_callbacks(&self) -> HashMap<String, Callback> {
        let mut callbacks = self.callbacks.clone();
        for entry in &self.entries {
            if let Entry::Submenu { menu, .. } = entry {
                callbacks.extend(menu.all_callbacks());
            }
        }
        callbacks
    }

    fn validate(&self) -> Result<()> {
        for entry in &self.entries {
            match entry {
                Entry::Item {
                    id,
                    accelerator: Some(accelerator),
                    ..
                } => {
                    Accelerator::from_str(accelerator).map_err(|error| {
                        Error::Menu(format!("invalid accelerator `{accelerator}` on `{id}`: {error}"))
                    })?;
                }
                Entry::Submenu { menu, .. } => menu.validate()?,
                _ => {}
            }
        }
        Ok(())
    }

    fn append_to(&self, target: &dyn Appender) -> Result<()> {
        for entry in &self.entries {
            match entry {
                Entry::Item {
                    id,
                    label,
                    accelerator,
                    enabled,
                } => {
                    let accelerator = accelerator
                        .as_deref()
                        .map(Accelerator::from_str)
                        .transpose()
                        .map_err(|error| Error::Menu(error.to_string()))?;
                    let item = MenuItem::with_id(id.as_str(), label, *enabled, accelerator);
                    target.append(&item)?;
                }
                Entry::Separator => target.append(&PredefinedMenuItem::separator())?,
                Entry::Submenu { label, menu } => {
                    let submenu = Submenu::new(label, true);
                    menu.append_to(&submenu)?;
                    target.append(&submenu)?;
                }
            }
        }
        Ok(())
    }

    fn build(&self) -> Result<NativeMenu> {
        self.validate()?;
        let native = NativeMenu::new();
        self.append_to(&native)?;
        Ok(native)
    }
}

trait Appender {
    fn append(&self, item: &dyn tray_icon::menu::IsMenuItem) -> Result<()>;
}

impl Appender for NativeMenu {
    fn append(&self, item: &dyn tray_icon::menu::IsMenuItem) -> Result<()> {
        NativeMenu::append(self, item).map_err(|error| Error::Menu(error.to_string()))
    }
}

impl Appender for Submenu {
    fn append(&self, item: &dyn tray_icon::menu::IsMenuItem) -> Result<()> {
        Submenu::append(self, item).map_err(|error| Error::Menu(error.to_string()))
    }
}

/// System tray icon (uses `icon.ico`) with an optional menu and click callbacks.
#[derive(Clone, Default)]
pub struct Tray {
    tooltip: Option<String>,
    menu: Option<Menu>,
    on_click: Option<Callback>,
    on_double_click: Option<Callback>,
}

impl Tray {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn tooltip(mut self, tooltip: &str) -> Self {
        self.tooltip = Some(tooltip.to_owned());
        self
    }

    pub fn menu(mut self, menu: Menu) -> Self {
        self.menu = Some(menu);
        self
    }

    pub fn on_click(mut self, callback: impl Fn() + Send + Sync + 'static) -> Self {
        self.on_click = Some(Arc::new(callback));
        self
    }

    pub fn on_double_click(mut self, callback: impl Fn() + Send + Sync + 'static) -> Self {
        self.on_double_click = Some(Arc::new(callback));
        self
    }
}

/// Native UI declared by the application: menu bar, context menu and tray.
#[derive(Clone, Default)]
pub(crate) struct NativeUi {
    pub(crate) menu: Option<Menu>,
    pub(crate) context_menu: Option<Menu>,
    pub(crate) tray: Option<Tray>,
}

/// Live native objects. Must be kept alive for as long as the event loop runs.
pub(crate) struct NativeHandles {
    callbacks: HashMap<String, Callback>,
    tray_click: Option<Callback>,
    tray_double_click: Option<Callback>,
    context_menu: Option<NativeMenu>,
    _menu: Option<NativeMenu>,
    _tray: Option<TrayIcon>,
}

impl NativeUi {
    pub(crate) fn is_empty(&self) -> bool {
        self.menu.is_none() && self.context_menu.is_none() && self.tray.is_none()
    }

    pub(crate) fn has_context_menu(&self) -> bool {
        self.context_menu.is_some()
    }

    /// Creates the native objects and forwards their events to the event loop
    /// as `native.menu` / `native.tray` requests.
    pub(crate) fn install(
        &self,
        window: &Window,
        proxy: &EventLoopProxy<IpcRequest>,
    ) -> Result<NativeHandles> {
        let mut callbacks = HashMap::new();
        let mut menu = None;
        let mut context_menu = None;
        if let Some(definition) = &self.menu {
            callbacks.extend(definition.all_callbacks());
            let native = definition.build()?;
            attach_to_window(&native, window)?;
            menu = Some(native);
        }
        if let Some(definition) = &self.context_menu {
            callbacks.extend(definition.all_callbacks());
            context_menu = Some(definition.build()?);
        }
        let mut tray_click = None;
        let mut tray_double_click = None;
        let mut tray_icon = None;
        if let Some(tray) = &self.tray {
            tray_click = tray.on_click.clone();
            tray_double_click = tray.on_double_click.clone();
            let mut builder = TrayIconBuilder::new().with_icon(tray_icon_image()?);
            if let Some(tooltip) = &tray.tooltip {
                builder = builder.with_tooltip(tooltip);
            }
            if let Some(definition) = &tray.menu {
                callbacks.extend(definition.all_callbacks());
                builder = builder
                    .with_menu(Box::new(definition.build()?))
                    .with_menu_on_left_click(false);
            }
            tray_icon = Some(
                builder
                    .build()
                    .map_err(|error| Error::Tray(error.to_string()))?,
            );
        }

        let menu_proxy = proxy.clone();
        MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
            let _ = menu_proxy.send_event(native_request(
                "native.menu",
                serde_json::json!({ "id": event.id().0 }),
            ));
        }));
        let tray_proxy = proxy.clone();
        TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| {
            let kind = match event {
                TrayIconEvent::Click {
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                } => "click",
                TrayIconEvent::DoubleClick {
                    button: MouseButton::Left,
                    ..
                } => "double_click",
                _ => return,
            };
            let _ = tray_proxy.send_event(native_request(
                "native.tray",
                serde_json::json!({ "event": kind }),
            ));
        }));

        Ok(NativeHandles {
            callbacks,
            tray_click,
            tray_double_click,
            context_menu,
            _menu: menu,
            _tray: tray_icon,
        })
    }
}

impl NativeHandles {
    /// Runs the Rust callback registered for a menu item id.
    pub(crate) fn dispatch_menu(&self, id: &str) {
        if let Some(callback) = self.callbacks.get(id) {
            callback();
        }
    }

    pub(crate) fn dispatch_tray(&self, event: &str) {
        let callback = match event {
            "click" => &self.tray_click,
            "double_click" => &self.tray_double_click,
            _ => return,
        };
        if let Some(callback) = callback {
            callback();
        }
    }

    pub(crate) fn show_context_menu(&self, window: &Window) -> bool {
        match &self.context_menu {
            Some(menu) => show_context_menu(menu, window),
            None => false,
        }
    }
}

fn native_request(method: &str, params: serde_json::Value) -> IpcRequest {
    IpcRequest {
        id: String::new(),
        method: method.to_owned(),
        params,
    }
}

#[cfg(target_os = "windows")]
fn attach_to_window(menu: &NativeMenu, window: &Window) -> Result<()> {
    use tao::platform::windows::WindowExtWindows;
    unsafe { menu.init_for_hwnd(window.hwnd() as isize) }
        .map_err(|error| Error::Menu(error.to_string()))
}

#[cfg(target_os = "macos")]
fn attach_to_window(menu: &NativeMenu, _window: &Window) -> Result<()> {
    menu.init_for_nsapp();
    Ok(())
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn attach_to_window(_menu: &NativeMenu, _window: &Window) -> Result<()> {
    eprintln!("Application menus are not supported on this platform yet");
    Ok(())
}

#[cfg(target_os = "windows")]
fn show_context_menu(menu: &NativeMenu, window: &Window) -> bool {
    use tao::platform::windows::WindowExtWindows;
    use tray_icon::menu::ContextMenu;
    unsafe { menu.show_context_menu_for_hwnd(window.hwnd() as isize, None) }
}

#[cfg(not(target_os = "windows"))]
fn show_context_menu(_menu: &NativeMenu, _window: &Window) -> bool {
    eprintln!("Context menus are not supported on this platform yet");
    false
}

fn tray_icon_image() -> Result<tray_icon::Icon> {
    let path = crate::app::icon_path();
    let file = File::open(&path).map_err(|source| Error::IconRead {
        path: path.clone(),
        source,
    })?;
    let directory =
        ico::IconDir::read(BufReader::new(file)).map_err(|source| Error::IconParse {
            path: path.clone(),
            source,
        })?;
    let entry = directory
        .entries()
        .iter()
        .max_by_key(|entry| entry.width() * entry.height())
        .ok_or_else(|| Error::IconEmpty(path.clone()))?;
    let image = entry.decode().map_err(|source| Error::IconParse {
        path: path.clone(),
        source,
    })?;
    tray_icon::Icon::from_rgba(image.rgba_data().to_vec(), image.width(), image.height())
        .map_err(|error| Error::Tray(error.to_string()))
}

/// Script that routes the webview right-click to the Rust context menu and
/// exposes menu/tray events to JavaScript as `ferron:menu` / `ferron:tray`.
pub(crate) fn context_menu_script() -> &'static str {
    "window.addEventListener('contextmenu', (event) => { \
       event.preventDefault(); \
       window.ferron.invoke('menu.context'); \
     });"
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    fn sample() -> Menu {
        Menu::new()
            .item("Open", "Ctrl+O", "open")
            .separator()
            .submenu("Help", Menu::new().item("About", "", "about"))
            .on_click("about", || {})
    }

    #[test]
    fn collects_ids_from_submenus() {
        assert_eq!(sample().ids(), vec!["open", "about"]);
    }

    #[test]
    fn empty_accelerator_becomes_none() {
        let menu = Menu::new().item("About", "  ", "about");
        assert!(matches!(
            &menu.entries[0],
            Entry::Item { accelerator: None, .. }
        ));
    }

    #[test]
    fn valid_accelerators_pass_validation() {
        assert!(sample().validate().is_ok());
        assert!(Menu::new().item("Quit", "Ctrl+Q", "quit").validate().is_ok());
    }

    #[test]
    fn invalid_accelerator_is_rejected() {
        let menu = Menu::new().item("Bad", "Ctrl+Nope+", "bad");
        assert!(matches!(menu.validate(), Err(Error::Menu(_))));
    }

    #[test]
    fn callbacks_include_submenus_and_run() {
        let hits = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&hits);
        let menu = Menu::new().submenu(
            "File",
            Menu::new()
                .item("Quit", "Ctrl+Q", "quit")
                .on_click("quit", move || {
                    counter.fetch_add(1, Ordering::SeqCst);
                }),
        );
        let callbacks = menu.all_callbacks();
        callbacks["quit"]();
        assert_eq!(hits.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn native_requests_carry_method_and_params() {
        let request = native_request("native.menu", serde_json::json!({ "id": "x" }));
        assert_eq!(request.method, "native.menu");
        assert_eq!(request.params["id"], "x");
    }
}
