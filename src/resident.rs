//! Windows only: staying in memory with a hidden window, and the global hotkey.
//!
//! `RegisterHotKey` cannot express a combination of nothing but modifiers, so a
//! low-level keyboard hook watches for Shift+Win. It acts when the keys are released,
//! and only if no other key was pressed meanwhile: Win+Shift+S and its like keep
//! their meaning.

use std::{
    cell::RefCell,
    ptr::{null, null_mut},
    sync::mpsc::{Sender, channel},
    thread,
};

use windows_sys::Win32::{
    Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
    Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint},
    System::{
        LibraryLoader::GetModuleHandleW,
        Threading::{CreateEventW, INFINITE, SetEvent, WaitForSingleObject},
    },
    UI::{
        Input::{
            KeyboardAndMouse::{
                GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
                SendInput,
            },
            RAWINPUTDEVICE, RIDEV_REMOVE, RegisterRawInputDevices,
        },
        WindowsAndMessaging::{
            AllowSetForegroundWindow, CallNextHookEx, GetForegroundWindow, GetMessageW,
            GetWindowRect, IsIconic, IsWindowVisible, KBDLLHOOKSTRUCT, MSG, SW_HIDE, SW_RESTORE,
            SW_SHOW, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SetForegroundWindow, SetWindowPos,
            SetWindowsHookExW, ShowWindow, WH_KEYBOARD_LL, WM_KEYDOWN, WM_SYSKEYDOWN,
        },
    },
};

const ASFW_ANY: u32 = u32::MAX;
/// A key code that is assigned to nothing.
const NO_KEY: u16 = 0xE8;
/// Marks our own input, so that the hook ignores it.
const OURS: usize = 0x5146_4E44;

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
        ignore_raw_keyboard();
        let (signals, inbox) = channel();

        // Window calls wait for the UI thread, which the hook must never do:
        // Windows drops hooks that are slow to answer.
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
            HOOK.set(Some((Chord::default(), signals)));
            // SAFETY: `on_key` has the signature of a keyboard hook, and this
            // thread pumps messages, which is how the hook gets called.
            unsafe {
                let hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(on_key), GetModuleHandleW(null()), 0);
                if hook.is_null() {
                    let e = std::io::Error::last_os_error();
                    return send(Command::Failed(format!("No hotkey: {e}")));
                }
                let mut message: MSG = std::mem::zeroed();
                while GetMessageW(&mut message, null_mut(), 0, 0) > 0 {}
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
}

/// winit subscribes to raw keyboard input, which nothing here uses. While a
/// window of ours has the focus, that keeps Windows from calling keyboard hooks.
fn ignore_raw_keyboard() {
    let keyboard =
        RAWINPUTDEVICE { usUsagePage: 1, usUsage: 6, dwFlags: RIDEV_REMOVE, hwndTarget: null_mut() };
    // SAFETY: the count and size describe the one device passed.
    unsafe { RegisterRawInputDevices(&keyboard, 1, size_of::<RAWINPUTDEVICE>() as u32) };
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
        // Only the process behind the latest input may take the foreground.
        press_nothing();
        SetForegroundWindow(window);
    }
}

fn press_nothing() {
    let key = |flags| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT { wVk: NO_KEY, wScan: 0, dwFlags: flags, time: 0, dwExtraInfo: OURS },
        },
    };
    let inputs = [key(0), key(KEYEVENTF_KEYUP)];
    // SAFETY: the length and element size describe `inputs`.
    unsafe { SendInput(inputs.len() as u32, inputs.as_ptr(), size_of::<INPUT>() as i32) };
}

thread_local! {
    static HOOK: RefCell<Option<(Chord, Sender<Signal>)>> = const { RefCell::new(None) };
}

unsafe extern "system" fn on_key(code: i32, message: WPARAM, data: LPARAM) -> LRESULT {
    if code >= 0 {
        // SAFETY: Windows passes a valid struct whenever `code` is not negative.
        let key = unsafe { &*(data as *const KBDLLHOOKSTRUCT) };
        if key.dwExtraInfo != OURS {
            let down = matches!(message as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
            // The borrow must end before `press_nothing`, which may call back here.
            let armed = HOOK.with_borrow_mut(|hook| {
                let Some((chord, signals)) = hook else { return false };
                // Releases go unseen while the lock screen is up. This key is
                // not in the system's state yet, so held keys are older ones.
                if down && !MODIFIERS.iter().any(|&(vk, _)| is_down(vk)) {
                    *chord = Chord::default();
                }
                match chord.key(key.vkCode, down) {
                    Some(Step::Armed) => return true,
                    Some(Step::Fired) => {
                        let _ = signals.send(Signal::Toggle);
                    }
                    None => {}
                }
                false
            });
            if armed {
                // Releasing Win opens the Start menu unless a key came between.
                press_nothing();
            }
        }
    }
    // SAFETY: the arguments are passed on as they came.
    unsafe { CallNextHookEx(null_mut(), code, message, data) }
}

fn is_down(vk: u32) -> bool {
    // SAFETY: only queries; any key code is allowed.
    unsafe { GetAsyncKeyState(vk as i32) < 0 }
}

const SHIFT: u8 = 1;
const CTRL: u8 = 2;
const WIN: u8 = 4;

/// Left and right keys, and what they count as.
const MODIFIERS: [(u32, u8); 6] =
    [(0xA0, SHIFT), (0xA1, SHIFT), (0xA2, CTRL), (0xA3, CTRL), (0x5B, WIN), (0x5C, WIN)];

/// What has to be pressed, no more and no less.
const HOTKEY: u8 = SHIFT | WIN;

#[derive(Debug, PartialEq)]
enum Step {
    /// The hotkey is held, and counts once it is released.
    Armed,
    Fired,
}

/// Follows the modifier keys from the first press to the last release.
#[derive(Default)]
struct Chord {
    /// One bit per entry of `MODIFIERS`.
    held: u8,
    /// Every modifier pressed since the first.
    pressed: u8,
    /// Another key was involved, or the chord has fired.
    spent: bool,
}

impl Chord {
    fn key(&mut self, vk: u32, down: bool) -> Option<Step> {
        let Some(i) = MODIFIERS.iter().position(|&(key, _)| key == vk) else {
            self.spent |= down && self.held != 0;
            return None;
        };
        if down {
            self.held |= 1 << i;
            let before = self.pressed;
            self.pressed |= MODIFIERS[i].1;
            let armed = !self.spent && self.pressed != before && self.pressed == HOTKEY;
            return armed.then_some(Step::Armed);
        }
        self.held &= !(1 << i);
        let fired = !self.spent && self.pressed == HOTKEY;
        self.spent = true;
        if self.held == 0 {
            *self = Self::default();
        }
        fired.then_some(Step::Fired)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LSHIFT: u32 = 0xA0;
    const RSHIFT: u32 = 0xA1;
    const LCTRL: u32 = 0xA2;
    const LWIN: u32 = 0x5B;
    const ALT: u32 = 0xA4;
    const S: u32 = 0x53;

    /// How often the hotkey fires. `true` presses a key, `false` releases it.
    fn fired(keys: &[(u32, bool)]) -> usize {
        let mut chord = Chord::default();
        keys.iter().filter(|&&(vk, down)| chord.key(vk, down) == Some(Step::Fired)).count()
    }

    #[test]
    fn fires_once_in_any_order() {
        for (a, b) in [(LSHIFT, LWIN), (LWIN, RSHIFT)] {
            for (c, d) in [(a, b), (b, a)] {
                assert_eq!(fired(&[(a, true), (b, true), (b, true), (c, false), (d, false)]), 1);
            }
        }
    }

    #[test]
    fn leaves_other_shortcuts_alone() {
        for other in [S, ALT, LCTRL] {
            let got = fired(&[
                (LWIN, true), (LSHIFT, true), (other, true),
                (other, false), (LSHIFT, false), (LWIN, false),
            ]);
            assert_eq!(got, 0);
        }
        assert_eq!(fired(&[(LWIN, true), (LWIN, false)]), 0);
        assert_eq!(fired(&[(LSHIFT, true), (LSHIFT, false), (LWIN, true), (LWIN, false)]), 0);
        assert_eq!(fired(&[(LCTRL, true), (LWIN, true), (LWIN, false), (LCTRL, false)]), 0);
    }

    #[test]
    fn works_again_after_another_shortcut() {
        let got = fired(&[
            (LWIN, true), (LSHIFT, true), (S, true), (S, false), (LSHIFT, false), (LWIN, false),
            (LWIN, true), (LSHIFT, true), (LSHIFT, false), (LWIN, false),
        ]);
        assert_eq!(got, 1);
    }
}
