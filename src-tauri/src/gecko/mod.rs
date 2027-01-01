//! The Gecko host: a Firefox ESR runtime that Mix starts with `-app` and embeds as a child
//! window, so that pages can run the extensions WebView2 cannot load.
//!
//! An official Firefox build registers its default command-line handler from its own app
//! omni.ja. An app started with `-app` supplies that module itself - the files under
//! `shell/` - and the desktop extension glue the toolkit does not carry comes from the
//! omni.ja of the same build. [`prepare`] writes both into `<UserData>/gecko/app`, which is
//! the directory `-app` is then pointed at. [`host`] starts the runtime and embeds its
//! window, and [`bridge`] is the channel Mix drives its page over.

mod bridge;
mod host;
mod omni;
mod shell;
mod types;

pub use bridge::status;
pub use host::{close, is_running, place, set_visible, start};
pub use types::{Extension, ExtensionFailure, Status};

/// A tab the runtime is started with: the id the host knows it by, the address to load and
/// whether it is the one on screen.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct StartTab {
    pub tab: String,
    pub url: String,
    pub active: bool,
}

/// The id of the first Gecko tab in a window.
///
/// It is a tab like any other except that it has no webview behind it. The id has the shape
/// of a tab label, so everything that finds a tab's window from its id keeps working.
pub fn tab_id(window: &str) -> String {
    format!("{window}-tab-gecko")
}

/// The id a window's Gecko tab number `n` has in Mix: the first one keeps the short id older
/// sessions were written with, the rest carry their number.
pub fn tab_id_for(window: &str, n: u32) -> String {
    if n <= 1 {
        tab_id(window)
    } else {
        format!("{window}-tab-gecko-{n}")
    }
}

/// The number of a Gecko tab id, or `None` when the id is not one.
///
/// `w1-tab-gecko` is tab 1; `w1-tab-gecko-2` and the ones after it are the tabs opened
/// since multiple ones were possible.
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

/// The id the host knows the tab by. The host's ids are the tab numbers as text.
pub fn host_tab(id: &str) -> Option<String> {
    tab_number(id).map(|n| n.to_string())
}

/// The Mix tab id of a host tab, in the window the host is embedded in.
pub fn mix_tab(window: &str, host: &str) -> Option<String> {
    let n = host.parse::<u32>().ok().filter(|n| *n >= 1)?;
    Some(tab_id_for(window, n))
}

/// Asks the host to open a tab with this Mix tab's number.
pub fn open_tab(tab: &str, url: &str, active: bool) -> Result<(), String> {
    bridge::send(bridge::Command::OpenTab {
        tab: tab.to_string(),
        url: url.to_string(),
        active,
    })
}

/// Asks the host to close one of its tabs.
pub fn close_tab(tab: &str) -> Result<(), String> {
    bridge::send(bridge::Command::CloseTab {
        tab: tab.to_string(),
    })
}

/// Asks the host to show one of its tabs.
pub fn select_tab(tab: &str) -> Result<(), String> {
    bridge::send(bridge::Command::SelectTab {
        tab: tab.to_string(),
    })
}

/// Asks the host to put its tabs in this order, the order of the strip they belong to.
pub fn order_tabs(tabs: &[String]) -> Result<(), String> {
    bridge::send(bridge::Command::OrderTabs {
        tabs: tabs.to_vec(),
    })
}

/// Asks the active host tab to load an address.
pub fn navigate(url: &str) -> Result<(), String> {
    bridge::send(bridge::Command::Navigate {
        url: url.to_string(),
    })
}

/// Asks the page to go back one step in its history.
pub fn go_back() -> Result<(), String> {
    bridge::send(bridge::Command::GoBack)
}

/// Asks the page to go forward one step in its history.
pub fn go_forward() -> Result<(), String> {
    bridge::send(bridge::Command::GoForward)
}

/// Asks the page to load again what it shows.
pub fn reload() -> Result<(), String> {
    bridge::send(bridge::Command::Reload)
}

/// Asks the page to stop loading.
pub fn stop() -> Result<(), String> {
    bridge::send(bridge::Command::Stop)
}

/// Asks the running host to load an unpacked extension from a directory. It stays loaded for
/// as long as the host does; what is remembered across sessions is the list, not the load.
pub fn install_extension(path: &str) -> Result<(), String> {
    bridge::send(bridge::Command::InstallExtension {
        path: path.to_string(),
    })
}

/// Scales the page on screen to `level` (1.0 is 100%).
pub fn set_zoom(level: f64) -> Result<(), String> {
    bridge::send(bridge::Command::SetZoom { level })
}

/// Searches the page: a fresh query when `restart`, otherwise the next match in the direction
/// `backward`. The outcome comes back as an `Event::FindResult`.
pub fn find(text: &str, backward: bool, restart: bool) -> Result<(), String> {
    bridge::send(bridge::Command::Find {
        text: text.to_string(),
        backward,
        restart,
    })
}

/// Opens the runtime's print preview for the page on screen.
pub fn print_page() -> Result<(), String> {
    bridge::send(bridge::Command::Print)
}

/// Tells the host which key combinations to report back as `Event::Shortcut`.
pub fn bind_shortcuts(combos: Vec<String>) -> Result<(), String> {
    bridge::send(bridge::Command::BindShortcuts { combos })
}

/// Mutes or unmutes the page's audio. The host answers with an `Event::Audio`.
pub fn set_muted(muted: bool) -> Result<(), String> {
    bridge::send(bridge::Command::SetMuted { muted })
}

/// Asks the host for a png of the page; it is written in the host's profile and reported as
/// `Event::Screenshot` or `Event::ScreenshotFailed`.
pub fn screenshot(full: bool) -> Result<(), String> {
    bridge::send(bridge::Command::Screenshot { full })
}

/// Tells the host to write a download it handles itself (a blob: or data: url) to `path`.
pub fn download_to(id: u64, path: &str) -> Result<(), String> {
    bridge::send(bridge::Command::DownloadTo {
        id,
        path: path.to_string(),
    })
}

/// Tells the host to stop the runtime's own copy of a download.
pub fn download_cancel(id: u64) -> Result<(), String> {
    bridge::send(bridge::Command::DownloadCancel { id })
}

/// Hands the answer to the page's permission question back to the host.
pub fn permission_answer(id: u64, allow: bool) -> Result<(), String> {
    bridge::send(bridge::Command::PermissionAnswer { id, allow })
}

/// Tells the host to leave the page's fullscreen mode.
pub fn exit_fullscreen() -> Result<(), String> {
    bridge::send(bridge::Command::ExitFullscreen)
}

/// `count` random bytes as hex, for the values that have to be unguessable.
fn random_hex(count: usize) -> String {
    let mut bytes = vec![0u8; count];
    getrandom::fill(&mut bytes).expect("the operating system must provide randomness");
    bytes
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>()
}

use std::path::{Path, PathBuf};

use crate::paths::AppDirs;
use crate::state::Settings;

/// The files of the runtime's app omni.ja that the host's chrome.manifest registers.
///
/// They have to come from the build the runtime binary belongs to: the extension host loads
/// them into its own module graph and reads the schema of the desktop APIs from them.
pub const RUNTIME_FILES: &[&str] = &[
    "chrome/browser/content/browser/parent/ext-browser.js",
    "chrome/browser/content/browser/parent/ext-tabs.js",
    "chrome/browser/content/browser/parent/ext-windows.js",
    "chrome/browser/content/browser/parent/ext-bookmarks.js",
    "chrome/browser/content/browser/parent/ext-history.js",
    "chrome/browser/content/browser/parent/ext-commands.js",
    "chrome/browser/content/browser/child/ext-tabs.js",
    "chrome/browser/content/browser/schemas/tabs.json",
    "chrome/browser/content/browser/schemas/windows.json",
    "chrome/browser/content/browser/schemas/bookmarks.json",
    "chrome/browser/content/browser/schemas/history.json",
    "chrome/browser/content/browser/schemas/commands.json",
    "localization/en-US/browser/appExtensionFields.ftl",
    "chrome/devtools/modules/devtools/client/jsonview/Sniffer.sys.mjs",
];

/// A Firefox ESR build Mix can start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Runtime {
    /// The directory that holds `firefox.exe`.
    pub root: PathBuf,
    pub exe: PathBuf,
    /// The runtime's app omni.ja.
    pub omni: PathBuf,
    /// The version the runtime's own `application.ini` reports; empty when it has none.
    pub version: String,
}

impl Runtime {
    /// Checks that a directory holds a runtime and reads what the host needs to know about it.
    pub fn probe(root: &Path) -> Result<Self, String> {
        if !root.is_dir() {
            return Err(format!("{} is not a directory", root.display()));
        }
        let exe = root.join("firefox.exe");
        if !exe.is_file() {
            return Err(format!("{} has no firefox.exe", root.display()));
        }
        let omni = root.join("browser").join("omni.ja");
        if !omni.is_file() {
            return Err(format!("{} has no browser/omni.ja", root.display()));
        }
        Ok(Self {
            root: root.to_path_buf(),
            exe,
            omni,
            version: read_version(root),
        })
    }
}

/// Finds the runtime: the configured directory, else `MIX_GECKO_RUNTIME`, else `gecko` next
/// to the executable, which is where the portable package expects it.
pub fn locate(configured: &str) -> Result<Runtime, String> {
    let configured = configured.trim();
    if !configured.is_empty() {
        return Runtime::probe(&runtime_root(Path::new(configured)));
    }
    if let Some(value) = std::env::var_os("MIX_GECKO_RUNTIME") {
        if !value.is_empty() {
            return Runtime::probe(&runtime_root(Path::new(&value)));
        }
    }
    let default = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join("gecko")))
        .ok_or_else(|| "the executable has no directory".to_string())?;
    Runtime::probe(&default)
}

/// A configured path may name the directory or the `firefox.exe` inside it.
fn runtime_root(configured: &Path) -> PathBuf {
    let names_the_exe = configured
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.eq_ignore_ascii_case("firefox.exe"));
    if names_the_exe {
        configured.parent().unwrap_or(configured).to_path_buf()
    } else {
        configured.to_path_buf()
    }
}

/// The `Version` of the runtime's own `application.ini`, which needs no ini parser.
fn read_version(root: &Path) -> String {
    let Ok(text) = std::fs::read_to_string(root.join("application.ini")) else {
        return String::new();
    };
    let mut in_app = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_app = line.eq_ignore_ascii_case("[App]");
        } else if in_app {
            if let Some(value) = line.strip_prefix("Version=") {
                return value.trim().to_string();
            }
        }
    }
    String::new()
}

/// The profile the host runs with.
pub fn profile_dir(dirs: &AppDirs) -> PathBuf {
    dirs.user_data.join("gecko").join("profile")
}

/// The directory `-app` is pointed at.
///
/// It sits under the profile's `chrome` directory because that is one of the few places a
/// content process may read from. The Windows content sandbox
/// (`SetSecurityLevelForContentProcess` in security/sandbox/win) allows the installation
/// directory, `<profile>\chrome` and `<profile>\extensions`, and nothing else below the
/// user's profile. An app directory anywhere else there loads in the parent and is
/// invisible to the content processes, which then lose every module they load from
/// `chrome://browser/content/child/` - the tabs API among them.
pub fn app_dir(dirs: &AppDirs) -> PathBuf {
    profile_dir(dirs).join("chrome").join("mix-host")
}

/// Writes the host app directory for a runtime and returns its path.
///
/// The directory is written again only when the runtime or this build changed (the stamp),
/// so an ordinary start does no more than read one small file.
pub fn prepare(dirs: &AppDirs, runtime: &Runtime) -> Result<PathBuf, String> {
    let app = app_dir(dirs);
    let stamp = stamp(runtime);
    let current = std::fs::read_to_string(app.join("runtime.stamp")).unwrap_or_default();
    let complete = RUNTIME_FILES.iter().all(|name| app.join(name).is_file());
    if current == stamp && complete {
        return Ok(app);
    }

    let jar = omni::Jar::open(&runtime.omni)?;
    for asset in shell::ASSETS {
        write(&app.join(asset.path), asset.content.as_bytes())?;
    }
    write(
        &app.join("application.ini"),
        shell::application_ini().as_bytes(),
    )?;
    for name in RUNTIME_FILES {
        write(&app.join(name), jar.read(name)?)?;
    }
    write(&app.join("runtime.stamp"), stamp.as_bytes())?;
    Ok(app)
}

fn write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|err| format!("cannot create {}: {err}", parent.display()))?;
    }
    std::fs::write(path, bytes).map_err(|err| format!("cannot write {}: {err}", path.display()))
}

/// What makes a prepared directory stale: the runtime, the file the glue comes from and
/// this build, because the shell files are compiled into it.
fn stamp(runtime: &Runtime) -> String {
    let meta = std::fs::metadata(&runtime.omni).ok();
    let len = meta.as_ref().map(|meta| meta.len()).unwrap_or(0);
    let modified = meta
        .and_then(|meta| meta.modified().ok())
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|since| since.as_nanos())
        .unwrap_or(0);
    format!(
        "{}\n{len}\n{modified}\n{}\n{}",
        runtime.exe.display(),
        env!("CARGO_PKG_VERSION"),
        env!("MIX_GIT")
    )
}

/// Called once at startup: prepares the host app when a runtime is there, and says in the log
/// what it found either way.
pub fn prepare_startup(dirs: &AppDirs, settings: &Settings) {
    match locate(&settings.gecko_runtime) {
        Ok(runtime) => match prepare(dirs, &runtime) {
            Ok(app) => crate::logging::info(&format!(
                "gecko: host app ready in {} (Firefox {})",
                app.display(),
                runtime.version
            )),
            Err(err) => crate::logging::warn(&format!("gecko: cannot prepare the host app: {err}")),
        },
        Err(err) => crate::logging::info(&format!("gecko: no runtime ({err})")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("mix-gecko-{name}"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn gecko_tab_ids_carry_their_number_and_nothing_else_does() {
        assert_eq!(tab_id("w2"), "w2-tab-gecko");
        assert_eq!(tab_number("w2-tab-gecko"), Some(1));
        assert_eq!(tab_id_for("w1", 1), "w1-tab-gecko");
        assert_eq!(tab_id_for("w1", 3), "w1-tab-gecko-3");
        assert_eq!(tab_number("w1-tab-gecko-3"), Some(3));
        assert_eq!(host_tab("w1-tab-gecko-3").as_deref(), Some("3"));
        assert_eq!(mix_tab("w1", "3").as_deref(), Some("w1-tab-gecko-3"));
        assert_eq!(mix_tab("w1", "1").as_deref(), Some("w1-tab-gecko"));
        assert!(is_tab("w1-tab-gecko"));
        assert!(is_tab("w1-tab-gecko-2"));
        assert!(!is_tab("w1-tab-0"));
        assert!(!is_tab("w1-tab-gecko-0"));
        assert!(!is_tab("w1-tab-gecko-1"));
        assert!(!is_tab("w1-tab-gecko-x"));
        assert!(!is_tab("w1-tab-gecko-2-x"));
        assert_eq!(tab_number("w1-tab-gecko-02"), None);
    }

    /// A jar in the optimized layout holding one stored entry per file, whose content is
    /// the name of the file with `suffix` behind it.
    fn fake_jar(files: &[&str], suffix: &str) -> Vec<u8> {
        let contents = files
            .iter()
            .map(|file| format!("// {file}{suffix}\n"))
            .collect::<Vec<_>>();
        let entries = files
            .iter()
            .zip(&contents)
            .map(|(file, content)| omni::Entry::Stored(file, content.as_bytes()))
            .collect::<Vec<_>>();
        omni::build_jar(&entries)
    }

    fn write_runtime(root: &Path, files: &[&str]) {
        std::fs::write(root.join("firefox.exe"), b"not a browser").unwrap();
        std::fs::write(
            root.join("application.ini"),
            "[App]\nVendor=Mozilla\nVersion=153.9.0\n\n[Gecko]\nMinVersion=128.0\n",
        )
        .unwrap();
        std::fs::create_dir_all(root.join("browser")).unwrap();
        std::fs::write(root.join("browser").join("omni.ja"), fake_jar(files, "")).unwrap();
    }

    /// A runtime whose omni.ja holds the glue files, each with its own name as content.
    fn fake_runtime(name: &str) -> (PathBuf, Runtime) {
        let root = temp(name);
        write_runtime(&root, RUNTIME_FILES);
        let runtime = Runtime::probe(&root).unwrap();
        (root, runtime)
    }

    #[test]
    fn prepare_writes_the_shell_and_the_runtime_glue() {
        let (root, runtime) = fake_runtime("prepare");
        let dirs = AppDirs::for_test(root.join("data"));
        let app = prepare(&dirs, &runtime).unwrap();
        assert_eq!(app, app_dir(&dirs));
        assert_eq!(
            app,
            dirs.user_data
                .join("gecko")
                .join("profile")
                .join("chrome")
                .join("mix-host")
        );
        for file in RUNTIME_FILES {
            assert_eq!(
                std::fs::read_to_string(app.join(file)).unwrap(),
                format!("// {file}\n")
            );
        }
        for asset in shell::ASSETS {
            assert_eq!(
                std::fs::read_to_string(app.join(asset.path)).unwrap(),
                asset.content
            );
        }
        let ini = std::fs::read_to_string(app.join("application.ini")).unwrap();
        assert!(ini.contains(&format!("Version={}", env!("CARGO_PKG_VERSION"))));
    }

    #[test]
    fn a_prepared_directory_is_kept_until_the_runtime_changes() {
        let (root, runtime) = fake_runtime("stamp");
        let dirs = AppDirs::for_test(root.join("data"));
        let app = prepare(&dirs, &runtime).unwrap();
        let marker = app.join(RUNTIME_FILES[0]);
        std::fs::write(&marker, "// left alone\n").unwrap();
        prepare(&dirs, &runtime).unwrap();
        assert_eq!(std::fs::read_to_string(&marker).unwrap(), "// left alone\n");

        // Another build: the jar is bigger, so the stamp no longer matches.
        let jar = fake_jar(RUNTIME_FILES, " of another build");
        std::fs::write(root.join("browser").join("omni.ja"), jar).unwrap();
        prepare(&dirs, &runtime).unwrap();
        assert_eq!(
            std::fs::read_to_string(&marker).unwrap(),
            format!("// {} of another build\n", RUNTIME_FILES[0])
        );
    }

    #[test]
    fn a_runtime_without_the_desktop_glue_is_refused() {
        let root = temp("incomplete");
        let without = RUNTIME_FILES
            .iter()
            .filter(|file| **file != "chrome/browser/content/browser/schemas/windows.json")
            .copied()
            .collect::<Vec<_>>();
        write_runtime(&root, &without);
        let runtime = Runtime::probe(&root).unwrap();
        let err = prepare(&AppDirs::for_test(root.join("data")), &runtime).unwrap_err();
        assert!(err.contains("schemas/windows.json"), "{err}");
    }

    #[test]
    fn probe_reads_the_version_of_the_runtime() {
        let (_, runtime) = fake_runtime("version");
        assert_eq!(runtime.version, "153.9.0");
        assert_eq!(runtime.exe, runtime.root.join("firefox.exe"));
    }

    #[test]
    fn a_directory_without_the_binary_is_not_a_runtime() {
        let root = temp("empty");
        let err = Runtime::probe(&root).unwrap_err();
        assert!(err.contains("firefox.exe"), "{err}");
    }

    #[test]
    fn a_path_that_names_the_executable_stands_for_its_directory() {
        let (root, _) = fake_runtime("exe-path");
        assert_eq!(runtime_root(&root.join("FIREFOX.EXE")), root);
        assert_eq!(runtime_root(&root), root);
    }

    /// Runs against a real runtime when `MIX_GECKO_RUNTIME` names one, and does nothing
    /// otherwise: the synthetic jars above prove the reader, this proves the jars Firefox
    /// ships are the ones it was written for.
    #[test]
    fn a_real_runtime_prepares_the_host_app() {
        let Ok(configured) = std::env::var("MIX_GECKO_RUNTIME") else {
            return;
        };
        let runtime = Runtime::probe(&runtime_root(Path::new(&configured))).unwrap();
        let root = temp("real-runtime");
        let dirs = AppDirs::for_test(root.join("data"));
        let app = prepare(&dirs, &runtime).unwrap();
        for name in RUNTIME_FILES {
            let bytes = std::fs::read(app.join(name)).unwrap();
            assert!(bytes.len() > 100, "{name} is {} bytes", bytes.len());
        }
        // The schemas are what the desktop APIs are generated from: a list of namespaces,
        // one of them the API's own.
        for (name, key) in [
            ("chrome/browser/content/browser/schemas/tabs.json", "tabs"),
            (
                "chrome/browser/content/browser/schemas/windows.json",
                "windows",
            ),
            (
                "chrome/browser/content/browser/schemas/bookmarks.json",
                "bookmarks",
            ),
            (
                "chrome/browser/content/browser/schemas/history.json",
                "history",
            ),
            (
                "chrome/browser/content/browser/schemas/commands.json",
                "commands",
            ),
        ] {
            let schema: serde_json::Value =
                serde_json::from_slice(&std::fs::read(app.join(name)).unwrap()).unwrap();
            let namespaces = schema
                .as_array()
                .map(|list| {
                    list.iter()
                        .filter_map(|part| part["namespace"].as_str())
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            assert!(namespaces.contains(&key), "{name} has no {key} namespace");
        }
        for (name, api) in [
            ("ext-tabs.js", "this.tabs = class"),
            ("ext-bookmarks.js", "this.bookmarks = class"),
            ("ext-history.js", "this.history = class"),
            ("ext-commands.js", "this.commands = class"),
        ] {
            let glue = std::fs::read_to_string(
                app.join("chrome/browser/content/browser/parent").join(name),
            )
            .unwrap();
            assert!(
                glue.contains(api) && glue.contains("getAPI(context)"),
                "{name} is not the {api} API"
            );
        }
    }
}
