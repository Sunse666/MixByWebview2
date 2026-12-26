//! Platform specific window behaviour that Tauri does not expose.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(windows)]
mod windows;

/// Adds a child webview to a window at a position and size.
///
/// On Windows this is Tauri's own `add_child`, which gives the webview its own native
/// child window that bounds can move. On Linux Tauri packs child webviews into the
/// window's GtkBox, so the webview is moved into a GtkFixed this module manages.
pub fn add_child<P, S>(
    window: &tauri::Window,
    builder: tauri::webview::WebviewBuilder<tauri::Wry>,
    position: P,
    size: S,
) -> tauri::Result<tauri::Webview>
where
    P: Into<tauri::Position>,
    S: Into<tauri::Size>,
{
    #[cfg(target_os = "linux")]
    {
        linux::add_child(window, builder, position.into(), size.into())
    }

    #[cfg(not(target_os = "linux"))]
    {
        window.add_child(builder, position, size)
    }
}

/// Sets the bounds of a child webview.
pub fn set_bounds(webview: &tauri::Webview, rect: tauri::Rect) -> tauri::Result<()> {
    #[cfg(target_os = "linux")]
    {
        linux::set_bounds(webview, rect)
    }

    #[cfg(not(target_os = "linux"))]
    {
        webview.set_bounds(rect)
    }
}

pub fn install_resize_borders(window: &tauri::Window) {
    #[cfg(windows)]
    windows::install(window);

    #[cfg(not(windows))]
    let _ = window;
}

/// Whether the window is maximized right now.
///
/// On Linux tao's cached value can lag or disagree with the compositor; GDK holds the
/// state the window actually has, so ask it while a webview inside the window can carry
/// the question to the GTK main thread. Every other platform, and a window whose state
/// cannot be read, keeps tao's answer.
pub fn is_maximized(webview: &tauri::Webview, window: &tauri::Window) -> tauri::Result<bool> {
    #[cfg(target_os = "linux")]
    {
        if let Some((maximized, _)) = linux::window_state(webview) {
            return Ok(maximized);
        }
    }
    let _ = webview;
    window.is_maximized()
}

/// Whether the window is fullscreen right now, read the same way as [`is_maximized`].
///
/// tao's `is_fullscreen` is only the last value Mix asked for, not what the compositor
/// did, so a refused request or leaving fullscreen through the window manager made the
/// next F11 need two presses. GDK knows the real fullscreen flag.
pub fn is_fullscreen(webview: &tauri::Webview, window: &tauri::Window) -> tauri::Result<bool> {
    #[cfg(target_os = "linux")]
    {
        if let Some((_, fullscreen)) = linux::window_state(webview) {
            return Ok(fullscreen);
        }
    }
    let _ = webview;
    window.is_fullscreen()
}

/// The desktop's window-positioning backend on Linux (`wayland`, `x11`, ...), for logs.
#[cfg(target_os = "linux")]
pub fn display_backend() -> &'static str {
    linux::display_backend()
}

/// Probes the desktop's display backend on the GTK main thread, so [`display_backend`]
/// and [`positions_available`] can answer later from worker threads without touching GDK.
#[cfg(target_os = "linux")]
pub fn probe_display() {
    linux::probe_backend();
}

/// Whether this desktop lets a window know and choose its screen position.
///
/// Wayland does not: the compositor places every new toplevel, ignores move requests and
/// reports (0, 0) as the origin. Mix then restores only the size and lets the compositor
/// place the window. Linux-only; other platforms always have real positions.
#[cfg(target_os = "linux")]
pub fn positions_available() -> bool {
    linux::positions_available()
}

/// The window's top-left corner on the desktop, from the platform's own source.
///
/// On Linux tao's `outer_position` comes from `GdkWindow::frame_extents()`, whose origin
/// is the shadow margin of a client-decorated window - always (0, 0) for Mix - so every
/// session was saved at the corner and every restore asked for it. GDK reports the real
/// origin under X11; on Wayland there is none to report, so `None` is returned instead
/// of a made-up corner. Every other platform keeps tao's answer.
pub fn window_position(
    webview: Option<&tauri::Webview>,
    window: &tauri::Window,
) -> Option<(i32, i32)> {
    #[cfg(target_os = "linux")]
    {
        let scale = window.scale_factor().unwrap_or(1.0);
        webview.and_then(|webview| linux::window_position(webview, scale))
    }

    #[cfg(not(target_os = "linux"))]
    {
        let _ = webview;
        window.outer_position().ok().map(|p| (p.x, p.y))
    }
}

/// Puts one child webview directly underneath another.
pub fn place_below(webview: &tauri::Webview, above: &tauri::Webview) {
    #[cfg(target_os = "linux")]
    {
        linux::place_below(webview, above);
    }

    #[cfg(windows)]
    windows::place_below(webview, above);

    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = webview;
        let _ = above;
    }
}

/// Takes the picture-in-picture window out of the taskbar.
pub fn hide_pip_from_taskbar() {
    #[cfg(windows)]
    windows::hide_pip_from_taskbar();
}
