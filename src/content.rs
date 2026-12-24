//! Clipboard content model and the pure conversions between clipboard MIME
//! payloads and history entries. No Wayland here, so it is unit-testable.

use crate::image_clip::ImageData;

/// MIME types a file manager uses for a list of copied/cut files.
pub const GNOME_COPIED_FILES: &str = "x-special/gnome-copied-files";
pub const URI_LIST: &str = "text/uri-list";

/// Text MIME types in order of preference.
pub const TEXT_MIMES: &[&str] = &[
    "text/plain;charset=utf-8",
    "UTF8_STRING",
    "text/plain",
    "STRING",
    "TEXT",
];

/// MIME types (or substrings) password managers set to ask clipboard managers
/// not to keep the entry.
const SECRET_HINTS: &[&str] = &["x-kde-passwordManagerHint", "x-secret-service-item"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Text,
    /// `content` holds absolute file paths, one per line.
    Files,
    /// `content` holds a label; the picture is in `Clip::image`.
    Image,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Text => "text",
            Kind::Files => "files",
            Kind::Image => "image",
        }
    }

    pub fn from_db(s: &str) -> Self {
        match s {
            "files" => Kind::Files,
            "image" => Kind::Image,
            _ => Kind::Text,
        }
    }
}

/// One captured clipboard selection, as stored in history.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Clip {
    pub kind: Kind,
    pub content: String,
    /// Set only for `Kind::Image`.
    pub image: Option<ImageData>,
}

impl Clip {
    pub fn text(s: impl Into<String>) -> Self {
        Self { kind: Kind::Text, content: s.into(), image: None }
    }

    pub fn files(paths: &[String]) -> Self {
        Self { kind: Kind::Files, content: paths.join("\n"), image: None }
    }

    pub fn image(label: String, image: ImageData) -> Self {
        Self { kind: Kind::Image, content: label, image: Some(image) }
    }

    pub fn paths(&self) -> Vec<&str> {
        self.content.lines().filter(|l| !l.is_empty()).collect()
    }

    /// The (MIME type, bytes) offers that recreate this entry on the clipboard.
    /// Text MIME types are listed once as `text/plain;charset=utf-8`; the
    /// caller adds the usual aliases.
    pub fn offers(&self) -> Vec<(&'static str, Vec<u8>)> {
        match self.kind {
            Kind::Text => vec![(TEXT_MIMES[0], self.content.clone().into_bytes())],
            Kind::Image => self
                .image
                .iter()
                .map(|i| (i.mime, i.bytes.to_vec()))
                .collect(),
            Kind::Files => {
                let uris: Vec<String> = self.paths().iter().map(|p| path_to_file_uri(p)).collect();
                // Always "copy": restoring a "cut" from history must not move files again.
                let gnome = format!("copy\n{}", uris.join("\n"));
                let uri_list: String = uris.iter().map(|u| format!("{u}\r\n")).collect();
                let plain = self.paths().join("\n");
                vec![
                    (GNOME_COPIED_FILES, gnome.into_bytes()),
                    (URI_LIST, uri_list.into_bytes()),
                    (TEXT_MIMES[0], plain.into_bytes()),
                ]
            }
        }
    }

    /// One-line label for the history list.
    pub fn label(&self, max_chars: usize) -> String {
        match self.kind {
            Kind::Text | Kind::Image => truncate_text(&self.content, max_chars),
            Kind::Files => {
                let paths = self.paths();
                let first = paths.first().copied().unwrap_or("");
                let name = first.rsplit('/').find(|s| !s.is_empty()).unwrap_or(first);
                let name = truncate_text(name, max_chars);
                match paths.len() {
                    0 | 1 => format!("📄 {name}"),
                    n => format!("📄 {name} (+{} more)", n - 1),
                }
            }
        }
    }
}

pub fn is_secret(mime_types: &[String]) -> bool {
    mime_types
        .iter()
        .any(|m| SECRET_HINTS.iter().any(|hint| m.contains(hint)))
}

/// First text MIME type the source offers, in our order of preference.
pub fn best_text_mime(mime_types: &[String]) -> Option<&'static str> {
    TEXT_MIMES
        .iter()
        .copied()
        .find(|t| mime_types.iter().any(|m| m == t))
}

/// Paths from an `x-special/gnome-copied-files` payload ("copy"/"cut" line,
/// then one URI per line). `None` unless every URI is a local file.
pub fn parse_gnome_copied_files(data: &[u8]) -> Option<Vec<String>> {
    let text = std::str::from_utf8(data).ok()?;
    let mut lines = text.lines();
    match lines.next()?.trim() {
        "copy" | "cut" => {}
        _ => return None,
    }
    file_uris_to_paths(lines)
}

/// Paths from a `text/uri-list` payload. `None` unless every URI is a local
/// file (a list of web links stays text).
pub fn parse_uri_list(data: &[u8]) -> Option<Vec<String>> {
    let text = std::str::from_utf8(data).ok()?;
    file_uris_to_paths(text.lines().filter(|l| !l.starts_with('#')))
}

fn file_uris_to_paths<'a>(lines: impl Iterator<Item = &'a str>) -> Option<Vec<String>> {
    let mut paths = Vec::new();
    for line in lines {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        paths.push(file_uri_to_path(line)?);
    }
    if paths.is_empty() {
        None
    } else {
        Some(paths)
    }
}

/// `file:///a%20b` or `file://localhost/a%20b` → `/a b`.
pub fn file_uri_to_path(uri: &str) -> Option<String> {
    let rest = uri.strip_prefix("file://")?;
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    if !rest.starts_with('/') {
        return None;
    }
    let decoded = percent_decode(rest)?;
    String::from_utf8(decoded).ok()
}

pub fn path_to_file_uri(path: &str) -> String {
    let mut out = String::from("file://");
    for &b in path.as_bytes() {
        if b.is_ascii_alphanumeric() || b"/-._~!$&'()*+,;=:@".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn percent_decode(s: &str) -> Option<Vec<u8>> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = s.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    Some(out)
}

pub fn truncate_text(s: &str, max_chars: usize) -> String {
    let first_line = s.lines().next().unwrap_or(s);
    let multiline = s.contains('\n');
    if first_line.chars().count() > max_chars {
        let truncated: String = first_line.chars().take(max_chars).collect();
        format!("{truncated}...")
    } else if multiline {
        format!("{first_line}...")
    } else {
        first_line.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cosmic_files_payloads_parse() {
        let gnome = b"copy\nfile:///home/u/Pobrane/za%C5%BC%C3%B3%C5%82%C4%87%20plik.pdf\nfile:///tmp/b";
        assert_eq!(
            parse_gnome_copied_files(gnome).unwrap(),
            vec!["/home/u/Pobrane/zażółć plik.pdf".to_string(), "/tmp/b".to_string()]
        );
        let cut = b"cut\nfile:///tmp/a";
        assert_eq!(parse_gnome_copied_files(cut).unwrap(), vec!["/tmp/a".to_string()]);
        let uris = b"file:///tmp/a\r\nfile://localhost/tmp/b%23c\r\n";
        assert_eq!(
            parse_uri_list(uris).unwrap(),
            vec!["/tmp/a".to_string(), "/tmp/b#c".to_string()]
        );
    }

    #[test]
    fn web_links_are_not_files() {
        assert!(parse_uri_list(b"https://example.com/\r\n").is_none());
        assert!(parse_uri_list(b"file:///tmp/a\r\nhttps://example.com/\r\n").is_none());
        assert!(parse_gnome_copied_files(b"move\nfile:///tmp/a").is_none());
        assert!(parse_uri_list(b"").is_none());
    }

    #[test]
    fn file_offers_round_trip() {
        let paths = vec!["/home/u/a b#1.txt".to_string(), "/home/u/ząb.png".to_string()];
        let clip = Clip::files(&paths);
        let offers = clip.offers();
        let get = |m: &str| offers.iter().find(|(t, _)| *t == m).unwrap().1.clone();
        assert!(get(GNOME_COPIED_FILES).starts_with(b"copy\n"));
        assert_eq!(parse_gnome_copied_files(&get(GNOME_COPIED_FILES)).unwrap(), paths);
        assert_eq!(parse_uri_list(&get(URI_LIST)).unwrap(), paths);
        assert_eq!(get(TEXT_MIMES[0]), paths.join("\n").into_bytes());
    }

    #[test]
    fn labels() {
        let clip = Clip::files(&["/tmp/dir/report.pdf".into(), "/tmp/x".into()]);
        assert_eq!(clip.label(80), "📄 report.pdf (+1 more)");
        assert_eq!(Clip::text("a\nb").label(80), "a...");
    }

    #[test]
    fn text_mime_preference() {
        let mimes = vec!["TEXT".to_string(), "text/plain".to_string()];
        assert_eq!(best_text_mime(&mimes), Some("text/plain"));
        assert_eq!(best_text_mime(&["image/png".to_string()]), None);
    }
}
