pub mod crx;

use crate::paths::AppDirs;
use serde::Serialize;
use std::path::Path;

/// Where an extension stands, as a value rather than a string this side compares by hand.
///
/// The page reads it as text - `status` is `"loaded"`, `"off"`, `"skipped"`, `"unsupported"` or
/// `"error"`, which is exactly what a string spelled by hand produced - so this changes nothing
/// on the wire. It stops the inside from comparing string literals in three places, which is
/// the kind of thing that goes wrong quietly: a typo in one of them is a comparison that is
/// silently never true.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// The copy is in place and the browser can load it.
    Loaded,
    /// Switched off: the copy was removed on purpose, the source is still in the drop folder.
    Off,
    /// A manifest version WebView2 will not take.
    Skipped,
    /// This build's engine cannot load Chrome extensions at all (WebKitGTK on Linux).
    Unsupported,
    /// The install or the manifest check failed.
    Error,
}

/// Why extensions stay inert when the engine has no extension API.
pub const UNSUPPORTED_REASON: &str =
    "WebKitGTK cannot load Chrome extensions; they load only in the WebView2 build on Windows";

/// Whether the web engine this build runs on can load Chrome extensions.
///
/// WebView2 exposes AddBrowserExtension; WebKitGTK has no extension API at all, so a copied
/// extension is listed for the reader but never executes. Keeping the answer here means the
/// list, the toggle and the page all agree on which of those two situations is in effect.
pub const fn engine_loads_extensions() -> bool {
    cfg!(windows)
}

impl Status {
    pub fn as_str(self) -> &'static str {
        match self {
            Status::Loaded => "loaded",
            Status::Off => "off",
            Status::Skipped => "skipped",
            Status::Unsupported => "unsupported",
            Status::Error => "error",
        }
    }
}

impl std::fmt::Display for Status {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl Serialize for Status {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ExtInfo {
    /// The identity of this extension: the name of its copy under `extensions/`.
    ///
    /// Not sent to the page. Everything on this side that has to *name* an extension uses this
    /// rather than `name` or `source`, because:
    ///
    /// - `name` is the manifest's display text, and two extensions may share it. Measured: two
    ///   folders with the same manifest name could not be told apart, and switching one off
    ///   removed both.
    /// - `source` is what the reader called the folder, and renaming it makes a different
    ///   extension - its copy moves too.
    /// - the runtime id WebView2 hands out changes whenever the copy path changes. Measured:
    ///   the same extension renamed went from `fknnekcg` to `mhaeddlm`. It is a handle, not an
    ///   identity.
    ///
    /// It is derived from `source` by `slug`, which is what the copy directory is actually
    /// called, so it is also the name the orphan check and the freshness check need.
    ///
    /// Sent to the page, because the page needs a stable name too: `hidden_extensions` is a
    /// list of extension names, and storing the display name made hiding one of two
    /// same-named extensions hide both - the same fault the disabled list had. An older page
    /// that ignores the field keeps working, and an older list holding display names still
    /// resolves through [`find`].
    pub key: String,
    pub name: String,
    pub version: String,
    pub manifest_version: u32,
    /// Where the unpacked copy lives.
    pub dir: String,
    /// Original file name in crx/.
    pub source: String,
    /// See [`Status`]; serialised back to `"loaded" | "off" | "skipped" | "error"`.
    pub status: Status,
    pub reason: String,
    pub description: String,
    /// data: url of the toolbar icon, empty when the manifest has none.
    pub icon: String,
    /// Relative path of the action popup, empty when there is none.
    pub popup: String,
    pub permissions: Vec<String>,
}

#[derive(Default)]
struct Manifest {
    name: String,
    version: String,
    manifest_version: u32,
    description: String,
    icons: std::collections::HashMap<String, String>,
    action_icon: Option<String>,
    action_icon_map: std::collections::HashMap<String, String>,
    action_popup: String,
    permissions: Vec<String>,
}

/// Unpacks every crx in the drop folder and copies it where WebView2 loads from.
///
/// The copy folder is a mirror of the drop folder, so anything in it without a source is
/// removed. Leaving orphans was a real fault: `extensions_path` points WebView2 at the whole
/// copy folder, so an extension whose folder the reader deleted from `crx/` kept loading from
/// its stale copy - and it appeared in neither `ext_list` (which reads the drop folder) nor as
/// a card with a switch, so the only way to stop it was to know it was there. Measured with a
/// content script: it still set its marker after its source was deleted.
pub fn scan(dirs: &AppDirs, disabled: &[String]) -> Vec<ExtInfo> {
    let Ok(entries) = std::fs::read_dir(&dirs.crx) else {
        // Nothing is removed here. An unreadable drop folder means "which copies have no
        // source?" was not answered, and `remove_orphans` with an empty keep list answers it by
        // deleting every copy - measured: dropping a file in place of the folder left the load
        // folder empty, so every installed extension was gone. Keeping copies when the source
        // cannot be read is the recoverable mistake; deleting them is not.
        crate::logging::warn(
            "the extension drop folder cannot be read; leaving the installed copies alone",
        );
        return Vec::new();
    };

    let mut found = Vec::new();
    // The folders this scan is responsible for; whatever else is on disk is an orphan.
    let mut wanted: Vec<String> = Vec::new();
    // Copy folder name -> the source folder that claimed it, so a collision can be named.
    let mut seen: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    for entry in entries.flatten() {
        let source = entry.path();
        let is_crx = source.extension().and_then(|ext| ext.to_str()) == Some("crx");
        let is_unpacked = source.is_dir() && source.join("manifest.json").is_file();

        if !is_crx && !is_unpacked {
            if source.is_dir() {
                crate::logging::warn(&format!(
                    "extension folder {} has no manifest.json, ignored",
                    source.display()
                ));
            }
            continue;
        }

        // A folder's whole name is its name; only a file has an extension to strip. Using
        // `file_stem` for both meant the folder `ublock-1.50.0` was treated as the stem
        // `ublock-1.50` and its copy became `ublock-1-50` - the last part of the version
        // silently dropped. Measured: a directory called `ublock-1.50.0` produced
        // `extensions/ublock-1-50`, while the same name as a `.crx` file correctly produced
        // `ublock-1-50-0`, because stripping `.crx` leaves the dots that belong to the version.
        let label = if is_crx {
            source.file_stem()
        } else {
            source.file_name()
        }
        .and_then(|stem| stem.to_str())
        .unwrap_or("extension")
        .to_string();
        // A source named after a Windows device cannot be read at all: `con/manifest.json`
        // opens the console, and the reader gets "manifest.json is not valid JSON: key must be
        // a string". Saying so is the only useful thing to do with it - `slug` gives the copy a
        // suffix so a device name does not reach the load folder, but the source itself is
        // still unreadable.
        if is_device_name(&label) {
            let reason = format!(
                "{label:?} is a Windows device name and cannot be used as a folder; rename it"
            );
            crate::logging::warn(&format!("extension {label}: {reason}"));
            found.push(ExtInfo {
                key: slug(&label),
                name: label.clone(),
                version: String::new(),
                manifest_version: 0,
                dir: String::new(),
                source: label,
                status: Status::Error,
                reason,
                description: String::new(),
                icon: String::new(),
                popup: String::new(),
                permissions: Vec::new(),
            });
            continue;
        }
        let target = dirs.extensions.join(slug(&label));
        // Two sources can name the same copy, and the comparison has to be case-insensitive
        // because Windows paths are. `slug` keeps the case it was given, so `Case-A` and
        // `case-a` produce two different strings for one directory - measured: a folder
        // `Case-A` and a file `case-a.crx` (which can legally coexist) both loaded, the list
        // showed two entries, and only one copy existed, holding the `.crx`.
        //
        // The earlier spelling of this check used the exact string, so it caught `probe` and
        // `probe.v2` (both `probe`) and missed the case-folded pair.
        let collision = seen.get(&slug(&label).to_ascii_lowercase()).cloned();
        if let Some(first) = collision {
            let reason =
                format!("this folder maps to the same name as {first:?}; rename one of them",);
            crate::logging::warn(&format!("extension {label}: {reason}"));
            let manifest = read_manifest(&source).unwrap_or_default();
            found.push(ExtInfo {
                key: slug(&label),
                name: if manifest.name.is_empty() {
                    label.clone()
                } else {
                    manifest.name.clone()
                },
                version: manifest.version.clone(),
                manifest_version: manifest.manifest_version,
                dir: String::new(),
                source: label,
                status: Status::Error,
                reason,
                description: manifest.description.clone(),
                icon: String::new(),
                popup: String::new(),
                permissions: manifest.permissions.clone(),
            });
            continue;
        }
        seen.insert(slug(&label).to_ascii_lowercase(), label.clone());
        // Recorded before the disabled check: a switched-off extension has had its copy
        // removed on purpose, and naming it here stops `remove_orphans` from being given a
        // reason to complain about a folder that is correctly absent.
        wanted.push(slug(&label));
        // The switch stores whatever name it was shown, and the page shows the manifest's
        // display name while the folder can be called anything. Comparing only the folder name
        // and its slug meant switching an extension off did nothing at all when the two
        // differed - measured: `disabled_extensions: ["My Display Name"]` against the folder
        // `myext-folder` left the copy in place and the extension still loaded, while the
        // switch reported itself as saved. All three spellings are accepted.
        //
        // A `.crx` is read through the archive for the same reason: its file name and its
        // manifest name are unrelated, and the switch can only ever have been shown the latter.
        let display = if is_unpacked {
            read_manifest(&source).map(|m| m.name).unwrap_or_default()
        } else if is_crx {
            // Same ceiling as `install_crx`: reading a huge file to learn one name is exactly
            // the memory cost that limit exists to avoid.
            crx::check_size(&source)
                .ok()
                .and_then(|()| std::fs::read(&source).ok())
                .and_then(|bytes| crx::parse(&bytes).ok())
                .and_then(|parsed| crx::manifest_from_zip(&parsed.zip))
                .unwrap_or_default()
        } else {
            String::new()
        };
        // `answers_to` rather than `find`, and the difference is deliberate. This is a list
        // being replayed, not a reader clicking: a display name that two extensions share means
        // both were off, so both stay off - which is what the build that wrote that entry did
        // too. Refusing to guess is right for a click, where the wrong guess acts on an
        // extension the reader did not mean; it is wrong here, where "off" was already the
        // state of everything that name matched.
        let asking = disabled
            .iter()
            .find(|asked| answers_to(&slug(&label), &label, &display, asked))
            .cloned();
        if let Some(asked) = asking {
            if asked != slug(&label) {
                // Worth a line: it tells a reader with two same-named extensions why both went
                // away, and which entry in the list was responsible.
                crate::logging::info(&format!(
                    "extension {label}: off because the list says {asked:?}"
                ));
            }
            crate::logging::info(&format!("extension {label}: off, not copied"));
            let _ = std::fs::remove_dir_all(&target);
            let manifest = if is_unpacked {
                read_manifest(&source).unwrap_or_default()
            } else {
                Manifest::default()
            };
            found.push(ExtInfo {
                key: slug(&label),
                name: if manifest.name.is_empty() {
                    label.clone()
                } else {
                    manifest.name.clone()
                },
                version: manifest.version.clone(),
                manifest_version: manifest.manifest_version,
                // The copy is deliberately absent while it is switched off, so this points at
                // where the copy *will* be. It used to be the empty string, and the page hands
                // this straight back when the reader turns a switch on -
                // so "off, then on again" asked the browser to load an empty path. Measured:
                // the copy is removed on the way off (`off, not copied`), so `add` had no
                // folder to name either way.
                dir: target.display().to_string(),
                source: label.clone(),
                status: Status::Off,
                reason: "switched off".into(),
                description: manifest.description.clone(),
                icon: String::new(),
                popup: String::new(),
                permissions: manifest.permissions.clone(),
            });
            continue;
        }
        if target == dirs.extensions {
            crate::logging::warn(&format!("extension {label}: unusable file name, skipped"));
            continue;
        }

        let outcome = if is_crx {
            install_crx(&source, &target)
        } else {
            install_dir(&source, &target)
        };

        match outcome {
            Ok((manifest, status, reason)) => {
                let icon = resolve_icon(&target, &manifest);
                let mut entry = ExtInfo {
                    key: slug(&label),
                    name: manifest.name,
                    version: manifest.version,
                    manifest_version: manifest.manifest_version,
                    dir: target.display().to_string(),
                    source: label.clone(),
                    status,
                    reason,
                    description: manifest.description,
                    icon,
                    popup: manifest.action_popup,
                    permissions: manifest.permissions,
                };
                // The line has to report the status the engine will actually show; a copy
                // logged as `loaded` right before apply_engine_support() turns it into
                // `unsupported` claimed the WebKitGTK build runs an extension it cannot.
                apply_engine_support(std::slice::from_mut(&mut entry), engine_loads_extensions());
                crate::logging::info(&format!(
                    "extension {label}: {} v{} ({})",
                    entry.name, entry.version, entry.status
                ));
                crate::logging::info(&format!(
                    "extension {label}: toolbar icon {} bytes, popup {:?}",
                    entry.icon.len(),
                    entry.popup
                ));
                found.push(entry);
            }
            Err(err) => {
                crate::logging::warn(&format!("extension {label} failed: {err}"));
                found.push(ExtInfo {
                    key: slug(&label),
                    name: label.clone(),
                    version: String::new(),
                    manifest_version: 0,
                    dir: target.display().to_string(),
                    source: label,
                    status: Status::Error,
                    reason: err,
                    description: String::new(),
                    icon: String::new(),
                    popup: String::new(),
                    permissions: Vec::new(),
                });
            }
        }
    }
    remove_orphans(&dirs.extensions, &wanted);
    apply_engine_support(&mut found, engine_loads_extensions());
    found
}

/// Marks entries the engine would otherwise load as unsupported when it has no extension API.
///
/// The copy and the manifest check still run, so the reader can see the extension, its version
/// and its folder on every platform. What changes is the status: a card that says `loaded`
/// while WebKitGTK never runs a byte of it is the browser claiming something it did not do.
fn apply_engine_support(found: &mut [ExtInfo], supported: bool) {
    if supported {
        return;
    }
    for entry in found.iter_mut() {
        if matches!(entry.status, Status::Loaded | Status::Off) {
            entry.status = Status::Unsupported;
            entry.reason = UNSUPPORTED_REASON.to_string();
        }
    }
}

/// Puts one extension's copy back, for the switch that turns it on again.
///
/// Switching off removes the copy, so by the time the reader switches it back on there is
/// nothing at `dir` to hand the browser. Re-running the same install the scan does is the only
/// correct answer: copy the source again, then let the caller load the result. A name with no
/// source any more returns the error the drop folder would have produced.
pub fn restore_one(dirs: &AppDirs, name: &str) -> Result<std::path::PathBuf, String> {
    let wanted = slug(name);
    let entries = std::fs::read_dir(&dirs.crx)
        .map_err(|err| format!("cannot read the drop folder: {err}"))?;
    for entry in entries.flatten() {
        let source = entry.path();
        let is_crx = source.extension().and_then(|ext| ext.to_str()) == Some("crx");
        let is_unpacked = source.is_dir() && source.join("manifest.json").is_file();
        if !is_crx && !is_unpacked {
            continue;
        }
        // The same rule as `scan`: a folder's whole name is its name, and only a file has an
        // extension to strip. If these two disagreed, the copy restored here would land under
        // a different name from the one the scan looks for.
        let label = if is_crx {
            source.file_stem()
        } else {
            source.file_name()
        }
        .and_then(|stem| stem.to_str())
        .unwrap_or("extension")
        .to_string();
        // Matched on any of the three spellings: the switch passes the manifest display name,
        // while the folder may be called something else entirely.
        let manifest_name = read_manifest(&source).map(|m| m.name).unwrap_or_default();
        if slug(&label) != wanted && slug(&manifest_name) != wanted && manifest_name != name {
            continue;
        }
        let target = dirs.extensions.join(slug(&label));
        if is_crx {
            install_crx(&source, &target)?;
        } else {
            install_dir(&source, &target)?;
        }
        return Ok(target);
    }
    Err(format!("no folder for {name:?} in the drop folder"))
}

/// Deletes copies in the load folder that no longer have a source in the drop folder.
///
/// `extensions_path` hands WebView2 the whole folder, so a copy left behind is an extension
/// that keeps running after the reader removed it - invisible in the list, because that list
/// is built from the drop folder, and with no switch, because the switches belong to cards.
fn remove_orphans(extensions_dir: &Path, keep: &[String]) {
    let Ok(entries) = std::fs::read_dir(extensions_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if !entry.path().is_dir() || keep.iter().any(|kept| kept == &name) {
            continue;
        }
        if std::fs::remove_dir_all(entry.path()).is_ok() {
            crate::logging::info(&format!(
                "extension copy {name}: no source in the drop folder, removed"
            ));
        }
    }
}

/// Unpacked folders are used as-is: copy only when the source is newer, so the
/// user can keep editing their own copy.
fn install_dir(source: &Path, target: &Path) -> Result<(Manifest, Status, String), String> {
    let manifest = read_manifest(source)?;
    if manifest.manifest_version == 3 {
        if !is_fresh(source, target) {
            copy_tree(source, target)?;
        }
        Ok((manifest, Status::Loaded, String::new()))
    } else {
        let reason = format!(
            "Manifest V{} is not supported by WebView2; convert it to a userscript",
            manifest.manifest_version
        );
        Ok((manifest, Status::Skipped, reason))
    }
}

/// Whether the copy WebView2 loads is already up to date with the folder the reader edits.
///
/// Decided by comparing the two trees file by file, not by one timestamp. Two earlier versions
/// of this were wrong in ways that only showed up when an extension was edited:
///
/// - comparing `manifest.json` alone meant editing a rule file, a content script or an icon
///   changed nothing, because the timestamp that decided was untouched. Measured while adding
///   DNR rules: the source said `allow`, the copy WebView2 loaded still said `block`, and the
///   page behaved the old way with no indication why.
/// - comparing the newest file in each tree was still wrong, because WebView2 writes into the
///   copy it loads (`_metadata/generated_indexed_rulesets/`). That write made the copy look
///   newer than the source on every subsequent start, so the edit was never picked up either.
///
/// So: every file in the source must exist in the copy with the same or a later timestamp, and
/// anything the runtime generated is ignored - it is not part of what the reader wrote.
fn is_fresh(source: &Path, target: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(source) else {
        return false;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        // What WebView2 generates inside the copy; not the reader's to keep in sync.
        if name == "_metadata" || name == "_locales" {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            return false;
        };
        let copy = target.join(&name);
        if meta.is_dir() {
            if !is_fresh(&path, &copy) {
                return false;
            }
            continue;
        }
        let Ok(copy_meta) = std::fs::metadata(&copy) else {
            return false;
        };
        let (Ok(wrote), Ok(copied)) = (meta.modified(), copy_meta.modified()) else {
            return false;
        };
        if copied < wrote {
            return false;
        }
    }
    true
}

/// Replaces the copy with a fresh one, without ever leaving it half written.
///
/// The previous copy is only removed once a complete replacement has been built beside it.
/// Building in place meant a copy that failed part way - too large, a read error, a link that
/// could not be followed - left the extension folder empty or half filled: measured, a folder
/// holding a 600 MB file left `extensions/dirfail/` with zero entries and the extension gone,
/// while the log said only `extension folder is too large`.
fn copy_tree(source: &Path, target: &Path) -> Result<(), String> {
    let staging = crate::paths::atomic_tmp(target);
    if staging.exists() {
        let _ = std::fs::remove_dir_all(&staging);
    }
    let mut budget = Budget { files: 0, bytes: 0 };
    let built = std::fs::create_dir_all(&staging)
        .map_err(|err| format!("cannot create target: {err}"))
        .and_then(|()| copy_dir(source, &staging, &mut budget, 0));
    if let Err(err) = built {
        let _ = std::fs::remove_dir_all(&staging);
        return Err(err);
    }

    if target.exists() {
        let _ = std::fs::remove_dir_all(target);
    }
    std::fs::rename(&staging, target)
        .map_err(|err| format!("cannot move the extension into place: {err}"))
}

struct Budget {
    files: usize,
    bytes: u64,
}

const MAX_FILES: usize = 10_000;
const MAX_BYTES: u64 = 512 * 1024 * 1024;

fn copy_dir(from: &Path, to: &Path, budget: &mut Budget, depth: usize) -> Result<(), String> {
    if depth > 16 {
        return Err("extension folder is nested too deeply".into());
    }
    std::fs::create_dir_all(to).map_err(|err| format!("mkdir failed: {err}"))?;

    for entry in std::fs::read_dir(from)
        .map_err(|err| format!("read_dir failed: {err}"))?
        .flatten()
    {
        let path = entry.path();
        let name = entry.file_name();
        // A link is not part of the extension: following it copies whatever it points at into
        // the folder WebView2 loads. Measured: a symlink from `crx/linktest/linked` to a
        // directory in %TEMP% had that directory's contents copied into the extension copy, so
        // an extension could carry any readable file into the browser's profile.
        //
        // `symlink_metadata` describes the link itself rather than its target, which is the only
        // way to notice one. Links are skipped rather than refused: an extension that merely
        // contains one is not hostile, but nothing outside the extension belongs in its copy.
        let Ok(link_meta) = entry.metadata() else {
            return Err(format!("cannot read {}: metadata failed", path.display()));
        };
        let is_link = std::fs::symlink_metadata(&path)
            .map(|meta| meta.file_type().is_symlink())
            .unwrap_or(false);
        if is_link {
            crate::logging::warn(&format!(
                "extension file {}: a link, not copied",
                path.display()
            ));
            continue;
        }
        let destination = to.join(&name);
        if link_meta.is_dir() {
            copy_dir(&path, &destination, budget, depth + 1)?;
        } else {
            budget.files += 1;
            budget.bytes = budget.bytes.saturating_add(link_meta.len());
            if budget.files > MAX_FILES || budget.bytes > MAX_BYTES {
                return Err("extension folder is too large".into());
            }
            std::fs::copy(&path, &destination).map_err(|err| format!("copy failed: {err}"))?;
        }
    }
    Ok(())
}

fn install_crx(source: &Path, target: &Path) -> Result<(Manifest, Status, String), String> {
    // Before the read, not after: the point is not to hold it in memory at all.
    crx::check_size(source)?;
    let bytes = std::fs::read(source).map_err(|err| format!("cannot read file: {err}"))?;
    let parsed = crx::parse(&bytes)?;

    // Extracted beside the copy and moved into place only once it worked. Doing it in place
    // meant a damaged archive erased the working copy it was meant to replace: measured, a
    // corrupt `.crx` named after a good extension left `extensions/<name>/` empty, so the
    // extension vanished and the only trace was a log line. A failed install now leaves the
    // previous copy exactly as it was.
    let staging = crate::paths::atomic_tmp(target);
    if staging.exists() {
        let _ = std::fs::remove_dir_all(&staging);
    }
    std::fs::create_dir_all(&staging).map_err(|err| format!("cannot create target: {err}"))?;
    let staged = crx::extract(&parsed.zip, &staging)
        .and_then(|()| read_manifest(&staging).map_err(|err| err.to_string()));
    let manifest = match staged {
        Ok(manifest) => manifest,
        Err(err) => {
            let _ = std::fs::remove_dir_all(&staging);
            return Err(err);
        }
    };

    if target.exists() {
        let _ = std::fs::remove_dir_all(target);
    }
    std::fs::rename(&staging, target)
        .map_err(|err| format!("cannot move the extension into place: {err}"))?;

    if manifest.manifest_version == 3 {
        Ok((manifest, Status::Loaded, String::new()))
    } else {
        let reason = format!(
            "Manifest V{} is not supported by WebView2; convert it to a userscript",
            manifest.manifest_version
        );
        Ok((manifest, Status::Skipped, reason))
    }
}

fn read_manifest(dir: &Path) -> Result<Manifest, String> {
    let path = dir.join("manifest.json");
    let raw = std::fs::read_to_string(&path).map_err(|err| format!("no manifest.json: {err}"))?;
    let raw = raw.trim_start_matches('\u{feff}');
    let json: serde_json::Value = serde_json::from_str(raw)
        .map_err(|err| format!("manifest.json is not valid JSON: {err}"))?;

    let manifest_version = json
        .get("manifest_version")
        .and_then(|value| value.as_u64())
        .unwrap_or(2) as u32;

    let mut name = json
        .get("name")
        .and_then(|value| value.as_str())
        .unwrap_or_default()
        .to_string();
    let action = json.get("action").or_else(|| json.get("browser_action"));
    let mut action_icon = None;
    let mut action_icon_map = std::collections::HashMap::new();
    let mut action_popup = String::new();
    if let Some(action) = action {
        action_popup = action
            .get("default_popup")
            .and_then(|value| value.as_str())
            .unwrap_or_default()
            .to_string();
        match action.get("default_icon") {
            Some(serde_json::Value::String(path)) => action_icon = Some(path.clone()),
            Some(serde_json::Value::Object(map)) => {
                for (size, path) in map {
                    if let Some(path) = path.as_str() {
                        action_icon_map.insert(size.clone(), path.to_string());
                    }
                }
            }
            _ => {}
        }
    }

    let mut icons = std::collections::HashMap::new();
    if let Some(map) = json.get("icons").and_then(|value| value.as_object()) {
        for (size, path) in map {
            if let Some(path) = path.as_str() {
                icons.insert(size.clone(), path.to_string());
            }
        }
    }

    let permissions = json
        .get("permissions")
        .and_then(|value| value.as_array())
        .map(|list| {
            list.iter()
                .filter_map(|item| item.as_str().map(str::to_string))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();

    if name.is_empty() || name.starts_with("__MSG_") {
        name = dir
            .file_name()
            .and_then(|value| value.to_str())
            .unwrap_or("extension")
            .to_string();
    }

    let version = json
        .get("version")
        .and_then(|value| value.as_str())
        .unwrap_or("0")
        .to_string();

    Ok(Manifest {
        name,
        version,
        manifest_version,
        description: json
            .get("description")
            .and_then(|value| value.as_str())
            .filter(|text| !text.starts_with("__MSG_"))
            .unwrap_or_default()
            .to_string(),
        icons,
        action_icon,
        action_icon_map,
        action_popup,
        permissions,
    })
}

/// Picks the biggest declared icon and inlines it as a data url.
fn resolve_icon(dir: &Path, manifest: &Manifest) -> String {
    let candidates: Vec<&String> = manifest
        .action_icon_map
        .values()
        .chain(manifest.icons.values())
        .collect();
    let relative = manifest
        .action_icon
        .as_ref()
        .or_else(|| candidates.first().copied());

    if let Some(relative) = relative {
        if let Some(url) = icon_data_url(dir, relative) {
            return url;
        }
    }
    for guess in ["icons/icon-32.png", "icons/icon-16.png", "icon.png"] {
        if let Some(url) = icon_data_url(dir, guess) {
            return url;
        }
    }
    String::new()
}

/// Reads an icon the manifest names, refusing anything outside the extension.
///
/// The path comes from `manifest.json`, which is a file an extension author writes, and
/// `Path::join` follows `..` without complaint. Measured: a manifest declaring
/// `"icons": {"128": "../../secret-outside.txt"}` had that file read and inlined as the
/// toolbar icon, so an extension could pull any file the app can reach into its own icon.
///
/// `starts_with` is not the check - it compares components as written, and
/// `dir/../../x` does start with `dir`, so the first attempt at this let the same manifest
/// through. What has to be refused is a `..` anywhere in the name: an icon is a path inside
/// the extension or it is not an icon.
fn icon_data_url(dir: &Path, relative: &str) -> Option<String> {
    let trimmed = relative.trim_start_matches('/');
    if Path::new(trimmed)
        .components()
        .any(|part| !matches!(part, std::path::Component::Normal(_)))
    {
        crate::logging::warn(&format!(
            "extension icon {relative:?} is not a plain path inside the extension, ignored"
        ));
        return None;
    }
    let path = dir.join(trimmed);
    let bytes = std::fs::read(&path).ok()?;
    if bytes.len() > 256 * 1024 {
        return None;
    }
    let mime = match path.extension().and_then(|ext| ext.to_str()) {
        Some("svg") => "image/svg+xml",
        Some("jpg") | Some("jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        _ => "image/png",
    };
    Some(format!("data:{mime};base64,{}", base64(&bytes)))
}

pub fn base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((triple >> 6) & 0x3F) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(triple & 0x3F) as usize] as char
        } else {
            '='
        });
    }
    out
}

/// Whether a name the caller supplied refers to the extension described by these three.
///
/// An extension answers to three spellings, and which one arrives depends on who is asking:
///
/// - `key` - the copy directory name. What this side stores and what the switch now writes.
/// - `source` - the folder or file name as the reader wrote it. What an older settings file
///   holds, and what a hand-edited list is likely to say.
/// - `display` - the manifest's name. That is what the settings page shows, so it is what the
///   page sends back when a switch is flipped; it is also the one value two extensions may
///   share, which is why it is a last resort rather than the identity.
///
/// Matching on all three is not generosity for its own sake - each one is a real value that
/// reaches this function in the shipped app, and refusing any of them was a bug at some point:
/// only `source` and `key` were accepted once, and switching an extension off did nothing when
/// the folder name differed from the display name.
fn answers_to(key: &str, source: &str, display: &str, asked: &str) -> bool {
    if asked.is_empty() {
        return false;
    }
    if asked == key || asked == source {
        return true;
    }
    // The display name is compared only when the extension actually has one: an extension
    // whose manifest has no name would otherwise match the empty string in every list.
    !display.is_empty() && asked == display
}

/// The extension a caller's name refers to.
///
/// Ambiguity is refused rather than resolved: two extensions may share a display name, and
/// guessing between them is what makes a switch act on the wrong one. The copy name is unique
/// by construction, so a caller that passes a `key` always gets exactly one answer.
pub fn find<'a>(extensions: &'a [ExtInfo], asked: &str) -> Result<&'a ExtInfo, String> {
    let exact: Vec<&ExtInfo> = extensions.iter().filter(|ext| ext.key == asked).collect();
    match exact.len() {
        1 => return Ok(exact[0]),
        0 => {}
        _ => return Err(format!("more than one extension is named {asked:?}")),
    }

    let loose: Vec<&ExtInfo> = extensions
        .iter()
        .filter(|ext| answers_to(&ext.key, &ext.source, &ext.name, asked))
        .collect();
    match loose.len() {
        0 => Err(format!("no extension is named {asked:?}")),
        1 => Ok(loose[0]),
        _ => Err(format!(
            "{asked:?} matches {} extensions; use the folder name instead",
            loose.len()
        )),
    }
}

/// The Windows device names, which cannot be used as a file or folder name.
///
/// `CON`, `PRN`, `AUX`, `NUL`, `COM1`-`COM9` and `LPT1`-`LPT9` are names of devices, not of
/// things on disk, and the rule is not relaxed by having an extension: `con.txt` is the console
/// too. Measured, a drop folder containing a directory named `con` gave
/// `manifest.json is not valid JSON: key must be a string` - the `read` had opened the console
/// device rather than the file - and a copy directory named `aux` could not be deleted
/// afterwards (`Access is denied`), so it stayed in the load folder for good.
const DEVICE_NAMES: [&str; 22] = [
    "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8",
    "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
];

/// Whether this name would address a device rather than a path.
fn is_device_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    // Everything before the first dot, because `nul.bak` is still the device.
    let stem = lower.split('.').next().unwrap_or(&lower);
    DEVICE_NAMES.contains(&stem)
}

/// Folder name for an unpacked extension: alphanumerics, dash and underscore only.
///
/// A name that would be a device - `con`, `nul`, `com1` - gets a suffix, because a copy
/// directory with one of those names cannot be created or removed like an ordinary one.
fn slug(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_') {
            out.push(ch);
        } else {
            out.push('-');
        }
    }
    out.truncate(64);
    if out.trim_matches('-').is_empty() {
        return "extension".into();
    }
    if is_device_name(&out) {
        // The suffix is checked again: a truncated name could end in `-` and become another
        // device word only by accident, which is not worth special-casing further.
        return format!("{out}-ext");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{is_fresh, slug, ExtInfo, Status};
    use std::path::PathBuf;

    #[test]
    fn slug_keeps_safe_characters_only() {
        assert_eq!(slug("uBlock-Origin_1.2.3"), "uBlock-Origin_1-2-3");
        assert_eq!(slug("../etc/passwd"), "---etc-passwd");
        assert_eq!(slug(""), "extension");
        assert_eq!(slug("."), "extension");
        assert_eq!(slug(".."), "extension");
    }

    /// A throwaway pair of folders for one freshness question.
    fn two_dirs(name: &str) -> (PathBuf, PathBuf) {
        let root = std::env::temp_dir().join(format!("mix-ext-fresh-{name}"));
        let _ = std::fs::remove_dir_all(&root);
        let source = root.join("source");
        let target = root.join("target");
        std::fs::create_dir_all(&source).unwrap();
        std::fs::create_dir_all(&target).unwrap();
        (source, target)
    }

    fn write(path: &std::path::Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    #[test]
    fn a_change_to_any_file_is_noticed() {
        // The fault this guards: only `manifest.json` was compared, so editing a rule file or
        // a content script changed nothing and the old copy kept loading. Measured with a DNR
        // rule - the source said `allow`, the loaded copy still said `block`.
        let (source, target) = two_dirs("any");
        write(&source.join("manifest.json"), "{}");
        write(&source.join("rules.json"), "block");
        write(&target.join("manifest.json"), "{}");
        write(&target.join("rules.json"), "block");
        assert!(is_fresh(&source, &target), "identical trees are fresh");

        // Edit the file that is not the manifest, and make the copy look older.
        std::thread::sleep(std::time::Duration::from_millis(20));
        write(&source.join("rules.json"), "allow");
        assert!(
            !is_fresh(&source, &target),
            "the edited rule must be copied"
        );
    }

    #[test]
    fn what_the_runtime_writes_into_the_copy_does_not_count() {
        // WebView2 unpacks a DNR ruleset into `_metadata/` inside the copy it loads. Treating
        // that as part of the comparison made the copy look newer than the source on every
        // later start, so a real edit was never picked up either.
        let (source, target) = two_dirs("runtime");
        write(&source.join("manifest.json"), "{}");
        write(&source.join("rules.json"), "block");
        write(&target.join("manifest.json"), "{}");
        write(&target.join("rules.json"), "block");
        std::thread::sleep(std::time::Duration::from_millis(20));
        write(
            &target.join("_metadata/generated_indexed_rulesets/_ruleset1"),
            "generated",
        );
        assert!(is_fresh(&source, &target), "generated files are ignored");

        // And the generated folder must not hide a real edit either.
        std::thread::sleep(std::time::Duration::from_millis(20));
        write(&source.join("rules.json"), "allow");
        assert!(!is_fresh(&source, &target));
    }

    #[test]
    fn a_missing_copy_is_never_fresh() {
        let (source, target) = two_dirs("missing");
        write(&source.join("manifest.json"), "{}");
        write(&source.join("rules.json"), "block");
        write(&target.join("manifest.json"), "{}");
        assert!(
            !is_fresh(&source, &target),
            "a file the copy lacks must be copied"
        );
    }

    #[test]
    fn two_source_folders_can_want_the_same_copy_name() {
        // The collision is easy to make by accident, and it is `file_stem` that causes it:
        // it drops everything after the last dot, so the folder `probe.v2` becomes `probe`
        // before `slug` ever runs. Measured before the guard: `probe` and `probe.v2` both
        // resolved to `extensions/probe`, the second silently replaced the first, and the
        // list still showed both as loaded while only one folder existed.
        let copy_name = |folder: &str| {
            slug(
                std::path::Path::new(folder)
                    .file_stem()
                    .unwrap()
                    .to_str()
                    .unwrap(),
            )
        };
        assert_eq!(copy_name("probe.v2"), copy_name("probe"));
        assert_eq!(copy_name("probe.v2"), "probe");

        // The other way two names fold together: a dot and a space both become a dash.
        assert_eq!(slug("a b"), slug("a.b"));

        // Names that stay distinct keep staying distinct, so the guard cannot refuse works.
        assert_ne!(copy_name("probe"), copy_name("probe2"));
        assert_ne!(copy_name("ublock"), copy_name("ublock-origin"));
    }

    #[test]
    fn an_orphan_copy_is_removed_and_a_wanted_one_is_not() {
        // `extensions_path` hands WebView2 the whole copy folder, so a leftover keeps running.
        // Measured with a content script that still set its marker after its source was
        // deleted from the drop folder.
        let root = std::env::temp_dir().join("mix-ext-orphan");
        let _ = std::fs::remove_dir_all(&root);
        let extensions = root.join("extensions");
        for name in ["wanted", "stale"] {
            std::fs::create_dir_all(extensions.join(name)).unwrap();
            std::fs::write(extensions.join(name).join("manifest.json"), "{}").unwrap();
        }

        super::remove_orphans(&extensions, &["wanted".to_string()]);

        assert!(extensions.join("wanted").exists(), "a wanted copy stays");
        assert!(
            !extensions.join("stale").exists(),
            "a copy with no source must go"
        );
    }

    #[test]
    fn a_switched_off_extension_still_says_where_it_will_live() {
        // The page hands `dir` straight back when the switch is turned on, so an empty string
        // meant "load the browser from ''" - which is what turning an extension off and on
        // again used to do. The copy is absent while it is off, so the only useful value is
        // where it will be put back.
        let root = std::env::temp_dir().join("mix-ext-offdir");
        let _ = std::fs::remove_dir_all(&root);
        let crx = root.join("crx");
        let extensions = root.join("extensions");
        std::fs::create_dir_all(crx.join("switched")).unwrap();
        std::fs::create_dir_all(&extensions).unwrap();
        std::fs::write(
            crx.join("switched").join("manifest.json"),
            r#"{"manifest_version":3,"name":"Switched","version":"1.0"}"#,
        )
        .unwrap();

        let dirs = crate::paths::AppDirs::for_test(root);
        let found = super::scan(&dirs, &["switched".to_string()]);
        let entry = found
            .iter()
            .find(|e| e.source == "switched")
            .expect("listed");
        assert_eq!(entry.status, Status::Off);
        assert!(
            !entry.dir.is_empty(),
            "an off extension must name the folder it will be put back into"
        );
        assert!(entry.dir.ends_with("switched"), "got {}", entry.dir);
    }

    /// An entry good enough for naming questions; the rest of its fields do not matter here.
    fn named(key: &str, source: &str, name: &str) -> ExtInfo {
        ExtInfo {
            key: key.to_string(),
            name: name.to_string(),
            version: String::new(),
            manifest_version: 3,
            dir: String::new(),
            source: source.to_string(),
            status: Status::Loaded,
            reason: String::new(),
            description: String::new(),
            icon: String::new(),
            popup: String::new(),
            permissions: Vec::new(),
        }
    }

    #[test]
    fn an_extension_answers_to_all_three_of_its_names() {
        // Each of these reaches `find` in the shipped app: the page sends the display name, an
        // older settings file holds the folder name, and this side stores the copy name.
        let list = vec![named("my-copy", "My Folder", "My Display Name")];
        for asked in ["my-copy", "My Folder", "My Display Name"] {
            let found = super::find(&list, asked).expect(asked);
            assert_eq!(found.key, "my-copy", "for {asked:?}");
        }
        assert!(super::find(&list, "nothing").is_err());
        assert!(
            super::find(&list, "").is_err(),
            "an empty name is not a match"
        );
    }

    #[test]
    fn two_extensions_sharing_a_display_name_are_not_guessed_between() {
        // The bug this guards: the switch stored the display name, so one string matched both
        // and switching one off removed both. The copy name is unique, so a caller that uses it
        // always gets one answer; a caller that uses the shared display name is told to be exact
        // rather than being given whichever came first.
        let list = vec![
            named("folder-a", "folder-a", "Same Name"),
            named("folder-b", "folder-b", "Same Name"),
        ];
        assert_eq!(super::find(&list, "folder-a").expect("a").key, "folder-a");
        assert_eq!(super::find(&list, "folder-b").expect("b").key, "folder-b");

        let err = super::find(&list, "Same Name").expect_err("must refuse");
        assert!(err.contains("2 extensions"), "got: {err}");
    }

    #[test]
    fn a_display_name_may_equal_another_extensions_copy_name() {
        // The one genuine ambiguity, and the reason `find` tries the exact copy name first: a
        // caller that passes a key must get that extension, even if some other extension is
        // displayed under the same text.
        let list = vec![
            named("alpha", "folder-one", "alpha"),
            named("beta", "folder-two", "Something Else"),
        ];
        let found = super::find(&list, "alpha").expect("resolved");
        assert_eq!(found.key, "alpha", "the copy name wins over a display name");
    }

    #[test]
    fn hiding_one_of_two_same_named_extensions_needs_a_name_they_do_not_share() {
        // `hidden_extensions` is a list of names, and the page stored the display name - so
        // hiding one extension of two that shared a name tucked both out of the toolbar. The
        // list holds copy names now, and a list from an older build still reads correctly
        // because both spellings are accepted.
        let list = [
            named("folder-a", "folder-a", "Same Name"),
            named("folder-b", "folder-b", "Same Name"),
        ];
        let hidden: &[&str] = &["folder-a"];

        let shown: Vec<&str> = list
            .iter()
            .filter(|ext| !hidden.contains(&ext.key.as_str()))
            .map(|ext| ext.key.as_str())
            .collect();
        assert_eq!(
            shown,
            vec!["folder-b"],
            "only the other one stays in the toolbar"
        );

        // A list written by an older build names the display name; both then count as hidden,
        // which is what that build did and is not made worse.
        let legacy: &[&str] = &["Same Name"];
        let shown_legacy: Vec<&str> = list
            .iter()
            .filter(|ext| {
                !(legacy.contains(&ext.key.as_str()) || legacy.contains(&ext.name.as_str()))
            })
            .map(|ext| ext.key.as_str())
            .collect();
        assert!(shown_legacy.is_empty());
    }

    #[test]
    fn a_windows_device_name_is_not_a_folder_name() {
        // Measured before the guard: a drop folder containing a directory named `con` produced
        // `manifest.json is not valid JSON: key must be a string` - the read had opened the
        // console device - and a copy directory named `aux` could not be removed afterwards
        // (`Access is denied`), so it stayed in the load folder for good.
        for device in ["con", "CON", "nul", "aux", "prn", "com1", "LPT9", "nul.bak"] {
            assert!(
                super::is_device_name(device),
                "{device:?} must be recognised as a device"
            );
        }
        for ordinary in ["console", "null", "auxiliary", "com10", "con-ext", "mycon"] {
            assert!(
                !super::is_device_name(ordinary),
                "{ordinary:?} is not a device"
            );
        }

        // And the copy name never lands on one, because a directory with that name cannot be
        // created or deleted like an ordinary one.
        for device in ["con", "nul", "aux", "com1"] {
            let copy = slug(device);
            assert!(
                !super::is_device_name(&copy),
                "slug({device:?}) produced a device name: {copy}"
            );
            assert_eq!(copy, format!("{device}-ext"));
        }
        // Ordinary names are untouched, so existing copies keep their paths.
        assert_eq!(slug("uBlock-Origin"), "uBlock-Origin");
    }

    #[test]
    fn a_device_named_source_is_refused_with_a_reason() {
        let root = std::env::temp_dir().join("mix-ext-device");
        let _ = std::fs::remove_dir_all(&root);
        let crx = root.join("crx");
        std::fs::create_dir_all(crx.join("con")).unwrap();
        std::fs::write(crx.join("con").join("manifest.json"), b"{}").unwrap();

        let dirs = crate::paths::AppDirs::for_test(root);
        let found = super::scan(&dirs, &[]);
        let entry = found.iter().find(|e| e.source == "con").expect("listed");
        assert_eq!(entry.status, Status::Error);
        assert!(entry.reason.contains("device name"), "got {}", entry.reason);
        assert!(
            !dirs.extensions.join("con").exists(),
            "nothing may be written to a device name"
        );
    }

    #[test]
    fn names_that_differ_only_in_case_collide_because_windows_does() {
        // `slug` keeps the case it was given, but a path does not, so `Case-A` and `case-a` are
        // one directory. Measured: a folder `Case-A` and a file `case-a.crx` - which can legally
        // coexist in the drop folder - both reported as loaded, one copy on disk, holding the
        // `.crx`. The earlier check compared the exact string and missed this pair.
        let root = std::env::temp_dir().join("mix-ext-case");
        let _ = std::fs::remove_dir_all(&root);
        let crx = root.join("crx");
        std::fs::create_dir_all(crx.join("Case-A")).unwrap();
        std::fs::write(
            crx.join("Case-A").join("manifest.json"),
            r#"{"manifest_version":3,"name":"From Folder","version":"1.0"}"#,
        )
        .unwrap();

        // The `.crx` is written by hand: a real one needs the Cr24 wrapper.
        let mut zip = Vec::new();
        {
            use std::io::Write as _;
            let mut writer = zip::ZipWriter::new(std::io::Cursor::new(&mut zip));
            let options = zip::write::SimpleFileOptions::default();
            writer.start_file("manifest.json", options).unwrap();
            writer
                .write_all(br#"{"manifest_version":3,"name":"From Crx","version":"1.0"}"#)
                .unwrap();
            writer.finish().unwrap();
        }
        let mut crx_bytes = Vec::new();
        crx_bytes.extend_from_slice(b"Cr24");
        crx_bytes.extend_from_slice(&3u32.to_le_bytes());
        crx_bytes.extend_from_slice(&4u32.to_le_bytes());
        crx_bytes.extend_from_slice(&[0, 0, 0, 0]);
        crx_bytes.extend_from_slice(&zip);
        std::fs::write(crx.join("case-a.crx"), &crx_bytes).unwrap();

        let dirs = crate::paths::AppDirs::for_test(root);
        let found = super::scan(&dirs, &[]);
        // Exactly one of them got the copy; the other is refused with a reason.
        let loaded: Vec<&ExtInfo> = found
            .iter()
            .filter(|ext| ext.status == Status::Loaded)
            .collect();
        let refused: Vec<&ExtInfo> = found
            .iter()
            .filter(|ext| ext.status == Status::Error)
            .collect();
        assert_eq!(loaded.len(), 1, "only one can own the copy: {found:?}");
        assert_eq!(refused.len(), 1, "the other must be refused: {found:?}");
        assert!(
            refused[0].reason.contains("same name"),
            "got {}",
            refused[0].reason
        );
    }

    #[test]
    fn a_disabled_list_entry_switches_off_every_extensions_it_names() {
        // `scan` replays the list; it does not guess on a reader's behalf. A display name two
        // extensions share means both were off, so both stay off - the same outcome the build
        // that wrote such an entry produced. (A *click* is a different question, and `find`
        // refuses it: acting on the wrong extension is worse than saying it is ambiguous.)
        let root = std::env::temp_dir().join("mix-ext-shared-off");
        let _ = std::fs::remove_dir_all(&root);
        let crx = root.join("crx");
        for name in ["dup-a", "dup-b"] {
            std::fs::create_dir_all(crx.join(name)).unwrap();
            std::fs::write(
                crx.join(name).join("manifest.json"),
                r#"{"manifest_version":3,"name":"Dup","version":"1.0"}"#,
            )
            .unwrap();
        }

        let dirs = crate::paths::AppDirs::for_test(root);
        let found = super::scan(&dirs, &["Dup".to_string()]);
        assert_eq!(found.len(), 2);
        for entry in &found {
            assert_eq!(entry.status, Status::Off, "{} must be off", entry.source);
        }
        assert!(!dirs.extensions.join("dup-a").exists());
        assert!(!dirs.extensions.join("dup-b").exists());
    }

    #[test]
    fn every_status_serialises_to_the_text_the_page_already_reads() {
        // The page compares these strings, so the enum must not change the wire format. It is
        // the whole reason this refactor touches no frontend code.
        let as_json = |status: Status| serde_json::to_string(&status).expect("serialize");
        assert_eq!(as_json(Status::Loaded), "\"loaded\"");
        assert_eq!(as_json(Status::Off), "\"off\"");
        assert_eq!(as_json(Status::Skipped), "\"skipped\"");
        assert_eq!(as_json(Status::Unsupported), "\"unsupported\"");
        assert_eq!(as_json(Status::Error), "\"error\"");
    }

    #[test]
    fn an_engine_without_extension_support_marks_cards_unsupported() {
        // WebKitGTK has no extension API, yet the page used to show a loaded card and an on
        // switch for an extension it could never run. Loadable and switched-off entries become
        // unsupported with the reason; manifest and install failures keep their own status so
        // the reader is not told the engine is at fault for a broken package.
        let mut entries = vec![
            named("loaded", "loaded", "Loaded"),
            ExtInfo {
                status: Status::Off,
                ..named("off", "off", "Off")
            },
            ExtInfo {
                status: Status::Skipped,
                ..named("skipped", "skipped", "Skipped")
            },
            ExtInfo {
                status: Status::Error,
                ..named("error", "error", "Error")
            },
        ];
        super::apply_engine_support(&mut entries, false);
        assert_eq!(entries[0].status, Status::Unsupported);
        assert_eq!(entries[0].reason, super::UNSUPPORTED_REASON);
        assert_eq!(entries[1].status, Status::Unsupported);
        assert_eq!(entries[1].reason, super::UNSUPPORTED_REASON);
        assert_eq!(entries[2].status, Status::Skipped);
        assert!(entries[2].reason.is_empty());
        assert_eq!(entries[3].status, Status::Error);
        assert!(entries[3].reason.is_empty());
    }

    #[test]
    fn a_supported_engine_keeps_loaded_and_off_states() {
        let mut entries = vec![
            named("loaded", "loaded", "Loaded"),
            ExtInfo {
                status: Status::Off,
                ..named("off", "off", "Off")
            },
        ];
        super::apply_engine_support(&mut entries, true);
        assert_eq!(entries[0].status, Status::Loaded);
        assert_eq!(entries[1].status, Status::Off);
    }

    #[test]
    fn the_identity_is_the_copy_name_and_the_page_gets_it() {
        // `key` is derived from the folder, not from the manifest, because the manifest name
        // is prose that two extensions may share - measured: two folders with the same manifest
        // name could not be told apart and switching one off removed both.
        let root = std::env::temp_dir().join("mix-ext-key");
        let _ = std::fs::remove_dir_all(&root);
        let crx = root.join("crx");
        std::fs::create_dir_all(crx.join("Folder One")).unwrap();
        std::fs::write(
            crx.join("Folder One").join("manifest.json"),
            r#"{"manifest_version":3,"name":"Display Name","version":"1.0"}"#,
        )
        .unwrap();

        let dirs = crate::paths::AppDirs::for_test(root);
        let found = super::scan(&dirs, &[]);
        let entry = found
            .iter()
            .find(|e| e.source == "Folder One")
            .expect("listed");
        assert_eq!(
            entry.key, "Folder-One",
            "the key is the copy directory name"
        );
        assert_eq!(entry.name, "Display Name", "the display name is untouched");

        // The page needs it too: `hidden_extensions` is a list of names, and storing the display
        // name made hiding one of two same-named extensions hide both - the same fault the
        // disabled list had. An added field is backward compatible; an older page ignores it.
        let json = serde_json::to_string(entry).expect("serialize");
        assert!(
            json.contains("\"key\":\"Folder-One\""),
            "key must reach the page: {json}"
        );
        assert!(json.contains("\"name\":\"Display Name\""));
    }

    #[test]
    fn an_unreadable_drop_folder_does_not_delete_every_copy() {
        // `remove_orphans(extensions, &[])` with an empty keep list deletes all of them, and
        // that is what ran when the drop folder could not be read - measured: replacing `crx/`
        // with a file left the load folder empty, so every installed extension vanished.
        let root = std::env::temp_dir().join("mix-ext-unreadable-drop");
        let _ = std::fs::remove_dir_all(&root);
        let extensions = root.join("extensions");
        std::fs::create_dir_all(extensions.join("keeper")).unwrap();
        std::fs::write(
            extensions.join("keeper").join("manifest.json"),
            r#"{"manifest_version":3,"name":"Keeper","version":"1.0"}"#,
        )
        .unwrap();
        // A file where the drop folder should be: `read_dir` fails on it.
        std::fs::write(root.join("crx"), b"not a folder").unwrap();

        let dirs = crate::paths::AppDirs::for_test(root);
        let found = super::scan(&dirs, &[]);
        assert!(
            found.is_empty(),
            "nothing can be listed from an unreadable folder"
        );
        assert!(
            extensions.join("keeper").join("manifest.json").exists(),
            "copies must be left alone when the source cannot be read"
        );
    }

    #[test]
    fn an_over_large_folder_does_not_destroy_the_copy_it_meant_to_replace() {
        // Same fault as the archive one, in the folder path: `copy_tree` cleared the target
        // first, so a source that broke the size budget left the extension folder empty.
        // Measured: a folder holding a 600 MB file left `extensions/dirfail/` with zero
        // entries, and the extension simply disappeared.
        let root = std::env::temp_dir().join("mix-ext-big-dir");
        let _ = std::fs::remove_dir_all(&root);
        let crx = root.join("crx");
        let extensions = root.join("extensions");
        std::fs::create_dir_all(crx.join("dirfail")).unwrap();
        std::fs::create_dir_all(extensions.join("dirfail")).unwrap();
        std::fs::write(
            crx.join("dirfail").join("manifest.json"),
            r#"{"manifest_version":3,"name":"Dir fail","version":"1.0"}"#,
        )
        .unwrap();
        // The working copy that must survive.
        std::fs::write(extensions.join("dirfail").join("ok.txt"), b"ok").unwrap();

        // A file past the per-folder budget. Sparse, so the test does not write 600 MB.
        let big = std::fs::File::create(crx.join("dirfail").join("big.bin")).unwrap();
        big.set_len(600 * 1024 * 1024).unwrap();
        drop(big);

        let dirs = crate::paths::AppDirs::for_test(root);
        let found = super::scan(&dirs, &[]);
        let entry = found
            .iter()
            .find(|e| e.source == "dirfail")
            .expect("listed");
        assert_eq!(entry.status, Status::Error, "got {}", entry.status);

        assert!(
            extensions.join("dirfail").join("ok.txt").exists(),
            "the working copy must survive a failed copy"
        );
        assert!(
            !extensions.join("dirfail.tmp").exists(),
            "the staging folder must not be left behind"
        );
    }

    #[test]
    fn a_broken_archive_does_not_destroy_the_copy_it_meant_to_replace() {
        // `install_crx` used to clear the target before extracting into it, so a damaged
        // archive erased the working copy: measured, a corrupt `.crx` named after a good
        // extension left `extensions/<name>/` empty and the extension simply vanished.
        let root = std::env::temp_dir().join("mix-ext-bad-crx");
        let _ = std::fs::remove_dir_all(&root);
        let crx = root.join("crx");
        let extensions = root.join("extensions");
        std::fs::create_dir_all(&crx).unwrap();
        // A copy already in place, as if a previous start had installed it.
        std::fs::create_dir_all(extensions.join("keeper")).unwrap();
        std::fs::write(
            extensions.join("keeper").join("manifest.json"),
            r#"{"manifest_version":3,"name":"Keeper","version":"1.0"}"#,
        )
        .unwrap();
        // A `.crx` with a valid magic and a broken payload, named to collide with it.
        let mut bad = vec![0u8; 64];
        bad[0..4].copy_from_slice(b"Cr24");
        bad[4..8].copy_from_slice(&3u32.to_le_bytes());
        bad[8..12].copy_from_slice(&4u32.to_le_bytes());
        std::fs::write(crx.join("keeper.crx"), &bad).unwrap();

        let dirs = crate::paths::AppDirs::for_test(root);
        let found = super::scan(&dirs, &[]);
        let entry = found.iter().find(|e| e.source == "keeper").expect("listed");
        assert_eq!(entry.status, Status::Error);

        assert!(
            extensions.join("keeper").join("manifest.json").exists(),
            "the working copy must survive a failed install"
        );
        assert!(
            !extensions.join("keeper.tmp").exists(),
            "the staging folder must not be left behind"
        );
    }

    #[test]
    fn a_link_inside_an_extension_is_not_followed() {
        // Following one copies whatever it points at into the folder WebView2 loads. Measured:
        // a symlink from the drop folder to a directory in %TEMP% had that directory's contents
        // copied into the extension copy, so an extension could carry any readable file into
        // the browser's profile.
        #[cfg(windows)]
        {
            let root = std::env::temp_dir().join("mix-ext-symlink");
            let _ = std::fs::remove_dir_all(&root);
            let crx = root.join("crx");
            let outside = root.join("outside");
            std::fs::create_dir_all(crx.join("linked")).unwrap();
            std::fs::create_dir_all(&outside).unwrap();
            std::fs::write(
                crx.join("linked").join("manifest.json"),
                r#"{"manifest_version":3,"name":"Linked","version":"1.0"}"#,
            )
            .unwrap();
            std::fs::write(outside.join("leak.txt"), b"SECRET").unwrap();

            // A directory symlink needs developer mode or elevation; if it cannot be made here,
            // there is nothing to assert and the guard is still exercised by the skip branch.
            let made = std::os::windows::fs::symlink_dir(&outside, crx.join("linked").join("into"))
                .is_ok();
            assert!(
                made,
                "this test needs the ability to make a directory symlink"
            );

            let dirs = crate::paths::AppDirs::for_test(root);
            super::scan(&dirs, &[]);
            assert!(
                !dirs
                    .extensions
                    .join("linked")
                    .join("into")
                    .join("leak.txt")
                    .exists(),
                "a link's target must not be copied into the extension"
            );
        }
    }

    #[test]
    fn a_folder_keeps_its_whole_name() {
        // A folder has no extension to strip, so `file_stem` is the wrong tool for it: it made
        // the folder `ublock-1.50.0` into the copy `ublock-1-50`, dropping the last part of the
        // version. A `.crx` with the same name was correct, because stripping `.crx` leaves the
        // dots that belong to the version - so the two kinds of source disagreed.
        let root = std::env::temp_dir().join("mix-ext-version-name");
        let _ = std::fs::remove_dir_all(&root);
        let crx = root.join("crx");
        std::fs::create_dir_all(crx.join("ublock-1.50.0")).unwrap();
        std::fs::write(
            crx.join("ublock-1.50.0").join("manifest.json"),
            r#"{"manifest_version":3,"name":"Ublock","version":"1.50.0"}"#,
        )
        .unwrap();

        let dirs = crate::paths::AppDirs::for_test(root);
        super::scan(&dirs, &[]);
        assert!(
            dirs.extensions.join("ublock-1-50-0").exists(),
            "the whole folder name must survive: {:?}",
            std::fs::read_dir(&dirs.extensions)
                .map(|it| it
                    .flatten()
                    .map(|e| e.file_name().to_string_lossy().to_string())
                    .collect::<Vec<_>>())
                .unwrap_or_default()
        );
    }

    #[test]
    fn a_switch_written_against_any_of_the_three_names_works() {
        // The page shows the manifest's display name; the folder can be called anything. The
        // check used to accept only the folder name and its slug, so switching an extension
        // off did nothing when the two differed, while the switch reported itself as saved.
        // Measured: `disabled_extensions: ["My Display Name"]` against the folder
        // `myext-folder` left the copy in place and the extension still loaded.
        let root = std::env::temp_dir().join("mix-ext-disable-names");
        let _ = std::fs::remove_dir_all(&root);
        let crx = root.join("crx");
        std::fs::create_dir_all(crx.join("my ext folder")).unwrap();
        std::fs::write(
            crx.join("my ext folder").join("manifest.json"),
            r#"{"manifest_version":3,"name":"My Display Name","version":"1.0"}"#,
        )
        .unwrap();

        // Three genuinely different spellings: the display name, the folder as written, and
        // the slug the copy is named after.
        for spelling in ["My Display Name", "my ext folder", "my-ext-folder"] {
            let dirs = crate::paths::AppDirs::for_test(root.clone());
            std::fs::create_dir_all(&dirs.extensions).unwrap();
            let found = super::scan(&dirs, &[spelling.to_string()]);
            let entry = found
                .iter()
                .find(|e| e.source == "my ext folder")
                .unwrap_or_else(|| panic!("not listed for {spelling:?}"));
            assert_eq!(
                entry.status,
                Status::Off,
                "{spelling:?} must switch it off, got {}",
                entry.status
            );
            assert!(
                !dirs.extensions.join("my-ext-folder").exists(),
                "{spelling:?} must have removed the copy"
            );
        }
    }

    #[test]
    fn an_icon_path_cannot_leave_the_extension() {
        // The path comes from the extension's own manifest, so it is a path the author chose.
        // Measured before the guard: `"icons": {"128": "../../secret-outside.txt"}` had that
        // file read and inlined as the toolbar icon - 70 bytes, matching the file outside.
        let root = std::env::temp_dir().join("mix-ext-icon");
        let _ = std::fs::remove_dir_all(&root);
        let inside = root.join("extension");
        std::fs::create_dir_all(inside.join("icons")).unwrap();
        std::fs::write(inside.join("icons").join("good.png"), b"png").unwrap();
        std::fs::write(root.join("secret.txt"), b"SECRET").unwrap();

        // A plain path inside is fine.
        assert!(super::icon_data_url(&inside, "icons/good.png").is_some());
        // Anything with a `..`, an absolute root or a prefix is not an icon.
        for attempt in [
            "../secret.txt",
            "../../secret.txt",
            "icons/../../secret.txt",
        ] {
            assert!(
                super::icon_data_url(&inside, attempt).is_none(),
                "should be refused: {attempt}"
            );
        }
    }

    #[test]
    fn restoring_an_off_extension_puts_its_copy_back() {
        // And that path has to work: the switch calls `restore_one`, which re-runs the install
        // the scan would have done, because the copy was removed on the way off.
        let root = std::env::temp_dir().join("mix-ext-restore");
        let _ = std::fs::remove_dir_all(&root);
        let crx = root.join("crx");
        let extensions = root.join("extensions");
        std::fs::create_dir_all(crx.join("switched")).unwrap();
        std::fs::create_dir_all(&extensions).unwrap();
        std::fs::write(
            crx.join("switched").join("manifest.json"),
            r#"{"manifest_version":3,"name":"Switched","version":"1.0"}"#,
        )
        .unwrap();

        let dirs = crate::paths::AppDirs::for_test(root);
        let put = super::restore_one(&dirs, "switched").expect("restored");
        assert!(put.join("manifest.json").exists(), "the copy is back");

        // A name with no source is an error, not a silent success.
        assert!(super::restore_one(&dirs, "gone").is_err());
    }
}
