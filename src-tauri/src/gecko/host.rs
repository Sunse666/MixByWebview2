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
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use tauri::{AppHandle, Emitter, Manager};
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

use super::bridge::{self, Event, Sink};
use super::Status;

/// How long the runtime gets to open its window.
const START_TIMEOUT: Duration = Duration::from_secs(30);
/// How long a host that is asked to quit gets before the job object ends it.
const QUIT_GRACE: Duration = Duration::from_millis(1500);
const POLL: Duration = Duration::from_millis(100);
/// How often the host's job object is asked whether anything is still running in it.
const WATCH_POLL: Duration = Duration::from_millis(250);

/// A host that is running.
struct Host {
    started: Started,
    /// Where the status goes when the host is gone.
    app: AppHandle,
    /// Set once Mix has asked the host to quit.
    closing: Arc<AtomicBool>,
}

/// The runtime process and the window it opened.
struct Started {
    job: HANDLE,
    hwnd: HWND,
    pid: u32,
}

// A window handle may be used from any thread and the job handle belongs to this process;
// both are only ever touched under the lock.
unsafe impl Send for Started {}

static HOST: Mutex<Option<Host>> = Mutex::new(None);
/// Serializes a start: a restored window and the view's own button can both ask for the
/// runtime before it is up, and one profile can only be open once.
static OPENING: Mutex<()> = Mutex::new(());

/// Starts the host if it is not running with the tabs the window has, embeds its window
/// into the page area of a Mix window and shows it. A host that is already running is only
/// laid out again: the tabs that changed are opened and closed over the channel.
pub fn start(app: &AppHandle, label: &str, tabs: &[super::StartTab]) -> Result<(), String> {
    let _starting = OPENING.lock();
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
    // The extensions the view is to load are the ones remembered from the last time. A
    // directory that is gone is reported by the host, and the list says it failed.
    let extensions = serde_json::to_string(&crate::ipc::loadable_extensions(&dirs))
        .unwrap_or_else(|_| "[]".to_string());
    let initial = serde_json::to_string(tabs).unwrap_or_else(|_| "[]".to_string());

    let (started, closing) = boot(app, &runtime, &app_dir, &profile, &initial, &extensions)?;
    unsafe { embed(started.hwnd, parent) };
    let (hwnd, pid) = (started.hwnd.0 as isize, started.pid);
    let job = started.job;
    let alive = active_processes(job) > 0;
    *HOST.lock() = Some(Host {
        started,
        app: app.clone(),
        closing,
    });
    if !alive {
        close();
        return Err("the host exited while Mix was embedding its window".to_string());
    }
    watch(job);
    set_visible(true);
    let placed = relayout(app, label);
    crate::logging::info(&format!(
        "gecko: host embedded in {label} (pid {pid}, window {hwnd:#x})"
    ));
    placed
}

/// Whether the host is up: its process runs and its window is embedded.
pub fn is_running() -> bool {
    HOST.lock().is_some()
}

/// Stops the host. Its window goes with it.
pub fn close() {
    let host = HOST.lock().take();
    if let Some(host) = host {
        retire(host, true);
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
    let hwnd = host.started.hwnd;
    unsafe {
        let _ = ShowWindow(hwnd, if visible { SW_SHOW } else { SW_HIDE });
        if visible {
            let _ = SetWindowPos(
                hwnd,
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
    unsafe { move_child(host.started.hwnd, (x, y, width, height)) };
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
    format!("mix-gecko-{}", super::random_hex(16))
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

/// What a host is started with besides the runtime itself.
struct Setup<'a> {
    /// The prepared app directory `-app` is pointed at.
    app_dir: &'a Path,
    profile: &'a Path,
    /// The file the host writes its own log to.
    log: &'a Path,
    /// The tabs the host opens with: each one's host id, address and whether it is the one
    /// on screen, as a JSON list.
    tabs: &'a str,
    /// The directories of the unpacked extensions to load, as a JSON list.
    extensions: &'a str,
    /// The channel: where to reach Mix, and the token that opens it.
    url: &'a str,
    token: &'a str,
}

/// Opens the channel, starts a runtime on the prepared app directory and waits for its
/// window. A runtime that does not come up takes the channel down with it.
fn boot(
    app: &AppHandle,
    runtime: &super::Runtime,
    app_dir: &Path,
    profile: &Path,
    tabs: &str,
    extensions: &str,
) -> Result<(Started, Arc<AtomicBool>), String> {
    std::fs::create_dir_all(profile)
        .map_err(|err| format!("cannot create {}: {err}", profile.display()))?;
    let log = profile.join("host.log");
    let closing = Arc::new(AtomicBool::new(false));
    let (url, token) = bridge::start(sink(app, &closing))?;
    let setup = Setup {
        app_dir,
        profile,
        log: &log,
        tabs,
        extensions,
        url: &url,
        token: &token,
    };
    let started = launch(runtime, &setup);
    if started.is_err() {
        bridge::stop();
    }
    started.map(|started| (started, closing))
}

/// Starts a runtime and waits for its window.
///
/// The process tree is in a job object by the time this returns; the caller owns the job
/// handle and has to close it to stop the host.
fn launch(runtime: &super::Runtime, setup: &Setup) -> Result<Started, String> {
    let title = window_title();
    let job = create_job()?;
    let child = match spawn(runtime, setup, &title) {
        Ok(child) => child,
        Err(err) => {
            stop_job(job);
            return Err(err);
        }
    };
    let assigned = unsafe { AssignProcessToJobObject(job, HANDLE(child.as_raw_handle())) };
    if let Err(err) = assigned {
        // Not in the job, so the job cannot end it.
        let mut child = child;
        let _ = child.kill();
        let _ = child.wait();
        stop_job(job);
        return Err(format!("cannot put the runtime into the job object: {err}"));
    }
    match wait_for_window(job, &title, setup.log) {
        Ok((hwnd, pid)) => Ok(Started { job, hwnd, pid }),
        Err(err) => {
            stop_job(job);
            Err(err)
        }
    }
}

fn spawn(runtime: &super::Runtime, setup: &Setup, title: &str) -> Result<Child, String> {
    let mut command = Command::new(&runtime.exe);
    command
        .arg("-app")
        .arg(setup.app_dir.join("application.ini"))
        .arg("-no-remote")
        .arg("-profile")
        .arg(setup.profile)
        .env("MIX_GECKO_WINDOW", title)
        .env("MIX_GECKO_LOG", setup.log)
        .env("MIX_GECKO_URL", setup.url)
        .env("MIX_GECKO_TOKEN", setup.token)
        .env("MIX_GECKO_EXTENSIONS", setup.extensions)
        .env("MIX_GECKO_TABS", setup.tabs)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command
        .spawn()
        .map_err(|err| format!("cannot start {}: {err}", runtime.exe.display()))
}

/// Waits for the host to end. A host that quits on its own (the channel broke, or the
/// runtime was closed by hand) must not leave Mix with a window that is gone and a channel
/// nobody answers.
///
/// The process Mix starts is not the one to wait on: the runtime hands over to a process of
/// its own and the first one is gone before the window is even up. The job object holds every
/// process of the host, so an empty job is what "the host is gone" really means. The handle
/// is only read while the lock that owns it is held, so a retired host's thread never looks
/// at a closed handle.
fn watch(job: HANDLE) {
    // Carried as the number it is, because a pointer to the void is not something a thread
    // may be given; turned back into a handle only inside the lock that owns it.
    let job = job.0 as isize;
    let spawned = std::thread::Builder::new()
        .name("gecko-watch".to_string())
        .spawn(move || loop {
            std::thread::sleep(WATCH_POLL);
            let job = HANDLE(job as *mut c_void);
            let guard = HOST.lock();
            let Some(host) = guard.as_ref() else {
                break;
            };
            if host.started.job != job {
                break;
            }
            if active_processes(job) == 0 {
                drop(guard);
                exited();
                break;
            }
        });
    if spawned.is_err() {
        crate::logging::warn("gecko: cannot watch the runtime process");
    }
}

fn exited() {
    let host = HOST.lock().take();
    if let Some(host) = host {
        let app = host.app.clone();
        let pid = host.started.pid;
        retire(host, false);
        crate::logging::warn(&format!("gecko: the host (pid {pid}) exited by itself"));
        // The tabs showed that window; with the host gone there is nothing behind them.
        crate::ipc::close_gecko_tabs(&app);
    }
}

/// Ends a host: its process tree, its channel, and the status the frontend sees.
///
/// A runtime that is killed never writes what the session changed (an extension's storage
/// among it), so a host that is still there is asked to quit and given a moment before the
/// job ends it. One that is gone already gets no moment: what is left of it cannot quit.
fn retire(host: Host, graceful: bool) {
    let job = host.started.job;
    if graceful {
        host.closing.store(true, Ordering::Relaxed);
        let _ = bridge::send(bridge::Command::Quit);
        let deadline = Instant::now() + QUIT_GRACE;
        while active_processes(job) > 0 && Instant::now() < deadline {
            std::thread::sleep(POLL);
        }
    }
    stop_job(job);
    bridge::stop();
    // A host that goes away while its page was fullscreen would leave the strip hidden
    // behind a view that is no longer there.
    let label = crate::window::PRIMARY;
    let was_fullscreen = host
        .app
        .try_state::<crate::ipc::AppState>()
        .is_some_and(|state| {
            state
                .windows
                .fullscreen_tab
                .read()
                .get(label)
                .is_some_and(|tab| crate::gecko::is_tab(tab))
        });
    if was_fullscreen {
        crate::ipc::gecko_clear_fullscreen(&host.app);
    }
    let _ = host.app.emit("gecko-state", Status::default());
}

/// Where the host's events go: into Mix's log, and the status to the frontend.
fn sink(app: &AppHandle, closing: &Arc<AtomicBool>) -> Sink {
    let app = app.clone();
    let closing = Arc::clone(closing);
    Arc::new(move |event: &Event, status: &Status| {
        match event {
            Event::Log { level, text } if level == "error" || level == "warn" => {
                // A runtime on its way out complains about its own shutdown - an add-on
                // database read after the add-ons are gone, telemetry that is already
                // closed - and none of it can be acted on. The host's log file keeps every
                // line; Mix's log keeps the ones that happened while it was still running.
                if !closing.load(Ordering::Relaxed) {
                    crate::logging::warn(&format!("gecko host: {text}"));
                }
            }
            Event::ExtensionError { path, error } => {
                crate::logging::warn(&format!("gecko host: cannot load {path}: {error}"));
            }
            Event::Shortcut { combo } => {
                // The host window is the app's own runtime, not a remote page: what it
                // reports is a key combination a person pressed, resolved the same way as a
                // key forwarded by the injected script.
                let app = app.clone();
                let combo = combo.clone();
                tauri::async_runtime::spawn(async move {
                    crate::ipc::gecko_shortcut(&app, &combo).await;
                });
            }
            Event::FindResult { found, .. } => {
                if let Some(state) = app.try_state::<crate::ipc::AppState>() {
                    state.ui.write().find_hit = *found;
                }
            }
            Event::TabOpened { tab, url } => {
                crate::ipc::host_tab_opened(&app, tab, url);
            }
            Event::TabClosed { tab } => {
                crate::ipc::host_tab_closed(&app, tab);
            }
            Event::TabSelected { tab } => {
                crate::ipc::host_tab_selected(&app, tab);
            }
            Event::TabsOrdered { tabs } => {
                crate::ipc::host_tabs_ordered(&app, tabs);
            }
            Event::Popup { url, .. } => {
                // A page's popup is opened as a tab of the host itself, which reports it
                // as `TabOpened`; the event is kept so an older host's message is no
                // longer a command Mix sends.
                crate::logging::info(&format!("gecko: popup for {url}"));
            }
            Event::Audio {
                tab,
                playing,
                muted,
                ..
            } => {
                // The state goes into the same cache the webview poller fills, so the
                // strip's speaker and mute button follow the tab it belongs to.
                let Some(id) = crate::gecko::mix_tab(crate::window::PRIMARY, tab) else {
                    return;
                };
                let audio = crate::audio::Audio {
                    playing: *playing,
                    muted: *muted,
                };
                if crate::audio::remember(&id, audio) {
                    let _ = app.emit_to(
                        crate::window::PRIMARY,
                        "tab:audio",
                        serde_json::json!({ "id": id, "playing": audio.playing, "muted": audio.muted }),
                    );
                }
            }
            Event::Icon { tab, url } => {
                let Some(id) = crate::gecko::mix_tab(crate::window::PRIMARY, tab) else {
                    return;
                };
                if let Some(state) = app.try_state::<crate::ipc::AppState>() {
                    crate::ipc::record_icon(&app, &state, &id, url);
                }
            }
            Event::Screenshot { path, .. } => {
                let result =
                    std::fs::read(path).map_err(|err| format!("cannot read {}: {err}", path));
                let _ = std::fs::remove_file(path);
                crate::ipc::finish_shot(result);
            }
            Event::ScreenshotFailed { error, .. } => {
                crate::ipc::finish_shot(Err(error.clone()));
            }
            Event::Download { tab, id, url, name } => {
                // Where the file goes is Mix's decision, made in the downloads folder and
                // announced on the downloads list; the host gets the answer as a command.
                let app = app.clone();
                let source = crate::gecko::mix_tab(crate::window::PRIMARY, tab)
                    .unwrap_or_else(|| crate::gecko::tab_id(crate::window::PRIMARY));
                let (id, url, name) = (*id, url.clone(), name.clone());
                tauri::async_runtime::spawn(async move {
                    crate::ipc::gecko_download(&app, &source, id, &url, &name);
                });
            }
            Event::DownloadDone { id } => {
                crate::ipc::gecko_download_done(&app, *id);
            }
            Event::DownloadFailed { id, error } => {
                crate::ipc::gecko_download_failed(*id, error);
            }
            Event::PermissionRequest {
                tab,
                id,
                origin,
                kind,
            } => {
                // The overlay and the remembered answers belong to Mix; the answer goes
                // back to the host as a command once it is known.
                let app = app.clone();
                let caller = crate::gecko::mix_tab(crate::window::PRIMARY, tab)
                    .unwrap_or_else(|| crate::gecko::tab_id(crate::window::PRIMARY));
                let (id, origin, kind) = (*id, origin.clone(), kind.clone());
                tauri::async_runtime::spawn(async move {
                    crate::ipc::gecko_permission_request(&app, &caller, id, &origin, &kind);
                });
            }
            Event::Fullscreen { tab, on } => {
                let Some(id) = crate::gecko::mix_tab(crate::window::PRIMARY, tab) else {
                    return;
                };
                crate::ipc::gecko_page_fullscreen(&app, &id, *on);
            }
            Event::Ready { .. } => {
                // The host window has no injected script to tell it which combinations a
                // reader bound, so the same table is pushed over the bridge once it answers.
                let combos = app
                    .try_state::<crate::ipc::AppState>()
                    .map(|state| {
                        let shortcuts = state.settings.read().shortcuts.clone();
                        crate::tabs::bound_combos(&shortcuts)
                    })
                    .unwrap_or_default();
                if let Err(err) = crate::gecko::bind_shortcuts(combos) {
                    crate::logging::warn(&format!("gecko: cannot bind shortcuts: {err}"));
                }
            }
            _ => {}
        }
        // What the page and the extensions are doing is what the frontend draws from; a
        // line of the host's own log is not.
        let visible = matches!(
            event,
            Event::Ready { .. }
                | Event::State { .. }
                | Event::Extensions { .. }
                | Event::ExtensionError { .. }
        );
        if visible {
            let _ = app.emit("gecko-state", status.clone());
        }
        if let Event::State {
            tab,
            url,
            title,
            loading,
            can_go_back,
            can_go_forward,
        } = event
        {
            // The strip shows the address and title of the page that is really on screen,
            // on the tab of the strip that shows it.
            crate::ipc::apply_state(
                &app,
                tab,
                url,
                title,
                *loading,
                *can_go_back,
                *can_go_forward,
            );
        }
    })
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

fn stop_job(job: HANDLE) {
    unsafe {
        let _ = TerminateJobObject(job, 1);
        let _ = CloseHandle(job);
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

    /// Polls a condition for as long as a page load may take.
    fn wait_until(ready: impl Fn() -> bool) -> bool {
        let deadline = Instant::now() + Duration::from_secs(30);
        while Instant::now() < deadline {
            if ready() {
                return true;
            }
            std::thread::sleep(POLL);
        }
        false
    }

    /// Runs against a real runtime when `MIX_GECKO_RUNTIME` names one, and does nothing
    /// otherwise: this is the whole path a user takes, from the channel to the embedded
    /// window and to the page Mix asks for.
    #[test]
    fn a_real_runtime_answers_on_the_channel_and_becomes_a_child_window() {
        let Ok(configured) = std::env::var("MIX_GECKO_RUNTIME") else {
            return;
        };
        let runtime = Runtime::probe(&runtime_root(Path::new(&configured))).unwrap();
        let root = std::env::temp_dir().join("mix-gecko-host-test");
        let _ = std::fs::remove_dir_all(&root);
        let dirs = crate::paths::AppDirs::for_test(root.join("data"));
        let app_dir = prepare(&dirs, &runtime).unwrap();
        let profile = profile_dir(&dirs);
        std::fs::create_dir_all(&profile).unwrap();

        let seen = Arc::new(Mutex::new(Vec::<(String, String)>::new()));
        let sink: Sink = {
            let seen = Arc::clone(&seen);
            Arc::new(move |event, _| {
                if let Event::State { url, title, .. } = event {
                    seen.lock().push((url.clone(), title.clone()));
                }
            })
        };
        let channel = bridge::Channel::bind(sink, Duration::from_secs(20)).unwrap();
        let first = "data:text/html,<body style='background:magenta'><h1>first</h1>";
        let second = "data:text/html,<body style='background:lime'><h1>second</h1>";
        let log = profile.join("host.log");
        let tabs = serde_json::to_string(&[super::super::StartTab {
            tab: "1".to_string(),
            url: first.to_string(),
            active: true,
        }])
        .unwrap();
        let setup = Setup {
            app_dir: &app_dir,
            profile: &profile,
            log: &log,
            tabs: &tabs,
            extensions: "[]",
            url: &channel.url(),
            token: channel.token(),
        };
        let started = launch(&runtime, &setup).unwrap();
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
        unsafe { embed(started.hwnd, parent) };
        for rect in [(0, 0, 400, 300), (37, 70, 882, 603), (0, 0, 1, 1)] {
            unsafe { move_child(started.hwnd, rect) };
            assert_eq!(unsafe { child_rect(started.hwnd, parent) }, rect);
        }
        unsafe {
            assert_eq!(GetParent(started.hwnd).ok(), Some(parent));
            let style = GetWindowLongPtrW(started.hwnd, GWL_STYLE) as u32;
            assert!(style & WS_CHILD.0 != 0 && style & WS_POPUP.0 == 0);
            assert!(process_in_job(started.pid, started.job));
        }

        // The host reports the page it was started on, then loads the one Mix asks for.
        assert!(
            wait_until(|| seen.lock().iter().any(|(url, _)| url == first)),
            "the host never reported its first page: {:?}",
            seen.lock()
        );
        assert!(channel.status().ready, "the host never said it was ready");
        channel.send(bridge::Command::Navigate {
            url: second.to_string(),
        });
        assert!(
            wait_until(|| seen.lock().iter().any(|(url, _)| url == second)),
            "the host did not load what it was asked for: {:?}",
            seen.lock()
        );
        assert_eq!(channel.status().url, second);

        // A title the page sets after it has loaded reaches Mix as well: the host listens for
        // what a page in another process sends, which is not what an in-process document fires.
        let late =
            "data:text/html,<title>early</title><script>setTimeout(function(){document.title='late'},400)</script>";
        channel.send(bridge::Command::Navigate {
            url: late.to_string(),
        });
        assert!(
            wait_until(|| seen
                .lock()
                .iter()
                .any(|(url, title)| url == late && title == "late")),
            "the host did not report the title the page set after it had loaded: {:?}",
            seen.lock()
        );

        let pid = started.pid;
        stop_job(started.job);
        channel.stop();
        assert!(unsafe { process_has_exited(pid) });
    }
}
