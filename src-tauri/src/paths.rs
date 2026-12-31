use std::path::{Path, PathBuf};

/// All writable state lives in <app root>/UserData.
#[derive(Debug, Clone)]
pub struct AppDirs {
    pub root: PathBuf,
    pub user_data: PathBuf,
    pub profile: PathBuf,
    /// The strip and the overlays: a second WebView2 environment.
    pub profile_ui: PathBuf,
    pub logs: PathBuf,
    pub downloads: PathBuf,
    pub extensions: PathBuf,
    pub diag: PathBuf,
    pub theme_assets: PathBuf,
    pub crx: PathBuf,
    /// The Gecko view's drop folder: Firefox builds of extensions, beside `crx/`.
    pub gecko_extensions: PathBuf,
    pub favicons_file: PathBuf,
    pub favicons_dir: PathBuf,
    pub scripts: PathBuf,
    pub settings_file: PathBuf,
    pub theme_file: PathBuf,
    pub session_file: PathBuf,
    pub history_file: PathBuf,
    pub bookmarks_file: PathBuf,
    pub permissions_file: PathBuf,
    pub zoom_file: PathBuf,
    pub fell_back: bool,
}

/// A window that was dragged out of another one runs as its own process.
///
/// It is a window like any other, so it shares `UserData/profile` with the window it
/// came from: the tab that was dragged out keeps the site it was signed in to. That is
/// safe because the tab is closed in the window it came from before the drag ends, and
/// because a WebView2 profile is per directory rather than per process - what is not
/// allowed is one directory being held by two processes at the same instant, and the
/// two never overlap: the new process opens it after the tab that owned it is gone.
pub fn instance_mode() -> bool {
    std::env::args().any(|arg| arg == "--instance")
}

impl AppDirs {
    pub fn resolve() -> Self {
        let root = app_root();
        let mut dirs = Self::under(&root);
        if !is_writable(&dirs.user_data) {
            let fallback = fallback_data_dir();
            dirs = Self::under(&fallback);
            dirs.fell_back = true;
        }
        dirs
    }

    /// A tree rooted somewhere of the test's choosing, with the same shape as the real one.
    ///
    /// `under` is private and `resolve` asks the filesystem where the executable lives, so a
    /// test that wants to exercise the drop-folder scanning has no other way to build one.
    #[cfg(test)]
    pub fn for_test(root: PathBuf) -> Self {
        Self::under(&root)
    }

    fn under(root: &Path) -> Self {
        let user_data = root.join("UserData");
        Self {
            root: root.to_path_buf(),
            profile: user_data.join("profile"),
            profile_ui: user_data.join("profile-ui"),
            logs: user_data.join("logs"),
            downloads: user_data.join("downloads"),
            extensions: user_data.join("extensions"),
            diag: user_data.join("diag"),
            theme_assets: user_data.join("theme"),
            settings_file: user_data.join("settings.json"),
            theme_file: user_data.join("theme.json"),
            session_file: user_data.join("session.json"),
            history_file: user_data.join("history.json"),
            bookmarks_file: user_data.join("bookmarks.json"),
            permissions_file: user_data.join("permissions.json"),
            zoom_file: user_data.join("zoom.json"),
            crx: root.join("crx"),
            gecko_extensions: root.join("gecko-extensions"),
            favicons_file: user_data.join("favicons.json"),
            favicons_dir: user_data.join("favicons"),
            scripts: root.join("javascript"),
            fell_back: false,
            user_data,
        }
    }

    /// Create the tree and the user facing drop folders.
    pub fn ensure(self) -> Self {
        for dir in [
            &self.user_data,
            &self.profile,
            &self.profile_ui,
            &self.logs,
            &self.downloads,
            &self.extensions,
            &self.diag,
            &self.theme_assets,
            &self.crx,
            &self.gecko_extensions,
            &self.scripts,
        ] {
            if let Err(err) = std::fs::create_dir_all(dir) {
                eprintln!("[paths] cannot create {}: {err}", dir.display());
            }
        }
        write_readme(&self.crx, CRX_README);
        write_readme(&self.gecko_extensions, GECKO_EXTENSIONS_README);
        write_readme(&self.scripts, SCRIPT_README);
        self
    }
}

const CRX_README: &str = "Drop unpacked MV3 extensions or .crx files here.\n\
Mix loads them on the next start. WebView2 requires an unpacked directory,\n\
so .crx files get unpacked into UserData/extensions/ first.\n";

const GECKO_EXTENSIONS_README: &str =
    "Drop unpacked Firefox extensions (the Firefox build, not the Chrome one) here.\n\
One folder per extension; a folder of the same name in crx/ is its Chrome build.\n\
Mix loads them in the Gecko view when the view opens; the Chrome build of the same\n\
extension goes in crx/ for WebView2.\n";

const SCRIPT_README: &str = "Drop *.user.js files here.\n\
Mix scans this folder on start and injects scripts by their @match rules.\n";

fn write_readme(dir: &Path, body: &str) {
    let file = dir.join("README.txt");
    if !file.exists() {
        let _ = std::fs::write(&file, body);
    }
}

fn is_writable(dir: &Path) -> bool {
    if std::fs::create_dir_all(dir).is_err() {
        return false;
    }
    let probe = dir.join(".write-probe");
    match std::fs::write(&probe, b"ok") {
        Ok(()) => {
            let _ = std::fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

fn app_root() -> PathBuf {
    #[cfg(target_os = "linux")]
    if let Ok(appimage) = std::env::var("APPIMAGE") {
        if let Some(dir) = Path::new(&appimage).parent() {
            return dir.to_path_buf();
        }
    }

    let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("."));
    let dir = exe
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));

    #[cfg(target_os = "macos")]
    if let Some(bundle) = dir
        .parent()
        .filter(|p| p.extension().is_some_and(|e| e == "app"))
    {
        if let Some(parent) = bundle.parent() {
            return parent.to_path_buf();
        }
    }

    dir
}

fn fallback_data_dir() -> PathBuf {
    #[cfg(windows)]
    if let Ok(base) = std::env::var("LOCALAPPDATA") {
        return PathBuf::from(base).join("Mix");
    }
    #[cfg(target_os = "macos")]
    if let Ok(home) = std::env::var("HOME") {
        return PathBuf::from(home).join("Library/Application Support/Mix");
    }
    #[cfg(target_os = "linux")]
    if let Ok(base) = std::env::var("XDG_DATA_HOME") {
        return PathBuf::from(base).join("mix");
    } else if let Ok(home) = std::env::var("HOME") {
        return PathBuf::from(home).join(".local/share/mix");
    }
    std::env::temp_dir().join("mix")
}
/// Reads one of this app's own json files, tolerating a byte order mark.
///
/// A BOM is what PowerShell's `Set-Content` and a few editors put at the front of a utf-8
/// file, and serde refuses the whole document over it: "expected value at line 1 column 1".
/// The app then treated the file as unreadable and moved it aside, which looks to the reader
/// like their history or settings vanished after they edited it by hand - and it has happened
/// here more than once, on permissions and on custom.css, each time patched at that one call
/// site. One helper, so the next file does not have to remember.
pub fn read_json(path: &Path) -> Option<String> {
    let raw = std::fs::read_to_string(path).ok()?;
    Some(raw.trim_start_matches('\u{feff}').to_string())
}

/// The sibling file a write goes through before it is renamed into place.
///
/// Shared by the buffered and the streaming write so a half-written file always has the same
/// name: if one of them left a differently named partial behind, `write_atomic` would happily
/// rename the other one's leftovers over a good file. The process id is part of the name
/// because a window dragged out of the browser writes the same files from a second process:
/// with one name for both, each process renamed whatever the other one had half written.
pub fn atomic_tmp(path: &Path) -> PathBuf {
    let suffix = path
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or("dat");
    path.with_extension(format!("{suffix}.{}.tmp", std::process::id()))
}

/// Writes through a sibling temporary file and renames it into place.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(dir)?;
    let tmp = atomic_tmp(path);
    {
        let mut file = std::fs::File::create(&tmp)?;
        std::io::Write::write_all(&mut file, bytes)?;
        let _ = file.sync_all();
    }
    std::fs::rename(&tmp, path)
}

/// A lock over one shared file, held until the guard is dropped.
///
/// A window dragged out of the browser runs as its own process on the same profile folder,
/// so two processes can reach the same json file at the same moment. `create_new` is the one
/// thing both platforms agree is atomic, and it is all this needs: whoever creates the lock
/// file first is inside, everybody else waits for it to be removed.
pub struct FileLock(PathBuf);

impl FileLock {
    /// How long to wait for whoever holds the lock, and when a lock whose holder died inside
    /// it is taken over. What it guards is a read, a merge and a write of at most a few
    /// hundred kilobytes, so ten seconds means nobody is home.
    const WAIT: std::time::Duration = std::time::Duration::from_secs(3);
    const STALE: std::time::Duration = std::time::Duration::from_secs(10);

    /// Takes the lock, or gives up and returns None: a save that cannot wait goes ahead
    /// without it rather than dropping what the reader just did.
    pub fn acquire(path: &Path) -> Option<Self> {
        let lock = lock_path(path);
        if let Some(dir) = lock.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let started = std::time::Instant::now();
        loop {
            match std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&lock)
            {
                Ok(mut file) => {
                    let _ = std::io::Write::write_all(
                        &mut file,
                        std::process::id().to_string().as_bytes(),
                    );
                    return Some(FileLock(lock));
                }
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
                    if stale(&lock) {
                        let _ = std::fs::remove_file(&lock);
                        continue;
                    }
                    if started.elapsed() >= Self::WAIT {
                        crate::logging::warn(&format!("gave up waiting for {}", lock.display()));
                        return None;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(15));
                }
                Err(_) => return None,
            }
        }
    }
}

impl Drop for FileLock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn lock_path(path: &Path) -> PathBuf {
    let suffix = path
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or("dat");
    path.with_extension(format!("{suffix}.lock"))
}

/// Whether a lock has been sitting there long enough that its holder is gone.
fn stale(lock: &Path) -> bool {
    std::fs::metadata(lock)
        .and_then(|meta| meta.modified())
        .map(|at| at.elapsed().unwrap_or_default() >= FileLock::STALE)
        .unwrap_or(false)
}

/// Writes a shared json file without dropping what another process changed.
///
/// `mine` is what this process holds now and `base` what it held when it last read or wrote
/// the file. Under the file's lock the disk copy is read again, `merge` folds this process's
/// changes - the difference between `mine` and `base` - into it, and the result is written
/// and stored in `base`. A file that is not there, or cannot be parsed, is taken to hold
/// `base`, so the result is `mine` either way. What comes back is what is now on disk.
pub fn save_shared<T, F>(
    path: &Path,
    mine: &T,
    base: &mut T,
    pretty: bool,
    merge: F,
) -> std::io::Result<T>
where
    T: serde::Serialize + serde::de::DeserializeOwned + Clone,
    F: FnOnce(&T, &T, T) -> T,
{
    let _lock = FileLock::acquire(path);
    let disk: T = read_json(path)
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_else(|| base.clone());
    let merged = merge(mine, base, disk);
    let bytes = if pretty {
        serde_json::to_vec_pretty(&merged)
    } else {
        serde_json::to_vec(&merged)
    }
    .map_err(std::io::Error::other)?;
    write_atomic(path, &bytes)?;
    *base = merged.clone();
    Ok(merged)
}

/// Whether two values are the same entry, compared by what is written for them.
fn same<T: serde::Serialize>(a: &T, b: &T) -> bool {
    serde_json::to_vec(a).ok() == serde_json::to_vec(b).ok()
}

/// Folds what changed between `base` and `mine` into `disk`, for a list with one entry per
/// key. What comes back keeps `mine`'s order, with the other side's additions after it.
///
/// An entry this process added or changed is kept. One it removed stays removed, whatever
/// the other process did with it since. An entry only the other process added or changed is
/// taken from `disk` - and when both sides changed the same key, `wins` decides which of the
/// two versions is kept.
pub fn merge_list<T, K, W>(mine: &[T], base: &[T], disk: &[T], key: K, wins: W) -> Vec<T>
where
    T: Clone + serde::Serialize,
    K: Fn(&T) -> String,
    W: Fn(&T, &T) -> bool,
{
    // Position by key, so a full history is one pass and not one pass per entry.
    let index = |list: &[T]| -> std::collections::HashMap<String, usize> {
        let mut map = std::collections::HashMap::with_capacity(list.len());
        for (at, entry) in list.iter().enumerate() {
            map.entry(key(entry)).or_insert(at);
        }
        map
    };
    let base_at = index(base);
    let mut out: Vec<T> = mine.to_vec();
    let mut out_at = index(&out);
    for entry in disk {
        let name = key(entry);
        let at_base = base_at.get(&name).copied();
        match out_at.get(&name).copied() {
            None => {
                // The other side has it and this one does not: either it was added over
                // there, or this process removed it. Only the first stays.
                if at_base.is_none() {
                    out_at.insert(name, out.len());
                    out.push(entry.clone());
                }
            }
            Some(at) => {
                let theirs_changed = at_base.map(|at| !same(&base[at], entry)).unwrap_or(true);
                let mine_changed = at_base.map(|at| !same(&base[at], &out[at])).unwrap_or(true);
                if theirs_changed && (!mine_changed || !wins(&out[at], entry)) {
                    out[at] = entry.clone();
                }
            }
        }
    }
    out
}

/// The same for a map: what this process added or changed goes in, what it removed comes
/// out, and what only the other process touched stays.
pub fn merge_map<V: Clone + PartialEq>(
    mine: &std::collections::BTreeMap<String, V>,
    base: &std::collections::BTreeMap<String, V>,
    disk: &std::collections::BTreeMap<String, V>,
) -> std::collections::BTreeMap<String, V> {
    let mut out = disk.clone();
    for (name, value) in mine {
        if base.get(name) == Some(value) {
            continue;
        }
        out.insert(name.clone(), value.clone());
    }
    for name in base.keys() {
        if !mine.contains_key(name) {
            out.remove(name);
        }
    }
    out
}

/// The same for a json object. An object that is not an object in both `mine` and `base`
/// is taken whole from `mine`.
pub fn merge_object(
    mine: &serde_json::Value,
    base: &serde_json::Value,
    disk: &serde_json::Value,
) -> serde_json::Value {
    let (Some(mine), Some(base)) = (mine.as_object(), base.as_object()) else {
        return mine.clone();
    };
    let mut out = disk.as_object().cloned().unwrap_or_default();
    for (name, value) in mine {
        if base.get(name) == Some(value) {
            continue;
        }
        out.insert(name.clone(), value.clone());
    }
    for name in base.keys() {
        if !mine.contains_key(name) {
            out.remove(name);
        }
    }
    serde_json::Value::Object(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_byte_order_mark_does_not_make_a_file_unreadable() {
        // PowerShell's Set-Content writes one, and serde refuses a whole document over it -
        // which the app then treated as a corrupt file and moved aside.
        let dir = std::env::temp_dir().join("mix-bom-read");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("with-bom.json");
        std::fs::write(&path, "\u{feff}{\"a\":1}").unwrap();

        let text = read_json(&path).expect("readable");
        assert!(!text.starts_with('\u{feff}'));
        let value: serde_json::Value = serde_json::from_str(&text).expect("parses");
        assert_eq!(value["a"], 1);

        // A file without one is unchanged, and a missing one is None rather than empty.
        let plain = dir.join("plain.json");
        std::fs::write(&plain, "{\"a\":2}").unwrap();
        assert_eq!(read_json(&plain).as_deref(), Some("{\"a\":2}"));
        assert!(read_json(&dir.join("nope.json")).is_none());
    }

    #[test]
    fn a_write_replaces_the_previous_file() {
        let dir = std::env::temp_dir().join("mix-atomic-write");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("state.json");
        write_atomic(&path, b"first").unwrap();
        write_atomic(&path, b"second").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "second");
        assert!(!atomic_tmp(&path).exists());
    }

    #[test]
    fn the_streaming_write_and_the_buffered_one_agree_on_the_temporary_name() {
        // They have to agree: a download streams into this file and then renames it, and if
        // the buffered write used a different name in the same folder, one of them would
        // rename the other's half-written file over a good one.
        let pid = std::process::id();
        let path = std::path::Path::new("pictures.zip");
        assert_eq!(
            atomic_tmp(path),
            std::path::PathBuf::from(format!("pictures.zip.{pid}.tmp"))
        );

        // A name with no extension still gets one, so two writers cannot collide on the
        // bare name itself.
        assert_eq!(
            atomic_tmp(std::path::Path::new("notes")),
            std::path::PathBuf::from(format!("notes.dat.{pid}.tmp"))
        );

        // Only the last extension is the suffix; the rest of the name is kept.
        assert_eq!(
            atomic_tmp(std::path::Path::new("a.tar.gz")),
            std::path::PathBuf::from(format!("a.tar.gz.{pid}.tmp"))
        );
    }

    #[test]
    fn a_second_writer_waits_for_the_first() {
        let dir = std::env::temp_dir().join("mix-file-lock");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("state.json");

        let first = FileLock::acquire(&path).expect("the lock is free");
        assert!(lock_path(&path).exists());
        let other = std::thread::spawn({
            let path = path.clone();
            move || FileLock::acquire(&path).is_some()
        });
        // The other thread is inside its wait; it must not be in before the lock is dropped.
        std::thread::sleep(std::time::Duration::from_millis(60));
        assert!(!other.is_finished());
        drop(first);
        assert!(other.join().unwrap(), "the lock is free again");
        assert!(!lock_path(&path).exists(), "the lock file is removed");
    }

    #[test]
    fn a_lock_nobody_holds_any_more_is_taken_over() {
        let dir = std::env::temp_dir().join("mix-file-lock-stale");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("state.json");
        // A process that died inside its save leaves the lock file behind. Old enough is
        // the only thing that can be told about it, so the test makes it old.
        std::fs::write(lock_path(&path), "1").unwrap();
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(60);
        std::fs::File::options()
            .write(true)
            .open(lock_path(&path))
            .unwrap()
            .set_modified(old)
            .unwrap();
        let lock = FileLock::acquire(&path).expect("taken over");
        drop(lock);
    }

    #[test]
    fn a_list_keeps_both_sides_and_neither_side_s_deletions() {
        #[derive(Debug, Clone, PartialEq, serde::Serialize)]
        struct Row {
            id: String,
            at: u32,
        }
        let row = |id: &str, at: u32| Row {
            id: id.to_string(),
            at,
        };
        let key = |r: &Row| r.id.clone();
        let newer = |a: &Row, b: &Row| a.at >= b.at;
        let base = [row("a", 1), row("b", 1), row("c", 1)];

        // This process removed "b" and added "d"; the other one added "e" and moved "c" on.
        let mine = [row("a", 1), row("c", 1), row("d", 5)];
        let disk = [row("a", 1), row("b", 1), row("c", 3), row("e", 2)];
        let merged = merge_list(&mine, &base, &disk, key, newer);
        assert_eq!(
            merged,
            vec![row("a", 1), row("c", 3), row("d", 5), row("e", 2)],
            "b stays removed, c takes the other side's version, e is kept"
        );

        // Both sides changed "a": the newer visit is the one that is kept.
        let mine = [row("a", 9)];
        let disk = [row("a", 4)];
        assert_eq!(
            merge_list(&mine, &base, &disk, key, newer),
            vec![row("a", 9)]
        );
        let mine = [row("a", 2)];
        let disk = [row("a", 4)];
        assert_eq!(
            merge_list(&mine, &base, &disk, key, newer),
            vec![row("a", 4)]
        );

        // A row this process did not touch is left exactly as the other side has it.
        let theirs = [row("a", 1), row("b", 1), row("c", 3), row("e", 2)];
        assert_eq!(
            merge_list(&base, &base, &theirs, key, newer),
            theirs.to_vec()
        );
    }

    #[test]
    fn a_map_keeps_both_sides_and_neither_side_s_deletions() {
        use std::collections::BTreeMap;
        let map = |pairs: &[(&str, i32)]| {
            pairs
                .iter()
                .map(|(name, value)| (name.to_string(), *value))
                .collect::<BTreeMap<String, i32>>()
        };
        let base = map(&[("a", 1), ("b", 1), ("c", 1)]);
        let mine = map(&[("a", 1), ("c", 2), ("d", 4)]);
        let disk = map(&[("a", 1), ("b", 1), ("c", 3), ("e", 5)]);
        assert_eq!(
            merge_map(&mine, &base, &disk),
            map(&[("a", 1), ("c", 2), ("d", 4), ("e", 5)]),
            "b stays removed, c is this side's, e is kept"
        );
        // Nothing changed here: the other side's file is the result.
        assert_eq!(merge_map(&base, &base, &disk), disk);
    }

    #[test]
    fn a_shared_file_is_written_with_both_sides_changes() {
        let dir = std::env::temp_dir().join("mix-shared-save");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("state.json");

        // What the other process wrote while this one was not looking.
        std::fs::write(&path, r#"{"a":1,"b":2}"#).unwrap();
        let mut base: serde_json::Value = serde_json::json!({"a": 1});
        let mine = serde_json::json!({"a": 1, "c": 3});
        let merged = save_shared(&path, &mine, &mut base, false, |mine, base, disk| {
            merge_object(mine, base, &disk)
        })
        .unwrap();
        assert_eq!(merged, serde_json::json!({"a": 1, "b": 2, "c": 3}));
        assert_eq!(base, merged, "the base is what is on disk now");
        let on_disk: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(on_disk, merged);
        assert!(!lock_path(&path).exists());

        // A file that is not there is taken to hold the base, so the result is `mine`.
        let missing = dir.join("missing.json");
        let mut base = serde_json::json!({"a": 1});
        let merged = save_shared(&missing, &mine, &mut base, true, |mine, base, disk| {
            merge_object(mine, base, &disk)
        })
        .unwrap();
        assert_eq!(merged, mine);
    }
}
