//! Windows only: staying in memory with a hidden window, and the global hotkey.
//!
//! Windows itself watches for the hotkey, and tells us only when it is pressed.
//! Nothing here sees other keys or sends any: programs that do either look like
//! cheats to the anti-cheat software of games.

use std::{
    ffi::c_void,
    ptr::{null, null_mut},
    sync::mpsc::channel,
    thread,
};

use windows_sys::Win32::{
    Foundation::{
        ERROR_ALREADY_EXISTS, ERROR_HOTKEY_ALREADY_REGISTERED, GetLastError, HWND, POINT, RECT,
    },
    Graphics::Dwm::{
        DWMWA_BORDER_COLOR, DWMWA_COLOR_DEFAULT, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND,
        DWMWCP_ROUND, DWMWCP_ROUNDSMALL, DwmSetWindowAttribute,
    },
    Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint},
    System::LibraryLoader::{GetModuleHandleW, GetProcAddress},
    System::Threading::{CreateEventW, INFINITE, SetEvent, WaitForSingleObject},
    UI::{
        Input::KeyboardAndMouse::{MOD_ALT, MOD_NOREPEAT, RegisterHotKey, VK_SPACE},
        WindowsAndMessaging::{
            AllowSetForegroundWindow, GetForegroundWindow, GetMessageW, GetWindowRect, IsIconic,
            IsWindowVisible, MSG, SW_HIDE, SW_RESTORE, SW_SHOW, SWP_NOACTIVATE, SWP_NOSIZE,
            SWP_NOZORDER, SetForegroundWindow, SetWindowPos, ShowWindow, WM_HOTKEY,
        },
    },
};

use crate::settings::{Corners, Settings};

const ASFW_ANY: u32 = u32::MAX;

/// What the app has to react to.
pub enum Command {
    Shown,
    Dismiss,
    Failed(String),
}

enum Signal {
    Toggle,
    Show,
}

/// Held by the one process that owns the hotkey: an event that others set to
/// ask for the window. The handle is never closed, as it is needed until exit.
pub struct Claim(isize);

/// `None` if rustfinder is already running. It has then been told to appear,
/// unless this start was to be `hidden`.
pub fn claim(hidden: bool) -> Option<Claim> {
    let name: Vec<u16> = "Local\\rustfinder-show\0".encode_utf16().collect();
    // SAFETY: `name` is NUL-terminated and outlives the call; the handle is checked.
    unsafe {
        let event = CreateEventW(null(), 0, 0, name.as_ptr());
        if !event.is_null() && GetLastError() == ERROR_ALREADY_EXISTS {
            if !hidden {
                // The user just started us, so we may pass the foreground on.
                AllowSetForegroundWindow(ASFW_ANY);
                SetEvent(event);
            }
            return None;
        }
        Some(Claim(event as isize))
    }
}

pub struct Resident {
    window: isize,
}

impl Resident {
    /// `send` delivers a command to the app and wakes it. Call this on the UI
    /// thread, once the event loop exists.
    pub fn start(claim: Claim, window: isize, send: impl Fn(Command) + Clone + Send + 'static) -> Self {
        let (signals, inbox) = channel();

        // Window calls wait for the UI thread, so they get a thread of their own.
        let app = send.clone();
        thread::spawn(move || {
            let window = window as HWND;
            for signal in inbox {
                match signal {
                    Signal::Toggle if in_front(window) => app(Command::Dismiss),
                    Signal::Toggle | Signal::Show => {
                        show(window);
                        app(Command::Shown);
                    }
                }
            }
        });

        let shows = signals.clone();
        thread::spawn(move || {
            // SAFETY: the handle stays open for the life of the process.
            while claim.0 != 0 && unsafe { WaitForSingleObject(claim.0 as _, INFINITE) } == 0 {
                let _ = shows.send(Signal::Show);
            }
        });

        thread::spawn(move || {
            // SAFETY: without a window, the hotkey belongs to this thread, which
            // reads its messages below.
            unsafe {
                if RegisterHotKey(null_mut(), 1, MOD_ALT | MOD_NOREPEAT, VK_SPACE.into()) == 0 {
                    return send(Command::Failed(if GetLastError() == ERROR_HOTKEY_ALREADY_REGISTERED {
                        "Another program already uses Alt+Space".into()
                    } else {
                        format!("Alt+Space does not work: {}", std::io::Error::last_os_error())
                    }));
                }
                let mut message: MSG = std::mem::zeroed();
                while GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
                    if message.message == WM_HOTKEY {
                        let _ = signals.send(Signal::Toggle);
                    }
                }
            }
        });
        Self { window }
    }

    /// Call this on the UI thread: only then does Windows give the keyboard
    /// back to the window that had it before.
    pub fn hide(&self) {
        // SAFETY: a stale window handle makes the call fail, nothing more.
        unsafe { ShowWindow(self.window as HWND, SW_HIDE) };
    }

    /// Set the looks that only Windows can give a window. `false` if this
    /// version of Windows does not have them: they came with Windows 11.
    pub fn style(&self, settings: &Settings) -> bool {
        let set = |attribute: i32, value: u32| {
            // SAFETY: all of these attributes are four bytes, and unknown ones
            // and stale window handles make the call fail, nothing more.
            unsafe {
                let size = size_of::<u32>() as u32;
                DwmSetWindowAttribute(self.window as HWND, attribute as u32, (&raw const value).cast(), size) == 0
            }
        };
        let corners = match settings.corners {
            Corners::Square => DWMWCP_DONOTROUND,
            Corners::Slight => DWMWCP_ROUNDSMALL,
            Corners::Round => DWMWCP_ROUND,
        };
        let [red, green, blue, _] = settings.theme().accent.to_array();
        let border =
            if settings.border { u32::from_le_bytes([red, green, blue, 0]) } else { DWMWA_COLOR_DEFAULT };
        set(DWMWA_BORDER_COLOR, border);
        blur_behind(self.window as HWND, settings.frosted);
        set(DWMWA_WINDOW_CORNER_PREFERENCE, corners as u32)
    }
}

/// Blur what shines through the window. Windows has a documented way as well
/// (DWMWA_SYSTEMBACKDROP_TYPE), but that often shows plain grey instead.
fn blur_behind(window: HWND, on: bool) {
    #[repr(C)]
    struct Accent {
        state: u32,
        flags: u32,
        color: u32,
        animation: u32,
    }
    #[repr(C)]
    struct Attribute {
        number: u32,
        value: *mut c_void,
        size: usize,
    }
    type SetAttribute = unsafe extern "system" fn(HWND, *mut Attribute) -> i32;
    const ACCENT: u32 = 19;
    const DISABLED: u32 = 0;
    const ACRYLIC: u32 = 4;
    /// As good as see-through: the app paints the colour itself. With 0, there is no blur.
    const TINT: u32 = 0x0100_0000;

    let library: Vec<u16> = "user32.dll\0".encode_utf16().collect();
    // SAFETY: the names are NUL-terminated, and user32 stays loaded. The function
    // has had this signature since Windows 10, and is not called if it is gone. It
    // copies the structs, and a stale window handle makes it fail, nothing more.
    unsafe {
        let user32 = GetModuleHandleW(library.as_ptr());
        let Some(function) = GetProcAddress(user32, c"SetWindowCompositionAttribute".as_ptr().cast()) else {
            return;
        };
        let set: SetAttribute = std::mem::transmute(function);
        let state = if on { ACRYLIC } else { DISABLED };
        let mut accent = Accent { state, flags: 0, color: TINT, animation: 0 };
        let value = (&raw mut accent).cast();
        set(window, &mut Attribute { number: ACCENT, value, size: size_of::<Accent>() });
    }
}

fn in_front(window: HWND) -> bool {
    // SAFETY: both calls only query, and accept stale handles.
    unsafe { IsWindowVisible(window) != 0 && GetForegroundWindow() == window }
}

/// Give the window the keyboard. If it was hidden, first centre it on the main
/// screen: wherever it was moved to only counts until it is hidden.
fn show(window: HWND) {
    // SAFETY: the structs are plain data of the right size, and stale window
    // handles make the calls fail, nothing more.
    unsafe {
        if IsIconic(window) != 0 {
            ShowWindow(window, SW_RESTORE);
        }
        let mut monitor: MONITORINFO = std::mem::zeroed();
        monitor.cbSize = size_of::<MONITORINFO>() as u32;
        let mut rect: RECT = std::mem::zeroed();
        let main = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        if IsWindowVisible(window) == 0
            && GetMonitorInfoW(main, &mut monitor) != 0
            && GetWindowRect(window, &mut rect) != 0
        {
            let screen = monitor.rcMonitor;
            let x = (screen.left + screen.right - (rect.right - rect.left)) / 2;
            let y = (screen.top + screen.bottom - (rect.bottom - rect.top)) / 2;
            SetWindowPos(window, null_mut(), x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        }
        ShowWindow(window, SW_SHOW);
        // Allowed, as we were just started or received the hotkey.
        SetForegroundWindow(window);
    }
}
