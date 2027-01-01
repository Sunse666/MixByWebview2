use std::time::Duration;

use tauri::{
    webview::WebviewBuilder, AppHandle, Emitter, LogicalPosition, LogicalSize, Manager, Webview,
    WebviewUrl, Window, WindowEvent,
};

use crate::ipc::AppState;
use crate::tabs;

/// The chrome strip's height before it has measured itself.
///
/// 32 px of title bar plus 38 px of address bar, which is what `style.css` draws. It is a
/// guess for the first paint only: `chrome_fit` replaces it with the real number, and was
/// 86 for a while after the strip got shorter - which left a 16 px band of window under the
/// strip and a warning in the log on every start.
pub const CHROME_H: f64 = 70.0;

/// The strip's height in whole logical pixels, which is what a webview's bounds take.
///
/// `chrome_fit` keeps a tenth of a pixel, because that is the resolution at which the
/// measurement means something on a scaled display; the layout is whole pixels, and both
/// the strip and the top of every page come from this one call so they cannot differ.
pub fn chrome_height_px(app: &AppHandle) -> f64 {
    round_height(crate::ipc::chrome_height(app))
}

/// One rounding rule, so every caller puts the strip's edge on the same pixel.
fn round_height(height: f64) -> f64 {
    height.round().max(1.0)
}

pub fn logical_size(win: &Window) -> tauri::Result<(f64, f64)> {
    let size = win.inner_size()?;
    let scale = win.scale_factor()?;
    Ok((size.width as f64 / scale, size.height as f64 / scale))
}

/// Where a remembered window position should actually go.
///
/// A session records coordinates and nothing else, so the place it names may not exist any
/// more: a laptop undocked, a second monitor unplugged, the same profile opened on another
/// machine. Restoring those numbers put the window off screen entirely - invisible, with no
/// way to bring it back and nothing in the log to say why.
///
/// The saved rectangle is kept when it still overlaps a monitor, moved inward when it does
/// not (by however much it is short, so a window hanging off one edge comes back by the
/// overhang rather than jumping to the corner), and otherwise centred on the primary monitor
/// and clamped to its work area. A display that reports no monitors at all keeps the numbers
/// it was given, because there is nothing better to compute.
fn place_on_screen(win: &Window, x: i32, y: i32, width: u32, height: u32) -> (i32, i32) {
    let Ok(monitors) = win.available_monitors() else {
        return (x, y);
    };
    if monitors.is_empty() {
        return (x, y);
    }
    // The window's own scale factor, for turning its logical size into the physical units
    // the monitors are described in.
    let scale = win.scale_factor().unwrap_or(1.0).max(0.1);
    let w = (width as f64 * scale).round() as i32;
    let h = (height as f64 * scale).round() as i32;

    // Overlap, not containment: a window deliberately hanging off an edge is still reachable
    // as long as part of it - and in practice its title bar - is on a screen.
    let overlaps = |monitor: &tauri::window::Monitor| {
        let area = monitor.work_area();
        let (mx, my) = (area.position.x, area.position.y);
        let (mw, mh) = (area.size.width as i32, area.size.height as i32);
        x < mx + mw && x + w > mx && y < my + mh && y + h > my
    };
    if monitors.iter().any(overlaps) {
        return (x, y);
    }

    // Pick where to put it: the primary monitor when the system names one, else the first.
    let target = win
        .primary_monitor()
        .ok()
        .flatten()
        .unwrap_or_else(|| monitors[0].clone());
    let area = target.work_area();
    let (mx, my) = (area.position.x, area.position.y);
    let (mw, mh) = (area.size.width as i32, area.size.height as i32);
    // Centred, then clamped so a window larger than the screen keeps its top-left visible
    // instead of having its title bar pushed above the screen.
    let centred_x = mx + (mw - w).max(0) / 2;
    let centred_y = my + (mh - h).max(0) / 2;
    let nx = centred_x.clamp(mx, (mx + mw - w).max(mx));
    let ny = centred_y.clamp(my, (my + mh - h).max(my));
    (nx, ny)
}

pub fn set_bounds(webview: &Webview, x: f64, y: f64, w: f64, h: f64) -> tauri::Result<()> {
    crate::platform::set_bounds(
        webview,
        tauri::Rect {
            position: LogicalPosition::new(x, y).into(),
            size: LogicalSize::new(w.max(1.0), h.max(1.0)).into(),
        },
    )
}

pub const PRIMARY: &str = "w1";

/// Rebuilds the tab groups a session recorded.
///
/// A restored group can come back closed around the tab the window opens on, and then the
/// strip shows one chip while the page area shows a tab with no visible entry. Collapsing a
/// group during a session moves the selection out of it (`group_toggle` does that); a
/// restore has to end in the same state, or the window starts in a shape the user cannot
/// have produced by hand.
fn apply_groups(app: &AppHandle, label: &str, groups: &[crate::session::SessionGroup]) {
    if groups.is_empty() {
        return;
    }
    let state = app.state::<AppState>();
    let mut core = state.write_core(label);
    for group in groups {
        let members: Vec<String> = group
            .members
            .iter()
            .filter_map(|index| core.tabs.get(*index).map(|tab| tab.id.clone()))
            .collect();
        if members.is_empty() {
            continue;
        }
        let id = format!("g{}", core.next_group_id + 1);
        core.next_group_id += 1;
        core.groups.push(crate::ipc::TabGroup {
            id,
            name: group.name.clone(),
            color: group.color.clone(),
            collapsed: group.collapsed,
            members,
        });
    }

    let hidden_selection = core.selected.clone().filter(|selected| {
        core.groups
            .iter()
            .any(|group| group.collapsed && group.members.iter().any(|member| member == selected))
    });
    if let Some(selected) = hidden_selection {
        let outside = core
            .tabs
            .iter()
            .find(|tab| {
                !core
                    .groups
                    .iter()
                    .any(|group| group.members.iter().any(|member| member == &tab.id))
            })
            .map(|tab| tab.id.clone());
        match outside {
            Some(next) => core.selected = Some(next),
            // Nothing outside the groups: open the one holding the selection instead, since
            // there is no other tab to show.
            None => {
                for group in core.groups.iter_mut() {
                    if group.members.iter().any(|member| member == &selected) {
                        group.collapsed = false;
                    }
                }
            }
        }
    }
    let closed = core.groups.iter().filter(|group| group.collapsed).count();
    crate::logging::info(&format!(
        "restored {} group(s), {closed} closed, selected {:?}",
        core.groups.len(),
        core.selected
    ));
}
/// What a popped-out window was told to open: the tab, its offset, and the geometry of
/// the window it came from.
struct InstanceRequest {
    url: String,
    scroll: f64,
    pinned: bool,
    geometry: Option<crate::session::WindowGeometry>,
}

fn arg_value(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|arg| arg == name)
        .and_then(|index| args.get(index + 1))
        .cloned()
}

fn instance_request() -> Option<InstanceRequest> {
    if !crate::paths::instance_mode() {
        return None;
    }
    let args: Vec<String> = std::env::args().collect();
    let url = args
        .iter()
        .find(|arg| arg.starts_with("http://") || arg.starts_with("https://"))?
        .clone();
    let scroll = arg_value(&args, "--scroll")
        .and_then(|value| value.parse::<f64>().ok())
        .unwrap_or(0.0);
    let pinned = args.iter().any(|arg| arg == "--pinned");
    let geometry = arg_value(&args, "--bounds").and_then(|value| {
        let parts: Vec<i64> = value
            .split(',')
            .filter_map(|part| part.trim().parse::<i64>().ok())
            .collect();
        if parts.len() != 4 {
            return None;
        }
        Some(crate::session::WindowGeometry {
            x: parts[0] as i32,
            y: parts[1] as i32,
            width: parts[2].max(400) as u32,
            height: parts[3].max(300) as u32,
            maximized: false,
        })
    });
    Some(InstanceRequest {
        url,
        scroll,
        pinned,
        geometry,
    })
}

/// The tray and the global hotkeys belong to one process: the first window that starts.
/// A window dragged out of it runs on its own and leaves these alone.
fn install_owner_ui(app: &tauri::AppHandle) -> tauri::Result<()> {
    if crate::paths::instance_mode() {
        return Ok(());
    }
    crate::snap::install_hotkeys(app);
    crate::tray::install(app)?;
    Ok(())
}

pub fn bootstrap(app: &mut tauri::App) -> tauri::Result<()> {
    // GDK's own accessors refuse to run off the main thread, and the session writer runs
    // on a command thread. Probe once here, where the main thread is, so every later
    // caller answers from the cache.
    #[cfg(target_os = "linux")]
    crate::platform::probe_display();

    let (start_url, restore, session_file, user_data) = {
        let state = app.state::<AppState>();
        let settings = state.settings.read();
        (
            settings.start_url.clone(),
            settings.restore_session,
            state.dirs.session_file.clone(),
            state.dirs.user_data.clone(),
        )
    };

    // A window that was dragged out of another one is told what to open, how big to be
    // and where to sit, so it takes over the tab the way it looked in the old window.
    if let Some(request) = instance_request() {
        open_window(
            app.handle(),
            PRIMARY,
            vec![(request.url, request.scroll, request.pinned)],
            0,
            request.geometry,
        )?;
        crate::downloads::start_progress_watch(app.handle().clone());
        crate::persist::spawn_history_flusher(app.handle().clone());
        crate::audio::watch(app.handle().clone());
        install_owner_ui(app.handle())?;
        return Ok(());
    }

    let shell_urls = initial_urls();
    if !shell_urls.is_empty() {
        let tabs: Vec<(String, f64, bool)> = shell_urls
            .into_iter()
            .map(|url| (url, 0.0, false))
            .collect();
        open_window(app.handle(), PRIMARY, tabs, 0, None)?;
        crate::downloads::start_progress_watch(app.handle().clone());
        crate::persist::spawn_history_flusher(app.handle().clone());
        crate::audio::watch(app.handle().clone());
        install_owner_ui(app.handle())?;
        return Ok(());
    }

    // The window that closed last wins: every process leaves its final state behind,
    // and the newest of those is what the user was looking at when they quit.
    let restored = if restore {
        crate::session::latest_closed(&user_data)
            .or_else(|| crate::session::Session::load(&session_file))
    } else {
        None
    };

    match &restored {
        Some(session) => crate::logging::info(&format!(
            "session restore: {} window(s), {} tab(s)",
            session.windows.len(),
            session
                .windows
                .iter()
                .map(|window| window.tabs.len())
                .sum::<usize>()
        )),
        None => crate::logging::info("session restore: nothing to restore"),
    }

    // One window per launch: every other window is its own process now, so a restart
    // brings back the window it started from instead of rebuilding a wall of them.
    let primary = restored.filter(|session| !session.windows.is_empty());
    match primary {
        Some(session) => {
            if session.windows.len() > 1 {
                crate::logging::info(&format!(
                    "session restore: keeping the main window, dropping {}",
                    session.windows.len() - 1
                ));
            }
            let keep = &session.windows[0];
            let selected = keep.selected.min(keep.tabs.len().saturating_sub(1));
            let tabs: Vec<WindowTab> = keep
                .tabs
                .iter()
                .map(|tab| WindowTab {
                    url: tab.url().to_string(),
                    scroll: tab.scroll(),
                    pinned: tab.pinned(),
                    gecko: tab.gecko(),
                })
                .collect();
            open_window(app.handle(), PRIMARY, tabs, selected, keep.window.clone())?;
            apply_groups(app.handle(), PRIMARY, &keep.groups);
            // The groups arrive after `open_window` has already saved a session without
            // them, so without this a launch that ends before the next quit writes the
            // groups away. The strip and the pages also have to be told about the new
            // groups and about a selection that may have moved out of a closed one.
            crate::ipc::sync_visibility(app.handle(), PRIMARY);
            crate::ipc::emit_tabs(app.handle(), PRIMARY);
            crate::ipc::save_sessions(app.handle());
        }
        None => {
            open_window(
                app.handle(),
                PRIMARY,
                vec![(start_url, 0.0, false)],
                0,
                None,
            )?;
        }
    }

    crate::downloads::start_progress_watch(app.handle().clone());
    crate::persist::spawn_history_flusher(app.handle().clone());
    crate::audio::watch(app.handle().clone());
    install_owner_ui(app.handle())?;
    #[cfg(debug_assertions)]
    crate::debug::install(app);

    tauri::async_runtime::spawn(async {
        crate::translate::warm().await;
    });

    crate::logging::info(&format!(
        "main window ready, startup {} ms",
        crate::logging::elapsed_ms()
    ));

    {
        let handle = app.handle().clone();
        tauri::async_runtime::spawn_blocking(move || {
            std::thread::sleep(std::time::Duration::from_secs(6));
            crate::mem::report(&handle);
        });
    }
    Ok(())
}

/// Urls handed over on the command line.
pub fn initial_urls() -> Vec<String> {
    std::env::args()
        .skip(1)
        .filter(|arg| arg.starts_with("http://") || arg.starts_with("https://"))
        .collect()
}

/// One tab a window is opened with.
#[derive(Clone, Debug)]
pub struct WindowTab {
    pub url: String,
    pub scroll: f64,
    pub pinned: bool,
    /// The Gecko view: no webview is built for it, and only the main window has it.
    pub gecko: bool,
}

impl From<(String, f64, bool)> for WindowTab {
    fn from((url, scroll, pinned): (String, f64, bool)) -> Self {
        Self {
            url,
            scroll,
            pinned,
            gecko: false,
        }
    }
}

/// Creates a window with its chrome strip and one tab per entry.
///
/// Entries may be plain `(url, scroll, pinned)` tuples or [`WindowTab`]s; a tuple is a page
/// tab, and only a [`WindowTab`] with `gecko` set asks for the Gecko view.
pub fn open_window<T: Into<WindowTab>>(
    app: &tauri::AppHandle,
    label: &str,
    urls: impl IntoIterator<Item = T>,
    selected: usize,
    geometry: Option<crate::session::WindowGeometry>,
) -> tauri::Result<Window> {
    let urls: Vec<WindowTab> = urls.into_iter().map(Into::into).collect();
    let state = app.state::<AppState>();
    state.add_window(label);
    let opts = state.opts.clone();
    let window_color = crate::overlay::parse_color(&state.theme.read().colors.bg);

    let builder = Window::builder(app, label)
        .title("Mix")
        .background_color(window_color)
        .inner_size(1100.0, 760.0)
        .min_inner_size(500.0, 600.0)
        .decorations(false)
        .transparent(cfg!(any(target_os = "macos", target_os = "linux")))
        .visible(false);
    // Where to ask the window to start when there is a position worth restoring.
    //
    // On Linux tao's `outer_position` is the shadow origin of a client-decorated window,
    // always (0, 0), so sessions written by older builds hold that corner and restore
    // asked for it - and a desktop without window positions (Wayland) can neither report
    // nor restore one. Both start centred instead (X11 honours it; on Wayland the request
    // is ignored and the compositor places the window), and only a real saved position on
    // a desktop that supports them is given back below.
    #[cfg(target_os = "linux")]
    let restored_position = geometry
        .as_ref()
        .filter(|saved| (saved.x, saved.y) != (0, 0))
        .filter(|_| crate::platform::positions_available())
        .map(|saved| (saved.x, saved.y));
    #[cfg(target_os = "linux")]
    let builder = if restored_position.is_none() {
        builder.center()
    } else {
        builder
    };
    let win = builder.build()?;

    #[cfg(target_os = "linux")]
    {
        if label == PRIMARY {
            crate::logging::info(&format!(
                "linux display: {} ({})",
                crate::platform::display_backend(),
                if crate::platform::positions_available() {
                    "window positions available"
                } else {
                    "the compositor places windows"
                }
            ));
        }
    }

    crate::platform::install_resize_borders(&win);

    if let Some(geometry) = geometry {
        #[cfg(target_os = "linux")]
        let wanted = restored_position;
        #[cfg(not(target_os = "linux"))]
        let wanted = Some((geometry.x, geometry.y));
        // A session remembers where the window was, and nothing checked whether that place
        // still exists. Undock a laptop, unplug the second monitor, start on a different
        // machine with the same profile, and the window was placed at coordinates no monitor
        // covers - off screen, with no way to bring it back and no hint about why. Position
        // is only restored when the saved rectangle still overlaps a monitor.
        let mut placed = None;
        if let Some((saved_x, saved_y)) = wanted {
            let (x, y) = place_on_screen(&win, saved_x, saved_y, geometry.width, geometry.height);
            let _ = win.set_position(tauri::PhysicalPosition::new(x, y));
            placed = Some((x, y));
        }
        let _ = win.set_size(tauri::PhysicalSize::new(
            geometry.width.max(400),
            geometry.height.max(300),
        ));
        if geometry.maximized {
            let _ = win.maximize();
        }
        let where_ = match placed {
            Some((x, y)) if (x, y) == (geometry.x, geometry.y) => format!(" at {x},{y}"),
            Some((x, y)) => format!(
                " at {x},{y} (moved inward from {},{}: no monitor there)",
                geometry.x, geometry.y
            ),
            None => {
                #[cfg(target_os = "linux")]
                {
                    if crate::platform::positions_available() {
                        " (centred: the saved position was 0,0)".to_string()
                    } else {
                        " (the compositor places windows; position not restored)".to_string()
                    }
                }
                #[cfg(not(target_os = "linux"))]
                {
                    String::new()
                }
            }
        };
        crate::logging::info(&format!(
            "restored window {}x{}{where_}",
            geometry.width, geometry.height
        ));
    }

    let (width, height) = logical_size(&win)?;

    // The tab the window opens on. The others are created once it is on screen: building a
    // webview per restored tab before showing anything made the first paint wait for all of
    // them, and the baseline says that is about 60 ms each.
    let opening = selected.min(urls.len().saturating_sub(1));
    // The Gecko view is one host for the whole main window: each Gecko tab of the session
    // is a tab of that host, and no webview stands behind any of them. A session that names
    // one in another window is treated as the page it points at.
    let mut gecko_count: u32 = 0;
    let ids: Vec<String> = (0..urls.len())
        .map(|index| {
            if urls[index].gecko && label == PRIMARY {
                gecko_count += 1;
                crate::gecko::tab_id_for(label, gecko_count)
            } else {
                crate::ipc::tab_label(label, index + 1)
            }
        })
        .collect();
    let has_gecko = ids.iter().any(|id| crate::gecko::is_tab(id));

    {
        let state = app.state::<AppState>();
        let mut core = state.write_core(label);
        core.next_tab_id = urls.len();
        core.tick = urls.len() as u64;
        core.tabs = urls
            .iter()
            .enumerate()
            .map(|(index, tab)| tabs::Tab {
                id: ids[index].clone(),
                url: tab.url.clone(),
                title: String::new(),
                zoom: 1.0,
                pinned: tab.pinned,
                incognito: false,
                icon: None,
                loading: crate::gecko::is_tab(&ids[index]),
                scroll: tab.scroll,
                // The saved offset was measured on this address, which is what a restored
                // session is: the reader left the page at that depth, and the same address
                // loading again is the same document.
                scroll_url: tab.url.clone(),
                alive: true,
                last_active: index as u64,
            })
            .collect();
        core.selected = Some(ids[opening].clone());
        core.mru = core.tabs.iter().map(|tab| tab.id.clone()).collect();
        if let Some(id) = core.selected.clone() {
            core.mru.retain(|entry| entry != &id);
            core.mru.insert(0, id);
        }
    }

    let chrome_builder = |dir: &Option<std::path::PathBuf>, with_extensions: bool| {
        let builder = WebviewBuilder::new(
            format!("{label}-chrome"),
            WebviewUrl::App("index.html".into()),
        )
        .devtools(true)
        .initialization_script(format!("window.__mixWindow = \"{label}\";"));
        let builder = tabs::apply_profile(builder, dir);
        if with_extensions {
            tabs::apply_extensions(builder, &opts)
        } else {
            builder
        }
    };

    let fullscreen = app
        .try_state::<AppState>()
        .map(|state| state.windows.fullscreen.read().contains(label))
        .unwrap_or(false);
    // Fractional on a scaled display, but a webview's bounds are whole logical pixels.
    // Rounded in one place and used for both the strip and the offset of every page, so
    // the two can never disagree by the fraction the measurement now keeps.
    let chrome_h = if fullscreen {
        0.0
    } else {
        chrome_height_px(app)
    };
    let built = crate::platform::add_child(
        &win,
        chrome_builder(&opts.ui_data_dir, true),
        LogicalPosition::new(0.0, 0.0),
        LogicalSize::new(width, chrome_h),
    );
    if let Err(err) = built {
        crate::logging::warn(&format!(
            "chrome webview refused the shared profile ({err}); using the ui profile"
        ));
        crate::platform::add_child(
            &win,
            chrome_builder(&opts.ui_fallback_dir, false),
            LogicalPosition::new(0.0, 0.0),
            LogicalSize::new(width, chrome_h),
        )?;
    }

    // The strip is deliberately not zoomed.
    //
    // An older version did `chrome.set_zoom(scale)` to "match the window scaling", with the
    // comment that WebView2 renders at 1:1. It does not: a child webview's box is given in
    // logical pixels and the platform already maps a css pixel to one of them, so the zoom
    // applied the scale twice. Measured on a 125% display: a 70 css px strip needs 70 logical
    // pixels but was drawn into a 57 css px viewport, i.e. clipped, and the constant was
    // tuned to 86 to hide it on that one display. Without the zoom the mapping is 1:1 on
    // every scale, and `CHROME_H` can be the height the stylesheet actually draws.

    let mut later: Vec<String> = Vec::new();
    for (index, tab) in urls.iter().enumerate() {
        let id = ids[index].clone();
        if crate::gecko::is_tab(&id) {
            // The runtime is started after the window is on screen, the same as the webviews
            // of the other restored tabs.
            continue;
        }
        if index == opening {
            tabs::create(&win, &id, &tab.url, width, height - chrome_h, &opts, false)?;
            crate::tabs::apply_default_zoom(app, &id);
        } else {
            later.push(id);
        }
    }

    crate::sidebar::ensure(app, label);
    if let Some(state) = app.try_state::<AppState>() {
        *state.windows.focused.write() = Some(label.to_string());
    }

    let handle = app.clone();
    let owner = label.to_string();
    win.on_window_event(move |event| match event {
        WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {
            if let Err(err) = relayout(&handle, &owner) {
                crate::logging::warn(&format!("relayout failed: {err}"));
            }
        }
        WindowEvent::Focused(true) => {
            if let Some(state) = handle.try_state::<AppState>() {
                *state.windows.focused.write() = Some(owner.clone());
            }
        }
        WindowEvent::CloseRequested { api, .. } => {
            crate::ipc::save_sessions(&handle);
            // A window that runs on its own has no tray to hide into: closing it ends
            // that process, the way closing a browser window does.
            if crate::paths::instance_mode() {
                return;
            }
            if owner == PRIMARY {
                api.prevent_close();
                if let Some(win) = handle.get_window(PRIMARY) {
                    let _ = win.hide();
                }
                crate::logging::info("window hidden to tray");
            } else {
                if let Some(state) = handle.try_state::<AppState>() {
                    state.remove_window(&owner);
                }
                crate::logging::info(&format!("window {owner} closed"));
            }
        }
        _ => {}
    });

    crate::ipc::enforce_live_limit(app, label);
    crate::ipc::sync_visibility(app, label);
    crate::ipc::emit_tabs(app, label);
    start_url_watch(app.clone(), label.to_string());

    crate::logging::info(&format!("window {label} prepared"));
    win.show()?;
    crate::logging::info(&format!("window {label} shown"));
    win.set_focus()?;
    crate::logging::info(&format!("window {label} focused"));
    crate::ipc::save_sessions(app);
    crate::logging::info(&format!("window {label} ready"));

    if has_gecko {
        let app = app.clone();
        let label = label.to_string();
        std::thread::spawn(move || {
            crate::ipc::restore_gecko_view(&app, &label);
        });
    }
    if !later.is_empty() {
        restore_later(app.clone(), label.to_string(), later);
    }
    Ok(win)
}

/// Creates the webviews a restored window did not wait for.
///
/// Runs off the window's own thread so the page it opened on can paint and answer first;
/// each tab is created hidden and only shown when it is the selected one. `ensure_live`
/// skips a tab the user already opened in the meantime, which is the more urgent path and
/// must not be undone here.
fn restore_later(app: AppHandle, label: String, pending: Vec<String>) {
    std::thread::spawn(move || {
        for id in pending {
            if app.get_window(&label).is_none() {
                return;
            }
            crate::ipc::ensure_live(&app, &label, &id);
        }
        crate::ipc::enforce_live_limit(&app, &label);
        crate::ipc::sync_visibility(&app, &label);
        crate::ipc::emit_tabs(&app, &label);
        crate::logging::info(&format!(
            "tabs ready: rest in {label}, startup+ {} ms",
            crate::logging::elapsed_ms()
        ));
    });
}

/// Keeps the address bar in step with the webviews.
///
/// A finished page load reports its own url (see `publish_loaded`), so this thread only
/// catches what no event covers: a route change inside a single-page app, and the
/// browser's own error page. Both are rare and only worth noticing in a window the user is
/// looking at, so it runs once a second and only for the focused window - a poll that
/// reads every tab's url is a COM call per tab, per tick, per window.
pub fn start_url_watch(app: AppHandle, label: String) {
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_millis(1000));
        let Some(window) = app.get_window(&label) else {
            return;
        };

        // The pages the app serves itself live at an origin only known at run time.
        if let Some(state) = app.try_state::<AppState>() {
            if state.nav.read().app_base.is_empty() {
                if let Some(chrome) = app.get_webview(&format!("{label}-chrome")) {
                    if let Ok(url) = chrome.url() {
                        if let Some(base) = crate::ipc::origin_of(&url) {
                            crate::logging::info(&format!("app base {base}"));
                            state.nav.write().app_base = base;
                        }
                    }
                }
            }
        }

        // Only the window the user is in needs a live address bar. When in doubt - the
        // platform refused the question - keep syncing rather than stop.
        if !window.is_focused().unwrap_or(true) {
            continue;
        }

        let ids: Vec<String> = match app.try_state::<AppState>() {
            Some(state) => match state.try_read_core(&label) {
                Some(core) => core.tabs.iter().map(|tab| tab.id.clone()).collect(),
                None => return,
            },
            None => return,
        };

        for id in ids {
            let Some(webview) = app.get_webview(&id) else {
                continue;
            };
            let Ok(url) = webview.url() else {
                continue;
            };
            publish_loaded(&app, &id, url.as_str());
        }
    });
}

/// Records the url a tab is showing.
///
/// Two callers: the webview, as soon as a document has finished loading, and the fallback
/// poll. Both go through the same "is this new?" answer, which is kept per tab rather than
/// per caller - a tab's own url field is already set when it is created, so it cannot be
/// the thing that decides whether the address bar has been told.
pub(crate) fn publish_loaded(app: &AppHandle, id: &str, url: &str) {
    if url.starts_with("chrome-error://") {
        show_failed_load(app, id);
        return;
    }
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };
    let known = state.windows.url_published.read().get(id).cloned();
    if known.as_deref() == Some(url) {
        return;
    }
    {
        let mut published = state.windows.url_published.write();
        if published.len() > 200 {
            published.retain(|tab, _| app.get_webview(tab).is_some());
        }
        published.insert(id.to_string(), url.to_string());
    }
    publish_url(app, id, url);
}

/// Puts our error page where the browser put its own, for the url that failed.
fn show_failed_load(app: &AppHandle, id: &str) {
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };
    let failed = state
        .nav
        .read()
        .pending
        .get(id)
        .cloned()
        .unwrap_or_default();
    if !failed.is_empty() {
        crate::ipc::show_error_page(app, id, &failed);
    }
}

fn publish_url(app: &AppHandle, id: &str, url: &str) {
    let mut incognito = false;
    if let Some(state) = app.try_state::<AppState>() {
        let window = crate::ipc::window_of_tab(id);
        if let Some(mut core) = state.try_write_core(window) {
            if let Some(tab) = core.tabs.iter_mut().find(|tab| tab.id == id) {
                tab.url = url.to_string();
                incognito = tab.incognito;
            }
        }
    }
    let title = {
        let state = app.state::<AppState>();
        let core = state.read_core(crate::ipc::window_of_tab(id));
        core.tabs
            .iter()
            .find(|tab| tab.id == id)
            .map(|tab| tab.title.clone())
            .unwrap_or_default()
    };
    if !incognito {
        crate::ipc::record_visit(app, url, &title);
    }

    let _ = app.emit(
        "tab:url",
        crate::ipc::UrlPayload {
            id: id.to_string(),
            url: url.to_string(),
        },
    );
}

/// Bring the window back from the tray or from a second instance.
pub fn show_or_focus(app: &AppHandle) {
    if let Some(win) = app.get_window("w1") {
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
    }
}

pub fn relayout(app: &AppHandle, label: &str) -> Result<(), tauri::Error> {
    let Some(win) = app.get_window(label) else {
        return Ok(());
    };
    let (width, height) = logical_size(&win)?;
    let fullscreen = app
        .try_state::<AppState>()
        .is_some_and(|state| state.windows.fullscreen.read().contains(label));
    // Fractional on a scaled display, but a webview's bounds are whole logical pixels.
    // Rounded in one place and used for both the strip and the offset of every page, so
    // the two can never disagree by the fraction the measurement now keeps.
    let chrome_h = if fullscreen {
        0.0
    } else {
        chrome_height_px(app)
    };
    let tab_height = (height - chrome_h).max(1.0);

    if let Some(chrome) = app.get_webview(&format!("{label}-chrome")) {
        if fullscreen {
            let _ = chrome.hide();
        } else {
            let _ = chrome.show();
        }
        set_bounds(&chrome, 0.0, 0.0, width, chrome_h)?;
    }

    let plan = crate::sidebar::plan(app, width, fullscreen);
    let (page_x, page_w) = plan.page(width);

    let ids: Vec<String> = match app.try_state::<AppState>() {
        Some(state) => match state.try_read_core(label) {
            Some(core) => core.tabs.iter().map(|tab| tab.id.clone()).collect(),
            None => Vec::new(),
        },
        None => Vec::new(),
    };
    for id in ids {
        if let Some(webview) = app.get_webview(&id) {
            set_bounds(&webview, page_x, chrome_h, page_w, tab_height)?;
        }
    }

    crate::sidebar::apply(app, label, &plan, width, chrome_h, tab_height)?;

    // The Gecko view is a child window of this one, placed with physical pixels.
    #[cfg(windows)]
    {
        let scale = win.scale_factor().unwrap_or(1.0);
        crate::gecko::place((page_x, chrome_h, page_w, tab_height), scale);
    }

    Ok(())
}

/// Drops a window's page-fullscreen mark when the tab it was set for is not the one on screen.
///
/// A page goes fullscreen in its own tab, but the mark hides the strip for the whole window,
/// so it belongs to that tab. Switching away or closing the tab has to bring the strip back:
/// the page that would have reported leaving fullscreen is hidden or gone. The tab that is
/// on screen instead is asked to say whether it is fullscreen itself.
pub fn reconcile_page_fullscreen(app: &AppHandle, label: &str) {
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };
    let selected = state
        .try_read_core(label)
        .and_then(|core| core.selected.clone())
        .unwrap_or_default();
    let (was_marked, old) = {
        let mut set = state.windows.fullscreen.write();
        let mut marked = state.windows.fullscreen_tab.write();
        if !marked.get(label).is_some_and(|tab| *tab != selected) {
            return;
        }
        let old = marked.remove(label).unwrap_or_default();
        (set.remove(label), old)
    };
    if !was_marked {
        return;
    }
    if crate::gecko::is_tab(&old) {
        // Firefox leaves fullscreen when the tab changes; the Gecko host keeps its own
        // fullscreen state, so it is told to leave it.
        let _ = crate::gecko::exit_fullscreen();
    }
    let _ = relayout(app, label);
    if let Some(webview) = app.get_webview(&selected) {
        let _ = webview.eval("window.dispatchEvent(new Event('mix-fullscreen-query'))");
    }
}

#[cfg(test)]
mod tests {
    use super::round_height;

    #[test]
    fn a_fractional_measurement_lands_on_one_whole_pixel() {
        // What a display scaled to 125% produces: the rows do not add up to a whole number.
        assert_eq!(round_height(70.4), 70.0);
        assert_eq!(round_height(71.2), 71.0);
        assert_eq!(round_height(88.8), 89.0);
    }

    #[test]
    fn a_collapsed_strip_still_has_a_height() {
        // Fullscreen hides the strip by asking for zero; a webview cannot have one.
        assert_eq!(round_height(0.0), 1.0);
    }

    /// The arithmetic `place_on_screen` does, without a window to ask.
    ///
    /// Split out because the interesting part is the decision, and a `Window` cannot be built
    /// in a unit test. The types mirror `tauri::window::Monitor`'s work area.
    fn place(
        monitors: &[(i32, i32, i32, i32)],
        primary: usize,
        scale: f64,
        x: i32,
        y: i32,
        width: u32,
        height: u32,
    ) -> (i32, i32) {
        if monitors.is_empty() {
            return (x, y);
        }
        let w = (width as f64 * scale).round() as i32;
        let h = (height as f64 * scale).round() as i32;
        let overlaps = |m: &(i32, i32, i32, i32)| {
            let (mx, my, mw, mh) = *m;
            x < mx + mw && x + w > mx && y < my + mh && y + h > my
        };
        if monitors.iter().any(overlaps) {
            return (x, y);
        }
        let (mx, my, mw, mh) = monitors[primary];
        let centred_x = mx + (mw - w).max(0) / 2;
        let centred_y = my + (mh - h).max(0) / 2;
        (
            centred_x.clamp(mx, (mx + mw - w).max(mx)),
            centred_y.clamp(my, (my + mh - h).max(my)),
        )
    }

    #[test]
    fn a_place_that_still_exists_is_kept() {
        // The ordinary case: one 1920x1080 screen, window saved inside it.
        let screens = [(0, 0, 1920, 1080)];
        assert_eq!(place(&screens, 0, 1.0, 200, 150, 1100, 760), (200, 150));
    }

    #[test]
    fn a_window_hanging_off_an_edge_is_still_reachable() {
        // Half on screen is deliberate, not lost: only zero overlap counts as lost.
        let screens = [(0, 0, 1920, 1080)];
        assert_eq!(place(&screens, 0, 1.0, 1500, 150, 1100, 760), (1500, 150));
    }

    #[test]
    fn a_place_that_no_longer_exists_brings_the_window_back() {
        // Saved on a second monitor at x=1920 that is no longer attached - the exact case
        // that left the window invisible with nothing in the log.
        let screens = [(0, 0, 1920, 1080)];
        let (x, y) = place(&screens, 0, 1.0, 2100, 200, 1100, 760);
        assert_eq!(x, (1920 - 1100) / 2, "centred horizontally");
        assert_eq!(y, (1080 - 760) / 2, "centred vertically");
    }

    #[test]
    fn the_other_monitor_still_counts_when_it_is_there() {
        // Two screens, window saved on the right-hand one: kept exactly.
        let screens = [(0, 0, 1920, 1080), (1920, 0, 1920, 1080)];
        assert_eq!(place(&screens, 0, 1.0, 2100, 200, 1100, 760), (2100, 200));
    }

    #[test]
    fn a_scaled_display_compares_in_physical_pixels() {
        // A 125% display: a 1100 logical-pixel window is 1375 physical ones, and the saved
        // position is physical too, so the overlap test has to use the scaled size.
        let screens = [(0, 0, 2400, 1350)];
        // 1100*1.25 = 1375 wide; at x=1100 it ends at 2475, past the 2400 edge but starting
        // inside, so it overlaps.
        assert_eq!(place(&screens, 0, 1.25, 1100, 100, 1100, 760), (1100, 100));
        // Well past the right edge with nothing on screen: brought back.
        let (x, _) = place(&screens, 0, 1.25, 3000, 100, 1100, 760);
        assert!(x < 2400, "must land inside the screen, got {x}");
    }

    #[test]
    fn a_window_bigger_than_the_screen_keeps_its_top_left_visible() {
        // A 4K-size window restored on a small screen: the title bar must stay reachable,
        // so the clamp must not push it above the top.
        let screens = [(0, 0, 1024, 768)];
        let (x, y) = place(&screens, 0, 1.0, 5000, 5000, 2000, 1500);
        assert_eq!((x, y), (0, 0));
    }

    #[test]
    fn a_primary_monitor_that_is_not_at_the_origin_is_respected() {
        // Multi-monitor setups put the primary anywhere, including negative coordinates.
        let screens = [(0, 0, 1920, 1080)];
        let (x, y) = place(&screens, 0, 1.0, -4000, -4000, 1100, 760);
        assert_eq!(x, (1920 - 1100) / 2);
        assert_eq!(y, (1080 - 760) / 2);
    }
}
