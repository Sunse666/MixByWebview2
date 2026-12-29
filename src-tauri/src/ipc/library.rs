//! History, bookmarks and the favicon cache.

use super::*;

/// One client for every icon.
///
/// Building a client per icon meant a fresh connection pool and a new TLS handshake for
/// each 4 KB file, on a network that usually already has a warm connection to the same
/// host. Kept for the life of the process, like the translator's client.
fn icon_client() -> Option<&'static reqwest::Client> {
    static CLIENT: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();
    if let Some(client) = CLIENT.get() {
        return Some(client);
    }
    let built = crate::net::client_builder()
        .timeout(std::time::Duration::from_secs(10))
        .build()
        .ok()?;
    let _ = CLIENT.set(built);
    CLIENT.get()
}

/// Hosts whose icon is already being fetched.
///
/// A page often names two icons for the same host in the same breath (a light and a dark
/// variant); both calls used to pass the cache check before either wrote its file and both
/// were downloaded, with the second overwriting the first. The cache is keyed by host, so
/// one fetch is all that is needed.
fn icons_in_flight() -> &'static std::sync::Mutex<std::collections::HashSet<String>> {
    static PENDING: std::sync::OnceLock<std::sync::Mutex<std::collections::HashSet<String>>> =
        std::sync::OnceLock::new();
    PENDING.get_or_init(|| std::sync::Mutex::new(std::collections::HashSet::new()))
}

fn claim_icon(host: &str) -> bool {
    icons_in_flight()
        .lock()
        .map(|mut pending| pending.insert(host.to_string()))
        .unwrap_or(true)
}

fn release_icon(host: &str) {
    if let Ok(mut pending) = icons_in_flight().lock() {
        pending.remove(host);
    }
}

/// The favicon cache, stored as one file per host.
pub(crate) fn cache_icon(app: &AppHandle, host: &str, url: &str) {
    if host.is_empty() || !url.starts_with("http") {
        return;
    }
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };
    let dir = state.dirs.favicons_dir.clone();
    if crate::favicons::cache_path(&dir, host).is_some() {
        return;
    }
    if !claim_icon(host) {
        return;
    }
    crate::logging::info(&format!("favicon download: {host} <- {url}"));
    let host = host.to_string();
    let url = url.to_string();
    tauri::async_runtime::spawn(async move {
        fetch_icon(&dir, &host, &url).await;
        release_icon(&host);
    });
}

async fn fetch_icon(dir: &std::path::Path, host: &str, url: &str) {
    if crate::favicons::cache_path(dir, host).is_some() {
        return;
    }
    let Some(client) = icon_client() else {
        return;
    };
    let response = match client.get(url).send().await {
        Ok(response) => response,
        Err(err) => {
            crate::logging::warn(&format!("favicon fetch failed: {host}: {err}"));
            return;
        }
    };
    let content_type = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_string();
    let bytes = match response.bytes().await {
        Ok(bytes) => bytes,
        Err(err) => {
            crate::logging::warn(&format!("favicon body failed: {host}: {err}"));
            return;
        }
    };
    match crate::favicons::store_icon(dir, host, &bytes, &content_type) {
        Some(path) => crate::logging::info(&format!("favicon cached: {}", path.display())),
        None => crate::logging::warn(&format!(
            "favicon not stored: {host} ({} bytes, {content_type})",
            bytes.len()
        )),
    }
}

/// Fills in the title that arrives after the visit was recorded.
pub(crate) fn attach_title(app: &AppHandle, url: &str, title: &str) {
    if title.trim().is_empty() {
        return;
    }
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };
    let changed = {
        let mut visits = state.history_mut();
        match visits.iter_mut().find(|visit| visit.url == url) {
            Some(visit) if visit.title != title => {
                visit.title = title.to_string();
                true
            }
            _ => false,
        }
    };
    if changed {
        crate::persist::touch_history();
    }
}

/// Patches the newest visit for a url with its icon.
pub(crate) fn attach_icon(app: &AppHandle, url: &str, icon: &str) {
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };
    let changed = {
        let mut visits = state.history_mut();
        match visits
            .iter_mut()
            .find(|visit| visit.url == url && visit.icon.as_deref() != Some(icon))
        {
            Some(visit) => {
                visit.icon = Some(icon.to_string());
                true
            }
            None => false,
        }
    };
    if changed {
        crate::persist::touch_history();
    }
}

pub(crate) fn record_visit(app: &AppHandle, url: &str, title: &str) {
    if !crate::library::worth_recording(url) || trusted_url(url) {
        return;
    }
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };
    {
        let mut visits = state.history_mut();
        crate::library::push_visit(&mut visits, url, title);
    }
    crate::persist::touch_history();
}

/// Writes history once, for the paths that only touch memory otherwise.
pub(crate) fn flush_history(app: &AppHandle) {
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };
    let snapshot = state.history().clone();
    if let Err(err) = crate::library::save_visits(&state.dirs.history_file, &snapshot) {
        crate::logging::warn(&format!("history flush failed: {err}"));
    }
}

/// Tells the views that were handed a history list that it no longer matches.
///
/// Only a deletion announces itself. A visit is not announced on purpose: the history page
/// polls for those on its own (it has to notice a visit recorded in another window), while
/// a list that re-sorts itself under the pointer is worse than one row appearing late.
fn history_changed(app: &AppHandle) {
    let _ = app.emit("history:changed", ());
}

/// host -> icon url, used by the bookmarks and new tab pages.
#[tauri::command]
pub async fn favicon_map(
    state: State<'_, AppState>,
) -> Result<std::collections::BTreeMap<String, String>, AppError> {
    let icons = state.favicons();
    let mut out = std::collections::BTreeMap::new();
    for (host, remote) in icons.hosts.iter() {
        let value = crate::favicons::cache_path(&state.dirs.favicons_dir, host)
            .and_then(|path| crate::favicons::data_url(&path))
            .unwrap_or_else(|| remote.clone());
        out.insert(host.clone(), value);
    }
    Ok(out)
}

#[tauri::command]
pub async fn history_list(
    _window: tauri::Window,
    state: State<'_, AppState>,
    limit: Option<usize>,
    offset: Option<usize>,
) -> Result<Vec<Visit>, AppError> {
    let library = state.library.read();
    // A window into the list rather than its head. The file holds up to 5000 visits and the
    // page used to ask for 500 with no way to ask for the rest: 4500 rows existed, could not
    // be searched, and could not be deleted.
    let start = offset.unwrap_or(0).min(library.history.len());
    let take = limit.unwrap_or(500);
    Ok(library
        .history
        .iter()
        .skip(start)
        .take(take)
        .map(|visit| {
            let mut copy = visit.clone();
            if copy.icon.is_none() {
                let host = crate::favicons::host_of(&visit.url);
                copy.icon = library.favicons.get(&host).map(str::to_string);
            }
            copy
        })
        .collect())
}

/// How many visits are recorded, so the page knows whether there is more to ask for.
#[tauri::command]
pub async fn history_count(state: State<'_, AppState>) -> Result<usize, AppError> {
    Ok(state.library.read().history.len())
}

/// Removes the rows the history page has selected.
#[tauri::command]
pub async fn history_remove(
    app: AppHandle,
    webview: tauri::Webview,
    state: State<'_, AppState>,
    entries: Vec<(String, u64)>,
) -> Result<usize, AppError> {
    require_trusted(&webview)?;
    let removed = {
        let mut visits = state.history_mut();
        let before = visits.len();
        visits.retain(|visit| {
            !entries
                .iter()
                .any(|(url, at)| visit.url == *url && visit.at == *at)
        });
        if visits.len() == before {
            visits.retain(|visit| !entries.iter().any(|(url, _)| visit.url == *url));
        }
        before - visits.len()
    };
    let snapshot = state.history().clone();
    crate::library::save_visits(&state.dirs.history_file, &snapshot)?;
    history_changed(&app);
    crate::logging::info(&format!("history: removed {removed} entries"));
    Ok(removed)
}

/// Clears the selected kinds of local data and reports what was cleared.
#[tauri::command]
pub async fn clear_data(
    app: AppHandle,
    webview: tauri::Webview,
    state: State<'_, AppState>,
    kinds: Vec<String>,
) -> Result<Vec<String>, AppError> {
    require_trusted(&webview)?;
    let mut done = Vec::new();

    if kinds.iter().any(|kind| kind == "history") {
        state.history_mut().clear();
        crate::library::save_visits(&state.dirs.history_file, &[])?;
        history_changed(&app);
        done.push("history".to_string());
    }

    if kinds.iter().any(|kind| kind == "bookmarks") {
        state.bookmarks_mut().clear();
        crate::library::save_bookmarks(&state.dirs.bookmarks_file, &[])?;
        let _ = app.emit("bookmarks:changed", false);
        done.push("bookmarks".to_string());
    }

    if kinds.iter().any(|kind| kind == "favicons") {
        state.favicons_mut().clear();
        let _ = std::fs::remove_dir_all(&state.dirs.favicons_dir);
        let empty = state.favicons().clone();
        empty.save(&state.dirs.favicons_file);
        done.push("favicons".to_string());
    }

    if kinds.iter().any(|kind| kind == "session") {
        let _ = std::fs::remove_file(&state.dirs.session_file);
        done.push("session".to_string());
    }

    if kinds.iter().any(|kind| kind == "zoom") {
        let mut zoom = state.zoom_mut();
        zoom.forget_all();
        let _ = zoom.save(&state.dirs.zoom_file);
        done.push("zoom".to_string());
    }

    // Cookies, storage and caches belong to the webviews, not to this process, so they
    // are cleared through each of them. Every window is visited rather than the caller's
    // own: a second window keeps its own tabs, and clearing only what the settings page
    // can see used to leave those signed in.
    if kinds
        .iter()
        .any(|kind| kind == "cookies" || kind == "cache")
    {
        let wants_cookies = kinds.iter().any(|kind| kind == "cookies");
        let wants_cache = kinds.iter().any(|kind| kind == "cache");
        let labels = all_webviews(&app);
        for label in &labels {
            if let Some(target) = app.get_webview(label) {
                clear_webview_data(&target, wants_cookies, wants_cache);
            }
        }
        crate::logging::info(&format!(
            "browsing data cleared across {} webview(s): cookies={wants_cookies} cache={wants_cache}",
            labels.len()
        ));
        for kind in ["cookies", "cache"] {
            if kinds.iter().any(|asked| asked == kind) {
                done.push(kind.to_string());
            }
        }
    }

    crate::logging::info(&format!("cleared: {}", done.join(", ")));
    Ok(done)
}

/// The WebView2 data kinds each row of Clear browsing data stands for.
///
/// The old call was `clear_all_browsing_data`, which wipes the whole profile: ticking only
/// Cache signed the reader out of every site, and ticking only Cookies also dropped the
/// cache. The mask is what makes each row do what its label says.
#[cfg(windows)]
fn browsing_data_mask(
    wants_cookies: bool,
    wants_cache: bool,
) -> webview2_com::Microsoft::Web::WebView2::Win32::COREWEBVIEW2_BROWSING_DATA_KINDS {
    use webview2_com::Microsoft::Web::WebView2::Win32::*;
    let mut mask = COREWEBVIEW2_BROWSING_DATA_KINDS(0);
    if wants_cookies {
        mask |= COREWEBVIEW2_BROWSING_DATA_KINDS_COOKIES
            | COREWEBVIEW2_BROWSING_DATA_KINDS_LOCAL_STORAGE
            | COREWEBVIEW2_BROWSING_DATA_KINDS_INDEXED_DB
            | COREWEBVIEW2_BROWSING_DATA_KINDS_WEB_SQL
            | COREWEBVIEW2_BROWSING_DATA_KINDS_CACHE_STORAGE
            | COREWEBVIEW2_BROWSING_DATA_KINDS_SERVICE_WORKERS
            | COREWEBVIEW2_BROWSING_DATA_KINDS_FILE_SYSTEMS;
    }
    if wants_cache {
        mask |= COREWEBVIEW2_BROWSING_DATA_KINDS_DISK_CACHE;
    }
    mask
}

#[cfg(windows)]
fn clear_webview_data(webview: &tauri::Webview, wants_cookies: bool, wants_cache: bool) {
    use webview2_com::ClearBrowsingDataCompletedHandler;
    use webview2_com::Microsoft::Web::WebView2::Win32::{ICoreWebView2Profile2, ICoreWebView2_13};
    use windows_core::Interface;

    let mask = browsing_data_mask(wants_cookies, wants_cache);
    let _ = webview.with_webview(move |platform| unsafe {
        let Ok(core) = platform.controller().CoreWebView2() else {
            return;
        };
        let Ok(profile) = core
            .cast::<ICoreWebView2_13>()
            .and_then(|core| core.Profile())
        else {
            return;
        };
        let Ok(profile) = profile.cast::<ICoreWebView2Profile2>() else {
            return;
        };
        let handler = ClearBrowsingDataCompletedHandler::create(Box::new(|_| Ok(())));
        let _ = profile.ClearBrowsingData(mask, &handler);
    });
}

#[cfg(not(windows))]
fn clear_webview_data(webview: &tauri::Webview, wants_cookies: bool, wants_cache: bool) {
    if wants_cookies || wants_cache {
        let _ = webview.clear_all_browsing_data();
    }
}

#[cfg(all(test, windows))]
mod browsing_data_tests {
    use super::browsing_data_mask;
    use webview2_com::Microsoft::Web::WebView2::Win32::*;

    #[test]
    fn each_clear_row_names_only_its_own_data() {
        let empty = COREWEBVIEW2_BROWSING_DATA_KINDS(0);
        let cookies = browsing_data_mask(true, false);
        let cache = browsing_data_mask(false, true);
        let both = browsing_data_mask(true, true);

        assert_ne!(cookies & COREWEBVIEW2_BROWSING_DATA_KINDS_COOKIES, empty);
        assert_ne!(
            cookies & COREWEBVIEW2_BROWSING_DATA_KINDS_LOCAL_STORAGE,
            empty
        );
        assert_eq!(
            cookies & COREWEBVIEW2_BROWSING_DATA_KINDS_DISK_CACHE,
            empty,
            "clearing site data must leave the cache alone"
        );
        assert_ne!(cache & COREWEBVIEW2_BROWSING_DATA_KINDS_DISK_CACHE, empty);
        assert_eq!(
            cache & COREWEBVIEW2_BROWSING_DATA_KINDS_COOKIES,
            empty,
            "clearing the cache must not sign the reader out"
        );
        assert_eq!(both, cookies | cache);
    }
}

/// Every webview this app owns: each window's strip, its sidebar, its tabs and any panel.
///
/// Labels are built from the window rather than from the caller, because the point of
/// visiting all of them is that a webview in another window is just as much ours.
pub(crate) fn all_webviews(app: &AppHandle) -> Vec<String> {
    let mut labels = Vec::new();
    for window in app.windows().keys() {
        labels.push(format!("{window}-chrome"));
        labels.push(format!("{window}-side"));
        let tabs = app
            .try_state::<AppState>()
            .map(|state| {
                state
                    .try_read_core(window)
                    .map(|core| {
                        core.tabs
                            .iter()
                            .map(|tab| tab.id.clone())
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default()
            })
            .unwrap_or_default();
        labels.extend(tabs);
    }
    labels
}

#[tauri::command]
pub async fn history_clear(
    app: AppHandle,
    webview: tauri::Webview,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    require_trusted(&webview)?;
    {
        let mut visits = state.history_mut();
        visits.clear();
    }
    crate::library::save_visits(&state.dirs.history_file, &[])?;
    history_changed(&app);
    crate::logging::info("history cleared");
    Ok(())
}

#[tauri::command]
pub async fn bookmark_list(
    _window: tauri::Window,
    state: State<'_, AppState>,
) -> Result<Vec<Bookmark>, AppError> {
    Ok(state.bookmarks().clone())
}

/// Toggles the selected tab and reports whether it is bookmarked now.
#[tauri::command]
pub async fn bookmark_toggle(
    app: AppHandle,
    window: tauri::Window,
    state: State<'_, AppState>,
) -> Result<bool, AppError> {
    let id = selected_label(&state, &window);
    if id.is_empty() {
        // `Ok(false)` here was indistinguishable from "the bookmark was removed", which is
        // the other thing this command reports. With no page to bookmark the caller got a
        // false and logged "bookmark -> false", and the reader saw the menu close as though
        // something had happened.
        return Err(AppError::new("no_tab", "there is no page to bookmark"));
    }
    bookmark_tab(&app, &state, &id).await
}

/// Toggles one tab's bookmark.
pub(crate) async fn bookmark_tab(
    app: &AppHandle,
    state: &AppState,
    id: &str,
) -> Result<bool, AppError> {
    let (url, title) = {
        let Some(core) = state.try_read_core(window_of_tab(id)) else {
            return Err(AppError::new("no_tab", "there is no page to bookmark"));
        };
        match core.tabs.iter().find(|tab| tab.id == id) {
            Some(tab) => (tab.url.clone(), tab.title.clone()),
            None => return Err(AppError::new("no_tab", "there is no page to bookmark")),
        }
    };

    let (added, snapshot) = {
        let mut bookmarks = state.bookmarks_mut();
        let added = crate::library::toggle_bookmark_at(
            &mut bookmarks,
            &url,
            &title,
            state.settings.read().bookmark_newest_first,
        );
        (added, bookmarks.clone())
    };
    crate::library::save_bookmarks(&state.dirs.bookmarks_file, &snapshot)?;
    crate::logging::info(&format!("bookmark {url} -> {added}"));
    let _ = app.emit("bookmarks:changed", added);
    Ok(added)
}

/// Adds a bookmark for an explicit url; used when something is dropped on the bar.
#[tauri::command]
pub async fn bookmark_add(
    app: AppHandle,
    webview: tauri::Webview,
    state: State<'_, AppState>,
    url: String,
    title: String,
) -> Result<(), AppError> {
    require_trusted(&webview)?;
    if !url.starts_with("http://") && !url.starts_with("https://") {
        return Ok(());
    }
    let snapshot = {
        let mut bookmarks = state.bookmarks_mut();
        if !bookmarks.iter().any(|bookmark| bookmark.url == url) {
            crate::library::toggle_bookmark_at(
                &mut bookmarks,
                &url,
                &title,
                state.settings.read().bookmark_newest_first,
            );
        }
        bookmarks.clone()
    };
    crate::library::save_bookmarks(&state.dirs.bookmarks_file, &snapshot)?;
    let _ = app.emit("bookmarks:changed", true);
    Ok(())
}

/// Summary of a bookmark file import, for the settings page to show.
#[derive(Debug, Serialize)]
pub struct BookmarkImportSummary {
    pub added: usize,
    pub duplicates: usize,
    pub skipped: usize,
}

/// Merges bookmarks from an HTML file exported by another browser.
///
/// Existing bookmarks are matched by URL and left alone, so importing the same export
/// twice adds nothing. Only the link text is read; the chosen file is never modified.
#[tauri::command]
pub async fn bookmark_import(
    app: AppHandle,
    webview: tauri::Webview,
    state: State<'_, AppState>,
) -> Result<BookmarkImportSummary, AppError> {
    require_trusted(&webview)?;
    let Some(source) = rfd::FileDialog::new()
        .add_filter("bookmarks", &["html", "htm"])
        .set_title("Import bookmarks")
        .pick_file()
    else {
        return Err(AppError::new("cancelled", "no file chosen"));
    };
    let bytes =
        std::fs::read(&source).map_err(|err| AppError::new("bookmark_import", err.to_string()))?;
    let crate::library::ImportedBookmarks { items, skipped } =
        crate::library::bookmark_html(&String::from_utf8_lossy(&bytes));
    if items.is_empty() && skipped == 0 {
        return Err(AppError::new(
            "no_bookmarks",
            "no bookmarks found in that file",
        ));
    }
    let (added, duplicates, snapshot) = {
        let mut bookmarks = state.bookmarks_mut();
        let mut seen: std::collections::HashSet<String> = bookmarks
            .iter()
            .map(|bookmark| bookmark.url.clone())
            .collect();
        let mut added = 0usize;
        let mut duplicates = 0usize;
        for item in items {
            if seen.insert(item.url.clone()) {
                bookmarks.push(item);
                added += 1;
            } else {
                duplicates += 1;
            }
        }
        (added, duplicates, bookmarks.clone())
    };
    if added > 0 {
        crate::library::save_bookmarks(&state.dirs.bookmarks_file, &snapshot)?;
        let _ = app.emit("bookmarks:changed", true);
    }
    crate::logging::info(&format!(
        "bookmarks imported from {}: {added} added, {duplicates} already present, {skipped} skipped",
        source.display()
    ));
    Ok(BookmarkImportSummary {
        added,
        duplicates,
        skipped,
    })
}

#[tauri::command]
pub async fn bookmark_move(
    app: AppHandle,
    webview: tauri::Webview,
    state: State<'_, AppState>,
    from: String,
    to: usize,
) -> Result<bool, AppError> {
    require_trusted(&webview)?;
    let (moved, snapshot) = {
        let mut bookmarks = state.bookmarks_mut();
        let moved = move_bookmark(&mut bookmarks, &from, to);
        (moved, bookmarks.clone())
    };
    if !moved {
        // Nothing was written, so nothing is saved and nothing is announced: a drag that ends
        // where it started is not a failure, and writing the file again for it would be a
        // disk write per attempt. Saying which it was is the point - the caller could not tell
        // "already there" from "no such bookmark" before, because both were a silent `()`.
        return Ok(false);
    }
    crate::library::save_bookmarks(&state.dirs.bookmarks_file, &snapshot)?;
    let _ = app.emit("bookmarks:changed", false);
    Ok(true)
}

fn move_bookmark(bookmarks: &mut Vec<Bookmark>, from: &str, to: usize) -> bool {
    let Some(index) = bookmarks.iter().position(|bookmark| bookmark.url == from) else {
        return false;
    };
    let target = to.min(bookmarks.len().saturating_sub(1));
    if index == target {
        return false;
    }
    let item = bookmarks.remove(index);
    bookmarks.insert(target, item);
    true
}

/// Moves a bookmark into a folder; an empty name means the top level.
#[tauri::command]
pub async fn bookmark_set_folder(
    app: AppHandle,
    webview: tauri::Webview,
    state: State<'_, AppState>,
    url: String,
    folder: String,
) -> Result<bool, AppError> {
    require_trusted(&webview)?;
    let changed = {
        let mut list = state.bookmarks_mut();
        let Some(item) = list.iter_mut().find(|item| item.url == url) else {
            return Err(AppError::new("not_found", "no such bookmark"));
        };
        let next = folder.trim().to_string();
        if item.folder == next {
            false
        } else {
            item.folder = next;
            true
        }
    };
    if changed {
        let snapshot = state.bookmarks().clone();
        crate::library::save_bookmarks(&state.dirs.bookmarks_file, &snapshot)?;
        let _ = app.emit("bookmarks:changed", false);
    }
    Ok(changed)
}
/// Renames a bookmark, and optionally re-points it at another url.
#[tauri::command]
pub async fn bookmark_update(
    app: AppHandle,
    webview: tauri::Webview,
    state: State<'_, AppState>,
    url: String,
    title: String,
    new_url: Option<String>,
) -> Result<bool, AppError> {
    require_trusted(&webview)?;
    let changed = {
        let mut list = state.bookmarks_mut();
        let Some(item) = list.iter_mut().find(|item| item.url == url) else {
            return Err(AppError::new("not_found", "no such bookmark"));
        };
        let trimmed = title.trim().to_string();
        let mut changed = false;
        if !trimmed.is_empty() && item.title != trimmed {
            item.title = trimmed;
            changed = true;
        }
        if let Some(next) = new_url {
            let next = next.trim().to_string();
            if !next.is_empty() && item.url != next {
                item.url = next;
                changed = true;
            }
        }
        changed
    };

    if changed {
        let snapshot = state.bookmarks().clone();
        crate::library::save_bookmarks(&state.dirs.bookmarks_file, &snapshot)?;
        let _ = app.emit("bookmarks:changed", false);
    }
    Ok(changed)
}
#[tauri::command]
pub async fn bookmark_remove(
    app: AppHandle,
    webview: tauri::Webview,
    state: State<'_, AppState>,
    url: String,
) -> Result<(), AppError> {
    require_trusted(&webview)?;
    let snapshot = {
        let mut bookmarks = state.bookmarks_mut();
        bookmarks.retain(|bookmark| bookmark.url != url);
        bookmarks.clone()
    };
    crate::library::save_bookmarks(&state.dirs.bookmarks_file, &snapshot)?;
    let _ = app.emit("bookmarks:changed", false);
    Ok(())
}
