//! Every platform but Windows: the Gecko view embeds the window of a Firefox ESR runtime,
//! which is a Windows program Mix starts and reparented, so there is nothing to start and
//! every command says so.

#[path = "types.rs"]
mod types;

pub use types::Status;

const WHY: &str = "the Gecko view is available on Windows only";

pub fn open(_app: &tauri::AppHandle, _label: &str, _home: Option<&str>) -> Result<(), String> {
    Err(WHY.to_string())
}

pub fn close() {}

pub fn set_visible(_visible: bool) {}

pub fn status() -> Status {
    Status::default()
}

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
