//! The one zip reader and writer of OneDesk (packages, letters, plugin packages). Deliberately small and strict (fails
//! closed, stage 1 §3.7): no encryption, no zip64, one part only; every name a plain relative path; local headers agree
//! with the central directory; sizes and CRC-32 must match; the totals are bounded before anything is inflated. Never
//! touches the disk.

use std::io::Read;

use crate::error::{FormatError, Reason};

const LOCAL: u32 = 0x0403_4b50;
const CENTRAL: u32 = 0x0201_4b50;
const END: u32 = 0x0605_4b50;

/// One file of an archive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub data: Vec<u8>,
}

impl Entry {
    pub fn new(name: impl Into<String>, data: impl Into<Vec<u8>>) -> Self {
        Entry { name: name.into(), data: data.into() }
    }
}

/// What a reader accepts.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// The whole file, and the sum of the sizes the entries declare.
    pub max_bytes: u64,
    pub max_entries: usize,
    /// Deflate (method 8). `.odplugin`: yes (authors' `pnpm plugin:pack` deflates); `.odpack` / `.odletter`: no.
    pub allow_deflate: bool,
    /// Sizes and CRC after the data (flag bit 3), as Finder's “Compress” writes them. `.odplugin`: yes; packages: no.
    pub allow_descriptor: bool,
}

impl Limits {
    /// A plugin package file (`.odplugin`, or a `.zip` made by Finder).
    pub fn plugin(max_bytes: u64) -> Self {
        Limits { max_bytes, max_entries: 10_000, allow_deflate: true, allow_descriptor: true }
    }
}

fn u16_at(b: &[u8], i: usize) -> Result<u16, FormatError> {
    b.get(i..i + 2).map(|s| u16::from_le_bytes([s[0], s[1]])).ok_or_else(|| Reason::Corrupt.into())
}

fn u32_at(b: &[u8], i: usize) -> Result<u32, FormatError> {
    b.get(i..i + 4).map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]])).ok_or_else(|| Reason::Corrupt.into())
}

/// Files a file system or an archiver adds beside a package's own: AppleDouble `._*`, Finder's `.DS_Store`, the
/// `__MACOSX` folder. Never part of a package, never read or copied.
pub fn is_junk(segment: &str) -> bool {
    segment.starts_with("._") || segment == ".DS_Store" || segment == "__MACOSX"
}

/// Z9: a plain relative path; `None` for junk (Z12).
fn safe_name(name: &str) -> Result<Option<()>, FormatError> {
    if name.is_empty() || name.starts_with('/') || name.contains('\\') || name.contains('\0') || name.contains(':') {
        return Err(FormatError::with(Reason::UnsafePath, name));
    }
    let trimmed = name.strip_suffix('/').unwrap_or(name);
    for seg in trimmed.split('/') {
        if seg.is_empty() || seg == "." || seg == ".." {
            return Err(FormatError::with(Reason::UnsafePath, name));
        }
        if is_junk(seg) {
            return Ok(None);
        }
    }
    Ok(Some(()))
}

struct Central {
    name: String,
    dir: bool,
    flags: u16,
    method: u16,
    crc: u32,
    csize: u32,
    size: u32,
    local: usize,
}

/// Every check of stage 1 §3.7 (Z1–Z12); entries in the order of the central directory; directories (names ending in
/// `/`) and junk ([`is_junk`]) left out.
pub fn read(bytes: &[u8], limits: &Limits) -> Result<Vec<Entry>, FormatError> {
    let b = bytes;
    if b.len() as u64 > limits.max_bytes {
        return Err(Reason::TooBig.into());
    }
    // Z1: the end record within the last 64 KiB + 22 bytes, its comment reaching exactly to the end of the file.
    if b.len() < 22 {
        return Err(Reason::NotZip.into());
    }
    let from = b.len().saturating_sub(22 + 0xFFFF);
    let eocd = (from..=b.len() - 22)
        .rev()
        .find(|&i| b[i..i + 4] == END.to_le_bytes() && i + 22 + u16::from_le_bytes([b[i + 20], b[i + 21]]) as usize == b.len())
        .ok_or(Reason::NotZip)?;
    // Z2: one part, the two counts the same, no zip64 markers.
    let (disk, cd_disk) = (u16_at(b, eocd + 4)?, u16_at(b, eocd + 6)?);
    let (here, total) = (u16_at(b, eocd + 8)?, u16_at(b, eocd + 10)?);
    let (cd_size, cd_off) = (u32_at(b, eocd + 12)?, u32_at(b, eocd + 16)?);
    if disk != 0 || cd_disk != 0 || here != total || total == 0xFFFF || cd_off == 0xFFFF_FFFF || cd_size == 0xFFFF_FFFF {
        return Err(Reason::Unsupported.into());
    }
    // Z3: how many.
    if total as usize > limits.max_entries {
        return Err(Reason::TooBig.into());
    }
    // Z4: the central directory inside the file, before the end record.
    let cd_start = cd_off as usize;
    let cd_end = cd_start.checked_add(cd_size as usize).filter(|e| *e <= eocd).ok_or(Reason::Corrupt)?;
    let mut at = cd_start;
    let mut list = Vec::new();
    let mut declared: u64 = 0;
    for _ in 0..total {
        if at + 46 > cd_end || u32_at(b, at)? != CENTRAL {
            return Err(Reason::Corrupt.into());
        }
        let made_by = u16_at(b, at + 4)?;
        let flags = u16_at(b, at + 8)?;
        let method = u16_at(b, at + 10)?;
        let crc = u32_at(b, at + 16)?;
        let csize = u32_at(b, at + 20)?;
        let size = u32_at(b, at + 24)?;
        let (nlen, xlen, clen) = (u16_at(b, at + 28)? as usize, u16_at(b, at + 30)? as usize, u16_at(b, at + 32)? as usize);
        let disk_start = u16_at(b, at + 34)?;
        let external = u32_at(b, at + 38)?;
        let local = u32_at(b, at + 42)?;
        let name_bytes = b.get(at + 46..at + 46 + nlen).ok_or(Reason::Corrupt)?;
        at += 46 + nlen + xlen + clen;
        if at > cd_end {
            return Err(Reason::Corrupt.into());
        }
        // Z2: the entry on another part; zip64 sizes.
        if disk_start != 0 || csize == 0xFFFF_FFFF || size == 0xFFFF_FFFF || local == 0xFFFF_FFFF {
            return Err(Reason::Unsupported.into());
        }
        // Z5: encrypted, strongly encrypted; a data descriptor where it is not allowed.
        if flags & 0x0001 != 0 || flags & 0x0040 != 0 || (flags & 0x0008 != 0 && !limits.allow_descriptor) {
            return Err(Reason::Unsupported.into());
        }
        // Z9
        let name = std::str::from_utf8(name_bytes).map_err(|_| Reason::UnsafePath)?.to_string();
        // Z11: a Unix link (the file type in the high half of the external attributes).
        if made_by >> 8 == 3 && (external >> 16) & 0o170000 == 0o120000 {
            return Err(FormatError::with(Reason::UnsafePath, name));
        }
        if safe_name(&name)?.is_none() {
            continue; // Z12: junk
        }
        let dir = name.ends_with('/');
        // Z6
        if !dir && method != 0 && !(method == 8 && limits.allow_deflate) {
            return Err(FormatError::with(Reason::Unsupported, name));
        }
        declared = declared.saturating_add(size as u64);
        list.push(Central { name, dir, flags, method, crc, csize, size, local: local as usize });
    }
    // Z3: what the entries say they hold, before anything is inflated.
    if declared > limits.max_bytes {
        return Err(Reason::TooBig.into());
    }
    // Z10: the same name twice (also differing only in letter case).
    let mut seen = std::collections::HashSet::new();
    for c in list.iter().filter(|c| !c.dir) {
        if !seen.insert(c.name.to_lowercase()) {
            return Err(FormatError::with(Reason::Duplicate, c.name.clone()));
        }
    }
    let mut out = Vec::new();
    for c in list {
        if c.dir {
            continue; // Z12: directories
        }
        // Z7: the local header agrees with the central directory.
        let l = c.local;
        if l + 30 > cd_start || u32_at(b, l)? != LOCAL {
            return Err(FormatError::with(Reason::Corrupt, c.name));
        }
        let lflags = u16_at(b, l + 6)?;
        let lmethod = u16_at(b, l + 8)?;
        let (lcrc, lcsize, lsize) = (u32_at(b, l + 14)?, u32_at(b, l + 18)?, u32_at(b, l + 22)?);
        let (lnlen, lxlen) = (u16_at(b, l + 26)? as usize, u16_at(b, l + 28)? as usize);
        let lname = b.get(l + 30..l + 30 + lnlen).ok_or(Reason::Corrupt)?;
        let descriptor = c.flags & 0x0008 != 0;
        if lname != c.name.as_bytes()
            || lmethod != c.method
            || lflags & 0x0041 != 0
            || (lflags & 0x0008 != 0) != descriptor
            || (!descriptor && (lcrc != c.crc || lcsize != c.csize || lsize != c.size))
        {
            return Err(FormatError::with(Reason::Corrupt, c.name));
        }
        let start = l + 30 + lnlen + lxlen;
        let raw = start
            .checked_add(c.csize as usize)
            .filter(|end| *end <= cd_start)
            .and_then(|end| b.get(start..end))
            .ok_or_else(|| FormatError::with(Reason::Corrupt, c.name.clone()))?;
        // Z8: the content as declared.
        let data = if c.method == 0 {
            raw.to_vec()
        } else {
            let mut d = Vec::with_capacity((c.size as usize).min(1 << 24));
            flate2::read::DeflateDecoder::new(raw)
                .take(c.size as u64 + 1)
                .read_to_end(&mut d)
                .map_err(|_| FormatError::with(Reason::Corrupt, c.name.clone()))?;
            d
        };
        if (c.method == 0 && c.csize != c.size) || data.len() != c.size as usize || crc32fast::hash(&data) != c.crc {
            return Err(FormatError::with(Reason::Corrupt, c.name));
        }
        out.push(Entry { name: c.name, data });
    }
    Ok(out)
}

/// Stored (method 0), flag 0x0800 (UTF-8 names), time and date 0, no extra fields, no comment, CRC-32 right, entries
/// sorted by name (byte order): the same entries give the same bytes (spec §9.1).
pub fn write_stored(entries: &[Entry]) -> Vec<u8> {
    let mut sorted: Vec<&Entry> = entries.iter().collect();
    sorted.sort_by(|a, b| a.name.as_bytes().cmp(b.name.as_bytes()));
    let mut out = Vec::new();
    let mut central = Vec::new();
    for e in &sorted {
        let offset = out.len() as u32;
        let crc = crc32fast::hash(&e.data);
        let n = e.name.as_bytes();
        let len = (e.data.len() as u32).to_le_bytes();
        out.extend(LOCAL.to_le_bytes());
        out.extend(20u16.to_le_bytes());
        out.extend(0x0800u16.to_le_bytes());
        out.extend(0u16.to_le_bytes()); // stored
        out.extend([0u8; 4]); // time, date
        out.extend(crc.to_le_bytes());
        out.extend(len);
        out.extend(len);
        out.extend((n.len() as u16).to_le_bytes());
        out.extend(0u16.to_le_bytes());
        out.extend(n);
        out.extend(&e.data);
        central.extend(CENTRAL.to_le_bytes());
        central.extend(20u16.to_le_bytes());
        central.extend(20u16.to_le_bytes());
        central.extend(0x0800u16.to_le_bytes());
        central.extend(0u16.to_le_bytes());
        central.extend([0u8; 4]);
        central.extend(crc.to_le_bytes());
        central.extend(len);
        central.extend(len);
        central.extend((n.len() as u16).to_le_bytes());
        central.extend([0u8; 8]); // extra, comment, disk, internal attributes
        central.extend(0u32.to_le_bytes()); // external attributes
        central.extend(offset.to_le_bytes());
        central.extend(n);
    }
    let start = out.len() as u32;
    let count = sorted.len() as u16;
    out.extend(&central);
    out.extend(END.to_le_bytes());
    out.extend([0u8; 4]);
    out.extend(count.to_le_bytes());
    out.extend(count.to_le_bytes());
    out.extend((central.len() as u32).to_le_bytes());
    out.extend(start.to_le_bytes());
    out.extend(0u16.to_le_bytes());
    out
}

#[cfg(test)]
pub(crate) mod testzip {
    //! A zip writer for tests that makes what the reader must refuse.
    use std::io::Write;

    #[derive(Clone)]
    pub struct E {
        pub name: String,
        pub data: Vec<u8>,
        pub deflate: bool,
        pub flags: u16,
        pub link: bool,
        /// Written into the local header instead of the real CRC (None: the real one).
        pub local_crc: Option<u32>,
        pub central_crc: Option<u32>,
        pub local_name: Option<String>,
        pub local_method: Option<u16>,
        /// The data descriptor style: zeros in the local header, a descriptor after the data.
        pub descriptor: bool,
    }

    pub fn e(name: &str, data: &[u8]) -> E {
        E { name: name.into(), data: data.to_vec(), deflate: false, flags: 0x0800, link: false, local_crc: None, central_crc: None, local_name: None, local_method: None, descriptor: false }
    }

    pub fn zip(entries: &[E], comment: &[u8], comment_len: Option<u16>) -> Vec<u8> {
        let (mut body, mut cen) = (Vec::new(), Vec::new());
        for x in entries {
            let packed = if x.deflate {
                let mut z = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
                z.write_all(&x.data).unwrap();
                z.finish().unwrap()
            } else {
                x.data.clone()
            };
            let crc = crc32fast::hash(&x.data);
            let method: u16 = if x.deflate { 8 } else { 0 };
            let flags = x.flags | if x.descriptor { 0x0008 } else { 0 };
            let off = body.len() as u32;
            let lname = x.local_name.clone().unwrap_or_else(|| x.name.clone());
            body.extend(0x0403_4b50u32.to_le_bytes());
            body.extend(20u16.to_le_bytes());
            body.extend(flags.to_le_bytes());
            body.extend(x.local_method.unwrap_or(method).to_le_bytes());
            body.extend([0u8; 4]);
            if x.descriptor {
                body.extend([0u8; 12]);
            } else {
                body.extend(x.local_crc.unwrap_or(crc).to_le_bytes());
                body.extend((packed.len() as u32).to_le_bytes());
                body.extend((x.data.len() as u32).to_le_bytes());
            }
            body.extend((lname.len() as u16).to_le_bytes());
            body.extend(0u16.to_le_bytes());
            body.extend(lname.as_bytes());
            body.extend(&packed);
            if x.descriptor {
                body.extend(0x0807_4b50u32.to_le_bytes());
                body.extend(crc.to_le_bytes());
                body.extend((packed.len() as u32).to_le_bytes());
                body.extend((x.data.len() as u32).to_le_bytes());
            }
            cen.extend(0x0201_4b50u32.to_le_bytes());
            cen.extend([0x14, 0x03]);
            cen.extend(20u16.to_le_bytes());
            cen.extend(flags.to_le_bytes());
            cen.extend(method.to_le_bytes());
            cen.extend([0u8; 4]);
            cen.extend(x.central_crc.unwrap_or(crc).to_le_bytes());
            cen.extend((packed.len() as u32).to_le_bytes());
            cen.extend((x.data.len() as u32).to_le_bytes());
            cen.extend((x.name.len() as u16).to_le_bytes());
            cen.extend([0u8; 8]);
            let mode: u32 = if x.link { 0o120777 } else { 0o100644 };
            cen.extend((mode << 16).to_le_bytes());
            cen.extend(off.to_le_bytes());
            cen.extend(x.name.as_bytes());
        }
        let n = entries.len() as u16;
        let (cen_off, cen_len) = (body.len() as u32, cen.len() as u32);
        body.extend(cen);
        body.extend(0x0605_4b50u32.to_le_bytes());
        body.extend([0u8; 4]);
        body.extend(n.to_le_bytes());
        body.extend(n.to_le_bytes());
        body.extend(cen_len.to_le_bytes());
        body.extend(cen_off.to_le_bytes());
        body.extend(comment_len.unwrap_or(comment.len() as u16).to_le_bytes());
        body.extend(comment);
        body
    }
}

#[cfg(test)]
mod tests {
    use super::testzip::{e, zip};
    use super::*;

    const PKG: Limits = Limits { max_bytes: 1 << 20, max_entries: 100, allow_deflate: false, allow_descriptor: false };
    const PLUGIN: Limits = Limits { max_bytes: 1 << 20, max_entries: 100, allow_deflate: true, allow_descriptor: true };

    fn reason(r: Result<Vec<Entry>, FormatError>) -> Reason {
        r.unwrap_err().reason
    }

    #[test]
    fn written_reads_back_the_same_and_the_same_entries_give_the_same_bytes() {
        let entries = vec![Entry::new("package.json", b"{}".to_vec()), Entry::new("blobs/x", vec![0, 1, 2, 255])];
        let z = write_stored(&entries);
        let back = read(&z, &PKG).unwrap();
        assert_eq!(back.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["blobs/x", "package.json"], "sorted by name");
        assert_eq!(back[1].data, b"{}");
        let mut reversed = entries.clone();
        reversed.reverse();
        assert_eq!(write_stored(&reversed), z);
        assert_eq!(crc32fast::hash(b"123456789"), 0xCBF4_3926);
    }

    #[test]
    fn deflate_and_descriptors_only_where_allowed_and_junk_and_folders_left_out() {
        let mut d = e("main.js", b"export default {};export default {};export default {};");
        d.deflate = true;
        let mut desc = e("lib/a.js", b"abc");
        desc.deflate = true;
        desc.descriptor = true;
        let z = zip(&[e("pkg/", b""), d.clone(), desc.clone(), e("._main.js", b"x"), e("__MACOSX/._x", b"x"), e("a/.DS_Store", b"x")], b"", None);
        let got = read(&z, &PLUGIN).unwrap();
        assert_eq!(got, vec![Entry::new("main.js", d.data.clone()), Entry::new("lib/a.js", b"abc".to_vec())]);
        // Z6: deflate in a package; Z5: a descriptor in a package.
        assert_eq!(reason(read(&zip(&[d], b"", None), &PKG)), Reason::Unsupported);
        let mut stored_desc = e("x", b"abc");
        stored_desc.descriptor = true;
        assert_eq!(reason(read(&zip(&[stored_desc], b"", None), &PKG)), Reason::Unsupported);
    }

    #[test]
    fn each_check_has_its_refusal() {
        let ok = e("a.txt", b"hello");
        // Z1: not a zip; a comment that does not reach the end.
        assert_eq!(reason(read(b"not a zip at all, really not", &PKG)), Reason::NotZip);
        assert_eq!(reason(read(&zip(std::slice::from_ref(&ok), b"hi", Some(9)), &PKG)), Reason::NotZip);
        assert!(read(&zip(std::slice::from_ref(&ok), b"a comment", None), &PKG).is_ok(), "a right comment is fine");
        // Z2: zip64 marker; several parts.
        let mut z = zip(std::slice::from_ref(&ok), b"", None);
        let n = z.len();
        z[n - 12..n - 10].copy_from_slice(&0xFFFFu16.to_le_bytes());
        z[n - 14..n - 12].copy_from_slice(&0xFFFFu16.to_le_bytes());
        assert_eq!(reason(read(&z, &PKG)), Reason::Unsupported);
        let mut z = zip(std::slice::from_ref(&ok), b"", None);
        let n = z.len();
        z[n - 18] = 1;
        assert_eq!(reason(read(&z, &PKG)), Reason::Unsupported);
        // Z3: too many, too big.
        let many: Vec<_> = (0..3).map(|i| e(&format!("f{i}"), b"x")).collect();
        assert_eq!(reason(read(&zip(&many, b"", None), &Limits { max_entries: 2, ..PKG })), Reason::TooBig);
        assert_eq!(reason(read(&zip(&[e("big", &[0u8; 100])], b"", None), &Limits { max_bytes: 120, ..PKG })), Reason::TooBig);
        // Z4: the central directory outside the file.
        let mut z = zip(std::slice::from_ref(&ok), b"", None);
        let n = z.len();
        z[n - 6..n - 2].copy_from_slice(&0x00FF_FFFFu32.to_le_bytes());
        assert_eq!(reason(read(&z, &PKG)), Reason::Corrupt);
        // Z5: encrypted.
        let mut enc = ok.clone();
        enc.flags |= 1;
        assert_eq!(reason(read(&zip(&[enc], b"", None), &PKG)), Reason::Unsupported);
        // Z7: local header and central directory disagree (CRC, name, method).
        let mut x = ok.clone();
        x.local_crc = Some(1);
        assert_eq!(reason(read(&zip(&[x], b"", None), &PKG)), Reason::Corrupt);
        let mut x = ok.clone();
        x.local_name = Some("b.txt".into());
        assert_eq!(reason(read(&zip(&[x], b"", None), &PKG)), Reason::Corrupt);
        let mut x = ok.clone();
        x.local_method = Some(8);
        assert_eq!(reason(read(&zip(&[x], b"", None), &PLUGIN)), Reason::Corrupt);
        // Z8: the CRC both say is not the content's.
        let mut x = ok.clone();
        x.local_crc = Some(7);
        x.central_crc = Some(7);
        assert_eq!(reason(read(&zip(&[x], b"", None), &PKG)), Reason::Corrupt);
        // Z9: unsafe names.
        for bad in ["../a", "/abs", "a\\b", "c:x", "a//b", "./a"] {
            assert_eq!(reason(read(&zip(&[e(bad, b"x")], b"", None), &PKG)), Reason::UnsafePath, "{bad}");
        }
        // Z10: twice; twice in another letter case.
        assert_eq!(reason(read(&zip(&[ok.clone(), ok.clone()], b"", None), &PKG)), Reason::Duplicate);
        assert_eq!(reason(read(&zip(&[ok.clone(), e("A.TXT", b"x")], b"", None), &PKG)), Reason::Duplicate);
        // Z11: a link.
        let mut l = e("leak", b"/etc/passwd");
        l.link = true;
        assert_eq!(reason(read(&zip(&[l], b"", None), &PLUGIN)), Reason::UnsafePath);
    }

    #[test]
    fn a_changed_byte_in_a_stored_entry_is_caught() {
        let z = write_stored(&[Entry::new("a", b"hello world".to_vec())]);
        let at = z.windows(5).position(|w| w == b"hello").unwrap();
        let mut bad = z.clone();
        bad[at] = b'j';
        assert_eq!(reason(read(&bad, &PKG)), Reason::Corrupt);
    }
}
