//! One Feather at a time. When Feather is already running, starting it again (a link clicked in
//! another app, the Start menu, a file) hands the link to the running Feather, which opens it in a
//! new tab and comes to the front. Two copies would fight over the same saved tabs and use twice
//! the memory.

use std::sync::OnceLock;
use std::time::Duration;

use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::Environment::GetCommandLineW;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

// Debug builds use names of their own, so a test copy never takes links meant for the Feather you use.
#[cfg(not(debug_assertions))]
const MUTEX: PCWSTR = w!("Local\\Feather.Instance");
#[cfg(not(debug_assertions))]
const CLASS: PCWSTR = w!("Feather.Instance");
#[cfg(debug_assertions)]
const MUTEX: PCWSTR = w!("Local\\Feather.Dev.Instance");
#[cfg(debug_assertions)]
const CLASS: PCWSTR = w!("Feather.Dev.Instance");
/// Marks Feather's own messages ("FTHR"), so other WM_COPYDATA traffic is ignored.
const MAGIC: usize = 0x4654_4852;
/// "Close every window and quit" ("FTQT", no data), sent by Setup before it replaces Feather. It
/// saves the tabs of every window, which closing the windows one by one wouldn't. Setup has its
/// own copy of this value (setup/system.rs).
const QUIT: usize = 0x4654_5154;
/// Limits on what a message may carry: it comes from another program.
const MAX_BYTES: usize = 64 * 1024;
const MAX_LINKS: usize = 16;

static ON_OPEN: OnceLock<Box<dyn Fn(Vec<String>) + Send + Sync>> = OnceLock::new();
static ON_QUIT: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();

/// The links Feather was started with. Windows starts it as `feather.exe --single-argument <link>`
/// for a clicked link or file (see the installer): everything after the flag is one link, spaces
/// included, so a link can't add switches of its own.
pub fn launch_links() -> Vec<String> {
    let raw = unsafe { GetCommandLineW().to_string() }.unwrap_or_default();
    const FLAG: &str = " --single-argument ";
    if let Some(i) = raw.find(FLAG) {
        let link = raw[i + FLAG.len()..].trim();
        let link = link.strip_prefix('"').and_then(|l| l.strip_suffix('"')).unwrap_or(link);
        return if link.is_empty() { Vec::new() } else { vec![link.to_string()] };
    }
    std::env::args().skip(1).filter(|a| !a.starts_with('-')).take(1).collect()
}

/// Returns false when another Feather is running: the links went to it, and this copy should quit.
pub fn claim(links: &[String]) -> bool {
    unsafe {
        let mutex = CreateMutexW(None, false, MUTEX);
        let other = GetLastError() == ERROR_ALREADY_EXISTS;
        // The mutex stays open for as long as this Feather runs (its handle is never closed).
        if mutex.is_err() || !other {
            return true;
        }
        // The other Feather may still be starting: give it a few seconds to open its mailbox.
        for _ in 0..50 {
            if let Ok(target) = FindWindowExW(Some(HWND_MESSAGE), None, CLASS, PCWSTR::null()) {
                return !send(target, links);
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        // It never answered (it may be closing): start normally rather than do nothing.
        true
    }
}

unsafe fn send(target: HWND, links: &[String]) -> bool {
    let text = links.join("\n");
    let data = COPYDATASTRUCT { dwData: MAGIC, cbData: text.len() as u32, lpData: text.as_ptr() as *mut _ };
    unsafe {
        // This copy was started by the user, so it may let the running Feather come to the front.
        let mut pid = 0;
        GetWindowThreadProcessId(target, Some(&mut pid));
        let _ = AllowSetForegroundWindow(pid);
        let mut result = 0usize;
        let sent = SendMessageTimeoutW(
            target,
            WM_COPYDATA,
            WPARAM(0),
            LPARAM(&data as *const _ as isize),
            SMTO_ABORTIFHUNG | SMTO_BLOCK,
            5000,
            Some(&mut result),
        );
        sent.0 != 0 && result == 1
    }
}

/// Opens the mailbox other copies of Feather send links to. `on_open` runs on the UI thread with
/// the links (none means "just come to the front"); they are untrusted text, checked like typed input.
/// `on_quit` runs when Setup asks Feather to quit.
pub fn listen(on_open: impl Fn(Vec<String>) + Send + Sync + 'static, on_quit: impl Fn() + Send + Sync + 'static) {
    if ON_OPEN.set(Box::new(on_open)).is_err() || ON_QUIT.set(Box::new(on_quit)).is_err() {
        return;
    }
    unsafe {
        let Ok(module) = GetModuleHandleW(None) else { return };
        let class = WNDCLASSW { lpfnWndProc: Some(mailbox), hInstance: module.into(), lpszClassName: CLASS, ..Default::default() };
        RegisterClassW(&class);
        // A message-only window: never shown, only reachable by its class name.
        let _ = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            CLASS,
            PCWSTR::null(),
            WINDOW_STYLE::default(),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            Some(module.into()),
            None,
        );
    }
}

unsafe extern "system" fn mailbox(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg == WM_COPYDATA && lparam.0 != 0 {
        let data = unsafe { &*(lparam.0 as *const COPYDATASTRUCT) };
        if data.dwData == QUIT && data.cbData == 0 {
            if let Some(f) = ON_QUIT.get() {
                f();
            }
            return LRESULT(1);
        }
        if data.dwData != MAGIC || data.cbData as usize > MAX_BYTES || (data.cbData > 0 && data.lpData.is_null()) {
            return LRESULT(0);
        }
        let bytes = if data.cbData == 0 {
            &[][..]
        } else {
            unsafe { std::slice::from_raw_parts(data.lpData as *const u8, data.cbData as usize) }
        };
        let Ok(text) = std::str::from_utf8(bytes) else { return LRESULT(0) };
        let links = text.lines().map(str::trim).filter(|l| !l.is_empty()).take(MAX_LINKS).map(String::from).collect();
        if let Some(f) = ON_OPEN.get() {
            f(links);
        }
        return LRESULT(1);
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}
