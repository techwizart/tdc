//! Addresses of files and positions in their text, as the protocol of the editor writes them.
use serde_json::{Value, json};
use std::ops::Range;
use std::path::{Path, PathBuf};

pub(super) fn path_of(uri: &str) -> PathBuf {
    let raw = uri.strip_prefix("file://").unwrap_or(uri).as_bytes();
    let (mut out, mut i) = (vec![], 0);
    while i < raw.len() {
        let hex = raw.get(i + 1..i + 3).filter(|_| raw[i] == b'%').and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok());
        out.push(hex.unwrap_or(raw[i]));
        i += if hex.is_some() { 3 } else { 1 };
    }
    let text = String::from_utf8_lossy(&out).into_owned();
    // `/C:/work` names a drive: the first slash belongs to the address.
    let drive = matches!(text.as_bytes(), [b'/', d, b':', ..] if d.is_ascii_alphabetic());
    PathBuf::from(if drive { &text[1..] } else { &text })
}

pub(super) fn uri_of(p: &Path) -> String {
    let mut s = String::from("file://");
    // Canonical paths of some systems start with this mark, which no editor uses.
    let text = p.to_string_lossy().into_owned();
    let mut text = text.strip_prefix(r"\\?\").unwrap_or(&text).to_string();
    if matches!(text.as_bytes(), [d, b':', ..] if d.is_ascii_alphabetic()) {
        text = format!("/{}", text.replace('\\', "/"));
    }
    for (i, b) in text.bytes().enumerate() {
        if b == b':' && i == 2 {
            s.push(':');
            continue;
        }
        if b.is_ascii_alphanumeric() || b"/-._~".contains(&b) {
            s.push(b as char);
        } else {
            s += &format!("%{b:02X}");
        }
    }
    s
}

pub(super) fn offset(text: &str, p: &Value, utf8: bool) -> usize {
    let (line, col) = (p["line"].as_u64().unwrap_or(0) as usize, p["character"].as_u64().unwrap_or(0) as usize);
    let start = if line == 0 { 0 } else { text.match_indices('\n').nth(line - 1).map_or(text.len(), |m| m.0 + 1) };
    let row = text[start..].split('\n').next().unwrap_or("");
    let mut n = 0;
    for (i, c) in row.char_indices() {
        if n >= col {
            return start + i;
        }
        n += if utf8 { c.len_utf8() } else { c.len_utf16() };
    }
    start + row.len()
}

pub(super) fn position(text: &str, at: usize, utf8: bool) -> Value {
    let mut at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    let start = text[..at].rfind('\n').map_or(0, |i| i + 1);
    let row = &text[start..at];
    json!({"line": text[..start].matches('\n').count(), "character": if utf8 { row.len() } else { row.encode_utf16().count() }})
}

pub(super) fn range(text: &str, r: Range<usize>, utf8: bool) -> Value {
    json!({"start": position(text, r.start, utf8), "end": position(text, r.end, utf8)})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_and_paths_agree() {
        for (uri, path) in [
            ("file:///home/a%20b/x.tdl", "/home/a b/x.tdl"),
            ("file:///C:/my%20work/x.tdl", "C:/my work/x.tdl"),
            ("file:///c%3A/x.tdl", "c:/x.tdl"),
        ] {
            assert_eq!(path_of(uri), PathBuf::from(path));
            assert_eq!(path_of(&uri_of(Path::new(path))), PathBuf::from(path));
        }
        assert_eq!(uri_of(Path::new(r"\\?\C:\work\x.tdl")), "file:///C:/work/x.tdl");
    }
}
