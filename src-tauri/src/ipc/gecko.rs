//! The commands of the Gecko view: starting its host, driving its page and reading what it
//! is doing. Only app pages may call them, and only the main window has the view: a second
//! window would want a second host, and one profile can only be open once.

use super::*;

fn gecko(error: String) -> AppError {
    AppError::new("gecko", error)
}

/// What the view is doing; empty when no host is running.
#[tauri::command]
pub async fn gecko_status(webview: tauri::Webview) -> Result<crate::gecko::Status, AppError> {
    require_trusted(&webview)?;
    Ok(crate::gecko::status())
}

/// Starts the host, embeds its window into the main window and shows it. An address loads
/// right away, in the page the host already has when it was running.
#[tauri::command]
pub async fn gecko_open(
    app: AppHandle,
    webview: tauri::Webview,
    window: tauri::Window,
    home: Option<String>,
) -> Result<(), AppError> {
    require_trusted(&webview)?;
    let label = window.label().to_string();
    if label != crate::window::PRIMARY {
        return Err(gecko("the Gecko view lives in the main window".to_string()));
    }
    crate::gecko::open(&app, &label, home.as_deref()).map_err(gecko)
}

/// Stops the host. Its window goes with it.
#[tauri::command]
pub async fn gecko_close(webview: tauri::Webview) -> Result<(), AppError> {
    require_trusted(&webview)?;
    crate::gecko::close();
    Ok(())
}

/// Shows or hides the window of the running host, for a tab that is selected or not.
#[tauri::command]
pub async fn gecko_show(webview: tauri::Webview, visible: bool) -> Result<(), AppError> {
    require_trusted(&webview)?;
    crate::gecko::set_visible(visible);
    Ok(())
}

/// Loads an address in the page of the view.
#[tauri::command]
pub async fn gecko_navigate(webview: tauri::Webview, url: String) -> Result<(), AppError> {
    require_trusted(&webview)?;
    let url = url.trim();
    if url.is_empty() {
        return Err(gecko("there is no address to load".to_string()));
    }
    crate::gecko::navigate(url).map_err(gecko)
}

/// Goes back one step in the history of the page.
#[tauri::command]
pub async fn gecko_go_back(webview: tauri::Webview) -> Result<(), AppError> {
    require_trusted(&webview)?;
    crate::gecko::go_back().map_err(gecko)
}

/// Goes forward one step in the history of the page.
#[tauri::command]
pub async fn gecko_go_forward(webview: tauri::Webview) -> Result<(), AppError> {
    require_trusted(&webview)?;
    crate::gecko::go_forward().map_err(gecko)
}

/// Loads again what the page shows.
#[tauri::command]
pub async fn gecko_reload(webview: tauri::Webview) -> Result<(), AppError> {
    require_trusted(&webview)?;
    crate::gecko::reload().map_err(gecko)
}

/// Stops the page that is loading.
#[tauri::command]
pub async fn gecko_stop(webview: tauri::Webview) -> Result<(), AppError> {
    require_trusted(&webview)?;
    crate::gecko::stop().map_err(gecko)
}
