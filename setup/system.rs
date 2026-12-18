//! What Feather Setup does to the PC: copy Feather, add shortcuts, register it with Windows as a
//! browser, and undo all of that again. Everything is per user (no admin rights): files go to
//! %LOCALAPPDATA%\Programs\Feather and settings to HKEY_CURRENT_USER.

use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::time::Duration;

use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, WAIT_OBJECT_0, WPARAM};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::Com::*;
use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS};
use windows::Win32::System::Registry::*;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::Threading::{OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, QueryFullProcessImageNameW, WaitForSingleObject};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, GUID, HSTRING, Interface, PCWSTR, PWSTR};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

const UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Feather";
const APP_PATH_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\App Paths\feather.exe";
const CLIENT_KEY: &str = r"Software\Clients\StartMenuInternet\Feather";
const CAPABILITIES: &str = r"Software\Clients\StartMenuInternet\Feather\Capabilities";
const REGISTERED_APPS: &str = r"Software\RegisteredApplications";
const PROG_ID: &str = "FeatherHTML";
/// Files Feather offers to open (Windows lists it under "Open with"; it never takes them over).
const FILE_TYPES: [&str; 8] = [".htm", ".html", ".shtml", ".xht", ".xhtml", ".pdf", ".svg", ".webp"];

// ---------- where things go ----------

pub struct Paths {
    pub dir: PathBuf,
    pub exe: PathBuf,
    pub uninstaller: PathBuf,
    pub start_menu: PathBuf,
    pub desktop: PathBuf,
    /// Feather's own data (bookmarks, history, settings, the engine's cookies and cache).
    pub data: PathBuf,
}

fn known_folder(id: &GUID) -> Option<PathBuf> {
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let path = p.to_string().ok().map(PathBuf::from);
        CoTaskMemFree(Some(p.0 as *const c_void));
        path
    }
}

pub fn paths() -> Result<Paths, String> {
    let local = known_folder(&FOLDERID_LocalAppData).ok_or("Windows didn't say where your AppData folder is.")?;
    let programs = known_folder(&FOLDERID_Programs).ok_or("Windows didn't say where your Start menu is.")?;
    let desktop = known_folder(&FOLDERID_Desktop).ok_or("Windows didn't say where your desktop is.")?;
    let dir = local.join("Programs").join("Feather");
    Ok(Paths {
        exe: dir.join("feather.exe"),
        uninstaller: dir.join("uninstall.exe"),
        dir,
        start_menu: programs.join("Feather.lnk"),
        desktop: desktop.join("Feather.lnk"),
        data: local.join("Feather"),
    })
}

// ---------- the packed installer: setup + feather.exe + footer ----------

const PACK_MAGIC: &[u8; 8] = b"FTHRPAK1";
const FOOTER: usize = 24; // payload length, checksum, magic

pub struct Payload {
    /// Feather Setup without Feather inside: installed as the uninstaller.
    pub stub: Vec<u8>,
    pub app: Vec<u8>,
}

fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, &b| (h ^ b as u64).wrapping_mul(0x0100_0000_01b3))
}

fn split_pack(bytes: &[u8]) -> Option<(&[u8], &[u8], u64)> {
    let n = bytes.len();
    if n < FOOTER || &bytes[n - 8..] != PACK_MAGIC {
        return None;
    }
    let len = u64::from_le_bytes(bytes[n - 24..n - 16].try_into().ok()?) as usize;
    let sum = u64::from_le_bytes(bytes[n - 16..n - 8].try_into().ok()?);
    let start = (n - FOOTER).checked_sub(len)?;
    Some((&bytes[..start], &bytes[start..n - FOOTER], sum))
}

impl Payload {
    /// Reads Feather out of this setup file, checking it arrived whole.
    pub fn read_self() -> Result<Payload, String> {
        let damaged = "This copy of Feather Setup is incomplete or damaged. Download it again.";
        let me = std::env::current_exe().map_err(|_| damaged)?;
        let bytes = std::fs::read(me).map_err(|_| damaged)?;
        let (stub, app, sum) = split_pack(&bytes).ok_or(damaged)?;
        if !app.starts_with(b"MZ") || fnv1a(app) != sum {
            return Err(damaged.into());
        }
        Ok(Payload { stub: stub.to_vec(), app: app.to_vec() })
    }

    /// Builds FeatherSetup.exe from this setup program and feather.exe (see make-installer.ps1).
    pub fn pack(setup: &Path, app: &Path, out: &Path) -> Result<(), String> {
        let stub = std::fs::read(setup).map_err(|e| format!("{}: {e}", setup.display()))?;
        let app = std::fs::read(app).map_err(|e| format!("{}: {e}", app.display()))?;
        if split_pack(&stub).is_some() || !app.starts_with(b"MZ") {
            return Err("expected the plain setup program and feather.exe".into());
        }
        let mut packed = stub;
        packed.extend_from_slice(&app);
        packed.extend_from_slice(&(app.len() as u64).to_le_bytes());
        packed.extend_from_slice(&fnv1a(&app).to_le_bytes());
        packed.extend_from_slice(PACK_MAGIC);
        write_replacing(out, &packed)
    }
}

// ---------- what's there now ----------

/// The installed version, if Feather is installed.
pub fn installed_version(p: &Paths) -> Option<String> {
    let v = read_string(UNINSTALL_KEY, "DisplayVersion");
    if p.exe.is_file() { Some(v.unwrap_or_default()) } else { None }
}

/// Processes running Feather from this exact file.
fn processes_of(exe: &Path) -> Vec<u32> {
    let want = exe.to_string_lossy().to_lowercase();
    let mut found = Vec::new();
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return found };
        let mut e = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut ok = Process32FirstW(snap, &mut e).is_ok();
        while ok {
            let name = String::from_utf16_lossy(&e.szExeFile[..e.szExeFile.iter().position(|&c| c == 0).unwrap_or(260)]);
            if name.eq_ignore_ascii_case("feather.exe") && image_path(e.th32ProcessID).is_some_and(|p| p.to_lowercase() == want) {
                found.push(e.th32ProcessID);
            }
            ok = Process32NextW(snap, &mut e).is_ok();
        }
        let _ = CloseHandle(snap);
    }
    found
}

fn image_path(pid: u32) -> Option<String> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let r = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len);
        let _ = CloseHandle(h);
        r.ok().map(|_| String::from_utf16_lossy(&buf[..len as usize]))
    }
}

pub fn feather_running(p: &Paths) -> bool {
    !processes_of(&p.exe).is_empty()
}

/// Feather's mailbox window and its "quit" message (they must match src/instance.rs).
const FEATHER_MAILBOX: PCWSTR = windows::core::w!("Feather.Instance");
const FEATHER_QUIT: usize = 0x4654_5154;

/// Asks Feather 0.1.3 or later to quit: it closes every window and saves all their tabs.
/// Returns false for an older Feather, which doesn't know this message.
unsafe fn ask_feather_to_quit(pids: &[u32]) -> bool {
    unsafe {
        let Ok(mailbox) = FindWindowExW(Some(HWND_MESSAGE), None, FEATHER_MAILBOX, PCWSTR::null()) else { return false };
        let mut owner = 0;
        GetWindowThreadProcessId(mailbox, Some(&mut owner));
        if !pids.contains(&owner) {
            return false;
        }
        let data = COPYDATASTRUCT { dwData: FEATHER_QUIT, cbData: 0, lpData: std::ptr::null_mut() };
        let mut result = 0usize;
        let sent = SendMessageTimeoutW(
            mailbox,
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

/// Asks the installed Feather to close the way its own close button does (so it saves your tabs),
/// and waits for it.
fn close_feather(p: &Paths) -> Result<(), String> {
    let pids = processes_of(&p.exe);
    if pids.is_empty() {
        return Ok(());
    }
    // An older Feather: close its browser windows. Never the hidden helper window its window
    // library keeps (it is "visible" but transparent): closing that one leaves Feather unable to
    // finish quitting, and Setup would then wait for it in vain.
    unsafe extern "system" fn post_close(hwnd: HWND, pid: LPARAM) -> BOOL {
        let mut owner = 0;
        unsafe {
            GetWindowThreadProcessId(hwnd, Some(&mut owner));
            let mut class = [0u16; 64];
            let len = GetClassNameW(hwnd, &mut class) as usize;
            let helper = String::from_utf16_lossy(&class[..len]) == "Tao Thread Event Target"
                || (GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TRANSPARENT.0) != 0;
            if owner as isize == pid.0 && IsWindowVisible(hwnd).as_bool() && GetWindow(hwnd, GW_OWNER).is_err() && !helper {
                let _ = PostMessageW(Some(hwnd), WM_CLOSE, Default::default(), Default::default());
            }
        }
        BOOL(1)
    }
    let asked = unsafe { ask_feather_to_quit(&pids) };
    for &pid in &pids {
        unsafe {
            if !asked {
                let _ = EnumWindows(Some(post_close), LPARAM(pid as isize));
            }
            if let Ok(h) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
                let closed = WaitForSingleObject(h, 15_000) == WAIT_OBJECT_0;
                let _ = CloseHandle(h);
                if !closed {
                    return Err("Feather didn't close. Close it yourself, then try again.".into());
                }
            }
        }
    }
    // Its web engine lets go of the files a moment after Feather itself.
    std::thread::sleep(Duration::from_millis(500));
    Ok(())
}

// ---------- install ----------

pub fn install(p: &Paths, payload: &Payload, desktop: bool, step: &dyn Fn(&str)) -> Result<(), String> {
    if feather_running(p) {
        step("Closing Feather");
        close_feather(p)?;
    }
    step("Copying Feather");
    std::fs::create_dir_all(&p.dir).map_err(|e| format!("Couldn't create the folder\n{}\n\n{}", p.dir.display(), reason(&e)))?;
    write_replacing(&p.exe, &payload.app)?;
    write_replacing(&p.uninstaller, &payload.stub)?;

    step("Adding shortcuts");
    let _com = Com::init();
    make_shortcut(&p.start_menu, &p.exe)?;
    if desktop {
        make_shortcut(&p.desktop, &p.exe)?;
    } else {
        remove_our_shortcut(&p.desktop, &p.exe);
    }

    step("Registering Feather with Windows");
    register(p, (payload.app.len() + payload.stub.len()) as u32 / 1024)?;
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
    Ok(())
}

/// Windows' own words for an error, without the "(os error 5)" code.
fn reason(e: &std::io::Error) -> String {
    let s = e.to_string();
    let s = s.split(" (os error").next().unwrap_or(&s).trim().trim_end_matches('.');
    format!("{s}.")
}

/// Writes next to the target, then swaps it in, so a failure never leaves half a program behind.
fn write_replacing(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let dir = path.parent().map(|d| d.display().to_string()).unwrap_or_default();
    let tmp = path.with_extension("new");
    std::fs::write(&tmp, bytes).map_err(|e| format!("Couldn't save {name} in\n{dir}\n\n{}", reason(&e)))?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        if e.kind() == std::io::ErrorKind::PermissionDenied {
            format!("{name} is in use, so it can't be replaced. Close Feather, then try again.")
        } else {
            format!("Couldn't save {name} in\n{dir}\n\n{}", reason(&e))
        }
    })
}

/// COM for the shortcut objects, for as long as this value lives on this thread.
struct Com(bool);
impl Com {
    fn init() -> Com {
        Com(unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok() })
    }
}
impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() };
        }
    }
}

fn make_shortcut(lnk: &Path, target: &Path) -> Result<(), String> {
    let fail = |e: windows::core::Error| format!("Couldn't create the shortcut\n{}\n\n{}", lnk.display(), e.message());
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).map_err(fail)?;
        link.SetPath(&HSTRING::from(target.as_os_str())).map_err(fail)?;
        if let Some(dir) = target.parent() {
            link.SetWorkingDirectory(&HSTRING::from(dir.as_os_str())).map_err(fail)?;
        }
        link.SetDescription(&HSTRING::from("A light, private web browser")).map_err(fail)?;
        link.SetIconLocation(&HSTRING::from(target.as_os_str()), 0).map_err(fail)?;
        link.cast::<IPersistFile>().and_then(|f| f.Save(&HSTRING::from(lnk.as_os_str()), true)).map_err(fail)
    }
}

/// Removes a shortcut only if it points at this Feather (never someone else's "Feather.lnk").
fn remove_our_shortcut(lnk: &Path, target: &Path) {
    if !lnk.is_file() {
        return;
    }
    let points_here = unsafe {
        (|| -> Option<bool> {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
            link.cast::<IPersistFile>().ok()?.Load(&HSTRING::from(lnk.as_os_str()), STGM_READ).ok()?;
            let mut buf = [0u16; 1024];
            link.GetPath(&mut buf, std::ptr::null_mut(), SLGP_RAWPATH.0 as u32).ok()?;
            let path = String::from_utf16_lossy(&buf[..buf.iter().position(|&c| c == 0).unwrap_or(0)]);
            Some(path.eq_ignore_ascii_case(&target.to_string_lossy()))
        })()
        .unwrap_or(false)
    };
    if points_here {
        let _ = std::fs::remove_file(lnk);
    }
}

// ---------- registry (HKEY_CURRENT_USER only) ----------

enum Val<'a> {
    Str(&'a str),
    Num(u32),
    /// An empty marker value (how "Open with" lists are kept).
    Empty,
}

fn set(key: &str, name: &str, val: Val) -> Result<(), String> {
    let fail = || format!("Couldn't write the Windows setting HKEY_CURRENT_USER\\{key}");
    unsafe {
        let mut h = HKEY::default();
        if RegCreateKeyExW(HKEY_CURRENT_USER, &HSTRING::from(key), None, PCWSTR::null(), REG_OPTION_NON_VOLATILE, KEY_WRITE, None, &mut h, None).is_err() {
            return Err(fail());
        }
        let name_w = HSTRING::from(name);
        let name_p = if name.is_empty() { PCWSTR::null() } else { PCWSTR(name_w.as_ptr()) };
        let r = match val {
            Val::Str(s) => {
                let wide: Vec<u16> = s.encode_utf16().chain(Some(0)).collect();
                let bytes = std::slice::from_raw_parts(wide.as_ptr() as *const u8, wide.len() * 2);
                RegSetValueExW(h, name_p, None, REG_SZ, Some(bytes))
            }
            Val::Num(n) => RegSetValueExW(h, name_p, None, REG_DWORD, Some(&n.to_le_bytes())),
            Val::Empty => RegSetValueExW(h, name_p, None, REG_NONE, None),
        };
        let _ = RegCloseKey(h);
        if r.is_err() { Err(fail()) } else { Ok(()) }
    }
}

fn read_string(key: &str, name: &str) -> Option<String> {
    unsafe {
        let mut buf = [0u16; 512];
        let mut size = (buf.len() * 2) as u32;
        let r = RegGetValueW(HKEY_CURRENT_USER, &HSTRING::from(key), &HSTRING::from(name), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr() as *mut c_void), Some(&mut size));
        if r.is_err() {
            return None;
        }
        let len = (size as usize / 2).saturating_sub(1);
        Some(String::from_utf16_lossy(&buf[..len]))
    }
}

fn delete_key(key: &str) {
    unsafe {
        let _ = RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(key));
        let _ = RegDeleteKeyW(HKEY_CURRENT_USER, &HSTRING::from(key));
    }
}

fn delete_value(key: &str, name: &str) {
    unsafe {
        let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(key), &HSTRING::from(name));
    }
}

fn register(p: &Paths, size_kb: u32) -> Result<(), String> {
    let exe = p.exe.to_string_lossy();
    let icon = format!("{exe},0");
    // Windows starts Feather like this for a clicked link or file. The link goes after
    // --single-argument, so it can never be read as a switch (see src/instance.rs).
    let open = format!("\"{exe}\" --single-argument %1");
    let t = unsafe { GetLocalTime() };
    let date = format!("{:04}{:02}{:02}", t.wYear, t.wMonth, t.wDay);
    let uninstall = format!("\"{}\" --uninstall", p.uninstaller.to_string_lossy());

    // Settings > Apps lists it, with Uninstall.
    let k = UNINSTALL_KEY;
    set(k, "DisplayName", Val::Str("Feather"))?;
    set(k, "DisplayVersion", Val::Str(VERSION))?;
    set(k, "DisplayIcon", Val::Str(&icon))?;
    set(k, "InstallLocation", Val::Str(&p.dir.to_string_lossy()))?;
    set(k, "InstallDate", Val::Str(&date))?;
    set(k, "UninstallString", Val::Str(&uninstall))?;
    set(k, "QuietUninstallString", Val::Str(&format!("{uninstall} --silent")))?;
    set(k, "EstimatedSize", Val::Num(size_kb))?;
    set(k, "NoModify", Val::Num(1))?;
    set(k, "NoRepair", Val::Num(1))?;

    // Win+R "feather" starts it.
    set(APP_PATH_KEY, "", Val::Str(&exe))?;
    set(APP_PATH_KEY, "Path", Val::Str(&p.dir.to_string_lossy()))?;

    // A browser Windows can offer in Settings > Default apps. Windows never lets an app make itself
    // the default: you choose it there.
    set(CLIENT_KEY, "", Val::Str("Feather"))?;
    set(&format!(r"{CLIENT_KEY}\DefaultIcon"), "", Val::Str(&icon))?;
    set(&format!(r"{CLIENT_KEY}\shell\open\command"), "", Val::Str(&format!("\"{exe}\"")))?;
    set(CAPABILITIES, "ApplicationName", Val::Str("Feather"))?;
    set(CAPABILITIES, "ApplicationDescription", Val::Str("A light, private web browser."))?;
    set(CAPABILITIES, "ApplicationIcon", Val::Str(&icon))?;
    set(&format!(r"{CAPABILITIES}\StartMenu"), "StartMenuInternet", Val::Str("Feather"))?;
    for scheme in ["http", "https"] {
        set(&format!(r"{CAPABILITIES}\URLAssociations"), scheme, Val::Str(PROG_ID))?;
    }
    for ext in FILE_TYPES {
        set(&format!(r"{CAPABILITIES}\FileAssociations"), ext, Val::Str(PROG_ID))?;
        set(&format!(r"Software\Classes\{ext}\OpenWithProgids"), PROG_ID, Val::Empty)?;
    }
    set(REGISTERED_APPS, "Feather", Val::Str(CAPABILITIES))?;

    // What a link or file handed to Feather runs. No "URL Protocol" value: Feather adds no new
    // link scheme of its own that web pages could call.
    let prog = format!(r"Software\Classes\{PROG_ID}");
    set(&prog, "", Val::Str("Feather HTML Document"))?;
    set(&format!(r"{prog}\DefaultIcon"), "", Val::Str(&icon))?;
    set(&format!(r"{prog}\shell\open\command"), "", Val::Str(&open))?;
    set(&format!(r"{prog}\Application"), "ApplicationName", Val::Str("Feather"))?;
    set(&format!(r"{prog}\Application"), "ApplicationIcon", Val::Str(&icon))?;
    set(&format!(r"{prog}\Application"), "ApplicationDescription", Val::Str("A light, private web browser."))?;
    Ok(())
}

fn unregister() {
    delete_key(UNINSTALL_KEY);
    delete_key(APP_PATH_KEY);
    delete_key(CLIENT_KEY);
    delete_key(&format!(r"Software\Classes\{PROG_ID}"));
    delete_value(REGISTERED_APPS, "Feather");
    for ext in FILE_TYPES {
        delete_value(&format!(r"Software\Classes\{ext}\OpenWithProgids"), PROG_ID);
    }
}

// ---------- uninstall ----------

/// Removes Feather. Your browsing data stays unless `delete_data`; then it goes to the Recycle Bin.
/// Returns true when this uninstaller has to delete itself once it has quit (see `delete_self_later`).
pub fn uninstall(p: &Paths, delete_data: bool, step: &dyn Fn(&str)) -> Result<bool, String> {
    if feather_running(p) {
        step("Closing Feather");
        close_feather(p)?;
    }
    step("Removing Feather");
    unregister();
    {
        let _com = Com::init();
        remove_our_shortcut(&p.start_menu, &p.exe);
        remove_our_shortcut(&p.desktop, &p.exe);
    }
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
    if let Err(e) = std::fs::remove_file(&p.exe) {
        if e.kind() != std::io::ErrorKind::NotFound {
            return Err(format!("Couldn't remove\n{}\n\n{}", p.exe.display(), reason(&e)));
        }
    }
    if delete_data && p.data.is_dir() {
        step("Moving your browsing data to the Recycle Bin");
        recycle(&p.data)?;
    }
    let running_from_dir = std::env::current_exe().is_ok_and(|me| me.to_string_lossy().eq_ignore_ascii_case(&p.uninstaller.to_string_lossy()));
    if !running_from_dir {
        let _ = std::fs::remove_file(&p.uninstaller);
        let _ = std::fs::remove_dir(&p.dir);
    }
    Ok(running_from_dir)
}

/// Moves a folder to the Recycle Bin, so it can still be restored. Retries for a few seconds while
/// the web engine finishes letting go of its files.
fn recycle(dir: &Path) -> Result<(), String> {
    let from: Vec<u16> = dir.as_os_str().to_string_lossy().encode_utf16().chain([0, 0]).collect();
    for _ in 0..20 {
        let mut op = SHFILEOPSTRUCTW {
            wFunc: FO_DELETE,
            pFrom: PCWSTR(from.as_ptr()),
            fFlags: (FOF_ALLOWUNDO.0 | FOF_NO_UI.0) as u16,
            ..Default::default()
        };
        let r = unsafe { SHFileOperationW(&mut op) };
        if r == 0 && !dir.exists() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(500));
    }
    Err(format!("Couldn't move {} to the Recycle Bin. Feather is removed; you can delete that folder yourself.", dir.display()))
}

/// The uninstaller can't delete its own file while it runs: a hidden helper waits a few seconds
/// after it quits, then deletes exactly that file and the folder, only if the folder is empty.
pub fn delete_self_later(p: &Paths) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    // The paths come in through the environment, so no character in them can change the command.
    let _ = std::process::Command::new("cmd.exe")
        .raw_arg("/d /c ping -n 4 127.0.0.1 >nul & del /f /q \"%FEATHER_UNINSTALLER%\" & rmdir \"%FEATHER_DIR%\"")
        .env("FEATHER_UNINSTALLER", &p.uninstaller)
        .env("FEATHER_DIR", &p.dir)
        .current_dir(std::env::temp_dir())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();
}

// ---------- after install ----------

pub fn launch(p: &Paths) -> Result<(), String> {
    std::process::Command::new(&p.exe)
        .current_dir(&p.dir)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("Couldn't start Feather: {e}"))
}

/// Opens Feather's page in Settings > Default apps, where you can choose it.
pub fn open_default_apps() {
    shell_open("ms-settings:defaultapps?registeredAppUser=Feather");
}

pub fn shell_open(target: &str) {
    unsafe {
        ShellExecuteW(None, &HSTRING::from("open"), &HSTRING::from(target), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pack_round_trip() {
        let stub = b"MZ setup program".to_vec();
        let app = b"MZ feather".to_vec();
        let mut packed = stub.clone();
        packed.extend_from_slice(&app);
        packed.extend_from_slice(&(app.len() as u64).to_le_bytes());
        packed.extend_from_slice(&fnv1a(&app).to_le_bytes());
        packed.extend_from_slice(PACK_MAGIC);
        let (s, a, sum) = split_pack(&packed).unwrap();
        assert_eq!((s, a, sum), (&stub[..], &app[..], fnv1a(&app)));
        // A damaged length can't reach outside the file.
        let mut bad = packed.clone();
        let n = bad.len();
        bad[n - 24..n - 16].copy_from_slice(&u64::MAX.to_le_bytes());
        assert!(split_pack(&bad).is_none());
        assert!(split_pack(b"MZ no payload").is_none());
    }
}
