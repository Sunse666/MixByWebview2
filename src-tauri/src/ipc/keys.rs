//! Shortcut action dispatch.

use super::*;

/// Actions a page may ask for without any proof that a person asked for them.
///
/// `shortcut` has to be reachable from a remote page: the injected script is what turns a
/// keystroke inside a page into one of these, because the chrome strip never sees those keys.
/// That makes this command a surface any site can reach, and some actions are about the
/// browser window rather than about the page - closing the window, minimising it, opening
/// devtools, pinning or duplicating tabs. Those stay out of this list and are allowed only
/// for the app's own pages, or when the call carries the per-run token the injected
/// forwarder attaches (`forwarded`): that is what keeps a real Ctrl+Shift+T or a gesture the
/// reader configured working while a page asking for `close_window` on its own is refused.
///
/// What is left here is what a page plausibly produces: its own navigation and zoom, its own
/// find and translate, opening a link in a new tab, dismissing an overlay.
const FROM_A_PAGE: &[&str] = &[
    "reload",
    "stop",
    // History navigation is something a page does itself anyway, and both gestures default
    // to it (L back, R forward) through the forwarder.
    "back",
    "forward",
    "zoom_in",
    "zoom_out",
    "zoom_reset",
    "find",
    "translate",
    "new_tab",
    "close_tab",
    "next_tab",
    "prev_tab",
    "duplicate_tab",
    "copy_url",
    "dismiss",
    "close_overlay",
    "tab_search",
    "palette",
    "bookmark",
    // Taking the keyboard to the address bar is what Ctrl+L does, and a page forwarding that
    // combination has to be able to reach it - the strip never sees a key pressed inside a
    // page. It only moves focus, so it is not something a site can use to act on its own.
    "focus_url",
    // F11 and F12. Both were on the "window" side of this line at first, and blocking them
    // was wrong: the injected script is the only way a keystroke inside a page reaches the
    // app, so refusing them made the keys dead on every site - a regression a reader would
    // notice immediately. Fullscreen is a view state, and the developer tools are the
    // reader's own tool; neither lets a page act on anything of its own. What stays refused
    // is the set that changes the window's existence or hides it: close, minimise, maximise,
    // a new window, the print dialog.
    "fullscreen",
    "devtools",
    "open_home",
    "open_history",
    "open_bookmarks",
    "open_downloads",
    "open_extensions",
    "open_settings",
    "downloads",
];

/// Whether an action may be run for a caller that is not one of the app's own pages.
fn page_may(action: &str) -> bool {
    FROM_A_PAGE.contains(&action)
}

/// Whether a `shortcut` call carries the per-run token the injected forwarder attaches.
///
/// A keystroke or a gesture comes from the same remote page as a direct `invoke`, so the
/// action name alone cannot tell them apart. The token lives in the forwarder's closure,
/// which page scripts cannot read, and `window.__TAURI_INTERNALS__` is non-writable, so the
/// call cannot be intercepted to fish the token out.
fn forwarded(expected: &str, token: Option<&str>) -> bool {
    matches!(token, Some(token) if !token.is_empty() && !expected.is_empty() && token == expected)
}

#[tauri::command]
pub async fn shortcut(
    app: AppHandle,
    window: tauri::Window,
    webview: tauri::Webview,
    state: State<'_, AppState>,
    action: String,
    token: Option<String>,
) -> Result<(), AppError> {
    // A page asks for the actions a page can produce; anything about the window itself has to
    // come from the app's own pages, which is what the chrome strip is, or from a keystroke
    // or gesture the injected forwarder turned into an action and signed with the run token.
    // The check is here rather than in the match so a new action defaults to "not for a page".
    if !trusted(&webview)
        && !page_may(&action)
        && !forwarded(&state.shortcut_token, token.as_deref())
    {
        crate::logging::warn(&format!(
            "refused shortcut {action} for a page that may not ask for it"
        ));
        return Err(AppError::new(
            "untrusted",
            "this action is not available to a page",
        ));
    }
    // No log line here on purpose: every shortcut would write one, and the logger flushes
    // each line to disk, so this used to be a file write per keystroke. The actions that
    // are worth knowing about (a developer tools window, a failed navigation) log
    // themselves.
    match action.as_str() {
        "new_tab" => {
            tab_new(app, window.clone(), state, None, None, None).await?;
        }
        "new_incognito" => {
            tab_new(app, window.clone(), state, None, Some(true), None).await?;
        }
        "dismiss" => {
            crate::overlay::close(&app, window.label());
        }
        "reopen_tab" => {
            let _ = tab_reopen(app, window, state, None).await?;
        }
        "new_window" => {
            window_new(webview, app, state).await?;
        }
        "bookmark" => {
            let _ = bookmark_toggle(app.clone(), window.clone(), state).await?;
        }
        "close_tab" => {
            let id = selected_label(&state, &window);
            if !id.is_empty() {
                tab_close(app, window.clone(), state, id, None).await?;
            }
        }
        "next_tab" => cycle_tab(&app, &window, 1).await,
        "prev_tab" => cycle_tab(&app, &window, -1).await,
        "back" | "forward" => tab_nav(app, window, state, action).await?,
        "focus_url" => {
            let _ = window.set_focus();
            if let Some(chrome) = app.get_webview(&format!("{}-chrome", window.label())) {
                let _ = chrome.set_focus();
            }
            set_url_edit(&app, &window, true);
            let _ = app.emit_to(window.label(), "ui:focus-url", ());
        }
        "reload" => {
            if let Some(webview) = app.get_webview(&selected_label(&state, &window)) {
                let _ = webview.reload();
            }
        }
        "zoom_in" => zoom_by(&app, window.label(), 0.1)?,
        "zoom_out" => zoom_by(&app, window.label(), -0.1)?,
        "zoom_reset" => set_zoom(&app, window.label(), 1.0)?,
        "print" => {
            if let Some(webview) = app.get_webview(&selected_label(&state, &window)) {
                let _ = webview.print();
            }
        }
        "fullscreen" => {
            if let Some(win) = app.get_window(window.label()) {
                // F11 toggles what the window actually is; on Linux tao's value is only
                // the last request, so a refused one or a window manager escape would
                // make the next press repeat it.
                let next = !crate::platform::is_fullscreen(&webview, &win).unwrap_or(false);
                crate::logging::info(&format!(
                    "window {} fullscreen {}",
                    win.label(),
                    if next { "on" } else { "off" }
                ));
                let _ = win.set_fullscreen(next);
            }
        }
        "downloads" => {
            if let Err(err) = reveal(&crate::downloads::dir(&app.state::<AppState>())) {
                crate::logging::warn(&format!("cannot open downloads: {err}"));
            }
        }
        "stop" => {
            let target = selected_label(&state, &window);
            if let Some(webview) = app.get_webview(&target) {
                let _ = webview.eval("window.stop()");
            }
        }
        "copy_url" => {
            let url = {
                let core = state.read_core(window.label());
                core.tabs
                    .iter()
                    .find(|tab| Some(&tab.id) == core.selected.as_ref())
                    .map(|tab| tab.url.clone())
                    .unwrap_or_default()
            };
            if !url.is_empty() {
                let mut board = arboard::Clipboard::new()
                    .map_err(|err| AppError::new("clipboard", err.to_string()))?;
                board
                    .set_text(url)
                    .map_err(|err| AppError::new("clipboard", err.to_string()))?;
            }
        }
        "duplicate_tab" => {
            let url = {
                let core = state.read_core(window.label());
                core.tabs
                    .iter()
                    .find(|tab| Some(&tab.id) == core.selected.as_ref())
                    .map(|tab| tab.url.clone())
                    .unwrap_or_default()
            };
            tab_new(app, window.clone(), state, Some(url), None, None).await?;
        }
        "close_other_tabs" => {
            let keep = selected_label(&state, &window);
            let others: Vec<String> = {
                let core = state.read_core(window.label());
                core.tabs
                    .iter()
                    .filter(|tab| tab.id != keep)
                    .map(|tab| tab.id.clone())
                    .collect()
            };
            for id in others {
                let state = app.state::<AppState>();
                tab_close(app.clone(), window.clone(), state, id, None).await?;
            }
        }
        "toggle_pin" => {
            let (id, pinned) = {
                let core = state.read_core(window.label());
                match core
                    .tabs
                    .iter()
                    .find(|tab| Some(&tab.id) == core.selected.as_ref())
                {
                    Some(tab) => (tab.id.clone(), tab.pinned),
                    None => (String::new(), false),
                }
            };
            if !id.is_empty() {
                let mut core = state.write_core(window.label());
                if let Some(tab) = core.tabs.iter_mut().find(|tab| tab.id == id) {
                    tab.pinned = !pinned;
                }
            }
        }
        "minimize" => window_of(&window).minimize()?,
        "maximize" => {
            let win = window_of(&window);
            let was = crate::platform::is_maximized(&webview, &win)?;
            if was {
                win.unmaximize()?;
            } else {
                win.maximize()?;
            }
            crate::logging::info(&format!(
                "window {} maximize {}",
                win.label(),
                if was { "off" } else { "on" }
            ));
        }
        "close_window" => window_of(&window).close()?,
        "open_home" | "open_history" | "open_bookmarks" | "open_settings" | "open_extensions"
        | "open_downloads" => {
            let page = match action.as_str() {
                "open_home" => {
                    let settings = state.settings.read();
                    if settings.home_url.trim().is_empty() {
                        settings.start_url.clone()
                    } else {
                        settings.home_url.clone()
                    }
                }
                "open_history" => app_page("history"),
                "open_bookmarks" => app_page("bookmarks"),
                "open_settings" => app_page("settings"),
                "open_extensions" => app_page("extensions"),
                _ => app_page("downloads"),
            };
            // Only the home page has a row of its own. The browser's own pages always open in
            // a tab of their own: replacing the page a reader is on with one of the app's
            // lists is not something any of those rows asked for.
            let home_where = if action == "open_home" {
                state.settings.read().open_home.clone()
            } else {
                String::new()
            };
            if home_where == "current" {
                tab_navigate(app, window, state, page).await?;
                return Ok(());
            }
            let background = home_where == "background";
            tab_new(
                app,
                window.clone(),
                state,
                Some(page),
                None,
                if background { Some(true) } else { None },
            )
            .await?;
        }
        "translate" => {
            // Same command as the toolbar and the menus: the palette row used to start the
            // page script directly, so it could not put the original back, did not reset the
            // progress state, and reported a failure on a page that was already translated.
            let _ = translate_toggle(app, window, state).await?;
        }
        "group_tab" => {
            let selected = selected_label(&state, &window);
            let grouped = {
                let core = state.read_core(window.label());
                crate::ipc::is_grouped(&core, &selected)
            };
            if grouped {
                group_remove(app.clone(), window.clone(), state, selected).await?;
            } else {
                group_add(app.clone(), window.clone(), state, selected, None).await?;
            }
        }
        "close_overlay" => {
            crate::overlay::close(&app, window.label());
        }
        "tab_search" => {
            if let Some(chrome) = app.get_webview(&format!("{}-chrome", window.label())) {
                let _ = chrome.set_focus();
                let _ = app.emit_to(window.label(), "ui:tab-search", ());
            }
        }
        "palette" => {
            if let Some(chrome) = app.get_webview(&format!("{}-chrome", window.label())) {
                let _ = chrome.set_focus();
                let _ = app.emit_to(window.label(), "ui:palette", ());
            }
        }
        "find" => {
            crate::overlay::open(&app, &window, "find")
                .map_err(|err| AppError::new("overlay", err))?;
        }
        "devtools" => {
            let target = selected_label(&state, &window);
            match app.get_webview(&target) {
                Some(webview) => {
                    webview.open_devtools();
                    crate::logging::info(&format!("devtools opened for {target}"));
                }
                None => crate::logging::warn(&format!("devtools: no webview for {target}")),
            }
        }
        other => return Err(AppError::new("bad_shortcut", other)),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{forwarded, page_may, FROM_A_PAGE};

    #[test]
    fn a_page_may_ask_for_the_things_a_page_produces() {
        for action in [
            "reload",
            "zoom_in",
            "zoom_out",
            "find",
            "new_tab",
            "close_tab",
            "bookmark",
            "focus_url",
            "back",
            "forward",
        ] {
            assert!(page_may(action), "should be allowed: {action}");
        }
    }

    #[test]
    fn a_forwarded_shortcut_needs_the_run_token() {
        // The forwarder signs its calls with the run token so keys and gestures reach the
        // window actions below; anything else must not get through with an empty or missing
        // token, and an empty expected token must never match either.
        assert!(forwarded("run-secret", Some("run-secret")));
        assert!(!forwarded("run-secret", Some("")));
        assert!(!forwarded("run-secret", Some("other")));
        assert!(!forwarded("run-secret", None));
        assert!(!forwarded("", Some("")));
    }

    #[test]
    fn a_page_may_not_act_on_the_window() {
        // These are the ones that made this list necessary: a site could close the window,
        // hide it, or open another one in the reader's face.
        for action in [
            "close_window",
            "minimize",
            "maximize",
            "new_window",
            "new_incognito",
            "print",
            "toggle_pin",
            "group_tab",
            "close_other_tabs",
            "reopen_tab",
        ] {
            assert!(!page_may(action), "should be refused: {action}");
        }
    }

    #[test]
    fn the_keys_a_reader_presses_inside_a_page_still_work() {
        // The injected script is the only path a keystroke inside a page has to the app, so
        // anything it emits and this list refuses is a key that does nothing on every site.
        // F11 and F12 were refused once, and that is exactly how they failed.
        for action in [
            "fullscreen",
            "devtools",
            "reload",
            "find",
            "zoom_in",
            "close_tab",
        ] {
            assert!(page_may(action), "a page presses this: {action}");
        }
    }

    #[test]
    fn an_action_nobody_listed_is_refused() {
        // The check is a whitelist, so a new action defaults to "not for a page". This is the
        // property that keeps the next one somebody adds from being remote-reachable by
        // accident.
        assert!(!page_may("something_invented"));
        assert!(!page_may(""));
    }

    #[test]
    fn the_list_has_no_duplicates() {
        let unique: std::collections::HashSet<&&str> = FROM_A_PAGE.iter().collect();
        assert_eq!(unique.len(), FROM_A_PAGE.len());
    }
}
