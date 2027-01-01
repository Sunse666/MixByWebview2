//! The Gecko view: a tab of the main window whose content is the window of a Firefox ESR
//! runtime instead of a webview.
//!
//! Only app pages may ask for it, and only the main window has it: a second window would
//! want a second host, and one profile can only be open once. Everything else about the tab
//! is what a tab's is - it is selected, navigated and closed through the tab commands, which
//! route here when the id is this tab's.

use super::*;

/// Permission prompts the Gecko host asked for: prompt id -> the host's request id.
static GECKO_PERMITS: parking_lot::Mutex<std::collections::BTreeMap<u64, u64>> =
    parking_lot::Mutex::new(std::collections::BTreeMap::new());

/// Downloads the runtime writes itself (a blob: or data: url), by the host's request id:
/// the url recorded on the row and the path in the downloads folder it writes to.
static HOST_DOWNLOADS: parking_lot::Mutex<
    std::collections::BTreeMap<u64, (String, std::path::PathBuf)>,
> = parking_lot::Mutex::new(std::collections::BTreeMap::new());

/// Where the capture of a screenshot in flight is delivered: the host writes the png to a
/// file and reports its path, the sink reads it and sends the bytes through here.
type ShotSender = std::sync::mpsc::Sender<Result<Vec<u8>, String>>;
static SHOT: parking_lot::Mutex<Option<ShotSender>> = parking_lot::Mutex::new(None);

/// Hands the capture (or the reason there is none) to the screenshot waiting for it.
pub(crate) fn finish_shot(result: Result<Vec<u8>, String>) {
    let sender = SHOT.lock().take();
    if let Some(sender) = sender {
        let _ = sender.send(result);
    }
}

/// Captures the Gecko view through its host and saves the png where the webview screenshots
/// go: the downloads folder, listed as a finished download.
pub(crate) async fn take_screenshot(
    app: &AppHandle,
    state: &AppState,
    id: &str,
    full: bool,
) -> Result<String, AppError> {
    // The host captures the tab on screen; make sure that is the one asked for.
    if let Some(host) = crate::gecko::host_tab(id) {
        crate::gecko::select_tab(&host).map_err(gecko)?;
    }
    let (sender, receiver) = std::sync::mpsc::channel();
    *SHOT.lock() = Some(sender);
    if let Err(err) = crate::gecko::screenshot(full) {
        SHOT.lock().take();
        return Err(AppError::new("gecko", err));
    }
    // The event arrives on the channel's own thread; waiting for it on a blocking worker
    // keeps the async runtime free while the page is being rendered.
    let waited = tauri::async_runtime::spawn_blocking(move || {
        receiver.recv_timeout(std::time::Duration::from_secs(10))
    })
    .await;
    let received = match waited {
        Ok(Ok(result)) => result,
        Ok(Err(_)) => Err("the page did not answer with an image".to_string()),
        Err(err) => Err(err.to_string()),
    };
    let bytes = received.map_err(|err| AppError::new("capture", err))?;
    let name = format!("Mix-shot-{}.png", crate::library::now());
    let target =
        crate::downloads::target_for(&crate::downloads::dir(state), "mix://screenshot", &name);
    crate::paths::write_atomic(&target, &bytes)?;
    crate::downloads::record_done(app, "mix://screenshot", &target);
    crate::logging::info(&format!("screenshot {}", target.display()));
    Ok(target.display().to_string())
}

fn gecko(error: String) -> AppError {
    AppError::new("gecko", error)
}

/// A download started inside the Gecko view.
///
/// http(s) urls go through the app's download engine like every other download, so the row
/// gets the downloads list's pause, cancel and retry; the runtime's own copy is cancelled
/// and writes nothing. Anything else - a blob: document the page made, a data: url - is
/// written by the runtime itself to a path Mix picks in the downloads folder, and recorded
/// once the host reports it is there.
pub(crate) fn gecko_download(app: &AppHandle, source: &str, id: u64, url: &str, name: &str) {
    let state = app.state::<AppState>();
    let target = crate::downloads::target_for(&crate::downloads::dir(&state), url, name);
    if url.starts_with("http://") || url.starts_with("https://") {
        crate::logging::info(&format!("gecko download via engine: {}", target.display()));
        crate::downloads::start_with_engine_from(app, url, &target, source);
        if let Err(err) = crate::gecko::download_cancel(id) {
            crate::logging::warn(&format!("gecko: cannot cancel the runtime's copy: {err}"));
        }
        return;
    }
    HOST_DOWNLOADS
        .lock()
        .insert(id, (url.to_string(), target.clone()));
    if let Err(err) = crate::gecko::download_to(id, &target.display().to_string()) {
        HOST_DOWNLOADS.lock().remove(&id);
        crate::logging::warn(&format!("gecko: cannot download {url}: {err}"));
    }
}

/// The runtime finished writing a download it handled itself.
pub(crate) fn gecko_download_done(app: &AppHandle, id: u64) {
    let Some((url, path)) = HOST_DOWNLOADS.lock().remove(&id) else {
        return;
    };
    crate::downloads::record_done(app, &url, &path);
    crate::logging::info(&format!("download {}", path.display()));
}

/// The runtime could not write a download it handled itself.
pub(crate) fn gecko_download_failed(id: u64, error: &str) {
    if let Some((url, path)) = HOST_DOWNLOADS.lock().remove(&id) {
        crate::logging::warn(&format!(
            "gecko download {url} to {} failed: {error}",
            path.display()
        ));
    }
}

/// The page of the Gecko view asked for a permission.
///
/// The answer is remembered from earlier prompts the same way it is for a webview page, and
/// otherwise shown in the same overlay. There is no page of Mix that polls for the answer,
/// so the prompt id is paired with the host's request id here and
/// [`settle_gecko_permissions`] hands the answer back.
pub(crate) fn gecko_permission_request(
    app: &AppHandle,
    caller: &str,
    id: u64,
    origin: &str,
    kind: &str,
) {
    if !crate::permissions::is_known_kind(kind) {
        crate::logging::warn(&format!(
            "gecko permission request for unknown kind {kind:?}"
        ));
        let _ = crate::gecko::permission_answer(id, false);
        return;
    }
    if !(origin.starts_with("http://") || origin.starts_with("https://")) {
        crate::logging::warn(&format!(
            "gecko permission request from {origin:?} is refused"
        ));
        let _ = crate::gecko::permission_answer(id, false);
        return;
    }
    let key = crate::permissions::key(origin, kind);
    if let Some(allow) = crate::permissions::remembered(app, &key) {
        if let Err(err) = crate::gecko::permission_answer(id, allow) {
            crate::logging::warn(&format!("gecko: cannot answer permission: {err}"));
        }
        return;
    }
    let Some(window) = app.get_window(crate::window::PRIMARY) else {
        let _ = crate::gecko::permission_answer(id, false);
        return;
    };
    // Take the id before opening the overlay: opening it closes an earlier overlay, which
    // cancels every pending prompt of the window, so this prompt must not be recorded yet.
    let prompt = crate::permissions::next_id();
    if let Err(err) = crate::ipc::open_permission_overlay(app, &window, prompt, origin, kind) {
        crate::logging::warn(&format!("gecko permission prompt failed: {}", err.message));
        let _ = crate::gecko::permission_answer(id, false);
        return;
    }
    crate::permissions::open_prompt_with_id(app, prompt, window.label(), &key, caller);
    GECKO_PERMITS.lock().insert(prompt, id);
    crate::logging::info(&format!("permission prompt {key}"));
}

/// Hands the record answer of every Gecko permission prompt back to the host.
///
/// Called after the permission overlay records an answer and after it is dismissed (which
/// records a denial): a prompt without an answer yet is left alone.
pub(crate) fn settle_gecko_permissions(app: &AppHandle) {
    let prompts: Vec<u64> = GECKO_PERMITS.lock().keys().copied().collect();
    for prompt in prompts {
        let Some(caller) = crate::permissions::caller_of(app, prompt) else {
            if let Some(request) = GECKO_PERMITS.lock().remove(&prompt) {
                let _ = crate::gecko::permission_answer(request, false);
            }
            continue;
        };
        let Some(allow) = crate::permissions::poll(app, prompt, &caller) else {
            continue;
        };
        if let Some(request) = GECKO_PERMITS.lock().remove(&prompt) {
            if let Err(err) = crate::gecko::permission_answer(request, allow) {
                crate::logging::warn(&format!("gecko: cannot answer permission: {err}"));
            }
        }
    }
}

/// Shows or hides the strip while a page of the Gecko view is fullscreen.
///
/// The page reported its own fullscreen change from the host's window script, which Mix
/// started; there is no webview with an injected script whose gesture proof could be
/// checked. The mark belongs to the Gecko tab, so switching away brings the strip back
/// (see [`crate::window::reconcile_page_fullscreen`]).
pub(crate) fn gecko_page_fullscreen(app: &AppHandle, tab: &str, on: bool) {
    let state = app.state::<AppState>();
    let label = crate::window::PRIMARY;
    {
        let mut set = state.windows.fullscreen.write();
        let mut marked = state.windows.fullscreen_tab.write();
        if on {
            set.insert(label.to_string());
            marked.insert(label.to_string(), tab.to_string());
        } else if marked.get(label).is_some_and(|current| current == tab) {
            // Only the tab whose page went fullscreen ends it; a page of another tab
            // leaving fullscreen says nothing about the tab on screen.
            set.remove(label);
            marked.remove(label);
        }
    }
    if on && state.settings.read().fullscreen_hint {
        let _ = app.emit_to(label, "page:fullscreen", true);
    }
    let _ = crate::window::relayout(app, label);
}

/// Drops the fullscreen mark a Gecko tab put on the window when the host that carried the
/// page is gone.
pub(crate) fn gecko_clear_fullscreen(app: &AppHandle) {
    let state = app.state::<AppState>();
    let label = crate::window::PRIMARY;
    let cleared = {
        let mut set = state.windows.fullscreen.write();
        let mut marked = state.windows.fullscreen_tab.write();
        if marked
            .get(label)
            .is_some_and(|tab| crate::gecko::is_tab(tab))
        {
            set.remove(label);
            marked.remove(label);
            true
        } else {
            false
        }
    };
    if cleared {
        let _ = crate::window::relayout(app, label);
    }
}

/// The address a Gecko view opens on when it is given none: the first of the pages a new tab
/// would use that is a web address the runtime can reach. The internal pages are served to
/// Mix's own webviews and mean nothing to it - `mix://` is not a scheme it knows, and the
/// host the pages live on is a name only this application's webviews resolve.
fn start_page(settings: &crate::state::Settings) -> String {
    [&settings.newtab_url, &settings.start_url]
        .into_iter()
        .filter(|url| !url.is_empty())
        .find(|url| {
            (url.starts_with("http://") || url.starts_with("https://")) && !trusted_url(url)
        })
        .cloned()
        .unwrap_or_else(|| "about:blank".to_string())
}

/// What the view loads when it is opened: the address the caller named; otherwise the page a
/// new tab would use for a view that is not open yet, and nothing - the view keeps the page
/// it is on - for one that is already open. The toolbar button names no address, so pressing
/// it again to bring the view to the front must not send the page away to the start page.
fn view_home(
    requested: Option<&str>,
    open: bool,
    settings: &crate::state::Settings,
) -> Option<String> {
    if let Some(url) = requested.map(str::trim).filter(|url| !url.is_empty()) {
        return Some(url.to_string());
    }
    if open {
        return None;
    }
    Some(start_page(settings))
}

/// The tabs the host is started with for a window: every Gecko tab of it, in tab order,
/// with the selected one marked as the one on screen.
fn start_tabs(state: &AppState, label: &str) -> Vec<crate::gecko::StartTab> {
    let core = state.read_core(label);
    // In strip order: the host's own tab order is the order it is started with, so the
    // tabs API of the Gecko view lists the tabs where the reader sees them.
    core.tabs
        .iter()
        .filter_map(|tab| {
            let n = crate::gecko::tab_number(&tab.id)?;
            Some(crate::gecko::StartTab {
                tab: n.to_string(),
                url: tab.url.clone(),
                active: core.selected.as_deref() == Some(tab.id.as_str()),
            })
        })
        .collect()
}

/// Puts a new Gecko tab in the strip and in front, opens it in the host - starting the host
/// when it is not up yet - and takes the row back out again when the runtime does not take
/// the tab.
fn add_gecko_row(app: &AppHandle, label: &str, url: &str) -> Result<(), String> {
    let state = app.state::<AppState>();
    let (id, previous) = {
        let mut core = state.write_core(label);
        let n = core
            .tabs
            .iter()
            .filter_map(|tab| crate::gecko::tab_number(&tab.id))
            .max()
            .unwrap_or(0)
            + 1;
        let id = crate::gecko::tab_id_for(label, n);
        core.tabs.push(Tab {
            id: id.clone(),
            url: url.to_string(),
            // Left empty on purpose: the ui names a tab that has not loaded yet, in the
            // language it is running in.
            title: String::new(),
            zoom: 1.0,
            pinned: false,
            incognito: false,
            icon: None,
            loading: true,
            scroll: 0.0,
            scroll_url: String::new(),
            alive: true,
            last_active: 0,
        });
        let previous = core.selected.replace(id.clone());
        core.touch(&id);
        (id, previous)
    };
    emit_tabs(app, label);
    let started = if crate::gecko::is_running() {
        let host = crate::gecko::host_tab(&id).unwrap_or_else(|| "1".to_string());
        crate::gecko::open_tab(&host, url, true)
    } else {
        let tabs = start_tabs(&state, label);
        crate::gecko::start(app, label, &tabs)
    };
    if let Err(err) = started {
        let mut core = state.write_core(label);
        core.tabs.retain(|tab| tab.id != id);
        core.mru.retain(|entry| entry != &id);
        for group in core.groups.iter_mut() {
            group.members.retain(|member| member != &id);
        }
        core.groups.retain(|group| !group.members.is_empty());
        if core.selected.as_deref() == Some(id.as_str()) {
            core.selected = previous
                .filter(|previous| core.tabs.iter().any(|tab| &tab.id == previous))
                .or_else(|| core.tabs.last().map(|tab| tab.id.clone()));
        }
        drop(core);
        sync_visibility(app, label);
        emit_tabs(app, label);
        save_sessions(app);
        return Err(err);
    }
    Ok(())
}

/// Adds a Gecko tab for `url` to the main window, opens it in the host and brings it to the
/// front. Used to reopen a closed view tab, which is a new tab even when other Gecko tabs
/// are open.
pub(crate) fn open_gecko_tab(app: &AppHandle, label: &str, url: &str) -> Result<(), String> {
    if label != crate::window::PRIMARY {
        return Err("the Gecko view lives in the main window".to_string());
    }
    add_gecko_row(app, label, url)?;
    sync_visibility(app, label);
    emit_tabs(app, label);
    save_sessions(app);
    crate::logging::info(&format!("gecko: view opened on {url}"));
    Ok(())
}

/// Opens the Gecko view in the main window, or brings it to the front when it is open.
///
/// A window can have any number of Gecko tabs; they all live in the one runtime of the
/// window. With an address, that address loads in the Gecko tab the reader is on (the first
/// Gecko tab when another kind of tab is on screen; a new tab when the window has none).
/// Without one, a view that is not open gets the page a new tab would use and one that is
/// already open just comes forward. The row goes in first, so the strip shows it while the
/// runtime starts (about a second); a runtime that does not come up takes a new row back
/// out again.
pub(crate) fn open_view(app: &AppHandle, label: &str, home: Option<&str>) -> Result<(), String> {
    if label != crate::window::PRIMARY {
        return Err("the Gecko view lives in the main window".to_string());
    }
    let state = app.state::<AppState>();
    let requested = home
        .map(str::trim)
        .filter(|url| !url.is_empty())
        .map(str::to_string);
    let existing = {
        let core = state.read_core(label);
        core.tabs
            .iter()
            .find(|tab| crate::gecko::is_tab(&tab.id))
            .map(|tab| tab.id.clone())
    };
    let Some(first) = existing else {
        let target = {
            let settings = state.settings.read();
            view_home(requested.as_deref(), false, &settings).unwrap_or_default()
        };
        return open_gecko_tab(app, label, &target);
    };
    // Cores come before settings: the other order is half of a deadlock with `tab_new`,
    // which holds a core and then reads the settings. So the core is read, its guard gone,
    // before the settings guard is taken.
    let (target, previous) = {
        let mut core = state.write_core(label);
        let target = core
            .selected
            .clone()
            .filter(|id| crate::gecko::is_tab(id) && core.tabs.iter().any(|tab| &tab.id == id))
            .unwrap_or(first);
        let previous = core.selected.replace(target.clone());
        core.touch(&target);
        (target, previous)
    };
    emit_tabs(app, label);
    if !crate::gecko::is_running() {
        let tabs = start_tabs(&state, label);
        if let Err(err) = crate::gecko::start(app, label, &tabs) {
            let mut core = state.write_core(label);
            if core.selected.as_deref() == Some(target.as_str()) {
                core.selected = previous
                    .filter(|previous| core.tabs.iter().any(|tab| &tab.id == previous))
                    .or_else(|| core.tabs.last().map(|tab| tab.id.clone()));
            }
            drop(core);
            emit_tabs(app, label);
            return Err(err);
        }
    }
    sync_visibility(app, label);
    emit_tabs(app, label);
    if let Some(url) = requested.as_deref() {
        navigate(app, &state, &target, url).map_err(|err| err.message)?;
    }
    save_sessions(app);
    match &requested {
        Some(url) => crate::logging::info(&format!("gecko: view opened on {url}")),
        None => crate::logging::info("gecko: view brought to the front"),
    }
    Ok(())
}

/// Starts the runtime for the Gecko tabs a restored window already has in its strip.
///
/// A restored window puts the tab rows in place like any other, and this fills them: the
/// host starts once with every Gecko tab of the window, and the session has already decided
/// which one is selected. A runtime that does not come up takes the rows out again, the
/// same way opening the view does; a runtime that does come up while the user has already
/// closed the tabs stays hidden, ready for the next time the view is opened.
pub(crate) fn restore_gecko_view(app: &AppHandle, label: &str) {
    let state = app.state::<AppState>();
    let count = state
        .read_core(label)
        .tabs
        .iter()
        .filter(|tab| crate::gecko::is_tab(&tab.id))
        .count();
    if count == 0 {
        return;
    }
    crate::logging::info(&format!("gecko: restoring {count} view tab(s)"));
    let tabs = start_tabs(&state, label);
    if let Err(err) = crate::gecko::start(app, label, &tabs) {
        crate::logging::warn(&format!("gecko: the restored view did not start: {err}"));
        let changed = {
            let mut core = state.write_core(label);
            let selected_gecko = core.selected.as_deref().is_some_and(crate::gecko::is_tab);
            let first_index = core
                .tabs
                .iter()
                .position(|tab| crate::gecko::is_tab(&tab.id));
            let fallback = first_index.and_then(|index| {
                core.tabs[index..]
                    .iter()
                    .find(|tab| !crate::gecko::is_tab(&tab.id))
                    .or_else(|| {
                        core.tabs[..index]
                            .iter()
                            .rev()
                            .find(|tab| !crate::gecko::is_tab(&tab.id))
                    })
                    .map(|tab| tab.id.clone())
            });
            let before = core.tabs.len();
            core.tabs.retain(|tab| !crate::gecko::is_tab(&tab.id));
            core.mru.retain(|entry| !crate::gecko::is_tab(entry));
            for group in core.groups.iter_mut() {
                group.members.retain(|member| !crate::gecko::is_tab(member));
            }
            core.groups.retain(|group| !group.members.is_empty());
            if selected_gecko {
                core.selected = fallback.or_else(|| core.tabs.last().map(|tab| tab.id.clone()));
            }
            before != core.tabs.len()
        };
        if changed {
            sync_visibility(app, label);
            emit_tabs(app, label);
            save_sessions(app);
        }
        return;
    }
    let still_there = state
        .read_core(label)
        .tabs
        .iter()
        .any(|tab| crate::gecko::is_tab(&tab.id));
    if !still_there {
        crate::gecko::set_visible(false);
        return;
    }
    sync_visibility(app, label);
    emit_tabs(app, label);
    save_sessions(app);
}

/// Opens the Gecko view, or brings it to the front when it is open. An address loads right
/// away; without one a view that is not open yet opens on the page a new tab would use, and
/// one that is already open keeps the page it is on.
#[tauri::command]
pub async fn gecko_open(
    app: AppHandle,
    webview: tauri::Webview,
    window: tauri::Window,
    home: Option<String>,
) -> Result<(), AppError> {
    require_trusted(&webview)?;
    open_view(&app, window.label(), home.as_deref()).map_err(gecko)
}

/// Puts what the host reported for one of its tabs into that tab of the strip and tells the
/// strip, so the tab shows the address and title of the page that is really on screen.
///
/// Runs on the thread the channel answers on, and the lock is not held while the strip is
/// told: `emit_tabs` reads the cores itself.
pub(crate) fn apply_state(
    app: &AppHandle,
    host_tab: &str,
    url: &str,
    title: &str,
    loading: bool,
    _can_go_back: bool,
    _can_go_forward: bool,
) {
    // Before its first page the host has no address to report, and the tab keeps the one it
    // was opened with.
    if url.is_empty() {
        return;
    }
    let state = app.state::<AppState>();
    let label = crate::window::PRIMARY;
    let Some(id) = crate::gecko::mix_tab(label, host_tab) else {
        return;
    };
    // Read before a core lock is taken: the zoom store is another lock, and the order the
    // rest of the app takes them is core first or zoom alone. The zoom is the page's own,
    // so only a page in the tab on screen applies the level remembered for its site; a
    // background tab loading does not change the zoom of the one being looked at.
    let on_screen = state
        .try_read_core(label)
        .is_some_and(|core| core.selected.as_deref() == Some(id.as_str()));
    let remembered = if on_screen && (url.starts_with("http://") || url.starts_with("https://")) {
        Some(state.zoom().level_for(url))
    } else {
        None
    };
    let mut zoom = None;
    let changed = {
        let Some(mut core) = state.try_write_core(label) else {
            return;
        };
        let Some(tab) = core.tabs.iter_mut().find(|tab| tab.id == id) else {
            return;
        };
        let changed = tab.url != url || tab.title != title || tab.loading != loading;
        tab.url = url.to_string();
        tab.title = title.to_string();
        tab.loading = loading;
        // A zoom remembered for the site follows the page the way it does for a webview tab.
        if let Some(level) = remembered {
            if (level - tab.zoom).abs() > f64::EPSILON {
                tab.zoom = level;
                zoom = Some(level);
            }
        }
        changed
    };
    if let Some(level) = zoom {
        if let Err(err) = crate::gecko::set_zoom(level) {
            crate::logging::warn(&format!("gecko: cannot set zoom: {err}"));
        }
        crate::ipc::tell_zoom(app, label, level);
        crate::logging::info(&format!("zoom {level:.1} for {url}"));
    }
    if changed {
        emit_tabs(app, label);
    }
    // The address bar and the history hear about the page the same way they do for a webview
    // tab, once the load has finished: publish_loaded records the visit once per address and
    // tells the chrome strip where the reader is.
    if !loading {
        crate::window::publish_loaded(app, &id, url);
    }
}

/// A tab the host opened because an extension asked for one: its row joins the strip, and
/// the host's `tab-selected` that follows moves the selection when it was opened in front.
pub(crate) fn host_tab_opened(app: &AppHandle, host_tab: &str, url: &str) {
    let label = crate::window::PRIMARY;
    let Some(id) = crate::gecko::mix_tab(label, host_tab) else {
        return;
    };
    let state = app.state::<AppState>();
    let added = {
        let mut core = state.write_core(label);
        if core.tabs.iter().any(|tab| tab.id == id) {
            false
        } else {
            core.tabs.push(Tab {
                id: id.clone(),
                url: if url.is_empty() {
                    "about:blank".to_string()
                } else {
                    url.to_string()
                },
                title: String::new(),
                zoom: 1.0,
                pinned: false,
                incognito: false,
                icon: None,
                loading: true,
                scroll: 0.0,
                scroll_url: String::new(),
                alive: true,
                last_active: 0,
            });
            true
        }
    };
    if added {
        crate::logging::info(&format!("tab {id} opened in the view"));
        emit_tabs(app, label);
        save_sessions(app);
    }
}

/// The host made one of its tabs the one on screen (an extension activated it): the strip
/// follows, and the view comes forward when it was hidden.
pub(crate) fn host_tab_selected(app: &AppHandle, host_tab: &str) {
    let label = crate::window::PRIMARY;
    let Some(id) = crate::gecko::mix_tab(label, host_tab) else {
        return;
    };
    let state = app.state::<AppState>();
    let changed = {
        let mut core = state.write_core(label);
        if !core.tabs.iter().any(|tab| tab.id == id)
            || core.selected.as_deref() == Some(id.as_str())
        {
            false
        } else {
            core.selected = Some(id.clone());
            core.touch(&id);
            true
        }
    };
    if changed {
        sync_visibility(app, label);
        emit_tabs(app, label);
        save_sessions(app);
    }
}

/// The host changed the order of its tabs (an extension moved one): the Gecko rows of the
/// strip follow, each taking the slot a Gecko tab already had, so tabs of other kinds stay
/// where the reader put them.
pub(crate) fn host_tabs_ordered(app: &AppHandle, host_tabs: &[String]) {
    let label = crate::window::PRIMARY;
    let order: Vec<String> = host_tabs
        .iter()
        .filter_map(|host| crate::gecko::mix_tab(label, host))
        .collect();
    if order.is_empty() {
        return;
    }
    let state = app.state::<AppState>();
    let changed = {
        let mut core = state.write_core(label);
        reorder_gecko_tabs(&mut core.tabs, &order)
    };
    if changed {
        emit_tabs(app, label);
        save_sessions(app);
    }
}

/// Reorders the Gecko tabs of a strip to follow `order`: the tabs named there come first in
/// that order and any Gecko tab it leaves out keeps its place after them. The slots Gecko
/// tabs hold do not move, only which of them goes in which slot, so other tabs stay put.
/// Returns whether anything moved.
pub(crate) fn reorder_gecko_tabs(tabs: &mut Vec<Tab>, order: &[String]) -> bool {
    let current: Vec<String> = tabs
        .iter()
        .filter(|tab| crate::gecko::is_tab(&tab.id))
        .map(|tab| tab.id.clone())
        .collect();
    if current.len() < 2 {
        return false;
    }
    let mut wanted: Vec<String> = Vec::with_capacity(current.len());
    for id in order {
        if current.contains(id) && !wanted.contains(id) {
            wanted.push(id.clone());
        }
    }
    for id in &current {
        if !wanted.contains(id) {
            wanted.push(id.clone());
        }
    }
    if wanted == current {
        return false;
    }
    let mut geckos: Vec<Tab> = Vec::new();
    let mut slots: Vec<Option<Tab>> = Vec::with_capacity(tabs.len());
    for tab in tabs.drain(..) {
        if crate::gecko::is_tab(&tab.id) {
            geckos.push(tab);
            slots.push(None);
        } else {
            slots.push(Some(tab));
        }
    }
    let mut ordered: Vec<Tab> = Vec::with_capacity(geckos.len());
    for id in &wanted {
        if let Some(at) = geckos.iter().position(|tab| &tab.id == id) {
            ordered.push(geckos.remove(at));
        }
    }
    let mut next = ordered.into_iter();
    for slot in slots {
        match slot {
            Some(tab) => tabs.push(tab),
            None => {
                if let Some(tab) = next.next() {
                    tabs.push(tab);
                }
            }
        }
    }
    true
}

/// The host closed one of its tabs (an extension removed it): the row goes, unless the host
/// closed it because Mix asked, in which case Mix has taken the row out already.
pub(crate) fn host_tab_closed(app: &AppHandle, host_tab: &str) {
    let label = crate::window::PRIMARY;
    let Some(id) = crate::gecko::mix_tab(label, host_tab) else {
        return;
    };
    let state = app.state::<AppState>();
    if !state.read_core(label).tabs.iter().any(|tab| tab.id == id) {
        return;
    }
    crate::logging::info(&format!("tab {id} closed in the view"));
    if let super::tabs::CloseOutcome::NewTab(url) =
        super::tabs::close_tab_row(app, label, &id, false, false)
    {
        let app = app.clone();
        tauri::async_runtime::spawn(async move {
            if let Some(window) = app.get_window(label) {
                let state = app.state::<AppState>();
                let _ =
                    super::tabs::tab_new(app.clone(), window, state, Some(url), None, None).await;
            }
        });
    }
}

/// Takes every Gecko tab out of the main window when the host is gone for good: the runtime
/// was closed by hand, or the channel broke. A row with nothing behind it could only be a
/// tab that never loads.
pub(crate) fn close_gecko_tabs(app: &AppHandle) {
    let label = crate::window::PRIMARY;
    let state = app.state::<AppState>();
    let changed = {
        let mut core = state.write_core(label);
        let selected_gecko = core.selected.as_deref().is_some_and(crate::gecko::is_tab);
        let first_index = core
            .tabs
            .iter()
            .position(|tab| crate::gecko::is_tab(&tab.id));
        let fallback = first_index.and_then(|index| {
            core.tabs[index..]
                .iter()
                .find(|tab| !crate::gecko::is_tab(&tab.id))
                .or_else(|| {
                    core.tabs[..index]
                        .iter()
                        .rev()
                        .find(|tab| !crate::gecko::is_tab(&tab.id))
                })
                .map(|tab| tab.id.clone())
        });
        let before = core.tabs.len();
        core.tabs.retain(|tab| !crate::gecko::is_tab(&tab.id));
        core.mru.retain(|entry| !crate::gecko::is_tab(entry));
        for group in core.groups.iter_mut() {
            group.members.retain(|member| !crate::gecko::is_tab(member));
        }
        core.groups.retain(|group| !group.members.is_empty());
        if selected_gecko {
            core.selected = fallback.or_else(|| core.tabs.last().map(|tab| tab.id.clone()));
        }
        before != core.tabs.len()
    };
    if !changed {
        return;
    }
    crate::logging::info("gecko: host gone, its tabs closed");
    sync_visibility(app, label);
    emit_tabs(app, label);
    save_sessions(app);
}

/// Loads an address in the Gecko view, for `tab_navigate`.
///
/// The host reports the address it really loaded and shows its own error page, so none of
/// the reachability probe and the error page a webview tab gets applies here.
pub(crate) fn navigate(
    app: &AppHandle,
    state: &AppState,
    id: &str,
    url: &str,
) -> Result<(), AppError> {
    let Some(target) = crate::tabs::parse_url(url) else {
        crate::logging::warn(&format!("rejected address: {url}"));
        return Err(AppError::new(
            "bad_url",
            format!("not a web address: {url}"),
        ));
    };
    let target = target.to_string();
    // The host loads addresses in the tab on screen; make sure that is this one.
    if let Some(host) = crate::gecko::host_tab(id) {
        crate::gecko::select_tab(&host).map_err(gecko)?;
    }
    crate::gecko::navigate(&target).map_err(gecko)?;
    {
        let mut core = state.write_core(window_of_tab(id));
        if let Some(tab) = core.tabs.iter_mut().find(|tab| tab.id == id) {
            tab.url = target;
            tab.loading = true;
        }
    }
    emit_tabs(app, window_of_tab(id));
    Ok(())
}

/// History navigation in the Gecko view, for `tab_nav`.
pub(crate) fn nav(action: &str) -> Result<(), AppError> {
    match action {
        "back" => crate::gecko::go_back(),
        "forward" => crate::gecko::go_forward(),
        "reload" => crate::gecko::reload(),
        "stop" => crate::gecko::stop(),
        other => return Err(AppError::new("bad_nav", other)),
    }
    .map_err(gecko)
}

/// One unpacked extension the Gecko view is to load, and what became of it.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct GeckoExtension {
    path: String,
    name: String,
    version: String,
    /// `loaded`, `inactive`, `failed`, `missing` or `pending`.
    state: &'static str,
    error: Option<String>,
    /// True when the folder sits in the `gecko-extensions/` drop folder: the reader removes it
    /// by deleting the folder, not with the list's button.
    from_drop: bool,
}

/// Where the unpacked extensions are remembered: one directory each, so that they are there
/// again when the view is opened the next time.
fn extensions_file(dirs: &crate::paths::AppDirs) -> std::path::PathBuf {
    dirs.user_data.join("gecko").join("extensions.json")
}

/// The folders picked by hand and remembered in the file, without the drop folder.
fn picked_extensions(dirs: &crate::paths::AppDirs) -> Vec<String> {
    let Ok(text) = std::fs::read_to_string(extensions_file(dirs)) else {
        return Vec::new();
    };
    serde_json::from_str::<Vec<String>>(&text)
        .unwrap_or_default()
        .into_iter()
        .filter(|path| !path.trim().is_empty())
        .collect()
}

/// The folders that sit in the Gecko drop folder: one folder per extension, the way the
/// WebView2 drop folder `crx/` works. Sorted by folder name so the list reads the same every
/// time; a folder without a manifest is not an extension.
fn dropped_extensions(dirs: &crate::paths::AppDirs) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(&dirs.gecko_extensions) else {
        return Vec::new();
    };
    let mut found: Vec<(String, String)> = entries
        .flatten()
        .filter_map(|entry| {
            let source = entry.path();
            if !(source.is_dir() && source.join("manifest.json").is_file()) {
                return None;
            }
            let name = source.file_name()?.to_string_lossy().to_lowercase();
            Some((name, plain_path(&source).ok()?))
        })
        .collect();
    found.sort();
    found.into_iter().map(|(_, path)| path).collect()
}

/// Whether two paths name the same folder. Windows paths compare without case.
fn same_path(a: &str, b: &str) -> bool {
    #[cfg(windows)]
    {
        a.eq_ignore_ascii_case(b)
    }
    #[cfg(not(windows))]
    {
        a == b
    }
}

/// The directories the Gecko view loads its extensions from: the drop folder's folders first,
/// then the ones picked by hand that are not already there.
///
/// A file that cannot be read leaves just the drop folder's list: nothing is lost by starting
/// without the remembered picks, and the next write puts a whole list back.
pub(crate) fn stored_extensions(dirs: &crate::paths::AppDirs) -> Vec<String> {
    let mut list = dropped_extensions(dirs);
    for path in picked_extensions(dirs) {
        if !list.iter().any(|one| same_path(one, &path)) {
            list.push(path);
        }
    }
    list
}

/// What the runtime is actually asked to load: a Chrome build dropped in the Gecko folder is
/// listed with its reason instead of being handed to a runtime that cannot run it.
pub(crate) fn loadable_extensions(dirs: &crate::paths::AppDirs) -> Vec<String> {
    stored_extensions(dirs)
        .into_iter()
        .filter(|path| firefox_manifest(std::path::Path::new(path)).is_ok())
        .collect()
}

fn store_extensions(dirs: &crate::paths::AppDirs, list: &[String]) -> Result<(), String> {
    let file = extensions_file(dirs);
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|err| format!("cannot create {}: {err}", parent.display()))?;
    }
    let text = serde_json::to_string_pretty(list).map_err(|err| err.to_string())?;
    std::fs::write(&file, text).map_err(|err| format!("cannot write {}: {err}", file.display()))
}

/// The directory as the list and the host both name it: what the file system says it is,
/// without the `\\?\` a canonical path carries on Windows - the runtime's `nsIFile` is given
/// a plain path.
fn plain_path(dir: &std::path::Path) -> Result<String, String> {
    let full = std::fs::canonicalize(dir)
        .map_err(|err| format!("{} cannot be read: {err}", dir.display()))?;
    let text = full.to_string_lossy().into_owned();
    Ok(match text.strip_prefix(r"\\?\UNC\") {
        Some(rest) => format!(r"\\{rest}"),
        None => text.strip_prefix(r"\\?\").unwrap_or(&text).to_string(),
    })
}

/// What a directory's `manifest.json` says about the extension in it.
#[derive(Debug)]
struct Manifest {
    name: String,
    version: String,
    /// `background.service_worker` is set: Chrome's background, which official Firefox ESR
    /// builds do not run.
    service_worker: bool,
}

fn read_manifest(dir: &std::path::Path) -> Result<Manifest, String> {
    let file = dir.join("manifest.json");
    let text = std::fs::read_to_string(&file)
        .map_err(|err| format!("{} cannot be read: {err}", file.display()))?;
    let value: serde_json::Value = serde_json::from_str(&text)
        .map_err(|err| format!("{} is not valid JSON: {err}", file.display()))?;
    let name = value
        .get("name")
        .and_then(|name| name.as_str())
        .filter(|name| !name.trim().is_empty())
        .ok_or_else(|| format!("{} has no name", file.display()))?;
    if value
        .get("manifest_version")
        .and_then(|it| it.as_u64())
        .is_none()
    {
        return Err(format!("{} has no manifest_version", file.display()));
    }
    Ok(Manifest {
        name: name.to_string(),
        version: value
            .get("version")
            .and_then(|version| version.as_str())
            .unwrap_or_default()
            .to_string(),
        service_worker: value.pointer("/background/service_worker").is_some(),
    })
}

/// Why the folder's manifest is not a build the Firefox runtime can run, if it is one.
///
/// The Chrome and Firefox builds of an extension share a name and are often unpacked into
/// folders of the same name; with the drop folder beside `crx/` the wrong one lands in it
/// easily. A manifest with a background service worker is the clear sign: official Firefox
/// ESR builds run the background as scripts or an event page, and refuse a service worker.
fn chrome_build_reason(manifest: &Manifest) -> Option<String> {
    manifest.service_worker.then(|| {
        "its manifest starts a background service worker, which the Firefox ESR runtime does \
not run; this looks like the Chrome build, which belongs in crx/ - put the Firefox build \
here"
            .to_string()
    })
}

/// The manifest as the runtime will read it, or why this folder cannot be loaded as a
/// Firefox extension.
fn firefox_manifest(dir: &std::path::Path) -> Result<Manifest, String> {
    let manifest = read_manifest(dir)?;
    match chrome_build_reason(&manifest) {
        Some(reason) => Err(reason),
        None => Ok(manifest),
    }
}

/// The list with what the running host knows about each entry: the one that loaded it, the
/// one that could not, or that it is waiting for the view to open.
fn describe(list: &[String], status: &crate::gecko::Status) -> Vec<GeckoExtension> {
    list.iter()
        .map(|path| {
            let manifest = read_manifest(std::path::Path::new(path));
            let loaded = status.extensions.iter().find(|ext| &ext.path == path);
            let failed = status
                .extension_errors
                .iter()
                .find(|failure| &failure.path == path);
            let chrome_build = manifest.as_ref().ok().and_then(chrome_build_reason);
            let (state, error) = match (failed, loaded, &manifest, &chrome_build) {
                (Some(failure), _, _, _) => ("failed", Some(failure.error.clone())),
                (None, Some(ext), _, _) => (if ext.active { "loaded" } else { "inactive" }, None),
                (None, None, Ok(_), Some(reason)) => ("failed", Some(reason.clone())),
                (None, None, Ok(_), None) => ("pending", None),
                (None, None, Err(err), _) => ("missing", Some(err.clone())),
            };
            // What the host calls the extension is what the reader sees: a name in a manifest
            // may be a placeholder that is only resolved once the extension is loaded.
            let (name, version) = match (loaded, &manifest) {
                (Some(ext), _) => (ext.name.clone(), ext.version.clone()),
                (None, Ok(manifest)) => (manifest.name.clone(), manifest.version.clone()),
                (None, Err(_)) => (
                    std::path::Path::new(path)
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_else(|| path.clone()),
                    String::new(),
                ),
            };
            GeckoExtension {
                path: path.clone(),
                name,
                version,
                state,
                error,
                from_drop: false,
            }
        })
        .collect()
}

/// Marks the entries that came from the drop folder, so the page knows removing one is
/// deleting the folder rather than a button.
fn with_source(mut list: Vec<GeckoExtension>, dropped: &[String]) -> Vec<GeckoExtension> {
    for entry in &mut list {
        entry.from_drop = dropped.iter().any(|path| same_path(path, &entry.path));
    }
    list
}

/// The list the page paints: the drop folder's folders and the remembered picks, each with
/// what the running host says about it.
fn list_entries(dirs: &crate::paths::AppDirs) -> Vec<GeckoExtension> {
    with_source(
        describe(&stored_extensions(dirs), &crate::gecko::status()),
        &dropped_extensions(dirs),
    )
}

/// Tells the page that shows the list to paint it again.
fn changed(webview: &tauri::Webview) {
    let _ = webview
        .app_handle()
        .emit_to(webview.window().label(), "gecko:changed", ());
}

/// The unpacked extensions the Gecko view loads, and what became of each.
#[tauri::command]
pub async fn gecko_extension_list(
    state: State<'_, AppState>,
) -> Result<Vec<GeckoExtension>, AppError> {
    Ok(list_entries(&state.dirs))
}

/// Remembers an unpacked extension for the Gecko view, and loads it at once when the view is
/// open. Without a path the reader is asked for the folder; cancelling adds nothing.
#[tauri::command]
pub async fn gecko_extension_add(
    webview: tauri::Webview,
    state: State<'_, AppState>,
    path: Option<String>,
) -> Result<Option<GeckoExtension>, AppError> {
    require_trusted(&webview)?;
    let chosen = match path
        .as_deref()
        .map(str::trim)
        .filter(|path| !path.is_empty())
    {
        Some(path) => std::path::PathBuf::from(path),
        None => {
            let language = state.settings.read().language.clone();
            let title = if language == "zh" {
                "选择未打包的扩展目录"
            } else {
                "Choose the folder of an unpacked extension"
            };
            match rfd::FileDialog::new()
                .set_title(title)
                .set_directory(&state.dirs.gecko_extensions)
                .pick_folder()
            {
                Some(folder) => folder,
                None => return Ok(None),
            }
        }
    };
    let path = plain_path(&chosen).map_err(gecko)?;
    firefox_manifest(std::path::Path::new(&path)).map_err(gecko)?;
    // A folder already in the drop folder is listed there already: nothing to remember.
    let dropped = dropped_extensions(&state.dirs);
    if !dropped.iter().any(|one| same_path(one, &path)) {
        let mut list = picked_extensions(&state.dirs);
        if !list.iter().any(|one| same_path(one, &path)) {
            list.push(path.clone());
            store_extensions(&state.dirs, &list).map_err(gecko)?;
        }
    }
    // A view that is open loads it now; one that is not loads it when it starts.
    if let Err(err) = crate::gecko::install_extension(&path) {
        crate::logging::info(&format!("gecko: {path} waits for the next view ({err})"));
    }
    crate::logging::info(&format!("gecko: extension added {path}"));
    let entry = with_source(
        describe(std::slice::from_ref(&path), &crate::gecko::status()),
        &dropped,
    )
    .remove(0);
    changed(&webview);
    Ok(Some(entry))
}

/// Forgets an unpacked extension. A view that is open keeps it until it is opened again:
/// the host loads extensions for its session and has no way to unload one.
#[tauri::command]
pub async fn gecko_extension_remove(
    webview: tauri::Webview,
    state: State<'_, AppState>,
    path: String,
) -> Result<Vec<GeckoExtension>, AppError> {
    require_trusted(&webview)?;
    // A drop-folder folder is removed by deleting it: there is nothing in the file to forget.
    let dropped = dropped_extensions(&state.dirs);
    if dropped.iter().any(|one| same_path(one, &path)) {
        crate::logging::info(&format!(
            "gecko: {path} is in gecko-extensions/; delete the folder to stop loading it"
        ));
        changed(&webview);
        return Ok(list_entries(&state.dirs));
    }
    let mut list = picked_extensions(&state.dirs);
    let before = list.len();
    list.retain(|one| one != &path);
    if list.len() != before {
        store_extensions(&state.dirs, &list).map_err(gecko)?;
        crate::logging::info(&format!("gecko: extension removed {path}"));
    }
    changed(&webview);
    Ok(list_entries(&state.dirs))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(newtab: &str, start: &str) -> crate::state::Settings {
        crate::state::Settings {
            newtab_url: newtab.to_string(),
            start_url: start.to_string(),
            ..Default::default()
        }
    }

    #[test]
    fn the_view_opens_on_a_web_page_it_can_reach_or_on_nothing() {
        assert_eq!(start_page(&settings("", "")), "about:blank");
        assert_eq!(start_page(&settings("mix://newtab", "")), "about:blank");
        // A new tab page that is one of the app's own, named by the address it is really
        // served from: the runtime resolves no such host, so it is skipped like the rest.
        assert_eq!(
            start_page(&settings(
                &crate::ipc::app_page("newtab"),
                "https://example.com"
            )),
            "https://example.com"
        );
        assert_eq!(
            start_page(&settings("https://start.example/", "https://example.com")),
            "https://start.example/"
        );
    }

    #[test]
    fn a_view_that_is_already_open_keeps_its_page_when_no_address_is_named() {
        let default = settings("", "https://start.example/");
        // The toolbar button names no address: a view that is not open yet gets the start page,
        // one that is already open stays where it is.
        assert_eq!(
            view_home(None, false, &default).as_deref(),
            Some("https://start.example/")
        );
        assert_eq!(view_home(None, true, &default), None);
        assert_eq!(view_home(Some("   "), true, &default), None);
        // An address the caller named is loaded either way, trimmed.
        assert_eq!(
            view_home(Some(" https://named.example/ "), true, &default).as_deref(),
            Some("https://named.example/")
        );
        assert_eq!(
            view_home(Some("https://named.example/"), false, &default).as_deref(),
            Some("https://named.example/")
        );
        // The start-page rules still apply to a view that is not open: an internal new tab is
        // skipped for the first web address behind it.
        let internal = settings(&crate::ipc::app_page("newtab"), "https://start.example/");
        assert_eq!(
            view_home(None, false, &internal).as_deref(),
            Some("https://start.example/")
        );
    }

    #[test]
    fn only_the_gecko_tab_is_the_gecko_tab() {
        let id = crate::gecko::tab_id("w2");
        assert_eq!(id, "w2-tab-gecko");
        assert_eq!(window_of_tab(&id), "w2");
        assert!(crate::gecko::is_tab(&id));
        assert!(!crate::gecko::is_tab("w1-tab-0"));
        // A window may hold several Gecko tabs; the ones after the first carry their number.
        assert!(crate::gecko::is_tab("w1-tab-gecko-2"));
        assert_eq!(window_of_tab("w1-tab-gecko-2"), "w1");
    }

    #[test]
    fn gecko_tabs_reorder_in_the_slots_they_held() {
        let tab = |id: &str| Tab {
            id: id.to_string(),
            url: String::new(),
            title: String::new(),
            zoom: 1.0,
            pinned: false,
            incognito: false,
            icon: None,
            loading: false,
            scroll: 0.0,
            scroll_url: String::new(),
            alive: true,
            last_active: 0,
        };
        let mut tabs = vec![
            tab("w1-tab-1"),
            tab("w1-tab-gecko"),
            tab("w1-tab-2"),
            tab("w1-tab-gecko-2"),
        ];
        let order = vec!["w1-tab-gecko-2".to_string(), "w1-tab-gecko".to_string()];
        assert!(reorder_gecko_tabs(&mut tabs, &order));
        let ids = |tabs: &[Tab]| -> Vec<String> { tabs.iter().map(|tab| tab.id.clone()).collect() };
        assert_eq!(
            ids(&tabs),
            ["w1-tab-1", "w1-tab-gecko-2", "w1-tab-2", "w1-tab-gecko"]
        );
        // A Gecko tab the order leaves out keeps its place after the named ones.
        assert!(reorder_gecko_tabs(&mut tabs, &["w1-tab-gecko".to_string()]));
        assert_eq!(
            ids(&tabs),
            ["w1-tab-1", "w1-tab-gecko", "w1-tab-2", "w1-tab-gecko-2"]
        );
        // The order the strip already has moves nothing, and neither does an unknown id.
        assert!(!reorder_gecko_tabs(
            &mut tabs,
            &["w1-tab-gecko".to_string(), "w1-tab-gecko-2".to_string()]
        ));
        assert!(!reorder_gecko_tabs(
            &mut tabs,
            &["w9-tab-gecko".to_string()]
        ));
    }

    #[test]
    fn an_action_the_host_does_not_know_is_refused() {
        let err = nav("up").unwrap_err();
        assert_eq!(err.code, "bad_nav");
        assert_eq!(err.message, "up");
    }

    const MANIFEST: &str = r#"{"manifest_version":2,"name":"Probe","version":"1.2"}"#;

    fn temp(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("mix-gecko-ext-{name}"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn extension_dir(name: &str, manifest: &str) -> std::path::PathBuf {
        let dir = temp(name);
        std::fs::write(dir.join("manifest.json"), manifest).unwrap();
        dir
    }

    #[test]
    fn a_directory_is_an_extension_only_with_a_manifest_that_names_it() {
        let bare = temp("bare");
        assert!(read_manifest(&bare).unwrap_err().contains("manifest.json"));
        let broken = extension_dir("broken", "{ not json");
        assert!(read_manifest(&broken)
            .unwrap_err()
            .contains("not valid JSON"));
        let nameless = extension_dir("nameless", r#"{"manifest_version":2,"version":"1"}"#);
        assert!(read_manifest(&nameless).unwrap_err().contains("no name"));
        let unversioned = extension_dir("unversioned", r#"{"name":"Probe"}"#);
        assert!(read_manifest(&unversioned)
            .unwrap_err()
            .contains("manifest_version"));
        let manifest = read_manifest(&extension_dir("good", MANIFEST)).unwrap();
        assert_eq!(
            (manifest.name.as_str(), manifest.version.as_str()),
            ("Probe", "1.2")
        );
    }

    #[test]
    fn the_list_is_kept_and_names_plain_paths() {
        let root = temp("list");
        let dirs = crate::paths::AppDirs::for_test(root.join("data"));
        assert!(stored_extensions(&dirs).is_empty());
        let one = plain_path(&extension_dir("one", MANIFEST)).unwrap();
        let two = plain_path(&extension_dir("two", MANIFEST)).unwrap();
        assert!(!one.starts_with(r"\\?\"), "{one}");
        store_extensions(&dirs, &[one.clone(), two.clone()]).unwrap();
        assert_eq!(stored_extensions(&dirs), vec![one.clone(), two]);
        store_extensions(&dirs, std::slice::from_ref(&one)).unwrap();
        assert_eq!(stored_extensions(&dirs), vec![one]);
    }

    #[test]
    fn what_became_of_each_extension_is_said() {
        let dir = extension_dir("state", MANIFEST);
        let path = plain_path(&dir).unwrap();
        let list = vec![path.clone()];
        let nothing = crate::gecko::Status::default();

        let pending = &describe(&list, &nothing)[0];
        assert_eq!((pending.state, pending.name.as_str()), ("pending", "Probe"));

        let loaded = crate::gecko::Status {
            extensions: vec![crate::gecko::Extension {
                id: "probe@example.org".to_string(),
                name: "Probe (localized)".to_string(),
                version: "1.2".to_string(),
                path: path.clone(),
                active: true,
            }],
            ..Default::default()
        };
        let entry = &describe(&list, &loaded)[0];
        assert_eq!(
            (entry.state, entry.name.as_str()),
            ("loaded", "Probe (localized)")
        );
        let inactive = crate::gecko::Status {
            extensions: vec![crate::gecko::Extension {
                active: false,
                ..loaded.extensions[0].clone()
            }],
            ..Default::default()
        };
        assert_eq!(describe(&list, &inactive)[0].state, "inactive");

        let failed = crate::gecko::Status {
            extension_errors: vec![crate::gecko::ExtensionFailure {
                path: path.clone(),
                error: "no such file".to_string(),
            }],
            ..Default::default()
        };
        let entry = &describe(&list, &failed)[0];
        assert_eq!(
            (entry.state, entry.error.as_deref()),
            ("failed", Some("no such file"))
        );

        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(describe(&list, &nothing)[0].state, "missing");
    }

    #[test]
    fn the_drop_folder_holds_firefox_builds_and_refuses_chrome_ones() {
        let root = temp("drop");
        let dirs = crate::paths::AppDirs::for_test(root.join("app"));
        let alpha = dirs.gecko_extensions.join("Alpha");
        std::fs::create_dir_all(&alpha).unwrap();
        std::fs::write(alpha.join("manifest.json"), MANIFEST).unwrap();
        // A folder without a manifest is not an extension.
        std::fs::create_dir_all(dirs.gecko_extensions.join("Notes")).unwrap();
        let chrome = dirs.gecko_extensions.join("BewlyCat");
        std::fs::create_dir_all(&chrome).unwrap();
        std::fs::write(
            chrome.join("manifest.json"),
            r#"{"manifest_version":3,"name":"Chrome build","version":"1","background":{"service_worker":"sw.js"}}"#,
        )
        .unwrap();

        let list = list_entries(&dirs);
        assert_eq!(list.len(), 2);
        let first = list.iter().find(|entry| entry.name == "Probe").unwrap();
        assert!(first.from_drop);
        assert_eq!((first.state, first.error.as_deref()), ("pending", None));
        let refused = list
            .iter()
            .find(|entry| entry.name == "Chrome build")
            .unwrap();
        assert!(refused.from_drop);
        assert_eq!(refused.state, "failed");
        assert!(refused.error.as_deref().unwrap().contains("crx/"));

        // Only the Firefox build is handed to the runtime.
        assert_eq!(
            loadable_extensions(&dirs),
            vec![plain_path(&alpha).unwrap()]
        );

        // A hand-picked folder already in the drop folder is not listed twice.
        let picked = plain_path(&extension_dir("picked", MANIFEST)).unwrap();
        store_extensions(&dirs, &[first.path.clone(), picked.clone()]).unwrap();
        let paths: Vec<String> = list_entries(&dirs)
            .into_iter()
            .map(|entry| entry.path)
            .collect();
        assert_eq!(
            paths
                .iter()
                .filter(|path| same_path(path, &first.path))
                .count(),
            1
        );
        assert!(paths.iter().any(|path| same_path(path, &picked)));
    }
}
