//! Every platform but Windows: the Gecko view embeds the window of a Firefox ESR runtime,
//! which is a Windows program Mix starts and reparented, so there is nothing to start and
//! every command says so.

#[path = "types.rs"]
mod types;

pub use types::{Extension, ExtensionFailure, Status};
const WHY: &str = "the Gecko view is available on Windows only";

/// The id of the tab that shows the Gecko view in a window. Nothing opens it off Windows,
/// so no tab ever carries it; the shape is the same there so callers need no `cfg`.
pub fn tab_id(window: &str) -> String {
    format!("{window}-tab-gecko")
}

/// Whether an id is the Gecko tab of some window.
pub fn is_tab(id: &str) -> bool {
    id.ends_with("-tab-gecko")
}

pub fn open(_app: &tauri::AppHandle, _label: &str, _home: Option<&str>) -> Result<(), String> {
    Err(WHY.to_string())
}

pub fn close() {}

pub fn set_visible(_visible: bool) {}

pub fn navigate(_url: &str) -> Result<(), String> {
    Err(WHY.to_string())
}

pub fn go_back() -> Result<(), String> {
    Err(WHY.to_string())
}

pub fn go_forward() -> Result<(), String> {
    Err(WHY.to_string())
}

pub fn reload() -> Result<(), String> {
    Err(WHY.to_string())
}

pub fn stop() -> Result<(), String> {
    Err(WHY.to_string())
}

/// What a view that cannot exist is doing: nothing.
pub fn status() -> Status {
    Status::default()
}

pub fn install_extension(_path: &str) -> Result<(), String> {
    Err(WHY.to_string())
}

pub fn set_zoom(_level: f64) -> Result<(), String> {
    Err(WHY.to_string())
}

pub fn find(_text: &str, _backward: bool, _restart: bool) -> Result<(), String> {
    Err(WHY.to_string())
}

pub fn print_page() -> Result<(), String> {
    Err(WHY.to_string())
}

pub fn bind_shortcuts(_combos: Vec<String>) -> Result<(), String> {
    Err(WHY.to_string())
}

pub fn set_muted(_muted: bool) -> Result<(), String> {
    Err(WHY.to_string())
}

pub fn screenshot(_full: bool) -> Result<(), String> {
    Err(WHY.to_string())
}

pub fn download_to(_id: u64, _path: &str) -> Result<(), String> {
    Err(WHY.to_string())
}

pub fn download_cancel(_id: u64) -> Result<(), String> {
    Err(WHY.to_string())
}

pub fn permission_answer(_id: u64, _allow: bool) -> Result<(), String> {
    Err(WHY.to_string())
}

pub fn exit_fullscreen() -> Result<(), String> {
    Err(WHY.to_string())
}
