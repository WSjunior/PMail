//! The AppIndicator under `tray-icon`'s Linux icon, reached where `tray-icon` stops: the left click, the middle click
//! and the tooltip. This is the crate's only unsafe code.
//!
//! On Linux `tray-icon` delivers no click at all: a bar calls the StatusNotifierItem's `Activate` on a left click,
//! which libayatana-appindicator turns into its `activate` GObject signal ([`on_activate`]). Bars like Waybar open the
//! menu on a left click instead, because libayatana-appindicator does not publish `ItemIsMenu`; there the middle click
//! (`SecondaryActivate`) is pointed at the menu's first item, "Abrir PMail" ([`middle_click_opens_first_item`]).
//! `tray-icon` ignores tooltips on Linux, and libayatana-appindicator has no tooltip call: the item's `Title`, which
//! bars show when the item has no tooltip, carries the text ([`set_title`]).
#![expect(
    unsafe_code,
    reason = "GObject signals and libayatana-appindicator calls that tray-icon does not wrap, as PDesk does"
)]

use crate::error::Error;
use gtk::glib::ffi::{GType, gpointer};
use gtk::glib::gobject_ffi;
use gtk::prelude::{ContainerExt, ObjectType};
use libloading::{Library, Symbol};
use std::ffi::{CString, c_int};
use tray_icon::TrayIcon;

/// The libraries `libappindicator-sys` opens, in its order.
const LIBRARIES: [&str; 2] = ["libayatana-appindicator3.so.1", "libappindicator3.so.1"];

/// What runs on each left click.
type OnClick = Box<dyn FnMut()>;

/// Opens the library `tray-icon` is about to use. `libappindicator-sys` panics when none loads, so the tray checks
/// first and goes on without an icon.
///
/// # Errors
/// [`Error::Tray`] naming each library and why it did not load.
pub fn load() -> Result<(), Error> {
    library().map(drop)
}

fn library() -> Result<Library, Error> {
    let mut failures = Vec::new();
    for name in LIBRARIES {
        // SAFETY: opens a system library already meant to be loaded; its initialisers are GLib's and GTK's.
        match unsafe { Library::new(name) } {
            Ok(library) => return Ok(library),
            Err(e) => failures.push(format!("{name}: {e}")),
        }
    }
    Err(Error::Tray(failures.join("; ")))
}

/// Runs `on_click` on each left click on the icon, on the GTK thread.
///
/// # Errors
/// [`Error::Tray`] when the library has no `activate` signal (an old one) or the icon is no AppIndicator.
pub fn on_activate(tray: &TrayIcon, on_click: impl FnMut() + 'static) -> Result<(), Error> {
    let (object, kind) = app_indicator(tray)?;
    // SAFETY: `object` is a live AppIndicator (checked in `app_indicator`) and this is the GTK thread.
    unsafe {
        if gobject_ffi::g_signal_lookup(c"activate".as_ptr(), kind) == 0 {
            return Err(Error::Tray(
                "the appindicator library has no activate signal (an old version)".into(),
            ));
        }
        let on_click: OnClick = Box::new(on_click);
        let data = Box::into_raw(Box::new(on_click)).cast::<std::ffi::c_void>();
        let handler: unsafe extern "C" fn(*mut gobject_ffi::GObject, c_int, c_int, gpointer) = activated;
        let id = gobject_ffi::g_signal_connect_data(
            object,
            c"activate".as_ptr(),
            // SAFETY: GLib calls the handler with the `activate` signal's arguments (indicator, x, y, data).
            Some(std::mem::transmute::<
                unsafe extern "C" fn(*mut gobject_ffi::GObject, c_int, c_int, gpointer),
                unsafe extern "C" fn(),
            >(handler)),
            data,
            Some(release),
            // G_CONNECT_DEFAULT, which gobject-sys names only for GLib 2.74 and later.
            0,
        );
        if id == 0 {
            release(data, std::ptr::null_mut());
            return Err(Error::Tray("the activate signal did not connect".into()));
        }
    }
    Ok(())
}

/// Points the middle click (`SecondaryActivate`) at the menu's first item.
///
/// # Errors
/// [`Error::Tray`] when the library lacks the calls or the icon has no menu.
pub fn middle_click_opens_first_item(tray: &TrayIcon) -> Result<(), Error> {
    type GetMenu = unsafe extern "C" fn(*mut gobject_ffi::GObject) -> *mut gtk::ffi::GtkMenu;
    type SetSecondary = unsafe extern "C" fn(*mut gobject_ffi::GObject, *mut gtk::ffi::GtkWidget);
    let (object, _) = app_indicator(tray)?;
    let library = library()?;
    // SAFETY: both symbols have these C signatures in libayatana-appindicator and libappindicator.
    let (get_menu, set_secondary): (Symbol<GetMenu>, Symbol<SetSecondary>) = unsafe {
        (
            symbol(&library, b"app_indicator_get_menu\0")?,
            symbol(&library, b"app_indicator_set_secondary_activate_target\0")?,
        )
    };
    // SAFETY: `object` is a live AppIndicator on the GTK thread; the menu may be null.
    let menu = unsafe { get_menu(object) };
    if menu.is_null() {
        return Err(Error::Tray("the indicator has no GTK menu".into()));
    }
    // SAFETY: `menu` is the indicator's non-null menu; `from_glib_none` takes its own reference.
    let menu: gtk::Menu = unsafe { gtk::glib::translate::from_glib_none(menu) };
    let first = menu
        .children()
        .into_iter()
        .next()
        .ok_or_else(|| Error::Tray("the tray menu is empty".into()))?;
    // SAFETY: `first` is a live child of the indicator's menu, on the GTK thread.
    unsafe { set_secondary(object, first.as_ptr()) };
    Ok(())
}

/// Sets the item's `Title`, which bars show as the tooltip.
///
/// # Errors
/// [`Error::Tray`] when the library lacks the call or `title` holds a NUL.
pub fn set_title(tray: &TrayIcon, title: &str) -> Result<(), Error> {
    type SetTitle = unsafe extern "C" fn(*mut gobject_ffi::GObject, *const std::ffi::c_char);
    let (object, _) = app_indicator(tray)?;
    let title = CString::new(title).map_err(|e| Error::Tray(e.to_string()))?;
    let library = library()?;
    // SAFETY: `app_indicator_set_title` takes an AppIndicator and a UTF-8 string it copies.
    let set: Symbol<SetTitle> = unsafe { symbol(&library, b"app_indicator_set_title\0")? };
    // SAFETY: `object` is a live AppIndicator on the GTK thread and `title` outlives the call.
    unsafe { set(object, title.as_ptr()) };
    Ok(())
}

/// # Safety
/// `T` must be the C signature of `name` in the library.
unsafe fn symbol<'a, T>(library: &'a Library, name: &[u8]) -> Result<Symbol<'a, T>, Error> {
    // SAFETY: the caller vouches for `T`.
    unsafe { library.get(name) }.map_err(|e| {
        Error::Tray(format!(
            "{}: {e}",
            String::from_utf8_lossy(name.strip_suffix(b"\0").unwrap_or(name))
        ))
    })
}

/// The icon's AppIndicator object and its GType. Taking `&TrayIcon`, which is neither `Send` nor `Sync`, keeps every
/// call on the thread that built the icon: the GTK thread.
fn app_indicator(tray: &TrayIcon) -> Result<(*mut gobject_ffi::GObject, GType), Error> {
    let not_one = || Error::Tray("the icon has no AppIndicator".into());
    // SAFETY: the pointer is valid while `tray` lives, and is only read here.
    let indicator = unsafe { tray.app_indicator() };
    // `libappindicator::AppIndicator` has a single field, the object's pointer; refuse anything else.
    if indicator.is_null() || size_of_pointee(indicator) != size_of::<*mut gobject_ffi::GObject>() {
        return Err(not_one());
    }
    // SAFETY: a pointer-sized struct whose only field is the object pointer, at offset 0.
    let object = unsafe { *indicator.cast::<*mut gobject_ffi::GObject>() };
    // SAFETY: plain GType lookups and an instance check on a non-null pointer.
    let kind = unsafe { gobject_ffi::g_type_from_name(c"AppIndicator".as_ptr()) };
    if kind == 0
        || object.is_null()
        // SAFETY: `object` is non-null and points at a GObject instance.
        || unsafe { gobject_ffi::g_type_check_instance_is_a(object.cast(), kind) } == 0
    {
        return Err(not_one());
    }
    Ok((object, kind))
}

const fn size_of_pointee<T>(_: *const T) -> usize {
    size_of::<T>()
}

unsafe extern "C" fn activated(_indicator: *mut gobject_ffi::GObject, _x: c_int, _y: c_int, data: gpointer) {
    // SAFETY: `data` is the `OnClick` boxed in `on_activate`, released only in `release` after the last signal; the
    // signal runs on the GTK thread, one at a time.
    let on_click = unsafe { &mut *data.cast::<OnClick>() };
    on_click();
}

unsafe extern "C" fn release(data: gpointer, _closure: *mut gobject_ffi::GClosure) {
    // SAFETY: `data` came from `Box::into_raw` in `on_activate`, and GLib releases it once.
    drop(unsafe { Box::from_raw(data.cast::<OnClick>()) });
}
