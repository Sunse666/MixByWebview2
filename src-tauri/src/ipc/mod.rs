//! Shared state for the ipc layer; the commands live in one module per area.

mod chrome;
mod gecko;
mod keys;
mod library;
mod nav;
mod settings;
mod tabs;
mod tools;
mod translate;

pub use chrome::*;
pub use gecko::*;
pub use keys::*;
pub use library::*;
pub use nav::*;
pub use settings::*;
pub use tabs::*;
pub use tools::*;
pub use translate::*;

use crate::extensions::ExtInfo;
use crate::library::{Bookmark, Visit};
use crate::paths::AppDirs;
use crate::state::Settings;
use crate::tabs::Tab;
use crate::theme::Theme;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_runtime::ResizeDirection;

/// Tabs shown as one group, collapsed to a single slot in the strip.
#[derive(Clone, Debug, Serialize)]
pub struct TabGroup {
    pub id: String,
    pub name: String,
    /// Six digit hex, used for the chip and the stripe on its tabs.
    pub color: String,
    pub collapsed: bool,
    /// Member tab ids, in strip order within the group.
    pub members: Vec<String>,
}

#[derive(Default)]
pub struct Core {
    pub tabs: Vec<Tab>,
    pub selected: Option<String>,
    pub next_tab_id: usize,
    /// Tab ids by recency, most recent first; Ctrl+Tab walks this.
    pub mru: Vec<String>,
    pub groups: Vec<TabGroup>,
    pub next_group_id: usize,
    pub tick: u64,
}

/// A tab the window closed lately, kept so the menu can offer it back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClosedTab {
    pub url: String,
    pub title: String,
    /// The Gecko view: bringing it back opens the view again, not the address in a webview.
    pub gecko: bool,
}

/// Everything the app tracks per window: overlay panel, suggestion query, closed tabs
/// and the rest of the address bar and hover state.
#[derive(Default)]
pub struct WindowMaps {
    /// Overlay webview label per window, so each window has its own menu.
    pub overlay: parking_lot::RwLock<std::collections::HashMap<String, String>>,
    /// Whether each window's overlay came from a page rather than the chrome strip.
    pub overlay_from_page: parking_lot::RwLock<std::collections::HashMap<String, bool>>,
    /// Which panel is open in each window, so a toggle can tell being asked to close that
    /// one apart from being asked to show another.
    pub overlay_kind: parking_lot::RwLock<std::collections::HashMap<String, String>>,
    /// Windows whose overlay is the tab hover card.
    pub overlay_thumb: parking_lot::RwLock<std::collections::HashSet<String>>,
    /// The geometry each window's overlay was opened with. The page reports a new
    /// height for it once it has rendered, and that has to be measured against it.
    pub overlay_frame:
        parking_lot::RwLock<std::collections::HashMap<String, crate::overlay::Frame>>,
    /// Tab id -> the url the address bar was last told about. A finished page load
    /// reports its own url and the fallback poll reads it, so both paths have to agree on
    /// what counts as a change.
    pub url_published: parking_lot::RwLock<std::collections::HashMap<String, String>>,
    /// Last time each tab was on screen, in seconds.
    pub shown_at: parking_lot::RwLock<std::collections::HashMap<String, u64>>,
    /// What is typed in each window's address bar, by window label.
    pub suggest_text: parking_lot::RwLock<std::collections::HashMap<String, String>>,
    /// Recently closed tabs per window, oldest first.
    pub closed_tabs: parking_lot::RwLock<std::collections::HashMap<String, Vec<ClosedTab>>>,
    /// Windows whose address bar currently has the keyboard.
    pub url_edit: parking_lot::RwLock<std::collections::HashMap<String, String>>,
    /// Windows showing a fullscreen page.
    pub fullscreen: parking_lot::RwLock<std::collections::HashSet<String>>,
    /// Which tab's page asked for that fullscreen, per window. The mark hides the strip for
    /// the whole window, so it belongs to one tab: it is dropped when that tab is no longer
    /// the one on screen, and the page that would have reported leaving fullscreen is gone
    /// or hidden.
    pub fullscreen_tab: parking_lot::RwLock<std::collections::HashMap<String, String>>,
    /// The window the user touched last. The session keeps that one, so reopening the
    /// app brings back the window that was in use rather than the one that started.
    pub focused: parking_lot::RwLock<Option<String>>,
}

/// Browsing data that outlives the window: history, bookmarks, site icons and zoom.
#[derive(Default)]
pub struct Library {
    pub history: Vec<Visit>,
    /// host -> favicon url, shared by history, bookmarks and the new tab page.
    pub favicons: crate::favicons::Favicons,
    pub bookmarks: Vec<Bookmark>,
    pub zoom: crate::zoom::ZoomStore,
}

/// What the chrome is showing right now: menu, suggestions, find and translation.
pub struct Ui {
    pub menu_context: MenuContext,
    pub suggest_width: f64,
    /// Tab -> result of its current in-page translation. Keyed by tab: a background tab
    /// translating because its site is on the always-translate list must not answer for
    /// the tab the reader is looking at.
    pub translate_results: std::collections::HashMap<String, (usize, Option<String>)>,
    /// Tabs whose text the translator replaced.
    pub translated_tabs: std::collections::HashSet<String>,
    /// Tab -> the url the user asked to see in its original language. The always-translate
    /// list would otherwise put the translation straight back on that page.
    pub translate_skip: std::collections::HashMap<String, String>,
    /// Whether the last in-page search matched anything.
    pub find_hit: bool,
    /// Markup the source tab is waiting to show. Kept here rather than in the url: a
    /// webview refuses a data url, and a document does not fit in a hash.
    pub source: Option<String>,
    /// The article the reader tab is waiting to lay out.
    pub article: Option<Article>,
    /// The tab `reading_mode` asked for that article, and has not reported it yet.
    ///
    /// The reader page inserts the markup it is handed as markup, and it lives on the app's
    /// own origin - so whoever can answer `article_ready` can put markup in a page that can
    /// run privileged commands. The extraction has to run inside the page being read, which
    /// means that command stays reachable from a site; what this bounds is *which* site: the
    /// one that was asked. Any other answer is dropped.
    pub article_from: Option<String>,
    /// The tab `view_source` asked for its markup, and has not reported it yet.
    ///
    /// The same shape as `article_from` and for the same reason: `source_ready` is reachable
    /// from a page, because the markup can only be read from inside the document. Without
    /// this, any site could hand the app a document to show on its own origin - a page that
    /// can run privileged commands. Only the tab that was asked may answer.
    pub source_from: Option<String>,
    /// The tab `save_page` asked for its markup, and has not reported it yet.
    pub page_from: Option<String>,
}

/// One page's article, as the reader page receives it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Article {
    pub title: String,
    pub byline: String,
    /// The extracted markup. Inserted as markup by the reader, which is what makes it an
    /// article rather than a description of one.
    pub html: String,
    /// The page it came from, shown at the end so a passage can be checked.
    pub source: String,
}

/// Navigation bookkeeping: what each tab is loading, where the bundled pages live and
/// which hosts answered a reachability probe.
pub struct Nav {
    /// Origin of the bundled pages.
    pub app_base: String,
    /// Tab id -> the url it is currently loading.
    pub pending: std::collections::HashMap<String, String>,
    /// Tab id -> the url whose error page is already showing.
    pub error_shown: std::collections::HashMap<String, String>,
    /// Reachability cache shared with the probe thread.
    pub reachability: std::sync::Arc<crate::net::Reachability>,
}

pub struct AppState {
    pub dirs: AppDirs,
    /// One tab set per window, keyed by the window label.
    pub cores: parking_lot::RwLock<std::collections::HashMap<String, Core>>,
    pub settings: parking_lot::RwLock<Settings>,
    pub theme: parking_lot::RwLock<Theme>,
    pub baseline: parking_lot::RwLock<Theme>,
    pub downloads: parking_lot::RwLock<Vec<crate::downloads::DownloadTask>>,
    /// Overlay, suggestion and session state, one entry per window.
    pub windows: WindowMaps,
    pub library: parking_lot::RwLock<Library>,
    pub ui: parking_lot::RwLock<Ui>,
    pub permissions: crate::permissions::PermissionStore,
    pub snap: parking_lot::Mutex<crate::snap::SnapState>,
    pub opts: crate::tabs::WebviewOpts,
    pub extensions: Vec<ExtInfo>,
    pub nav: parking_lot::RwLock<Nav>,
    pub scripts: Vec<crate::userscripts::ScriptInfo>,
    /// Per-run secret embedded in the userscript loader and required by `gm_fetch`.
    pub gm_token: String,
    /// What this process last read from, or wrote to, the shared json files.
    pub synced: parking_lot::Mutex<Synced>,
}

/// What this process last read from, or wrote to, the shared json files.
///
/// A window dragged out of the browser is its own process on the same profile folder. A save
/// applies the difference between this and what is on disk (`paths::save_shared`), so the two
/// windows keep each other's history, bookmarks, downloads, icons, zoom and settings instead
/// of overwriting them with whatever each one happens to hold.
#[derive(Default)]
pub struct Synced {
    pub history: Vec<Visit>,
    pub bookmarks: Vec<Bookmark>,
    pub favicons: crate::favicons::Favicons,
    pub zoom: crate::zoom::ZoomStore,
    pub downloads: Vec<crate::downloads::DownloadTask>,
    pub settings: Settings,
}

impl AppState {
    pub fn new(
        dirs: AppDirs,
        settings: Settings,
        theme: Theme,
        extensions: Vec<ExtInfo>,
        userscripts: Vec<crate::userscripts::Userscript>,
    ) -> Self {
        let mut opts = crate::tabs::WebviewOpts::for_dirs(&dirs, &extensions);
        let scripts = userscripts.iter().map(|script| script.info()).collect();
        let gm_token = crate::userscripts::new_token();
        let scripts_js = crate::userscripts::loader_js(&userscripts, &gm_token);
        opts.userscripts = scripts_js.clone();
        let downloads = crate::downloads::load_history(&dirs);
        let history = crate::library::load_visits(&dirs.history_file);
        let bookmarks = crate::library::load_bookmarks(&dirs.bookmarks_file);
        let favicons = crate::favicons::Favicons::load(&dirs.favicons_file);
        let zoom = crate::zoom::ZoomStore::load(&dirs.zoom_file);
        let permissions = crate::permissions::PermissionStore::load(&dirs.permissions_file);
        let mut cores = std::collections::HashMap::new();
        cores.insert("w1".to_string(), Core::default());
        let synced = Synced {
            history: history.clone(),
            bookmarks: bookmarks.clone(),
            favicons: favicons.clone(),
            zoom: zoom.clone(),
            downloads: downloads.clone(),
            settings: settings.clone(),
        };

        Self {
            opts,
            extensions,
            library: parking_lot::RwLock::new(Library {
                history,
                favicons,
                bookmarks,
                zoom,
            }),
            ui: parking_lot::RwLock::new(Ui {
                menu_context: MenuContext::default(),
                suggest_width: 420.0,
                translate_results: std::collections::HashMap::new(),
                translated_tabs: std::collections::HashSet::new(),
                translate_skip: std::collections::HashMap::new(),
                find_hit: true,
                source: None,
                article: None,
                article_from: None,
                source_from: None,
                page_from: None,
            }),
            nav: parking_lot::RwLock::new(Nav {
                app_base: String::new(),
                pending: std::collections::HashMap::new(),
                error_shown: std::collections::HashMap::new(),
                reachability: std::sync::Arc::new(crate::net::Reachability::default()),
            }),
            scripts,
            gm_token,
            synced: parking_lot::Mutex::new(synced),
            dirs,
            cores: parking_lot::RwLock::new(cores),
            settings: parking_lot::RwLock::new(settings),
            baseline: parking_lot::RwLock::new(theme.clone()),
            theme: parking_lot::RwLock::new(theme),
            downloads: parking_lot::RwLock::new(downloads),
            windows: WindowMaps::default(),
            permissions,
            snap: parking_lot::Mutex::new(crate::snap::SnapState::default()),
        }
    }

    pub fn history(&self) -> parking_lot::MappedRwLockReadGuard<'_, Vec<Visit>> {
        parking_lot::RwLockReadGuard::map(self.library.read(), |library| &library.history)
    }

    pub fn history_mut(&self) -> parking_lot::MappedRwLockWriteGuard<'_, Vec<Visit>> {
        parking_lot::RwLockWriteGuard::map(self.library.write(), |library| &mut library.history)
    }

    /// Writes history.json without dropping what another process changed.
    pub fn save_history(&self) -> std::io::Result<()> {
        let mine = self.history().clone();
        let mut synced = self.synced.lock();
        let written =
            crate::library::save_visits_shared(&self.dirs.history_file, &mine, &mut synced.history);
        drop(synced);
        let merged = written?;
        // What the other process recorded while this one kept browsing goes into memory as
        // well, so this window's list is the one on disk.
        let mut visits = self.history_mut();
        *visits = crate::paths::merge_list(
            &visits,
            &mine,
            &merged,
            |visit| visit.url.clone(),
            |a, b| a.at >= b.at,
        );
        crate::library::order_visits(&mut visits);
        Ok(())
    }

    /// Writes bookmarks.json without dropping what another process changed.
    pub fn save_bookmarks(&self) -> std::io::Result<()> {
        let mine = self.bookmarks().clone();
        let mut synced = self.synced.lock();
        let written = crate::library::save_bookmarks_shared(
            &self.dirs.bookmarks_file,
            &mine,
            &mut synced.bookmarks,
        );
        drop(synced);
        let merged = written?;
        let mut bookmarks = self.bookmarks_mut();
        *bookmarks = crate::paths::merge_list(
            &bookmarks,
            &mine,
            &merged,
            |bookmark| bookmark.url.clone(),
            |a, b| a.at >= b.at,
        );
        Ok(())
    }

    /// Writes favicons.json without dropping what another process changed.
    pub fn save_favicons(&self) {
        let mine = self.favicons().clone();
        let mut synced = self.synced.lock();
        let written = mine.save_shared(&self.dirs.favicons_file, &mut synced.favicons);
        drop(synced);
        if let Ok(merged) = written {
            let mut favicons = self.favicons_mut();
            // Only if nothing was learned while the file was being written.
            if serde_json::to_vec(&*favicons).ok() == serde_json::to_vec(&mine).ok() {
                *favicons = merged;
            }
        }
    }

    /// Writes zoom.json without dropping what another process changed.
    pub fn save_zoom(&self) -> std::io::Result<()> {
        let mine = self.library.read().zoom.clone();
        let mut synced = self.synced.lock();
        let written = mine.save_shared(&self.dirs.zoom_file, &mut synced.zoom);
        drop(synced);
        let merged = written?;
        let mut zoom = self.zoom_mut();
        if zoom.same(&mine) {
            *zoom = merged;
        }
        Ok(())
    }

    /// Writes settings.json without dropping what another process changed, and keeps what
    /// the other process had changed in memory.
    pub fn save_settings(&self) -> std::io::Result<Settings> {
        let mine = self.settings.read().clone();
        let mut synced = self.synced.lock();
        let written = Settings::save_shared(&self.dirs.settings_file, &mine, &mut synced.settings);
        drop(synced);
        let merged = written?;
        *self.settings.write() = merged.clone();
        Ok(merged)
    }

    pub fn bookmarks(&self) -> parking_lot::MappedRwLockReadGuard<'_, Vec<Bookmark>> {
        parking_lot::RwLockReadGuard::map(self.library.read(), |library| &library.bookmarks)
    }

    pub fn bookmarks_mut(&self) -> parking_lot::MappedRwLockWriteGuard<'_, Vec<Bookmark>> {
        parking_lot::RwLockWriteGuard::map(self.library.write(), |library| &mut library.bookmarks)
    }

    pub fn favicons(&self) -> parking_lot::MappedRwLockReadGuard<'_, crate::favicons::Favicons> {
        parking_lot::RwLockReadGuard::map(self.library.read(), |library| &library.favicons)
    }

    pub fn favicons_mut(
        &self,
    ) -> parking_lot::MappedRwLockWriteGuard<'_, crate::favicons::Favicons> {
        parking_lot::RwLockWriteGuard::map(self.library.write(), |library| &mut library.favicons)
    }

    pub fn zoom(&self) -> parking_lot::MappedRwLockReadGuard<'_, crate::zoom::ZoomStore> {
        parking_lot::RwLockReadGuard::map(self.library.read(), |library| &library.zoom)
    }

    pub fn zoom_mut(&self) -> parking_lot::MappedRwLockWriteGuard<'_, crate::zoom::ZoomStore> {
        parking_lot::RwLockWriteGuard::map(self.library.write(), |library| &mut library.zoom)
    }

    pub fn add_window(&self, label: &str) {
        self.cores.write().entry(label.to_string()).or_default();
    }

    pub fn remove_window(&self, label: &str) {
        self.cores.write().remove(label);
        // The maps beside the tabs are keyed by window label or by tab id, and neither was
        // being cleaned: a closed window left its suggest text, its closed-tab list and one
        // entry per tab it ever had behind. Tab ids carry their window ("w1-tab-3"), which
        // is what makes them findable here.
        let prefix = format!("{label}-tab-");
        {
            let mut shown = self.windows.shown_at.write();
            shown.retain(|id, _| !id.starts_with(&prefix));
        }
        {
            let mut published = self.windows.url_published.write();
            published.retain(|id, _| !id.starts_with(&prefix));
        }
        self.windows.closed_tabs.write().remove(label);
        self.windows.suggest_text.write().remove(label);
        self.windows.url_edit.write().remove(label);
        self.windows.overlay_frame.write().remove(label);
        self.windows.overlay_kind.write().remove(label);
        self.windows.overlay_thumb.write().remove(label);
    }

    /// Tab state of one window.
    ///
    /// Lock order: a window's cores come before `settings`. A caller that needs both takes
    /// the cores first and copies what it needs out of settings, because the other order is
    /// the other half of a deadlock and parking_lot has no detection to break the tie.
    pub fn try_read_core(
        &self,
        label: &str,
    ) -> Option<parking_lot::MappedRwLockReadGuard<'_, Core>> {
        parking_lot::RwLockReadGuard::try_map(self.cores.read(), |map| map.get(label)).ok()
    }

    pub fn try_write_core(
        &self,
        label: &str,
    ) -> Option<parking_lot::MappedRwLockWriteGuard<'_, Core>> {
        parking_lot::RwLockWriteGuard::try_map(self.cores.write(), |map| map.get_mut(label)).ok()
    }

    /// Tab state of one window. A window whose state is gone - a webview callback that
    /// outlived its window - gets an empty one instead of taking the process down.
    pub fn read_core(&self, label: &str) -> parking_lot::MappedRwLockReadGuard<'_, Core> {
        if let Some(core) = self.try_read_core(label) {
            return core;
        }
        let mut guard = self.cores.write();
        guard.entry(label.to_string()).or_default();
        crate::logging::warn(&format!(
            "no tab state for window {label}; using an empty one"
        ));
        let read = parking_lot::RwLockWriteGuard::downgrade(guard);
        // The entry cannot vanish here: the lock was never released between the
        // insert and the downgrade.
        parking_lot::RwLockReadGuard::map(read, |map| {
            map.get(label).expect("core inserted under the same lock")
        })
    }

    pub fn write_core(&self, label: &str) -> parking_lot::MappedRwLockWriteGuard<'_, Core> {
        let mut guard = self.cores.write();
        if !guard.contains_key(label) {
            crate::logging::warn(&format!(
                "no tab state for window {label}; using an empty one"
            ));
            guard.insert(label.to_string(), Core::default());
        }
        parking_lot::RwLockWriteGuard::map(guard, |map| {
            map.get_mut(label)
                .expect("core inserted under the same lock")
        })
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MenuContext {
    pub link: Option<String>,
    pub image: Option<String>,
    pub selection: Option<String>,
    pub editable: bool,
    /// The tab a menu was opened for.
    pub tab: Option<String>,
    /// Captions of GM_registerMenuCommand entries the page offered when this menu opened.
    #[serde(default)]
    pub scripts: Vec<String>,
    /// Webview label of the page that opened the context menu; never sent to the overlay.
    #[serde(skip)]
    pub page: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct MenuRequest {
    pub dismiss: Option<bool>,
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub link: Option<String>,
    pub image: Option<String>,
    pub selection: Option<String>,
    pub editable: Option<bool>,
    pub scripts: Option<Vec<String>>,
}

#[derive(Debug, Serialize)]
pub struct AppError {
    pub code: String,
    pub message: String,
}

/// Percent-encodes a search query.
pub(crate) fn encode_query(text: &str) -> String {
    let mut out = String::new();
    for byte in text.as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*byte as char)
            }
            b' ' => out.push('+'),
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

impl AppError {
    pub(crate) fn new(code: &str, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
        }
    }
}

impl From<tauri::Error> for AppError {
    fn from(err: tauri::Error) -> Self {
        Self::new("tauri", err.to_string())
    }
}

impl From<std::io::Error> for AppError {
    fn from(err: std::io::Error) -> Self {
        Self::new("io", err.to_string())
    }
}

impl From<serde_json::Error> for AppError {
    fn from(err: serde_json::Error) -> Self {
        Self::new("serde", err.to_string())
    }
}

/// Origin the bundled pages are served from on this platform.
///
/// Tauri maps the app's assets to `http://tauri.localhost` on Windows and to
/// `tauri://localhost` on Linux and macOS. A page, a default address or an error page
/// that names the other platform's origin gets "connection refused" instead.
#[cfg(windows)]
pub const APP_ORIGIN: &str = "http://tauri.localhost";
#[cfg(not(windows))]
pub const APP_ORIGIN: &str = "tauri://localhost";

/// Address of one of the app's own pages, by the short name the address bar shows.
pub fn app_page(name: &str) -> String {
    format!("{APP_ORIGIN}/pages/{name}.html")
}

/// `scheme://host[:port]/` of a bundled page, as links to the other bundled pages need it.
///
/// Built from the scheme and the host rather than `Url::origin()`: off Windows the pages
/// live under the non-special `tauri:` scheme, whose origin serialises as `null`, so the
/// old check for an `http` origin left `app_base` empty - and the browser's own error
/// page never replaced the webview's.
pub fn origin_of(url: &tauri::Url) -> Option<String> {
    let host = url.host_str()?;
    Some(match url.port() {
        Some(port) => format!("{}://{}:{}/", url.scheme(), host, port),
        None => format!("{}://{}/", url.scheme(), host),
    })
}

/// Pages the app serves itself; remote sites never match.
pub(crate) fn trusted_url(url: &str) -> bool {
    let trimmed = url.trim();
    if trimmed.starts_with("about:blank") || trimmed.starts_with("about:srcdoc") {
        return true;
    }
    let Some((scheme, rest)) = trimmed.split_once("://") else {
        return false;
    };
    let scheme = scheme.to_ascii_lowercase();
    if matches!(scheme.as_str(), "tauri" | "asset" | "ipc") {
        return true;
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let authority = authority
        .rsplit_once('@')
        .map(|(_, tail)| tail)
        .unwrap_or(authority);
    let host = authority
        .split(':')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    matches!(host.as_str(), "tauri.localhost" | "ipc.localhost")
}

/// Whether the caller's own address may run a privileged command.
pub(crate) fn trusted(webview: &tauri::Webview) -> bool {
    webview
        .url()
        .map(|url| trusted_url(url.as_str()))
        .unwrap_or(false)
}

fn untrusted() -> AppError {
    AppError::new("untrusted", "only app pages may run this command")
}

/// Rejects a caller that is not an app page.
pub(crate) fn require_trusted(webview: &tauri::Webview) -> Result<(), AppError> {
    if trusted(webview) {
        Ok(())
    } else {
        crate::logging::warn(&format!(
            "denied privileged command for {}",
            webview.label()
        ));
        Err(untrusted())
    }
}

/// Whether a caller proved that this command comes from the injected page script.
///
/// App pages are trusted as before. A page has to carry a proof signed for exactly this
/// command and for the arguments the backend is about to act on (`gesture.rs`): only the
/// injected script can make one, and only for input a person gave it. A page that calls the
/// command itself, or that changes what a signed request asks for, gets this answer.
pub(crate) fn proved(
    webview: &tauri::Webview,
    proof: Option<&crate::gesture::Proof>,
    command: &str,
    bind: &str,
) -> bool {
    trusted(webview)
        || proof.is_some_and(|proof| crate::gesture::verify(proof, command, bind).is_ok())
}

/// What a page is told when it asks for something only a person's input may ask for.
pub(crate) fn unproved(webview: &tauri::Webview, command: &str) -> AppError {
    crate::logging::warn(&format!(
        "{command} without a proof from {}",
        webview.label()
    ));
    AppError::new("untrusted", "this command needs a gesture made by a person")
}

/// Cuts a string to `max` bytes without splitting a character.
pub(crate) fn clip(text: &mut String, max: usize) {
    if text.len() <= max {
        return;
    }
    let mut end = max;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
}

/// The window the user is working in; falls back to the primary one.
pub fn focused_window(app: &AppHandle) -> Option<tauri::Window> {
    app.windows()
        .into_values()
        .find(|win| win.is_focused().unwrap_or(false))
        .or_else(|| app.get_window("w1"))
}

/// Nothing the strip can plausibly be; outside this a report is a page still laying out.
pub const MIN_CHROME_H: f64 = 48.0;
pub const MAX_CHROME_H: f64 = 240.0;

/// Height of the chrome strip, as the strip measured itself.
///
/// The measurement wins; the constant plus the bookmarks row is only what to use before the
/// page has said anything, and if what it says is nonsense.
///
/// The value is fractional on a scaled display, which is the point: `chrome_fit` keeps a
/// tenth of a pixel so a strip that measures 70.4 does not get remembered as 70. Anything
/// that puts this into a webview's bounds has to round it first - see
/// `crate::window::chrome_height_px`.
pub fn chrome_height(app: &AppHandle) -> f64 {
    match app.try_state::<AppState>() {
        Some(state) => {
            let settings = state.settings.read();
            if (MIN_CHROME_H..=MAX_CHROME_H).contains(&settings.chrome_height) {
                return settings.chrome_height;
            }
            crate::window::CHROME_H
                + if settings.bookmark_bar_mode != "never" {
                    30.0
                } else {
                    0.0
                }
        }
        None => crate::window::CHROME_H,
    }
}

fn window_of(window: &tauri::Window) -> tauri::Window {
    window.clone()
}

/// Webview labels carry the window they belong to: "w1-tab-3".
pub fn tab_label(window: &str, index: usize) -> String {
    format!("{window}-tab-{index}")
}

pub fn window_of_tab(id: &str) -> &str {
    id.split("-tab-").next().unwrap_or("w1")
}

#[derive(Clone, Serialize)]
pub struct TabMeta {
    id: String,
    url: String,
    title: String,
    alive: bool,
    incognito: bool,
    pinned: bool,
    icon: Option<String>,
    loading: bool,
    /// From the audio poller's cache, so drawing the strip costs no COM calls.
    playing: bool,
    muted: bool,
}

#[derive(Clone, Serialize)]
pub struct LoadingPayload {
    pub id: String,
    pub loading: bool,
}

#[derive(Clone, Serialize)]
pub struct IconPayload {
    pub id: String,
    pub icon: Option<String>,
}

#[derive(Clone, Serialize)]
pub struct UrlPayload {
    pub id: String,
    pub url: String,
}

#[derive(Clone, Serialize)]
pub struct TabList {
    /// The window this list belongs to. Events reach every window, so the page has to
    /// check this before drawing a list that is not its own.
    window: String,
    tabs: Vec<TabMeta>,
    selected: Option<String>,
    groups: Vec<TabGroup>,
}

fn snapshot(core: &Core, label: &str) -> TabList {
    TabList {
        window: label.to_string(),
        tabs: core
            .tabs
            .iter()
            .map(|tab| {
                let audio = crate::audio::cached(&tab.id);
                TabMeta {
                    id: tab.id.clone(),
                    url: tab.url.clone(),
                    title: tab.title.clone(),
                    alive: tab.alive,
                    incognito: tab.incognito,
                    pinned: tab.pinned,
                    icon: tab.icon.clone(),
                    loading: tab.loading,
                    playing: audio.map(|state| state.playing).unwrap_or(false),
                    muted: audio.map(|state| state.muted).unwrap_or(false),
                }
            })
            .collect(),
        selected: core.selected.clone(),
        groups: core.groups.clone(),
    }
}

/// Tell the chrome UI to rebuild the tab strip.
pub(crate) fn emit_tabs(app: &AppHandle, label: &str) {
    let state = app.state::<AppState>();
    let list = {
        let core = state.read_core(label);
        snapshot(&core, label)
    };
    let json = serde_json::to_string(&list).unwrap_or_else(|_| "{}".into());
    let _ = app.emit_to(label, "tabs:changed", list);
    if let Some(side) = app.get_webview(&format!("{label}-side")) {
        let _ = side.eval(format!(
            "window.__mixSidebarTabs && window.__mixSidebarTabs({json})"
        ));
    }
}

fn window_geometry(app: &AppHandle, label: &str) -> Option<crate::session::WindowGeometry> {
    let win = app.get_window(label)?;
    let size = win.inner_size().ok()?;
    // The chrome webview carries platform queries to the GTK main thread on Linux; off
    // Linux the position is tao's own. A desktop that does not report positions (Wayland)
    // yields none, which is saved as (0, 0) and treated as "no saved position" on restore.
    let chrome = app.get_webview(&format!("{label}-chrome"));
    let (x, y) = crate::platform::window_position(chrome.as_ref(), &win).unwrap_or((0, 0));
    let maximized = chrome
        .as_ref()
        .and_then(|webview| crate::platform::is_maximized(webview, &win).ok())
        .unwrap_or_else(|| win.is_maximized().unwrap_or(false));
    Some(crate::session::WindowGeometry {
        x,
        y,
        width: size.width,
        height: size.height,
        maximized,
    })
}

/// Writes every window to session.json.
pub(crate) fn save_sessions(app: &AppHandle) {
    // A window that runs as its own process must not rewrite the session of the window
    // that spawned it: two writers would keep replacing each other's file. It records
    // its own state only when it closes (finalize_session).
    if crate::paths::instance_mode() {
        return;
    }
    write_session(app, 0)
}

/// Records this process's last state with a timestamp, so the next launch can restore
/// whichever window was closed last.
///
/// History is flushed here too. It is written on a quiet-period timer, and until now only the
/// two menu commands that quit or restart called the flush by hand - so the ordinary exits
/// (closing the window to the tray, the tray's own Quit) dropped whatever had been visited in
/// the last quiet period. `RunEvent::Exit` is the one place every exit passes through, which is
/// why the flush belongs here rather than at each caller.
pub(crate) fn finalize_session(app: &AppHandle) {
    write_session(app, crate::library::now_ms());
    flush_history(app);
}

fn write_session(app: &AppHandle, closed_at: u64) {
    let state = app.state::<AppState>();

    // The geometry of a window is asked for on the main thread, so the tab state has to
    // be copied out first: waiting for the event loop while holding this lock is what
    // deadlocks against relayout.
    let mut snapshots: Vec<(
        String,
        Vec<crate::session::SessionTab>,
        usize,
        Vec<crate::session::SessionGroup>,
    )> = Vec::new();
    for (label, core) in state.cores.read().iter() {
        // The Gecko view is saved too, marked so that restoring brings the view back instead
        // of opening its address in a webview. Its page is a runtime that starts again on the
        // address it was showing.
        let kept: Vec<&Tab> = core.tabs.iter().filter(|tab| !tab.incognito).collect();
        let tabs: Vec<crate::session::SessionTab> = kept
            .iter()
            .map(|tab| crate::session::SessionTab::Full {
                url: tab.url.clone(),
                scroll: tab.scroll,
                pinned: tab.pinned,
                gecko: crate::gecko::is_tab(&tab.id),
            })
            .collect();
        if tabs.is_empty() {
            continue;
        }
        // An index into what is saved, which is what is restored.
        let selected = core
            .selected
            .as_ref()
            .and_then(|id| kept.iter().position(|tab| &tab.id == id))
            .unwrap_or(0);
        let groups: Vec<crate::session::SessionGroup> = core
            .groups
            .iter()
            .filter_map(|group| {
                let members: Vec<usize> = group
                    .members
                    .iter()
                    .filter_map(|member| kept.iter().position(|tab| &tab.id == member))
                    .collect();
                if members.is_empty() {
                    return None;
                }
                Some(crate::session::SessionGroup {
                    name: group.name.clone(),
                    color: group.color.clone(),
                    collapsed: group.collapsed,
                    members,
                })
            })
            .collect();
        snapshots.push((label.clone(), tabs, selected, groups));
    }
    // A hash map has no order. The window the user was last in goes first, so the one
    // that gets restored is the one they were working in.
    let focused = state.windows.focused.read().clone();
    snapshots.sort_by_key(|(label, ..)| match &focused {
        Some(active) if active == label => (0, label.clone()),
        _ if label == crate::window::PRIMARY => (1, label.clone()),
        _ => (2, label.clone()),
    });

    let mut windows: Vec<crate::session::WindowSession> = snapshots
        .into_iter()
        .map(
            |(label, tabs, selected, groups)| crate::session::WindowSession {
                tabs,
                selected,
                window: window_geometry(app, &label),
                groups,
            },
        )
        .collect();
    // A window dragged out of the browser is its own process, and the file it leaves behind
    // is then the newest one: with only its own windows in it, the next launch restored the
    // dragged-out window and dropped every window the main process still had. The main
    // process's last saved session goes in front of it.
    if closed_at > 0 && crate::paths::instance_mode() {
        if let Some(main) = crate::session::Session::load(&state.dirs.session_file) {
            windows.splice(0..0, main.windows);
        }
    }

    let session = crate::session::Session {
        schema_version: crate::session::SCHEMA,
        windows,
    };
    if closed_at > 0 {
        let path = state
            .dirs
            .user_data
            .join(format!("session-{}.json", std::process::id()));
        if let Err(err) = session.save_closed(&path, closed_at) {
            crate::logging::warn(&format!("final session save failed: {err}"));
        }
        return;
    }
    if let Err(err) = session.save(&state.dirs.session_file) {
        crate::logging::warn(&format!("session save failed: {err}"));
    }
}

pub(crate) fn selected_label(state: &AppState, window: &tauri::Window) -> String {
    state
        .read_core(window.label())
        .selected
        .clone()
        .unwrap_or_default()
}

/// The tab a page-level action acts on.
///
/// A page's actions are about the page: the tab the caller is in, which for a key press is
/// the tab on screen. A page in a background tab used to reach the tab the reader was looking
/// at - reload it, close it, copy its address, bookmark it - without anyone touching anything
/// there. The chrome strip and the menus are about the window, so they keep acting on the
/// selected tab. None means there is nothing to act on.
pub(crate) fn target_tab(
    state: &AppState,
    window: &tauri::Window,
    webview: &tauri::Webview,
) -> Option<String> {
    if trusted(webview) {
        let selected = selected_label(state, window);
        return (!selected.is_empty()).then_some(selected);
    }
    let label = webview.label();
    let core = state.try_read_core(window.label())?;
    core.tabs
        .iter()
        .any(|tab| tab.id == label)
        .then(|| label.to_string())
}

/// Ctrl+Tab follows the recency list, so it jumps to the last used tab.
fn next_by_recency(mru: &[String], delta: isize) -> Option<String> {
    if mru.len() < 2 {
        return None;
    }
    if delta >= 0 {
        Some(mru[1].clone())
    } else {
        Some(mru[mru.len() - 1].clone())
    }
}

fn touch_mru(mru: &mut Vec<String>, id: &str) {
    mru.retain(|entry| entry != id);
    mru.insert(0, id.to_string());
}

impl Core {
    /// Records that the reader is now working in `id`.
    ///
    /// One entry point on purpose. This used to be two separate facts that drifted apart:
    /// `mru` was updated when a tab was selected, while `last_active` was written once when
    /// the tab was created and never again - so "suspend the least recently used" was in
    /// practice "suspend the tab that was opened first". Anything that counts as using a tab
    /// has to come through here, and `tick` is what makes the order meaningful.
    pub fn touch(&mut self, id: &str) {
        self.tick += 1;
        touch_mru(&mut self.mru, id);
        if let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == id) {
            tab.last_active = self.tick;
        }
    }

    /// The live background tabs that may be dropped, the one used longest ago first.
    ///
    /// `keep` is the tab on screen, which is never a candidate; `allowed` says whether a
    /// candidate may be dropped at all (the keep-alive hosts are not). The whole order is
    /// returned rather than just the first, because the caller still has to ask each one
    /// whether it is playing audio before it can take it - and the answer to that is a COM
    /// call, which cannot be made from inside this borrow.
    ///
    /// Kept next to `touch` because the two are one subject: this lists the tabs the reader
    /// has left alone longest, and it can only do that if `touch` is what says they used one.
    pub fn suspension_candidates<'a>(
        &'a self,
        keep: Option<&str>,
        allowed: impl Fn(&Tab) -> bool,
    ) -> Vec<&'a Tab> {
        let mut ordered: Vec<&Tab> = self
            .tabs
            .iter()
            .filter(|tab| tab.alive && Some(tab.id.as_str()) != keep)
            .filter(|tab| allowed(tab))
            .collect();
        ordered.sort_by_key(|tab| tab.last_active);
        ordered
    }
}

async fn cycle_tab(app: &AppHandle, window: &tauri::Window, delta: isize) {
    let next = {
        let state = app.state::<AppState>();
        let core = state.read_core(window.label());
        next_by_recency(&core.mru, delta)
    };

    if let Some(id) = next {
        let state = app.state::<AppState>();
        let _ = tab_select(app.clone(), window.clone(), state, id).await;
    }
}

/// Whether this failure is a new one for this tab, recording it when it is.
///
/// Split out so the rule can be tested without an app handle, because it is the whole of the
/// decision: the same address failing twice in a row is the fallback poll asking again, and must
/// not repaint the page every second. A *new attempt* clears the record first - see
/// `tab_navigate` - which is what makes a second failure after "Try again" show the page again.
fn take_error_slot(nav: &mut Nav, id: &str, failed_url: &str) -> bool {
    if nav.error_shown.get(id).map(String::as_str) == Some(failed_url) {
        return false;
    }
    nav.error_shown
        .insert(id.to_string(), failed_url.to_string());
    true
}

/// Replaces WebView2's error page with ours; returns the url it replaced.
pub fn show_error_page(app: &AppHandle, id: &str, failed_url: &str) -> Option<String> {
    let state = app.try_state::<AppState>()?;
    if !take_error_slot(&mut state.nav.write(), id, failed_url) {
        return None;
    }

    let base = state.nav.read().app_base.clone();
    if base.is_empty() {
        return None;
    }
    let webview = app.get_webview(id)?;
    let page = format!(
        "{base}error.html#{}",
        crate::permissions::encode(failed_url)
    );
    if let Ok(url) = tauri::Url::parse(&page) {
        let _ = webview.navigate(url);
        crate::logging::info(&format!("error page for {failed_url}"));
        return Some(failed_url.to_string());
    }
    None
}
#[cfg(test)]
mod lock_order_tests {
    /// Cores come before settings, everywhere.
    ///
    /// `tab_new` holds a window's cores and then reads settings. `tab_close` read settings
    /// first and then took the window's cores, which is the other half of a deadlock: opening
    /// and closing a tab at the same moment could leave each waiting for what the other held,
    /// and parking_lot has no detection to break the tie. A settings guard whose block also
    /// takes a core lock is that order, so the sources are walked for it.
    #[test]
    fn nothing_takes_a_core_lock_while_it_holds_settings() {
        fn rust_files(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
            let Ok(entries) = std::fs::read_dir(dir) else {
                return;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    rust_files(&path, out);
                } else if path.extension().is_some_and(|ext| ext == "rs") {
                    out.push(path);
                }
            }
        }

        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        rust_files(&root, &mut files);
        assert!(
            files.len() > 20,
            "the sources were not found under {}",
            root.display()
        );

        let mut guards = 0;
        for path in files {
            let Ok(source) = std::fs::read_to_string(&path) else {
                continue;
            };
            let lines: Vec<&str> = source.lines().collect();
            for (start, line) in lines.iter().enumerate() {
                let trimmed = line.trim();
                let holds = trimmed.starts_with("let ")
                    && trimmed.contains(".settings.")
                    && (trimmed.ends_with(".read();") || trimmed.ends_with(".write();"));
                if !holds {
                    continue;
                }
                guards += 1;
                // The guard lives until the block it was taken in closes.
                let mut depth = 0i32;
                for (offset, text) in lines[start..].iter().enumerate() {
                    depth += text.matches('{').count() as i32 - text.matches('}').count() as i32;
                    if depth < 0 {
                        break;
                    }
                    let takes_cores = text.contains("read_core(")
                        || text.contains("write_core(")
                        || text.contains("selected_label(");
                    if offset > 0 && takes_cores {
                        panic!(
                            "{}:{}: a core lock is taken while the settings guard from line {} is held\n{text}",
                            path.display(),
                            start + offset + 1,
                            start + 1
                        );
                    }
                }
            }
        }
        assert!(
            guards >= 10,
            "expected to find the settings guards in the sources, found {guards}"
        );
    }
}

#[cfg(test)]
mod trusted_caller_tests {
    use super::*;

    #[test]
    fn app_pages_are_trusted() {
        assert!(trusted_url("http://tauri.localhost/index.html"));
        assert!(trusted_url("http://tauri.localhost/pages/settings.html"));
        assert!(trusted_url("https://tauri.localhost/overlay.html#app_menu"));
        assert!(trusted_url("tauri://localhost/index.html"));
        assert!(trusted_url("about:blank"));
    }

    #[test]
    fn remote_pages_are_not_trusted() {
        assert!(!trusted_url("https://example.com/"));
        assert!(!trusted_url("http://example.com/tauri.localhost"));
        assert!(!trusted_url("https://tauri.localhost.evil.test/"));
        assert!(!trusted_url(
            "https://user@evil.test/?x=http://tauri.localhost"
        ));
        assert!(!trusted_url("data:text/html,<p>hi</p>"));
        assert!(!trusted_url(
            "file:///C:/Windows/System32/drivers/etc/hosts"
        ));
        assert!(!trusted_url(""));
    }
}

#[cfg(test)]
mod bundled_page_tests {
    use super::*;

    #[test]
    fn bundled_pages_use_the_origin_this_platform_serves_them_from() {
        assert_eq!(
            app_page("settings"),
            format!("{APP_ORIGIN}/pages/settings.html")
        );
        #[cfg(windows)]
        assert!(app_page("newtab").starts_with("http://tauri.localhost/"));
        #[cfg(not(windows))]
        assert!(app_page("newtab").starts_with("tauri://localhost/"));
    }

    #[test]
    fn the_app_base_keeps_the_scheme_and_the_host_of_a_bundled_page() {
        let windows = tauri::Url::parse("http://tauri.localhost/index.html").unwrap();
        assert_eq!(
            origin_of(&windows).as_deref(),
            Some("http://tauri.localhost/")
        );
        let linux = tauri::Url::parse("tauri://localhost/pages/newtab.html").unwrap();
        assert_eq!(origin_of(&linux).as_deref(), Some("tauri://localhost/"));
        let dev = tauri::Url::parse("http://localhost:1420/").unwrap();
        assert_eq!(origin_of(&dev).as_deref(), Some("http://localhost:1420/"));
        assert_eq!(origin_of(&tauri::Url::parse("about:blank").unwrap()), None);
    }
}

#[cfg(test)]
mod tab_order_tests {
    use super::*;

    fn tab(id: &str) -> Tab {
        Tab {
            id: id.to_string(),
            url: "https://a.test".into(),
            title: id.to_string(),
            zoom: 1.0,
            pinned: false,
            incognito: false,
            icon: None,
            loading: false,
            scroll: 0.0,
            scroll_url: String::new(),
            alive: true,
            last_active: 0,
        }
    }

    fn ids(tabs: &[Tab]) -> Vec<&str> {
        tabs.iter().map(|tab| tab.id.as_str()).collect()
    }

    #[test]
    fn reordering_moves_a_tab() {
        let mut tabs = vec![tab("a"), tab("b"), tab("c")];
        assert!(move_tab(&mut tabs, "c", 0));
        assert_eq!(ids(&tabs), vec!["c", "a", "b"]);
    }

    #[test]
    fn moving_past_the_end_lands_last() {
        let mut tabs = vec![tab("a"), tab("b"), tab("c")];
        assert!(move_tab(&mut tabs, "a", 99));
        assert_eq!(ids(&tabs), vec!["b", "c", "a"]);
    }

    #[test]
    fn unknown_id_or_same_index_is_a_no_op() {
        let mut tabs = vec![tab("a"), tab("b")];
        assert!(!move_tab(&mut tabs, "zzz", 0));
        assert!(!move_tab(&mut tabs, "a", 0));
        assert_eq!(ids(&tabs), vec!["a", "b"]);
    }

    fn pinned_tab(id: &str) -> Tab {
        Tab {
            pinned: true,
            ..tab(id)
        }
    }

    #[test]
    fn a_pinned_tab_cannot_be_dragged_out_of_the_pinned_front() {
        let mut tabs = vec![pinned_tab("a"), tab("b"), tab("c")];
        // Nothing to do: the target is past the pinned section, and the only legal slot
        // left for a pinned tab is where it already is.
        assert!(!move_tab(&mut tabs, "a", 2));
        assert_eq!(ids(&tabs), vec!["a", "b", "c"]);
    }

    #[test]
    fn an_unpinned_tab_cannot_be_dropped_ahead_of_the_pinned_ones() {
        let mut tabs = vec![pinned_tab("a"), tab("b"), tab("c")];
        assert!(move_tab(&mut tabs, "c", 0));
        assert_eq!(ids(&tabs), vec!["a", "c", "b"]);
    }

    #[test]
    fn pinned_tabs_reorder_among_themselves() {
        let mut tabs = vec![pinned_tab("a"), pinned_tab("b"), tab("c")];
        assert!(move_tab(&mut tabs, "b", 0));
        assert_eq!(ids(&tabs), vec!["b", "a", "c"]);
    }
}

#[cfg(test)]
mod recency_tests {
    use super::*;

    fn list(ids: &[&str]) -> Vec<String> {
        ids.iter().map(|id| id.to_string()).collect()
    }

    /// A live tab with nothing but the fields the ordering looks at.
    fn tab(id: &str) -> Tab {
        Tab {
            id: id.to_string(),
            url: format!("https://{id}.test/"),
            title: id.to_string(),
            zoom: 1.0,
            pinned: false,
            incognito: false,
            icon: None,
            loading: false,
            scroll: 0.0,
            scroll_url: String::new(),
            alive: true,
            last_active: 0,
        }
    }

    #[test]
    fn recency_jumps_to_the_last_used_tab() {
        let mru = list(&["c", "a", "b"]);
        assert_eq!(next_by_recency(&mru, 1), Some("a".to_string()));
        assert_eq!(next_by_recency(&mru, -1), Some("b".to_string()));
    }

    #[test]
    fn a_single_tab_has_nowhere_to_go() {
        assert_eq!(next_by_recency(&list(&["a"]), 1), None);
    }

    #[test]
    fn touching_moves_an_id_to_the_front() {
        let mut mru = list(&["a", "b", "c"]);
        touch_mru(&mut mru, "c");
        assert_eq!(mru, list(&["c", "a", "b"]));
        touch_mru(&mut mru, "d");
        assert_eq!(mru, list(&["d", "c", "a", "b"]));
    }

    /// A window whose tabs are all live, built with `touch` in the order given.
    fn core_with_use_order(order: &[&str]) -> Core {
        let mut core = Core::default();
        for id in order {
            core.tabs.push(tab(id));
        }
        for id in order {
            core.touch(id);
        }
        core
    }

    #[test]
    fn using_a_tab_moves_it_out_of_the_suspension_queue() {
        // The regression: `last_active` was stamped once when the tab was created, so the
        // victim was the tab opened first rather than the one the reader had abandoned.
        // a, b and c were opened in that order and the reader is now working in a, so b -
        // not a and not c - is the one that has gone longest without being looked at.
        let mut core = core_with_use_order(&["a", "b", "c"]);
        core.touch("a");
        core.selected = Some("a".to_string());
        let order: Vec<&str> = core
            .suspension_candidates(core.selected.as_deref(), |_| true)
            .iter()
            .map(|tab| tab.id.as_str())
            .collect();
        assert_eq!(order, vec!["b", "c"]);

        // Reading c as well makes it the freshest, and b is still the oldest.
        core.touch("c");
        let order: Vec<&str> = core
            .suspension_candidates(core.selected.as_deref(), |_| true)
            .iter()
            .map(|tab| tab.id.as_str())
            .collect();
        assert_eq!(order, vec!["b", "c"]);
    }

    #[test]
    fn the_tab_on_screen_is_never_the_victim() {
        let mut core = core_with_use_order(&["a", "b"]);
        // a is the least recently used by construction, but it is on screen.
        core.selected = Some("a".to_string());
        let order: Vec<&str> = core
            .suspension_candidates(Some("a"), |_| true)
            .iter()
            .map(|tab| tab.id.as_str())
            .collect();
        assert_eq!(order, vec!["b"]);
    }

    #[test]
    fn a_tab_the_reader_asked_to_keep_is_not_a_candidate() {
        let mut core = core_with_use_order(&["a", "b", "c"]);
        core.selected = Some("c".to_string());
        // b is next in line, but the caller says b is on the keep-alive list.
        let order: Vec<&str> = core
            .suspension_candidates(Some("c"), |tab| tab.id != "b")
            .iter()
            .map(|tab| tab.id.as_str())
            .collect();
        assert_eq!(order, vec!["a"]);
    }

    #[test]
    fn a_suspended_tab_is_not_a_candidate_again() {
        // Otherwise the loop would pick the same tab forever: it is already not alive.
        let mut core = core_with_use_order(&["a", "b"]);
        core.tabs[0].alive = false;
        core.selected = Some("b".to_string());
        let order: Vec<&str> = core
            .suspension_candidates(Some("b"), |_| true)
            .iter()
            .map(|tab| tab.id.as_str())
            .collect();
        assert!(order.is_empty());
    }
}

#[cfg(test)]
mod error_page_tests {
    use super::{take_error_slot, Nav};

    fn nav() -> Nav {
        Nav {
            pending: std::collections::HashMap::new(),
            error_shown: std::collections::HashMap::new(),
            reachability: Default::default(),
            app_base: String::new(),
        }
    }

    #[test]
    fn the_same_failure_is_not_painted_twice_in_a_row() {
        // The fallback poll asks once a second. Repainting on every ask would restart the page
        // under the reader, so the second identical failure is ignored.
        let mut nav = nav();
        assert!(take_error_slot(&mut nav, "w1-tab-1", "https://a.test/"));
        assert!(!take_error_slot(&mut nav, "w1-tab-1", "https://a.test/"));
        // A different address is a different failure.
        assert!(take_error_slot(&mut nav, "w1-tab-1", "https://b.test/"));
        // And so is the same address in another tab.
        assert!(take_error_slot(&mut nav, "w1-tab-2", "https://b.test/"));
    }

    #[test]
    fn clearing_the_slot_lets_the_same_address_be_tried_again() {
        // What `tab_navigate` does at the start of every attempt. Without it, pressing "Try
        // again" on the error page and failing again showed no error page at all - measured,
        // the second failure logged `unreachable` with no `error page for` after it.
        let mut nav = nav();
        assert!(take_error_slot(&mut nav, "w1-tab-1", "https://a.test/"));
        nav.error_shown.remove("w1-tab-1");
        assert!(
            take_error_slot(&mut nav, "w1-tab-1", "https://a.test/"),
            "a new attempt may show the page again"
        );
    }
}
