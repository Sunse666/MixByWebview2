//! Downloads, backups, userscripts, clipboard and the other shell-level commands.

use super::*;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

#[tauri::command]
pub async fn download_list(
    _window: tauri::Window,
    state: State<'_, AppState>,
) -> Result<Vec<crate::downloads::DownloadTask>, AppError> {
    // Filled in here rather than stored: whether a task is waiting is a fact about the
    // engine right now, not something the list should carry across a restart.
    let mut tasks = state.downloads.read().clone();
    for task in tasks.iter_mut() {
        task.queued = crate::fetch::is_queued(task.id);
    }
    Ok(tasks)
}

/// Drops finished entries from the list; files on disk stay.
#[tauri::command]
pub async fn download_clear(
    webview: tauri::Webview,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<(), AppError> {
    require_trusted(&webview)?;
    {
        let mut tasks = state.downloads.write();
        tasks.retain(|task| task.state == "started");
    }
    // "Clear list" is about the list, not the files: a finished download keeps its file, and
    // so does a failed one the reader might still want to look at. What it must not do is
    // leave the list on disk still holding the rows that were just cleared, which is what
    // made them come back on the next start.
    crate::downloads::save_history(&app);
    let tasks = state.downloads.read().clone();
    let _ = app.emit("download:changed", tasks);
    Ok(())
}

/// Opens the file a download produced.
#[tauri::command]
pub async fn download_open(
    webview: tauri::Webview,
    _window: tauri::Window,
    state: State<'_, AppState>,
    id: u64,
) -> Result<(), AppError> {
    require_trusted(&webview)?;
    let path = {
        let tasks = state.downloads.read();
        tasks
            .iter()
            .find(|task| task.id == id)
            .map(|task| task.path.clone())
    };
    let Some(path) = path else {
        return Err(AppError::new("bad_download", "unknown download"));
    };
    // A file the reader deleted from Explorer leaves a row that still offers "Open". The
    // shell would spawn, find nothing, and report success, so the button looked broken.
    if !std::path::Path::new(&path).exists() {
        crate::logging::warn(&format!("download {id}: file is gone ({path})"));
        return Err(AppError::new(
            "missing",
            "the file is no longer there - it may have been moved or deleted",
        ));
    }
    shell_open(std::path::Path::new(&path))
}

/// Shows a finished download in Explorer.
///
/// Revealing a file that is gone still works and is still useful: Explorer opens on the
/// folder it was in, which is where the reader would look for it. Only the folder having
/// gone too is worth an error.
#[tauri::command]
pub async fn download_reveal(
    webview: tauri::Webview,
    _window: tauri::Window,
    state: State<'_, AppState>,
    id: u64,
) -> Result<(), AppError> {
    require_trusted(&webview)?;
    let path = {
        let tasks = state.downloads.read();
        tasks
            .iter()
            .find(|task| task.id == id)
            .map(|task| task.path.clone())
    };
    let Some(path) = path else {
        return Err(AppError::new("bad_download", "unknown download"));
    };
    let file = std::path::Path::new(&path);
    let folder = file
        .parent()
        .map(std::path::Path::to_path_buf)
        .unwrap_or_else(|| file.to_path_buf());
    if !folder.exists() {
        return Err(AppError::new(
            "missing",
            "the folder this was saved to is no longer there",
        ));
    }
    reveal_path(file)
}

/// Hands a file to the shell so it opens in its associated program.
pub(crate) fn shell_open(path: &std::path::Path) -> Result<(), AppError> {
    #[cfg(windows)]
    {
        // This used to be `cmd /C start "" <path>`, which is a command line built out of a
        // file name a site chose: `cmd` splits it at `&`, so a download called
        // `a&calc.exe` ran `calc` when the reader pressed "Open". ShellExecute takes the
        // path as a value of its own and resolves it through the registry, so there is
        // nothing to quote and nothing to break out of.
        use windows::core::{HSTRING, PCWSTR};
        use windows::Win32::UI::Shell::ShellExecuteW;
        use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
        let wide = HSTRING::from(path.as_os_str());
        let operation = HSTRING::from("open");
        let result = unsafe {
            ShellExecuteW(
                None,
                &operation,
                &wide,
                PCWSTR::null(),
                PCWSTR::null(),
                SW_SHOWNORMAL,
            )
        };
        // ShellExecute answers with a value cast through a pointer; anything above 32 is a
        // success, and what comes back below it is an error code, not a handle.
        let code = result.0 as isize;
        if code <= 32 {
            crate::logging::warn(&format!(
                "shell open failed with {code}: {}",
                path.display()
            ));
            return Err(AppError::new(
                "open",
                format!("the system could not open this file (error {code})"),
            ));
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let opener = if cfg!(target_os = "macos") {
            "open"
        } else {
            "xdg-open"
        };
        std::process::Command::new(opener)
            .arg(path)
            .spawn()
            .map(|_| ())
            .map_err(|err| AppError::new("open", err.to_string()))
    }
}
/// Zips the whole profile so it can be restored on another machine.
#[tauri::command]
pub async fn backup_export(
    webview: tauri::Webview,
    state: State<'_, AppState>,
) -> Result<String, AppError> {
    require_trusted(&webview)?;
    let default_name = format!(
        "Mix-backup-{}.zip",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|value| value.as_secs())
            .unwrap_or(0)
    );
    let Some(target) = rfd::FileDialog::new()
        .set_file_name(&default_name)
        .add_filter("zip", &["zip"])
        .save_file()
    else {
        return Err(AppError::new("cancelled", "no file chosen"));
    };

    let file =
        std::fs::File::create(&target).map_err(|err| AppError::new("backup", err.to_string()))?;
    let mut zip = zip::ZipWriter::new(file);
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);

    let skip = [
        "profile",
        "profile-ui",
        "logs",
        "diag",
        "extensions",
        "downloads",
    ];
    let mut count = 0;
    let mut stack = vec![state.dirs.user_data.clone()];

    // The drop folders live beside UserData rather than inside it, so a backup that only
    // walked UserData produced a package that restored a browser with no extensions and
    // no userscripts - the things the folder layout exists to make portable. They are
    // stored under their own names at the top of the archive, which is how the import
    // tells them apart from the profile.
    for extra in [
        &state.dirs.crx,
        &state.dirs.gecko_extensions,
        &state.dirs.scripts,
    ] {
        count += add_tree(&mut zip, &state.dirs.root, extra, options);
    }

    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = path
                .file_name()
                .and_then(|value| value.to_str())
                .unwrap_or_default();
            if path.is_dir() {
                if dir == state.dirs.user_data && skip.contains(&name) {
                    continue;
                }
                stack.push(path);
                continue;
            }
            let Ok(relative) = path.strip_prefix(&state.dirs.user_data) else {
                continue;
            };
            let entry_name = relative.display().to_string().replace('\\', "/");
            let Ok(bytes) = std::fs::read(&path) else {
                continue;
            };
            if zip.start_file(entry_name, options).is_err() {
                continue;
            }
            let _ = std::io::Write::write_all(&mut zip, &bytes);
            count += 1;
        }
    }

    zip.finish()
        .map_err(|err| AppError::new("backup", err.to_string()))?;
    crate::logging::info(&format!(
        "backup written: {} ({count} files)",
        target.display()
    ));
    Ok(target.display().to_string())
}

/// Adds every file under `dir` to the archive, under a path relative to `base`.
///
/// Shared by the profile walk and the two drop folders: the only difference between them
/// is which directory the stored name is counted from, and that was the thing worth
/// not writing twice.
fn add_tree(
    zip: &mut zip::ZipWriter<std::fs::File>,
    base: &std::path::Path,
    dir: &std::path::Path,
    options: zip::write::SimpleFileOptions,
) -> usize {
    let mut added = 0;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
                continue;
            }
            let Ok(relative) = path.strip_prefix(base) else {
                continue;
            };
            let name = relative.display().to_string().replace('\\', "/");
            // Copied through a buffer rather than read whole: a file in a drop folder can be
            // as large as the reader's disk, and reading it into memory first to write it
            // into the archive takes that much memory away from the browser.
            let Ok(mut file) = std::fs::File::open(&path) else {
                continue;
            };
            if zip.start_file(name, options).is_err() {
                continue;
            }
            let _ = std::io::copy(&mut file, &mut *zip);
            added += 1;
        }
    }
    added
}

/// Restores a backup over the current profile; the app restarts afterwards.
#[tauri::command]
pub async fn backup_import(
    webview: tauri::Webview,
    state: State<'_, AppState>,
) -> Result<usize, AppError> {
    require_trusted(&webview)?;
    let Some(source) = rfd::FileDialog::new()
        .add_filter("zip", &["zip"])
        .pick_file()
    else {
        return Err(AppError::new("cancelled", "no file chosen"));
    };

    let file =
        std::fs::File::open(&source).map_err(|err| AppError::new("backup", err.to_string()))?;
    let mut archive =
        zip::ZipArchive::new(file).map_err(|err| AppError::new("backup", err.to_string()))?;

    let mut restored = 0;
    let mut skipped = 0;
    let mut written_total: u64 = 0;
    for index in 0..archive.len() {
        let Ok(mut entry) = archive.by_index(index) else {
            continue;
        };
        let Some(name) = entry.enclosed_name() else {
            continue;
        };
        // The file is chosen by the reader, and a zip can hold far more than its size on disk
        // says. Every entry used to be read into memory whole before it was written, so one
        // large entry was enough to take the process down. Entries are copied through a
        // buffer now and both a single entry and the whole restore are capped; what a real
        // profile holds is json, css, extensions and scripts, a few megabytes at most.
        const MAX_ENTRY: u64 = 64 * 1024 * 1024;
        const MAX_TOTAL: u64 = 512 * 1024 * 1024;
        if entry.size() > MAX_ENTRY {
            skipped += 1;
            continue;
        }
        // Extension and userscript folders are stored under their own names, because they
        // live beside UserData rather than inside it. Everything else is profile data and
        // goes back where it came from. `enclosed_name` has already refused any path that
        // tried to climb out, so a name can only start with one of these drop folders.
        let landed = |first: &str, dir: &std::path::Path| -> std::path::PathBuf {
            match name.strip_prefix(first) {
                Ok(rest) => dir.join(rest),
                Err(_) => state.dirs.user_data.join(&name),
            }
        };
        let target = match name.iter().next().and_then(|part| part.to_str()) {
            Some("crx") => landed("crx", &state.dirs.crx),
            Some("gecko-extensions") => landed("gecko-extensions", &state.dirs.gecko_extensions),
            Some("javascript") => landed("javascript", &state.dirs.scripts),
            _ => state.dirs.user_data.join(&name),
        };
        if let Some(parent) = target.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let Ok(mut file) = std::fs::File::create(&target) else {
            continue;
        };
        // One byte past the cap, so an entry that lies about its size is seen going over it.
        let mut limited = std::io::Read::take(&mut entry, MAX_ENTRY + 1);
        let copied = std::io::copy(&mut limited, &mut file).unwrap_or(0);
        drop(file);
        if copied > MAX_ENTRY || written_total + copied > MAX_TOTAL {
            let _ = std::fs::remove_file(&target);
            skipped += 1;
            if written_total + copied > MAX_TOTAL {
                crate::logging::warn(&format!(
                    "backup restore stopped at {written_total} bytes: {source:?} is larger than a profile can be"
                ));
                break;
            }
            continue;
        }
        written_total += copied;
        restored += 1;
    }

    crate::logging::info(&format!(
        "backup restored: {} ({restored} files, {skipped} skipped as too large)",
        source.display()
    ));
    Ok(restored)
}

/// Makes Mix a candidate default browser, then opens the Windows picker.
#[tauri::command]
pub async fn register_browser(webview: tauri::Webview) -> Result<String, AppError> {
    require_trusted(&webview)?;
    let exe = crate::browser_reg::register()?;
    #[cfg(windows)]
    let _ = std::process::Command::new("cmd")
        .args(["/C", "start", "", "ms-settings:defaultapps"])
        .spawn();
    Ok(exe)
}

/// Reveals a file in Explorer, or opens its folder when it is missing.
pub(crate) fn reveal_path(path: &std::path::Path) -> Result<(), AppError> {
    #[cfg(windows)]
    {
        let target = if path.is_dir() {
            path.to_path_buf()
        } else {
            path.parent()
                .map(|parent| parent.to_path_buf())
                .unwrap_or_else(|| path.to_path_buf())
        };
        std::process::Command::new("explorer")
            .arg(target)
            .spawn()
            .map(|_| ())
            .map_err(|err| AppError::new("open", err.to_string()))
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        Err(AppError::new("open", "not supported on this platform"))
    }
}

/// The extensions WebView2 actually loaded, with the ids it assigned.
#[tauri::command]
pub async fn extension_live_list(
    app: AppHandle,
    window: tauri::Window,
    state: State<'_, AppState>,
) -> Result<Vec<crate::ext_live::LiveExtension>, AppError> {
    let label = selected_label(&state, &window);
    let Some(webview) = app.get_webview(&label) else {
        return Ok(Vec::new());
    };
    let listed = crate::ext_live::list(&webview);
    let described: Vec<String> = listed
        .iter()
        .map(|ext| {
            format!(
                "{}={} ({})",
                ext.name,
                ext.enabled,
                &ext.id[..ext.id.len().min(8)]
            )
        })
        .collect();
    crate::logging::info(&format!(
        "live extensions ({}): {}",
        listed.len(),
        described.join(", ")
    ));
    reconcile(&state, &listed);
    Ok(listed)
}

/// Marks the profile for a clean extension reload on the next start.
fn reconcile(state: &AppState, listed: &[crate::ext_live::LiveExtension]) {
    let switched_off: Vec<String> = state.settings.read().disabled_extensions.clone();
    let stuck: Vec<String> = state
        .extensions
        .iter()
        .filter(|ext| ext.status == crate::extensions::Status::Loaded)
        .filter(|ext| !switched_off.contains(&ext.name))
        .filter(|ext| {
            listed
                .iter()
                .any(|live| live.name == ext.name && !live.enabled)
        })
        .map(|ext| ext.name.clone())
        .collect();
    if stuck.is_empty() {
        return;
    }
    crate::logging::warn(&format!(
        "extensions the browser keeps off: {}; they load again on the next start",
        stuck.join(", ")
    ));
    let changed = {
        let mut settings = state.settings.write();
        if settings.reset_extensions {
            false
        } else {
            settings.reset_extensions = true;
            true
        }
    };
    if changed {
        if let Err(err) = state.save_settings() {
            crate::logging::warn(&format!("cannot save settings: {err}"));
        }
    }
}
/// Records that the profile's extension state has to be cleared on the next start.
fn request_extension_reset(state: &AppState) {
    {
        let mut settings = state.settings.write();
        if settings.reset_extensions {
            return;
        }
        settings.reset_extensions = true;
    }
    if let Err(err) = state.save_settings() {
        crate::logging::warn(&format!("cannot save settings: {err}"));
    } else {
        crate::logging::info("extension state will be cleared on the next start");
    }
}

/// Switches one extension off or on by taking its folder away or putting it back.
///
/// `dir` is accepted and ignored: the page sends where it thinks the copy lives, but the copy
/// is removed while the extension is off, so the source has to be re-installed from the drop
/// folder either way. Kept in the signature under its own name so the wire format still
/// matches what the page sends - renaming it to `_dir` made `check-args.mjs` report that
/// `extension_set does not take "dir"`, which is exactly the kind of break a silent parameter
/// rename causes.
#[tauri::command]
pub async fn extension_set(
    app: AppHandle,
    webview: tauri::Webview,
    state: State<'_, AppState>,
    name: String,
    enabled: bool,
    dir: Option<String>,
) -> Result<(), AppError> {
    let _ = dir;
    require_trusted(&webview)?;
    // On WebKitGTK the switch would only move files and rewrite settings for an extension
    // that can never run; refuse instead of reporting a state the browser does not have.
    if !crate::extensions::engine_loads_extensions() {
        return Err(AppError::new(
            "extension",
            crate::extensions::UNSUPPORTED_REASON,
        ));
    }
    // Resolved to the copy name first, because that is the only name that identifies one
    // extension. The page sends the manifest's display name, and two extensions may share one -
    // measured, switching one off removed both because the stored value could only be a string
    // that matched each of them.
    let target = match crate::extensions::find(&state.extensions, &name) {
        Ok(ext) => ext.key.clone(),
        Err(err) => {
            crate::logging::warn(&format!("extension set {name:?}: {err}"));
            return Err(AppError::new("extension", err));
        }
    };
    {
        let known = state.extensions.clone();
        let mut settings = state.settings.write();
        // Removed by identity, not by string: an older list holds a display name, so comparing
        // strings would leave that entry behind and the extension would stay off.
        settings.disabled_extensions.retain(|entry| {
            crate::extensions::find(&known, entry)
                .map(|ext| ext.key != target)
                .unwrap_or(true)
        });
        if !enabled {
            settings.disabled_extensions.push(target.clone());
        }
    }
    state
        .save_settings()
        .map_err(|err| AppError::new("settings", err.to_string()))?;
    crate::logging::info(&format!("extension {target} enabled={enabled}"));
    if enabled {
        request_extension_reset(&state);
    }

    let window = webview.window();
    let label = selected_label(&state, &window);
    if let Some(page) = app.get_webview(&label) {
        // What the extension is called, resolved once above: the folder it came from is what the
        // drop folder can be searched by, and its manifest name is what the browser reports.
        let (source, display) = crate::extensions::find(&state.extensions, &name)
            .map(|ext| (ext.source.clone(), ext.name.clone()))
            .unwrap_or_else(|_| (target.clone(), name.clone()));
        if enabled {
            // The copy is gone while it is switched off, so it has to be put back before the
            // browser can be given a folder. The source is re-copied from the drop folder,
            // because turning a switch back on is the reader asking for the extension, not for
            // a path.
            match crate::extensions::restore_one(&state.dirs, &source) {
                Ok(path) => {
                    let _ = crate::ext_live::add(&page, &path.display().to_string());
                }
                Err(err) => {
                    crate::logging::warn(&format!("extension {target}: cannot restore: {err}"));
                    extensions_changed(&app);
                    return Err(AppError::new("extension", err));
                }
            }
        } else {
            // The browser reports extensions by display name only, so two extensions sharing one
            // cannot be told apart here. Acting on the single match, and leaving both alone when
            // there are two, is the honest choice: guessing would switch off the wrong one. The
            // setting written above is by copy name, so the next start still gets it right.
            let matches: Vec<_> = crate::ext_live::list(&page)
                .into_iter()
                .filter(|live| live.name == display)
                .collect();
            match matches.len() {
                1 => {
                    let _ = crate::ext_live::set_enabled(&page, &matches[0].id, false);
                }
                0 => {}
                _ => crate::logging::warn(&format!(
                    "extension {target}: {} loaded extensions share the name {display:?}; \
                     it stays running until the next start",
                    matches.len()
                )),
            }
        }
    }
    extensions_changed(&app);
    Ok(())
}

/// Tells the toolbar that the set of extensions it draws has moved.
///
/// The chrome listens for this and re-reads the list; nothing used to send it, so a switch
/// thrown from the app menu left the toolbar showing the old set until something else
/// happened to refresh it.
fn extensions_changed(app: &AppHandle) {
    let _ = app.emit("ext:changed", ());
}

#[tauri::command]
pub async fn ext_list(
    _window: tauri::Window,
    state: State<'_, AppState>,
) -> Result<Vec<ExtInfo>, AppError> {
    Ok(state.extensions.clone())
}

#[derive(Serialize)]
pub struct AppInfo {
    version: &'static str,
    git: &'static str,
    os: &'static str,
    webview: String,
}

#[tauri::command]
pub async fn app_info() -> Result<AppInfo, AppError> {
    Ok(AppInfo {
        version: env!("CARGO_PKG_VERSION"),
        git: env!("MIX_GIT"),
        os: std::env::consts::OS,
        webview: tauri::webview_version().unwrap_or_else(|_| "unknown".into()),
    })
}

#[tauri::command]
pub async fn diag_export(app: AppHandle, webview: tauri::Webview) -> Result<String, AppError> {
    require_trusted(&webview)?;
    let path = crate::diag::export(&app).map_err(|err| AppError::new("diag", err))?;
    crate::logging::info(&format!("diagnostics written: {}", path.display()));
    Ok(path.display().to_string())
}

/// Restarts so a startup-only setting is picked up: WebView2 loads extensions and the proxy
/// when it is created.
///
/// The wait is the whole point. The profile folder and the single-instance lock belong to
/// this process until it is gone, and a launch that arrives first is forwarded to the
/// instance that is about to exit, then quits - so the browser would simply disappear. A
/// detached command starts the next one a couple of seconds later.
#[tauri::command]
pub async fn app_restart(app: AppHandle, webview: tauri::Webview) -> Result<(), AppError> {
    require_trusted(&webview)?;
    if crate::paths::instance_mode() {
        return Err(AppError::new(
            "restart",
            "this window runs on its own; restart Mix from the main window",
        ));
    }
    let exe = std::env::current_exe()
        .map_err(|err| AppError::new("restart", format!("cannot find this program: {err}")))?;
    let command = format!(
        "ping -n 3 127.0.0.1 >nul & start \"\" \"{}\"",
        exe.display()
    );
    let mut started = std::process::Command::new("cmd");
    started.args(["/c", &command]);
    if let Ok(dir) = std::env::current_dir() {
        started.current_dir(dir);
    }
    started
        .spawn()
        .map_err(|err| AppError::new("restart", format!("cannot start the next one: {err}")))?;
    save_sessions(&app);
    flush_history(&app);
    crate::logging::info("restarting");
    app.exit(0);
    Ok(())
}

/// Quits for real: the window close button only hides to the tray.
#[tauri::command]
pub async fn app_quit(app: AppHandle, webview: tauri::Webview) -> Result<(), AppError> {
    require_trusted(&webview)?;
    save_sessions(&app);
    flush_history(&app);
    crate::logging::info("quit from the app menu");
    app.exit(0);
    Ok(())
}

/// What the running webviews were started with, and whether the settings have moved on.
///
/// The proxy reaches WebView2 as a browser argument at creation, so a change cannot take
/// effect before the next start. Saying which of the two is running is the difference
/// between "I changed it and nothing happened" and a restart that is actually wanted.
#[tauri::command]
pub async fn proxy_state(
    webview: tauri::Webview,
    state: State<'_, AppState>,
) -> Result<serde_json::Value, AppError> {
    require_trusted(&webview)?;
    let settings = state.settings.read();
    let wanted = crate::tabs::proxy_label(&settings.proxy_mode, &settings.proxy_server);
    let running = crate::tabs::proxy_applied();
    Ok(serde_json::json!({
        "applied": running,
        "configured": wanted,
        "pending": running != wanted,
    }))
}

/// How many lines one page may add to the log in a second, and how long one may be.
///
/// The injected script reports through here and the command is reachable by anything a page
/// runs, so without a limit a page could write megabytes an hour into `mix.log` and the
/// console - and every line is flushed to disk as it is written.
const LOG_LINES_PER_SECOND: u32 = 10;
const LOG_LINE_CHARS: usize = 400;

/// One page's share of the log for the current second.
#[derive(Default)]
struct LogShare {
    second: u64,
    used: u32,
    dropped: u32,
}

impl LogShare {
    /// Whether a line may be written now, and how many were dropped since the last one.
    fn admit(&mut self, second: u64) -> (bool, u32) {
        if second != self.second {
            let dropped = std::mem::take(&mut self.dropped);
            self.second = second;
            // This line, and the summary of what was dropped if there is one.
            self.used = 1 + u32::from(dropped > 0);
            return (true, dropped);
        }
        if self.used >= LOG_LINES_PER_SECOND {
            self.dropped += 1;
            return (false, 0);
        }
        self.used += 1;
        (true, 0)
    }
}

static LOG_SHARES: OnceLock<Mutex<HashMap<String, LogShare>>> = OnceLock::new();

/// Restarts Mix: this process leaves, and a detached command starts the next one.
/// The chrome ui has no console we can read, so it reports through here.
#[tauri::command]
pub async fn ui_log(webview: tauri::Webview, message: String) -> Result<(), AppError> {
    let line: String = message.chars().take(LOG_LINE_CHARS).collect();
    // The app's own pages report what the reader did and are taken at their word; a site
    // gets a share of the log and nothing more.
    if !trusted(&webview) {
        let second = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|since| since.as_secs())
            .unwrap_or(0);
        let shares = LOG_SHARES.get_or_init(|| Mutex::new(HashMap::new()));
        let mut shares = shares.lock();
        if shares.len() > 512 {
            shares.retain(|_, share| share.second + 60 >= second);
        }
        let (allowed, dropped) = shares
            .entry(webview.label().to_string())
            .or_default()
            .admit(second);
        if !allowed {
            return Ok(());
        }
        if dropped > 0 {
            crate::logging::info(&format!(
                "ui: {dropped} line(s) dropped from {}",
                webview.label()
            ));
        }
    }
    crate::logging::info(&format!("ui: {line}"));
    Ok(())
}

/// Runs a COM call on the thread that created the webview.
#[allow(dead_code)]
fn on_main<T: Send + 'static>(
    app: &AppHandle,
    run: impl FnOnce() -> T + Send + 'static,
) -> Option<T> {
    let (sender, receiver) = std::sync::mpsc::channel();
    app.run_on_main_thread(move || {
        let _ = sender.send(run());
    })
    .ok()?;
    receiver
        .recv_timeout(std::time::Duration::from_secs(4))
        .ok()
}

/// Pauses or resumes a download, whichever engine owns it.
///
/// `ok` is reported to the page rather than swallowed: a resume that cannot happen - the
/// row outlived the process and its file is gone, say - has to say so, because the button
/// looked like it worked and nothing moved.
#[tauri::command]
pub async fn download_pause(
    app: AppHandle,
    state: State<'_, AppState>,
    id: u64,
    paused: bool,
) -> Result<bool, AppError> {
    let ok = if paused {
        crate::fetch::pause(app.clone(), id)
    } else {
        // A task that outlived the process has no job; the list remembers what it was, and
        // the page it came from so the cookies can be read again - scoped to the file's own
        // url, which is what `request_for_task` takes it for.
        let known = task_parts(&state, id).map(|(url, path)| {
            let request = crate::downloads::request_for_task(
                &app,
                &crate::downloads::task_source(&app, id),
                &url,
            );
            (url, std::path::PathBuf::from(path), request)
        });
        crate::fetch::resume(app.clone(), id, known)
    };
    if ok {
        mark_paused(&app, &state, id, paused);
    }
    crate::logging::info(&format!(
        "download {id} {}{}{}",
        if paused { "pause" } else { "resume" },
        ": ",
        ok
    ));
    if !ok {
        return Err(AppError::new(
            "bad_download",
            if paused {
                "this download is not running"
            } else {
                "this download cannot be resumed"
            },
        ));
    }
    Ok(true)
}

/// Cancels a download: stops whatever is running, removes the partial file, drops the row.
///
/// All three, because the reader who presses Cancel is saying they do not want this file.
/// What used to happen was one of the three depending on the state: a running transfer was
/// stopped but its row stayed and said "failed", so the page offered "Try again" for
/// something that had just been thrown away; a paused or leftover task was not stopped at
/// all, and neither the file nor the row ever went.
#[tauri::command]
pub async fn download_cancel(
    app: AppHandle,
    state: State<'_, AppState>,
    id: u64,
) -> Result<bool, AppError> {
    // A queued transfer has no loop to stop, so it has to be taken out of the queue or it
    // would start later, after the reader had already thrown it away.
    let was_queued = crate::fetch::forget_pending(id);
    let stopped = crate::fetch::cancel(id) || was_queued;
    let path = {
        let mut tasks = state.downloads.write();
        tasks
            .iter()
            .position(|task| task.id == id)
            .map(|index| tasks.remove(index).path)
    };
    let Some(path) = path else {
        return Err(AppError::new("bad_download", "unknown download"));
    };
    // The partial file goes with the row: a cancel that left "report.pdf" half written in
    // the downloads folder would be a cancel the reader has to finish by hand.
    let _ = std::fs::remove_file(&path);
    crate::fetch::forget(id);
    let tasks = state.downloads.read().clone();
    let _ = app.emit("download:changed", tasks);
    crate::downloads::save_history(&app);
    crate::logging::info(&format!("download {id} cancelled (stopped={stopped})"));
    Ok(true)
}

/// Fetches this download again with the internal engine.
#[tauri::command]
pub async fn download_reconcile(app: AppHandle) -> Result<(), AppError> {
    crate::downloads::reconcile(&app);
    Ok(())
}

/// Fetches this download again with the engine, from whatever is on disk.
///
/// Through `start_with_engine_from` with the task's own recorded source, so the retry sends
/// the cookies and referer the first attempt did. The plain `start_with_engine` was used
/// here and dropped them, so a file behind a login answered with the login page on every
/// retry - which looked like the retry doing nothing at all.
#[tauri::command]
pub async fn download_retry(
    app: AppHandle,
    state: State<'_, AppState>,
    id: u64,
) -> Result<u64, AppError> {
    let Some((url, path)) = task_parts(&state, id) else {
        return Err(AppError::new("bad_download", "unknown download"));
    };
    let source = crate::downloads::task_source(&app, id);
    let target = std::path::PathBuf::from(path);
    let started = crate::downloads::start_with_engine_from(&app, &url, &target, &source);
    if started == 0 {
        return Err(AppError::new(
            "bad_download",
            "this download could not be started again",
        ));
    }
    Ok(started)
}

fn task_parts(state: &AppState, id: u64) -> Option<(String, String)> {
    let tasks = state.downloads.read();
    tasks
        .iter()
        .find(|task| task.id == id)
        .map(|task| (task.url.clone(), task.path.clone()))
}

#[allow(dead_code)]
fn task_url(state: &AppState, id: u64) -> Option<String> {
    task_parts(state, id).map(|(url, _)| url)
}

fn mark_paused(app: &AppHandle, state: &AppState, id: u64, paused: bool) {
    let tasks = {
        let mut tasks = state.downloads.write();
        if let Some(task) = tasks.iter_mut().find(|task| task.id == id) {
            task.paused = paused;
            task.state = crate::downloads::Phase::after_pause(paused)
                .as_str()
                .to_string();
            if paused {
                task.speed = 0;
            }
        }
        tasks.clone()
    };
    let _ = app.emit("download:changed", tasks);
}

/// Resolves a userscript path against the scripts folder before using it.
fn script_path_inside(state: &AppState, path: &str) -> Result<std::path::PathBuf, AppError> {
    let candidate = std::path::PathBuf::from(path);
    let resolved = candidate
        .canonicalize()
        .map_err(|err| AppError::new("bad_script", err.to_string()))?;
    let root = state
        .dirs
        .scripts
        .canonicalize()
        .unwrap_or_else(|_| state.dirs.scripts.clone());
    if !resolved.starts_with(&root) {
        crate::logging::warn(&format!("script path outside the scripts folder: {path}"));
        return Err(AppError::new(
            "bad_script",
            "script is outside the scripts folder",
        ));
    }
    Ok(resolved)
}

/// Narrower than `script_path_inside`: editing is only offered for files the scanner
/// reads, so a stray note beside the scripts cannot be opened or replaced from the page.
fn script_file_inside(state: &AppState, path: &str) -> Result<std::path::PathBuf, AppError> {
    let target = script_path_inside(state, path)?;
    let name = target
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or_default();
    if !name.ends_with(".user.js") && !name.ends_with(".user.js.disabled") {
        return Err(AppError::new("bad_script", "not a userscript file"));
    }
    Ok(target)
}

/// Userscripts are files, so disabling means renaming the suffix: the scanner
/// only picks up names ending in ".user.js".
#[tauri::command]
pub async fn script_set_enabled(
    webview: tauri::Webview,
    state: State<'_, AppState>,
    path: String,
    enabled: bool,
) -> Result<String, AppError> {
    require_trusted(&webview)?;
    let source = script_path_inside(&state, &path)?;
    let name = source
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default()
        .to_string();
    let target = if enabled {
        if name.ends_with(".user.js") {
            source.clone()
        } else if name.ends_with(".user.js.disabled") {
            source.with_file_name(name.trim_end_matches(".disabled"))
        } else {
            return Err(AppError::new("bad_script", "unexpected file name"));
        }
    } else if name.ends_with(".user.js.disabled") {
        source.clone()
    } else if name.ends_with(".user.js") {
        source.with_file_name(format!("{name}.disabled"))
    } else {
        return Err(AppError::new("bad_script", "unexpected file name"));
    };

    if target != source {
        std::fs::rename(&source, &target)
            .map_err(|err| AppError::new("script", err.to_string()))?;
    }
    crate::logging::info(&format!(
        "userscript {} -> {}",
        source.display(),
        target.display()
    ));
    Ok(target.display().to_string())
}

#[tauri::command]
pub async fn script_remove(
    webview: tauri::Webview,
    state: State<'_, AppState>,
    path: String,
) -> Result<(), AppError> {
    require_trusted(&webview)?;
    let target = script_path_inside(&state, &path)?;
    std::fs::remove_file(&target).map_err(|err| AppError::new("script", err.to_string()))?;
    crate::logging::info(&format!("userscript removed: {}", target.display()));
    Ok(())
}

/// Runs one command a page registered through `GM_registerMenuCommand`.
///
/// Only an app page (the overlay) may ask; the page that offered the menu is remembered
/// with the menu context, so a tab switch while the menu is open cannot send the command
/// to whichever page happens to be in front now.
#[tauri::command]
pub async fn script_menu_run(
    app: tauri::AppHandle,
    webview: tauri::Webview,
    state: State<'_, AppState>,
    index: u32,
) -> Result<(), AppError> {
    require_trusted(&webview)?;
    let page = state.ui.read().menu_context.page.clone();
    let Some(label) = page else {
        return Err(AppError::new(
            "script_menu",
            "no page offered a script menu",
        ));
    };
    let target = app
        .get_webview(&label)
        .ok_or_else(|| AppError::new("script_menu", "the page is gone"))?;
    target
        .eval(format!(
            "window.__mixScriptMenu && window.__mixScriptMenu.run({index})"
        ))
        .map_err(|err| AppError::new("script_menu", err.to_string()))
}

/// Reads one userscript's whole file so the scripts page can edit it in place.
#[tauri::command]
pub async fn script_read(
    webview: tauri::Webview,
    state: State<'_, AppState>,
    path: String,
) -> Result<String, AppError> {
    require_trusted(&webview)?;
    let target = script_file_inside(&state, &path)?;
    std::fs::read_to_string(&target).map_err(|err| AppError::new("script", err.to_string()))
}

/// Writes a script's source back, or creates a new file when there is no path yet.
///
/// The source is checked before it touches the disk: a file whose header does not parse
/// would sit in the folder without appearing in the list, so the save is refused and the
/// page keeps the draft on screen instead. An existing disabled script keeps its
/// `.disabled` suffix and stays disabled.
#[tauri::command]
pub async fn script_save(
    webview: tauri::Webview,
    state: State<'_, AppState>,
    path: Option<String>,
    source: String,
) -> Result<crate::userscripts::ScriptInfo, AppError> {
    require_trusted(&webview)?;
    let parsed = crate::userscripts::parse(&source).ok_or_else(|| {
        AppError::new(
            "bad_script",
            "the script needs an ==UserScript== header with @match or @include",
        )
    })?;

    let target = match path {
        Some(existing) => script_file_inside(&state, &existing)?,
        None => {
            std::fs::create_dir_all(&state.dirs.scripts)
                .map_err(|err| AppError::new("script", err.to_string()))?;
            crate::userscripts::new_script_path(&state.dirs.scripts, &parsed.name)
        }
    };

    std::fs::write(&target, &source).map_err(|err| AppError::new("script", err.to_string()))?;
    crate::logging::info(&format!("userscript saved: {}", target.display()));

    let file_name = target
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or_default();
    let mut info = parsed.info();
    info.path = target.display().to_string();
    info.disabled = file_name.ends_with(".user.js.disabled");
    Ok(info)
}

#[tauri::command]
pub async fn script_list(
    _window: tauri::Window,
    state: State<'_, AppState>,
) -> Result<Vec<crate::userscripts::ScriptInfo>, AppError> {
    Ok(state.scripts.clone())
}

/// Creates the user stylesheet if missing, then reveals the folder.
#[tauri::command]
pub async fn custom_css_open(
    webview: tauri::Webview,
    state: State<'_, AppState>,
) -> Result<String, AppError> {
    require_trusted(&webview)?;
    let path = state.dirs.user_data.join("custom.css");
    if !path.exists() {
        let starter = "/* Styles here are applied to every page. */\n\n/*\n.example {\n  outline: 1px solid #4c8dff;\n}\n*/\n";
        std::fs::write(&path, starter).map_err(|err| AppError::new("css", err.to_string()))?;
    }
    reveal_path(&path)?;
    Ok(path.display().to_string())
}
/// The folder an `open_dir` name refers to.
///
/// The pages and the app menu ask for `"extensions"`, the drop folder the README calls
/// `crx/` (where extension sources go); that name used to fall through to `bad_dir`, so
/// "Open extension folder" failed with `menu foot failed: extensions` in the log. Both
/// spellings name the same folder; the copy cache under `UserData/extensions` is internal
/// and never what a reader wants opened. `"downloads"` is passed in because the download
/// folder can be overridden in the settings.
fn open_dir_path(
    dirs: &crate::paths::AppDirs,
    downloads: &std::path::Path,
    which: &str,
) -> Result<std::path::PathBuf, AppError> {
    let path = match which {
        "userdata" => dirs.user_data.clone(),
        "crx" | "extensions" => dirs.crx.clone(),
        "scripts" => dirs.scripts.clone(),
        "logs" => dirs.logs.clone(),
        "downloads" => downloads.to_path_buf(),
        "diag" => dirs.diag.clone(),
        "root" => dirs.root.clone(),
        other => return Err(AppError::new("bad_dir", other)),
    };
    Ok(path)
}

#[tauri::command]
pub async fn open_dir(
    webview: tauri::Webview,
    state: State<'_, AppState>,
    which: String,
) -> Result<(), AppError> {
    require_trusted(&webview)?;
    let downloads = crate::downloads::dir(&state);
    let path = open_dir_path(&state.dirs, &downloads, &which)?;
    reveal(&path)?;
    Ok(())
}

pub(crate) fn reveal(path: &std::path::Path) -> std::io::Result<()> {
    #[cfg(windows)]
    let mut cmd = {
        let mut c = std::process::Command::new("explorer");
        c.arg(path);
        c
    };
    #[cfg(target_os = "macos")]
    let mut cmd = {
        let mut c = std::process::Command::new("open");
        c.arg(path);
        c
    };
    #[cfg(target_os = "linux")]
    let mut cmd = {
        let mut c = std::process::Command::new("xdg-open");
        c.arg(path);
        c
    };
    cmd.spawn().map(|_| ())
}
/// Reads the clipboard through the OS.
#[tauri::command]
pub async fn clipboard_read(webview: tauri::Webview) -> Result<String, AppError> {
    require_trusted(&webview)?;
    let mut board =
        arboard::Clipboard::new().map_err(|err| AppError::new("clipboard", err.to_string()))?;
    board
        .get_text()
        .map_err(|err| AppError::new("clipboard", err.to_string()))
}

#[tauri::command]
pub async fn clipboard_write(webview: tauri::Webview, text: String) -> Result<(), AppError> {
    require_trusted(&webview)?;
    let mut board =
        arboard::Clipboard::new().map_err(|err| AppError::new("clipboard", err.to_string()))?;
    board
        .set_text(text)
        .map_err(|err| AppError::new("clipboard", err.to_string()))
}

/// The address the backend has for a tab: where the page's own requests come from.
fn tab_url(state: &AppState, label: &str) -> String {
    state
        .try_read_core(window_of_tab(label))
        .and_then(|core| {
            core.tabs
                .iter()
                .find(|tab| tab.id == label)
                .map(|tab| tab.url.clone())
        })
        .unwrap_or_default()
}

/// Whether two addresses are on the same scheme, host and port.
fn same_origin(a: &str, b: &str) -> bool {
    match (tauri::Url::parse(a), tauri::Url::parse(b)) {
        (Ok(a), Ok(b)) => {
            a.scheme() == b.scheme()
                && a.host_str().map(str::to_ascii_lowercase)
                    == b.host_str().map(str::to_ascii_lowercase)
                && a.port_or_known_default() == b.port_or_known_default()
        }
        _ => false,
    }
}

/// Whether a page may have this address fetched for it.
///
/// The fetch comes from this process, which sits inside the reader's network, and carries the
/// tab's cookies for the address. A public address is one the page could have asked for
/// itself; anything else - a private address, or a public name that resolves to one - only
/// when the tab is already on that host, where the page can read whatever it likes anyway.
/// The lookup runs off the async worker because it is a name resolution.
async fn fetchable_from(tab_url: &str, target: &str) -> bool {
    if same_origin(tab_url, target) {
        return true;
    }
    let target = target.to_string();
    tauri::async_runtime::spawn_blocking(move || crate::net::is_public_web(&target))
        .await
        .unwrap_or(false)
}

/// `save_url` for a caller that is a page: nothing comes back that says where the reader's
/// files are or what the server answered.
async fn save_for_page(
    app: AppHandle,
    state: &AppState,
    url: String,
    file_name: Option<String>,
    tab: String,
) -> Result<String, AppError> {
    match save_url(app, state, url, file_name, Some(tab.clone())).await {
        Ok(path) => Ok(std::path::Path::new(&path)
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_default()),
        Err(error) => {
            crate::logging::info(&format!("save for {tab} refused: {}", error.message));
            Err(AppError::new("net", "the file could not be saved"))
        }
    }
}

/// What a page says a person dragged. What it means is not part of it.
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Dragged {
    #[serde(default)]
    url: String,
    #[serde(default)]
    text: String,
    #[serde(default)]
    link_text: String,
}

/// The page-side entry point for super drag.
///
/// The page reports the direction a person dragged in and what was dragged - never an
/// action: what that direction means is decided here, from the settings, so no map in the
/// page picks it and a tab opened before the settings changed does not keep an old answer.
/// The report carries a proof for exactly this direction and these values (`gesture.rs`),
/// which only the injected script can make and only for a drag a person really made.
#[tauri::command]
pub async fn drag_action(
    app: AppHandle,
    webview: tauri::Webview,
    state: State<'_, AppState>,
    direction: String,
    dragged: Dragged,
    proof: Option<crate::gesture::Proof>,
) -> Result<(), AppError> {
    let label = webview.label().to_string();
    let window_label = window_of_tab(&label).to_string();
    if window_label == label {
        return Err(AppError::new("untrusted", "super drag comes from a page"));
    }
    let Dragged {
        url,
        text,
        link_text,
    } = dragged;
    let bind = format!("{direction}\n{url}\n{text}\n{link_text}");
    if !proved(&webview, proof.as_ref(), "drag_action", &bind) {
        return Err(unproved(&webview, "drag_action"));
    }
    use crate::tabs::Drag;
    let action = crate::tabs::resolve_drag(&state.settings.read().drag_map, &direction);
    // What was dragged is a page's to say; how much of it the browser acts on is not. The
    // proof covers the whole of it, so cutting it here does not change what was asked for.
    let url: String = url.chars().take(8192).collect();
    let text: String = text.chars().take(2000).collect();
    let link_text: String = link_text.chars().take(2000).collect();
    let page_url = tab_url(&state, &label);
    let web_url = |value: &str| value.starts_with("http://") || value.starts_with("https://");
    let first = |values: &[&str]| {
        values
            .iter()
            .copied()
            .find(|value| !value.is_empty())
            .unwrap_or_default()
            .to_string()
    };
    let copy = |value: String| -> Result<(), AppError> {
        if value.is_empty() {
            return Ok(());
        }
        let mut board =
            arboard::Clipboard::new().map_err(|err| AppError::new("clipboard", err.to_string()))?;
        board
            .set_text(value)
            .map_err(|err| AppError::new("clipboard", err.to_string()))
    };

    async fn search(
        app: &AppHandle,
        window_label: &str,
        state: State<'_, AppState>,
        query: String,
    ) -> Result<(), AppError> {
        if query.trim().is_empty() {
            return Ok(());
        }
        let window = app
            .get_window(window_label)
            .ok_or_else(|| AppError::new("no_window", window_label.to_string()))?;
        search_new_tab(app.clone(), window, state, query).await
    }

    match action {
        // Nothing to do, or a search in the page's own document, which the page does itself.
        Drag::Nothing | Drag::FindNext | Drag::FindPrev => {}
        Drag::Search => {
            search(
                &app,
                &window_label,
                state,
                first(&[&text, &link_text, &url]),
            )
            .await?;
        }
        Drag::SearchInSite => {
            let query = first(&[&text, &link_text]);
            let host = tauri::Url::parse(&page_url)
                .ok()
                .and_then(|url| {
                    url.host_str()
                        .map(|host| host.trim_start_matches("www.").to_string())
                })
                .unwrap_or_default();
            if host.is_empty() {
                return Ok(());
            }
            search(&app, &window_label, state, format!("{query} site:{host}")).await?;
        }
        Drag::Copy => copy(first(&[&text, &url, &link_text]))?,
        Drag::CopyLinkText => copy(link_text)?,
        Drag::CopyLinkBoth => {
            if !url.is_empty() {
                copy(if link_text.is_empty() {
                    url
                } else {
                    format!("{link_text}\n{url}")
                })?;
            }
        }
        Drag::CopySelAndUrl => {
            let picked = first(&[&text, &link_text]);
            copy(if picked.is_empty() {
                page_url
            } else {
                format!("{picked}\n{page_url}")
            })?;
        }
        Drag::Save => {
            if !web_url(&url) {
                return Ok(());
            }
            if !fetchable_from(&page_url, &url).await {
                return Err(AppError::new(
                    "bad_url",
                    "that address is not on the public web and is not this page's own",
                ));
            }
            let _ = save_for_page(app, &state, url, None, label).await?;
        }
        Drag::Open { background } => {
            if web_url(&url) {
                let window = app
                    .get_window(&window_label)
                    .ok_or_else(|| AppError::new("no_window", window_label.clone()))?;
                tab_new(app, window, state, Some(url), None, Some(background)).await?;
            } else {
                search(&app, &window_label, state, text).await?;
            }
        }
    }
    Ok(())
}

/// Saves the video the tab is showing, for a site whose player never exposes a file.
///
/// The video bar's own save button fetches `video.currentSrc`, which is right for a page
/// playing a plain mp4 and useless on a site that streams through MSE: the address there is
/// a `blob:` that answers only inside the page. Bilibili is that case, so the address is
/// derived from the watch page through the site's own playurl endpoint instead -
/// `crate::bili` holds the reasoning and the parsing.
///
/// The transfer goes through the download engine rather than `save_url`, so it appears in
/// the downloads list with progress and can be paused: a 50 MB video that blocks until it
/// finishes, with no sign of life, is the behaviour this replaces.
#[tauri::command]
pub async fn bili_download(
    app: AppHandle,
    webview: tauri::Webview,
    state: State<'_, AppState>,
    proof: Option<crate::gesture::Proof>,
) -> Result<String, AppError> {
    let label = webview.label().to_string();
    // The page's own address, not one the caller names: a page must not be able to ask for
    // a download from a video it is not the one showing.
    let page_url = tab_url(&state, &label);
    // And only when a person pressed the save button: the injected script signs that click.
    // Without it a page could start a download - and keep starting one - every time it loads.
    if !proved(&webview, proof.as_ref(), "bili_download", "save") {
        return Err(unproved(&webview, "bili_download"));
    }
    let (bvid, aid, wanted_part) = crate::bili::parse(&page_url)
        .ok_or_else(|| AppError::new("bad_url", "this page is not a bilibili video"))?;

    // The cookies and referer the tab already has: what the endpoint is willing to hand out
    // depends on who is asking, so the answer carries the reader's own entitlements. Scoped
    // to the watch page, which is what the bilibili api expects to be asked on behalf of.
    let session = crate::downloads::request_for(&app, &label, &page_url);
    let client = crate::net::client_builder()
        .timeout(std::time::Duration::from_secs(60))
        .user_agent(crate::fetch::USER_AGENT)
        .build()
        .map_err(|err| AppError::new("net", err.to_string()))?;

    let ask = |url: String| {
        let client = client.clone();
        let session = session.clone();
        async move {
            let mut builder = client.get(&url);
            builder = builder.header(reqwest::header::REFERER, "https://www.bilibili.com");
            if let Some(cookie) = session.cookie.as_deref() {
                builder = builder.header(reqwest::header::COOKIE, cookie);
            }
            let response = builder
                .send()
                .await
                .map_err(|err| AppError::new("net", err.to_string()))?;
            if !response.status().is_success() {
                return Err(AppError::new(
                    "net",
                    format!("the site answered {}", response.status()),
                ));
            }
            response
                .json::<serde_json::Value>()
                .await
                .map_err(|err| AppError::new("net", err.to_string()))
        }
    };

    // The part list, so a multi-part video saves the part on screen and names the file after
    // it rather than after the whole video.
    let mut view = if bvid.is_empty() {
        format!(
            "https://api.bilibili.com/x/web-interface/view?aid={}",
            aid.unwrap_or(0)
        )
    } else {
        format!("https://api.bilibili.com/x/web-interface/view?bvid={bvid}")
    };
    view.push_str("&jsonp=jsonp");
    let info = ask(view).await?;
    let data = info
        .get("data")
        .ok_or_else(|| AppError::new("bili", "the site sent no information about this video"))?;
    let title = data
        .get("title")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_string();

    let parts: Vec<(u64, String)> = data
        .get("pages")
        .and_then(serde_json::Value::as_array)
        .map(|pages| {
            pages
                .iter()
                .map(|page| {
                    (
                        page.get("cid")
                            .and_then(serde_json::Value::as_u64)
                            .unwrap_or(0),
                        page.get("part")
                            .and_then(serde_json::Value::as_str)
                            .unwrap_or_default()
                            .to_string(),
                    )
                })
                .collect()
        })
        .unwrap_or_default();

    if parts.is_empty() || parts[0].0 == 0 {
        return Err(AppError::new("bili", "this video has no playable part"));
    }
    // Part 1 for a page with no `p`, and the page's own part otherwise, clamped: a hand
    // written `p=99` is a typo, not a request to fail.
    let index = wanted_part
        .map(|value| (value as usize).saturating_sub(1))
        .unwrap_or(0)
        .min(parts.len() - 1);
    let cid = parts[index].0;

    // `platform=html5` is what makes the answer a single mp4 with both tracks. The default
    // platform answers a DASH pair, which cannot be joined here - see `crate::bili::pick`.
    //
    // `qn=112` is "the best this account may have", not "1080P": the endpoint downgrades to
    // what the session is entitled to and reports what it granted in `quality`. Without it
    // the answer is 360P even for an account that could have 1080P, which is the difference
    // between 10 MB and 50 MB for the same video.
    let play = format!(
        "https://api.bilibili.com/x/player/playurl?bvid={bvid}&cid={cid}\
         &fnval=1&fnver=0&fourk=1&platform=html5&high_quality=1&qn=112"
    );
    let answer = ask(play).await?;
    let picked = crate::bili::pick(&answer).map_err(|err| AppError::new("bili", err))?;
    // The download engine streams straight to disk and has no limit of its own, so the size
    // the site declares is checked here. A page cannot name a file - the address comes from
    // the site's own answer - but a long video is still a lot of disk for one click.
    const LIMIT: u64 = 2 * 1024 * 1024 * 1024;
    if picked.size > LIMIT {
        return Err(AppError::new(
            "too_big",
            format!(
                "this video is larger than {} GB",
                LIMIT / (1024 * 1024 * 1024)
            ),
        ));
    }

    // Built before the call so it can be borrowed: `file_name` takes a reference because it
    // only reads the title.
    let part = parts.get(index).map(|(_cid, part)| crate::bili::Part {
        title: part.clone(),
    });
    let name = crate::bili::file_name(&title, part.as_ref(), index);
    let target = crate::bili::destination(&crate::downloads::dir(&state), &name);
    let id = crate::downloads::start_with_engine_from(
        &app,
        &picked.url,
        &target,
        // The tab supplies referer and cookies again, for the CDN this time.
        &label,
    );
    crate::logging::info(&format!(
        "bili {bvid} part {cid}: {} ({}) -> {} [download {id}]",
        picked.quality,
        picked.size,
        target.display()
    ));
    // The page is told the file's name, not where the reader's downloads folder is.
    Ok(target
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_default())
}

/// Saves the file a video is playing from, at the address it is playing from.
///
/// This is the only honest way to download a video: the browser is not what serves it. A
/// player streams its media through requests the page makes - often in ranges, often through
/// a blob the page assembled - so what `save_url` fetches is whatever that address answers.
/// For a segmented stream that is one segment, not the video, which is why the row in the
/// page says what it does instead of promising a file that will not play.
///
/// Refused for pages that are not the app's own, like every other privileged command.
#[tauri::command]
pub async fn video_download(
    app: AppHandle,
    webview: tauri::Webview,
    state: State<'_, AppState>,
    url: String,
    file_name: Option<String>,
    proof: Option<crate::gesture::Proof>,
) -> Result<String, AppError> {
    if !url.starts_with("http://") && !url.starts_with("https://") {
        return Err(AppError::new("bad_url", "only http(s) media can be saved"));
    }
    let label = webview.label().to_string();
    if trusted(&webview) {
        return save_url(app, &state, url, file_name, Some(label)).await;
    }
    // The address is fetched by this process, with the tab's cookies for it, and the file
    // lands on the reader's disk. Both follow a person pressing save on the video bar: the
    // injected script signs that click for this address, and a page that calls this itself -
    // or swaps the address in a signed request - gets nothing. What may be fetched is
    // limited as well: the public web, or the page's own host.
    if !proved(&webview, proof.as_ref(), "video_download", &url) {
        return Err(unproved(&webview, "video_download"));
    }
    if !fetchable_from(&tab_url(&state, &label), &url).await {
        return Err(AppError::new(
            "bad_url",
            "that address is not on the public web and is not this page's own",
        ));
    }
    save_for_page(app, &state, url, file_name, label).await
}
#[tauri::command]
pub async fn download_url(
    app: AppHandle,
    webview: tauri::Webview,
    state: State<'_, AppState>,
    url: String,
    file_name: Option<String>,
) -> Result<String, AppError> {
    require_trusted(&webview)?;
    let tab = webview.label().to_string();
    save_url(app, &state, url, file_name, Some(tab)).await
}

/// Fetches a url into the downloads folder; shared with the support hook.
///
/// `tab` is the webview the url was found in. It supplies the referrer and the cookies:
/// an image behind a hotlink check or a file behind a login answers a bare fetch with an
/// error page, which used to be saved under the picture's name.
pub(crate) async fn save_url(
    app: AppHandle,
    state: &AppState,
    url: String,
    file_name: Option<String>,
    tab: Option<String>,
) -> Result<String, AppError> {
    if !url.starts_with("http://") && !url.starts_with("https://") {
        return Err(AppError::new("bad_url", "only http(s) files can be saved"));
    }

    // Scoped to `url`: the cookies for the file being fetched, not the tab's whole jar.
    let request = tab
        .as_deref()
        .map(|label| crate::downloads::request_for(&app, label, &url))
        .unwrap_or_default();
    let client = crate::net::client_builder()
        .timeout(std::time::Duration::from_secs(600))
        .user_agent(crate::fetch::USER_AGENT)
        .build()
        .map_err(|err| AppError::new("net", err.to_string()))?;
    let mut builder = client.get(&url);
    if let Some(referer) = request.referer.as_deref() {
        builder = builder.header(reqwest::header::REFERER, referer);
    }
    if let Some(cookie) = request.cookie.as_deref() {
        builder = builder.header(reqwest::header::COOKIE, cookie);
    }
    let response = builder
        .send()
        .await
        .map_err(|err| AppError::new("net", err.to_string()))?;
    if !response.status().is_success() {
        return Err(AppError::new(
            "net",
            format!("server answered {}", response.status()),
        ));
    }

    // The size limit is enforced while the body arrives, not after it is all in memory.
    // Reading it first and checking afterwards meant the limit stopped nothing: a 4 GB url
    // was 4 GB of ram before the answer was "too big". The declared length is checked first
    // because that is free, and the running total catches a response that did not declare
    // one or lied about it.
    const LIMIT: u64 = 128 * 1024 * 1024;
    // Saved before the body is consumed: after that the response has no length to report.
    let declared = response.content_length();
    if let Some(declared) = declared {
        if declared > LIMIT {
            return Err(AppError::new(
                "too_big",
                format!("file is larger than {} MB", LIMIT / (1024 * 1024)),
            ));
        }
    }

    let suggested = file_name.unwrap_or_default();
    let target = crate::downloads::target_for(&crate::downloads::dir(state), &url, &suggested);

    // Streamed to the temporary file `write_atomic` would have used, for the same reason it
    // uses one: a transfer that fails or runs past the limit must not leave a truncated file
    // under the real name.
    {
        use std::io::Write;
        let dir = target.parent().unwrap_or_else(|| std::path::Path::new("."));
        std::fs::create_dir_all(dir)?;
        let tmp = crate::paths::atomic_tmp(&target);
        let mut file = std::fs::File::create(&tmp)?;
        let mut response = response;
        let mut written: u64 = 0;
        loop {
            match response.chunk().await {
                Ok(Some(chunk)) => {
                    written += chunk.len() as u64;
                    if written > LIMIT {
                        drop(file);
                        let _ = std::fs::remove_file(&tmp);
                        return Err(AppError::new(
                            "too_big",
                            format!("file is larger than {} MB", LIMIT / (1024 * 1024)),
                        ));
                    }
                    if let Err(err) = file.write_all(&chunk) {
                        drop(file);
                        let _ = std::fs::remove_file(&tmp);
                        return Err(AppError::new("io", err.to_string()));
                    }
                }
                // A transfer that stops early is not a saved file: the loop ends the same
                // way whether the body finished or the connection went away, so the length
                // it promised is what decides.
                Ok(None) => break,
                Err(err) => {
                    drop(file);
                    let _ = std::fs::remove_file(&tmp);
                    return Err(AppError::new("net", err.to_string()));
                }
            }
        }
        let _ = file.sync_all();
        drop(file);
        if let Some(declared) = declared {
            if written != declared {
                let _ = std::fs::remove_file(&tmp);
                return Err(AppError::new(
                    "net",
                    format!("the server sent {written} bytes of {declared}"),
                ));
            }
        }
        std::fs::rename(&tmp, &target)?;
    }
    crate::downloads::record_done(&app, &url, &target);
    crate::logging::info(&format!("saved {}", target.display()));
    Ok(target.display().to_string())
}

/// Wipes cookies, storage and caches for every webview we own.
#[tauri::command]
pub async fn app_clear_data(
    webview: tauri::Webview,
    app: AppHandle,
    window: tauri::Window,
    _state: State<'_, AppState>,
) -> Result<(), AppError> {
    require_trusted(&webview)?;
    // Every window, not just the caller's: the label used to be hardcoded to the primary
    // strip, so a second window kept its signed-in sites while this one reported success.
    let labels = super::all_webviews(&app);
    for label in &labels {
        if let Some(webview) = app.get_webview(label) {
            let _ = webview.clear_all_browsing_data();
        }
    }
    let _ = window;
    crate::logging::info(&format!(
        "browsing data cleared across {} webview(s)",
        labels.len()
    ));
    Ok(())
}

/// Largest GM_xmlhttpRequest response read into memory.
const GM_FETCH_LIMIT: usize = 4 * 1024 * 1024;
/// How long a GM_xmlhttpRequest may take when the script names no timeout.
const GM_TIMEOUT_DEFAULT: std::time::Duration = std::time::Duration::from_secs(30);
/// Longest timeout a script may ask for; a page must not pin a connection forever.
const GM_TIMEOUT_MAX: std::time::Duration = std::time::Duration::from_secs(120);

#[derive(Deserialize)]
pub struct GmFetchRequest {
    #[serde(default)]
    pub method: String,
    pub url: String,
    #[serde(default)]
    pub headers: HashMap<String, String>,
    #[serde(default)]
    pub body: Option<String>,
    /// Caller-chosen id, so `gm_abort` can stop a request that is still running.
    #[serde(default)]
    pub id: Option<u64>,
    /// Milliseconds; zero or absent means the default.
    #[serde(default)]
    pub timeout: Option<u64>,
    /// Channel the page asks for when it wants an `onprogress` callback.
    #[serde(default, rename = "onProgress")]
    pub on_progress: Option<tauri::ipc::JavaScriptChannelId>,
}

/// One `onprogress` event sent while the response body is being read.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GmProgress {
    pub loaded: usize,
    /// Declared Content-Length when the server sent one.
    pub total: Option<u64>,
}

#[derive(Serialize)]
pub struct GmFetchResponse {
    pub status: u16,
    #[serde(rename = "statusText")]
    pub status_text: String,
    pub headers: String,
    pub text: String,
    #[serde(rename = "finalUrl")]
    pub final_url: String,
}

/// Accepts the handful of HTTP methods a userscript reasonably needs and nothing else.
fn gm_method(raw: &str) -> Result<reqwest::Method, AppError> {
    let name = if raw.trim().is_empty() {
        "GET"
    } else {
        raw.trim()
    };
    let method = reqwest::Method::from_bytes(name.to_ascii_uppercase().as_bytes())
        .map_err(|_| AppError::new("bad_request", format!("unknown http method: {name}")))?;
    let allowed = [
        reqwest::Method::GET,
        reqwest::Method::HEAD,
        reqwest::Method::POST,
        reqwest::Method::PUT,
        reqwest::Method::PATCH,
        reqwest::Method::DELETE,
        reqwest::Method::OPTIONS,
    ];
    if allowed.contains(&method) {
        Ok(method)
    } else {
        Err(AppError::new(
            "bad_request",
            format!("http method not allowed: {name}"),
        ))
    }
}

/// Parses the target of a GM_xmlhttpRequest; only the web is reachable through it.
fn gm_url(raw: &str) -> Result<reqwest::Url, AppError> {
    let url = reqwest::Url::parse(raw.trim())
        .map_err(|_| AppError::new("bad_request", "GM_xmlhttpRequest needs a full http(s) url"))?;
    if matches!(url.scheme(), "http" | "https") {
        Ok(url)
    } else {
        Err(AppError::new(
            "bad_request",
            "GM_xmlhttpRequest only sends http and https requests",
        ))
    }
}

/// Copies a script's headers, dropping the ones the client owns.
fn gm_headers(
    input: &std::collections::HashMap<String, String>,
) -> Result<reqwest::header::HeaderMap, AppError> {
    let mut headers = reqwest::header::HeaderMap::new();
    for (name, value) in input {
        let lower = name.trim().to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "host" | "content-length" | "connection" | "transfer-encoding" | "upgrade"
        ) {
            continue;
        }
        let header = reqwest::header::HeaderName::from_bytes(lower.as_bytes())
            .map_err(|_| AppError::new("bad_request", format!("invalid header name: {name}")))?;
        let value = reqwest::header::HeaderValue::from_str(value.trim()).map_err(|_| {
            AppError::new("bad_request", format!("invalid header value for {name}"))
        })?;
        headers.insert(header, value);
    }
    Ok(headers)
}

/// Takes how long the script allows a GM_xmlhttpRequest to run.
///
/// Zero or absent keeps the default; a script cannot ask for a wait longer than the cap,
/// because a page must not be able to pin a connection for as long as it likes.
fn gm_timeout(ms: Option<u64>) -> std::time::Duration {
    match ms {
        Some(ms) if ms > 0 => std::time::Duration::from_millis(ms).min(GM_TIMEOUT_MAX),
        _ => GM_TIMEOUT_DEFAULT,
    }
}

/// Classifies a transport failure, so the page can tell a timeout from a plain error.
fn gm_transport_error(err: reqwest::Error) -> AppError {
    if err.is_timeout() {
        AppError::new("timeout", "GM_xmlhttpRequest timed out")
    } else {
        AppError::new("network", err.to_string())
    }
}

/// Reads the response body without ever holding more than the limit in memory.
///
/// `response.bytes()` used to read the whole body first and only then compare its length,
/// so a large file was downloaded into memory in full just to be thrown away. A declared
/// Content-Length is refused before any of it is read; a chunked body is cut off at the
/// first chunk that would cross the limit.
async fn gm_read_body(
    mut response: reqwest::Response,
    progress: Option<&tauri::ipc::Channel<GmProgress>>,
) -> Result<Vec<u8>, AppError> {
    let too_large = |size: Option<u64>| match size {
        Some(size) => AppError::new(
            "too_large",
            format!(
                "GM_xmlhttpRequest response is {size} bytes; the limit is {GM_FETCH_LIMIT} bytes"
            ),
        ),
        None => AppError::new(
            "too_large",
            format!("GM_xmlhttpRequest response exceeds the limit of {GM_FETCH_LIMIT} bytes"),
        ),
    };
    let total = response.content_length();
    if let Some(size) = total {
        if size > GM_FETCH_LIMIT as u64 {
            return Err(too_large(Some(size)));
        }
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(gm_transport_error)? {
        if body.len() + chunk.len() > GM_FETCH_LIMIT {
            return Err(too_large(None));
        }
        body.extend_from_slice(&chunk);
        if let Some(channel) = progress {
            // The page may have gone away mid-download; a failed progress send must not
            // turn a body that arrived into a failed request.
            let _ = channel.send(GmProgress {
                loaded: body.len(),
                total,
            });
        }
    }
    Ok(body)
}

/// One running GM_xmlhttpRequest that `gm_abort` may still stop.
#[derive(Default)]
struct GmCancel {
    aborted: AtomicBool,
    /// The task waiting on `gm_fetch`, woken when the flag flips.
    waker: Mutex<Option<std::task::Waker>>,
}

fn gm_cancels() -> &'static Mutex<HashMap<u64, Arc<GmCancel>>> {
    static CANCELS: OnceLock<Mutex<HashMap<u64, Arc<GmCancel>>>> = OnceLock::new();
    CANCELS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Marks a running request as cancelled and wakes the task waiting on it.
///
/// Only the first call for an id answers true: once the flag is set there is nothing left
/// to stop. The entry itself stays until the request's guard drops, so a late abort that
/// arrives while the future is unwinding still flips the flag.
fn gm_cancel(id: u64) -> bool {
    let cancel = gm_cancels().lock().get(&id).cloned();
    let Some(cancel) = cancel else {
        return false;
    };
    if cancel.aborted.swap(true, Ordering::SeqCst) {
        return false;
    }
    if let Some(waker) = cancel.waker.lock().take() {
        waker.wake();
    }
    true
}

/// Drops the abort entry when the request finishes, however it finishes.
struct GmCancelGuard(u64);

impl Drop for GmCancelGuard {
    fn drop(&mut self) {
        gm_cancels().lock().remove(&self.0);
    }
}

/// Runs `future`, giving up as soon as `cancel` is flipped by `gm_abort`.
///
/// Dropping the inner future is what closes the connection; without this an abort only
/// suppressed the callbacks while the transfer kept running to the end.
async fn gm_wait<F: Future>(future: F, cancel: Option<Arc<GmCancel>>) -> Option<F::Output> {
    let mut future = Box::pin(future);
    let Some(cancel) = cancel else {
        return Some(future.await);
    };
    std::future::poll_fn(move |cx| {
        if cancel.aborted.load(Ordering::SeqCst) {
            return std::task::Poll::Ready(None);
        }
        *cancel.waker.lock() = Some(cx.waker().clone());
        // The abort may have landed between the check and storing the waker; waking would
        // then have found nothing to wake, so look once more before polling the request.
        if cancel.aborted.load(Ordering::SeqCst) {
            return std::task::Poll::Ready(None);
        }
        future.as_mut().poll(cx).map(Some)
    })
    .await
}

/// GM_xmlhttpRequest: the app's HTTP client on behalf of a userscript.
///
/// The token is the only thing that tells a userscript apart from the page it runs in, so
/// a call without it is refused; otherwise every site could use Mix as a cross-origin
/// proxy. Only GET/HEAD/POST/PUT/PATCH/DELETE/OPTIONS and http(s) urls are allowed, and
/// responses over four megabytes are refused instead of read into memory.
#[tauri::command]
pub async fn gm_fetch(
    webview: tauri::Webview,
    state: State<'_, AppState>,
    token: String,
    request: GmFetchRequest,
) -> Result<GmFetchResponse, AppError> {
    if token.is_empty() || token != state.gm_token {
        crate::logging::warn("denied gm_fetch: the token did not match");
        return Err(AppError::new(
            "untrusted",
            "only userscripts may use GM_xmlhttpRequest",
        ));
    }
    let method = gm_method(&request.method)?;
    let url = gm_url(&request.url)?;
    let headers = gm_headers(&request.headers)?;
    let timeout = gm_timeout(request.timeout);
    let client = crate::net::client_builder()
        .timeout(timeout)
        .build()
        .map_err(|err| AppError::new("network", err.to_string()))?;
    let mut builder = client.request(method.clone(), url);
    if !headers.is_empty() {
        builder = builder.headers(headers);
    }
    if let Some(body) = request.body {
        if method != reqwest::Method::GET && method != reqwest::Method::HEAD {
            builder = builder.body(body);
        }
    }

    let progress: Option<tauri::ipc::Channel<GmProgress>> = request
        .on_progress
        .map(|channel| channel.channel_on(webview.clone()));
    let (cancel, _guard) = match request.id {
        Some(id) => {
            let cancel = Arc::new(GmCancel::default());
            gm_cancels().lock().insert(id, cancel.clone());
            (Some(cancel), Some(GmCancelGuard(id)))
        }
        None => (None, None),
    };
    let work = async {
        let response = builder.send().await.map_err(gm_transport_error)?;
        let status = response.status();
        let final_url = response.url().to_string();
        let mut header_text = String::new();
        for (name, value) in response.headers() {
            if let Ok(value) = value.to_str() {
                header_text.push_str(name.as_str());
                header_text.push_str(": ");
                header_text.push_str(value);
                header_text.push_str("\r\n");
            }
        }
        let bytes = gm_read_body(response, progress.as_ref()).await?;
        Ok(GmFetchResponse {
            status: status.as_u16(),
            status_text: status.canonical_reason().unwrap_or_default().to_string(),
            headers: header_text,
            text: String::from_utf8_lossy(&bytes).into_owned(),
            final_url,
        })
    };
    let Some(result) = gm_wait(work, cancel).await else {
        return Err(AppError::new("aborted", "GM_xmlhttpRequest was aborted"));
    };
    result
}

/// Stops a running GM_xmlhttpRequest by the id the loader gave it.
#[tauri::command]
pub fn gm_abort(state: State<'_, AppState>, token: String, id: u64) -> Result<bool, AppError> {
    if token.is_empty() || token != state.gm_token {
        crate::logging::warn("denied gm_abort: the token did not match");
        return Err(AppError::new(
            "untrusted",
            "only userscripts may use GM_xmlhttpRequest",
        ));
    }
    Ok(gm_cancel(id))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opening_a_download_never_builds_a_command_line() {
        // The bug this guards: `cmd /C start "" <path>` turned a file name a site chose
        // (`a&calc.exe`, kept as it is by `downloads::sanitize`) into a second command.
        // ShellExecute takes the path as a value of its own, so nothing in a name can be
        // read as a command; this fails if a command line ever comes back here.
        let source = include_str!("tools.rs");
        let body = source
            .split_once("pub(crate) fn shell_open")
            .expect("shell_open is in this file")
            .1;
        let body = body.split_once("\n}\n").expect("the function ends").0;
        let windows = body
            .split_once("#[cfg(not(windows))]")
            .expect("the function has a branch for each platform")
            .0;
        assert!(windows.contains("ShellExecuteW"), "{windows}");
        assert!(!windows.contains("Command::new"), "{windows}");
        assert!(!windows.contains("\"/C\""), "{windows}");
        assert!(!windows.contains("\"/c\""), "{windows}");
        // The other platforms hand the path to the opener as an argument of its own.
        assert!(body.contains(".arg(path)"), "{body}");
    }

    #[test]
    fn a_page_gets_a_share_of_the_log_and_no_more() {
        let mut share = LogShare::default();
        for _ in 0..LOG_LINES_PER_SECOND {
            assert_eq!(share.admit(100), (true, 0));
        }
        assert_eq!(share.admit(100), (false, 0));
        assert_eq!(share.admit(100), (false, 0));
        // The next second starts over, and says how many lines were dropped.
        assert_eq!(share.admit(101), (true, 2));
        assert_eq!(share.admit(101), (true, 0));
        // A second that was skipped counts as a fresh one, with nothing to report.
        assert_eq!(share.admit(103), (true, 0));
    }

    #[test]
    fn only_the_same_site_counts_as_a_pages_own() {
        assert!(same_origin("https://a.test/x", "https://a.test/y"));
        assert!(same_origin("https://A.test/x", "https://a.test/y"));
        assert!(same_origin("https://a.test:443/x", "https://a.test/y"));
        assert!(!same_origin("https://a.test/x", "http://a.test/y"));
        assert!(!same_origin("https://a.test/x", "https://b.test/y"));
        assert!(!same_origin("https://a.test/x", "https://a.test:8443/y"));
        assert!(!same_origin(
            "https://a.test.evil.test/x",
            "https://a.test/y"
        ));
        assert!(!same_origin("not a url", "https://a.test/y"));
    }

    #[test]
    fn open_dir_accepts_the_extension_folder_the_ui_asks_for() {
        let dirs = crate::paths::AppDirs::for_test(std::env::temp_dir().join("mix-open-dir"));
        let downloads = dirs.root.join("downloads");
        assert_eq!(
            open_dir_path(&dirs, &downloads, "extensions").unwrap(),
            dirs.crx
        );
        assert_eq!(open_dir_path(&dirs, &downloads, "crx").unwrap(), dirs.crx);
        assert_eq!(
            open_dir_path(&dirs, &downloads, "downloads").unwrap(),
            downloads
        );
        assert_eq!(
            open_dir_path(&dirs, &downloads, "elsewhere")
                .unwrap_err()
                .code,
            "bad_dir"
        );
    }

    #[test]
    fn gm_method_accepts_common_verbs_only() {
        assert_eq!(gm_method("").unwrap(), reqwest::Method::GET);
        assert_eq!(gm_method(" post ").unwrap(), reqwest::Method::POST);
        assert!(gm_method("CONNECT").is_err());
        assert!(gm_method("bad method").is_err());
    }

    #[test]
    fn gm_url_keeps_to_http_and_https() {
        assert_eq!(
            gm_url(" https://example.com/a ").unwrap().as_str(),
            "https://example.com/a"
        );
        assert!(gm_url("http://127.0.0.1:8080/").is_ok());
        assert!(gm_url("file:///C:/Windows/win.ini").is_err());
        assert!(gm_url("javascript:alert(1)").is_err());
        assert!(gm_url("not a url").is_err());
    }

    #[test]
    fn gm_headers_drop_the_ones_the_client_owns() {
        let mut input = std::collections::HashMap::new();
        input.insert("Host".to_string(), "evil.test".to_string());
        input.insert("Content-Length".to_string(), "999".to_string());
        input.insert("X-Test".to_string(), "ok".to_string());
        let headers = gm_headers(&input).unwrap();
        assert!(headers.get("host").is_none());
        assert!(headers.get("content-length").is_none());
        assert_eq!(headers.get("x-test").unwrap(), "ok");
        let mut broken = std::collections::HashMap::new();
        broken.insert("bad header".to_string(), "x".to_string());
        assert!(gm_headers(&broken).is_err());
    }

    #[test]
    fn gm_timeout_defaults_and_is_capped() {
        assert_eq!(gm_timeout(None), GM_TIMEOUT_DEFAULT);
        assert_eq!(gm_timeout(Some(0)), GM_TIMEOUT_DEFAULT);
        assert_eq!(gm_timeout(Some(5000)), std::time::Duration::from_secs(5));
        assert_eq!(gm_timeout(Some(999_999)), GM_TIMEOUT_MAX);
    }

    #[test]
    fn gm_abort_only_reaches_a_registered_request() {
        let cancel = Arc::new(GmCancel::default());
        gm_cancels().lock().insert(41, cancel.clone());
        let guard = GmCancelGuard(41);
        assert!(gm_cancel(41));
        assert!(cancel.aborted.load(Ordering::SeqCst));
        assert!(!gm_cancel(41), "a second abort has nothing left to stop");
        drop(guard);
        assert!(!gm_cancel(41), "the entry is gone once the request ends");
    }

    /// Serves one canned HTTP response on localhost and returns its url.
    fn gm_test_response(response: Vec<u8>) -> String {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let addr = listener.local_addr().expect("addr");
        std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut request = [0u8; 2048];
                let _ = stream.read(&mut request);
                let _ = stream.write_all(&response);
                let _ = stream.flush();
            }
        });
        format!("http://{addr}/")
    }

    fn gm_test_client() -> reqwest::Client {
        reqwest::Client::builder()
            .no_proxy()
            .build()
            .expect("client")
    }

    fn gm_test_body_with(
        client: &reqwest::Client,
        url: String,
        progress: Option<tauri::ipc::Channel<GmProgress>>,
    ) -> Result<Vec<u8>, AppError> {
        tauri::async_runtime::block_on(async move {
            let response = client.get(url).send().await.map_err(gm_transport_error)?;
            gm_read_body(response, progress.as_ref()).await
        })
    }

    fn gm_test_body(client: &reqwest::Client, url: String) -> Result<Vec<u8>, AppError> {
        gm_test_body_with(client, url, None)
    }

    #[test]
    fn gm_read_body_keeps_a_small_response() {
        let url = gm_test_response(
            b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nhello".to_vec(),
        );
        let body = gm_test_body(&gm_test_client(), url).expect("small body");
        assert_eq!(body, b"hello");
    }

    #[test]
    fn gm_read_body_refuses_an_oversized_content_length() {
        let header = format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            GM_FETCH_LIMIT + 1
        );
        let url = gm_test_response(header.into_bytes());
        let err = gm_test_body(&gm_test_client(), url).expect_err("must refuse");
        assert_eq!(err.code, "too_large");
        assert!(err.message.contains("4194305"), "{}", err.message);
    }

    #[test]
    fn gm_read_body_stops_at_the_limit_without_a_content_length() {
        let mut raw = Vec::new();
        raw.extend_from_slice(
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n",
        );
        let size = GM_FETCH_LIMIT + 1;
        raw.extend_from_slice(format!("{size:x}\r\n").as_bytes());
        raw.extend_from_slice(&vec![b'a'; size]);
        raw.extend_from_slice(b"\r\n0\r\n\r\n");
        let url = gm_test_response(raw);
        let err = gm_test_body(&gm_test_client(), url).expect_err("must refuse");
        assert_eq!(err.code, "too_large");
    }

    #[test]
    fn gm_read_body_reports_progress_chunks() {
        let url = gm_test_response(
            b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\nConnection: close\r\n\r\n0123456789"
                .to_vec(),
        );
        let seen = Arc::new(Mutex::new(Vec::new()));
        let sink = seen.clone();
        let channel: tauri::ipc::Channel<GmProgress> = tauri::ipc::Channel::new(move |body| {
            if let tauri::ipc::InvokeResponseBody::Json(json) = body {
                sink.lock().push(json);
            }
            Ok(())
        });
        let body = gm_test_body_with(&gm_test_client(), url, Some(channel)).expect("body");
        assert_eq!(body, b"0123456789");
        let raw = seen.lock().clone();
        assert!(!raw.is_empty(), "at least one progress event");
        let events: Vec<serde_json::Value> = raw
            .iter()
            .map(|json| serde_json::from_str(json).expect("json"))
            .collect();
        let last = events.last().expect("last event");
        assert_eq!(last["loaded"], 10);
        assert_eq!(last["total"], 10);
    }
}
