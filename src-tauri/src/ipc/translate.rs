//! Page translation: in-place replacement and the selected-text bubble.

use super::*;

/// Starts the in-page translator.
#[tauri::command]
pub async fn translate_page_inplace(
    app: AppHandle,
    window: tauri::Window,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    let id = selected_label(&state, &window);
    if id.is_empty() {
        return Ok(());
    }
    start_tab(&app, &state, &id);
    Ok(())
}

/// Progress of the selected tab's in-page translation, polled by the toolbar.
#[tauri::command]
pub async fn translate_status(
    window: tauri::Window,
    state: State<'_, AppState>,
) -> Result<(usize, Option<String>), AppError> {
    let id = selected_label(&state, &window);
    Ok(state
        .ui
        .read()
        .translate_results
        .get(&id)
        .cloned()
        .unwrap_or((0, None)))
}

/// Starts the in-page translator for one tab.
fn start_tab(app: &AppHandle, state: &AppState, id: &str) {
    {
        let mut ui = state.ui.write();
        ui.translate_results.insert(id.to_string(), (0, None));
        ui.translate_skip.remove(id);
    }
    if let Some(webview) = app.get_webview(id) {
        let _ = webview.eval("window.__mixStartTranslate && window.__mixStartTranslate()");
    }
}

/// Puts the original text of one tab back, and remembers that it was asked for.
fn restore_tab(app: &AppHandle, state: &AppState, id: &str) {
    if let Some(webview) = app.get_webview(id) {
        let _ = webview.eval("window.__mixStopTranslate && window.__mixStopTranslate()");
    }
    let url = state
        .try_read_core(window_of_tab(id))
        .and_then(|core| {
            core.tabs
                .iter()
                .find(|tab| tab.id == id)
                .map(|tab| tab.url.clone())
        })
        .unwrap_or_default();
    {
        let mut ui = state.ui.write();
        ui.translated_tabs.remove(id);
        // Remember which page the user wants untranslated: on a site that is always
        // translated, the next load would otherwise put the translation straight back.
        if !url.is_empty() {
            ui.translate_skip.insert(id.to_string(), url);
        }
    }
}

/// Translates the page on screen, or puts its original text back when it already is.
///
/// The app menu needs this as one command: it is a webview of its own and has none of the
/// toolbar's state, and its row used to open a panel that does not exist - it fell through
/// to the settings panel, so "translate this page" showed the theme editor.
#[tauri::command]
pub async fn translate_toggle(
    app: AppHandle,
    window: tauri::Window,
    state: State<'_, AppState>,
) -> Result<bool, AppError> {
    let id = selected_label(&state, &window);
    Ok(translate_tab(&app, &state, &id))
}

/// Translates one tab, or puts its original back if it is already translated.
pub(crate) fn translate_tab(app: &AppHandle, state: &AppState, id: &str) -> bool {
    if id.is_empty() {
        return false;
    }
    if state.ui.read().translated_tabs.contains(id) {
        restore_tab(app, state, id);
        return false;
    }
    start_tab(app, state, id);
    true
}

/// The words the selection bubble shows, in the interface language.
///
/// The bubble is drawn in the page, which cannot reach `i18n.js`, so the labels travel
/// with the command that wakes it and switching the language applies on the next use.
fn selection_labels(language: &str) -> serde_json::Value {
    if language == "zh" {
        serde_json::json!({
            "nothing": "没有选中内容",
            "tooLong": "选中的内容太长，无法翻译（最多 {max} 字）",
            "unavailable": "翻译暂不可用",
            "empty": "没有返回结果",
            "failed": "翻译失败",
            "close": "关闭",
        })
    } else {
        serde_json::json!({
            "nothing": "Nothing selected",
            "tooLong": "Selection is too long to translate (at most {max} characters)",
            "unavailable": "Translation is unavailable",
            "empty": "translation returned nothing",
            "failed": "translation failed",
            "close": "Close",
        })
    }
}

/// Translates the text selected in the page and shows it in an in-page bubble.
///
/// The selection lives in the page rather than in this process, so the command only wakes
/// the injected script; that script already talks to `translate_texts` for the page
/// translator. This replaces the old web-translator tab, which sent the selection to a
/// third-party proxy page and always came back in Chinese regardless of the language
/// setting.
#[tauri::command]
pub async fn translate_selection(
    app: AppHandle,
    window: tauri::Window,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    let id = selected_label(&state, &window);
    if id.is_empty() {
        return Ok(());
    }
    let labels = selection_labels(&state.settings.read().language);
    let script =
        format!("window.__mixTranslateSelection && window.__mixTranslateSelection({labels})");
    if let Some(webview) = app.get_webview(&id) {
        webview
            .eval(script)
            .map_err(|err| AppError::new("eval", err.to_string()))?;
    }
    Ok(())
}

/// Puts the original text back.
#[tauri::command]
pub async fn translate_restore(
    app: AppHandle,
    window: tauri::Window,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    let id = selected_label(&state, &window);
    if !id.is_empty() {
        restore_tab(&app, &state, &id);
    }
    Ok(())
}

/// The site of a page, as the always-translate list stores it.
///
/// The host only, without `www.`, in lower case: a list holding whole urls would never match
/// twice, and the comparison at page load is exact.
fn site_of(url: &str) -> Option<String> {
    let parsed = tauri::Url::parse(url).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return None;
    }
    let host = parsed.host_str()?.trim_start_matches("www.").to_lowercase();
    (!host.is_empty()).then_some(host)
}

fn site_of_tab(state: &AppState, tab: &str) -> Option<String> {
    let core = state.try_read_core(window_of_tab(tab))?;
    let url = core.tabs.iter().find(|entry| entry.id == tab)?.url.clone();
    site_of(&url)
}

/// Whether the page in this window is on a site that is translated on sight.
#[tauri::command]
pub async fn translate_site_state(
    window: tauri::Window,
    state: State<'_, AppState>,
) -> Result<bool, AppError> {
    let id = selected_label(&state, &window);
    let Some(host) = site_of_tab(&state, &id) else {
        return Ok(false);
    };
    Ok(state
        .settings
        .read()
        .translate_hosts
        .iter()
        .any(|known| known == &host))
}

/// Adds the current page's site to the always-translate list, or takes it out.
///
/// Turning it on also translates the page on screen: setting a preference and leaving that
/// page in its original language would look like nothing happened.
#[tauri::command]
pub async fn translate_site(
    app: AppHandle,
    window: tauri::Window,
    state: State<'_, AppState>,
    enable: bool,
) -> Result<bool, AppError> {
    let id = selected_label(&state, &window);
    let Some(host) = site_of_tab(&state, &id) else {
        return Err(AppError::new(
            "no_site",
            "this page has no site to remember",
        ));
    };
    let mut hosts = state.settings.read().translate_hosts.clone();
    hosts.retain(|known| known != &host);
    if enable {
        hosts.push(host.clone());
    }
    apply_settings_patch(&state, serde_json::json!({ "translate_hosts": hosts }))?;
    crate::logging::info(&format!(
        "translate {} for {host}",
        if enable { "always" } else { "never again" }
    ));
    if enable {
        // Only a page that is still in its original language needs translating. Running the
        // script again over an already translated page finds no new text and reports a
        // failure, which would also clear the translated mark.
        if !state.ui.read().translated_tabs.contains(&id) {
            start_tab(&app, &state, &id);
        }
    }
    Ok(enable)
}

/// Translates a page that has just loaded, if its site is on the always-translate list.
///
/// A page the user asked to see in its original language is left alone, and so is one that
/// has already been translated.
pub(crate) fn auto_translate(app: &AppHandle, tab: &str, url: &str) {
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };
    let Some(host) = site_of(url) else {
        return;
    };
    if !state
        .settings
        .read()
        .translate_hosts
        .iter()
        .any(|known| known == &host)
    {
        return;
    }
    {
        let ui = state.ui.write();
        if ui.translated_tabs.contains(tab)
            || ui
                .translate_skip
                .get(tab)
                .is_some_and(|skipped| skipped == url)
        {
            return;
        }
    }
    crate::logging::info(&format!("always translate: {host}"));
    start_tab(app, &state, tab);
}

#[cfg(test)]
mod tests {
    use super::{clean_target, selection_labels, site_of, MAX_CHARS, MAX_TEXTS};

    #[test]
    fn a_target_is_a_short_language_tag() {
        assert_eq!(clean_target("zh-Hant").as_deref(), Some("zh-Hant"));
        assert_eq!(clean_target(" en ").as_deref(), Some("en"));
        assert_eq!(clean_target("en&de=someone@example.com"), None);
        assert_eq!(clean_target(""), None);
        assert_eq!(clean_target("averyveryverylonglanguagetag"), None);
    }

    #[test]
    fn the_selection_bubble_has_words_in_both_languages() {
        for language in ["en", "zh"] {
            let labels = selection_labels(language);
            for key in [
                "nothing",
                "tooLong",
                "unavailable",
                "empty",
                "failed",
                "close",
            ] {
                let word = labels.get(key).and_then(|value| value.as_str());
                assert!(
                    word.is_some_and(|text| !text.is_empty()),
                    "{language} is missing {key}"
                );
            }
            let too_long = labels["tooLong"].as_str().unwrap_or_default();
            assert!(
                too_long.contains("{max}"),
                "{language} loses the limit slot"
            );
        }
    }

    /// The guard the command applies, without the network behind it.
    fn within_limits(texts: &[&str]) -> Result<(), &'static str> {
        if texts.len() > MAX_TEXTS {
            return Err("too_many");
        }
        let total: usize = texts.iter().map(|text| text.chars().count()).sum();
        if total > MAX_CHARS {
            return Err("too_much");
        }
        Ok(())
    }

    #[test]
    fn the_limits_are_the_ones_the_injected_script_applies() {
        // If these drift apart, a page that behaves is refused while a page that does not is
        // the one being defended against - so the numbers are asserted, not just used.
        assert_eq!(MAX_TEXTS, 400);
        assert_eq!(MAX_CHARS, 6000);
    }

    #[test]
    fn a_real_page_is_inside_the_limits() {
        // What the collector produces for an ordinary article. It stops at 6000 characters
        // and at 400 nodes, so nothing it builds is over either limit - and that is the
        // property that matters here: the guard must not refuse the page's own traffic.
        let blocks: Vec<&str> = std::iter::repeat("Some sentence of ordinary length.")
            .take(100)
            .collect();
        assert!(within_limits(&blocks).is_ok());

        // Both ceilings at once: 400 blocks of 15 characters is 6000 exactly.
        let full: Vec<&str> = std::iter::repeat("fifteen chars x").take(400).collect();
        assert!(within_limits(&full).is_ok());

        // A page of a few very long paragraphs is refused on characters alone, which is the
        // case the block count would not catch.
        let long: Vec<String> = vec!["x".repeat(400); 16];
        let refs: Vec<&str> = long.iter().map(String::as_str).collect();
        assert_eq!(within_limits(&refs), Err("too_much"));
    }

    #[test]
    fn more_than_a_page_could_ask_for_is_refused() {
        // The whole point: a site calling the command directly rather than through the script
        // that produces these numbers.
        let many: Vec<&str> = std::iter::repeat("x").take(MAX_TEXTS + 1).collect();
        assert_eq!(within_limits(&many), Err("too_many"));

        let huge: Vec<String> = vec!["x".repeat(MAX_CHARS + 1)];
        let refs: Vec<&str> = huge.iter().map(String::as_str).collect();
        assert_eq!(within_limits(&refs), Err("too_much"));
    }

    #[test]
    fn a_site_is_a_bare_lowercase_host() {
        assert_eq!(
            site_of("https://www.Example.COM/a/b?c=1").as_deref(),
            Some("example.com")
        );
        assert_eq!(
            site_of("http://sub.example.com:8080/x").as_deref(),
            Some("sub.example.com")
        );
    }

    #[test]
    fn nothing_to_remember_on_a_bare_page() {
        assert_eq!(site_of("about:blank"), None);
        assert_eq!(site_of("data:text/html,hi"), None);
        assert_eq!(site_of("not a url"), None);
    }
}

/// Whether the selected tab currently shows translated text.
#[tauri::command]
pub async fn translate_state(
    window: tauri::Window,
    state: State<'_, AppState>,
) -> Result<bool, AppError> {
    let id = selected_label(&state, &window);
    Ok(state.ui.read().translated_tabs.contains(&id))
}

/// The page reports how many nodes it replaced, and Chrome shows a hint.
#[tauri::command]
pub async fn translate_done(
    app: AppHandle,
    webview: tauri::Webview,
    count: usize,
    error: Option<String>,
) -> Result<(), AppError> {
    let tab = webview.label().to_string();
    // Both are a page's to say and the app's to keep: the count is shown in a hint and the
    // error is written to the log and sent to the strip, so neither is taken unbounded.
    let count = count.min(100_000);
    let error = error.map(|mut error| {
        clip(&mut error, 300);
        error
    });
    if let Some(state) = app.try_state::<AppState>() {
        let mut ui = state.ui.write();
        ui.translate_results
            .insert(tab.clone(), (count, error.clone()));
        if error.is_none() && count > 0 {
            ui.translated_tabs.insert(tab.clone());
        } else if error.is_some() {
            ui.translated_tabs.remove(&tab);
        }
    }
    let owner = window_of_tab(webview.label()).to_string();
    if let Some(message) = &error {
        crate::logging::warn(&format!("translation failed: {message}"));
        if let Some(chrome) = app.get_webview(&format!("{owner}-chrome")) {
            let text = serde_json::to_string(message).unwrap_or_else(|_| "\"failed\"".into());
            let _ = chrome.eval(format!(
                "window.__mixTranslateFailed && window.__mixTranslateFailed({text})"
            ));
        }
    } else {
        crate::logging::info(&format!("translated {count} text nodes"));
    }
    // The payload names the tab so a background tab finishing its page does not decide the
    // lit state of the tab on screen.
    let _ = app.emit_to(owner, "translate:done", (count, error, tab));
    Ok(())
}
/// What one page is allowed to ask for in one call.
///
/// These are the limits the injected script already applies to itself: it collects at most
/// 400 nodes and stops at 6000 characters. They were only in the page, though, and the page
/// is not what enforces an interface - any site could call this command directly with a
/// million strings and have the app send them to the translator in a thousand batches. The
/// numbers live here now as well, refused rather than silently truncated, because a caller
/// that asked for more than it gets deserves to be told.
const MAX_TEXTS: usize = 400;
const MAX_CHARS: usize = 6000;

/// A translation target as the engines accept it: a short tag such as `zh-Hant`.
///
/// The page may pass this value, and it ends up inside a request, so anything shaped like
/// request syntax is refused and the saved setting is used instead.
fn clean_target(raw: &str) -> Option<String> {
    let text = raw.trim();
    if text.is_empty() || text.len() > 16 {
        return None;
    }
    let shaped = text
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_');
    shaped.then(|| text.to_string())
}

/// Translates a batch of page strings through the Microsoft engine.
#[tauri::command]
pub async fn translate_texts(
    _app: AppHandle,
    _window: tauri::Window,
    state: State<'_, AppState>,
    texts: Vec<String>,
    to: Option<String>,
) -> Result<Vec<String>, AppError> {
    if texts.len() > MAX_TEXTS {
        return Err(AppError::new(
            "too_many",
            format!("at most {MAX_TEXTS} blocks may be translated at once"),
        ));
    }
    let total: usize = texts.iter().map(|text| text.chars().count()).sum();
    if total > MAX_CHARS {
        return Err(AppError::new(
            "too_much",
            format!("at most {MAX_CHARS} characters may be translated at once"),
        ));
    }
    let saved = state.settings.read().translate_to.clone();
    let target = to
        .as_deref()
        .and_then(clean_target)
        .unwrap_or_else(|| match saved.as_str() {
            "" | "zh" => "zh-Hans".to_string(),
            other => clean_target(other).unwrap_or_else(|| "zh-Hans".to_string()),
        });

    let trimmed: Vec<String> = texts
        .into_iter()
        .map(|text| text.trim().to_string())
        .collect();
    let allow_fallback = state.settings.read().translate_fallback;
    let started = std::time::Instant::now();
    let out = crate::translate::translate(trimmed, &target, allow_fallback).await;
    let done = out.iter().filter(|text| !text.is_empty()).count();
    crate::logging::info(&format!(
        "translated {done}/{} blocks to {target} in {} ms",
        out.len(),
        started.elapsed().as_millis()
    ));
    Ok(out)
}
