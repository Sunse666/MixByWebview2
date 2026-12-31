//! Reader for the optimized jar that Firefox ships its front end in.
//!
//! An optimized jar is a zip file whose central directory sits at the front, so the offsets
//! in the end record do not point at it. The directory is found by its signature and walked
//! from there. Every entry the host needs is stored without compression.

use std::collections::HashMap;
use std::path::Path;

const CENTRAL: &[u8] = b"PK\x01\x02";
const LOCAL: &[u8] = b"PK\x03\x04";
const CENTRAL_LEN: usize = 46;
const LOCAL_LEN: usize = 30;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Record {
    method: u16,
    stored: u32,
    size: u32,
    offset: u32,
}

/// The central directory of an optimized jar and the bytes behind it.
#[derive(Debug)]
pub struct Jar {
    data: Vec<u8>,
    entries: HashMap<String, Record>,
}

impl Jar {
    pub fn open(path: &Path) -> Result<Self, String> {
        let data =
            std::fs::read(path).map_err(|err| format!("cannot read {}: {err}", path.display()))?;
        Self::parse(data)
    }

    pub fn parse(data: Vec<u8>) -> Result<Self, String> {
        let start = data
            .windows(CENTRAL.len())
            .position(|window| window == CENTRAL)
            .ok_or_else(|| "no central directory, so this is not an optimized jar".to_string())?;
        let mut entries = HashMap::new();
        let mut at = start;
        while data
            .get(at..at + CENTRAL_LEN)
            .is_some_and(|record| record.starts_with(CENTRAL))
        {
            let record = &data[at..at + CENTRAL_LEN];
            let name_len = le16(&record[28..30]) as usize;
            let extra_len = le16(&record[30..32]) as usize;
            let comment_len = le16(&record[32..34]) as usize;
            let name_end = at + CENTRAL_LEN + name_len;
            let name = data
                .get(at + CENTRAL_LEN..name_end)
                .ok_or_else(|| "the central directory is cut off".to_string())?;
            entries.insert(
                String::from_utf8_lossy(name).into_owned(),
                Record {
                    method: le16(&record[10..12]),
                    stored: le32(&record[20..24]),
                    size: le32(&record[24..28]),
                    offset: le32(&record[42..46]),
                },
            );
            at = name_end + extra_len + comment_len;
        }
        if entries.is_empty() {
            return Err("the central directory holds no entries".to_string());
        }
        Ok(Self { data, entries })
    }

    /// How many entries the directory lists; only the tests count them.
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// The bytes of one entry, which have to be stored without compression.
    pub fn read(&self, name: &str) -> Result<&[u8], String> {
        let record = self
            .entries
            .get(name)
            .ok_or_else(|| format!("{name} is not in this jar"))?;
        if record.method != 0 {
            return Err(format!(
                "{name} is compressed (method {}); only stored entries can be read",
                record.method
            ));
        }
        let offset = record.offset as usize;
        let start = if self.data.get(offset..offset + LOCAL.len()) == Some(LOCAL) {
            let header = self
                .data
                .get(offset..offset + LOCAL_LEN)
                .ok_or_else(|| format!("the local header of {name} is cut off"))?;
            offset + LOCAL_LEN + le16(&header[26..28]) as usize + le16(&header[28..30]) as usize
        } else {
            offset
        };
        let bytes = self
            .data
            .get(start..start + record.stored as usize)
            .ok_or_else(|| format!("{name} lies outside the jar"))?;
        if bytes.len() as u32 != record.size {
            return Err(format!(
                "{name} is {} bytes, the directory says {}",
                bytes.len(),
                record.size
            ));
        }
        Ok(bytes)
    }
}

fn le16(bytes: &[u8]) -> u16 {
    u16::from_le_bytes([bytes[0], bytes[1]])
}

fn le32(bytes: &[u8]) -> u32 {
    u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}

/// One entry of a jar built by [`build_jar`].
#[cfg(test)]
pub(crate) enum Entry<'a> {
    /// A stored entry behind the local header a jar normally has.
    Stored(&'a str, &'a [u8]),
    /// A stored entry whose offset points straight at the bytes, which is what a jar
    /// rewritten in place leaves behind.
    Headerless(&'a str, &'a [u8]),
    /// An entry the directory marks as compressed; its bytes are never read.
    Compressed(&'a str, &'a [u8]),
}

/// Builds a jar in the optimized layout: every central directory record first, then the
/// entries behind it.
#[cfg(test)]
pub(crate) fn build_jar(entries: &[Entry]) -> Vec<u8> {
    fn entry_name<'a>(entry: &Entry<'a>) -> &'a str {
        match entry {
            Entry::Stored(name, _) | Entry::Headerless(name, _) | Entry::Compressed(name, _) => {
                name
            }
        }
    }
    let directory_len: usize = entries
        .iter()
        .map(|entry| CENTRAL_LEN + entry_name(entry).len())
        .sum();
    let mut directory = Vec::new();
    let mut body = Vec::new();
    for entry in entries {
        let (name, bytes, method, local) = match entry {
            Entry::Stored(name, bytes) => (*name, *bytes, 0u16, true),
            Entry::Headerless(name, bytes) => (*name, *bytes, 0, false),
            Entry::Compressed(name, bytes) => (*name, *bytes, 8, false),
        };
        let offset = (directory_len + body.len()) as u32;
        let len = bytes.len() as u32;
        let name_len = name.len() as u16;
        directory.extend_from_slice(CENTRAL);
        directory.extend_from_slice(&20u16.to_le_bytes()); // version made by
        directory.extend_from_slice(&10u16.to_le_bytes()); // version needed
        directory.extend_from_slice(&0u16.to_le_bytes()); // flags
        directory.extend_from_slice(&method.to_le_bytes());
        directory.extend_from_slice(&0u16.to_le_bytes()); // time
        directory.extend_from_slice(&0u16.to_le_bytes()); // date
        directory.extend_from_slice(&0u32.to_le_bytes()); // crc
        directory.extend_from_slice(&len.to_le_bytes()); // stored
        directory.extend_from_slice(&len.to_le_bytes()); // size
        directory.extend_from_slice(&name_len.to_le_bytes());
        directory.extend_from_slice(&0u16.to_le_bytes()); // extra
        directory.extend_from_slice(&0u16.to_le_bytes()); // comment
        directory.extend_from_slice(&0u16.to_le_bytes()); // disk
        directory.extend_from_slice(&0u16.to_le_bytes()); // internal attributes
        directory.extend_from_slice(&0u32.to_le_bytes()); // external attributes
        directory.extend_from_slice(&offset.to_le_bytes());
        directory.extend_from_slice(name.as_bytes());
        if local {
            body.extend_from_slice(LOCAL);
            body.extend_from_slice(&10u16.to_le_bytes()); // version needed
            body.extend_from_slice(&0u16.to_le_bytes()); // flags
            body.extend_from_slice(&0u16.to_le_bytes()); // method
            body.extend_from_slice(&0u16.to_le_bytes()); // time
            body.extend_from_slice(&0u16.to_le_bytes()); // date
            body.extend_from_slice(&0u32.to_le_bytes()); // crc
            body.extend_from_slice(&len.to_le_bytes());
            body.extend_from_slice(&len.to_le_bytes());
            body.extend_from_slice(&name_len.to_le_bytes());
            body.extend_from_slice(&0u16.to_le_bytes()); // extra
            body.extend_from_slice(name.as_bytes());
        }
        body.extend_from_slice(bytes);
    }
    directory.extend_from_slice(&body);
    directory
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_stored_entry_reads_back() {
        let jar = build_jar(&[
            Entry::Stored("first.js", b"// one\n"),
            Entry::Stored("dir/second.json", b"{}"),
        ]);
        let jar = Jar::parse(jar).unwrap();
        assert_eq!(jar.len(), 2);
        assert_eq!(jar.read("first.js").unwrap(), b"// one\n");
        assert_eq!(jar.read("dir/second.json").unwrap(), b"{}");
    }

    #[test]
    fn an_entry_without_a_local_header_reads_from_its_offset() {
        let jar = build_jar(&[
            Entry::Stored("a.js", b"// with a header\n"),
            Entry::Headerless("b.js", b"// raw\n"),
        ]);
        let jar = Jar::parse(jar).unwrap();
        assert_eq!(jar.read("a.js").unwrap(), b"// with a header\n");
        assert_eq!(jar.read("b.js").unwrap(), b"// raw\n");
    }

    #[test]
    fn a_compressed_entry_is_refused_by_name() {
        let jar = build_jar(&[Entry::Compressed("packed.js", b"whatever")]);
        let jar = Jar::parse(jar).unwrap();
        let err = jar.read("packed.js").unwrap_err();
        assert!(
            err.contains("packed.js") && err.contains("compressed"),
            "{err}"
        );
    }

    #[test]
    fn an_entry_the_directory_does_not_list_is_an_error() {
        let jar = Jar::parse(build_jar(&[Entry::Stored("known.js", b"x")])).unwrap();
        assert!(jar.read("missing.js").unwrap_err().contains("missing.js"));
    }

    #[test]
    fn a_file_that_is_not_a_jar_is_refused() {
        let err = Jar::parse(b"just some text".to_vec()).unwrap_err();
        assert!(err.contains("central directory"), "{err}");
    }

    #[test]
    fn a_directory_record_cut_off_is_refused() {
        let mut data = build_jar(&[Entry::Stored("a.js", b"x")]);
        // A name longer than what is left of the file. The first record starts the file.
        data[28..30].copy_from_slice(&4096u16.to_le_bytes());
        let err = Jar::parse(data).unwrap_err();
        assert!(err.contains("cut off"), "{err}");
    }

    #[test]
    fn an_entry_that_lies_outside_the_file_is_refused() {
        let mut data = build_jar(&[Entry::Stored("a.js", b"x")]);
        data[20..24].copy_from_slice(&4096u32.to_le_bytes());
        data[24..28].copy_from_slice(&4096u32.to_le_bytes());
        let jar = Jar::parse(data).unwrap();
        let err = jar.read("a.js").unwrap_err();
        assert!(err.contains("outside"), "{err}");
    }

    #[test]
    fn a_size_the_directory_disagrees_with_is_refused() {
        let mut data = build_jar(&[Entry::Stored("a.js", b"12345")]);
        data[24..28].copy_from_slice(&4u32.to_le_bytes());
        let jar = Jar::parse(data).unwrap();
        let err = jar.read("a.js").unwrap_err();
        assert!(err.contains("the directory says 4"), "{err}");
    }
}
