//! The running host: the runtime process, the window it opens and that window's place in a
//! Mix window.
//!
//! The runtime is started with `-app` and `-no-remote` on a profile of its own, and its whole
//! process tree goes into a job object whose last handle is closed with this process, so
//! nothing is left behind when Mix exits, however it exits. The window the host opens is
//! found by a title that carries a token generated for this run, turned into a child window
//! and reparented into the Mix window, where it follows the page area on every relayout.

use std::ffi::c_void;
use std::os::windows::io::AsRawHandle;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use tauri::{AppHandle, Manager};
use windows::core::BOOL;
use windows::Win32::Foundation::{CloseHandle, FALSE, HANDLE, HWND, LPARAM, TRUE};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, IsProcessInJob,
    JobObjectBasicAccountingInformation, JobObjectExtendedLimitInformation,
    QueryInformationJobObject, SetInformationJobObject, TerminateJobObject,
    JOBOBJECT_BASIC_ACCOUNTING_INFORMATION, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};
use windows::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowLongPtrW, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId,
    IsWindowVisible, SetParent, SetWindowLongPtrW, SetWindowPos, ShowWindow, GWL_EXSTYLE,
    GWL_STYLE, HWND_TOP, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SW_HIDE, SW_SHOW,
    WS_BORDER, WS_CAPTION, WS_CHILD, WS_CLIPCHILDREN, WS_CLIPSIBLINGS, WS_DLGFRAME,
    WS_EX_APPWINDOW, WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_POPUP, WS_SYSMENU, WS_THICKFRAME,
    WS_VISIBLE,
};

/// How long the runtime gets to open its window.
const START_TIMEOUT: Duration = Duration::from_secs(30);
const POLL: Duration = Duration::from_millis(100);

/// A host that is running.
struct Host {
    job: HANDLE,
    hwnd: HWND,
    pid: u32,
}

// A window handle may be used from any thread and the job handle belongs to this process;
// both are only ever touched under the lock.
unsafe impl Send for Host {}

static HOST: Mutex<Option<Host>> = Mutex::new(None);

/// Starts the host if it is not running, embeds its window into the page area of a Mix
/// window and shows it.
pub fn open(app: &AppHandle, label: &str, home: Option<&str>) -> Result<(), String> {
    if HOST.lock().is_some() {
        set_visible(true);
        return relayout(app, label);
    }
    let state = app
        .try_state::<crate::ipc::AppState>()
        .ok_or_else(|| "the application state is not there yet".to_string())?;
    let dirs = state.dirs.clone();
    let configured = state.settings.read().gecko_runtime.clone();
    let runtime = super::locate(&configured)?;
    let app_dir = super::prepare(&dirs, &runtime)?;
    let profile = super::profile_dir(&dirs);
    let parent = window_hwnd(app, label).ok_or_else(|| format!("window {label} has no handle"))?;

    let host = start(&runtime, &app_dir, &profile, home)?;
    unsafe { embed(host.hwnd, parent) };
    let (hwnd, pid) = (host.hwnd.0 as isize, host.pid);
    *HOST.lock() = Some(host);
    set_visible(true);
    let placed = relayout(app, label);
    crate::logging::info(&format!(
        "gecko: host embedded in {label} (pid {pid}, window {hwnd:#x})"
    ));
    placed
}

/// Stops the host. Its window goes with it.
pub fn close() {
    let host = HOST.lock().take();
    if let Some(host) = host {
        stop(host);
        crate::logging::info("gecko: host stopped");
    }
}

/// Shows or hides the embedded window. A hidden child of a hidden Mix window stays hidden
/// either way.
pub fn set_visible(visible: bool) {
    let guard = HOST.lock();
    let Some(host) = guard.as_ref() else {
        return;
    };
    unsafe {
        let _ = ShowWindow(host.hwnd, if visible { SW_SHOW } else { SW_HIDE });
        if visible {
            let _ = SetWindowPos(
                host.hwnd,
                Some(HWND_TOP),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }
}

/// Moves the embedded window to the page area: logical pixels times the scale of the window
/// it sits in, which is what a child window is placed with.
pub fn place(rect: (f64, f64, f64, f64), scale: f64) {
    let guard = HOST.lock();
    let Some(host) = guard.as_ref() else {
        return;
    };
    let (x, y, width, height) = physical_rect(rect, scale);
    unsafe { move_child(host.hwnd, (x, y, width, height)) };
}

fn relayout(app: &AppHandle, label: &str) -> Result<(), String> {
    crate::window::relayout(app, label).map_err(|err| err.to_string())
}

fn window_hwnd(app: &AppHandle, label: &str) -> Option<HWND> {
    let window = app.get_window(label)?;
    let handle = window.window_handle().ok()?;
    let RawWindowHandle::Win32(raw) = handle.as_raw() else {
        return None;
    };
    Some(HWND(raw.hwnd.get() as *mut c_void))
}

/// The title the host window is found by. The token makes it unique to this run, so no other
/// window can be taken for it.
fn window_title() -> String {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).expect("the operating system must provide randomness");
    let token = bytes
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>();
    format!("mix-gecko-{token}")
}

fn physical_rect(rect: (f64, f64, f64, f64), scale: f64) -> (i32, i32, i32, i32) {
    let px = |value: f64| (value * scale).round() as i32;
    (px(rect.0), px(rect.1), px(rect.2).max(1), px(rect.3).max(1))
}

/// The style a top-level window gets when it becomes a child of the Mix window: no caption,
/// border or frame, and the flags a child that paints its own content needs.
fn child_style(style: u32) -> u32 {
    let frame = WS_POPUP.0
        | WS_CAPTION.0
        | WS_THICKFRAME.0
        | WS_SYSMENU.0
        | WS_MINIMIZEBOX.0
        | WS_MAXIMIZEBOX.0
        | WS_DLGFRAME.0
        | WS_BORDER.0;
    (style & !frame) | WS_CHILD.0 | WS_CLIPCHILDREN.0 | WS_CLIPSIBLINGS.0 | WS_VISIBLE.0
}

/// Starts a runtime on the prepared app directory and waits for its window.
///
/// The process tree is in a job object by the time this returns; the caller owns the job
/// handle and has to close it to stop the host.
fn start(
    runtime: &super::Runtime,
    app_dir: &Path,
    profile: &Path,
    home: Option<&str>,
) -> Result<Host, String> {
    std::fs::create_dir_all(profile)
        .map_err(|err| format!("cannot create {}: {err}", profile.display()))?;
    let log = profile.join("host.log");
    let title = window_title();
    let job = create_job()?;
    let child = match spawn(runtime, app_dir, profile, &title, &log, home) {
        Ok(child) => child,
        Err(err) => {
            stop(Host {
                job,
                hwnd: HWND::default(),
                pid: 0,
            });
            return Err(err);
        }
    };
    let assigned = unsafe { AssignProcessToJobObject(job, HANDLE(child.as_raw_handle())) };
    drop(child);
    if let Err(err) = assigned {
        stop(Host {
            job,
            hwnd: HWND::default(),
            pid: 0,
        });
        return Err(format!("cannot put the runtime into the job object: {err}"));
    }
    match wait_for_window(job, &title, &log) {
        Ok((hwnd, pid)) => Ok(Host { job, hwnd, pid }),
        Err(err) => {
            stop(Host {
                job,
                hwnd: HWND::default(),
                pid: 0,
            });
            Err(err)
        }
    }
}

fn spawn(
    runtime: &super::Runtime,
    app_dir: &Path,
    profile: &Path,
    title: &str,
    log: &Path,
    home: Option<&str>,
) -> Result<Child, String> {
    let mut command = Command::new(&runtime.exe);
    command
        .arg("-app")
        .arg(app_dir.join("application.ini"))
        .arg("-no-remote")
        .arg("-profile")
        .arg(profile)
        .env("MIX_GECKO_WINDOW", title)
        .env("MIX_GECKO_LOG", log)
        .env("MIX_GECKO_EXTENSIONS", "[]")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Some(home) = home {
        command.env("MIX_GECKO_HOME", home);
    }
    command
        .spawn()
        .map_err(|err| format!("cannot start {}: {err}", runtime.exe.display()))
}

/// A job object that kills everything in it when its last handle is closed, which is what
/// keeps a host from outliving Mix when Mix is killed.
fn create_job() -> Result<HANDLE, String> {
    unsafe {
        let job = CreateJobObjectW(None, windows::core::PCWSTR::null())
            .map_err(|err| format!("cannot create the job object for the runtime: {err}"))?;
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let result = SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            std::ptr::from_ref(&info).cast(),
            std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        );
        if let Err(err) = result {
            let _ = CloseHandle(job);
            return Err(format!("cannot set the job object's limits: {err}"));
        }
        Ok(job)
    }
}

fn stop(host: Host) {
    unsafe {
        let _ = TerminateJobObject(host.job, 1);
        let _ = CloseHandle(host.job);
    }
}

fn wait_for_window(job: HANDLE, title: &str, log: &Path) -> Result<(HWND, u32), String> {
    let deadline = Instant::now() + START_TIMEOUT;
    loop {
        if let Some(found) = find_window(job, title) {
            return Ok(found);
        }
        if active_processes(job) == 0 {
            return Err(format!(
                "the runtime exited before it opened a window{}",
                log_tail(log)
            ));
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "the runtime opened no window in {} s{}",
                START_TIMEOUT.as_secs(),
                log_tail(log)
            ));
        }
        std::thread::sleep(POLL);
    }
}

struct Search<'a> {
    job: HANDLE,
    title: &'a str,
    found: Option<(HWND, u32)>,
}

/// The visible top-level window with this title whose process is in the host's job.
fn find_window(job: HANDLE, title: &str) -> Option<(HWND, u32)> {
    let mut search = Search {
        job,
        title,
        found: None,
    };
    unsafe {
        let _ = EnumWindows(
            Some(visit),
            LPARAM(std::ptr::from_mut(&mut search) as isize),
        );
    }
    search.found
}

unsafe extern "system" fn visit(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let search = &mut *(lparam.0 as *mut Search);
    if IsWindowVisible(hwnd).as_bool() && window_text(hwnd) == search.title {
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid != 0 && process_in_job(pid, search.job) {
            search.found = Some((hwnd, pid));
            return FALSE;
        }
    }
    TRUE
}

fn window_text(hwnd: HWND) -> String {
    unsafe {
        let length = GetWindowTextLengthW(hwnd);
        if length <= 0 {
            return String::new();
        }
        let mut buffer = vec![0u16; length as usize + 1];
        let written = GetWindowTextW(hwnd, &mut buffer);
        String::from_utf16_lossy(&buffer[..written.max(0) as usize])
    }
}

fn process_in_job(pid: u32, job: HANDLE) -> bool {
    unsafe {
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return false;
        };
        let mut inside = FALSE;
        let _ = IsProcessInJob(process, Some(job), &mut inside);
        let _ = CloseHandle(process);
        inside.as_bool()
    }
}

fn active_processes(job: HANDLE) -> u32 {
    let mut info = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
    let mut returned = 0u32;
    unsafe {
        let _ = QueryInformationJobObject(
            Some(job),
            JobObjectBasicAccountingInformation,
            std::ptr::from_mut(&mut info).cast(),
            std::mem::size_of::<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION>() as u32,
            Some(&mut returned),
        );
    }
    info.ActiveProcesses
}

/// Turns the host window into a child of the Mix window.
unsafe fn embed(hwnd: HWND, parent: HWND) {
    let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
    SetWindowLongPtrW(hwnd, GWL_STYLE, child_style(style) as isize);
    let ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
    SetWindowLongPtrW(hwnd, GWL_EXSTYLE, (ex_style & !WS_EX_APPWINDOW.0) as isize);
    let _ = SetParent(hwnd, Some(parent));
}

/// Moves a child window inside its parent, keeping the place it has in the stack of windows.
unsafe fn move_child(hwnd: HWND, rect: (i32, i32, i32, i32)) {
    let _ = SetWindowPos(
        hwnd,
        None,
        rect.0,
        rect.1,
        rect.2,
        rect.3,
        SWP_NOZORDER | SWP_NOACTIVATE,
    );
}

/// What the host wrote last, for an error that says why it did not come up.
fn log_tail(log: &Path) -> String {
    let Ok(text) = std::fs::read_to_string(log) else {
        return String::new();
    };
    let mut lines = text.lines().rev().take(6).collect::<Vec<_>>();
    if lines.is_empty() {
        return String::new();
    }
    lines.reverse();
    let mut tail = lines.join(" | ");
    if tail.chars().count() > 800 {
        tail = tail.chars().take(800).collect();
    }
    format!(": {tail}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gecko::{prepare, profile_dir, runtime_root, Runtime};
    use windows::Win32::Foundation::{POINT, RECT, WAIT_OBJECT_0};
    use windows::Win32::Graphics::Gdi::MapWindowPoints;
    use windows::Win32::System::Threading::{WaitForSingleObject, PROCESS_SYNCHRONIZE};
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, GetParent, GetWindowRect, HWND_DESKTOP, WINDOW_EX_STYLE,
        WS_OVERLAPPEDWINDOW,
    };

    #[test]
    fn a_window_title_is_unique_to_the_run() {
        let first = window_title();
        let second = window_title();
        assert_ne!(first, second);
        assert!(first.starts_with("mix-gecko-"));
        assert_eq!(first.len(), "mix-gecko-".len() + 32);
    }

    #[test]
    fn a_top_level_style_becomes_a_child_style() {
        // The style a Gecko window is created with (measured on ESR 153.9.0) and the one it
        // has to end up with: child, clipping, visible, and nothing of a frame.
        assert_eq!(child_style(0x16ca_0000), 0x5600_0000);
    }

    #[test]
    fn the_page_area_is_converted_to_whole_pixels() {
        assert_eq!(
            physical_rect((0.0, 70.0, 882.0, 603.0), 1.25),
            (0, 88, 1103, 754)
        );
        // A collapsed area still has a size: a window cannot be placed without one.
        assert_eq!(physical_rect((10.4, 0.0, 0.0, -5.0), 1.0), (10, 0, 1, 1));
    }

    #[test]
    fn a_failed_start_says_what_the_host_wrote() {
        let log = std::env::temp_dir().join("mix-gecko-log-tail.log");
        std::fs::write(&log, "one\ntwo\nthree\n").unwrap();
        assert_eq!(log_tail(&log), ": one | two | three");
        assert_eq!(log_tail(&log.with_extension("missing")), "");
    }

    /// The place of a child window inside its parent, and its size.
    unsafe fn child_rect(child: HWND, parent: HWND) -> (i32, i32, i32, i32) {
        let mut rect = RECT::default();
        let _ = GetWindowRect(child, &mut rect);
        let mut origin = POINT {
            x: rect.left,
            y: rect.top,
        };
        MapWindowPoints(
            Some(HWND_DESKTOP),
            Some(parent),
            std::slice::from_mut(&mut origin),
        );
        (
            origin.x,
            origin.y,
            rect.right - rect.left,
            rect.bottom - rect.top,
        )
    }

    unsafe fn process_has_exited(pid: u32) -> bool {
        let Ok(process) = OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
            false,
            pid,
        ) else {
            return true;
        };
        let waited = WaitForSingleObject(process, 10_000);
        let _ = CloseHandle(process);
        waited == WAIT_OBJECT_0
    }

    /// Runs against a real runtime when `MIX_GECKO_RUNTIME` names one, and does nothing
    /// otherwise: this is the whole path a user takes, start to embedded window.
    #[test]
    fn a_real_runtime_becomes_a_child_of_a_host_window() {
        let Ok(configured) = std::env::var("MIX_GECKO_RUNTIME") else {
            return;
        };
        let runtime = Runtime::probe(&runtime_root(Path::new(&configured))).unwrap();
        let root = std::env::temp_dir().join("mix-gecko-host-test");
        let _ = std::fs::remove_dir_all(&root);
        let dirs = crate::paths::AppDirs::for_test(root.join("data"));
        let app_dir = prepare(&dirs, &runtime).unwrap();
        let profile = profile_dir(&dirs);

        let host = start(&runtime, &app_dir, &profile, None).unwrap();
        let parent = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                windows::core::w!("STATIC"),
                windows::core::w!("mix gecko host test"),
                WS_OVERLAPPEDWINDOW,
                100,
                100,
                900,
                650,
                None,
                None,
                None,
                None,
            )
        }
        .unwrap();
        unsafe { embed(host.hwnd, parent) };
        for rect in [(0, 0, 400, 300), (37, 70, 882, 603), (0, 0, 1, 1)] {
            unsafe { move_child(host.hwnd, rect) };
            assert_eq!(unsafe { child_rect(host.hwnd, parent) }, rect);
        }
        unsafe {
            assert_eq!(GetParent(host.hwnd).ok(), Some(parent));
            let style = GetWindowLongPtrW(host.hwnd, GWL_STYLE) as u32;
            assert!(style & WS_CHILD.0 != 0 && style & WS_POPUP.0 == 0);
            assert!(process_in_job(host.pid, host.job));
        }
        let pid = host.pid;
        stop(host);
        assert!(unsafe { process_has_exited(pid) });
    }
}
