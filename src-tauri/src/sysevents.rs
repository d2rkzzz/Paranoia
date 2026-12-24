//! Hidden system-event window: display/DPI/work-area changes, foreground
//! changes, power wake and Explorer (shell) restarts, debounced ~150ms.
//! Broadcast messages are not delivered to message-only windows, so this is
//! a real top-level window that is simply never shown (tool window +
//! no-activate, so it cannot take focus or appear in Alt+Tab/taskbar).

use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::WindowsAndMessaging::{
    ChangeWindowMessageFilterEx, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
    PeekMessageW, PostMessageW, RegisterClassW, RegisterWindowMessageW, TranslateMessage,
    EVENT_SYSTEM_FOREGROUND, MSG, MSGFLT_ALLOW, PM_REMOVE, WINEVENT_OUTOFCONTEXT, WM_APP, WM_DISPLAYCHANGE, WM_DPICHANGED, WM_POWERBROADCAST,
    WM_SETTINGCHANGE, WNDCLASSW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SysEvent {
    /// Display connect/disconnect, resolution, DPI, taskbar/work-area move.
    Layout,
    /// Foreground window changed (fullscreen recheck trigger).
    Foreground,
    /// Resume from sleep/hibernate.
    Wake,
    /// Explorer restarted (TaskbarCreated). Tray re-add is handled by the
    /// tray-icon crate itself; this only re-places the notch.
    ShellRestart,
}

const KINDS: [SysEvent; 4] = [SysEvent::Layout, SysEvent::Foreground, SysEvent::Wake, SysEvent::ShellRestart];
static DIRTY: [AtomicBool; 4] = [AtomicBool::new(false), AtomicBool::new(false), AtomicBool::new(false), AtomicBool::new(false)];
static LAST_MS: [AtomicU64; 4] = [AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0)];
static TASKBAR_CREATED: AtomicU64 = AtomicU64::new(0);
static EVENT_HWND: AtomicIsize = AtomicIsize::new(0);
static THREAD: Mutex<Option<std::thread::JoinHandle<()>>> = Mutex::new(None);
const WM_STOP: u32 = WM_APP + 7;
// PBT_APMRESUMEAUTOMATIC / PBT_APMRESUMESUSPEND
const PBT_RESUME: [usize; 2] = [0x0012, 0x0007];

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

fn mark(kind: SysEvent) {
    let i = KINDS.iter().position(|k| *k == kind).unwrap_or(0);
    LAST_MS[i].store(now_ms(), Ordering::Relaxed);
    DIRTY[i].store(true, Ordering::Relaxed);
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let taskbar = TASKBAR_CREATED.load(Ordering::Relaxed) as u32;
    if taskbar != 0 && msg == taskbar {
        mark(SysEvent::ShellRestart);
    } else {
        match msg {
            WM_DISPLAYCHANGE | WM_DPICHANGED => mark(SysEvent::Layout),
            // SPI_SETWORKAREA (0x002F) is the taskbar/work-area move; other
            // setting changes do not move the notch.
            WM_SETTINGCHANGE if w.0 == 0x002F => mark(SysEvent::Layout),
            WM_POWERBROADCAST if PBT_RESUME.contains(&w.0) => mark(SysEvent::Wake),
            _ => {}
        }
    }
    DefWindowProcW(hwnd, msg, w, l)
}

unsafe extern "system" fn win_event(
    _hook: windows::Win32::UI::Accessibility::HWINEVENTHOOK,
    _event: u32,
    _hwnd: HWND,
    _id_object: i32,
    _id_child: i32,
    _thread: u32,
    _time: u32,
) {
    mark(SysEvent::Foreground);
}

/// Start the event thread. `on_event` runs on that thread after the
/// 150ms debounce; keep it cheap and non-blocking.
pub fn start<F: Fn(SysEvent) + Send + 'static>(on_event: F) {
    let handle = std::thread::spawn(move || unsafe {
        let Ok(module) = GetModuleHandleW(None) else { return };
        let hinstance = windows::Win32::Foundation::HINSTANCE(module.0);
        let class_name: Vec<u16> = "ParanoiaSysEvents\0".encode_utf16().collect();
        let class = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: hinstance,
            lpszClassName: PCWSTR(class_name.as_ptr()),
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            return;
        }
        let Ok(hwnd) = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            PCWSTR(class_name.as_ptr()),
            PCWSTR::null(),
            WS_POPUP,
            0, 0, 0, 0,
            None, None,
            Some(hinstance),
            None,
        ) else { return };
        EVENT_HWND.store(hwnd.0 as isize, Ordering::Relaxed);
        let taskbar_name: Vec<u16> = "TaskbarCreated\0".encode_utf16().collect();
        let taskbar = RegisterWindowMessageW(PCWSTR(taskbar_name.as_ptr()));
        if taskbar != 0 {
            TASKBAR_CREATED.store(taskbar as u64, Ordering::Relaxed);
            // Let the broadcast through UIPI if Paranoia runs elevated.
            let _ = ChangeWindowMessageFilterEx(hwnd, taskbar, MSGFLT_ALLOW, None);
        }
        let hook = SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            None,
            Some(win_event),
            0,
            0,
            WINEVENT_OUTOFCONTEXT,
        );
        let mut msg = MSG::default();
        'outer: loop {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_STOP {
                    break 'outer;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            let now = now_ms();
            for (i, kind) in KINDS.iter().enumerate() {
                if DIRTY[i].load(Ordering::Relaxed)
                    && now.saturating_sub(LAST_MS[i].load(Ordering::Relaxed)) >= 150
                {
                    DIRTY[i].store(false, Ordering::Relaxed);
                    on_event(*kind);
                }
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        if !hook.0.is_null() {
            let _ = UnhookWinEvent(hook);
        }
        let _ = DestroyWindow(hwnd);
        EVENT_HWND.store(0, Ordering::Relaxed);
    });
    if let Ok(mut t) = THREAD.lock() {
        *t = Some(handle);
    }
}

/// Stop the event thread and wait for it: destroy window, unhook, join.
/// Safe to call when never started.
pub fn stop() {
    let hwnd = EVENT_HWND.load(Ordering::Relaxed);
    if hwnd != 0 {
        unsafe {
            let _ = PostMessageW(Some(HWND(hwnd as *mut _)), WM_STOP, WPARAM(0), LPARAM(0));
        }
    }
    if let Ok(mut t) = THREAD.lock() {
        if let Some(handle) = t.take() {
            let _ = handle.join();
        }
    }
}
