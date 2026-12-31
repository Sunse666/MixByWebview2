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
    let action = match (action, combo.as_deref()) {
        // The injected forwarder reports the key combination or the gesture a person made,
        // and what it means is decided here, from the settings, so no map in the page can
        // turn a key into a window action. A remote page has to prove it: only the forwarder
        // can sign, and only for input a person really made (`gesture.rs`). The app's own
        // pages are trusted and need no proof, but their keys are resolved the same way.
        (None, Some(combo)) => {
            if !trusted(&webview) {
                let Some(proof) = proof.as_ref() else {
                    crate::logging::warn("refused forwarded shortcut without a proof");
                    return Err(AppError::new(
                        "untrusted",
                        "a forwarded shortcut needs a proof",
                    ));
                };
                crate::gesture::verify(proof, "shortcut", combo).map_err(|reason| {
                    crate::logging::warn(&format!("refused forwarded shortcut: {reason}"));
                    AppError::new("untrusted", reason)
                })?;
            }
            let (shortcuts, gestures) = {
                let settings = state.settings.read();
                (settings.shortcuts.clone(), settings.gesture_map.clone())
            };
            match crate::tabs::resolve_input(&shortcuts, &gestures, combo) {
                Some(action) => action,
                // Bound to nothing: the page swallowed the key and there is nothing to do.
                None => return Ok(()),
            }
        }
        // The chrome strip and the app's own pages name the action they want.
        (Some(action), _) if trusted(&webview) => action,
        (action, _) => {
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
        }
    };
    // What the tab-level actions act on: the caller's own tab for a page, the selected tab
    // for the strip and the menus (`target_tab`).
    let target = target_tab(&state, &window, &webview);
    run_action(app, window, state, webview, target, &action).await
}

/// Runs one resolved action against a window, for whoever asked: a key forwarded from a page,
/// a row of a menu, or a key pressed inside the Gecko host.
pub(crate) async fn run_action(
    app: AppHandle,
    window: tauri::Window,
    state: State<'_, AppState>,
    webview: tauri::Webview,
    target: Option<String>,
    action: &str,
) -> Result<(), AppError> {
    // No log line here on purpose: every shortcut would write one, and the logger flushes
    // each line to disk, so this used to be a file write per keystroke. The actions that
    // are worth knowing about (a developer tools window, a failed navigation) log
    // themselves.
    match action {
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
            if let Some(id) = target {
                let _ = bookmark_tab(&app, &state, &id).await?;
            }
        }
        "close_tab" => {
            if let Some(id) = target {
                tab_close(app, window.clone(), state, id, None).await?;
            }
        }
        "next_tab" => cycle_tab(&app, &window, 1).await,
        "prev_tab" => cycle_tab(&app, &window, -1).await,
        "back" | "forward" => {
            if let Some(id) = target {
                nav_tab(&app, &id, action)?;
            }
        }
        "focus_url" => {
            let _ = window.set_focus();
            if let Some(chrome) = app.get_webview(&format!("{}-chrome", window.label())) {
                let _ = chrome.set_focus();
            }
            set_url_edit(&app, &window, true);
            let _ = app.emit_to(window.label(), "ui:focus-url", ());
        }
        "reload" => {
            if let Some(id) = target {
                nav_tab(&app, &id, "reload")?;
            }
        }
        "zoom_in" | "zoom_out" | "zoom_reset" => {
            if let Some(id) = target {
                match action {
                    "zoom_in" => zoom_by(&app, window.label(), &id, 0.1)?,
                    "zoom_out" => zoom_by(&app, window.label(), &id, -0.1)?,
                    _ => set_zoom(&app, window.label(), &id, 1.0)?,
                }
            }
        }
        "print" => {
            if let Some(id) = target {
                if crate::gecko::is_tab(&id) {
                    if let Err(err) = crate::gecko::print_page() {
                        crate::logging::warn(&format!("print: {err}"));
                    }
                } else if let Some(webview) = app.get_webview(&id) {
                    let _ = webview.print();
                }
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
            if let Some(id) = target {
                nav_tab(&app, &id, "stop")?;
            }
        }
        "copy_url" => {
            let url = url_of(&state, window.label(), target.as_deref());
            if !url.is_empty() {
                let mut board = arboard::Clipboard::new()
                    .map_err(|err| AppError::new("clipboard", err.to_string()))?;
                board
                    .set_text(url)
                    .map_err(|err| AppError::new("clipboard", err.to_string()))?;
            }
        }
        "duplicate_tab" => {
            let url = url_of(&state, window.label(), target.as_deref());
            tab_new(app, window.clone(), state, Some(url), None, None).await?;
        }
        "close_other_tabs" => {
            let Some(keep) = target else {
                return Ok(());
            };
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
            if let Some(id) = target {
                let mut core = state.write_core(window.label());
                if let Some(tab) = core.tabs.iter_mut().find(|tab| tab.id == id) {
                    tab.pinned = !tab.pinned;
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
            let page = match action {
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
            if let Some(id) = target {
                translate_tab(&app, &state, &id);
            }
        }
        "group_tab" => {
            if let Some(id) = target {
                let grouped = {
                    let core = state.read_core(window.label());
                    crate::ipc::is_grouped(&core, &id)
                };
                if grouped {
                    group_remove(app.clone(), window.clone(), state, id).await?;
                } else {
                    group_add(app.clone(), window.clone(), state, id, None).await?;
                }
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
            if let Some(id) = target {
                match app.get_webview(&id) {
                    Some(webview) => {
                        webview.open_devtools();
                        crate::logging::info(&format!("devtools opened for {id}"));
                    }
                    None => crate::logging::warn(&format!("devtools: no webview for {id}")),
                }
            }
        }
        other => return Err(AppError::new("bad_shortcut", other)),
    }
    Ok(())
}

/// Runs a shortcut the reader pressed inside the Gecko view.
///
/// The host window has no injected script, so its window script reports the key combination
/// over the bridge; the action comes from the same settings table as a key pressed in a page.
/// The combination was resolved in the host process Mix started, not by a remote page, so it
/// acts on the selected tab the way the strip and the menus do.
pub(crate) async fn gecko_shortcut(app: &AppHandle, combo: &str) {
    let Some(window) = app.get_window(crate::window::PRIMARY) else {
        return;
    };
    let Some(webview) = app.get_webview(&format!("{}-chrome", window.label())) else {
        crate::logging::warn("gecko shortcut: the main window has no chrome view");
        return;
    };
    let state = app.state::<AppState>();
    let action = {
        let (shortcuts, gestures) = {
            let settings = state.settings.read();
            (settings.shortcuts.clone(), settings.gesture_map.clone())
        };
        crate::tabs::resolve_input(&shortcuts, &gestures, combo)
    };
    let Some(action) = action else {
        return;
    };
    let target = target_tab(&state, &window, &webview);
    if let Err(err) = run_action(app.clone(), window, state, webview, target, &action).await {
        crate::logging::warn(&format!(
            "gecko shortcut {combo} -> {action} failed: {}",
            err.message
        ));
    }
}

/// The address of one tab of a window, if it is there.
fn url_of(state: &AppState, window_label: &str, id: Option<&str>) -> String {
    let Some(id) = id else {
        return String::new();
    };
    let Some(core) = state.try_read_core(window_label) else {
        return String::new();
    };
    core.tabs
        .iter()
        .find(|tab| tab.id == id)
        .map(|tab| tab.url.clone())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::{page_may, FROM_A_PAGE};
    use crate::tabs::resolve_input;

    #[test]
    fn a_page_level_action_acts_on_the_callers_own_tab() {
        // A page in a background tab used to reach the tab the reader was looking at. Every
        // arm that acts on a tab has to read `target`, which `target_tab` resolves to the
        // caller's own tab for a page; an arm that went back to `selected_label` would
        // reopen that.
        let source = include_str!("keys.rs");
        let dispatch = source
            .split_once("match action {")
            .and_then(|(_, rest)| rest.split_once("other => return Err"))
            .expect("the dispatch is in this file")
            .0;
        for action in [
            "bookmark",
            "close_tab",
            "back",
            "forward",
            "reload",
            "zoom_in",
            "zoom_out",
            "zoom_reset",
            "print",
            "stop",
            "copy_url",
            "duplicate_tab",
            "close_other_tabs",
            "toggle_pin",
            "translate",
            "group_tab",
            "devtools",
        ] {
            let start = dispatch
                .find(&format!("\"{action}\""))
                .unwrap_or_else(|| panic!("no arm for {action}"));
            let arm = &dispatch[start..];
            let end = arm[1..]
                .find("\n        \"")
                .map(|index| index + 1)
                .unwrap_or(arm.len());
            let arm = &arm[..end];
            assert!(
                arm.contains("target"),
                "{action} must act on the caller's tab: {arm}"
            );
            assert!(
                !arm.contains("selected_label"),
                "{action} must not act on the selected tab: {arm}"
            );
        }
    }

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
