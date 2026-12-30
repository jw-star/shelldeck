//! Linux desktops name the default program of a type, and describe every
//! program in a desktop entry, which says whether it is an editor.

use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

use super::is_edited;

const PLAIN_TEXT: &str = "text/plain";
const EDITORS: [&str; 2] = ["TextEditor", "IDE"];

/// What a desktop entry says about a program.
#[derive(Debug, Default, PartialEq)]
pub struct Program {
    command: Vec<String>,
    is_editor: bool,
}

/// The default program for the file if it is an editor, or else the one for
/// plain text, or else any editor there is.
pub fn chosen_editor(path: &Path) -> Option<Program> {
    let folders = entry_folders();
    let own = || ask(&["query", "filetype", &path.to_string_lossy()]);
    let kinds = [is_edited(path).then(own).flatten(), Some(PLAIN_TEXT.to_owned())];
    let chosen = kinds.into_iter().flatten().find_map(|kind| {
        let name = ask(&["query", "default", &kind])?;
        editor_named(&name, &folders)
    });
    chosen.or_else(|| any_editor(&folders))
}

fn ask(arguments: &[&str]) -> Option<String> {
    let answer = Command::new("xdg-mime").args(arguments).output().ok()?;
    let text = String::from_utf8(answer.stdout).ok()?;
    let text = text.trim();
    (answer.status.success() && !text.is_empty()).then(|| text.to_owned())
}

/// The user's own folder comes first.
fn entry_folders() -> Vec<PathBuf> {
    let shared = env::var("XDG_DATA_DIRS").ok().filter(|folders| !folders.is_empty());
    let shared = shared.unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    dirs::data_dir()
        .into_iter()
        .chain(env::split_paths(&shared))
        .map(|folder| folder.join("applications"))
        .collect()
}

fn editor_named(name: &str, folders: &[PathBuf]) -> Option<Program> {
    let entry = folders.iter().find_map(|folder| fs::read_to_string(folder.join(name)).ok())?;
    parse(&entry).filter(|program| program.is_editor)
}

fn any_editor(folders: &[PathBuf]) -> Option<Program> {
    folders.iter().find_map(|folder| {
        let entries = fs::read_dir(folder).ok()?;
        let mut names: Vec<_> = entries
            .flatten()
            .filter_map(|entry| entry.file_name().into_string().ok())
            .filter(|name| name.ends_with(".desktop"))
            .collect();
        // The same one every time.
        names.sort();
        names.iter().find_map(|name| editor_named(name, folders))
    })
}

/// `None` for what cannot be started from here.
fn parse(entry: &str) -> Option<Program> {
    let main = entry.lines().map(str::trim).skip_while(|line| *line != "[Desktop Entry]").skip(1);
    let values: Vec<_> = main
        .take_while(|line| !line.starts_with('['))
        .filter_map(|line| line.split_once('='))
        .map(|(key, value)| (key.trim(), value.trim()))
        .collect();
    let value = |wanted: &str| values.iter().find(|(key, _)| *key == wanted).map(|(_, value)| *value);
    if value("Terminal") == Some("true") || value("Hidden") == Some("true") {
        return None;
    }
    let command = split(value("Exec")?);
    let mut categories = value("Categories").unwrap_or_default().split(';');
    let is_editor = categories.any(|category| EDITORS.contains(&category));
    (!command.is_empty()).then_some(Program { command, is_editor })
}

/// Splits at spaces outside of quotes. A backslash is itself escaped in the file.
fn split(line: &str) -> Vec<String> {
    let line = line.replace(r"\\", r"\");
    let (mut words, mut word) = (Vec::new(), None::<String>);
    let mut is_quoted = false;
    let mut letters = line.chars();
    while let Some(letter) = letters.next() {
        match letter {
            '"' => {
                is_quoted = !is_quoted;
                word.get_or_insert_default();
            }
            '\\' if is_quoted => word.get_or_insert_default().extend(letters.next()),
            ' ' if !is_quoted => words.extend(word.take()),
            _ => word.get_or_insert_default().push(letter),
        }
    }
    words.extend(word);
    words
}

impl Program {
    pub fn command(&self, path: &Path) -> Command {
        let mut arguments = self.arguments(path).into_iter();
        let mut command = Command::new(arguments.next().unwrap_or_default());
        command.args(arguments);
        command
    }

    /// Puts the file where the entry wants it, and drops its other codes.
    fn arguments(&self, path: &Path) -> Vec<String> {
        let path = path.to_string_lossy();
        let mut is_placed = false;
        let mut arguments = Vec::new();
        for word in &self.command {
            match word.as_str() {
                "%f" | "%F" | "%u" | "%U" => {
                    is_placed = true;
                    arguments.push(path.to_string());
                }
                word if word.len() == 2 && word.starts_with('%') && word != "%%" => {}
                word => arguments.push(word.replace("%%", "%")),
            }
        }
        if !is_placed {
            arguments.push(path.to_string());
        }
        arguments
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(exec: &str, categories: &str, more: &str) -> String {
        format!(
            "# comment\n[Desktop Entry]\nType=Application\nName=A\nExec={exec}\n\
             Categories={categories}\n{more}\n[Desktop Action new]\nExec=other --new\n"
        )
    }

    fn arguments(exec: &str) -> Vec<String> {
        parse(&entry(exec, "TextEditor;", "")).unwrap().arguments(Path::new("/tmp/a b.py"))
    }

    #[test]
    fn the_file_goes_where_the_entry_wants_it() {
        assert_eq!(arguments("gnome-text-editor %U"), ["gnome-text-editor", "/tmp/a b.py"]);
        assert_eq!(arguments("kate -b %i -caption %c %F"), ["kate", "-b", "-caption", "/tmp/a b.py"]);
        assert_eq!(arguments("mousepad"), ["mousepad", "/tmp/a b.py"]);
        assert_eq!(
            arguments(r#""/opt/Py Charm/bin/pycharm" "--a=\\$b" 100%% %f"#),
            ["/opt/Py Charm/bin/pycharm", "--a=$b", "100%", "/tmp/a b.py"]
        );
    }

    #[test]
    fn only_editors_with_a_window_count() {
        let is_editor = |categories, more| {
            parse(&entry("a %f", categories, more)).is_some_and(|program| program.is_editor)
        };
        assert!(is_editor("GNOME;GTK;Utility;TextEditor;", ""));
        assert!(is_editor("Development;IDE;", "Terminal=false"));
        assert!(!is_editor("Utility;TextEditor;", "Terminal=true"));
        assert!(!is_editor("Network;WebBrowser;", ""));
        assert!(!is_editor("System;TerminalEmulator;", ""));
        assert_eq!(parse("[Desktop Entry]\nName=A\n"), None);
    }

    #[test]
    fn the_users_own_entry_comes_first() {
        let (own, shared) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let folders = [own.path().to_owned(), shared.path().to_owned()];
        let write = |folder: &Path, name: &str, text: String| fs::write(folder.join(name), text).unwrap();
        assert_eq!(any_editor(&folders), None);
        write(shared.path(), "a.desktop", entry("browser %U", "WebBrowser;", ""));
        write(shared.path(), "b.desktop", entry("shared %f", "TextEditor;", ""));
        assert_eq!(any_editor(&folders).unwrap().command, ["shared", "%f"]);
        write(own.path(), "b.desktop", entry("own %f", "TextEditor;", ""));
        assert_eq!(editor_named("b.desktop", &folders).unwrap().command, ["own", "%f"]);
        assert_eq!(editor_named("a.desktop", &folders), None);
        assert_eq!(editor_named("missing.desktop", &folders), None);
    }
}
