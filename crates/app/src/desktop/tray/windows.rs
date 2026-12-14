//! The Windows icon: a hidden window on a thread of its own, with its message loop (as Hangar's desktop app does).
//! Not a message-only window: those never get `TaskbarCreated`, which asks for the icon again when Explorer restarts.
//! New mail shows as the icon's balloon, which Windows turns into a toast.

#![expect(unsafe_code, reason = "the tray icon is only reachable through the Win32 shell API")]

use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_USER, NIM_ADD, NIM_DELETE, NIM_MODIFY, NIN_BALLOONUSERCLICK,
    NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIcon, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DispatchMessageW,
    GetCursorPos, GetMessageW, GetSystemMetrics, HICON, KillTimer, MF_SEPARATOR, MF_STRING, MSG, PostMessageW,
    PostQuitMessage, RegisterClassW, RegisterWindowMessageW, SM_CXSMICON, SendMessageW, SetForegroundWindow, SetTimer,
    TPM_BOTTOMALIGN, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu, TranslateMessage, WINDOW_EX_STYLE,
    WINDOW_STYLE, WM_APP, WM_CLOSE, WM_DESTROY, WM_LBUTTONUP, WM_NULL, WM_RBUTTONUP, WM_TIMER, WNDCLASSW,
};
use windows::core::{HSTRING, PCWSTR, w};

use super::Picture;
use crate::desktop::Event;
use crate::desktop::badge::Rgba;
use crate::newmail::{Notice, tooltip};

/// The icon's clicks, as the shell reports them.
const CALLBACK: u32 = WM_APP + 1;
/// The unread count changed: `wparam` holds it.
const UNREAD: u32 = WM_APP + 2;
/// A notice waits in [`PENDING`].
const NOTIFY: u32 = WM_APP + 3;
const ICON_ID: u32 = 1;
const OPEN: usize = 1;
const QUIT: usize = 2;
const RETRY_TIMER: usize = 1;
const RETRY_MS: u32 = 2000;

static EVENTS: OnceLock<async_channel::Sender<Event>> = OnceLock::new();
static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);
/// The icon is in the tray. Without it closing must not hide the window: there would be no way back.
static ONLINE: AtomicBool = AtomicBool::new(false);
static UNREAD_COUNT: AtomicU64 = AtomicU64::new(0);
/// The two icons, made once on the tray's thread.
static PLAIN: AtomicIsize = AtomicIsize::new(0);
static BADGED: AtomicIsize = AtomicIsize::new(0);
/// The notice to show next, handed from the app's thread to the tray's.
static PENDING: Mutex<Option<Notice>> = Mutex::new(None);
/// The message the balloon on screen is about, opened when it is clicked.
static SHOWN: Mutex<Option<i64>> = Mutex::new(None);

fn send(event: Event) {
    if let Some(events) = EVENTS.get() {
        let _ = events.try_send(event);
    }
}

pub(super) struct Handle {
    hwnd: isize,
    online: &'static AtomicBool,
}

impl Handle {
    fn window(&self) -> HWND {
        HWND(self.hwnd as _)
    }

    pub(super) fn online(&self) -> bool {
        self.online.load(Ordering::Relaxed)
    }

    pub(super) fn set_unread(&self, unread: u64) {
        UNREAD_COUNT.store(unread, Ordering::Relaxed);
        unsafe {
            let _ = PostMessageW(Some(self.window()), UNREAD, WPARAM(0), LPARAM(0));
        }
    }

    pub(super) fn notify(&self, notice: &Notice) {
        *PENDING.lock().unwrap_or_else(PoisonError::into_inner) = Some(notice.clone());
        unsafe {
            let _ = PostMessageW(Some(self.window()), NOTIFY, WPARAM(0), LPARAM(0));
        }
    }
}

impl Drop for Handle {
    // Synchronous: whoever drops the icon to end the app goes on only once it has left the tray.
    fn drop(&mut self) {
        unsafe {
            SendMessageW(self.window(), WM_CLOSE, None, None);
        }
    }
}

pub(super) fn start(events: async_channel::Sender<Event>, picture: &Picture) -> Result<Handle, String> {
    // One channel for the life of the process.
    let _ = EVENTS.set(events);
    let side = unsafe { GetSystemMetrics(SM_CXSMICON) }.max(16).unsigned_abs();
    let (plain, badged) = (icon(&picture.plain, side)?, icon(&picture.badged, side)?);
    let (ready, wait) = std::sync::mpsc::channel::<Result<isize, String>>();
    std::thread::Builder::new()
        .name("pmail-tray".into())
        .spawn(move || {
            PLAIN.store(plain, Ordering::Relaxed);
            BADGED.store(badged, Ordering::Relaxed);
            match create() {
                Ok(hwnd) => {
                    let _ = ready.send(Ok(hwnd.0 as isize));
                    pump();
                }
                Err(reason) => {
                    let _ = ready.send(Err(reason));
                }
            }
        })
        .map_err(|e| e.to_string())?;
    wait.recv()
        .map_err(|e| e.to_string())?
        .map(|hwnd| Handle { hwnd, online: &ONLINE })
}

/// `image` at the system's small icon size, as an icon handle. The executable carries no icon resource, so the icon
/// is built from the PNG: the shell's own scaling of a 256 px icon comes out blurred.
fn icon(image: &Rgba, side: u32) -> Result<isize, String> {
    let frame = image::RgbaImage::from_raw(image.width, image.height, image.pixels.clone())
        .ok_or("the icon's pixels do not fill its size")?;
    let small = image::imageops::resize(&frame, side, side, image::imageops::FilterType::Lanczos3);
    // The colour bits in BGRA, with the alpha the shell blends by; the mask stays clear.
    let mut colour = small.into_raw();
    for pixel in colour.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    let mask = vec![0_u8; side.div_ceil(16) as usize * 2 * side as usize];
    let side = i32::try_from(side).map_err(|e| e.to_string())?;
    let module = unsafe { GetModuleHandleW(PCWSTR::null()) }.map_err(|e| e.to_string())?;
    let handle = unsafe { CreateIcon(Some(module.into()), side, side, 1, 32, mask.as_ptr(), colour.as_ptr()) }
        .map_err(|e| e.to_string())?;
    Ok(handle.0 as isize)
}

fn create() -> Result<HWND, String> {
    unsafe {
        let module = GetModuleHandleW(PCWSTR::null()).map_err(|e| e.to_string())?;
        let class = w!("PMailTray");
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(proc),
            hInstance: module.into(),
            lpszClassName: class,
            ..Default::default()
        });
        TASKBAR_CREATED.store(RegisterWindowMessageW(w!("TaskbarCreated")), Ordering::Relaxed);
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class,
            w!("PMail"),
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            None,
            None,
            Some(module.into()),
            None,
        )
        .map_err(|e| e.to_string())?;
        if !put_icon(hwnd) {
            let _ = windows::Win32::UI::WindowsAndMessaging::DestroyWindow(hwnd);
            return Err("Shell_NotifyIcon".into());
        }
        ONLINE.store(true, Ordering::Relaxed);
        Ok(hwnd)
    }
}

/// Copies `text` into a fixed UTF-16 field, cut to fit and ended by a zero.
fn fill(field: &mut [u16], text: &str) {
    let room = field.len().saturating_sub(1);
    for (slot, unit) in field.iter_mut().zip(text.encode_utf16().take(room).chain([0])) {
        *slot = unit;
    }
}

fn icon_data(hwnd: HWND) -> NOTIFYICONDATAW {
    let unread = UNREAD_COUNT.load(Ordering::Relaxed);
    let icon = if unread > 0 { &BADGED } else { &PLAIN };
    let mut data = NOTIFYICONDATAW {
        cbSize: u32::try_from(std::mem::size_of::<NOTIFYICONDATAW>()).unwrap_or(u32::MAX),
        hWnd: hwnd,
        uID: ICON_ID,
        uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
        uCallbackMessage: CALLBACK,
        hIcon: HICON(icon.load(Ordering::Relaxed) as _),
        ..Default::default()
    };
    fill(&mut data.szTip, &tooltip(unread));
    data
}

/// Adds the icon. `TaskbarCreated` also comes with the icon still there (a scale change): then adding fails and an
/// update confirms it is there.
fn put_icon(hwnd: HWND) -> bool {
    let data = icon_data(hwnd);
    unsafe {
        Shell_NotifyIconW(NIM_ADD, &raw const data).as_bool()
            || Shell_NotifyIconW(NIM_MODIFY, &raw const data).as_bool()
    }
}

fn balloon(hwnd: HWND) {
    let Some(notice) = PENDING.lock().unwrap_or_else(PoisonError::into_inner).take() else {
        return;
    };
    let mut data = icon_data(hwnd);
    data.uFlags |= NIF_INFO;
    data.dwInfoFlags = NIIF_USER;
    fill(&mut data.szInfoTitle, &notice.title);
    fill(&mut data.szInfo, &notice.body);
    *SHOWN.lock().unwrap_or_else(PoisonError::into_inner) = notice.message;
    unsafe {
        let _ = Shell_NotifyIconW(NIM_MODIFY, &raw const data);
    }
}

fn pump() {
    let mut message = MSG::default();
    unsafe {
        // `GetMessageW` answers -1 on error: only a positive answer goes on.
        while GetMessageW(&raw mut message, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&raw const message);
            DispatchMessageW(&raw const message);
        }
    }
}

fn menu(hwnd: HWND) {
    let (open, quit) = (HSTRING::from("Abrir PMail"), HSTRING::from("Sair"));
    let picked = unsafe {
        let Ok(menu) = CreatePopupMenu() else { return };
        let _ = AppendMenuW(menu, MF_STRING, OPEN, PCWSTR(open.as_ptr()));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_STRING, QUIT, PCWSTR(quit.as_ptr()));
        let mut at = POINT::default();
        let _ = GetCursorPos(&raw mut at);
        // Without the owner window in front, the menu does not close on a click elsewhere.
        let _ = SetForegroundWindow(hwnd);
        let picked = TrackPopupMenu(
            menu,
            TPM_RIGHTBUTTON | TPM_BOTTOMALIGN | TPM_RETURNCMD | TPM_NONOTIFY,
            at.x,
            at.y,
            Some(0),
            hwnd,
            None,
        );
        // The system's recipe so the next menu does not vanish on its own.
        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
        picked.0
    };
    match usize::try_from(picked) {
        Ok(OPEN) => send(Event::Open(None)),
        Ok(QUIT) => send(Event::Quit),
        _ => {}
    }
}

unsafe extern "system" fn proc(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        CALLBACK => {
            match u32::try_from(lparam.0).unwrap_or_default() {
                WM_LBUTTONUP => send(Event::Open(None)),
                WM_RBUTTONUP => menu(hwnd),
                NIN_BALLOONUSERCLICK => {
                    let message = SHOWN.lock().unwrap_or_else(PoisonError::into_inner).take();
                    send(Event::Open(message));
                }
                _ => {}
            }
            LRESULT(0)
        }
        UNREAD => {
            let data = icon_data(hwnd);
            unsafe {
                let _ = Shell_NotifyIconW(NIM_MODIFY, &raw const data);
            }
            LRESULT(0)
        }
        NOTIFY => {
            balloon(hwnd);
            LRESULT(0)
        }
        // Explorer came back and does not take icons yet: try again until it does.
        WM_TIMER if wparam.0 == RETRY_TIMER => {
            if put_icon(hwnd) {
                let _ = unsafe { KillTimer(Some(hwnd), RETRY_TIMER) };
                ONLINE.store(true, Ordering::Relaxed);
            }
            LRESULT(0)
        }
        // The `WM_CLOSE` the drop sends falls to the system's default, which destroys the window and lands here.
        WM_DESTROY => {
            let data = icon_data(hwnd);
            unsafe {
                let _ = Shell_NotifyIconW(NIM_DELETE, &raw const data);
                PostQuitMessage(0);
            }
            ONLINE.store(false, Ordering::Relaxed);
            LRESULT(0)
        }
        // Explorer restarted: the new tray does not know the icon.
        other if other != 0 && other == TASKBAR_CREATED.load(Ordering::Relaxed) => {
            let online = put_icon(hwnd);
            ONLINE.store(online, Ordering::Relaxed);
            if !online {
                unsafe {
                    SetTimer(Some(hwnd), RETRY_TIMER, RETRY_MS, None);
                }
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}
