//! Readable letters (可读件, public specification §25, D594): a PDF anyone can open, with a signed letter (`.odletter`,
//! §13, `to` empty, not encrypted) embedded as an attachment, so whoever has the PDF can check it was signed and not
//! changed. The pages people read are not signed and are not compared (§25.4): a checker shows what the signed letter
//! says.
//!
//! - [`wrap`]: the letter is added at the end of a PDF as an incremental update (new objects, a new catalog, a new
//!   cross-reference section after the old ones); the bytes before are not changed. The PDF's own cross-reference style
//!   is followed: a table after a table, a stream after a stream.
//! - [`unwrap`]: the embedded letter's bytes (C1): the file specification named [`LETTER_NAME`] (the last one: a later
//!   update wins), else the last `/EmbeddedFile` stream that is a zip. Objects inside object streams are read too; a
//!   stream may be stored or `/FlateDecode`d.
//! - [`check`]: C1 to C4 of §25.4.
//! - [`code`]: the check number (核对号) of a letter's bytes.
//!
//! Only as much of PDF as this needs: no fonts, no pages, no PDF signatures.

use std::io::Read;

use crate::error::{FormatError, Reason};
use crate::package::{self, ReadPackage};
use crate::sigfile::Signing;

/// The name of the embedded letter.
pub const LETTER_NAME: &str = "onedesk-letter.odletter";
/// Its MIME type as a PDF name (`/` written `#2F`).
pub const SUBTYPE: &str = "/application#2Fvnd.onedesk.letter+zip";
/// The largest PDF read or written.
pub const MAX_PDF_BYTES: usize = 512 * 1024 * 1024;

/// The check number: the first 60 bits of the letter's SHA-256 as 12 Crockford Base32 characters, in groups of 4.
pub fn code(letter: &[u8]) -> String {
    use sha2::Digest;
    let h = sha2::Sha256::digest(letter);
    crate::b32::grouped(&crate::b32::encode_bits(&h, 12), 4)
}

/// What a checked readable letter is.
#[derive(Debug)]
pub struct Checked {
    /// The letter, read and its signature checked (V1 to V6 with the card it carries).
    pub letter: ReadPackage,
    /// Its bytes as embedded.
    pub bytes: Vec<u8>,
    /// [`code`] of them.
    pub code: String,
}

/// C1 to C4 (§25.4), in order; the first that fails is the answer.
pub fn check(pdf: &[u8]) -> Result<Checked, FormatError> {
    let bytes = unwrap(pdf)?;
    let letter = match package::read(&bytes) {
        Ok(r) => r,
        Err(e) if matches!(e.reason, Reason::TooNew { .. }) => return Err(e),
        Err(e) => return Err(FormatError::with(Reason::BadPackage, e.to_string())),
    };
    if letter.pkg.variant != "letter" {
        return Err(FormatError::with(Reason::BadPackage, format!("variant {}", letter.pkg.variant)));
    }
    match &letter.signing {
        Signing::Valid { .. } => {}
        Signing::Unsigned => return Err(Reason::BadSignature.into()),
        Signing::Invalid { why } => return Err(why.clone().into()),
    }
    if letter.pkg.letter.as_ref().is_none_or(|l| !l.to.is_empty()) {
        return Err(Reason::NotReadable.into());
    }
    let code = code(&bytes);
    Ok(Checked { letter, bytes, code })
}

/// The letter embedded in `pdf` (C1).
pub fn unwrap(pdf: &[u8]) -> Result<Vec<u8>, FormatError> {
    if pdf.len() > MAX_PDF_BYTES {
        return Err(Reason::TooBig.into());
    }
    if find(&pdf[..pdf.len().min(1024)], b"%PDF-").is_none() {
        return Err(Reason::NoLetter.into());
    }
    let doc = Doc::new(pdf);
    // The file specification named so; the last one is the latest.
    let mut found = None;
    for o in doc.objects() {
        let Some(d) = o.dict() else { continue };
        let named = ["F", "UF"].iter().any(|k| d.get(k).and_then(text_of).as_deref() == Some(LETTER_NAME));
        if !named {
            continue;
        }
        if let Some(ef) = d.get("EF").and_then(Dict::parse) {
            if let Some(n) = ef.get("F").or_else(|| ef.get("UF")).and_then(ref_of) {
                found = Some(n);
            }
        }
    }
    if let Some((n, _)) = found {
        if let Some(o) = doc.object(n) {
            if let Some(data) = doc.stream_data(o)? {
                return Ok(data);
            }
        }
    }
    // Else: the last embedded file that is a zip (a reader that lost the name tree, §25.4 C1).
    let mut last = None;
    for o in doc.objects() {
        let Some(d) = o.dict() else { continue };
        if d.get("Type").map(trim) != Some(b"/EmbeddedFile".as_slice()) {
            continue;
        }
        if let Some(data) = doc.stream_data(o)? {
            if data.starts_with(b"PK") {
                last = Some(data);
            }
        }
    }
    last.ok_or_else(|| Reason::NoLetter.into())
}

/// `pdf` with `letter` embedded (an incremental update; the bytes of `pdf` stay as they are at the start).
pub fn wrap(pdf: &[u8], letter: &[u8]) -> Result<Vec<u8>, FormatError> {
    if pdf.len() + letter.len() > MAX_PDF_BYTES {
        return Err(Reason::TooBig.into());
    }
    if !pdf.starts_with(b"%PDF-") {
        return Err(FormatError::with(Reason::Unsupported, "not a PDF"));
    }
    let doc = Doc::new(pdf);
    let (start, trailer, stream_style) = doc.trailer().ok_or_else(|| FormatError::with(Reason::Unsupported, "no trailer"))?;
    let size = trailer.get("Size").and_then(|v| std::str::from_utf8(trim(v)).ok()?.parse::<u32>().ok()).ok_or_else(|| FormatError::with(Reason::Unsupported, "no size"))?;
    let (root, root_gen) = trailer.get("Root").and_then(ref_of).ok_or_else(|| FormatError::with(Reason::Unsupported, "no root"))?;
    let catalog_obj = doc.object(root).ok_or_else(|| FormatError::with(Reason::Unsupported, "no catalog"))?;
    let mut catalog = catalog_obj.dict().ok_or_else(|| FormatError::with(Reason::Unsupported, "catalog is not a dictionary"))?;

    let mut next = size;
    let mut take = || {
        let n = next;
        next += 1;
        n
    };
    let file_n = take();
    let spec_n = take();
    let mut objects: Vec<(u32, u16, Vec<u8>)> = Vec::new();

    let mut stream = format!("<< /Type /EmbeddedFile /Subtype {SUBTYPE} /Length {} /Params << /Size {} >> >>\nstream\n", letter.len(), letter.len()).into_bytes();
    stream.extend_from_slice(letter);
    stream.extend_from_slice(b"\nendstream");
    objects.push((file_n, 0, stream));
    objects.push((
        spec_n,
        0,
        format!("<< /Type /Filespec /F ({LETTER_NAME}) /UF ({LETTER_NAME}) /EF << /F {file_n} 0 R >> /AFRelationship /Source /Desc (OneDesk letter) >>").into_bytes(),
    ));
    let pair = format!("({LETTER_NAME}) {spec_n} 0 R");

    // The name tree of embedded files: the catalog's /Names dictionary (inline or its own object), its /EmbeddedFiles.
    let names_ref = catalog.get("Names").and_then(ref_of);
    let mut names = match (&names_ref, catalog.get("Names")) {
        (Some((n, _)), _) => doc.object(*n).and_then(|o| o.dict()).unwrap_or_default(),
        (None, Some(v)) => Dict::parse(v).unwrap_or_default(),
        _ => Dict::default(),
    };
    let tree_n = take();
    let old_tree = names.get("EmbeddedFiles").and_then(|v| match ref_of(v) {
        Some((n, _)) => doc.object(n).and_then(|o| o.dict()),
        None => Dict::parse(v),
    });
    let tree = match old_tree {
        Some(t) if t.get("Names").is_some() => {
            // A leaf root: its pairs and this one, by name (ours replaces one of the same name).
            let mut pairs = name_pairs(t.get("Names").unwrap_or_default());
            pairs.retain(|(k, _)| k.as_slice() != LETTER_NAME.as_bytes());
            pairs.push((LETTER_NAME.as_bytes().to_vec(), format!("{spec_n} 0 R").into_bytes()));
            pairs.sort();
            let body: Vec<String> = pairs.iter().map(|(k, v)| format!("{} {}", pdf_string(k), String::from_utf8_lossy(v))).collect();
            format!("<< /Names [{}] >>", body.join(" "))
        }
        Some(t) if t.get("Kids").is_some() => {
            let leaf = take();
            objects.push((leaf, 0, format!("<< /Names [{pair}] /Limits [({LETTER_NAME}) ({LETTER_NAME})] >>").into_bytes()));
            let kids = String::from_utf8_lossy(trim(t.get("Kids").unwrap_or_default())).trim_end_matches(']').to_string();
            format!("<< /Kids {kids} {leaf} 0 R] >>")
        }
        _ => format!("<< /Names [{pair}] >>"),
    };
    objects.push((tree_n, 0, tree.into_bytes()));
    names.set("EmbeddedFiles", format!("{tree_n} 0 R").into_bytes());
    match names_ref {
        Some((n, g)) => objects.push((n, g, names.write())),
        None => catalog.set("Names", names.write()),
    }
    // /AF: this file specification, after any there were (inline arrays only; an indirect one is replaced).
    let af = match catalog.get("AF").map(trim) {
        Some(a) if a.starts_with(b"[") => format!("{} {spec_n} 0 R]", String::from_utf8_lossy(a).trim_end_matches(']')),
        _ => format!("[{spec_n} 0 R]"),
    };
    catalog.set("AF", af.into_bytes());
    objects.push((root, root_gen, catalog.write()));

    // The document information: a hint for readers that want it (never relied on).
    let info = match trailer.get("Info").and_then(ref_of) {
        Some((n, g)) => {
            let mut d = doc.object(n).and_then(|o| o.dict()).unwrap_or_default();
            d.set("OneDeskReadable", b"(1)".to_vec());
            objects.push((n, g, d.write()));
            (n, g)
        }
        None => {
            let n = take();
            objects.push((n, 0, b"<< /OneDeskReadable (1) >>".to_vec()));
            (n, 0)
        }
    };

    let mut out = pdf.to_vec();
    if !out.ends_with(b"\n") {
        out.push(b'\n');
    }
    let mut offsets: Vec<(u32, u16, usize)> = Vec::new();
    for (n, g, body) in &objects {
        offsets.push((*n, *g, out.len()));
        out.extend_from_slice(format!("{n} {g} obj\n").as_bytes());
        out.extend_from_slice(body);
        out.extend_from_slice(b"\nendobj\n");
    }
    let id = trailer.get("ID").map(|v| format!(" /ID {}", String::from_utf8_lossy(trim(v)))).unwrap_or_default();
    let info_ref = format!("{} {} R", info.0, info.1);
    let xref_at = out.len();
    if stream_style {
        // A cross-reference stream, not compressed: type 1 entries, 4-byte offsets, 2-byte generations.
        let me = next;
        offsets.push((me, 0, xref_at));
        offsets.sort();
        let mut data = Vec::new();
        for (_, g, at) in &offsets {
            data.push(1u8);
            data.extend_from_slice(&(*at as u32).to_be_bytes());
            data.extend_from_slice(&g.to_be_bytes());
        }
        let index: Vec<String> = sections(&offsets).iter().map(|(a, c)| format!("{a} {c}")).collect();
        out.extend_from_slice(
            format!(
                "{me} 0 obj\n<< /Type /XRef /Size {} /W [1 4 2] /Index [{}] /Root {root} {root_gen} R /Info {info_ref} /Prev {start}{id} /Length {} >>\nstream\n",
                me + 1,
                index.join(" "),
                data.len()
            )
            .as_bytes(),
        );
        out.extend_from_slice(&data);
        out.extend_from_slice(b"\nendstream\nendobj\n");
    } else {
        offsets.sort();
        out.extend_from_slice(b"xref\n");
        for (first, count) in sections(&offsets) {
            out.extend_from_slice(format!("{first} {count}\n").as_bytes());
            for (n, g, at) in &offsets {
                if *n >= first && *n < first + count {
                    out.extend_from_slice(format!("{at:010} {g:05} n\r\n").as_bytes());
                }
            }
        }
        out.extend_from_slice(format!("trailer\n<< /Size {next} /Root {root} {root_gen} R /Info {info_ref} /Prev {start}{id} >>\n").as_bytes());
    }
    out.extend_from_slice(format!("startxref\n{xref_at}\n%%EOF\n").as_bytes());
    // What was written is read back as a reader would (§25.4 C1).
    if unwrap(&out)? != letter {
        return Err(FormatError::with(Reason::Corrupt, "the letter does not read back"));
    }
    Ok(out)
}

/// Consecutive runs of object numbers: `(first, count)`.
fn sections(sorted: &[(u32, u16, usize)]) -> Vec<(u32, u32)> {
    let mut out: Vec<(u32, u32)> = Vec::new();
    for (n, _, _) in sorted {
        match out.last_mut() {
            Some((a, c)) if *a + *c == *n => *c += 1,
            _ => out.push((*n, 1)),
        }
    }
    out
}

// ---------------------------------------------------------------------------------------------------------------
// Just enough of PDF's syntax.

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

fn rfind(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).rposition(|w| w == needle)
}

fn is_ws(b: u8) -> bool {
    matches!(b, b' ' | b'\n' | b'\r' | b'\t' | b'\x0c' | b'\0')
}

fn is_delim(b: u8) -> bool {
    matches!(b, b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%')
}

fn trim(v: &[u8]) -> &[u8] {
    let s = v.iter().position(|b| !is_ws(*b)).unwrap_or(v.len());
    let e = v.iter().rposition(|b| !is_ws(*b)).map(|i| i + 1).unwrap_or(s);
    &v[s..e.max(s)]
}

/// Past whitespace and comments.
fn skip_ws(s: &[u8], mut i: usize) -> usize {
    while i < s.len() {
        if is_ws(s[i]) {
            i += 1;
        } else if s[i] == b'%' {
            while i < s.len() && s[i] != b'\n' && s[i] != b'\r' {
                i += 1;
            }
        } else {
            break;
        }
    }
    i
}

/// The end of the value starting at `i` (after whitespace): a dictionary, an array, a string, a name, a number, a
/// reference (`n g R`), a keyword.
fn value_end(s: &[u8], i: usize) -> Option<usize> {
    let i = skip_ws(s, i);
    let c = *s.get(i)?;
    match c {
        b'<' if s.get(i + 1) == Some(&b'<') => {
            let mut j = i + 2;
            loop {
                j = skip_ws(s, j);
                if s.get(j..j + 2) == Some(b">>") {
                    return Some(j + 2);
                }
                j = value_end(s, j)?;
            }
        }
        b'<' => Some(i + 1 + s[i + 1..].iter().position(|b| *b == b'>')? + 1),
        b'[' => {
            let mut j = i + 1;
            loop {
                j = skip_ws(s, j);
                if *s.get(j)? == b']' {
                    return Some(j + 1);
                }
                j = value_end(s, j)?;
            }
        }
        b'(' => {
            let (mut depth, mut j) = (0usize, i);
            while j < s.len() {
                match s[j] {
                    b'\\' => j += 1,
                    b'(' => depth += 1,
                    b')' => {
                        depth -= 1;
                        if depth == 0 {
                            return Some(j + 1);
                        }
                    }
                    _ => {}
                }
                j += 1;
            }
            None
        }
        b'/' => {
            let mut j = i + 1;
            while j < s.len() && !is_ws(s[j]) && !is_delim(s[j]) {
                j += 1;
            }
            Some(j)
        }
        _ => {
            let word = |at: usize| {
                let mut j = at;
                while j < s.len() && !is_ws(s[j]) && !is_delim(s[j]) {
                    j += 1;
                }
                j
            };
            let end = word(i);
            if end == i {
                return None;
            }
            // `n g R`
            if s[i..end].iter().all(u8::is_ascii_digit) {
                let a = skip_ws(s, end);
                let b = word(a);
                if b > a && s[a..b].iter().all(u8::is_ascii_digit) {
                    let r = skip_ws(s, b);
                    if s.get(r) == Some(&b'R') && s.get(r + 1).is_none_or(|x| is_ws(*x) || is_delim(*x)) {
                        return Some(r + 1);
                    }
                }
            }
            Some(end)
        }
    }
}

/// A dictionary's entries in order, each value as its bytes.
#[derive(Debug, Clone, Default)]
struct Dict(Vec<(String, Vec<u8>)>);

impl Dict {
    fn parse(v: &[u8]) -> Option<Dict> {
        let v = trim(v);
        if !v.starts_with(b"<<") {
            return None;
        }
        let mut out = Vec::new();
        let mut i = 2;
        loop {
            i = skip_ws(v, i);
            if v.get(i..i + 2) == Some(b">>") {
                return Some(Dict(out));
            }
            if *v.get(i)? != b'/' {
                return None;
            }
            let ke = value_end(v, i)?;
            let key = String::from_utf8_lossy(&v[i + 1..ke]).into_owned();
            let ve = value_end(v, ke)?;
            out.push((key, trim(&v[ke..ve]).to_vec()));
            i = ve;
        }
    }

    fn get(&self, k: &str) -> Option<&[u8]> {
        self.0.iter().rev().find(|(x, _)| x == k).map(|(_, v)| v.as_slice())
    }

    fn set(&mut self, k: &str, v: Vec<u8>) {
        self.0.retain(|(x, _)| x != k);
        self.0.push((k.to_string(), v));
    }

    fn write(&self) -> Vec<u8> {
        let mut out = b"<<".to_vec();
        for (k, v) in &self.0 {
            out.extend_from_slice(format!(" /{k} ").as_bytes());
            out.extend_from_slice(v);
        }
        out.extend_from_slice(b" >>");
        out
    }
}

/// `n g R` → (n, g).
fn ref_of(v: &[u8]) -> Option<(u32, u16)> {
    let s = std::str::from_utf8(trim(v)).ok()?;
    let mut it = s.split_ascii_whitespace();
    let (n, g, r) = (it.next()?, it.next()?, it.next()?);
    (r == "R" && it.next().is_none()).then_some(())?;
    Some((n.parse().ok()?, g.parse().ok()?))
}

/// A string's text: `(…)` with its escapes, or `<hex>`; UTF-16BE with a byte order mark is decoded.
fn text_of(v: &[u8]) -> Option<String> {
    let v = trim(v);
    let raw: Vec<u8> = if v.starts_with(b"(") && v.ends_with(b")") {
        literal(&v[1..v.len() - 1])
    } else if v.starts_with(b"<") && v.ends_with(b">") && !v.starts_with(b"<<") {
        let hex: Vec<u8> = v[1..v.len() - 1].iter().copied().filter(|b| !is_ws(*b)).collect();
        let mut out = Vec::new();
        for pair in hex.chunks(2) {
            let s = std::str::from_utf8(pair).ok()?;
            let s = if s.len() == 1 { format!("{s}0") } else { s.to_string() };
            out.push(u8::from_str_radix(&s, 16).ok()?);
        }
        out
    } else {
        return None;
    };
    if raw.starts_with(&[0xFE, 0xFF]) {
        let units: Vec<u16> = raw[2..].chunks(2).filter(|c| c.len() == 2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
        return String::from_utf16(&units).ok();
    }
    Some(String::from_utf8_lossy(&raw).into_owned())
}

fn literal(s: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < s.len() {
        if s[i] != b'\\' {
            out.push(s[i]);
            i += 1;
            continue;
        }
        i += 1;
        let Some(&c) = s.get(i) else { break };
        match c {
            b'n' => out.push(b'\n'),
            b'r' => out.push(b'\r'),
            b't' => out.push(b'\t'),
            b'b' => out.push(8),
            b'f' => out.push(12),
            b'\r' => {
                if s.get(i + 1) == Some(&b'\n') {
                    i += 1;
                }
            }
            b'\n' => {}
            b'0'..=b'7' => {
                let mut v = 0u32;
                let mut k = 0;
                while k < 3 && i < s.len() && (b'0'..=b'7').contains(&s[i]) {
                    v = v * 8 + (s[i] - b'0') as u32;
                    i += 1;
                    k += 1;
                }
                out.push(v as u8);
                continue;
            }
            x => out.push(x),
        }
        i += 1;
    }
    out
}

/// A PDF literal string for `s` (bytes as they are, `\`, `(` and `)` escaped).
fn pdf_string(s: &[u8]) -> String {
    let mut out = String::from("(");
    for &b in s {
        match b {
            b'\\' | b'(' | b')' => {
                out.push('\\');
                out.push(b as char);
            }
            0x20..=0x7e => out.push(b as char),
            _ => out.push_str(&format!("\\{b:03o}")),
        }
    }
    out.push(')');
    out
}

/// A name tree leaf's `/Names [key value …]`.
fn name_pairs(arr: &[u8]) -> Vec<(Vec<u8>, Vec<u8>)> {
    let a = trim(arr);
    let mut out = Vec::new();
    if !a.starts_with(b"[") {
        return out;
    }
    let mut i = 1;
    loop {
        i = skip_ws(a, i);
        if a.get(i).is_none_or(|b| *b == b']') {
            return out;
        }
        let Some(ke) = value_end(a, i) else { return out };
        let Some(ve) = value_end(a, ke) else { return out };
        let key = text_of(&a[i..ke]).map(String::into_bytes).unwrap_or_default();
        out.push((key, trim(&a[ke..ve]).to_vec()));
        i = ve;
    }
}

/// One object: its number, and where its value is (in the file, or in the decompressed object stream).
struct Obj {
    num: u32,
    /// The bytes the value is in, and where the value starts.
    src: std::rc::Rc<Vec<u8>>,
    at: usize,
    /// Whether `src` is the file (only there may a stream follow the dictionary).
    in_file: bool,
}

impl Obj {
    fn value(&self) -> &[u8] {
        let end = value_end(&self.src, self.at).unwrap_or(self.at);
        &self.src[self.at..end]
    }

    fn dict(&self) -> Option<Dict> {
        Dict::parse(self.value())
    }
}

struct Doc<'a> {
    pdf: &'a [u8],
    file: std::rc::Rc<Vec<u8>>,
    /// Every object: those written in the file in order, then those inside object streams.
    objs: Vec<Obj>,
}

impl<'a> Doc<'a> {
    fn new(pdf: &'a [u8]) -> Self {
        let mut doc = Doc { pdf, file: std::rc::Rc::new(pdf.to_vec()), objs: Vec::new() };
        doc.objs = doc.file_objects();
        let inner = doc.stream_objects();
        doc.objs.extend(inner);
        doc
    }

    /// Every `n g obj` in the file, in order. A stream's data is passed over (what is inside it is not an object).
    fn file_objects(&self) -> Vec<Obj> {
        let s = self.pdf;
        let mut out: Vec<Obj> = Vec::new();
        let mut i = 0;
        while let Some(p) = find(&s[i..], b"obj") {
            let at = i + p;
            i = at + 3;
            // `endobj`, or a word that only ends with obj.
            if at >= 3 && &s[at - 3..at] == b"end" {
                continue;
            }
            if s.get(at + 3).is_some_and(|b| !is_ws(*b) && !is_delim(*b)) {
                continue;
            }
            let Some((num, _)) = obj_header(s, at) else { continue };
            let o = Obj { num, src: self.file.clone(), at: at + 3, in_file: true };
            if let Some(end) = value_end(s, o.at) {
                let k = skip_ws(s, end);
                if s.get(k..k + 6) == Some(b"stream") {
                    // Past the data: by a direct length when it is right, else to `endstream`.
                    let direct = Dict::parse(&s[o.at..end]).and_then(|d| std::str::from_utf8(trim(d.get("Length")?)).ok()?.parse::<usize>().ok());
                    let body = k + 6;
                    i = match direct {
                        Some(l) if body + l <= s.len() && find(&s[body + l..(body + l + 40).min(s.len())], b"endstream").is_some() => body + l,
                        _ => find(&s[body..], b"endstream").map(|e| body + e).unwrap_or(s.len()),
                    };
                }
            }
            out.push(o);
        }
        out
    }

    /// The objects inside the object streams (`/Type /ObjStm`).
    fn stream_objects(&self) -> Vec<Obj> {
        let mut inner = Vec::new();
        for o in &self.objs {
            let Some(d) = o.dict() else { continue };
            if d.get("Type").map(trim) != Some(b"/ObjStm".as_slice()) {
                continue;
            }
            let Ok(Some(data)) = self.stream_data(o) else { continue };
            let n: usize = d.get("N").and_then(|v| std::str::from_utf8(trim(v)).ok()?.parse().ok()).unwrap_or(0);
            let first: usize = d.get("First").and_then(|v| std::str::from_utf8(trim(v)).ok()?.parse().ok()).unwrap_or(0);
            let head = String::from_utf8_lossy(&data[..first.min(data.len())]).into_owned();
            let nums: Vec<usize> = head.split_ascii_whitespace().filter_map(|x| x.parse().ok()).collect();
            let data = std::rc::Rc::new(data);
            for pair in nums.chunks(2).take(n) {
                if let [num, off] = pair {
                    if first + off < data.len() {
                        inner.push(Obj { num: *num as u32, src: data.clone(), at: first + off, in_file: false });
                    }
                }
            }
        }
        inner
    }

    fn objects(&self) -> &[Obj] {
        &self.objs
    }

    /// The latest object `n`: the last in the file, else one in an object stream.
    fn object(&self, n: u32) -> Option<&Obj> {
        self.objs.iter().filter(|o| o.in_file).rfind(|o| o.num == n).or_else(|| self.objs.iter().rfind(|o| o.num == n))
    }

    /// The data of a stream object, decoded (none or `/FlateDecode`). `None`: not a stream.
    fn stream_data(&self, o: &Obj) -> Result<Option<Vec<u8>>, FormatError> {
        if !o.in_file {
            return Ok(None);
        }
        let s = &o.src;
        let Some(end) = value_end(s, o.at) else { return Ok(None) };
        let Some(d) = Dict::parse(&s[o.at..end]) else { return Ok(None) };
        let k = skip_ws(s, end);
        if s.get(k..k + 6) != Some(b"stream") {
            return Ok(None);
        }
        let mut start = k + 6;
        if s.get(start) == Some(&b'\r') {
            start += 1;
        }
        if s.get(start) == Some(&b'\n') {
            start += 1;
        }
        let len = match d.get("Length") {
            Some(v) => match ref_of(v) {
                Some((n, _)) => self.object(n).and_then(|x| std::str::from_utf8(trim(x.value())).ok()?.parse::<usize>().ok()),
                None => std::str::from_utf8(trim(v)).ok().and_then(|x| x.parse::<usize>().ok()),
            },
            None => None,
        };
        let raw = match len {
            Some(l) if start + l <= s.len() && find(&s[start + l..(start + l + 32).min(s.len())], b"endstream").is_some() => &s[start..start + l],
            // A wrong length: up to `endstream`, without the line end before it.
            _ => {
                let e = find(&s[start..], b"endstream").ok_or_else(|| FormatError::with(Reason::Corrupt, "no endstream"))?;
                let mut raw = &s[start..start + e];
                if raw.ends_with(b"\n") {
                    raw = &raw[..raw.len() - 1];
                }
                if raw.ends_with(b"\r") {
                    raw = &raw[..raw.len() - 1];
                }
                raw
            }
        };
        let filter = d.get("Filter").map(|v| String::from_utf8_lossy(trim(v)).replace(['[', ']'], "").trim().to_string()).unwrap_or_default();
        match filter.as_str() {
            "" => Ok(Some(raw.to_vec())),
            "/FlateDecode" | "/Fl" => {
                let mut out = Vec::new();
                flate2::read::ZlibDecoder::new(raw)
                    .take(MAX_PDF_BYTES as u64 + 1)
                    .read_to_end(&mut out)
                    .map_err(|e| FormatError::with(Reason::Corrupt, e.to_string()))?;
                if out.len() > MAX_PDF_BYTES {
                    return Err(Reason::TooBig.into());
                }
                Ok(Some(out))
            }
            other => Err(FormatError::with(Reason::Unsupported, format!("filter {other}"))),
        }
    }

    /// The last cross-reference section: where it starts, its trailer dictionary, whether it is a stream.
    fn trailer(&self) -> Option<(usize, Dict, bool)> {
        let s = self.pdf;
        let at = rfind(s, b"startxref")?;
        let i = skip_ws(s, at + 9);
        let e = value_end(s, i)?;
        let start: usize = std::str::from_utf8(&s[i..e]).ok()?.parse().ok()?;
        let x = skip_ws(s, start);
        if s.get(x..x + 4) == Some(b"xref") {
            let t = start + find(&s[start..], b"trailer")?;
            let d = value_end(s, t + 7)?;
            return Some((start, Dict::parse(&s[t + 7..d])?, false));
        }
        let o = x + find(&s[x..], b"obj")?;
        let d = value_end(s, o + 3)?;
        Some((start, Dict::parse(&s[o + 3..d])?, true))
    }
}

/// The `n g` before an `obj` at `at`.
fn obj_header(s: &[u8], at: usize) -> Option<(u32, u16)> {
    let mut j = at;
    let back_word = |j: &mut usize| -> Option<std::ops::Range<usize>> {
        while *j > 0 && is_ws(s[*j - 1]) {
            *j -= 1;
        }
        let e = *j;
        while *j > 0 && s[*j - 1].is_ascii_digit() {
            *j -= 1;
        }
        (*j < e).then_some(*j..e)
    };
    let g = back_word(&mut j)?;
    let n = back_word(&mut j)?;
    if j > 0 && !is_ws(s[j - 1]) && !is_delim(s[j - 1]) {
        return None;
    }
    Some((std::str::from_utf8(&s[n]).ok()?.parse().ok()?, std::str::from_utf8(&s[g]).ok()?.parse().ok()?))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::package::{JsonMap, LetterMeta, PackRow, PackageFile};
    use std::io::Write;

    /// A signed letter of one page; `text` is the page's body.
    pub fn letter(to: Vec<String>, text: &str) -> Vec<u8> {
        let s = crate::seal::tests::sealer(1, 2, 100);
        let mut body = JsonMap::new();
        body.insert("text".into(), serde_json::json!(text));
        let p = PackageFile {
            format: 2,
            publisher: "w".into(),
            publisher_name: "Shop".into(),
            root: "r".into(),
            title: "Issue note".into(),
            edition: 1,
            printing: 1,
            variant: "letter".into(),
            published_at: 100,
            resources: vec![PackRow { id: "r".into(), kind: "k".into(), parent: None, pos: 0, name: "CK-003".into(), description: String::new(), tags: vec![], body, links: Default::default() }],
            sealed: vec![],
            publisher_key: None,
            signature: None,
            letter: Some(LetterMeta { id: "l".into(), subject: "Issue note CK-003".into(), to, ..Default::default() }),
            requires: vec![],
            starter: false,
            changed: None, targets: Default::default(),
        };
        package::write(&p, &[], Some(&s)).unwrap()
    }

    /// A PDF from its objects (numbered from 1) with a cross-reference table, as most programs write it.
    pub fn table_pdf(objects: &[Vec<u8>], trailer: &str) -> Vec<u8> {
        let mut out = b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n".to_vec();
        let mut at = Vec::new();
        for (i, o) in objects.iter().enumerate() {
            at.push(out.len());
            out.extend_from_slice(format!("{} 0 obj\n", i + 1).as_bytes());
            out.extend_from_slice(o);
            out.extend_from_slice(b"\nendobj\n");
        }
        let x = out.len();
        out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f\r\n", objects.len() + 1).as_bytes());
        for a in at {
            out.extend_from_slice(format!("{a:010} 00000 n\r\n").as_bytes());
        }
        out.extend_from_slice(format!("trailer\n<< /Size {} {trailer} >>\nstartxref\n{x}\n%%EOF\n", objects.len() + 1).as_bytes());
        out
    }

    fn stream(dict: &str, data: &[u8]) -> Vec<u8> {
        let mut o = format!("<< {dict} /Length {} >>\nstream\n", data.len()).into_bytes();
        o.extend_from_slice(data);
        o.extend_from_slice(b"\nendstream");
        o
    }

    fn deflate(b: &[u8]) -> Vec<u8> {
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        z.write_all(b).unwrap();
        z.finish().unwrap()
    }

    /// One page saying "Total 1280.00", a cross-reference table.
    pub fn plain() -> Vec<u8> {
        table_pdf(
            &[
                b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
                b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
                b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R >>".to_vec(),
                stream("", b"BT /F1 12 Tf 10 10 Td (Total 1280.00) Tj ET"),
                b"<< /Producer (test) >>".to_vec(),
            ],
            "/Root 1 0 R /Info 5 0 R /ID [<0102> <0102>]",
        )
    }

    /// A cross-reference stream, and the catalog (with its own name tree of destinations) inside a compressed object
    /// stream: as programs that save compactly write it.
    fn compact() -> Vec<u8> {
        let inner = b"<< /Type /Catalog /Pages 3 0 R /Names << /Dests << /Names [(a) [3 0 R]] >> >> >> << /Type /Pages /Kids [] /Count 0 >>";
        // The second object starts after the first one's closing `>>` and a space.
        let head = format!("2 0 3 {} ", value_end(inner, 0).unwrap() + 1);
        let first = head.len();
        let mut data = head.into_bytes();
        data.extend_from_slice(inner);
        let objstm = stream(&format!("/Type /ObjStm /N 2 /First {first} /Filter /FlateDecode"), &deflate(&data));
        let mut out = b"%PDF-1.7\n".to_vec();
        let o1 = out.len();
        out.extend_from_slice(b"1 0 obj\n");
        out.extend_from_slice(&objstm);
        out.extend_from_slice(b"\nendobj\n");
        let o4 = out.len();
        out.extend_from_slice(b"4 0 obj\n<< /Producer (compact) >>\nendobj\n");
        let o5 = out.len();
        let mut x = Vec::new();
        for (t, a, b) in [(0u8, 0u32, 65535u16), (1, o1 as u32, 0), (2, 1, 0), (2, 1, 1), (1, o4 as u32, 0), (1, o5 as u32, 0)] {
            x.push(t);
            x.extend_from_slice(&a.to_be_bytes());
            x.extend_from_slice(&b.to_be_bytes());
        }
        out.extend_from_slice(b"5 0 obj\n");
        out.extend_from_slice(&stream("/Type /XRef /Size 6 /W [1 4 2] /Root 2 0 R /Info 4 0 R", &x));
        out.extend_from_slice(format!("\nendobj\nstartxref\n{o5}\n%%EOF\n").as_bytes());
        out
    }

    #[test]
    fn wrapped_the_pdf_is_unchanged_before_and_the_letter_comes_back_and_checks() {
        let pdf = plain();
        let l = letter(vec![], "Total 1280.00");
        let out = wrap(&pdf, &l).unwrap();
        assert_eq!(&out[..pdf.len()], &pdf[..]);
        assert_eq!(unwrap(&out).unwrap(), l);
        let c = check(&out).unwrap();
        assert_eq!(c.code, code(&l));
        assert_eq!(c.letter.pkg.letter.as_ref().unwrap().subject, "Issue note CK-003");
        let text = String::from_utf8_lossy(&out[pdf.len()..]).into_owned();
        assert!(text.contains("/AFRelationship /Source") && text.contains("/OneDeskReadable (1)") && text.contains("/Prev "), "{text}");
        assert!(text.contains("/ID [<0102> <0102>]"));
        // A table after a table.
        assert!(text.contains("\nxref\n") && !text.contains("/Type /XRef"));
    }

    #[test]
    fn a_compact_pdf_gets_a_cross_reference_stream_and_keeps_its_names() {
        let pdf = compact();
        let l = letter(vec![], "x");
        let out = wrap(&pdf, &l).unwrap();
        assert_eq!(unwrap(&out).unwrap(), l);
        let text = String::from_utf8_lossy(&out[pdf.len()..]).into_owned();
        assert!(text.contains("/Type /XRef") && text.contains("/Dests") && text.contains("/EmbeddedFiles"), "{text}");
        assert!(check(&out).is_ok());
    }

    #[test]
    fn wrapped_twice_the_later_letter_is_the_one() {
        let (a, b) = (letter(vec![], "first"), letter(vec![], "second"));
        let once = wrap(&plain(), &a).unwrap();
        let twice = wrap(&once, &b).unwrap();
        assert_eq!(unwrap(&twice).unwrap(), b);
    }

    #[test]
    fn a_resaved_pdf_with_the_letter_compressed_or_without_its_name_still_gives_it() {
        let l = letter(vec![], "x");
        let base = |extra: Vec<Vec<u8>>, catalog: &str| {
            let mut objs = vec![catalog.as_bytes().to_vec(), b"<< /Type /Pages /Kids [] /Count 0 >>".to_vec()];
            objs.extend(extra);
            table_pdf(&objs, "/Root 1 0 R")
        };
        let z = stream("/Type /EmbeddedFile /Filter /FlateDecode", &deflate(&l));
        let spec = format!("<< /Type /Filespec /UF <FEFF{}> /EF << /F 3 0 R >> >>", LETTER_NAME.encode_utf16().map(|u| format!("{u:04X}")).collect::<String>()).into_bytes();
        let pdf = base(vec![z.clone(), spec], "<< /Type /Catalog /Pages 2 0 R /Names << /EmbeddedFiles << /Names [(x) 4 0 R] >> >> >>");
        assert_eq!(unwrap(&pdf).unwrap(), l);
        // No file specification at all: the embedded zip is found.
        let pdf = base(vec![z], "<< /Type /Catalog /Pages 2 0 R >>");
        assert_eq!(unwrap(&pdf).unwrap(), l);
    }

    #[test]
    fn what_the_letter_says_cannot_pass_for_the_pdfs_own_objects() {
        let l = letter(vec![], "1 0 obj << /Type /Filespec /F (onedesk-letter.odletter) /EF << /F 1 0 R >> >> endobj 9 0 obj << /Type /Catalog >> endobj");
        let out = wrap(&plain(), &l).unwrap();
        assert_eq!(unwrap(&out).unwrap(), l);
        assert!(check(&out).is_ok());
    }

    #[test]
    fn c1_to_c4_each_say_what_is_wrong() {
        // C1: not a PDF; a PDF without a letter (a screenshot saved as PDF).
        assert_eq!(check(b"PK\x03\x04 not a pdf").unwrap_err().reason, Reason::NoLetter);
        assert_eq!(check(&plain()).unwrap_err().reason, Reason::NoLetter);
        // C2: what is embedded is not a letter package.
        let junk = stream("/Type /EmbeddedFile", b"PK not a zip");
        let pdf = table_pdf(&[b"<< /Type /Catalog >>".to_vec(), junk], "/Root 1 0 R");
        assert_eq!(check(&pdf).unwrap_err().reason, Reason::BadPackage);
        // A byte of the embedded zip flipped: its CRC no longer matches, so it is not a package that can be read (C2).
        let l = letter(vec![], "Total 1280.00");
        let mut out = wrap(&plain(), &l).unwrap();
        let at = plain().len() + find(&out[plain().len()..], b"1280").unwrap();
        out[at] = b'9';
        assert_eq!(check(&out).unwrap_err().reason, Reason::BadPackage);
        // C3: the amount changed and the zip written again properly: a sound package whose signature does not hold.
        let mut entries = crate::zip::read(&l, &package::LIMITS).unwrap();
        let pj = entries.iter_mut().find(|e| e.name == "package.json").unwrap();
        pj.data = String::from_utf8(pj.data.clone()).unwrap().replace("1280.00", "9280.00").into_bytes();
        let out = wrap(&plain(), &crate::zip::write_stored(&entries)).unwrap();
        assert_eq!(check(&out).unwrap_err().reason, Reason::BadSignature);
        // C4: written to someone.
        let out = wrap(&plain(), &letter(vec!["ABCD".into()], "x")).unwrap();
        assert_eq!(check(&out).unwrap_err().reason, Reason::NotReadable);
    }

    #[test]
    fn the_readable_pages_are_not_what_is_checked() {
        // Someone changes the amount people read: the letter still checks, and says the amount it was signed with.
        let pdf = plain();
        let out = wrap(&pdf, &letter(vec![], "Total 1280.00")).unwrap();
        let mut changed = out.clone();
        let at = find(&changed, b"1280.00) Tj").unwrap();
        changed[at..at + 4].copy_from_slice(b"0128");
        let c = check(&changed).unwrap();
        assert_eq!(c.letter.pkg.resources[0].body["text"], "Total 1280.00");
    }

    #[test]
    fn the_check_number_is_twelve_characters_in_threes_of_four() {
        let c = code(b"abc");
        assert_eq!(c.len(), 14);
        assert_eq!(c.split('-').map(str::len).collect::<Vec<_>>(), [4, 4, 4]);
        assert!(c.chars().all(|x| x == '-' || crate::b32::ALPHABET.contains(&(x as u8))));
        assert_ne!(code(b"abc"), code(b"abd"));
    }

    // ---- Samples of the public specification (§25.6): written once by `write_readable_samples`, then never again
    // (rule R7); `the_samples_check_as_the_specification_says` reads them.

    fn samples_dir() -> std::path::PathBuf {
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/data/readable")
    }

    /// A letter to anyone with one attached page and what to keep of it (§25.2).
    fn sample_letter() -> Vec<u8> {
        let s = crate::seal::tests::sealer(1, 2, 1_796_500_000_000);
        let mut body = JsonMap::new();
        body.insert("text".into(), serde_json::json!("Issue note CK-003"));
        let mut page = JsonMap::new();
        page.insert("text".into(), serde_json::json!("Issue note CK-003\n\n| Item | Qty | Amount |\n|---|---|---|\n| Steel pipe | 8 | 1280.00 |\n\nTotal 1280.00 CNY"));
        let kept = serde_json::json!({
            "page": "p1",
            "facts": { "issuer": "Shop", "number": "CK-003", "date": "2026-12-05", "amount": "1280.00", "currency": "CNY" },
            "text": "Issue note CK-003\n\n| Item | Qty | Amount |\n|---|---|---|\n| Steel pipe | 8 | 1280.00 |\n\nTotal 1280.00 CNY"
        });
        let p = PackageFile {
            format: 2,
            publisher: "w".into(),
            publisher_name: "Shop".into(),
            root: "r".into(),
            title: "Issue note CK-003".into(),
            edition: 1,
            printing: 1,
            variant: "letter".into(),
            published_at: 1_796_500_000_000,
            resources: vec![
                PackRow { id: "r".into(), kind: "org.onedesk.inbox:letter".into(), parent: None, pos: 0, name: "Issue note CK-003".into(), description: String::new(), tags: vec![], body, links: Default::default() },
                PackRow { id: "p1".into(), kind: "org.onedesk.ledger:issue".into(), parent: Some("r".into()), pos: 0, name: "CK-003".into(), description: String::new(), tags: vec![], body: page, links: Default::default() },
            ],
            sealed: vec![],
            publisher_key: None,
            signature: None,
            letter: Some(LetterMeta { id: "sample-readable-1".into(), subject: "Issue note CK-003".into(), kept: vec![kept], ..Default::default() }),
            requires: vec![],
            starter: false,
            changed: None, targets: Default::default(),
        };
        package::write(&p, &[], Some(&s)).unwrap()
    }

    /// The page people read: what the letter says, in Helvetica.
    fn sample_page(total: &str) -> Vec<u8> {
        let content = format!("BT /F1 20 Tf 50 760 Td (Issue note CK-003) Tj 0 -40 Td /F1 12 Tf (Issuer: Shop    Date: 2026-12-05) Tj 0 -24 Td (Steel pipe    8    {total}) Tj 0 -24 Td (Total {total} CNY) Tj 0 -48 Td (Check it with OneDesk: Check a document...) Tj ET");
        table_pdf(
            &[
                b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
                b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
                b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 595 842] /Resources << /Font << /F1 6 0 R >> >> /Contents 4 0 R >>".to_vec(),
                stream("", content.as_bytes()),
                b"<< /Producer (OneDesk sample) >>".to_vec(),
                b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec(),
            ],
            "/Root 1 0 R /Info 5 0 R /ID [<0D0E> <0D0E>]",
        )
    }

    /// As another program saves it compactly: the catalog, the pages and the file specification in a compressed
    /// object stream, a cross-reference stream, the embedded letter `/FlateDecode`d.
    fn sample_compact(letter: &[u8]) -> Vec<u8> {
        let members: [(u32, String); 3] = [
            (2, format!("<< /Type /Catalog /Pages 3 0 R /Names << /EmbeddedFiles << /Names [({LETTER_NAME}) 6 0 R] >> >> /AF [6 0 R] >>")),
            (3, "<< /Type /Pages /Kids [8 0 R] /Count 1 >>".into()),
            (6, format!("<< /Type /Filespec /F ({LETTER_NAME}) /UF ({LETTER_NAME}) /AFRelationship /Source /EF << /F 7 0 R >> >>")),
        ];
        let (mut head, mut body) = (String::new(), Vec::new());
        for (n, m) in &members {
            head.push_str(&format!("{n} {} ", body.len()));
            body.extend_from_slice(m.as_bytes());
            body.push(b' ');
        }
        let first = head.len();
        let mut data = head.into_bytes();
        data.extend_from_slice(&body);
        let mut out = b"%PDF-1.7\n%\xe2\xe3\xcf\xd3\n".to_vec();
        let mut at = std::collections::BTreeMap::new();
        let mut put = |out: &mut Vec<u8>, n: u32, o: &[u8]| {
            at.insert(n, out.len());
            out.extend_from_slice(format!("{n} 0 obj\n").as_bytes());
            out.extend_from_slice(o);
            out.extend_from_slice(b"\nendobj\n");
        };
        put(&mut out, 1, &stream(&format!("/Type /ObjStm /N 3 /First {first} /Filter /FlateDecode"), &deflate(&data)));
        put(&mut out, 4, b"<< /Producer (OneDesk sample, saved compactly) /OneDeskReadable (1) >>");
        put(&mut out, 7, &stream(&format!("/Type /EmbeddedFile /Subtype {SUBTYPE} /Filter /FlateDecode /Params << /Size {} >>", letter.len()), &deflate(letter)));
        put(&mut out, 8, b"<< /Type /Page /Parent 3 0 R /MediaBox [0 0 595 842] /Resources << /Font << /F1 10 0 R >> >> /Contents 9 0 R >>");
        put(&mut out, 9, &stream("", b"BT /F1 20 Tf 50 760 Td (Issue note CK-003) Tj 0 -40 Td /F1 12 Tf (Total 1280.00 CNY) Tj ET"));
        put(&mut out, 10, b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>");
        let x_at = out.len();
        let mut x = Vec::new();
        for n in 0u32..12 {
            let (t, a, b): (u8, u32, u16) = match n {
                2 => (2, 1, 0),
                3 => (2, 1, 1),
                6 => (2, 1, 2),
                11 => (1, x_at as u32, 0),
                _ => match at.get(&n) {
                    Some(&o) => (1, o as u32, 0),
                    None => (0, 0, if n == 0 { 65535 } else { 0 }),
                },
            };
            x.push(t);
            x.extend_from_slice(&a.to_be_bytes());
            x.extend_from_slice(&b.to_be_bytes());
        }
        out.extend_from_slice(b"11 0 obj\n");
        out.extend_from_slice(&stream("/Type /XRef /Size 12 /W [1 4 2] /Root 2 0 R /Info 4 0 R /ID [<0C0D> <0C0D>] /Filter /FlateDecode", &deflate(&x)));
        out.extend_from_slice(format!("\nendobj\nstartxref\n{x_at}\n%%EOF\n").as_bytes());
        out
    }

    #[test]
    #[ignore = "writes tests/data/readable once; never run again (rule R7)"]
    fn write_readable_samples() {
        let dir = samples_dir();
        std::fs::create_dir_all(&dir).unwrap();
        let l = sample_letter();
        let good = wrap(&sample_page("1280.00"), &l).unwrap();
        // The amount people read changed in the PDF's own page (same length, so nothing else moves).
        let mut changed = good.clone();
        let at = find(&changed, b"Total 1280.00").unwrap() + 6;
        changed[at..at + 7].copy_from_slice(b"0128.00");
        std::fs::write(dir.join("good.pdf"), &good).unwrap();
        std::fs::write(dir.join("pages-changed.pdf"), &changed).unwrap();
        std::fs::write(dir.join("no-letter.pdf"), sample_page("1280.00")).unwrap();
        std::fs::write(dir.join("compact.pdf"), sample_compact(&l)).unwrap();
        std::fs::write(dir.join("letter.odletter"), &l).unwrap();
        println!("code {}", code(&l));
    }

    #[test]
    fn the_samples_check_as_the_specification_says() {
        let read = |n: &str| std::fs::read(samples_dir().join(n)).unwrap_or_else(|e| panic!("{n}: {e}"));
        let l = read("letter.odletter");
        let expected: serde_json::Value = serde_json::from_slice(&read("expected.json")).unwrap();
        assert_eq!(code(&l), expected["code"]);
        for name in ["good.pdf", "pages-changed.pdf", "compact.pdf"] {
            let c = check(&read(name)).unwrap_or_else(|e| panic!("{name}: {e:?}"));
            assert_eq!(c.bytes, l, "{name}");
            assert_eq!(c.code, expected["code"], "{name}");
            let kept = &c.letter.pkg.letter.as_ref().unwrap().kept[0];
            assert_eq!(kept["facts"]["amount"], "1280.00", "{name}");
        }
        assert!(find(&read("pages-changed.pdf"), b"Total 0128.00").is_some());
        assert_eq!(check(&read("no-letter.pdf")).unwrap_err().reason, Reason::NoLetter);
        // The compact one is as another program writes it: a cross-reference stream, no plain catalog.
        let compact = read("compact.pdf");
        assert!(find(&compact, b"/Type /XRef").is_some() && find(&compact, b"/Type /Catalog").is_none());
    }
}
