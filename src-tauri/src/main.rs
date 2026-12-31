#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod audio;
mod bili;
mod browser_reg;
mod com;
#[cfg(debug_assertions)]
mod debug;
mod diag;
mod downloads;
mod ext_live;
mod extensions;
mod favicons;
mod fetch;
mod fonts;
mod freeze;
#[cfg(windows)]
mod gecko;
// Everywhere else the Gecko view has no runtime to embed: the same module, with every
// command saying so.
#[cfg(not(windows))]
#[path = "gecko/unsupported.rs"]
mod gecko;
mod gesture;
mod ipc;
mod library;
mod logging;
mod mem;
mod net;
mod overlay;
mod paths;
mod permissions;
mod persist;
mod platform;
mod screenshot;
mod session;
mod sidebar;
mod snap;
mod state;
mod tabs;
mod theme;
mod thumbs;
mod translate;
mod tray;
mod userscripts;
mod window;
mod zoom;

use tauri::Manager;

/// Draws the app at 96 dpi when the settings ask for it.
///
/// `DPI_AWARENESS_CONTEXT_UNAWARE_GDISCALED` is the flavour that keeps text crisp: the
/// window is laid out in real pixels and Windows stretches the result, which is what a
/// reader who turns this on is asking for - every control the size it would be on a 100%
/// display, at the cost of a slightly softer picture on a scaled one.
///
/// The setting is read from the file rather than from the running state, because this has
/// to happen before the first window exists and the state is built later, inside `setup`.
fn apply_dpi_preference(settings_file: &std::path::Path) {
    #[cfg(windows)]
    {
        if !state::Settings::load(settings_file).ignore_system_dpi {
            return;
        }
        use windows::Win32::UI::HiDpi::{
            SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_UNAWARE_GDISCALED,
        };
        match unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_UNAWARE_GDISCALED) } {
            Ok(()) => logging::info("dpi: drawing at 96 dpi, the display's scaling is ignored"),
            Err(err) => logging::warn(&format!("dpi: cannot ignore the display's scaling: {err}")),
        }
    }
    #[cfg(not(windows))]
    {
        let _ = settings_file;
    }
}

/// Makes WebKitGTK send rendered frames through shared memory instead of DMA-BUF.
///
/// WebKitGTK 2.44+ shares frames with the window as DMA-BUF/GBM buffers by default. On
/// the virtual GPUs of a VM (vmwgfx on VirtualBox's VMSVGA, virtio-gpu under QEMU) a
/// mapped GBM buffer stops the next frame from being drawn (WebKit bug 333696): the page
/// paints one or two frames and then freezes. A transparent window never shows a picture
/// at all, and an opaque one freezes, so scrolling leaves white areas and a window that
/// was maximized or put in fullscreen keeps painting the old, smaller page although the
/// compositor did resize it - the drag lock that says the window really is maximized.
///
/// `WEBKIT_DMABUF_RENDERER_FORCE_SHM` keeps accelerated compositing and the alpha
/// channel (the overlays need it for their rounded corners and the gap beside the app
/// menu) while avoiding that buffer path. `WEBKIT_DISABLE_DMABUF_RENDERER` is the wrong
/// knob: newer WebKitGTK leaves its transport list empty and crashes on some pages
/// (WebKit bug 324730). Anything the reader set for the WebKit renderer is kept.
///
/// Must run before GTK and the first webview exist: WebKit reads these when the web
/// process starts.
#[cfg(target_os = "linux")]
fn configure_webkit_renderer() {
    let knobs = [
        "WEBKIT_DMABUF_RENDERER_FORCE_SHM",
        "WEBKIT_DISABLE_DMABUF_RENDERER",
        "WEBKIT_DISABLE_COMPOSITING_MODE",
    ];
    if let Some(name) = knobs
        .iter()
        .find(|name| std::env::var_os(*name).is_some_and(|value| !value.is_empty()))
    {
        logging::info(&format!(
            "webkit renderer: keeping the environment's {name} setting"
        ));
        return;
    }
    std::env::set_var("WEBKIT_DMABUF_RENDERER_FORCE_SHM", "1");
    logging::info(
        "webkit renderer: frames through shared memory (WEBKIT_DMABUF_RENDERER_FORCE_SHM=1)",
    );
}

/// Makes GTK use the X11 backend (through XWayland on a Wayland session) when one is
/// reachable, unless the reader chose a backend themselves.
///
/// On the native Wayland backend a client can neither read nor choose where a window
/// sits: every start is placed by the compositor (which is why the window showed up
/// sometimes in the corner and sometimes in the middle), `gtk_window_move` and
/// `center()` are ignored, and GDK reports (0, 0) for the origin. The X11 backend under
/// the same compositor lets Mix centre a new window, remember and restore its place, and
/// gives every child webview a real X window. Under a Wayland session Wayland is kept as
/// a second choice for a DISPLAY that cannot be opened; without a DISPLAY (pure Wayland
/// without XWayland) GTK's own choice is left alone.
///
/// On that X11 backend GTK 3 reads wheel input through XI2 smooth-scroll valuators, which
/// lose the first notch whenever the pointer enters the window or a child webview, and
/// after a right click, Alt+Tab or a key press (GTK issues 558, 3287 and 750994): page
/// wheel scrolling then works on every other try, the "sometimes it scrolls, sometimes it
/// does not" report. `GDK_CORE_DEVICE_EVENTS=1` routes the pointer through core X events,
/// where every notch is a discrete button 4/5 press and none is swallowed. It is only set
/// when X11 is among the chosen backends and the reader has not set it (setting
/// `GDK_BACKEND=wayland` opts back into Wayland and its smooth valuators).
///
/// Must run before GTK is initialised: GDK reads GDK_BACKEND, and on X11 these input
/// variables, when it opens the display.
#[cfg(target_os = "linux")]
fn configure_gdk_backend() {
    if std::env::var_os("GDK_BACKEND").is_some_and(|value| !value.is_empty()) {
        logging::info("gdk backend: keeping the environment's GDK_BACKEND setting");
    } else {
        let has_display = std::env::var_os("DISPLAY").is_some_and(|value| !value.is_empty());
        if !has_display {
            logging::info("gdk backend: no DISPLAY; leaving GTK's own choice to the session");
            return;
        }
        let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some_and(|value| !value.is_empty());
        // A comma-separated list is tried in order: x11 first, Wayland only if x11 cannot
        // open the display.
        let order = if wayland { "x11,wayland" } else { "x11" };
        std::env::set_var("GDK_BACKEND", order);
        logging::info(&format!(
            "gdk backend: {order}{}",
            if wayland {
                " (x11 through XWayland first: window positions and centring work there)"
            } else {
                ""
            }
        ));
    }

    let backend = std::env::var("GDK_BACKEND").unwrap_or_default();
    let uses_x11 = backend
        .split(',')
        .any(|name| name.trim().eq_ignore_ascii_case("x11"));
    if !uses_x11 {
        return;
    }
    if std::env::var_os("GDK_CORE_DEVICE_EVENTS").is_some() {
        logging::info("gdk input: keeping the environment's GDK_CORE_DEVICE_EVENTS setting");
        return;
    }
    std::env::set_var("GDK_CORE_DEVICE_EVENTS", "1");
    logging::info(
        "gdk input: core device events (GTK3 X11 XI2 drops the first wheel notch after a right click, Alt+Tab or entering the window)",
    );
}

fn main() {
    let dirs = paths::AppDirs::resolve().ensure();
    logging::init(&dirs.logs);
    logging::info(&format!(
        "mix v{} (git {})",
        env!("CARGO_PKG_VERSION"),
        env!("MIX_GIT")
    ));
    match tauri::webview_version() {
        Ok(version) => logging::info(&format!("webview runtime: {version}")),
        Err(err) => logging::warn(&format!("webview runtime version unavailable: {err}")),
    }

    // Before any window exists. Windows fixes a process's dpi awareness when it starts and
    // never re-decides it, so this is the only moment the setting can be honoured - which
    // is why the row that changes it says a restart is needed. Reading it here rather than
    // through `AppState` because the state is built inside `setup`, and `setup` runs after
    // the first window would have been created.
    apply_dpi_preference(&dirs.settings_file);

    // Before GTK opens a display: GDK reads this at initialisation.
    #[cfg(target_os = "linux")]
    configure_gdk_backend();

    // Before GTK or any webview exists: the renderer reads these at process start.
    #[cfg(target_os = "linux")]
    configure_webkit_renderer();

    let secondary = paths::instance_mode();
    let builder = tauri::Builder::default();
    let builder = if secondary {
        builder
    } else {
        builder.plugin(tauri_plugin_single_instance::init(|app, args, _cwd| {
            crate::logging::info("second instance forwarded to the running window");
            crate::window::show_or_focus(app);
            let url = args
                .iter()
                .find(|arg| arg.starts_with("http://") || arg.starts_with("https://"))
                .cloned();
            if let Some(url) = url {
                let handle = app.clone();
                tauri::async_runtime::spawn(async move {
                    let state = handle.state::<ipc::AppState>();
                    let Some(window) = handle.get_window(crate::window::PRIMARY) else {
                        return;
                    };
                    let _ =
                        ipc::tab_new(handle.clone(), window, state, Some(url), None, None).await;
                });
            }
        }))
    };
    builder
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            None,
        ))
        .setup(move |app| {
            let mut settings = state::Settings::load(&dirs.settings_file);
            let theme = theme::Theme::load(&dirs.theme_file);
            if settings.reset_extensions {
                match ext_live::forget_disabled_state(&dirs.profile) {
                    Ok(true) => logging::info("extension state cleared; extensions load again"),
                    Ok(false) => logging::info("extension state already clear"),
                    Err(err) => logging::warn(&format!("cannot clear extension state: {err}")),
                }
                settings.reset_extensions = false;
                if let Err(err) = settings.save(&dirs.settings_file) {
                    logging::warn(&format!(
                        "cannot save settings after extension reset: {err}"
                    ));
                }
            }
            let proxy_args = match settings.proxy_mode.as_str() {
                "off" => Some("--no-proxy-server".to_string()),
                "manual" if !settings.proxy_server.is_empty() => {
                    Some(format!("--proxy-server={}", settings.proxy_server))
                }
                _ => None,
            };
            if let Some(args) = &proxy_args {
                logging::info(&format!("proxy: {args}"));
            }
            crate::tabs::set_proxy_args(proxy_args);
            crate::net::set_proxy(&settings.proxy_mode, &settings.proxy_server);
            let ext_infos = extensions::scan(&dirs, &settings.disabled_extensions);
            if !extensions::engine_loads_extensions() && !ext_infos.is_empty() {
                logging::info(&format!(
                    "extensions: {} listed but not loaded ({})",
                    ext_infos.len(),
                    extensions::UNSUPPORTED_REASON
                ));
            }
            let scripts = userscripts::scan(&dirs.scripts);
            crate::tabs::apply_settings(&dirs, &settings);
            #[cfg(windows)]
            crate::gecko::prepare_startup(&dirs, &settings);
            app.manage(ipc::AppState::new(
                dirs.clone(),
                settings,
                theme,
                ext_infos,
                scripts,
            ));
            window::bootstrap(app)?;
            // Developer switch: open the Gecko view on this address at startup.
            #[cfg(windows)]
            if let Ok(url) = std::env::var("MIX_GECKO_OPEN") {
                let home = if url.is_empty() {
                    None
                } else {
                    Some(url.as_str())
                };
                if let Err(err) = crate::gecko::open(app.handle(), window::PRIMARY, home) {
                    logging::warn(&format!("gecko: {err}"));
                }
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            ipc::extension_live_list,
            ipc::window_control,
            ipc::window_drag,
            ipc::window_resize,
            ipc::tab_list,
            ipc::tab_select,
            ipc::tab_new,
            ipc::tab_pin,
            ipc::tab_close,
            ipc::tab_mute,
            ipc::drag_action,
            ipc::thumb_show,
            ipc::thumb_card,
            ipc::tab_screenshot,
            ipc::tab_navigate,
            ipc::tab_nav,
            ipc::theme_get,
            ipc::theme_apply,
            ipc::theme_revert,
            ipc::overlay_open,
            ipc::overlay_close,
            ipc::overlay_resize,
            ipc::ext_list,
            ipc::extension_set,
            ipc::group_add,
            ipc::group_toggle,
            ipc::group_style,
            ipc::group_dissolve,
            ipc::group_remove,
            ipc::thumb_stats,
            ipc::tab_menu,
            ipc::tab_search_all,
            ipc::tab_focus_any,
            ipc::download_pause,
            ipc::download_cancel,
            ipc::download_reveal,
            ipc::download_retry,
            ipc::download_reconcile,
            ipc::script_set_enabled,
            ipc::script_remove,
            ipc::script_list,
            ipc::script_read,
            ipc::script_save,
            ipc::script_menu_run,
            ipc::ui_log,
            ipc::gm_fetch,
            ipc::gm_abort,
            ipc::zoom_get,
            ipc::zoom_step,
            ipc::tab_print,
            ipc::window_fullscreen,
            ipc::app_clear_data,
            ipc::theme_export,
            ipc::theme_import,
            ipc::suggest_open,
            ipc::suggest_feed,
            ipc::suggest_active,
            ipc::suggest_refresh,
            ipc::overlay_toggle,
            ipc::download_url,
            ipc::find_in_page,
            ipc::find_result,
            ipc::find_status,
            ipc::translate_page_inplace,
            ipc::translate_state,
            ipc::translate_status,
            ipc::translate_restore,
            ipc::translate_done,
            ipc::translate_texts,
            ipc::translate_selection,
            ipc::translate_site,
            ipc::translate_site_state,
            ipc::translate_toggle,
            ipc::page_failed,
            ipc::tab_scroll,
            ipc::url_type,
            ipc::url_key,
            ipc::tab_move,
            ipc::tab_icon,
            ipc::tab_reopen,
            ipc::tab_closed_list,
            ipc::window_new,
            ipc::tab_pop_out,
            ipc::favicon_map,
            ipc::history_list,
            ipc::history_count,
            ipc::clear_data,
            ipc::history_remove,
            ipc::history_clear,
            ipc::bookmark_list,
            ipc::bookmark_toggle,
            ipc::bookmark_add,
            ipc::bookmark_import,
            ipc::bookmark_move,
            ipc::bookmark_set_folder,
            ipc::bookmark_update,
            ipc::bookmark_remove,
            ipc::diag_export,
            ipc::app_info,
            ipc::app_restart,
            ipc::proxy_state,
            ipc::app_quit,
            ipc::drag_probe,
            ipc::search_new_tab,
            ipc::shortcut,
            ipc::overlay_open_at,
            ipc::page_fullscreen,
            ipc::backup_export,
            ipc::backup_import,
            ipc::register_browser,
            ipc::clipboard_read,
            ipc::clipboard_write,
            ipc::chrome_fit,
            ipc::focus_page,
            ipc::chrome_menu,
            ipc::url_action,
            ipc::view_source,
            ipc::source_ready,
            ipc::source_get,
            ipc::save_page,
            ipc::page_ready,
            ipc::page_qr,
            ipc::reading_mode,
            ipc::article_ready,
            ipc::article_get,
            ipc::context_menu,
            ipc::bar_reveal,
            ipc::video_pip,
            ipc::video_download,
            ipc::bili_download,
            ipc::snap,
            ipc::settings_get,
            ipc::download_dir_get,
            ipc::download_dir_choose,
            ipc::download_dir_reset,
            ipc::font_list,
            ipc::settings_set,
            ipc::sidebar_resize,
            ipc::autostart_get,
            ipc::autostart_set,
            ipc::permission_request,
            ipc::permission_reply,
            ipc::permission_poll,
            ipc::permission_list,
            ipc::permission_forget,
            ipc::menu_context_get,
            ipc::download_list,
            ipc::download_open,
            ipc::download_clear,
            ipc::custom_css_open,
            ipc::open_dir,
            ipc::gecko_status,
            ipc::gecko_open,
            ipc::gecko_close,
            ipc::gecko_show,
            ipc::gecko_navigate,
            ipc::gecko_go_back,
            ipc::gecko_go_forward,
            ipc::gecko_reload,
            ipc::gecko_stop,
        ])
        .build(tauri::generate_context!())
        .expect("mix failed to start")
        .run(|app, event| {
            // The last state of this process is written on the way out, with a
            // timestamp, so the next launch restores the window closed last.
            if let tauri::RunEvent::Exit = event {
                #[cfg(windows)]
                crate::gecko::close();
                ipc::finalize_session(app);
            }
        });
}
