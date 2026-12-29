use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;

const SCHEMA: u32 = 1;
const MIN: f64 = 0.5;
const MAX: f64 = 2.0;

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(default)]
struct File {
    schema_version: u32,
    /// host -> zoom level; 1.0 is stored as "no entry".
    sites: HashMap<String, f64>,
}

/// Per site zoom, so a site keeps its size across tabs and restarts.
#[derive(Debug, Default, Clone)]
pub struct ZoomStore {
    sites: HashMap<String, f64>,
}

impl ZoomStore {
    pub fn load(path: &Path) -> Self {
        let Some(raw) = crate::paths::read_json(path) else {
            return Self::default();
        };
        let Ok(file) = serde_json::from_str::<File>(&raw) else {
            return Self::default();
        };
        if file.schema_version > SCHEMA {
            return Self::default();
        }
        Self { sites: file.sites }
    }

    /// Drops every remembered level, used by the clear-data action.
    pub fn forget_all(&mut self) {
        self.sites.clear();
    }

    /// Whether two stores hold the same levels.
    pub fn same(&self, other: &ZoomStore) -> bool {
        self.sites == other.sites
    }

    /// A plain write, for the tests. The browser itself goes through [`ZoomStore::save_shared`].
    #[cfg(test)]
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        let file = File {
            schema_version: SCHEMA,
            sites: self.sites.clone(),
        };
        crate::paths::write_atomic(path, serde_json::to_string_pretty(&file)?.as_bytes())
    }

    /// Writes the map for a process that shares the profile folder with another one.
    ///
    /// What changed here is folded into what is on disk (`paths::save_shared`): a window
    /// dragged out of the browser is its own process, and writing memory over the file put
    /// back every level the other process had changed since this one read it. `base` is what
    /// this process last read or wrote; it is updated here.
    pub fn save_shared(&self, path: &Path, base: &mut ZoomStore) -> std::io::Result<ZoomStore> {
        let sorted = |sites: &HashMap<String, f64>| -> std::collections::BTreeMap<String, f64> {
            sites
                .iter()
                .map(|(host, level)| (host.clone(), *level))
                .collect()
        };
        let mut file = File {
            schema_version: SCHEMA,
            sites: std::mem::take(&mut base.sites),
        };
        let result = crate::paths::save_shared(
            path,
            &File {
                schema_version: SCHEMA,
                sites: self.sites.clone(),
            },
            &mut file,
            true,
            |mine, base, mut disk| {
                disk.sites = crate::paths::merge_map(
                    &sorted(&mine.sites),
                    &sorted(&base.sites),
                    &sorted(&disk.sites),
                )
                .into_iter()
                .collect();
                disk
            },
        );
        base.sites = file.sites;
        result.map(|file| ZoomStore { sites: file.sites })
    }

    pub fn level_for(&self, url: &str) -> f64 {
        let Some(host) = host_of(url) else {
            return 1.0;
        };
        if let Some(level) = self.sites.get(&host) {
            return *level;
        }
        self.sites
            .get(&format!("www.{host}"))
            .copied()
            .unwrap_or(1.0)
    }

    /// Remembers a level for the host behind `url`; 1.0 forgets the entry.
    pub fn remember(&mut self, url: &str, level: f64) -> bool {
        let Some(host) = host_of(url) else {
            return false;
        };
        let level = normalize(level);
        if (level - 1.0).abs() < f64::EPSILON {
            self.sites.remove(&host);
        } else {
            self.sites.insert(host, level);
        }
        true
    }
}

pub fn normalize(level: f64) -> f64 {
    (((level * 10.0).round()) / 10.0).clamp(MIN, MAX)
}

/// Host part of a url, without the "www." prefix.
///
/// Parsed rather than split by hand: the hand version cut at the first colon, so an IPv6
/// literal (`[::1]:3000`) became `[` and every IPv6 site shared one zoom level.
pub fn host_of(url: &str) -> Option<String> {
    let parsed = tauri::Url::parse(url).ok()?;
    let host = parsed.host_str()?;
    if host.is_empty() {
        return None;
    }
    Some(host.trim_start_matches("www.").to_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_is_extracted_from_real_urls() {
        assert_eq!(
            host_of("https://www.example.com/a?b=1").as_deref(),
            Some("example.com")
        );
        assert_eq!(
            host_of("https://example.com/").as_deref(),
            Some("example.com")
        );
        assert_eq!(
            host_of("http://example.com:8080").as_deref(),
            Some("example.com")
        );
        assert_eq!(
            host_of("https://user:pw@Example.COM/").as_deref(),
            Some("example.com")
        );
        assert_eq!(
            host_of("http://[::1]:3000/x").as_deref(),
            Some("[::1]"),
            "an IPv6 literal is its own host, not the bracket before its first colon"
        );
        assert_eq!(
            host_of("http://[2001:db8::1]/").as_deref(),
            Some("[2001:db8::1]")
        );
        assert_eq!(host_of("about:blank"), None);
    }

    #[test]
    fn level_defaults_to_one_and_round_trips() {
        let mut store = ZoomStore::default();
        assert_eq!(store.level_for("https://a.test/"), 1.0);
        store.remember("https://a.test/", 1.3);
        assert_eq!(store.level_for("https://a.test/x"), 1.3);
        assert_eq!(store.level_for("https://b.test/"), 1.0);
    }

    #[test]
    fn a_legacy_www_entry_still_applies() {
        let mut store = ZoomStore::default();
        store.sites.insert("www.example.com".to_string(), 1.4);
        assert_eq!(store.level_for("https://example.com/x"), 1.4);
    }

    #[test]
    fn resetting_removes_the_entry() {
        let mut store = ZoomStore::default();
        store.remember("https://a.test/", 1.5);
        store.remember("https://a.test/", 1.0);
        assert!(store.sites.is_empty());
    }

    #[test]
    fn levels_are_clamped_and_rounded() {
        assert_eq!(normalize(5.0), 2.0);
        assert_eq!(normalize(0.1), 0.5);
        assert_eq!(normalize(1.234), 1.2);
    }

    #[test]
    fn store_survives_a_round_trip() {
        let dir = std::env::temp_dir().join("mix-zoom-test");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("zoom.json");
        let mut store = ZoomStore::default();
        store.remember("https://a.test/", 0.8);
        store.save(&path).unwrap();
        assert_eq!(ZoomStore::load(&path).level_for("https://a.test/"), 0.8);
    }
}
