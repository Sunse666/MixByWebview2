//! The Gecko view: a tab of the main window whose content is the window of a Firefox ESR
//! runtime instead of a webview.
//!
//! Only app pages may ask for it, and only the main window has it: a second window would
//! want a second host, and one profile can only be open once. Everything else about the tab
//! is what a tab's is - it is selected, navigated and closed through the tab commands, which
//! route here when the id is this tab's.

use super::*;

fn gecko(error: String) -> AppError {
    AppError::new("gecko", error)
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

/// Opens the Gecko view in the main window, or brings it to the front when it is open.
///
/// The tab goes in first, so the strip shows it while the runtime starts (about a second);
/// a runtime that does not come up takes the tab back out again.
pub(crate) fn open_view(app: &AppHandle, label: &str, home: Option<&str>) -> Result<(), String> {
    if label != crate::window::PRIMARY {
        return Err("the Gecko view lives in the main window".to_string());
    }
    let state = app.state::<AppState>();
    // Settings come before the cores: the other order is the half of a deadlock with
    // `tab_new`, which holds a core and then reads the settings.
    let home = home
        .map(str::trim)
        .filter(|url| !url.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| start_page(&state.settings.read()));
    let id = crate::gecko::tab_id(label);
    let previous = {
        let mut core = state.write_core(label);
        if !core.tabs.iter().any(|tab| tab.id == id) {
            core.tabs.push(Tab {
                id: id.clone(),
                url: home.clone(),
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
        }
        let previous = core.selected.replace(id.clone());
        core.touch(&id);
        previous
    };
    emit_tabs(app, label);
    if let Err(err) = crate::gecko::open(app, label, Some(&home)) {
        let mut core = state.write_core(label);
        core.tabs.retain(|tab| tab.id != id);
        core.mru.retain(|entry| entry != &id);
        if core.selected.as_deref() == Some(id.as_str()) {
            core.selected = previous
                .filter(|previous| core.tabs.iter().any(|tab| &tab.id == previous))
                .or_else(|| core.tabs.last().map(|tab| tab.id.clone()));
        }
        drop(core);
        emit_tabs(app, label);
        return Err(err);
    }
    sync_visibility(app, label);
    emit_tabs(app, label);
    crate::logging::info(&format!("gecko: view opened on {home}"));
    Ok(())
}

/// Opens the Gecko view, or brings it to the front when it is open. An address loads right
/// away; without one the view opens on the page a new tab would use.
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

/// Puts what the host reported into the Gecko tab and tells the strip, so the tab shows the
/// address and title of the page that is really on screen.
///
/// Runs on the thread the channel answers on, and the lock is not held while the strip is
/// told: `emit_tabs` reads the cores itself.
pub(crate) fn apply_status(app: &AppHandle, status: &crate::gecko::Status) {
    // Before its first page the host has no address to report, and the tab keeps the one it
    // was opened with.
    if status.url.is_empty() {
        return;
    }
    let state = app.state::<AppState>();
    let label = crate::window::PRIMARY;
    let id = crate::gecko::tab_id(label);
    let changed = {
        let Some(mut core) = state.try_write_core(label) else {
            return;
        };
        let Some(tab) = core.tabs.iter_mut().find(|tab| tab.id == id) else {
            return;
        };
        let changed =
            tab.url != status.url || tab.title != status.title || tab.loading != status.loading;
        tab.url = status.url.clone();
        tab.title = status.title.clone();
        tab.loading = status.loading;
        changed
    };
    if changed {
        emit_tabs(app, label);
    }
}

/// Closes the Gecko tab when its view is gone for good: the runtime was closed by hand, or
/// the channel broke. A row with nothing behind it could only be a tab that never loads.
pub(crate) fn close_tab(app: &AppHandle) {
    let Some(window) = app.get_window(crate::window::PRIMARY) else {
        return;
    };
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let state = app.state::<AppState>();
        let id = crate::gecko::tab_id(crate::window::PRIMARY);
        if let Err(err) = tab_close(app.clone(), window, state, id, None).await {
            crate::logging::warn(&format!("gecko: closing the tab failed: {err:?}"));
        }
    });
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
    fn only_the_gecko_tab_is_the_gecko_tab() {
        let id = crate::gecko::tab_id("w2");
        assert_eq!(id, "w2-tab-gecko");
        assert_eq!(window_of_tab(&id), "w2");
        assert!(crate::gecko::is_tab(&id));
        assert!(!crate::gecko::is_tab("w1-tab-0"));
        assert!(!crate::gecko::is_tab("w1-tab-gecko-2"));
    }

    #[test]
    fn an_action_the_host_does_not_know_is_refused() {
        let err = nav("up").unwrap_err();
        assert_eq!(err.code, "bad_nav");
        assert_eq!(err.message, "up");
    }
}
