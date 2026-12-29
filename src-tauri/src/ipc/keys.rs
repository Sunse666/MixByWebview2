//! Shortcut action dispatch.

use super::*;

/// Actions a page may ask for without any proof that a person asked for them.
///
/// `shortcut` has to be reachable from a remote page: the injected script is what turns a
/// keystroke inside a page into one of these, because the chrome strip never sees those keys.
/// That makes this command a surface any site can reach, and some actions are about the
/// browser window rather than about the page - closing the window, minimising it, opening
/// devtools, pinning or duplicating tabs. Those stay out of this list. They run for the
/// injected forwarder only on the proof it signs for a key or gesture a person really made
/// (`gesture.rs`), which is what keeps a real Ctrl+Shift+T working while a page asking for
/// `close_window` on its own is refused.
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
    // F11 and F12 used to be here, because refusing them made the keys dead on every site.
    // A page can no longer reach them without a proof, and the forwarder signs the real key
    // press: fullscreen hides the whole window, so a site that toggles it at will is not
    // something to allow. `tabs::DEFAULT_COMBOS` is what keeps the keys working.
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

#[tauri::command]
pub async fn shortcut(
    app: AppHandle,
    window: tauri::Window,
    webview: tauri::Webview,
    state: State<'_, AppState>,
    action: Option<String>,
    combo: Option<String>,
    proof: Option<crate::gesture::Proof>,
) -> Result<(), AppError> {
    // The check is here rather than in the match so a new action defaults to "not for a page".
    let action = if trusted(&webview) {
        // The chrome strip and the app's own pages name the action they want.
        action.unwrap_or_default()
    } else if let (Some(combo), Some(proof)) = (combo.as_deref(), proof.as_ref()) {
        // The injected forwarder reports the key combination or the gesture a person made,
        // with a proof made for exactly that input. What the input means is decided here,
        // from the settings, so no map in the page can turn a key into a window action.
        crate::gesture::verify(proof, "shortcut", combo).map_err(|reason| {
            crate::logging::warn(&format!("refused forwarded shortcut: {reason}"));
            AppError::new("untrusted", reason)
        })?;
        let (shortcuts, gestures) = {
            let settings = state.settings.read();
            (settings.shortcuts.clone(), settings.gesture_map.clone())
        };
        match crate::tabs::resolve_input(&shortcuts, &gestures, combo) {
            Some(action) => action,
            // Bound to nothing: the page swallowed the key and there is nothing to do.
            None => return Ok(()),
        }
    } else {
        let action = action.unwrap_or_default();
        if !page_may(&action) {
            crate::logging::warn(&format!(
                "refused shortcut {action} for a page that may not ask for it"
            ));
            return Err(AppError::new(
                "untrusted",
                "this action is not available to a page",
            ));
        }
        action
    };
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
    use super::{page_may, FROM_A_PAGE};
    use crate::tabs::resolve_input;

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
            "fullscreen",
            "devtools",
        ] {
            assert!(!page_may(action), "should be refused: {action}");
        }
    }

    #[test]
    fn the_keys_a_reader_presses_inside_a_page_still_work() {
        // The injected script is the only path a keystroke inside a page has to the app, so
        // anything it sends that the backend refuses is a key that does nothing on every
        // site. F11 and F12 were refused once, and that is exactly how they failed; what
        // lets them through now is the proof on the real key press, not the allowlist.
        let none = std::collections::BTreeMap::new();
        for (combo, action) in [
            ("f11", "fullscreen"),
            ("f12", "devtools"),
            ("f5", "reload"),
            ("ctrl+f", "find"),
            ("ctrl+=", "zoom_in"),
            ("ctrl+w", "close_tab"),
            ("ctrl+shift+t", "reopen_tab"),
            ("ctrl+n", "new_window"),
            ("ctrl+p", "print"),
        ] {
            assert_eq!(
                resolve_input(&none, &none, combo).as_deref(),
                Some(action),
                "{combo}"
            );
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
