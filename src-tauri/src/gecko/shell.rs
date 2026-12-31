//! The files of the host app that ship with Mix.
//!
//! Everything under `shell/` is written into the app directory as it is, except
//! `application.ini`, whose version is filled in with the version of Mix.

/// One file of the host app, by its path inside the app directory.
pub struct Asset {
    pub path: &'static str,
    pub content: &'static str,
}

pub const ASSETS: &[Asset] = &[
    Asset {
        path: "app.manifest",
        content: include_str!("shell/app.manifest"),
    },
    Asset {
        path: "chrome.manifest",
        content: include_str!("shell/chrome.manifest"),
    },
    Asset {
        path: "defaults/preferences/prefs.js",
        content: include_str!("shell/defaults/preferences/prefs.js"),
    },
    Asset {
        path: "actors/AboutReaderParent.sys.mjs",
        content: include_str!("shell/actors/AboutReaderParent.sys.mjs"),
    },
    Asset {
        path: "modules/BrowserContentHandler.sys.mjs",
        content: include_str!("shell/modules/BrowserContentHandler.sys.mjs"),
    },
    Asset {
        path: "modules/BrowserWindowTracker.sys.mjs",
        content: include_str!("shell/modules/BrowserWindowTracker.sys.mjs"),
    },
    Asset {
        path: "modules/ExtensionControlledPopup.sys.mjs",
        content: include_str!("shell/modules/ExtensionControlledPopup.sys.mjs"),
    },
    Asset {
        path: "modules/sessionstore/SessionStoreFunctions.sys.mjs",
        content: include_str!("shell/modules/sessionstore/SessionStoreFunctions.sys.mjs"),
    },
    Asset {
        path: "content/browser.xhtml",
        content: include_str!("shell/content/browser.xhtml"),
    },
    Asset {
        path: "content/browser.js",
        content: include_str!("shell/content/browser.js"),
    },
    Asset {
        path: "content/MixPageInfoParent.sys.mjs",
        content: include_str!("shell/content/MixPageInfoParent.sys.mjs"),
    },
    Asset {
        path: "content/MixPageInfoChild.sys.mjs",
        content: include_str!("shell/content/MixPageInfoChild.sys.mjs"),
    },
    Asset {
        path: "content/MixFullscreenParent.sys.mjs",
        content: include_str!("shell/content/MixFullscreenParent.sys.mjs"),
    },
    Asset {
        path: "content/MixFullscreenChild.sys.mjs",
        content: include_str!("shell/content/MixFullscreenChild.sys.mjs"),
    },
    Asset {
        path: "chrome/browser/content/browser/ext-shell.json",
        content: include_str!("shell/chrome/browser/content/browser/ext-shell.json"),
    },
    Asset {
        path: "chrome/browser/content/browser/child/ext-shell.js",
        content: include_str!("shell/chrome/browser/content/browser/child/ext-shell.js"),
    },
];

const APPLICATION_INI: &str = include_str!("shell/application.ini");
const VERSION_PLACEHOLDER: &str = "{{VERSION}}";

/// The `application.ini` that `-app` is pointed at, with the version of Mix filled in.
pub fn application_ini() -> String {
    APPLICATION_INI.replace(VERSION_PLACEHOLDER, env!("CARGO_PKG_VERSION"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_asset_is_a_relative_path_inside_the_app_directory() {
        for asset in ASSETS {
            let path = std::path::Path::new(asset.path);
            assert!(path.is_relative(), "{}", asset.path);
            assert!(!path
                .components()
                .any(|part| matches!(part, std::path::Component::ParentDir)));
            assert!(!asset.content.is_empty(), "{}", asset.path);
        }
    }

    #[test]
    fn the_application_ini_carries_the_version_of_mix() {
        let ini = application_ini();
        assert!(!ini.contains(VERSION_PLACEHOLDER));
        assert!(ini.contains(&format!("Version={}", env!("CARGO_PKG_VERSION"))));
    }

    #[test]
    fn every_chrome_url_the_shell_names_resolves_to_a_file_the_app_directory_gets() {
        // A manifest line or a module that names a file nothing writes leaves the runtime
        // without that module, and the only symptom is an extension API that does not exist.
        for asset in ASSETS {
            let mut rest = asset.content;
            while let Some(at) = rest.find("chrome://") {
                rest = &rest[at..];
                let end = rest.find(['"', '\'', ' ', '\n', ')']).unwrap_or(rest.len());
                // A name in a sentence ends in a full stop or a comma.
                let url = rest[..end].trim_end_matches(['.', ',']);
                rest = &rest[end..];
                let path = url
                    .strip_prefix("chrome://app/content/")
                    .map(|inner| format!("content/{inner}"))
                    .or_else(|| {
                        url.strip_prefix("chrome://browser/content/")
                            .map(|inner| format!("chrome/browser/content/browser/{inner}"))
                    });
                let Some(path) = path else { continue };
                let written = ASSETS.iter().any(|other| other.path == path)
                    || crate::gecko::RUNTIME_FILES.contains(&path.as_str());
                assert!(written, "{} names {url}, which nothing writes", asset.path);
            }
        }
    }
}
