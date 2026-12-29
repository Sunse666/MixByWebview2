//! Site favicons, keyed by host, kept across restarts.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

const MAX_ENTRIES: usize = 512;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Favicons {
    pub schema_version: u32,
    /// host -> icon url
    #[serde(default)]
    pub hosts: BTreeMap<String, String>,
    /// Insertion order, so the least recently used host is evicted.
    #[serde(default)]
    pub order: Vec<String>,
}

impl Favicons {
    pub fn load(path: &Path) -> Self {
        let Ok(raw) = std::fs::read_to_string(path) else {
            return Self::default();
        };
        let mut value: Favicons =
            serde_json::from_str(raw.trim_start_matches('\u{feff}')).unwrap_or_default();
        value.schema_version = 1;
        value
    }

    /// Drops every entry; used by the clear-data action.
    pub fn clear(&mut self) {
        self.hosts.clear();
        self.order.clear();
    }

    pub fn get(&self, host: &str) -> Option<&str> {
        self.hosts.get(host).map(|value| value.as_str())
    }

    /// Returns true when the map changed and should be written back. Hosts it had to push out
    /// to stay within [`MAX_ENTRIES`] are appended to `evicted`.
    pub fn set(&mut self, host: &str, icon: &str, evicted: &mut Vec<String>) -> bool {
        if host.is_empty() || icon.is_empty() {
            return false;
        }
        if self.hosts.get(host).map(|value| value.as_str()) == Some(icon) {
            return false;
        }
        self.hosts.insert(host.to_string(), icon.to_string());
        self.order.retain(|entry| entry != host);
        self.order.push(host.to_string());
        evicted.append(&mut self.trim());
        true
    }

    /// Drops the least recently used hosts until the map fits again, and hands them back.
    fn trim(&mut self) -> Vec<String> {
        let mut dropped = Vec::new();
        while self.hosts.len() > MAX_ENTRIES {
            let Some(oldest) = self.order.first().cloned() else {
                break;
            };
            self.order.remove(0);
            self.hosts.remove(&oldest);
            dropped.push(oldest);
        }
        dropped
    }

    /// Writes the map for a process that shares the profile folder with another one.
    ///
    /// What changed here is folded into what is on disk (`paths::save_shared`): a window
    /// dragged out of the browser is its own process, and writing memory over the file lost
    /// every icon the other process had learned in between. `base` is what this process last
    /// read or wrote; it is updated here.
    pub fn save_shared(&self, path: &Path, base: &mut Favicons) -> std::io::Result<Favicons> {
        crate::paths::save_shared(path, self, base, true, |mine, base, disk| {
            let hosts = crate::paths::merge_map(&mine.hosts, &base.hosts, &disk.hosts);
            // This process's order first, then the hosts only the other side has, so the
            // least recently used ones are still the ones that go when the map is full.
            let mut order: Vec<String> = mine
                .order
                .iter()
                .filter(|host| hosts.contains_key(*host))
                .cloned()
                .collect();
            for host in disk.order.iter().chain(base.order.iter()) {
                if hosts.contains_key(host) && !order.contains(host) {
                    order.push(host.clone());
                }
            }
            let mut merged = Favicons {
                schema_version: 1,
                hosts,
                order,
            };
            let _ = merged.trim();
            merged
        })
    }
}

/// Cached icon file for a host, when one was downloaded.
pub fn cache_path(dir: &Path, host: &str) -> Option<std::path::PathBuf> {
    let stem = file_stem(host);
    for extension in ["png", "ico", "svg", "jpg", "webp"] {
        let candidate = dir.join(format!("{stem}.{extension}"));
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// The host as a file name Windows accepts.
///
/// An IPv6 literal is written with brackets and colons (`[::1]`) and a colon cannot appear
/// in a Windows file name at all, so those characters are swapped for the file only;
/// `favicons.json` keeps the real host.
fn file_stem(host: &str) -> String {
    let cleaned: String = host
        .trim_matches(['[', ']'])
        .chars()
        .map(|ch| if ch == ':' { '-' } else { ch })
        .collect();
    if cleaned.is_empty() {
        "icon".to_string()
    } else {
        cleaned
    }
}

/// Writes the icon bytes and returns the file it landed in.
pub fn store_icon(
    dir: &Path,
    host: &str,
    bytes: &[u8],
    content_type: &str,
) -> Option<std::path::PathBuf> {
    if bytes.is_empty() || bytes.len() > 256 * 1024 {
        return None;
    }
    let extension = if content_type.contains("svg") || bytes.starts_with(b"<svg") {
        "svg"
    } else if content_type.contains("jpeg") || content_type.contains("jpg") {
        "jpg"
    } else if content_type.contains("webp") {
        "webp"
    } else if content_type.contains("icon") || host.is_empty() {
        "ico"
    } else {
        "png"
    };
    std::fs::create_dir_all(dir).ok()?;
    let path = dir.join(format!("{}.{extension}", file_stem(host)));
    crate::paths::write_atomic(&path, bytes).ok()?;
    Some(path)
}

/// Removes the cached icon of a host the map no longer holds.
///
/// The map keeps [`MAX_ENTRIES`] hosts and the folder only ever grew: every host that fell
/// out of the map left its icon file behind for good, so a few months of browsing left
/// hundreds of files nothing would ever read.
pub fn forget_cached(dir: &Path, host: &str) {
    let stem = file_stem(host);
    for extension in ["png", "ico", "svg", "jpg", "webp"] {
        let _ = std::fs::remove_file(dir.join(format!("{stem}.{extension}")));
    }
}

/// Data url for a cached icon, so pages need no extra round trip.
pub fn data_url(path: &Path) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    let mime = match path.extension().and_then(|ext| ext.to_str()) {
        Some("svg") => "image/svg+xml",
        Some("ico") => "image/x-icon",
        Some("jpg") => "image/jpeg",
        Some("webp") => "image/webp",
        _ => "image/png",
    };
    Some(format!(
        "data:{mime};base64,{}",
        crate::extensions::base64(&bytes)
    ))
}

/// Host part of a url, without a leading "www." so both forms share an entry.
///
/// Parsed rather than split by hand: the hand version cut at the first colon, so an IPv6
/// literal (`[::1]:3000`) came out as `[` and its icon could never be cached.
pub fn host_of(url: &str) -> String {
    let Ok(parsed) = tauri::Url::parse(url) else {
        return String::new();
    };
    let Some(host) = parsed.host_str() else {
        return String::new();
    };
    host.trim_start_matches("www.").to_ascii_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_of_reads_ipv6_literals_and_www_the_same() {
        assert_eq!(host_of("https://www.Example.com/a"), "example.com");
        assert_eq!(host_of("http://[::1]:3000/x"), "[::1]");
        assert_eq!(host_of("about:blank"), "");
    }

    #[test]
    fn an_ipv6_host_gets_a_cache_file_windows_accepts() {
        let dir = std::env::temp_dir().join("mix-favicon-ipv6-test");
        let _ = std::fs::remove_dir_all(&dir);
        let path = store_icon(&dir, "[::1]", b"\x89PNG\r\n\x1a\n", "image/png").expect("stored");
        assert_eq!(
            path.file_name().and_then(|name| name.to_str()),
            Some("--1.png")
        );
        assert_eq!(cache_path(&dir, "[::1]").as_deref(), Some(path.as_path()));
    }

    #[test]
    fn a_host_pushed_out_of_the_map_takes_its_cached_icon_with_it() {
        let dir = std::env::temp_dir().join("mix-favicon-evict-test");
        let _ = std::fs::remove_dir_all(&dir);
        let first =
            store_icon(&dir, "old.test", b"\x89PNG\r\n\x1a\n", "image/png").expect("stored");
        let last = store_icon(&dir, "new.test", b"\x89PNG\r\n\x1a\n", "image/png").expect("stored");

        let mut icons = Favicons::default();
        let mut evicted = Vec::new();
        for index in 0..=MAX_ENTRIES {
            let host = if index == 0 {
                "old.test".to_string()
            } else if index == MAX_ENTRIES {
                "new.test".to_string()
            } else {
                format!("site-{index}.test")
            };
            assert!(icons.set(&host, "https://example.test/icon.png", &mut evicted));
        }
        assert_eq!(
            evicted,
            vec!["old.test".to_string()],
            "the oldest host went"
        );
        assert!(icons.get("old.test").is_none());
        assert!(icons.get("new.test").is_some());

        for host in &evicted {
            forget_cached(&dir, host);
        }
        assert!(!first.exists(), "the evicted host's icon is gone");
        assert!(last.exists(), "the host still in the map keeps its icon");
    }
}
