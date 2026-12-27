//! Turns bytes into text, whatever their encoding.

use encoding_rs::{Encoding, GB18030, UTF_8};

use super::Part;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Text {
    pub text: String,
    pub encoding: &'static str,
    /// Some bytes made no sense and show as "�".
    pub is_damaged: bool,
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
        let (text, encoding, is_damaged) = decode(whole_lines(bytes, part));
        Self { text: clean(&text), encoding, is_damaged }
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

fn decode(bytes: &[u8]) -> (String, &'static str, bool) {
    if let Some((encoding, skip)) = Encoding::for_bom(bytes) {
        let (text, is_damaged) = encoding.decode_without_bom_handling(&bytes[skip..]);
        return (text.into_owned(), encoding.name(), is_damaged);
    }
    if let Ok(text) = std::str::from_utf8(bytes) {
        return (text.to_owned(), UTF_8.name(), false);
    }
    // Includes GBK and GB2312. Random bytes hardly ever pass for it.
    let (text, is_damaged) = GB18030.decode_without_bom_handling(bytes);
    if !is_damaged {
        return (text.into_owned(), "GBK", false);
    }
    (String::from_utf8_lossy(bytes).into_owned(), UTF_8.name(), true)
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

/// The grammar for coloring, or "text" for none.
pub fn language(name: &str, text: &str) -> &'static str {
    let name = name.to_lowercase();
    let extension = name.rsplit_once('.').map_or("", |(_, extension)| extension);
    match extension {
        "json" | "jsonl" | "map" => "json",
        "yaml" | "yml" => "yaml",
        "toml" => "toml",
        "sh" | "bash" | "zsh" | "env" | "bashrc" | "zshrc" | "profile" | "bash_profile" | "bash_aliases" => "bash",
        "py" => "python",
        "js" | "mjs" | "cjs" | "jsx" => "javascript",
        _ => script(text.lines().next().unwrap_or_default()),
    }
}

/// The language of a script without an extension, from its `#!` line.
fn script(first_line: &str) -> &'static str {
    let Some(interpreter) = first_line.strip_prefix("#!") else {
        return "text";
    };
    let mut words = interpreter.split(['/', ' ']).rev().filter(|word| !word.is_empty() && !word.starts_with('-'));
    words
        .find_map(|word| match word.trim_end_matches(|character: char| character.is_ascii_digit() || character == '.') {
            "sh" | "bash" | "zsh" | "dash" | "ksh" => Some("bash"),
            "python" => Some("python"),
            "node" => Some("javascript"),
            _ => None,
        })
        .unwrap_or("text")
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
    fn languages_come_from_the_name_or_the_first_line() {
        assert_eq!(language("Config.YML", ""), "yaml");
        assert_eq!(language(".bashrc", ""), "bash");
        assert_eq!(language("deploy", "#!/usr/bin/env -S python3.12 -u\n"), "python");
        assert_eq!(language("run", "#!/bin/sh -e\n"), "bash");
        assert_eq!(language("Dockerfile", "FROM node\n"), "text");
    }
}
