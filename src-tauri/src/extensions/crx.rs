use std::fs::File;
use std::io::Cursor;
use std::path::Path;

/// Extensions are inflated on disk, so refuse anything unreasonable up front.
const MAX_ENTRIES: usize = 10_000;
const MAX_TOTAL_BYTES: u64 = 512 * 1024 * 1024;
/// How large a `.crx` file itself may be before it is refused unread.
///
/// The whole archive is held in memory to be parsed, so this is a memory ceiling, not a disk
/// one. Measured: a 320 MB `.crx` (which is not even a valid one) took the process's working
/// set from 65 MB to 349 MB during startup, because nothing checked the file's size before
/// `std::fs::read`. A real extension is a few megabytes; 64 MB is generous and still bounded.
const MAX_CRX_BYTES: u64 = 64 * 1024 * 1024;

/// Refuses a file that is too large to read into memory, before reading it.
pub fn check_size(path: &Path) -> Result<(), String> {
    match std::fs::metadata(path) {
        Ok(meta) if meta.len() > MAX_CRX_BYTES => Err(format!(
            "the file is {:.0} MB; the limit is {} MB. Unpack it and drop the folder instead",
            meta.len() as f64 / (1024.0 * 1024.0),
            MAX_CRX_BYTES / (1024 * 1024)
        )),
        Ok(_) => Ok(()),
        Err(err) => Err(format!("cannot read the file: {err}")),
    }
}

pub struct Crx {
    pub zip: Vec<u8>,
}

/// CRX3 = "Cr24" + version + header length + header + zip.
/// CRX2 = "Cr24" + version + pubkey length + signature length + pubkey + signature + zip.
pub fn parse(bytes: &[u8]) -> Result<Crx, String> {
    if bytes.len() < 16 {
        return Err("file is too small to be a crx".into());
    }
    if &bytes[0..4] != b"Cr24" {
        return Err(
            "missing Cr24 magic; unpack the zip manually and drop the folder instead".into(),
        );
    }

    let version = u32::from_le_bytes(bytes[4..8].try_into().expect("4 bytes"));
    let start = match version {
        3 => {
            let header_len = u32::from_le_bytes(bytes[8..12].try_into().expect("4 bytes")) as usize;
            12usize.saturating_add(header_len)
        }
        2 => {
            let pubkey_len = u32::from_le_bytes(bytes[8..12].try_into().expect("4 bytes")) as usize;
            let sig_len = u32::from_le_bytes(bytes[12..16].try_into().expect("4 bytes")) as usize;
            16usize.saturating_add(pubkey_len).saturating_add(sig_len)
        }
        other => return Err(format!("unsupported crx version {other}")),
    };

    if start >= bytes.len() {
        return Err("crx header points past the end of the file".into());
    }

    Ok(Crx {
        zip: bytes[start..].to_vec(),
    })
}

/// Reads just `manifest.json` out of an archive, without unpacking anything.
///
/// Used to learn a `.crx`'s display name before it is installed: the switch is shown the
/// manifest's name, so matching a switch against the file name alone cannot work, and
/// unpacking the whole archive just to read one small member would be wasteful.
pub fn manifest_from_zip(zip_bytes: &[u8]) -> Option<String> {
    let mut archive = zip::ZipArchive::new(Cursor::new(zip_bytes)).ok()?;
    let mut entry = archive.by_name("manifest.json").ok()?;
    // A manifest larger than this is not a manifest; refusing keeps a decompression bomb
    // from being readable through this path either.
    if entry.size() > 1024 * 1024 {
        return None;
    }
    let mut text = String::new();
    let mut limited = std::io::Read::take(&mut entry, 1024 * 1024);
    std::io::Read::read_to_string(&mut limited, &mut text).ok()?;
    let text = text.trim_start_matches('\u{feff}');
    let json: serde_json::Value = serde_json::from_str(text).ok()?;
    json.get("name")
        .and_then(|value| value.as_str())
        .map(str::to_string)
}

/// Extract into dest, rejecting traversal, absolute paths and oversized archives.
pub fn extract(zip_bytes: &[u8], dest: &Path) -> Result<(), String> {
    extract_budgeted(zip_bytes, dest, MAX_TOTAL_BYTES)
}

/// The same, with a caller-chosen byte budget.
///
/// Split out so a test can reach the limit without writing half a gigabyte. The budget is what
/// may actually be written, not what the archive says it will write.
fn extract_budgeted(zip_bytes: &[u8], dest: &Path, budget: u64) -> Result<(), String> {
    let mut archive = zip::ZipArchive::new(Cursor::new(zip_bytes))
        .map_err(|err| format!("bad zip payload: {err}"))?;

    if archive.len() > MAX_ENTRIES {
        return Err(format!(
            "archive has {} entries, limit is {MAX_ENTRIES}",
            archive.len()
        ));
    }

    let mut total: u64 = 0;
    for index in 0..archive.len() {
        let mut entry = archive
            .by_index(index)
            .map_err(|err| format!("cannot read archive entry {index}: {err}"))?;

        let Some(relative) = entry.enclosed_name() else {
            return Err(format!("unsafe path in archive: {}", entry.name()));
        };
        let out = dest.join(&relative);
        if !out.starts_with(dest) {
            return Err(format!("entry escapes the target folder: {}", entry.name()));
        }

        if entry.is_dir() {
            std::fs::create_dir_all(&out).map_err(|err| format!("mkdir failed: {err}"))?;
            continue;
        }

        total = total.saturating_add(entry.size());
        if total > budget {
            return Err("archive expands past the 512 MB budget".into());
        }

        if let Some(parent) = out.parent() {
            std::fs::create_dir_all(parent).map_err(|err| format!("mkdir failed: {err}"))?;
        }
        let mut file = File::create(&out).map_err(|err| format!("cannot write {out:?}: {err}"))?;
        // Counted while copying rather than trusting `entry.size()`. That number comes from
        // the archive's own header, which the archive's author writes, so a zip that declares
        // ten bytes and expands to a gigabyte would pass the budget above and then fill the
        // disk. The limit is on what actually gets written.
        let room = budget - total;
        let mut limited = std::io::Read::take(&mut entry, room);
        let written =
            std::io::copy(&mut limited, &mut file).map_err(|err| format!("write failed: {err}"))?;
        total = total.saturating_add(written);
        if total >= budget {
            return Err("archive expands past the 512 MB budget".into());
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    fn zip_with(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut buffer = Cursor::new(Vec::new());
        {
            let mut writer = zip::ZipWriter::new(&mut buffer);
            let options = SimpleFileOptions::default();
            for (name, body) in entries {
                writer.start_file(*name, options).expect("start_file");
                writer.write_all(body).expect("write");
            }
            writer.finish().expect("finish");
        }
        buffer.into_inner()
    }

    fn crx3(zip: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"Cr24");
        out.extend_from_slice(&3u32.to_le_bytes());
        out.extend_from_slice(&4u32.to_le_bytes());
        out.extend_from_slice(&[0u8, 0, 0, 0]);
        out.extend_from_slice(zip);
        out
    }

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("mix-crx-test-{name}"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create scratch");
        dir
    }

    #[test]
    fn a_file_too_large_to_read_is_refused_before_reading_it() {
        // The whole archive is held in memory to be parsed, and nothing checked the file size
        // first. Measured: a 320 MB `.crx` - which was not even valid - took the process from
        // 65 MB to 349 MB of working set during startup. After the check: 65 MB, and a log line
        // saying so.
        let dir = scratch("too-big");
        let small = dir.join("small.crx");
        std::fs::write(&small, b"Cr24").unwrap();
        assert!(super::check_size(&small).is_ok(), "a normal file passes");

        // Reach the limit without writing 64 MB, by asking about a file that claims the size.
        let big = dir.join("big.crx");
        let file = File::create(&big).unwrap();
        file.set_len(MAX_CRX_BYTES + 1).unwrap();
        drop(file);
        let err = super::check_size(&big).expect_err("must refuse");
        assert!(err.contains("limit"), "got: {err}");

        // A file that is not there is an error too, rather than "fine, read it".
        assert!(super::check_size(&dir.join("gone.crx")).is_err());
    }

    #[test]
    fn rejects_non_crx_input() {
        assert!(parse(b"PK\x03\x04not a crx file").is_err());
        assert!(parse(b"Cr24").is_err());
    }

    #[test]
    fn strips_the_crx3_header() {
        let zip = zip_with(&[("manifest.json", b"{\"manifest_version\":3}")]);
        let parsed = parse(&crx3(&zip)).expect("parse");
        assert_eq!(parsed.zip, zip);
    }

    #[test]
    fn extracts_files() {
        let dir = scratch("extract");
        let zip = zip_with(&[
            ("manifest.json", b"{\"manifest_version\":3}"),
            ("js/content.js", b"console.log(1)"),
        ]);
        extract(&zip, &dir).expect("extract");
        assert!(dir.join("manifest.json").exists());
        assert!(dir.join("js/content.js").exists());
    }

    #[test]
    fn rejects_parent_traversal() {
        let dir = scratch("traversal");
        let zip = zip_with(&[("../evil.txt", b"nope")]);
        let err = extract(&zip, &dir).expect_err("must reject");
        assert!(
            err.contains("unsafe") || err.contains("escapes"),
            "got: {err}"
        );
    }

    #[test]
    fn a_zip_that_lies_about_its_size_is_cut_off_while_writing() {
        // The budget used to be summed from `entry.size()`, which is the archive's own claim
        // about itself. A zip declaring ten bytes and expanding to gigabytes passed that check
        // and then filled the disk. The limit has to be on what is written - so this drives the
        // same code with a budget small enough to reach.
        let dir = scratch("bomb");

        // A real zip whose header claims ten bytes for a much larger member.
        let payload = vec![0u8; 4096];
        let mut zip = zip_with(&[("big.bin", &payload)]);
        let mut cd = find(&zip, b"PK\x01\x02", 0);
        while let Some(at) = cd {
            let name_len = u16::from_le_bytes([zip[at + 28], zip[at + 29]]) as usize;
            if zip[at + 46..at + 46 + name_len] == *b"big.bin" {
                zip[at + 24..at + 28].copy_from_slice(&10u32.to_le_bytes());
                break;
            }
            cd = find(&zip, b"PK\x01\x02", at + 4);
        }

        // 256 bytes of headroom against a 4096-byte member: refused, with less written out
        // than the archive asked for.
        let err = extract_budgeted(&zip, &dir, 256).expect_err("must be cut off");
        assert!(err.contains("budget"), "got: {err}");
        let written = std::fs::read(dir.join("big.bin"))
            .map(|bytes| bytes.len())
            .unwrap_or(0);
        assert!(
            written <= 256,
            "wrote {written} bytes against a 256-byte budget"
        );
    }

    fn find(haystack: &[u8], needle: &[u8], from: usize) -> Option<usize> {
        haystack[from..]
            .windows(needle.len())
            .position(|window| window == needle)
            .map(|at| at + from)
    }
}
