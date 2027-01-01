//! Every platform but Windows: the Gecko view embeds the window of a Firefox ESR runtime,
//! which is a Windows program Mix starts and reparented, so there is nothing to start and
//! every command says so.

#[path = "types.rs"]
mod types;

pub use types::{Extension, ExtensionFailure, Status};
const WHY: &str = "the Gecko view is available on Windows only";

/// A tab the runtime would be started with.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct StartTab {
    pub tab: String,
    pub url: String,
    pub active: bool,
}

/// The id of the first Gecko tab in a window. Nothing opens it off Windows, so no tab ever
/// carries it; the shape is the same there so callers need no `cfg`.
pub fn tab_id(window: &str) -> String {
    format!("{window}-tab-gecko")
}

pub fn tab_id_for(window: &str, n: u32) -> String {
    if n <= 1 {
        tab_id(window)
    } else {
        format!("{window}-tab-gecko-{n}")
    }
}

pub fn tab_number(id: &str) -> Option<u32> {
    if id.ends_with("-tab-gecko") {
        return Some(1);
    }
    let (prefix, number) = id.rsplit_once("-tab-gecko-")?;
    if prefix.is_empty() || number.starts_with('0') || !number.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    number.parse::<u32>().ok().filter(|n| *n > 1)
}

/// Whether an id is one of the Gecko tabs of some window.
pub fn is_tab(id: &str) -> bool {
    tab_number(id).is_some()
}

pub fn host_tab(id: &str) -> Option<String> {
    tab_number(id).map(|n| n.to_string())
}

pub fn mix_tab(window: &str, host: &str) -> Option<String> {
    let n = host.parse::<u32>().ok().filter(|n| *n >= 1)?;
    Some(tab_id_for(window, n))
}

pub fn open_tab(_tab: &str, _url: &str, _active: bool) -> Result<(), String> {
    Err(WHY.to_string())
}

pub fn close_tab(_tab: &str) -> Result<(), String> {
    Err(WHY.to_string())
}

pub fn select_tab(_tab: &str) -> Result<(), String> {
    Err(WHY.to_string())
}

pub fn order_tabs(_tabs: &[String]) -> Result<(), String> {
    Err(WHY.to_string())
}

pub fn start(_app: &tauri::AppHandle, _label: &str, _tabs: &[StartTab]) -> Result<(), String> {
    Err(WHY.to_string())
}

/// No host ever runs off Windows.
pub fn is_running() -> bool {
    false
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
