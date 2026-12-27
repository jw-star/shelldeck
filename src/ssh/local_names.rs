//! Names for downloaded files that are safe, and that the local system can store.

use std::collections::HashSet;

use super::sftp::FileError;

const RESERVED: [&str; 4] = ["con", "prn", "aux", "nul"];

/// A server controls these names, so they must stay inside the folder we chose.
fn checked(name: &[u8]) -> Result<String, FileError> {
    let text = String::from_utf8_lossy(name).into_owned();
    let is_unsafe = text.is_empty() || text == "." || text == ".." || text.contains(['/', '\0']);
    if is_unsafe { Err(FileError::UnsafeName(text)) } else { Ok(text) }
}

/// Windows gives these a meaning: a backslash separates folders, a colon opens a
/// hidden stream or a drive, and "nul" is a device in every folder.
fn for_windows(name: &str) -> String {
    let is_forbidden = |char: char| char.is_control() || "<>:\"\\|?*".contains(char);
    let mut name: String =
        name.chars().map(|char| if is_forbidden(char) { '_' } else { char }).collect();
    // Dropped silently by Windows, so "a." would be "a".
    if name.ends_with(['.', ' ']) {
        name.pop();
        name.push('_');
    }
    let stem = name.split('.').next().unwrap_or_default().trim_end().to_lowercase();
    let is_port = |prefix: &str| {
        stem.strip_prefix(prefix).is_some_and(|number| {
            let mut characters = number.chars();
            matches!((characters.next(), characters.next()), (Some('0'..='9' | '¹' | '²' | '³'), None))
        })
    };
    if RESERVED.contains(&stem.as_str()) || is_port("com") || is_port("lpt") {
        name.insert(0, '_');
    }
    name
}

/// "a.txt" becomes "a (2).txt".
fn numbered(name: &str, number: usize) -> String {
    match name.rfind('.').filter(|dot| *dot > 0) {
        Some(dot) => format!("{} ({number}){}", &name[..dot], &name[dot..]),
        None => format!("{name} ({number})"),
    }
}

pub(super) fn local_name(name: impl AsRef<[u8]>) -> Result<String, FileError> {
    let name = checked(name.as_ref())?;
    Ok(if cfg!(windows) { for_windows(&name) } else { name })
}

/// Names given out in one folder. Two remote names can end up as the same local
/// file, "Makefile" and "makefile" for instance; the second gets a number, or it
/// would overwrite the first.
#[derive(Default)]
pub(super) struct LocalNames {
    taken: HashSet<String>,
}

impl LocalNames {
    pub(super) fn claim(&mut self, name: impl AsRef<[u8]>) -> Result<String, FileError> {
        let name = local_name(name)?;
        let mut unique = name.clone();
        let mut number = 2;
        while !self.taken.insert(unique.to_lowercase()) {
            unique = numbered(&name, number);
            number += 1;
        }
        Ok(unique)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_that_escape_the_folder_are_refused() {
        for name in ["..", ".", "", "../../.zshrc", "/etc/passwd", "a\0b"] {
            assert!(local_name(name).is_err(), "{name:?}");
        }
        assert_eq!(local_name("报告 v1..txt").unwrap(), "报告 v1..txt");
    }

    #[test]
    fn names_windows_cannot_store_are_changed() {
        for (name, expected) in [
            ("..\\..\\evil.exe", ".._.._evil.exe"),
            ("C:x", "C_x"),
            ("log 12:30?.txt", "log 12_30_.txt"),
            ("end.", "end_"),
            ("... ", "..._"),
            ("nul", "_nul"),
            ("Aux.tar.gz", "_Aux.tar.gz"),
            ("com1.txt", "_com1.txt"),
            ("com10", "com10"),
            ("console.log", "console.log"),
            ("报告.txt", "报告.txt"),
        ] {
            assert_eq!(for_windows(name), expected, "{name:?}");
        }
    }

    #[test]
    fn names_that_differ_only_in_case_do_not_share_a_file() {
        let mut names = LocalNames::default();
        let given: Vec<String> = ["Makefile", "makefile", "a.txt", "A.TXT", "a.TXT", ".env", ".ENV"]
            .iter()
            .map(|name| names.claim(name).unwrap())
            .collect();
        assert_eq!(
            given,
            ["Makefile", "makefile (2)", "a.txt", "A (2).TXT", "a (3).TXT", ".env", ".ENV (2)"]
        );
    }
}
