//! Turns bytes into text, whatever their encoding.

use encoding_rs::{Encoding, GB18030, UTF_8, UTF_16BE, UTF_16LE};

use super::Part;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Text {
    pub text: String,
    pub encoding: &'static str,
    /// What the lines end with.
    pub ending: &'static str,
    /// Some bytes made no sense and show as "�".
    pub is_damaged: bool,
    /// How to write it back. None if that would change more than was edited.
    pub format: Option<Format>,
}

/// What the text does not say about the bytes it came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Format {
    encoding: &'static Encoding,
    has_mark: bool,
    /// Lines end like on Windows.
    has_returns: bool,
}

impl Default for Format {
    fn default() -> Self {
        Self { encoding: UTF_8, has_mark: false, has_returns: false }
    }
}

impl Format {
    pub fn encode(self, text: &str) -> Vec<u8> {
        let lines = text.replace("\r\n", "\n").replace('\r', "\n");
        let text = if self.has_returns { lines.replace('\n', "\r\n") } else { lines };
        // The library has no encoder for UTF-16.
        let units = |convert: fn(u16) -> [u8; 2]| text.encode_utf16().flat_map(convert).collect();
        let (mark, bytes): (&[u8], Vec<u8>) = match self.encoding {
            encoding if encoding == UTF_8 => (b"\xef\xbb\xbf", text.into_bytes()),
            encoding if encoding == UTF_16LE => (b"\xff\xfe", units(u16::to_le_bytes)),
            encoding if encoding == UTF_16BE => (b"\xfe\xff", units(u16::to_be_bytes)),
            // Has every character there is.
            encoding => (b"", encoding.encode(&text).0.into_owned()),
        };
        if self.has_mark { [mark, &bytes].concat() } else { bytes }
    }
}

/// Binary files have zero bytes, or many control characters.
pub fn is_text(bytes: &[u8]) -> bool {
    if Encoding::for_bom(bytes).is_some() {
        return true;
    }
    let is_control = |byte: &&u8| **byte < 0x20 && !matches!(**byte, b'\t' | b'\n' | b'\r' | 0x08 | 0x0c | 0x1b);
    !bytes.contains(&0) && bytes.iter().filter(is_control).count() * 20 <= bytes.len()
}

impl Text {
    /// `part` says at which end the bytes may stop in the middle of a line.
    pub fn decode(bytes: &[u8], part: Part) -> Self {
        let (raw, format, is_damaged) = decode(whole_lines(bytes, part));
        let text = clean(&raw);
        let ending = line_ending(&raw);
        let encoding = if format.encoding == GB18030 { "GBK" } else { format.encoding.name() };
        let format = Some(format).filter(|format| part == Part::All && format.encode(&text) == bytes);
        Self { text, encoding, ending, is_damaged, format }
    }
}

/// A single line has none, and gets what new lines will have.
fn line_ending(text: &str) -> &'static str {
    let both = text.matches("\r\n").count();
    let newlines = text.matches('\n').count() - both;
    let returns = text.matches('\r').count() - both;
    match (newlines > 0, both > 0, returns > 0) {
        (_, false, false) => "LF",
        (false, true, false) => "CRLF",
        (false, false, true) => "CR",
        _ => "换行符混用",
    }
}

fn whole_lines(bytes: &[u8], part: Part) -> &[u8] {
    let is_newline = |byte: &u8| *byte == b'\n';
    match part {
        // UTF-16 would be cut in the middle of the newline.
        _ if Encoding::for_bom(bytes).is_some_and(|(encoding, _)| encoding != UTF_8) => bytes,
        Part::All => bytes,
        Part::Start => bytes.iter().rposition(is_newline).map_or(bytes, |end| &bytes[..end]),
        Part::End => bytes.iter().position(is_newline).map_or(bytes, |start| &bytes[start + 1..]),
    }
}

fn decode(bytes: &[u8]) -> (String, Format, bool) {
    let mark = Encoding::for_bom(bytes);
    let (encoding, skip) = mark.unwrap_or((UTF_8, 0));
    let format = |encoding, text: &str| {
        Format { encoding, has_mark: mark.is_some(), has_returns: text.contains("\r\n") }
    };
    let (text, is_damaged) = encoding.decode_without_bom_handling(&bytes[skip..]);
    if is_damaged && mark.is_none() {
        // Includes GBK and GB2312. Random bytes hardly ever pass for it.
        let (text, is_damaged) = GB18030.decode_without_bom_handling(bytes);
        if !is_damaged {
            return (text.to_string(), format(GB18030, &text), false);
        }
    }
    (text.to_string(), format(encoding, &text), is_damaged)
}

/// Leaves out what a terminal would not show: colors and carriage returns.
fn clean(text: &str) -> String {
    let mut cleaned = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(['\x1b', '\r']) {
        cleaned.push_str(&rest[..at]);
        let skipped = &rest[at + 1..];
        rest = match rest.as_bytes()[at] {
            b'\r' if skipped.starts_with('\n') => skipped,
            b'\r' => {
                cleaned.push('\n');
                skipped
            }
            _ => after_escape(skipped),
        };
    }
    cleaned.push_str(rest);
    cleaned
}

/// Skips a sequence such as `[1;31m`.
fn after_escape(text: &str) -> &str {
    // `(B` picks a character set.
    if let Some(rest) = text.strip_prefix("(B") {
        return rest;
    }
    let Some(parameters) = text.strip_prefix('[') else {
        return text;
    };
    let rest = parameters.trim_start_matches(|character: char| matches!(character, ' '..='?'));
    rest.strip_prefix(|character: char| matches!(character, '@'..='~')).unwrap_or(rest)
}

/// Logs matter most at their end.
pub fn is_log(name: &str) -> bool {
    let name = name.to_lowercase();
    let mut parts = name.split(['.', '-', '_']).skip(1);
    matches!(name.as_str(), "syslog" | "messages" | "secure" | "dmesg") || parts.any(|part| matches!(part, "log" | "out"))
}

/// Spaces per step of indentation, and whether they are tabs instead.
pub fn indentation(text: &str) -> Option<(usize, bool)> {
    const TAB_WIDTH: usize = 4;
    text.lines().find_map(|line| {
        if line.starts_with('\t') {
            return Some((TAB_WIDTH, true));
        }
        let spaces = line.len() - line.trim_start_matches(' ').len();
        (spaces < line.len() && matches!(spaces, 2 | 4 | 8)).then_some((spaces, false))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decoded(bytes: &[u8], part: Part) -> (String, &'static str) {
        let text = Text::decode(bytes, part);
        (text.text, text.encoding)
    }

    #[test]
    fn chinese_reads_in_either_encoding() {
        let (gbk, _, _) = encoding_rs::GBK.encode("端口 = 8080 # 注释");
        assert_eq!(decoded(&gbk, Part::All), ("端口 = 8080 # 注释".into(), "GBK"));
        assert_eq!(decoded("端口".as_bytes(), Part::All), ("端口".into(), "UTF-8"));
        assert_eq!(decoded(b"\xff\xfea\0\n\0", Part::All), ("a\n".into(), "UTF-16LE"));
        assert_eq!(decoded(b"\xef\xbb\xbfa", Part::All), ("a".into(), "UTF-8"));
    }

    #[test]
    fn line_endings_are_told_apart() {
        for (bytes, expected) in [
            (b"a".as_slice(), "LF"), (b"a\nb\n", "LF"), (b"a\r\nb\r\n", "CRLF"), (b"a\rb", "CR"),
            (b"a\r\nb\n", "换行符混用"), (b"a\rb\n", "换行符混用"), (b"\xff\xfea\0\r\0\n\0", "CRLF"),
        ] {
            assert_eq!(Text::decode(bytes, Part::All).ending, expected, "{bytes:?}");
        }
    }

    #[test]
    fn bytes_in_no_known_encoding_still_show() {
        let text = Text::decode(b"ok \xff\xff ok", Part::All);
        assert!(text.is_damaged && text.text.starts_with("ok ") && text.text.ends_with(" ok"));
    }

    #[test]
    fn a_part_begins_and_ends_with_whole_lines() {
        let bytes = "中文\nb\n中文".as_bytes();
        // Cut in the middle of a character, as a limit in bytes does.
        assert_eq!(decoded(&bytes[1..], Part::End), ("b\n中文".into(), "UTF-8"));
        assert_eq!(decoded(&bytes[..bytes.len() - 1], Part::Start), ("中文\nb".into(), "UTF-8"));
    }

    #[test]
    fn colors_and_carriage_returns_are_left_out() {
        assert_eq!(clean("\x1b[1;32mINFO\x1b(B\x1b[m 好\r\nb\rc\x1b"), "INFO 好\nb\nc");
        assert_eq!(clean("a\x1b[31中"), "a中");
    }

    #[test]
    fn binaries_are_not_text() {
        assert!(is_text(b"") && is_text("中文\n".as_bytes()) && is_text(b"\x1b[31mred\x1b[0m"));
        assert!(is_text(b"\xff\xfea\0"));
        assert!(!is_text(b"\x7fELF\0") && !is_text(b"\x01\x02\x03abc"));
    }

    #[test]
    fn logs_are_known_by_name() {
        for name in ["app.log", "app.log.1", "error.log-20261227", "nohup.out", "syslog", "catalina.2026.LOG"] {
            assert!(is_log(name), "{name}");
        }
        for name in ["login.py", "logrotate.conf", "catalog.json", "log"] {
            assert!(!is_log(name), "{name}");
        }
    }

    #[test]
    fn what_was_not_edited_is_written_as_it_was() {
        let (gbk, _, _) = encoding_rs::GBK.encode("端口\n注释\n");
        for bytes in [
            b"".as_slice(), b"a\nb", b"a\r\nb\r\n", "中文\n".as_bytes(), &gbk, b"\xef\xbb\xbfa\n",
            b"\xff\xfea\0\r\0\n\0", b"\xfe\xff\0a\0\n",
        ] {
            let text = Text::decode(bytes, Part::All);
            let format = text.format.unwrap_or_else(|| panic!("{bytes:?}"));
            assert_eq!(format.encode(&text.text), bytes);
        }
    }

    #[test]
    fn edits_keep_the_encoding_and_line_endings() {
        let (gbk, _, _) = encoding_rs::GBK.encode("端口\r\n");
        let format = Text::decode(&gbk, Part::All).format.unwrap();
        // Pasted lines bring their own endings.
        let (expected, _, _) = encoding_rs::GBK.encode("端口\r\n注释\r\n");
        assert_eq!(format.encode("端口\n注释\r\n"), &*expected);
        assert_eq!(Format::default().encode("a\r\nb\rc"), b"a\nb\nc");
    }

    #[test]
    fn what_cannot_be_written_back_exactly_is_not_for_editing() {
        for bytes in [b"\x1b[31mred\x1b[0m".as_slice(), b"a\r\nb\n", b"10%\r20%\n", b"ok \xff\xff ok"] {
            assert_eq!(Text::decode(bytes, Part::All).format, None, "{bytes:?}");
        }
        assert_eq!(Text::decode(b"a\nb\n", Part::Start).format, None);
    }

    #[test]
    fn indentation_follows_the_file() {
        assert_eq!(indentation("a:\n  b: 1\n    c"), Some((2, false)));
        assert_eq!(indentation("/*\n * x\n */\nf {\n    y\n"), Some((4, false)));
        assert_eq!(indentation("all:\n\tcc a.c\n"), Some((4, true)));
        assert_eq!(indentation("a\n  \nb"), None);
    }
}
