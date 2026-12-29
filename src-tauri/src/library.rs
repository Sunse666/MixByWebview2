use serde::{Deserialize, Serialize};
use std::path::Path;

const SCHEMA: u32 = 1;
const MAX_VISITS: usize = 5000;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Visit {
    pub url: String,
    pub title: String,
    pub at: u64,
    /// Favicon url, filled in when the page reports one.
    #[serde(default)]
    pub icon: Option<String>,
    /// How many times this url has been visited.
    ///
    /// The list holds one row per url, so counting rows cannot answer "which sites do I use
    /// most": a site opened daily and a site opened once are both one row, and the new tab
    /// page's tiles were ranked by that. This is what they rank by now. A file written before
    /// the field existed comes back as 1, which is the count one recorded visit has.
    #[serde(default = "default_visits")]
    pub visits: u32,
}

/// The count a visit recorded before the field existed has.
fn default_visits() -> u32 {
    1
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Bookmark {
    pub url: String,
    pub title: String,
    pub at: u64,
    /// Optional folder name; an empty string means the top level.
    #[serde(default)]
    pub folder: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct VisitsFile {
    schema_version: u32,
    visits: Vec<Visit>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct BookmarksFile {
    schema_version: u32,
    bookmarks: Vec<Bookmark>,
}

/// Milliseconds since the epoch, for ordering events that two processes both date.
pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Only http(s) pages are worth remembering.
pub fn worth_recording(url: &str) -> bool {
    (url.starts_with("https://") || url.starts_with("http://")) && !url.contains("127.0.0.1")
}

pub fn load_visits(path: &Path) -> Vec<Visit> {
    let Some(raw) = crate::paths::read_json(path) else {
        return Vec::new();
    };
    match serde_json::from_str::<VisitsFile>(&raw) {
        Ok(file) => file.visits,
        Err(err) => {
            keep_unreadable(path, "history", &err.to_string());
            Vec::new()
        }
    }
}

/// A file that cannot be parsed is moved aside rather than left in place.
fn keep_unreadable(path: &Path, what: &str, reason: &str) {
    let extension = path
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or("json");
    let backup = path.with_extension(format!("{extension}.corrupt"));
    crate::logging::warn(&format!(
        "{what} unreadable ({reason}); keeping {}",
        backup.display()
    ));
    let _ = std::fs::rename(path, &backup);
}

/// Newest first, capped so the file stays small.
pub fn order_visits(visits: &mut Vec<Visit>) {
    visits.sort_by_key(|visit| std::cmp::Reverse(visit.at));
    visits.truncate(MAX_VISITS);
}

/// Writes history.json for a process that shares the profile folder with another one.
///
/// What changed here is folded into what is on disk (`paths::save_shared`). A window dragged
/// out of the browser is its own process: writing memory over the file lost whatever the
/// other process had done in between - a visit it recorded, or a history the reader had just
/// cleared. `base` is what this process last read or wrote; it is updated here.
pub fn save_visits_shared(
    path: &Path,
    mine: &[Visit],
    base: &mut Vec<Visit>,
) -> std::io::Result<Vec<Visit>> {
    let mut file = VisitsFile {
        schema_version: SCHEMA,
        visits: std::mem::take(base),
    };
    let result = crate::paths::save_shared(
        path,
        &VisitsFile {
            schema_version: SCHEMA,
            visits: mine.to_vec(),
        },
        &mut file,
        false,
        |mine, base, mut disk| {
            disk.visits = crate::paths::merge_list(
                &mine.visits,
                &base.visits,
                &disk.visits,
                |visit| visit.url.clone(),
                // Both processes visited the same page: the later visit is the truer one.
                |a, b| a.at >= b.at,
            );
            order_visits(&mut disk.visits);
            disk
        },
    );
    *base = file.visits;
    result.map(|file| file.visits)
}

/// Newest first, one entry per url, capped so the file stays small.
pub fn push_visit(visits: &mut Vec<Visit>, url: &str, title: &str) {
    // One row per url, so visiting a page again moves it to the front and adds to its count
    // rather than adding a row. The count is what the new tab page ranks tiles by; without it
    // a site opened fifty times and a site opened once looked identical.
    let carried = visits
        .iter()
        .find(|visit| visit.url == url)
        .map(|visit| visit.visits)
        .unwrap_or(0);
    let entry = Visit {
        url: url.to_string(),
        title: title.to_string(),
        at: now(),
        icon: None,
        visits: carried.saturating_add(1),
    };
    visits.retain(|visit| visit.url != entry.url);
    visits.insert(0, entry);
    visits.truncate(MAX_VISITS);
}

pub fn load_bookmarks(path: &Path) -> Vec<Bookmark> {
    let Some(raw) = crate::paths::read_json(path) else {
        return Vec::new();
    };
    match serde_json::from_str::<BookmarksFile>(&raw) {
        Ok(file) => file.bookmarks,
        Err(err) => {
            keep_unreadable(path, "bookmarks", &err.to_string());
            Vec::new()
        }
    }
}

/// Writes bookmarks.json for a process that shares the profile folder with another one.
/// See [`save_visits_shared`] for why a plain write is not enough.
pub fn save_bookmarks_shared(
    path: &Path,
    mine: &[Bookmark],
    base: &mut Vec<Bookmark>,
) -> std::io::Result<Vec<Bookmark>> {
    let mut file = BookmarksFile {
        schema_version: SCHEMA,
        bookmarks: std::mem::take(base),
    };
    let result = crate::paths::save_shared(
        path,
        &BookmarksFile {
            schema_version: SCHEMA,
            bookmarks: mine.to_vec(),
        },
        &mut file,
        false,
        |mine, base, mut disk| {
            disk.bookmarks = crate::paths::merge_list(
                &mine.bookmarks,
                &base.bookmarks,
                &disk.bookmarks,
                |bookmark| bookmark.url.clone(),
                |a, b| a.at >= b.at,
            );
            disk
        },
    );
    *base = file.bookmarks;
    result.map(|file| file.bookmarks)
}

/// Returns true when the page was added, false when it was removed.
///
/// `newest_first` is a setting because both orders are defensible: a reader who adds pages
/// while browsing wants the newest at hand, and one who curates a bar wants a new page to
/// land at the end instead of in front of everything they arranged.
pub fn toggle_bookmark_at(
    bookmarks: &mut Vec<Bookmark>,
    url: &str,
    title: &str,
    newest_first: bool,
) -> bool {
    if let Some(index) = bookmarks.iter().position(|bookmark| bookmark.url == url) {
        bookmarks.remove(index);
        return false;
    }
    let entry = Bookmark {
        url: url.to_string(),
        title: if title.is_empty() {
            url.to_string()
        } else {
            title.to_string()
        },
        at: now(),
        folder: String::new(),
    };
    if newest_first {
        bookmarks.insert(0, entry);
    } else {
        bookmarks.push(entry);
    }
    true
}

/// Bookmarks read from a Netscape bookmark file, the format Chrome, Edge and Firefox export.
pub struct ImportedBookmarks {
    pub items: Vec<Bookmark>,
    /// Links whose schemes Mix does not open (javascript: bookmarklets, place: queries and so on).
    pub skipped: usize,
}

/// Parses the HTML bookmark export the major browsers share.
///
/// Mix stores one folder string per bookmark, so nested folders are joined with " / ". The
/// browser's own top-level bar container is left out: turning "Bookmarks bar" into a
/// folder would put every imported link inside one folder instead of directly on the bar.
pub fn bookmark_html(text: &str) -> ImportedBookmarks {
    let mut items = Vec::new();
    let mut skipped = 0usize;
    let mut folders: Vec<String> = Vec::new();
    let mut pending: Option<String> = None;
    let mut cursor = 0usize;

    while let Some(rel) = text[cursor..].find('<') {
        let open = cursor + rel;
        let Some(close_rel) = text[open..].find('>') else {
            break;
        };
        let close = open + close_rel;
        let raw_tag = text[open + 1..close].trim();
        let lower = raw_tag.to_ascii_lowercase();
        let closing = lower.starts_with('/');
        let name = lower
            .trim_start_matches('/')
            .split(char::is_whitespace)
            .next()
            .unwrap_or_default()
            .to_string();

        if !closing && name == "dl" {
            folders.push(pending.take().unwrap_or_default());
        } else if closing && name == "dl" {
            folders.pop();
        } else if !closing && name == "h3" {
            if let Some(end) = find_ascii_ci(text, close + 1, "</h3>") {
                let label = clean_text(&text[close + 1..end]);
                let top_level = folders.iter().all(|folder| folder.is_empty());
                pending = Some(if top_level && is_bar_container(&label) {
                    String::new()
                } else {
                    label
                });
                cursor = end + "</h3>".len();
                continue;
            }
        } else if !closing && name == "a" {
            if let Some(end) = find_ascii_ci(text, close + 1, "</a>") {
                if let Some(href) = attr_value(raw_tag, "href") {
                    let url = decode_entities(&href).trim().to_string();
                    if is_web_url(&url) {
                        let mut title = clean_text(&text[close + 1..end]);
                        if title.is_empty() {
                            title = url.clone();
                        }
                        let folder = folders
                            .iter()
                            .filter(|folder| !folder.is_empty())
                            .cloned()
                            .collect::<Vec<_>>()
                            .join(" / ");
                        items.push(Bookmark {
                            url,
                            title,
                            at: now(),
                            folder,
                        });
                    } else {
                        skipped += 1;
                    }
                }
                cursor = end + "</a>".len();
                continue;
            }
        }
        cursor = close + 1;
    }

    ImportedBookmarks { items, skipped }
}

/// Browsers sometimes export an upper-case scheme; the rest of the address is left as written.
fn is_web_url(url: &str) -> bool {
    url.get(..7)
        .is_some_and(|scheme| scheme.eq_ignore_ascii_case("http://"))
        || url
            .get(..8)
            .is_some_and(|scheme| scheme.eq_ignore_ascii_case("https://"))
}

fn is_bar_container(label: &str) -> bool {
    let lower = label.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "bookmarks bar"
            | "bookmarks toolbar"
            | "favourites bar"
            | "favourites toolbar"
            | "favorites bar"
            | "favorites toolbar"
    ) || matches!(
        label,
        "书签栏"
            | "书签工具栏"
            | "收藏夹栏"
            | "收藏夹工具栏"
            | "書籤列"
            | "書籤工具列"
            | "書籤工具欄"
            | "收藏夾列"
    )
}

/// Finds an ASCII needle from `from` without requiring the haystack to be lower-cased, which
/// would change byte offsets around non-ASCII text.
fn find_ascii_ci(text: &str, from: usize, needle: &str) -> Option<usize> {
    let hay = text.as_bytes();
    let target = needle.as_bytes();
    if target.is_empty() || from >= hay.len() {
        return None;
    }
    let mut at = from;
    while at + target.len() <= hay.len() {
        if hay[at..at + target.len()].eq_ignore_ascii_case(target) {
            return Some(at);
        }
        at += 1;
    }
    None
}

/// Reads one quoted attribute out of a start tag.
fn attr_value(tag: &str, attr: &str) -> Option<String> {
    let bytes = tag.as_bytes();
    let target = attr.as_bytes();
    let mut at = 0;
    while at + target.len() <= bytes.len() {
        if bytes[at..at + target.len()].eq_ignore_ascii_case(target) {
            let preceded = at == 0 || bytes[at - 1].is_ascii_whitespace();
            let mut next = at + target.len();
            while next < bytes.len() && bytes[next].is_ascii_whitespace() {
                next += 1;
            }
            if preceded && next < bytes.len() && bytes[next] == b'=' {
                next += 1;
                while next < bytes.len() && bytes[next].is_ascii_whitespace() {
                    next += 1;
                }
                if next < bytes.len() && (bytes[next] == b'"' || bytes[next] == b'\'') {
                    let quote = bytes[next];
                    let start = next + 1;
                    if let Some(len) = bytes[start..].iter().position(|&byte| byte == quote) {
                        return Some(tag[start..start + len].to_string());
                    }
                }
            }
        }
        at += 1;
    }
    None
}

/// Strips tags from a title, decodes entities and collapses the browser's indentation.
fn clean_text(raw: &str) -> String {
    let mut text = String::new();
    let mut in_tag = false;
    for ch in raw.chars() {
        match ch {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            _ if !in_tag => text.push(ch),
            _ => {}
        }
    }
    decode_entities(&text)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn decode_entities(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(pos) = rest.find('&') {
        out.push_str(&rest[..pos]);
        let after = &rest[pos + 1..];
        let Some(semi) = after.find(';').filter(|&end| end > 0 && end <= 10) else {
            out.push('&');
            rest = after;
            continue;
        };
        let entity = &after[..semi];
        let decoded = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "nbsp" => Some(' '),
            _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                u32::from_str_radix(&entity[2..], 16)
                    .ok()
                    .and_then(char::from_u32)
            }
            _ if entity.starts_with('#') => {
                entity[1..].parse::<u32>().ok().and_then(char::from_u32)
            }
            _ => None,
        };
        if let Some(ch) = decoded {
            out.push(ch);
            rest = &after[semi + 1..];
        } else {
            out.push('&');
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visits_are_deduped_and_newest_first() {
        let mut visits = Vec::new();
        push_visit(&mut visits, "https://a.test", "A");
        push_visit(&mut visits, "https://b.test", "B");
        push_visit(&mut visits, "https://a.test", "A again");
        assert_eq!(visits.len(), 2);
        assert_eq!(visits[0].url, "https://a.test");
        assert_eq!(visits[0].title, "A again");
    }

    #[test]
    fn a_page_opened_again_counts_as_opened_again() {
        // One row per url means the rows cannot say how often a site is used, which is what
        // the new tab page ranks its tiles by. The count on the row carries it.
        let mut visits = Vec::new();
        push_visit(&mut visits, "https://a.test", "A");
        push_visit(&mut visits, "https://b.test", "B");
        push_visit(&mut visits, "https://a.test", "A");
        push_visit(&mut visits, "https://a.test", "A");

        assert_eq!(visits.len(), 2, "still one row per url");
        let a = visits
            .iter()
            .find(|v| v.url == "https://a.test")
            .expect("a");
        assert_eq!(a.visits, 3, "opened three times");
        let b = visits
            .iter()
            .find(|v| v.url == "https://b.test")
            .expect("b");
        assert_eq!(b.visits, 1);
    }

    #[test]
    fn a_visit_written_before_the_field_existed_reads_as_one() {
        // history.json from an older build has no "visits" key. Reading it as 0 would make
        // every remembered site rank below every new one.
        let old = r#"{"url":"https://a.test","title":"A","at":1}"#;
        let visit: Visit = serde_json::from_str(old).expect("old shape");
        assert_eq!(visit.visits, 1);
    }

    #[test]
    fn only_web_pages_are_recorded() {
        assert!(worth_recording("https://example.com"));
        assert!(!worth_recording("about:blank"));
        assert!(!worth_recording("http://127.0.0.1:8080"));
    }

    #[test]
    fn toggling_a_bookmark_adds_then_removes() {
        let mut bookmarks = Vec::new();
        assert!(toggle_bookmark_at(
            &mut bookmarks,
            "https://a.test",
            "A",
            true
        ));
        assert_eq!(bookmarks.len(), 1);
        assert!(!toggle_bookmark_at(
            &mut bookmarks,
            "https://a.test",
            "A",
            true
        ));
        assert!(bookmarks.is_empty());
    }

    #[test]
    fn a_new_bookmark_lands_where_the_setting_says() {
        // Newest first is the default and the order the bar has always used.
        let mut front = Vec::new();
        toggle_bookmark_at(&mut front, "https://first.test", "First", true);
        toggle_bookmark_at(&mut front, "https://second.test", "Second", true);
        assert_eq!(
            front.iter().map(|b| b.title.as_str()).collect::<Vec<_>>(),
            ["Second", "First"]
        );

        // Appending instead leaves what the reader arranged alone.
        let mut back = Vec::new();
        toggle_bookmark_at(&mut back, "https://first.test", "First", false);
        toggle_bookmark_at(&mut back, "https://second.test", "Second", false);
        assert_eq!(
            back.iter().map(|b| b.title.as_str()).collect::<Vec<_>>(),
            ["First", "Second"]
        );
    }

    #[test]
    fn the_bookmark_bar_is_recognised_in_the_exports_people_actually_have() {
        for label in [
            "Bookmarks bar",
            "Bookmarks toolbar",
            "Favourites Bar",
            "书签栏",
            "书签工具栏",
            "收藏夹栏",
            "收藏夹工具栏",
            "書籤列",
            "書籤工具列",
        ] {
            assert!(
                is_bar_container(label),
                "{label} should be the bar container"
            );
        }
        assert!(!is_bar_container("Other bookmarks"));
        assert!(!is_bar_container("其他书签"));
        assert!(!is_bar_container("Work"));
    }

    #[test]
    fn a_browser_bookmark_export_keeps_folders_and_decodes_entities() {
        let html = r#"<!DOCTYPE NETSCAPE-Bookmark-file-1>
<META HTTP-EQUIV="Content-Type" CONTENT="text/html; charset=UTF-8">
<TITLE>Bookmarks</TITLE>
<H1>Bookmarks</H1>
<DL><p>
    <DT><H3 ADD_DATE="1" PERSONAL_TOOLBAR_FOLDER="true">Bookmarks bar</H3>
    <DL><p>
        <DT><A HREF="https://example.com/a?x=1&amp;y=2" ADD_DATE="2">A &amp; B</A>
        <DT><H3 ADD_DATE="3">Work</H3>
        <DL><p>
            <DT><A HREF="https://work.example/docs">Docs &#39;n&#x27; stuff</A>
        </DL><p>
        <DT><A HREF="javascript:alert(1)">Bookmarklet</A>
    </DL><p>
    <DT><H3>Other bookmarks</H3>
    <DL><p>
        <DT><A HREF="http://other.example/"> </A>
    </DL><p>
</DL><p>
"#;
        let parsed = bookmark_html(html);
        assert_eq!(parsed.skipped, 1, "javascript: is not something Mix opens");
        assert_eq!(parsed.items.len(), 3);
        assert_eq!(parsed.items[0].url, "https://example.com/a?x=1&y=2");
        assert_eq!(parsed.items[0].title, "A & B");
        assert_eq!(
            parsed.items[0].folder, "",
            "links on the bookmarks bar stay at the top level"
        );
        assert_eq!(parsed.items[1].folder, "Work");
        assert_eq!(parsed.items[1].title, "Docs 'n' stuff");
        assert_eq!(parsed.items[2].folder, "Other bookmarks");
        assert_eq!(
            parsed.items[2].title, "http://other.example/",
            "an empty title falls back to the address"
        );
    }

    #[test]
    fn an_export_with_odd_case_and_spacing_still_parses() {
        let parsed = bookmark_html(
            r#"<DL><DT><A HREF="HTTPS://Example.COM/x">  Spaced   title  </A><DT><A HREF="place:type=6">Firefox query</A></DL>"#,
        );
        assert_eq!(parsed.items.len(), 1);
        assert_eq!(parsed.items[0].url, "HTTPS://Example.COM/x");
        assert_eq!(parsed.items[0].title, "Spaced title");
        assert_eq!(parsed.skipped, 1, "place: queries are not web pages");
    }
}
