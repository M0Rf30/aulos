// SPDX-FileCopyrightText: 2026 Gianluca Boiano
// SPDX-License-Identifier: GPL-3.0-only

//! A minimal ZIP writer: every file stored uncompressed.
//!
//! The browser build uses it to hand several converted files over as one download
//! (a page cannot save into a folder it was not given, and a download per file makes the browser
//! ask for permission to download multiple files). The outputs are audio, which is already
//! compressed, so storing costs nothing. Plain ZIP (no ZIP64): the archive and every file in it
//! stay below 4 GiB, which a wasm32 page's memory cannot exceed anyway.

use std::collections::HashSet;
use std::path::Path;

/// Bytes of the ZIP archive holding `files` (a relative path and its contents each), stored
/// as-is, in order. A name used twice is numbered.
///
/// # Errors
/// A message when a path is not UTF-8, or the archive would pass 4 GiB or 65535 files.
pub fn store(files: &[(&Path, &[u8])]) -> Result<Vec<u8>, String> {
    let too_big = || "the files are too big for one zip".to_owned();
    let count = u16::try_from(files.len()).map_err(|_| too_big())?;
    let mut out: Vec<u8> = Vec::with_capacity(
        files
            .iter()
            .map(|(path, bytes)| bytes.len() + 2 * path.as_os_str().len() + 100)
            .sum::<usize>()
            + 22,
    );
    let mut central: Vec<u8> = Vec::new();
    let mut taken = HashSet::new();
    for (path, bytes) in files {
        let name = unique_name(entry_name(path)?, &mut taken);
        let name_len = u16::try_from(name.len()).map_err(|_| too_big())?;
        let size = u32::try_from(bytes.len()).map_err(|_| too_big())?;
        let offset = u32::try_from(out.len()).map_err(|_| too_big())?;
        let crc = crc32(bytes);
        // Local file header: version 2.0, flag 0x0800 (UTF-8 names), method 0 (stored).
        out.extend_from_slice(&0x0403_4b50_u32.to_le_bytes());
        out.extend_from_slice(&20_u16.to_le_bytes());
        out.extend_from_slice(&0x0800_u16.to_le_bytes());
        out.extend_from_slice(&0_u16.to_le_bytes());
        out.extend_from_slice(&DOS_TIME.to_le_bytes());
        out.extend_from_slice(&DOS_DATE.to_le_bytes());
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&name_len.to_le_bytes());
        out.extend_from_slice(&0_u16.to_le_bytes());
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(bytes);
        // Central directory entry for it.
        central.extend_from_slice(&0x0201_4b50_u32.to_le_bytes());
        central.extend_from_slice(&20_u16.to_le_bytes());
        central.extend_from_slice(&20_u16.to_le_bytes());
        central.extend_from_slice(&0x0800_u16.to_le_bytes());
        central.extend_from_slice(&0_u16.to_le_bytes());
        central.extend_from_slice(&DOS_TIME.to_le_bytes());
        central.extend_from_slice(&DOS_DATE.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&name_len.to_le_bytes());
        central.extend_from_slice(&[0; 8]); // extra length, comment length, disk, internal attrs
        central.extend_from_slice(&0_u32.to_le_bytes()); // external attrs
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name.as_bytes());
    }
    let directory_offset = u32::try_from(out.len()).map_err(|_| too_big())?;
    let directory_size = u32::try_from(central.len()).map_err(|_| too_big())?;
    out.extend_from_slice(&central);
    u32::try_from(out.len() + 22).map_err(|_| too_big())?;
    out.extend_from_slice(&0x0605_4b50_u32.to_le_bytes());
    out.extend_from_slice(&[0; 4]); // this disk, disk with the directory
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&directory_size.to_le_bytes());
    out.extend_from_slice(&directory_offset.to_le_bytes());
    out.extend_from_slice(&0_u16.to_le_bytes());
    Ok(out)
}

/// 1980-01-01 00:00:00, the earliest time a ZIP can hold (the converted files carry no
/// meaningful time).
const DOS_TIME: u16 = 0;
const DOS_DATE: u16 = (1 << 5) | 1;

/// The entry name: the relative path with `/` separators and no leading or `..` parts, so
/// extracting never lands outside the folder it is extracted to.
fn entry_name(path: &Path) -> Result<String, String> {
    let mut parts = Vec::new();
    for part in path.iter() {
        let part = part.to_str().ok_or("output name is not UTF-8")?;
        if part != "." && part != ".." && part != "/" && part != "\\" && !part.is_empty() {
            parts.push(part);
        }
    }
    if parts.is_empty() {
        return Err("output without a file name".to_owned());
    }
    Ok(parts.join("/"))
}

/// `name`, or `stem (N).ext` when an earlier entry has it (in any case: some file systems ignore
/// it), so that extracting never overwrites one output with another.
fn unique_name(name: String, taken: &mut HashSet<String>) -> String {
    if taken.insert(name.to_lowercase()) {
        return name;
    }
    let file = name.rfind('/').map_or(0, |slash| slash + 1);
    let dot = name[file..]
        .rfind('.')
        .filter(|&dot| dot > 0)
        .map_or(name.len(), |dot| file + dot);
    let (stem, ext) = name.split_at(dot);
    let mut n = 1_u32;
    loop {
        let candidate = format!("{stem} ({n}){ext}");
        if taken.insert(candidate.to_lowercase()) {
            return candidate;
        }
        n += 1;
    }
}

/// CRC-32 (IEEE), the checksum ZIP stores per file.
fn crc32(bytes: &[u8]) -> u32 {
    const TABLE: [u32; 256] = {
        let mut table = [0; 256];
        let mut n = 0;
        while n < 256 {
            let mut c = n as u32;
            let mut k = 0;
            while k < 8 {
                c = if c & 1 == 1 {
                    0xedb8_8320 ^ (c >> 1)
                } else {
                    c >> 1
                };
                k += 1;
            }
            table[n] = c;
            n += 1;
        }
        table
    };
    !bytes.iter().fold(!0_u32, |crc, &byte| {
        TABLE[usize::from((crc as u8) ^ byte)] ^ (crc >> 8)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u16_at(bytes: &[u8], at: usize) -> u16 {
        u16::from_le_bytes([bytes[at], bytes[at + 1]])
    }

    fn u32_at(bytes: &[u8], at: usize) -> u32 {
        u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
    }

    #[test]
    fn crc32_matches_the_standard_check_value() {
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
        assert_eq!(crc32(b""), 0);
    }

    #[test]
    fn archive_lists_every_file_with_its_contents_and_checksum() {
        let first = b"first file".as_slice();
        let second = b"second, a little longer".as_slice();
        let zip = store(&[
            (Path::new("Album/01 One.flac"), first),
            (Path::new("Album/02 Two.flac"), second),
        ])
        .unwrap();

        // End of central directory: signature, two entries, the directory's size and offset.
        let end = zip.len() - 22;
        assert_eq!(u32_at(&zip, end), 0x0605_4b50);
        assert_eq!(u16_at(&zip, end + 10), 2);
        let directory = u32_at(&zip, end + 16) as usize;
        assert_eq!(directory + u32_at(&zip, end + 12) as usize, end);

        let mut entry = directory;
        let mut seen = Vec::new();
        for _ in 0..2 {
            assert_eq!(u32_at(&zip, entry), 0x0201_4b50);
            let crc = u32_at(&zip, entry + 16);
            let size = u32_at(&zip, entry + 24) as usize;
            let name_len = usize::from(u16_at(&zip, entry + 28));
            let local = u32_at(&zip, entry + 42) as usize;
            let name = std::str::from_utf8(&zip[entry + 46..entry + 46 + name_len]).unwrap();
            // The local header repeats the name, then the contents follow.
            assert_eq!(u32_at(&zip, local), 0x0403_4b50);
            let data = local + 30 + name_len;
            let contents = &zip[data..data + size];
            assert_eq!(crc32(contents), crc);
            seen.push((name.to_owned(), contents.to_vec()));
            entry += 46 + name_len;
        }
        assert_eq!(
            seen,
            [
                ("Album/01 One.flac".to_owned(), first.to_vec()),
                ("Album/02 Two.flac".to_owned(), second.to_vec()),
            ]
        );
    }

    #[test]
    fn same_named_files_get_entries_of_their_own() {
        let mut taken = HashSet::new();
        let names = ["a/x.flac", "a/X.flac", "a/x.flac", "a.b/x", "a.b/x"]
            .map(|name| unique_name(name.to_owned(), &mut taken));
        assert_eq!(
            names,
            [
                "a/x.flac",
                "a/X (1).flac",
                "a/x (2).flac",
                "a.b/x",
                "a.b/x (1)"
            ]
        );
    }

    #[test]
    fn entry_names_cannot_climb_out_of_the_extraction_folder() {
        assert_eq!(
            entry_name(Path::new("../../etc/./passwd")).unwrap(),
            "etc/passwd"
        );
        assert!(entry_name(Path::new("..")).is_err());
    }
}
