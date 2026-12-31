use crate::ipc::AppState;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager};

/// A prompt that was never answered is not worth keeping around.
const PROMPT_TTL: Duration = Duration::from_secs(300);

/// One outstanding question, answered by polling.
pub struct Pending {
    /// Window whose page asked; the prompt is drawn there.
    pub window: String,
    /// The webview that asked. A prompt id is a number, so without this any page could
    /// collect - and by collecting it, decide - the answer to another site's question.
    pub caller: String,
    /// "origin|kind", remembered once the answer is collected.
    pub key: String,
    /// None until the user answers.
    pub answer: Option<bool>,
    pub at: Instant,
}

impl Pending {
    /// Whether this webview may collect the answer.
    pub fn belongs_to(&self, caller: &str) -> bool {
        self.caller == caller
    }
}

/// Bumped when the on-disk shape changes.
const SCHEMA: u32 = 1;

/// What `permissions.json` holds.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct DecisionsFile {
    schema_version: u32,
    /// "origin|kind" -> allow
    decisions: HashMap<String, bool>,
}

impl Default for DecisionsFile {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA,
            decisions: HashMap::new(),
        }
    }
}

#[derive(Default)]
pub struct PermissionStore {
    /// "origin|kind" -> allow
    pub decisions: Mutex<HashMap<String, bool>>,
    /// Outstanding prompts, keyed by "origin|kind".
    pub pending: Mutex<HashMap<u64, Pending>>,
    /// What this process last read from, or wrote to, `permissions.json`.
    synced: Mutex<HashMap<String, bool>>,
}

impl PermissionStore {
    /// Reads the answers this browser has given before.
    ///
    /// They used to live in memory only, so "Allow" meant "until Mix restarts" - and the
    /// site asked again the next day, which is not what the button says.
    pub fn load(path: &std::path::Path) -> Self {
        let mut decisions = HashMap::new();
        if let Ok(raw) = std::fs::read_to_string(path) {
            // A byte order mark is what an editor on Windows puts in front of a file it
            // saves, and serde reads it as the first character of a value. Refusing the
            // whole file because of it would silently drop every answer the user gave.
            let raw = raw.trim_start_matches('\u{feff}');
            match serde_json::from_str::<DecisionsFile>(raw) {
                Ok(file) if file.schema_version <= SCHEMA => decisions = file.decisions,
                Ok(_) => crate::logging::warn("permissions.json is newer than this build"),
                Err(err) => crate::logging::warn(&format!(
                    "permissions.json unreadable ({err}); starting empty"
                )),
            }
        }
        Self {
            decisions: Mutex::new(decisions.clone()),
            pending: Mutex::new(HashMap::new()),
            synced: Mutex::new(decisions),
        }
    }

    /// Writes the answers back. Small file, written whenever one changes.
    ///
    /// What changed here is folded into what is on disk: a window dragged out of the browser
    /// is its own process, and a plain write put back every answer the other process had
    /// given or forgotten since this one read the file.
    fn save(&self, path: &std::path::Path) {
        let sorted = |decisions: &HashMap<String, bool>| {
            decisions
                .iter()
                .map(|(key, allow)| (key.clone(), *allow))
                .collect::<std::collections::BTreeMap<String, bool>>()
        };
        let mine = DecisionsFile {
            schema_version: SCHEMA,
            decisions: self.decisions.lock().clone(),
        };
        let mut synced = self.synced.lock();
        let mut base = DecisionsFile {
            schema_version: SCHEMA,
            decisions: std::mem::take(&mut *synced),
        };
        let written =
            crate::paths::save_shared(path, &mine, &mut base, true, |mine, base, mut disk| {
                disk.decisions = crate::paths::merge_map(
                    &sorted(&mine.decisions),
                    &sorted(&base.decisions),
                    &sorted(&disk.decisions),
                )
                .into_iter()
                .collect();
                disk
            });
        *synced = base.decisions;
        drop(synced);
        if let Ok(file) = written {
            // Memory follows the file, without dropping an answer given while this was
            // being written.
            let mut decisions = self.decisions.lock();
            *decisions = crate::paths::merge_map(
                &sorted(&decisions),
                &sorted(&mine.decisions),
                &sorted(&file.decisions),
            )
            .into_iter()
            .collect();
        }
    }
}

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

/// The permissions this browser can ask about.
///
/// The prompt shows the kind's name verbatim, so a page that supplied its own wording could
/// make the dialog ask for something else entirely. These are the four the injected script
/// intercepts: `getUserMedia` (camera and microphone), `geolocation` and `Notification`.
pub const KINDS: [&str; 4] = ["camera", "microphone", "geolocation", "notifications"];

/// Whether this is a permission the browser knows how to ask about.
pub fn is_known_kind(kind: &str) -> bool {
    KINDS.contains(&kind)
}

pub fn key(origin: &str, kind: &str) -> String {
    format!("{origin}|{kind}")
}

pub fn remembered(app: &AppHandle, key: &str) -> Option<bool> {
    let state = app.state::<AppState>();
    let decisions = state.permissions.decisions.lock();
    decisions.get(key).copied()
}

pub fn remember(app: &AppHandle, key: &str, allow: bool) {
    let state = app.state::<AppState>();
    {
        let mut decisions = state.permissions.decisions.lock();
        decisions.insert(key.to_string(), allow);
    }
    state.permissions.save(&state.dirs.permissions_file);
}

/// Every answer this browser remembers, in a stable order, as the settings page draws them.
pub fn decisions(app: &AppHandle) -> Vec<serde_json::Value> {
    let state = app.state::<AppState>();
    let mut out: Vec<(String, bool)> = {
        let map = state.permissions.decisions.lock();
        map.iter()
            .map(|(key, allow)| (key.clone(), *allow))
            .collect()
    };
    out.sort();
    out.into_iter()
        .map(|(key, allow)| {
            let (origin, kind) = key.split_once('|').unwrap_or((key.as_str(), ""));
            serde_json::json!({ "origin": origin, "kind": kind, "allow": allow, "key": key })
        })
        .collect()
}

/// Forgets one answer, or all of them when no key is given.
pub fn forget(app: &AppHandle, key: Option<&str>) {
    let state = app.state::<AppState>();
    {
        let mut decisions = state.permissions.decisions.lock();
        match key {
            Some(key) => {
                decisions.remove(key);
            }
            None => decisions.clear(),
        }
    }
    state.permissions.save(&state.dirs.permissions_file);
    crate::logging::info(&format!(
        "permission decisions forgotten: {}",
        key.unwrap_or("all")
    ));
}

/// The id the next prompt will get. Taken first by a caller that has to name the prompt in
/// the overlay before the prompt itself is recorded.
pub fn next_id() -> u64 {
    NEXT_ID.fetch_add(1, Ordering::Relaxed)
}

pub fn open_prompt(app: &AppHandle, window: &str, key: &str, caller: &str) -> u64 {
    let id = next_id();
    open_prompt_with_id(app, id, window, key, caller);
    id
}

/// Records a pending prompt under an id the caller already used to open its overlay.
pub fn open_prompt_with_id(app: &AppHandle, id: u64, window: &str, key: &str, caller: &str) {
    let state = app.state::<AppState>();
    let mut pending = state.permissions.pending.lock();
    pending.retain(|_, prompt| prompt.at.elapsed() < PROMPT_TTL);
    pending.insert(
        id,
        Pending {
            window: window.to_string(),
            caller: caller.to_string(),
            key: key.to_string(),
            answer: None,
            at: Instant::now(),
        },
    );
}

/// Records the answer; the page collects it on its next poll.
pub fn answer(app: &AppHandle, id: u64, allow: bool) -> bool {
    let state = app.state::<AppState>();
    let mut pending = state.permissions.pending.lock();
    match pending.get_mut(&id) {
        Some(prompt) => {
            prompt.answer = Some(allow);
            true
        }
        None => false,
    }
}

/// The caller that asked prompt `id`, while the prompt is pending.
pub fn caller_of(app: &AppHandle, id: u64) -> Option<String> {
    let state = app.state::<AppState>();
    let pending = state.permissions.pending.lock();
    pending.get(&id).map(|prompt| prompt.caller.clone())
}

/// The answer, once; None means the user has not decided yet.
///
/// Only the webview that asked may collect it; for anybody else this is "not yet", and the
/// prompt stays open for the page that really has it on screen.
pub fn poll(app: &AppHandle, id: u64, caller: &str) -> Option<bool> {
    let (answer, key) = {
        let state = app.state::<AppState>();
        let pending = state.permissions.pending.lock();
        let prompt = pending.get(&id)?;
        if !prompt.belongs_to(caller) {
            crate::logging::warn(&format!(
                "permission poll for prompt {id} from {caller}, which did not ask"
            ));
            return None;
        }
        (prompt.answer?, prompt.key.clone())
    };
    remember(app, &key, answer);
    let state = app.state::<AppState>();
    state.permissions.pending.lock().remove(&id);
    Some(answer)
}

/// A prompt whose overlay closed without an answer counts as denied.
pub fn cancel_window(app: &AppHandle, window: &str) -> usize {
    let state = app.state::<AppState>();
    let mut pending = state.permissions.pending.lock();
    let mut cancelled = 0;
    for prompt in pending.values_mut() {
        if prompt.window == window && prompt.answer.is_none() {
            prompt.answer = Some(false);
            cancelled += 1;
        }
    }
    cancelled
}

/// Minimal percent encoding: only alphanumerics and a few safe characters survive.
pub fn encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_' | b':') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}
#[cfg(test)]
mod tests {
    use super::{encode, key, PermissionStore};

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("mix-permissions-{name}"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("dir");
        dir.join("permissions.json")
    }

    #[test]
    fn only_the_kinds_this_browser_asks_about_are_known() {
        // The prompt prints the kind verbatim - "«origin» wants to use «kind»" - so a page that
        // named its own wording could make the dialog ask for anything, and the reader could not
        // tell that from a real request.
        for kind in ["camera", "microphone", "geolocation", "notifications"] {
            assert!(
                super::is_known_kind(kind),
                "{kind} is one the browser asks about"
            );
        }
        for kind in [
            "",
            "camera ",
            "Camera",
            "your password",
            "microphone\"",
            "geolocation\nAllow",
        ] {
            assert!(!super::is_known_kind(kind), "{kind:?} must be refused");
        }
    }

    #[test]
    fn only_the_webview_that_asked_may_collect_the_answer() {
        let prompt = super::Pending {
            window: "w1".to_string(),
            caller: "w1-tab-3".to_string(),
            key: key("https://a.test", "camera"),
            answer: Some(true),
            at: std::time::Instant::now(),
        };
        assert!(prompt.belongs_to("w1-tab-3"));
        assert!(!prompt.belongs_to("w1-tab-4"));
        assert!(!prompt.belongs_to("w2-tab-3"));
    }

    #[test]
    fn keys_are_origin_scoped() {
        assert_eq!(key("https://a.test", "camera"), "https://a.test|camera");
        assert_ne!(
            key("https://a.test", "camera"),
            key("https://b.test", "camera")
        );
    }

    #[test]
    fn encodes_prompt_payload() {
        assert_eq!(encode("http://127.0.0.1:8767"), "http:%2F%2F127.0.0.1:8767");
        assert_eq!(encode("camera"), "camera");
    }

    #[test]
    fn an_answer_survives_a_restart() {
        let path = scratch("restart");
        let store = PermissionStore::default();
        {
            let mut decisions = store.decisions.lock();
            decisions.insert("https://a.test|camera".to_string(), true);
            decisions.insert("https://b.test|geolocation".to_string(), false);
        }
        store.save(&path);

        let reloaded = PermissionStore::load(&path);
        let decisions = reloaded.decisions.lock();
        assert_eq!(decisions.get("https://a.test|camera"), Some(&true));
        assert_eq!(decisions.get("https://b.test|geolocation"), Some(&false));
    }

    #[test]
    fn a_broken_file_starts_empty_instead_of_failing() {
        let path = scratch("broken");
        std::fs::write(&path, b"{ not json").expect("write");
        let store = PermissionStore::load(&path);
        assert!(store.decisions.lock().is_empty());
    }

    #[test]
    fn a_byte_order_mark_does_not_lose_the_answers() {
        let path = scratch("bom");
        let body = "\u{feff}{\"schema_version\":1,\"decisions\":{\"https://a.test|camera\":true}}";
        std::fs::write(&path, body.as_bytes()).expect("write");
        let store = PermissionStore::load(&path);
        assert_eq!(
            store.decisions.lock().get("https://a.test|camera"),
            Some(&true)
        );
    }
}
