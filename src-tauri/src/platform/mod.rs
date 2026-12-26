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
